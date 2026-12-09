#!/usr/bin/env dotnet
#:property TargetFramework=net10.0
#:property PublishAot=false
#:include lib/Verification.cs
using System.Text;
using System.Text.Json.Nodes;
using static V;

return V.Guard(() => P5.Run(args));
static class P5
{
    public static int Run(string[] args)
    {
        var a = new Cli(args, "Real subprocess audit of the headless CLI.", "game-dir", "maps output exe");
        if (a.Help)
            return 0;
        var game = a.Path("game-dir");
        var maps = a.Path("maps", "target/p5-compatibility");
        var output = a.Path("output", "target/p5-cli");
        var exe = a.Path("exe", "target/debug/ra2-map-editor.exe");
        Directory.CreateDirectory(output);
        var source = Path.Combine(maps, "compat-TEMPERATE.map");
        var original = HashFile(source);
        var profile = Path.Combine(output, "profile.json");
        Write(profile, Obj("version", 1, "name", "CLI audit", "schema", "vera20k-pinned-yr-v1", "game_dir", Path.GetRelativePath(output, game)));
        var preset = Path.Combine(output, "preset.json");
        Write(preset, Obj("version", 1, "profile", "profile.json", "output", "preset-output", "max_edge", 256));
        var cases = new JsonArray();
        JsonNode? RunCase(string name, string command, int expected, bool report, params string[] options)
        {
            var path = Path.Combine(output, name + ".json");
            var cmd = new List<string>
            {
                command,
                "--preset",
                preset
            };
            cmd.AddRange(options);
            if (report)
                cmd.AddRange(new[] { "--report", path });
            var result = V.Run(exe, cmd, Path.GetDirectoryName(exe), 60);
            File.WriteAllBytes(Path.Combine(output, name + ".stdout.log"), result.Out);
            File.WriteAllBytes(Path.Combine(output, name + ".stderr.log"), result.Err);
            Require(result.Code == expected, $"{name}: exit {result.Code}, expected {expected}: {Encoding.UTF8.GetString(result.Err)}");
            cases.Add(Obj("case", name, "exit_code", result.Code, "passed", true, "report", report ? path : null));
            return report ? Read(path) : null;
        }

        var valid = RunCase("validate", "validate", 0, true, source);
        Require(B(valid, "passed") && !string.IsNullOrEmpty(S(valid, "profile.resources")), "Validation resources missing");
        var mixed = RunCase("batch", "validate", 2, true, source, Path.Combine(output, "missing.map"));
        Require(A(mixed, "maps").Count() == 2 && B(mixed, "maps.0.passed") && !B(mixed, "maps.1.passed"), "Mixed batch result differs");
        var exported = RunCase("export", "export", 0, true, "--overwrite", "--max-edge", "512", source);
        Require(I(exported, "preset.max_edge") == 512, "CLI max edge override ignored");
        var png = File.ReadAllBytes(S(exported, "maps.0.output"));
        Require(png.AsSpan(0, 8).SequenceEqual(new byte[] { 137, 80, 78, 71, 13, 10, 26, 10 }) && Math.Max(System.Buffers.Binary.BinaryPrimitives.ReadInt32BigEndian(png.AsSpan(16)), System.Buffers.Binary.BinaryPrimitives.ReadInt32BigEndian(png.AsSpan(20))) == 512, "Invalid exported PNG");
        var published = RunCase("publish", "publish", 0, true, "--overwrite", Path.Combine(maps, "compat-SNOW.map"));
        var map = S(published, "maps.0.output");
        var sidecar = Read(map + ".yr-editor.json");
        Require(Encoding.Latin1.GetString(File.ReadAllBytes(map)).Contains("[PreviewPack]") && Eq(Get(sidecar, "resource_profile"), Get(published, "profile")), "Published map or profile differs");
        RunCase("no-overwrite", "publish", 2, true, Path.Combine(maps, "compat-SNOW.map"));
        RunCase("duplicate-stems", "publish", 1, false, "--output", Path.Combine(output, "duplicates"), source, Path.Combine(maps, "a", Path.GetFileName(source)));
        RunCase("input-report", "validate", 1, false, "--report", source, source);
        RunCase("output-report", "export", 1, false, "--report", Path.Combine(output, "preset-output", "compat-TEMPERATE.png"), source);
        RunCase("input-publish", "publish", 1, false, "--overwrite", "--output", maps, source);
        var missing = Path.Combine(output, "missing-resource.map");
        var text = Encoding.Latin1.GetString(File.ReadAllBytes(source));
        int at = text.IndexOf("[Basic]", StringComparison.Ordinal);
        Require(at >= 0, "Missing Basic section");
        File.WriteAllBytes(missing, Encoding.Latin1.GetBytes(text.Insert(at + 7, "\nBrief=EDITOR_AUDIT_MISSING_MEDIA")));
        var dep = RunCase("missing-dependency", "validate", 2, true, missing);
        Require(!B(dep, "maps.0.dependencies.passed"), "Missing dependency was accepted");
        RunCase("skip-dependency", "validate", 0, true, "--no-dependencies", missing);
        Require(HashFile(source) == original, "Input changed");
        Write(Path.Combine(output, "audit.json"), Obj("passed", true, "source_sha256_unchanged", original, "cases", cases, "verifier_sources", ToolSources(V.Self())));
        Console.WriteLine(Path.Combine(output, "audit.json"));
        return 0;
    }
}
