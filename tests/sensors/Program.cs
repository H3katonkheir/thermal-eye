// Checks sensors/Reader.cs with made-up devices: dotnet run --project tests/sensors
using LibreHardwareMonitor.Hardware;

int failures = 0;
void Check(string what, bool right)
{
    Console.WriteLine($"{(right ? "ok    " : "FAILED")} {what}");
    if (!right) failures++;
}

bool Soon(Func<bool> right) => SpinWait.SpinUntil(right, 4000);

float? Value(List<Reading> readings, Device device) => readings.Single(r => r.Device == device).Values.Single();

HardwareType[] kinds =
    [HardwareType.SuperIO, HardwareType.Cpu, HardwareType.Memory, HardwareType.GpuAmd, HardwareType.Storage];
foreach (var silent in kinds)
{
    var free = new ManualResetEventSlim();
    // The first answer of a drive is always 100%.
    Device[] devices = [.. kinds.Select(kind => new Device($"{kind}", kind, n =>
    {
        if (kind == silent) free.Wait(4000);
        return n == 1 ? 100 : 7;
    }))];
    var reader = new Reader(second: 100);
    // What each says first, at the same moment for those that answer.
    Dictionary<Device, float?> Listen(Func<Device, bool> isExpected)
    {
        Dictionary<Device, float?> heard = [];
        Soon(() =>
        {
            var readings = reader.Read(devices);
            heard = devices.ToDictionary(device => device, device => Value(readings, device));
            return devices.Where(isExpected).All(device => heard[device] is not null);
        });
        return heard;
    }
    Check($"{silent}: holds up nothing else while it doesn't answer",
        Listen(device => device.HardwareType != silent).All(said => said.Value == (said.Key.HardwareType == silent ? null : 7)));
    free.Set();
    Check($"{silent}: counts once it answers, without the first thing it says",
        Listen(_ => true).All(said => said.Value == 7));
}
foreach (var kind in new[] { HardwareType.Memory, HardwareType.Storage })
{
    var free = new ManualResetEventSlim();
    var silent = new Device("silent", kind, _ => { free.Wait(4000); return 1; });
    var other = new Device("other", kind, _ => 2);
    var reader = new Reader(second: 100);
    Check($"{kind}: one that doesn't answer holds up no other", Soon(() =>
    {
        var readings = reader.Read([silent, other]);
        return Value(readings, other) == 2 && Value(readings, silent) is null;
    }));
    free.Set();
}
{
    const int second = 50;
    var free = new ManualResetEventSlim(true);
    int answers = 0;
    var drive = new Device("drive", HardwareType.Storage, n => { free.Wait(4000); return answers = n; });
    var reader = new Reader(second);
    float? Says() => Value(reader.Read([drive]), drive);
    for (long start = Environment.TickCount64; Environment.TickCount64 - start < 40 * second;) Says();
    free.Reset();
    Soon(() => { Says(); return drive.Asked > answers; });
    Check("What a device said last counts while it is busy", Says() == answers && reader.Problems.IsEmpty);
    Check("But not for longer than half a minute", Soon(() => Says() is null));
    string? line = null;
    Check("The log says that it is silent",
        Soon(() => { Says(); return reader.Problems.TryDequeue(out line); }) && line == "drive has not answered for 30 seconds");
    free.Set();
    Check("It counts again once it answers", Soon(() => Says() is not null));
    Check("The log says that it was slow", reader.Problems.TryDequeue(out line) && line!.StartsWith("drive took "));
}
{
    var free = new ManualResetEventSlim();
    int busy = 0, most = 0;
    float Answer(int n)
    {
        most = Math.Max(most, Interlocked.Increment(ref busy));
        if (n == 3) free.Wait(4000);
        Interlocked.Decrement(ref busy);
        return n;
    }
    var amd = new Device("amd", HardwareType.GpuAmd, Answer);
    var other = new Device("other", HardwareType.GpuAmd, Answer);
    var nvidia = new Device("nvidia", HardwareType.GpuNvidia, n => n);
    var reader = new Reader();
    bool Continues(Device device)
    {
        int before = device.Asked;
        return Soon(() => { reader.Read([amd, other, nvidia], patience: 0.01); return device.Asked > before + 5; });
    }
    Soon(() => { reader.Read([amd, other, nvidia]); return busy == 1 && Math.Max(amd.Asked, other.Asked) == 3; });
    Check("A card that doesn't answer holds up no other brand", Continues(nvidia));
    free.Set();
    Check("Cards of one brand are asked one at a time", Continues(amd) && Continues(other) && most == 1);
}
{
    bool gone = false;
    float Answer(int _) => gone ? throw new IOException("Gone") : 30;
    var board = new Device("board", HardwareType.Motherboard, Answer);
    var cpu = new Device("cpu", HardwareType.Cpu, _ => 50);
    var drive = new Device("drive", HardwareType.Storage, Answer);
    var reader = new Reader();
    bool Says(float? expected)
    {
        var readings = reader.Read([board, cpu, drive]);
        return Value(readings, board) == expected && Value(readings, drive) == expected && Value(readings, cpu) == 50;
    }
    Soon(() => Says(30));
    gone = true;
    Check("A device that fails costs only its own readings", Soon(() => Says(null)));
    gone = false;
    Check("They come back once it works", Soon(() => Says(30)));
    gone = true;
    Soon(() => Says(null));
    Check("The log names it once", reader.Problems.Order().SequenceEqual(
        ["board could not be read: IOException: Gone", "drive could not be read: IOException: Gone"]));
}
{
    const int second = 100;
    (Device Device, List<long> Rests) MakeSlow(HardwareType kind)
    {
        long answered = 0;
        var rests = new List<long>();
        return (new Device($"{kind}", kind, n =>
        {
            if (n > 2) rests.Add(Environment.TickCount64 - answered);
            Thread.Sleep(2 * second);
            answered = Environment.TickCount64;
            return n;
        }), rests);
    }
    var quick = new Device("quick", HardwareType.Storage, n => n);
    var drive = MakeSlow(HardwareType.Storage);
    var card = MakeSlow(HardwareType.GpuAmd);
    var reader = new Reader(second);
    for (int i = 0; i < 30; i++)
    {
        reader.Read([quick, drive.Device, card.Device]);
        Thread.Sleep(second);
    }
    Check("A drive that is quick is asked every second", quick.Asked >= 25);
    Check("One that is slow gets a rest, too short for a hard disk to park its heads",
        drive.Rests.Count > 0 && drive.Rests.All(rest => rest >= 4 * second) && drive.Rests.Min() < 8 * second);
    Check("Other devices don't need one", card.Rests.Min() < 4 * second);
}
{
    var chip = new Device("chip", HardwareType.SuperIO, _ => 40);
    var board = new Device("board", HardwareType.Motherboard, _ => 1, SensorType.Voltage) { Parts = [chip] };
    var readings = new Reader().Read([board], patience: 4);
    Check("The parts of a device count too, and what the UI has no use for doesn't",
        readings.Count == 2 && readings[0].Values.Length == 0 && Value(readings, chip) == 40);
}

