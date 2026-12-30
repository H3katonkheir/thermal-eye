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

    // What every device says now. This waits for all of them but the drives.
    public List<Reading> Read(IEnumerable<IHardware> devices)
    {
        List<Reading> readings = [];
        foreach (var device in devices)
        {
            readings.Add(device.HardwareType == HardwareType.Storage ? Latest(device) : Update(device));
            readings.AddRange(Read(device.SubHardware));
        }
        return readings;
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

    // A drive can take 20 seconds to answer when it is busy, or has to spin up. So each is
    // asked on the side, and what it said last counts until it answers, for a minute at most.
    sealed class Drive(Answer last, Task<Answer> question)
    {
        public Answer Last = last;
        public Task<Answer> Question = question;
    }

    sealed record Answer(Reading Reading, long Time, long RestsUntil);

    readonly ConditionalWeakTable<IHardware, Drive> drives = new();

    Reading Latest(IHardware device)
    {
        var drive = drives.GetValue(device, _ =>
            new(new(Now(device).Blank(), 0, 0), Task.Run(() => AskFirst(device))));
        long now = Environment.TickCount64;
        if (drive.Question.IsCompleted)
        {
            drive.Last = drive.Question.Result;
            if (now >= drive.Last.RestsUntil) drive.Question = Task.Run(() => Ask(device));
        }
        return now - drive.Last.Time < 60 * second ? drive.Last.Reading : drive.Last.Reading.Blank();
    }

    // Drive activity is a delta from the previous read; the first read compares against zero
    // and reports every drive 100% busy, so take it and throw it away.
    Answer AskFirst(IHardware drive)
    {
        Update(drive);
        Thread.Sleep(second / 4);
        return Ask(drive);
    }

    // Asking holds up the drive's other work, so a slow one then gets a rest. That is never
    // long: some hard disks park their heads when nothing happens for 8 seconds, and doing
    // that over and over wears them out.
    Answer Ask(IHardware drive)
    {
        long asked = Environment.TickCount64;
        var reading = Update(drive);
        long answered = Environment.TickCount64;
        return new(reading, answered, answered + Math.Min(5 * (answered - asked), 5 * second));
    }

    // Gives the drives a chance to have their first answer ready.
    public void AwaitDrives() => Task.WaitAll([.. drives.Select(drive => drive.Value.Question)], 2 * second);
}
