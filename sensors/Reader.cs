// Reads the sensors. A device that fails, or takes its time, costs only its own readings.
using System.Collections.Concurrent;
using System.Runtime.CompilerServices;
using LibreHardwareMonitor.Hardware;

// What the sensors of one device say, with null for one that says nothing.
sealed record Reading(IHardware Device, ISensor[] Sensors, float?[] Values)
{
    public Reading Blank() => this with { Values = new float?[Sensors.Length] };
}

// `second` is in milliseconds, so that the tests can run on a faster clock.
sealed class Reader(int second = 1000)
{
    // The UI has no use for the rest (timings, SMART counters, voltages, ...).
    static readonly HashSet<SensorType> Wanted =
    [
        SensorType.Temperature, SensorType.Load, SensorType.Clock, SensorType.Power,
        SensorType.Fan, SensorType.Data, SensorType.SmallData,
    ];

    // For the log.
    public readonly ConcurrentQueue<string> Problems = new();
    readonly ConcurrentDictionary<string, bool> reported = new();

    // Once for each subject: a device that fails on and off would fill the log.
    public void AddProblem(string subject, string problem)
    {
        if (reported.TryAdd(subject, true)) Problems.Enqueue(problem);
    }

    public static IEnumerable<IHardware> Flatten(IEnumerable<IHardware> devices) =>
        devices.SelectMany(device => Flatten(device.SubHardware).Prepend(device));

    // What every device says now, or said last if it takes longer than `patience`, in seconds.
    //
    // Some take 10 or 20 seconds now and then: a drive that is busy or has to spin up, a
    // graphics card while the CPU is busy (LibreHardwareMonitor issue 2534), and memory for as
    // long as another program keeps its bus to itself. So every device is asked on the side,
    // and what it said last counts for half a minute.
    public List<Reading> Read(IEnumerable<IHardware> computer, double patience = 0.2)
    {
        List<IHardware> devices = [.. Flatten(computer)];
        Task.WaitAll([.. devices.Select(Ask)], (int)(patience * second));
        return [.. devices.Select(GetLatest)];
    }

    // Reads one device, however long that takes.
    public Reading Update(IHardware device)
    {
        long asked = Environment.TickCount64;
        bool failed = false;
        try { device.Update(); }
        catch (Exception e)
        {
            failed = true;
            AddProblem($"{device.Identifier}", $"{device.Name} could not be read: {e.GetType().Name}: {e.Message}");
        }
        long took = Environment.TickCount64 - asked;
        if (took >= 5 * second) AddProblem($"{device.Identifier} slow", $"{device.Name} took {took / 1000} seconds to answer");

        // The library keeps a day of values for graphs of its own, some 80 MB.
        foreach (var sensor in device.Sensors) sensor.ValuesTimeWindow = TimeSpan.Zero;
        var reading = Now(device);
        return failed ? reading.Blank() : reading;
    }

    static Reading Now(IHardware device)
    {
        ISensor[] sensors = [.. device.Sensors.Where(sensor => Wanted.Contains(sensor.SensorType))];
        return new(device, sensors, [.. sensors.Select(sensor => sensor.Value)]);
    }

    sealed record Answer(Reading Reading, long Time, long RestsUntil);

    sealed class Talk(Answer last, Task<Answer> question)
    {
        public Answer Last = last;
        public Task<Answer> Question = question;
        public long Asked = Environment.TickCount64;
    }

    readonly ConditionalWeakTable<IHardware, Talk> talks = new();

    Task Ask(IHardware device)
    {
        var talk = talks.GetValue(device, _ =>
            new(new(Now(device).Blank(), 0, 0), Task.Run(() => GetFirstAnswer(device))));
        if (talk.Question.IsCompleted)
        {
            talk.Last = talk.Question.Result;
            if (Environment.TickCount64 >= talk.Last.RestsUntil)
            {
                talk.Asked = Environment.TickCount64;
                talk.Question = Task.Run(() => GetAnswer(device));
            }
        }
        return talk.Question;
    }

    Reading GetLatest(IHardware device)
    {
        talks.TryGetValue(device, out var talk);
        long now = Environment.TickCount64;
        if (talk!.Question.IsCompleted) talk.Last = talk.Question.Result;
        else if (now - talk.Asked >= 30 * second)
        {
            AddProblem($"{device.Identifier} silent", $"{device.Name} has not answered for 30 seconds");
        }
        return now - talk.Last.Time < 30 * second ? talk.Last.Reading : talk.Last.Reading.Blank();
    }

    // Load, power and drive activity are counted from the previous reading, so the first one is
    // no use: it has every drive 100% busy.
    async Task<Answer> GetFirstAnswer(IHardware device)
    {
        GetAnswer(device);
        await Task.Delay(second / 4);
        return GetAnswer(device);
    }

    // Devices of one kind take turns: AMD's library for graphics cards is not made for two
    // questions at once, and a chip on the motherboard gives up if it has to wait 10 ms for
    // another. Drives and memory modules have nothing to do with each other.
    readonly ConcurrentDictionary<HardwareType, object> turns = new();

    Answer GetAnswer(IHardware device)
    {
        bool isOnItsOwn = device.HardwareType is HardwareType.Storage or HardwareType.Memory;
        lock (isOnItsOwn ? device : turns.GetOrAdd(device.HardwareType, _ => new()))
        {
            long asked = Environment.TickCount64;
            var reading = Update(device);
            long answered = Environment.TickCount64;
            if (device.HardwareType != HardwareType.Storage) return new(reading, answered, 0);

            // Asking holds up a drive's other work, so a slow one then gets a rest. That is
            // never long: some hard disks park their heads when nothing happens for 8 seconds,
            // and doing that over and over wears them out.
            return new(reading, answered, answered + Math.Min(5 * (answered - asked), 5 * second));
        }
    }
}
