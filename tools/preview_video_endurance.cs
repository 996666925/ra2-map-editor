#!/usr/bin/env dotnet
#:property TargetFramework=net10.0
#:property PublishAot=false
using System.Diagnostics;
using System.Reflection;
using System.Security.Cryptography;
using System.Text;
using System.Text.Json;
using System.Text.Json.Nodes;

return await VideoEndurance.Run(args);

static class VideoEndurance
{
    static readonly UTF8Encoding Utf8 = new(false);
    static readonly JsonSerializerOptions Pretty = new() { WriteIndented = true };
    sealed record Options(string Executable, string Output, int Rounds, string? Fixtures, string GameDir);
    static string Hash(string path) { using var input = File.OpenRead(path); return Convert.ToHexStringLower(SHA256.HashData(input)); }
    static Options Parse(string[] args)
    {
        var values = new Dictionary<string, string>(StringComparer.OrdinalIgnoreCase);
        for (int i = 0; i < args.Length; i++)
        {
            string key = args[i].TrimStart('-').Replace("-", "").ToLowerInvariant();
            if (!args[i].StartsWith('-') || key is not ("executable" or "output" or "transportrounds" or "fixtures" or "gamedir"))
                throw new ArgumentException($"Unknown option: {args[i]}");
            if (++i >= args.Length || !values.TryAdd(key, args[i])) throw new ArgumentException($"Missing value or duplicate option: {key}");
        }
        string Required(string key) => values.TryGetValue(key, out string? value) && !string.IsNullOrWhiteSpace(value) ? value : throw new ArgumentException($"--{key} is required");
        int rounds = values.TryGetValue("transportrounds", out string? raw) ? int.Parse(raw, System.Globalization.CultureInfo.InvariantCulture) : 0;
        if (rounds is < 0 or > 200) throw new ArgumentOutOfRangeException(nameof(rounds), "Transport rounds must be 0..200");
        return new(Required("executable"), Required("output"), rounds, values.GetValueOrDefault("fixtures"),
            values.GetValueOrDefault("gamedir", @"H:\Game\Red-Alert-2-Yuris-Revenge"));
    }
    static string? ValidateFixtures(Options options)
    {
        if (options.Rounds == 0) return null;
        if (string.IsNullOrWhiteSpace(options.Fixtures)) throw new ArgumentException("Transport mode requires --fixtures");
        string root = Path.GetFullPath(options.Fixtures);
        string manifestPath = Path.Combine(root, "manifest.json");
        var manifest = JsonNode.Parse(File.ReadAllText(manifestPath))!;
        if (manifest["ready"]?.GetValue<bool>() != true || manifest["passed"]?.GetValue<bool>() != true)
            throw new InvalidDataException("Fixture verification is incomplete");
        foreach (string label in new[] { "A", "B" })
        {
            string file = Path.Combine(root, "source-" + label.ToLowerInvariant(), "seek-switch.webm");
            string? expected = manifest["sources"]?[label]?["sha256"]?.GetValue<string>();
            if (string.IsNullOrEmpty(expected) || !StringComparer.Ordinal.Equals(expected, Hash(file))) throw new InvalidDataException("Fixture hash mismatch: " + label);
            if (manifest["sources"]?[label]?["bytes"]?.GetValue<long>() is long size && new FileInfo(file).Length != size)
                throw new InvalidDataException("Fixture length mismatch: " + label);
        }
        return manifestPath;
    }
    static void CreateOutputExclusively(string output)
    {
        if (Path.Exists(output)) throw new IOException("Choose a new output directory; existing evidence must not be overwritten");
        string parent = Path.GetDirectoryName(output) ?? throw new IOException("Output needs a parent directory");
        Directory.CreateDirectory(parent);
        string staging = Path.Combine(parent, ".preview-endurance-" + Guid.NewGuid().ToString("N"));
        Directory.CreateDirectory(staging);
        try { Directory.Move(staging, output); }
        finally { if (Directory.Exists(staging)) Directory.Delete(staging); }
    }
    static void CleanEnvironment(ProcessStartInfo info)
    {
        foreach (string name in info.Environment.Keys.ToArray())
            if (name.StartsWith("RA2_EDITOR_PREVIEW_", StringComparison.OrdinalIgnoreCase)) info.Environment.Remove(name);
        info.Environment["WGPU_BACKEND"] = "dx12";
    }
    static async Task<(int Pid, int Exit, bool TimedOut, double Elapsed)> Execute(ProcessStartInfo info, string output, TimeSpan timeout)
    {
        info.UseShellExecute = false; info.CreateNoWindow = true; info.RedirectStandardOutput = true; info.RedirectStandardError = true;
        using var process = new Process { StartInfo = info };
        using var stdout = new FileStream(Path.Combine(output, "stdout.log"), FileMode.CreateNew, FileAccess.Write, FileShare.Read);
        using var stderr = new FileStream(Path.Combine(output, "stderr.log"), FileMode.CreateNew, FileAccess.Write, FileShare.Read);
        using var writer = new StreamWriter(Path.Combine(output, "process-memory.jsonl"), false, Utf8) { AutoFlush = true };
        if (!process.Start()) throw new IOException("Cannot start independent video acceptance process");
        int pid = process.Id; bool timedOut = false;
        var watch = Stopwatch.StartNew();
        Task outTask = process.StandardOutput.BaseStream.CopyToAsync(stdout), errTask = process.StandardError.BaseStream.CopyToAsync(stderr);
        try
        {
            while (!process.HasExited)
            {
                if (watch.Elapsed >= timeout) { timedOut = true; process.Kill(); break; }
                try
                {
                    process.Refresh();
                    writer.WriteLine(JsonSerializer.Serialize(new { pid, elapsed_seconds = watch.Elapsed.TotalSeconds,
                        unix_ms = DateTimeOffset.UtcNow.ToUnixTimeMilliseconds(), private_bytes = process.PrivateMemorySize64,
                        working_set_bytes = process.WorkingSet64, peak_working_set_bytes = process.PeakWorkingSet64, handles = process.HandleCount }));
                }
                catch (InvalidOperationException) when (process.HasExited) { break; }
                await Task.WhenAny(process.WaitForExitAsync(), Task.Delay(TimeSpan.FromSeconds(Math.Min(1, Math.Max(.01, (timeout - watch.Elapsed).TotalSeconds)))));
            }
        }
        finally
        {
            // Only this exact owned child is ever terminated; never search by process name.
            try { if (!process.HasExited) process.Kill(); } catch (InvalidOperationException) when (process.HasExited) { }
            await process.WaitForExitAsync();
            await Task.WhenAll(outTask, errTask);
        }
        watch.Stop(); return (pid, process.ExitCode, timedOut, watch.Elapsed.TotalSeconds);
    }
    public static async Task<int> Run(string[] args)
    {
        string? createdOutput = null;
        try
        {
            if (args.Length == 1 && args[0] is "--help" or "-h")
            {
                Console.WriteLine("Usage: dotnet run tools/preview_video_endurance.cs -- --executable EXE --output NEW_DIR [--game-dir DIR] [--transport-rounds 1..200 --fixtures DIR]\nLong mode timeout: 450s; transport: 1830s. Captures only its own child; never overwrites an existing output directory. Legacy -Executable/-Output/-TransportRounds/-Fixtures options are accepted.\n--self-test runs isolated child/validation tests without launching the editor."); return 0;
            }
            if (args.SequenceEqual(new[] { "--self-test" })) return await SelfTest();
            if (args.SequenceEqual(new[] { "--test-child-output" })) { Console.WriteLine("owned stdout"); Console.Error.WriteLine("owned stderr"); return 7; }
            if (args.SequenceEqual(new[] { "--test-child-wait" })) { await Task.Delay(TimeSpan.FromMinutes(1)); return 0; }
            Options options = Parse(args);
            string executable = Path.GetFullPath(options.Executable), output = Path.GetFullPath(options.Output);
            if (!File.Exists(executable)) throw new FileNotFoundException("Executable does not exist", executable);
            if (!Directory.Exists(options.GameDir)) throw new DirectoryNotFoundException("Game directory does not exist: " + options.GameDir);
            if (Path.Exists(output)) throw new IOException("Choose a new output directory; existing evidence must not be overwritten");
            string? manifest = ValidateFixtures(options);
            string executableHash = Hash(executable), mode = options.Rounds > 0 ? "independent-video-seek-source-endurance" : "independent-installed-long-video";
            CreateOutputExclusively(output); createdOutput = output;
            string? fixtureHash = manifest is null ? null : Hash(manifest);
            if (manifest is not null) File.Copy(manifest, Path.Combine(output, "fixture-manifest.json"));
            var info = new ProcessStartInfo(executable) { WorkingDirectory = Environment.CurrentDirectory };
            foreach (string arg in new[] { "--game-dir", Path.GetFullPath(options.GameDir), "--smoke-test", "--smoke-output", output }) info.ArgumentList.Add(arg);
            CleanEnvironment(info);
            if (options.Rounds > 0)
            {
                info.Environment["RA2_EDITOR_PREVIEW_VIDEO_TRANSPORT_ROUNDS"] = options.Rounds.ToString(System.Globalization.CultureInfo.InvariantCulture);
                info.Environment["RA2_EDITOR_PREVIEW_VIDEO_TRANSPORT_FIXTURES"] = Path.GetFullPath(options.Fixtures!);
            }
            else info.Environment["RA2_EDITOR_PREVIEW_VIDEO_LONG"] = "1";
            var run = await Execute(info, output, TimeSpan.FromSeconds(options.Rounds > 0 ? 1830 : 450));
            string text = JsonSerializer.Serialize(new { mode, requested_rounds = options.Rounds, fixture_manifest_sha256 = fixtureHash,
                pid = run.Pid, exit_code = run.Exit, timed_out = run.TimedOut, elapsed_seconds = run.Elapsed,
                executable, sha256 = executableHash, memory_file = "process-memory.jsonl",
                scope = "Actual OS process private/working bytes sampled once per second; does not isolate driver VRAM or prove absence of all leaks" }, Pretty);
            File.WriteAllText(Path.Combine(output, "process-result.json"), text + "\n", Utf8); Console.WriteLine(text);
            return run.TimedOut ? 124 : run.Exit;
        }
        catch (Exception error)
        {
            if (createdOutput is not null) File.WriteAllText(Path.Combine(createdOutput, "runner-error.json"), JsonSerializer.Serialize(new { passed = false, error = error.ToString() }, Pretty), Utf8);
            Console.Error.WriteLine("FAILED: " + error.Message); return 1;
        }
    }
    static ProcessStartInfo Self(string argument)
    {
        var info = new ProcessStartInfo(Environment.ProcessPath!);
        if (string.Equals(Path.GetFileNameWithoutExtension(Environment.ProcessPath), "dotnet", StringComparison.OrdinalIgnoreCase)) info.ArgumentList.Add(Assembly.GetExecutingAssembly().Location);
        info.ArgumentList.Add(argument); return info;
    }
    static async Task<int> SelfTest()
    {
        string temp = Path.GetFullPath(Path.Combine(Path.GetTempPath(), "preview-endurance-" + Guid.NewGuid().ToString("N")));
        Directory.CreateDirectory(temp); int count = 0;
        void Check(bool ok, string name) { if (!ok) throw new Exception("Self-test failed: " + name); count++; Console.WriteLine("PASS " + name); }
        void Reject(Action action, string name) { bool rejected = false; try { action(); } catch (ArgumentException) { rejected = true; } catch (InvalidDataException) { rejected = true; } Check(rejected, name); }
        try
        {
            string existing = Path.Combine(temp, "existing"); Directory.CreateDirectory(existing);
            string sentinel = Path.Combine(existing, "keep"); File.WriteAllText(sentinel, "unchanged");
            bool refused = false; try { CreateOutputExclusively(existing); } catch (IOException) { refused = true; }
            Check(refused && File.ReadAllText(sentinel) == "unchanged" && Directory.GetFiles(existing).Length == 1, "existing evidence remains untouched");
            var options = Parse(["-Executable", "a.exe", "-Output", "space dir", "-TransportRounds", "50", "-Fixtures", temp]);
            Check(options.Rounds == 50 && options.Output == "space dir", "legacy options");
            Check(Parse(["--executable", "a", "--output", "b", "--transport-rounds", "200"]).Rounds == 200, "kebab options");
            Reject(() => Parse(["--executable", "a", "--output", "b", "--transport-rounds", "201"]), "round bound");
            Reject(() => Parse(["--executable", "a", "--output", "b", "--output", "c"]), "duplicate rejected");
            Reject(() => ValidateFixtures(options with { Fixtures = null }), "missing fixtures rejected");
            foreach (string label in new[] { "a", "b" }) { Directory.CreateDirectory(Path.Combine(temp, "source-" + label)); File.WriteAllText(Path.Combine(temp, "source-" + label, "seek-switch.webm"), label); }
            var fixture = new JsonObject { ["ready"] = true, ["passed"] = true, ["sources"] = new JsonObject() };
            foreach (string label in new[] { "A", "B" }) fixture["sources"]![label] = new JsonObject { ["sha256"] = Hash(Path.Combine(temp, "source-" + label.ToLowerInvariant(), "seek-switch.webm")), ["bytes"] = 1 };
            string manifest = Path.Combine(temp, "manifest.json"); File.WriteAllText(manifest, fixture.ToJsonString());
            Check(ValidateFixtures(options) == manifest, "verified fixture accepted");
            fixture["sources"]!["A"]!["sha256"] = "wrong"; File.WriteAllText(manifest, fixture.ToJsonString()); Reject(() => ValidateFixtures(options), "corrupt fixture rejected");
            fixture["passed"] = false; File.WriteAllText(manifest, fixture.ToJsonString()); Reject(() => ValidateFixtures(options), "unverified fixture rejected");
            var info = Self("--test-child-output"); info.Environment["RA2_EDITOR_PREVIEW_FAKE"] = "remove"; info.Environment["RA2_EDITOR_PREVIEW_fake"] = "remove"; CleanEnvironment(info);
            Check(!info.Environment.Keys.Any(k => k.StartsWith("RA2_EDITOR_PREVIEW_", StringComparison.OrdinalIgnoreCase)) && info.Environment["WGPU_BACKEND"] == "dx12", "child environment isolated");
            string exited = Path.Combine(temp, "exit"); Directory.CreateDirectory(exited); var run = await Execute(info, exited, TimeSpan.FromSeconds(15));
            Check(run.Exit == 7 && !run.TimedOut && File.ReadAllText(Path.Combine(exited, "stdout.log")).Contains("owned stdout") && File.ReadAllText(Path.Combine(exited, "stderr.log")).Contains("owned stderr"), "child exit and both logs preserved");
            Check(File.ReadAllLines(Path.Combine(exited, "process-memory.jsonl")).All(line => JsonNode.Parse(line)!["pid"]!.GetValue<int>() == run.Pid), "memory belongs to owned child");
            string timeout = Path.Combine(temp, "timeout"); Directory.CreateDirectory(timeout); var timed = await Execute(Self("--test-child-wait"), timeout, TimeSpan.FromSeconds(.4));
            Check(timed.TimedOut && timed.Exit != 0 && timed.Elapsed < 10, "owned child timeout and cleanup");
            Console.WriteLine($"{count} tests passed"); return 0;
        }
        finally
        {
            string parent = Path.GetFullPath(Path.GetTempPath());
            if (!temp.StartsWith(Path.TrimEndingDirectorySeparator(parent) + Path.DirectorySeparatorChar, StringComparison.OrdinalIgnoreCase)) throw new IOException("Unsafe temporary cleanup");
            Directory.Delete(temp, true);
        }
    }
}
