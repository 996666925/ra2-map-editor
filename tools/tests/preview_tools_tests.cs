#!/usr/bin/env dotnet
#:property TargetFramework=net10.0
#:property PublishAot=false
using System.Diagnostics;
using System.Runtime.CompilerServices;
using System.Security.Cryptography;
using System.Text.Json;

return await PreviewToolsTests.Run(args);

static class PreviewToolsTests
{
    static string Source([CallerFilePath] string source = "") => source;
    static readonly string[] Tools = ["preview_picture_fixtures.cs", "preview_vehicle_glb.cs", "preview_video_transport_fixtures.cs", "preview_video_report.cs", "preview_video_endurance.cs", "verify_p2_fa2.cs"];
    public static async Task<int> Run(string[] args)
    {
        if (args.Length == 1 && args[0] is "--help" or "-h")
        {
            Console.WriteLine("Usage: dotnet run tools/tests/preview_tools_tests.cs -- [--output NEW_DIRECTORY]\nChecks C#-only tools inventory and runs every migrated tool's isolated --self-test. Does not launch an editor or access a game installation."); return 0;
        }
        string root = Path.GetFullPath(Path.Combine(Path.GetDirectoryName(Source())!, "..", ".."));
        string? output = null;
        var results = new List<object>(); bool passed = false;
        try
        {
            if (args.Length != 0 && (args.Length != 2 || args[0] != "--output")) throw new ArgumentException("Expected --output NEW_DIRECTORY or no arguments");
            output = args.Length == 2 ? Path.GetFullPath(args[1]) : Path.Combine(root, "target", "preview-tools-tests-" + DateTime.UtcNow.ToString("yyyyMMdd-HHmmss-fff"));
            if (Path.Exists(output)) throw new IOException("Output directory already exists; refusing to overwrite test evidence");
            Directory.CreateDirectory(output);
            string toolRoot = Path.Combine(root, "tools");
            var unexpected = Directory.EnumerateFiles(toolRoot, "*", SearchOption.AllDirectories)
                .Where(path => !path.EndsWith(".cs", StringComparison.OrdinalIgnoreCase) && Path.GetFileName(path) != "README.md").ToArray();
            if (unexpected.Length != 0) throw new InvalidDataException("Non-C# files in tools: " + string.Join(", ", unexpected.Select(p => Path.GetRelativePath(root, p))));
            Console.WriteLine("PASS C#-only tools inventory");
            foreach (string tool in Tools)
            {
                string path = Path.Combine(toolRoot, tool);
                var start = new ProcessStartInfo("dotnet") { WorkingDirectory = root, UseShellExecute = false, CreateNoWindow = true, RedirectStandardOutput = true, RedirectStandardError = true };
                foreach (string arg in new[] { "run", path, "--", "--self-test" }) start.ArgumentList.Add(arg);
                using var process = new Process { StartInfo = start };
                if (!process.Start()) throw new IOException("Cannot start " + tool);
                var stdout = process.StandardOutput.ReadToEndAsync(); var stderr = process.StandardError.ReadToEndAsync();
                using var timeout = new CancellationTokenSource(TimeSpan.FromMinutes(4));
                bool timedOut = false;
                try { await process.WaitForExitAsync(timeout.Token); }
                catch (OperationCanceledException) { timedOut = true; if (!process.HasExited) process.Kill(); await process.WaitForExitAsync(); }
                string outText = await stdout, errText = await stderr;
                File.WriteAllText(Path.Combine(output, tool + ".stdout.log"), outText);
                File.WriteAllText(Path.Combine(output, tool + ".stderr.log"), errText);
                bool toolPassed = !timedOut && process.ExitCode == 0;
                using var stream = File.OpenRead(path); string hash = Convert.ToHexStringLower(SHA256.HashData(stream));
                results.Add(new { tool, passed = toolPassed, exit_code = process.ExitCode, timed_out = timedOut, sha256 = hash });
                Console.WriteLine($"{(toolPassed ? "PASS" : "FAIL")} {tool}\n{outText}{errText}");
                if (!toolPassed) throw new InvalidDataException("Tool self-test failed: " + tool);
            }
            passed = true; Console.WriteLine("PASS all six migrated tool self-tests"); return 0;
        }
        catch (Exception error) { Console.Error.WriteLine("FAILED: " + error.Message); return 1; }
        finally
        {
            if (output is not null && Directory.Exists(output) && results.Count > 0)
                File.WriteAllText(Path.Combine(output, "report.json"), JsonSerializer.Serialize(new { passed, scope = "C# tool inventory and isolated helper self-tests; not a native editor acceptance run", tools = results }, new JsonSerializerOptions { WriteIndented = true }));
        }
    }
}
