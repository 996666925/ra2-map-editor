#!/usr/bin/env dotnet
#:property TargetFramework=net10.0
#:property PublishAot=false
using System.Globalization;
using System.Security.Cryptography;
using System.Text.Json;
using System.Text.Json.Nodes;

return VideoReport.Run(args);

static class VideoReport
{
    const double MiB = 1024 * 1024;
    static readonly JsonSerializerOptions Pretty = new() { WriteIndented = true };
    static JsonObject Read(string path) => JsonNode.Parse(File.ReadAllText(path))?.AsObject()
        ?? throw new InvalidDataException($"Expected JSON object: {path}");
    static double Number(JsonNode node, string key) => node[key]?.GetValue<double>()
        ?? throw new InvalidDataException($"Missing numeric field: {key}");
    static object Window(List<JsonObject> samples)
    {
        if (samples.Count == 0) return new { count = 0 };
        var times = samples.Select(s => Number(s, "elapsed_seconds")).ToArray();
        var values = samples.Select(s => Number(s, "private_bytes")).ToArray();
        double meanT = times.Average(), meanV = values.Average();
        double denominator = times.Sum(t => (t - meanT) * (t - meanT));
        double slope = denominator == 0 ? 0 : times.Select((t, i) => (t - meanT) * (values[i] - meanV)).Sum() / denominator;
        return new { count = samples.Count, start_seconds = times[0], end_seconds = times[^1],
            first_private_mib = values[0] / MiB, last_private_mib = values[^1] / MiB,
            min_private_mib = values.Min() / MiB, max_private_mib = values.Max() / MiB,
            last_minus_first_mib = (values[^1] - values[0]) / MiB,
            least_squares_mib_per_minute = slope * 60 / MiB };
    }
    static string Hash(string path) { using var input = File.OpenRead(path); return Convert.ToHexStringLower(SHA256.HashData(input)); }
    static double? Maximum(IEnumerable<double> values) { var array = values.ToArray(); return array.Length == 0 ? null : array.Max(); }
    static JsonObject Summarize(string root)
    {
        string reportPath = Path.Combine(root, "native-video-long", "video-long-report.json");
        string processPath = Path.Combine(root, "process-result.json"), memoryPath = Path.Combine(root, "process-memory.jsonl");
        var report = Read(reportPath); var process = Read(processPath);
        var memory = File.ReadLines(memoryPath).Where(line => !string.IsNullOrWhiteSpace(line))
            .Select(line => JsonNode.Parse(line)?.AsObject() ?? throw new InvalidDataException("Invalid memory sample")).ToList();
        if (memory.Count == 0) throw new InvalidDataException("No OS memory samples");
        if (memory.Any(item => Number(item, "pid") != Number(process, "pid")))
            throw new InvalidDataException("Memory samples do not belong to the recorded test process");
        var samples = report["samples"]?.AsArray().Select(n => n!.AsObject()).ToList() ?? [];
        var playing = samples.Where(s => s["event"]?.GetValue<string>() == "playing").ToList();
        var gaps = playing.Select(s => Number(s["snapshot"]!, "seconds") - Number(s["snapshot"]!, "frame") / 15).ToArray();
        var queues = samples.Select(s => s["snapshot"]?["output_queue"]).Where(q => q is JsonObject obj && obj.Count > 0).ToArray();
        double? Time(string name) => samples.FirstOrDefault(s => s["event"]?.GetValue<string>() == name)?["elapsed_seconds"]?.GetValue<double>();
        double? loaded = Time("loaded-paused-zero"), eof = Time("actual-eof"), released = Time("released-and-restored-shp");
        var stable = memory.Where(m => loaded.HasValue && eof.HasValue && Number(m, "elapsed_seconds") >= loaded.Value + 30 && Number(m, "elapsed_seconds") <= eof.Value).ToList();
        var after = memory.Where(m => released.HasValue && Number(m, "elapsed_seconds") >= released.Value).ToList();
        var hashes = new Dictionary<string, string>();
        foreach (string path in new[] { reportPath, processPath, memoryPath }) hashes[Path.GetRelativePath(root, path)] = Hash(path);
        return JsonSerializer.SerializeToNode(new {
            completed_native_gate = report["passed"]?.GetValue<bool>() == true && process["exit_code"]?.GetValue<int>() == 0
                && process["timed_out"]?.GetValue<bool>() == false && eof.HasValue && released.HasValue,
            scope = "One complete installed movie and one resource switch, not repeated-seek endurance or allocator/VRAM leak proof",
            pid = process["pid"]?.DeepClone(), executable_sha256 = process["sha256"]?.DeepClone(), source_sha256 = hashes,
            play_elapsed_seconds = report["play_elapsed_seconds"]?.DeepClone(), playing_samples = playing.Count,
            sampled_clock_picture_gap_seconds = new { min = gaps.Length == 0 ? (double?)null : gaps.Min(), max = Maximum(gaps) },
            all_tick_max_abs_clock_picture_gap_seconds = report["max_observed_clock_picture_gap_seconds"]?.DeepClone(),
            max_output_retained_bytes = Maximum(queues.Select(q => Number(q!, "retained_bytes"))),
            max_output_packets = Maximum(queues.Select(q => Number(q!, "packets"))),
            max_ui_pcm_capacity_bytes = Maximum(samples.Select(s => s["snapshot"]?["batch_pcm_capacity_bytes"]?.GetValue<double>() ?? 0)),
            max_underrun_device_frames = Maximum(samples.Where(s => s["snapshot"]?["device"] is JsonObject obj && obj.Count > 0)
                .Select(s => s["snapshot"]!["device"]!["underruns"]?.GetValue<double>() ?? 0)),
            memory_entire_run = Window(memory), memory_after_first_30_seconds_until_eof = Window(stable), memory_after_release = Window(after),
            peak_working_set_mib = memory.Max(m => Number(m, "peak_working_set_bytes")) / MiB,
            memory_note = "OS process private bytes include allocator and graphics runtime reserves. Sampled slope is descriptive, not a pass threshold. Queue/UI maxima are sampled; production admission enforces queue limits on every push."
        })!.AsObject();
    }
    public static int Run(string[] args)
    {
        try
        {
            if (args.SequenceEqual(new[] { "--self-test" })) return SelfTest();
            if (args.Length == 1 && args[0] is "--help" or "-h") { Console.WriteLine("Usage: dotnet run tools/preview_video_report.cs -- DIRECTORY\nSummarize a completed independent long-video run. Writes analysis.json; returns 1 for incomplete evidence.\n--self-test runs isolated positive/negative tests."); return 0; }
            if (args.Length != 1) throw new ArgumentException("Expected one run directory; use --help");
            string root = Path.GetFullPath(args[0]); var result = Summarize(root);
            string text = result.ToJsonString(Pretty) + "\n";
            File.WriteAllText(Path.Combine(root, "analysis.json"), text, new System.Text.UTF8Encoding(false));
            Console.Write(text); return result["completed_native_gate"]!.GetValue<bool>() ? 0 : 1;
        }
        catch (Exception error) { Console.Error.WriteLine($"FAILED: {error.Message}"); return 1; }
    }
    static int SelfTest()
    {
        string root = Path.Combine(Path.GetTempPath(), "preview-report-" + Guid.NewGuid().ToString("N"));
        Directory.CreateDirectory(Path.Combine(root, "native-video-long"));
        int count = 0;
        void Check(bool condition, string name) { if (!condition) throw new Exception("Self-test failed: " + name); count++; Console.WriteLine("PASS " + name); }
        void Reject(Action action, string name) { bool rejected = false; try { action(); } catch (InvalidDataException) { rejected = true; } Check(rejected, name); }
        var report = JsonNode.Parse("""{"passed":true,"samples":[{"event":"loaded-paused-zero","elapsed_seconds":0,"snapshot":{}},{"event":"playing","elapsed_seconds":30,"snapshot":{"seconds":1.05,"frame":15,"output_queue":{"retained_bytes":100,"packets":2},"device":{"underruns":3}}},{"event":"actual-eof","elapsed_seconds":90,"snapshot":{}},{"event":"released-and-restored-shp","elapsed_seconds":91,"snapshot":{}}]}""")!.AsObject();
        var process = JsonNode.Parse("""{"pid":123,"exit_code":0,"timed_out":false,"sha256":"fixture"}""")!.AsObject();
        string reportPath = Path.Combine(root, "native-video-long", "video-long-report.json"), processPath = Path.Combine(root, "process-result.json"), memoryPath = Path.Combine(root, "process-memory.jsonl");
        void Save() { File.WriteAllText(reportPath, report.ToJsonString()); File.WriteAllText(processPath, process.ToJsonString()); }
        void Memory(int pid = 123) => File.WriteAllLines(memoryPath, new[] { 0, 30, 60, 90, 92 }.Select(t => JsonSerializer.Serialize(new { pid, elapsed_seconds = t, private_bytes = (100 + t) * MiB, peak_working_set_bytes = 200 * MiB })));
        try
        {
            Save(); Memory(); var result = Summarize(root);
            Check(result["completed_native_gate"]!.GetValue<bool>(), "complete gate");
            Check(Math.Abs(result["memory_entire_run"]!["least_squares_mib_per_minute"]!.GetValue<double>() - 60) < 1e-8, "memory slope");
            Check(result["memory_after_first_30_seconds_until_eof"]!["count"]!.GetValue<int>() == 3 && result["memory_after_release"]!["count"]!.GetValue<int>() == 1, "bounded windows");
            Check(result["source_sha256"]!["process-result.json"]!.GetValue<string>() == Hash(processPath), "evidence hash");
            Check(result["max_underrun_device_frames"]!.GetValue<double>() == 3, "underruns retained");
            process["timed_out"] = true; Save(); Check(!Summarize(root)["completed_native_gate"]!.GetValue<bool>(), "timeout cannot pass");
            process["timed_out"] = false; process["exit_code"] = 7; Save(); Check(!Summarize(root)["completed_native_gate"]!.GetValue<bool>(), "failed process cannot pass");
            process["exit_code"] = 0; report["samples"]!.AsArray().RemoveAt(3); Save(); Check(!Summarize(root)["completed_native_gate"]!.GetValue<bool>(), "missing release cannot pass");
            Memory(124); Reject(() => Summarize(root), "foreign process memory rejected");
            File.WriteAllText(memoryPath, ""); Reject(() => Summarize(root), "empty memory rejected");
            Check(JsonSerializer.SerializeToNode(Window([]))!["count"]!.GetValue<int>() == 0, "empty window");
            Console.WriteLine($"{count} tests passed"); return 0;
        }
        finally { Directory.Delete(root, true); }
    }
}
