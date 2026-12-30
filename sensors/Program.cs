// Thermal Eye sensor helper.
//
// LibreHardwareMonitor is the only maintained library that knows the register
// layouts of current CPUs, Super I/O chips and DIMM sensors, and it is .NET, so
// this small process owns the hardware access. Everything else is Rust.
//
// Streams newline-delimited JSON into a named pipe created by the UI. It runs
// elevated, so it deliberately reads nothing from the pipe: the only input it
// takes is its command line. It exits as soon as the UI goes away.
using System.IO.Pipes;
using System.Security.Principal;
using System.Text;
using System.Text.Json;
using LibreHardwareMonitor.Hardware;

return Helper.Run(args);

static class Helper
{
    public static int Run(string[] args)
    {
        string? Arg(string name)
        {
            int i = Array.IndexOf(args, name);
            return i >= 0 && i + 1 < args.Length ? args[i + 1] : null;
        }

        if (args.Contains("--register-task")) return TaskSetup.Register();
        if (args.Contains("--unregister-task")) return TaskSetup.Unregister();
        if (Arg("--dump") is { } dumpPath) return Dump(dumpPath);
        if (Arg("--record") is { } recordPath) return Record(recordPath, int.TryParse(Arg("--seconds"), out var s) ? s : 60);
        if (Arg("--pipe") is not { } pipeName) return 2;
        int interval = int.TryParse(Arg("--interval"), out var ms) ? Math.Clamp(ms, 250, 10000) : 1000;

        // Anonymous: whoever owns the pipe must not be able to borrow this
        // process's elevated identity.
        using var pipe = new NamedPipeClientStream(
            ".", pipeName, PipeDirection.Out, PipeOptions.None, TokenImpersonationLevel.Anonymous);
        try { pipe.Connect(15000); }
        catch (Exception e) when (e is TimeoutException or IOException) { return 3; }
        try
        {
            var reader = new Reader();
            var computer = Open(reader);
            try { Stream(pipe, computer, reader, interval); }
            finally { computer.Close(); }
        }
        catch (Exception e) when (pipe.IsConnected)
        {
            // This process is elevated, so it reports through the pipe and leaves
            // writing files to the UI. See src/logfile.rs.
            Report(pipe, $"{e.GetType().Name}: {e.Message}");
            return 1;
        }
        catch (Exception) { }                 // UI closed the pipe.
        return 0;
    }

    static void Report(Stream pipe, string message)
    {
        var buffer = new MemoryStream();
        using (var json = new Utf8JsonWriter(buffer))
        {
            json.WriteStartObject();
            json.WriteString("t", "log");
            json.WriteString("message", message);
            json.WriteEndObject();
        }
        buffer.WriteByte((byte)'\n');
        try { pipe.Write(buffer.GetBuffer(), 0, (int)buffer.Length); pipe.Flush(); }
        catch (IOException) { }
    }

    static Computer Open(Reader reader)
    {
        // One kind at a time, so that hardware the library trips over costs only its own
        // kind. This is the library's own order: Intel graphics are found through the CPU.
        void Enable(string kind, Action enable)
        {
            try { enable(); }
            catch (Exception e)
            {
                reader.AddProblem(kind, $"No {kind} sensors, looking for them failed: {e.GetType().Name}: {e.Message}");
            }
        }

        var computer = new Computer();
        computer.Open();
        Enable("motherboard", () => computer.IsMotherboardEnabled = true);
        Enable("CPU", () => computer.IsCpuEnabled = true);
        Enable("memory", () => computer.IsMemoryEnabled = true);
        Enable("graphics", () => computer.IsGpuEnabled = true);
        // This waits for every drive to answer. The rest goes on without one that won't.
        var drives = Task.Run(() => Enable("drive", () => computer.IsStorageEnabled = true));
        if (!drives.Wait(30_000)) reader.AddProblem("drives", "The drives take more than 30 seconds to answer");
        return computer;
    }

    static IEnumerable<IHardware> Flatten(IEnumerable<IHardware> list) =>
        list.SelectMany(h => new[] { h }.Concat(Flatten(h.SubHardware)));