Console.WriteLine(failures == 0 ? "All passed" : $"{failures} failed");
return failures;

// Has one sensor, which gives an answer that depends on how often it has been asked.
sealed class Device : Hardware
{
    readonly Func<int, float> answer;
    readonly Sensor sensor;
    public volatile int Asked;
    public IHardware[] Parts = [];

    public Device(string name, HardwareType type, Func<int, float> answer, SensorType kind = SensorType.Load)
        : base(name, new Identifier(name), new NoSettings())
    {
        HardwareType = type;
        this.answer = answer;
        ActivateSensor(sensor = new Sensor(this, kind));
    }

    public override HardwareType HardwareType { get; }
    public override IHardware[] SubHardware => Parts;
    public override void Update() => sensor.Value = answer(++Asked);
}

sealed class Sensor(IHardware hardware, SensorType kind) : ISensor
{
    public IHardware Hardware => hardware;
    public Identifier Identifier => new(hardware.Identifier, "sensor");
    public SensorType SensorType => kind;
    public float? Value { get; set; }
    public string Name { get; set; } = "Sensor";
    public TimeSpan ValuesTimeWindow { get; set; }
    public int Index => 0;
    public bool IsDefaultHidden => false;
    public float? Min => null;
    public float? Max => null;
    public IControl? Control => null;
    public IReadOnlyList<IParameter> Parameters => [];
    public IEnumerable<SensorValue> Values => [];
    public void ResetMin() { }
    public void ResetMax() { }
    public void ClearValues() { }
    public void Accept(IVisitor visitor) { }
    public void Traverse(IVisitor visitor) { }
}

sealed class NoSettings : ISettings
{
    public bool Contains(string name) => false;
    public string GetValue(string name, string value) => value;
    public void SetValue(string name, string value) { }
    public void Remove(string name) { }
}