    static void Stream(Stream pipe, Computer computer, Reader reader, int interval, int maxFrames = int.MaxValue)
    {
        bool admin = new WindowsPrincipal(WindowsIdentity.GetCurrent()).IsInRole(WindowsBuiltInRole.Administrator);
        var buffer = new MemoryStream(32 * 1024);
        string? signature = null;

        // Loads and power are counted from the previous reading, so the first one is no use.
        reader.Read(computer.Hardware);
        reader.AwaitDrives();

        var clock = System.Diagnostics.Stopwatch.StartNew();
        long next = 0;
        for (int frame = 0; frame < maxFrames; frame++)
        {
            var readings = reader.Read(computer.Hardware);
            while (reader.Problems.TryDequeue(out var problem)) Report(pipe, problem);

            var currentSignature = string.Join('|', readings.SelectMany(r => r.Sensors).Select(s => s.Identifier));

            buffer.SetLength(0);
            using (var json = new Utf8JsonWriter(buffer))
            {
                if (currentSignature != signature)
                {
                    signature = currentSignature;
                    WriteSchema(json, admin, readings);
                    json.Flush();
                    buffer.WriteByte((byte)'\n');
                    json.Reset();
                }
                WriteValues(json, readings);
            }
            buffer.WriteByte((byte)'\n');
            pipe.Write(buffer.GetBuffer(), 0, (int)buffer.Length);
            pipe.Flush();

            next += interval;
            long wait = next - clock.ElapsedMilliseconds;
            if (wait > 0) Thread.Sleep((int)wait);
            else next = clock.ElapsedMilliseconds;   // Fell behind (e.g. resumed from sleep).
        }
    }

    static void WriteSchema(Utf8JsonWriter json, bool admin, List<Reading> readings)
    {
        json.WriteStartObject();
        json.WriteString("t", "schema");
        json.WriteBoolean("admin", admin);
        json.WriteStartArray("hardware");
        foreach (var h in readings.Select(r => r.Device))
        {
            json.WriteStartObject();
            json.WriteString("id", h.Identifier.ToString());
            json.WriteString("name", h.Name);
            json.WriteString("type", h.HardwareType.ToString());
            json.WriteEndObject();
        }
        json.WriteEndArray();
        json.WriteStartArray("sensors");
        foreach (var s in readings.SelectMany(r => r.Sensors))
        {
            json.WriteStartObject();
            json.WriteString("id", s.Identifier.ToString());
            json.WriteString("hw", s.Hardware.Identifier.ToString());
            json.WriteString("name", s.Name);
            json.WriteString("kind", s.SensorType.ToString());
            json.WriteEndObject();
        }
        json.WriteEndArray();
        json.WriteEndObject();
    }

    static void WriteValues(Utf8JsonWriter json, List<Reading> readings)
    {
        json.WriteStartObject();
        json.WriteString("t", "values");
        json.WriteStartArray("v");
        foreach (var value in readings.SelectMany(r => r.Values))
        {
            if (value is float v && float.IsFinite(v)) json.WriteNumberValue(MathF.Round(v, 2));
            else json.WriteNullValue();
        }
        json.WriteEndArray();
        json.WriteEndObject();
    }

    // Development: captures the same stream to a file, for `thermal-eye --replay <file>`.
    static int Record(string path, int seconds)
    {
        using var file = File.Create(path);
        var reader = new Reader();
        var computer = Open(reader);
        try { Stream(file, computer, reader, 1000, seconds); }
        finally { computer.Close(); }
        return 0;
    }

    // Diagnostic: `thermal-eye-sensors --dump <file>` lists everything the library sees.
    static int Dump(string path)
    {
        using var w = new StreamWriter(path, false, new UTF8Encoding(false));
        var reader = new Reader();
        var computer = Open(reader);
        var hardware = Flatten(computer.Hardware).ToList();
        foreach (var h in hardware) reader.Update(h);
        Thread.Sleep(1500);
        foreach (var h in hardware) reader.Update(h);
        foreach (var h in hardware)
        {
            w.WriteLine($"[{h.HardwareType}] {h.Name} id={h.Identifier}");
            foreach (var s in h.Sensors)
                w.WriteLine($"  {s.SensorType,-12} {s.Name,-36} {s.Value?.ToString("0.##") ?? "null"}  id={s.Identifier}");
        }
        foreach (var problem in reader.Problems) w.WriteLine(problem);
        computer.Close();
        return 0;
    }
}
