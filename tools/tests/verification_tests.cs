#!/usr/bin/env dotnet
#:property TargetFramework=net10.0-windows
#:property UseWindowsForms=true
#:property PublishAot=false
#:package NAudio@2.2.1
#:package MathNet.Numerics@5.0.0
#:include ../lib/Verification.cs
#:include ../lib/Audio.cs
#:include ../lib/Desktop.cs
#:include ../lib/GpuChecks.cs
#:include ../lib/MediaWindow.cs
#:include ../lib/MediaChecks.cs
#:include ../lib/SaveRestore.cs
#:include ../lib/LanChecks.cs
#:include ../lib/UiChecks.cs
using System.Reflection;
using System.Text.Json.Nodes;
using static V;

return V.Guard(() => Tests.Run());
static class Tests
{
    static int count;
    static void Check(bool condition, string name)
    {
        Require(condition, name);
        count++;
        Console.WriteLine("PASS " + name);
    }

    static void Reject(Action action, string name)
    {
        bool rejected = false;
        try
        {
            action();
        }
        catch (InvalidDataException)
        {
            rejected = true;
        }

        Check(rejected, name);
    }

    static object Call(Type type, string method, params object[] args)
    {
        try
        {
            return type.GetMethod(method, BindingFlags.Static | BindingFlags.NonPublic)!.Invoke(null, args)!;
        }
        catch (TargetInvocationException e)
        {
            throw e.InnerException!;
        }
    }

    public static int Run()
    {
        var temp = Path.Combine(Path.GetTempPath(), "ra2-tools-tests-" + Guid.NewGuid().ToString("N"));
        Directory.CreateDirectory(temp);
        try
        {
            var obj = Obj("i", 1, "l", long.MaxValue, "d", 1.25, "b", true, "a", new[] { 4, 5 });
            Check(I(obj, "i") == 1 && N(obj, "d") == 1.25 && B(obj, "b") && I(obj, "a.-1") == 5, "JSON typed and parsed numeric access");
            Check(Eq(Node(new[] { 1, 2 }), JsonNode.Parse("[1.0,2]")), "JSON structural numeric equality");
            bool failed = false;
            try
            {
                new Cli(new[] { "--missing" }, "test", "client");
            }
            catch (InvalidDataException)
            {
                failed = true;
            }

            Check(failed, "unknown CLI options fail");
            failed = false;
            try
            {
                new Cli(Array.Empty<string>(), "test", "client");
            }
            catch (InvalidDataException)
            {
                failed = true;
            }

            Check(failed, "required CLI options fail");
            Reject(() => B(new JsonObject(), "input_locked"), "missing boolean cannot masquerade as false");
            Reject(() => I(Obj("tick", 30.5), "tick"), "fractional receipt tick is rejected");
            Reject(() => I(JsonValue.Create(double.NaN)), "non-finite receipt tick is rejected");
            Reject(() => new Cli(new[] { "--client", "--typo" }, "test", "client"), "option cannot consume another option as its value");
            var sourceEntry = Path.Combine(temp, "entry.cs");
            var sourceHelper = Path.Combine(temp, "helper.cs");
            File.WriteAllText(sourceEntry, "#:include helper.cs\n");
            File.WriteAllText(sourceHelper, "// implementation v1");
            var sourceHashes = ToolSources(sourceEntry);
            Check(sourceHashes.Count == 2 && S(sourceHashes["helper.cs"]) == HashFile(sourceHelper), "verifier fingerprints include shared implementation");
            File.WriteAllText(sourceHelper, "// implementation v2");
            Check(sourceHashes.ToJsonString() != ToolSources(sourceEntry).ToJsonString(), "shared implementation changes invalidate verifier fingerprint");
            Check(!MediaChecks.EvaObserved(new[] { new JsonObject(), Obj("eva_active", false) }), "optional EVA metadata does not assert playback");
            Check(MediaChecks.EvaObserved(new[] { new JsonObject(), Obj("eva_active", true, "eva_event", "SdkEva") }), "EVA observation accepts optional earlier rows and case-insensitive event");
            Processes(temp);
            var raw = new byte[800 * 600 * 4];
            for (int i = 0; i < raw.Length; i += 4)
            {
                raw[i] = 40;
                raw[i + 1] = 60;
                raw[i + 2] = 80;
                raw[i + 3] = 255;
            }

            var png = Path.Combine(temp, "pixel.png");
            Png(png, raw, 800, 600, 3200);
            using (var bmp = new System.Drawing.Bitmap(png))
            {
                var p = bmp.GetPixel(20, 20);
                Check(p.R == 80 && p.G == 60 && p.B == 40 && p.A == 255, "BGRA PNG channel conversion and CRC");
            }

            var before = Obj("tick", 46, "wall_ms", 100, "game_speed", 2, "input_locked", true, "scenario_timer", Obj("remaining", 200), "messages", new[] { new { text = "SDK pause start" } });
            var after = Obj("tick", 61, "wall_ms", 2100, "game_speed", 2, "input_locked", true, "scenario_timer", Obj("remaining", 185), "messages", new[] { new { text = "SDK pause resumed" } });
            var current = Obj("tick", 91, "game_speed", 2, "input_locked", false, "cursor_depth", 0, "scenario_timer", Obj("remaining", 155));
            var opening = Obj("clock_domain", "ordinary wall-clock frame pacing and audio service", "exact_steps", new int[0], "observations", new[] { before, after }, "current", current, "saw_lock", true, "saw_unlock", true, "unlocked_arrow_probe", Obj("press_admitted", true, "release_cleared", true), "unlocked_mouse_probe", Obj("capture_released", true, "released_buttons_admit_right_pan", true));
            var receipt = Obj("surface", Obj("width", 800, "height", 600, "row_stride", 3200, "pixel_layout", "BGRA8"), "frame", Obj("sha256", Hash(raw)), "opening", opening);
            File.WriteAllBytes(Path.Combine(temp, "frame.bgra"), raw);
            Write(Path.Combine(temp, "capture.json"), receipt);
            var pause = (JsonObject)Call(typeof(GpuChecks), "Pause", temp);
            Check(Passed((JsonObject)Get(pause, "checks")!) && N(pause, "wall_gap_ms") == 2000, "scene pause authored timeline and input recovery");
            var radarReceipt = (JsonObject)receipt.DeepClone();
            var radarOpening = (JsonObject)Required(radarReceipt, "opening");
            JsonObject RadarRow(int tick, int wall, int remaining, string message, bool locked = true) => Obj("tick", tick, "wall_ms", wall, "game_speed", 2, "input_locked", locked, "scenario_timer", Obj("remaining", remaining), "messages", new[] { new { text = message } }, "camera", Obj("evidence", "preserve full observation"));
            var radarBefore = RadarRow(46, 0, 500, "SDK radar start");
            var radarAfter = RadarRow(241, 3200, 305, "SDK radar finished");
            var radarRows = new JsonArray(radarBefore);
            for (int i = 0; i < 4; i++)
                radarRows.Add(RadarRow(46, 100 + i * 800, 500, "SDK movie cue " + "ABCD"[i]));
            radarRows.Add(radarAfter);
            radarRows.Add(RadarRow(301, 4200, 245, "unlocked", false));
            radarOpening["observations"] = radarRows;
            radarOpening["current"] = Obj("tick", 301, "scenario_timer", Obj("remaining", 245), "input_locked", false, "cursor_depth", 0);
            radarOpening["radar_display"] = Obj("phase", "Idle");
            ((JsonObject)Required(radarOpening, "unlocked_arrow_probe"))["custom_binding"] = false;
            Write(Path.Combine(temp, "capture.json"), radarReceipt);
            var radarFacts = (JsonObject)Call(typeof(GpuChecks), "Radar", temp, "Radar movie admitted: A01_P01e.BIK, source=movmd03.mix, pause=true", true);
            Check(Passed((JsonObject)Required(radarFacts, "checks")), "radar pause authored clock and independent video cues");
            Check(Eq(Required(radarFacts, "before"), radarBefore) && Eq(Required(radarFacts, "after"), radarAfter) && Get(radarFacts, "subtitle_cues.0.camera.evidence") != null, "radar report retains complete observations and subtitle evidence");
            ((JsonObject)Get(receipt, "opening.current.scenario_timer")!)["remaining"] = 156;
            Write(Path.Combine(temp, "capture.json"), receipt);
            pause = (JsonObject)Call(typeof(GpuChecks), "Pause", temp);
            Check(!B(pause, "checks.normal_logic_and_timer_continue"), "scene pause rejects changed timer");
            raw[0] ^= 1;
            File.WriteAllBytes(Path.Combine(temp, "frame.bgra"), raw);
            failed = false;
            try
            {
                Call(typeof(GpuChecks), "Pause", temp);
            }
            catch (InvalidDataException)
            {
                failed = true;
            }

            Check(failed, "GPU hash mismatch fails closed");
            raw[0] ^= 1;
            receipt["opening"] = Obj("current", Obj("tick", 75, "game_speed", 2, "input_locked", true), "saw_lock", true);
            Write(Path.Combine(temp, "capture.json"), receipt);
            File.WriteAllBytes(Path.Combine(temp, "frame.bgra"), raw);
            var chrono = GpuChecks.Chrono(temp, 75, false);
            Check(N(chrono, "mean_brightness") == 60 && N(chrono, "white_fraction") == 0, "chrono region brightness");
            for (int y = 50; y < 540; y++)
                for (int x = 20; x < 610; x++)
                {
                    int p = (y * 800 + x) * 4;
                    raw[p] = raw[p + 1] = raw[p + 2] = 255;
                }

            ((JsonObject)Get(receipt, "frame")!)["sha256"] = Hash(raw);
            Write(Path.Combine(temp, "capture.json"), receipt);
            File.WriteAllBytes(Path.Combine(temp, "frame.bgra"), raw);
            chrono = GpuChecks.Chrono(temp, 75, false);
            Check(N(chrono, "white_fraction") == 1 && N(chrono, "chrome_white_fraction") == 0, "chrono preserves chrome outside tactical viewport");
            var tone = Enumerable.Range(0, 16000).Select(i => 0.25 * Math.Sin(2 * Math.PI * 440 * i / 8000)).ToArray();
            var result = Audio.Tone(tone, 8000, 440, 1);
            Check(B(result, "passed") && N(result, "dominant_seconds") == 2 && Math.Abs(N(result, "peak_window_rms") - Math.Sqrt(0.03125)) < 1e-8, "100ms FFT tone detection");
            Check(!B(Audio.Tone(tone, 8000, 880, 0.1), "passed"), "tone detector rejects wrong frequency");
            Check(!B(Audio.Tone(new double[99], 8000, 440, 0.1), "passed"), "tone detector rejects incomplete windows");
            uint seed = 7;
            var reference = Enumerable.Range(0, 24000).Select(_ =>
            {
                seed = unchecked(seed * 1664525 + 1013904223);
                return (seed / (double)uint.MaxValue - 0.5) * 0.4;
            }).ToArray();
            var signal = new double[reference.Length + 2560];
            reference.CopyTo(signal, 1280);
            var packets = new JsonArray(Obj("sample_start", 0, "count", signal.Length, "capture_start_perf_counter", 1000));
            var match = Audio.Match(signal, reference, packets, 8000, 0.256, 1.28);
            Check(N(match, "absolute_correlation") > 0.99999 && Math.Abs(N(match, "recorded_sample_seconds") - 0.416) < 1e-9 && Math.Abs(N(match, "match_start_perf_counter") - 1000.416) < 1e-8, "waveform correlation and packet timestamps");
            var spectrum = Audio.Match(signal, reference, packets, 8000, 0.256, 1.28, true);
            Check(N(spectrum, "correlation") > 0.99999 && Math.Abs(N(spectrum, "recorded_sample_seconds") - 0.416) < 1e-9, "spectral fingerprint and packet timestamps");
            var fontBytes = new byte[28 + 131072 + 9];
            System.Buffers.Binary.BinaryPrimitives.WriteUInt32LittleEndian(fontBytes, 0x546E6F66);
            System.Buffers.Binary.BinaryPrimitives.WriteUInt32LittleEndian(fontBytes.AsSpan(8), 1);
            System.Buffers.Binary.BinaryPrimitives.WriteUInt32LittleEndian(fontBytes.AsSpan(12), 8);
            System.Buffers.Binary.BinaryPrimitives.WriteUInt32LittleEndian(fontBytes.AsSpan(24), 9);
            System.Buffers.Binary.BinaryPrimitives.WriteUInt16LittleEndian(fontBytes.AsSpan(28 + 'A' * 2), 1);
            int at = 28 + 131072;
            fontBytes[at] = 4;
            for (int i = 0; i < 8; i++)
                fontBytes[at + i + 1] = (byte)(i is 0 or 3 ? 0xf0 : 0x90);
            var fontPath = Path.Combine(temp, "test.fnt");
            File.WriteAllBytes(fontPath, fontBytes);
            var font = new GameFont(fontPath);
            var mask = new bool[12, 9];
            for (int y = 0; y < 8; y++)
                for (int x = 0; x < 4; x++)
                    mask[y + 2, x + 3] = (fontBytes[at + y + 1] & (128 >> x)) != 0;
            Check(font.Find(mask, "A") && !font.Find(new bool[12, 9], "A"), "production font bitmap exact positive and blank negative");
            var scaled = new bool[9, 4];
            for (int y = 0; y < 9; y++)
                for (int x = 0; x < 4; x++)
                {
                    int sy = Math.Clamp((int)Math.Floor((y + 0.5) / (736.0 / 600)), 0, 7), sx = Math.Clamp((int)Math.Floor((x + 0.5) / (736.0 / 600)), 0, 3);
                    scaled[y, x] = (fontBytes[at + sy + 1] & (128 >> sx)) != 0;
                }

            Check(font.Isolated(scaled, "A"), "scaled font shape overlap");
            var facts = MediaWindow.Observe(Enumerable.Repeat((byte)0, 1000 * 736 * 4).ToArray(), "movie", null, null);
            Check(!B(facts, "game") && !B(facts, "movie_candidate") && I(facts, "subtitle_white_pixels") == 0, "movie pixel detector blank control");
            Terrain(temp);
            More(temp);
            var cwd = Path.GetDirectoryName(Path.GetDirectoryName(Path.GetDirectoryName(V.Self())))!;
            I18n(Path.Combine(cwd, "tools", "check_i18n.cs"), temp);
            Console.WriteLine($"{count} checks passed; no game client launched, no desktop or audio device accessed.");
            return 0;
        }
        finally
        {
            var full = Path.GetFullPath(temp);
            Require(Path.GetDirectoryName(full) == Path.GetFullPath(Path.GetTempPath()).TrimEnd(Path.DirectorySeparatorChar), "Unsafe test cleanup target");
            Directory.Delete(full, true);
        }
    }

    static void Processes(string temp)
    {
        string shell = Path.Combine(Environment.GetFolderPath(Environment.SpecialFolder.System), "WindowsPowerShell", "v1.0", "powershell.exe");
        string script = Path.Combine(temp, "child.ps1");
        File.WriteAllText(script, "[Console]::Out.Write(('a' * 131072)); [Console]::Error.Write(('b' * 131072)); exit 0");
        string[] args =
        {
            "-NoProfile",
            "-NonInteractive",
            "-ExecutionPolicy",
            "Bypass",
            "-File",
            script
        };
        var result = V.Run(shell, args, timeout: 20);
        Check(result.Code == 0 && result.Out.Length == 131072 && result.Err.Length == 131072, "subprocess drains simultaneous stdout and stderr without deadlock");
        string log = Path.Combine(temp, "early-exit.log");
        using (var child = new LoggedClient(shell, temp, log, args))
            Require(child.Process.WaitForExit(20000), "Test subprocess did not exit");
        Check(File.ReadAllBytes(log).Length == 262144, "early child exit still flushes logs on dispose");
        File.WriteAllText(script, "[Console]::Out.Write('before-timeout'); Start-Sleep -Seconds 30");
        bool timedOut = false;
        log = Path.Combine(temp, "timeout.log");
        try
        {
            V.Run(shell, args, timeout: 2, log: log);
        }
        catch (TimeoutException)
        {
            timedOut = true;
        }

        Check(timedOut && File.ReadAllText(log) == "before-timeout", "subprocess timeout terminates client and retains output");
        using var sleeper = V.Start(shell, args);
        using var pipes = new ProcessOutput(sleeper);
        bool bounded = false;
        var started = System.Diagnostics.Stopwatch.StartNew();
        try
        {
            pipes.Complete(null, 50);
        }
        catch (TimeoutException)
        {
            bounded = true;
        }
        finally
        {
            if (!sleeper.HasExited)
                sleeper.Kill(true);
            sleeper.WaitForExit(10000);
        }

        Check(bounded && started.Elapsed.TotalSeconds < 5, "output drain has a bounded timeout");
        Reject(() => V.Run("must-not-be-launched", Array.Empty<string>(), timeout: double.NaN), "invalid timeout rejected before launching process");
    }

    static void Terrain(string temp)
    {
        var fixture = Path.Combine(temp, "terrain");
        Directory.CreateDirectory(fixture);
        File.WriteAllText(Path.Combine(fixture, "map"), "map");
        string hash = HashFile(Path.Combine(fixture, "map"));
        var cases = new JsonArray();
        var facts = new JsonObject();
        foreach (string name in new[]
        {
            "control",
            "shrink",
            "cycle"
        }

        )
            foreach (int tick in new[]
            {
                0,
                165,
                195,
                240
            }

            )
            {
                cases.Add(Obj("name", name, "tick", tick, "map", "map"));
                bool cropped = tick > 0 && name != "control" && (name == "shrink" || tick != 240);
                var gesture = Obj("neutral_input_restored", true, "issue_after_step", tick - 1, "minimap", Obj("resolved_position", new[] { 940, 100 }, "cell", cropped ? new[] { 64, 64 } : new[] { 66, 64 }));
                facts[$"{name}-{tick}"] = Obj("complete", true, "tick", tick, "source_sha256", hash, "radar_rgb_mean", 40, "radar_sha256", cropped ? "crop" : "full", "gestures", tick > 0 ? new JsonArray(gesture) : new JsonArray());
            }

        var manifest = Obj("passed", true, "cases", cases);
        var checks = new JsonObject();
        Call(typeof(GpuChecks), "CheckArea", fixture, manifest, facts, checks);
        Check(Passed(checks), "LocalSize shrink, equal writer and restoration controls");
        ((JsonObject)facts["cycle-240"]!)["radar_sha256"] = "crop";
        checks.Clear();
        Call(typeof(GpuChecks), "CheckArea", fixture, manifest, facts, checks);
        Check(!B(checks, "restoration_restores_radar_pixels"), "LocalSize rejects stale radar after restoration");
        cases = new JsonArray();
        facts = new JsonObject();
        foreach (bool fog in new[]
        {
            false,
            true
        }

        )
            foreach (bool reveal in new[]
            {
                false,
                true
            }

            )
            {
                var name = $"fog_{fog.ToString().ToLowerInvariant()}_reveal_{reveal.ToString().ToLowerInvariant()}";
                cases.Add(Obj("name", name, "tick", 120, "fog", fog, "reveal", reveal));
                var dir = Path.Combine(fixture, name);
                Directory.CreateDirectory(Path.Combine(dir, "install"));
                File.WriteAllText(Path.Combine(dir, "ALL01UMD.MAP"), "map");
                File.WriteAllText(Path.Combine(dir, "install", "ALL01UMD.MAP"), "map");
                File.WriteAllText(Path.Combine(dir, "sdk.ts"), "same sdk");
                Write(Path.Combine(dir, "runtime.json"), new JsonArray(Obj("tick", 120, "fog", fog, "viewer", "Americans", "cells", new[] { Obj("visible", true, "revealed", true), Obj("visible", false, "revealed", reveal), Obj("visible", false, "revealed", false) })));
                var samples = new[]
                {
                    Obj("rgb_mean", new[] { 40, 40, 40 }, "sha256", "visible"),
                    Obj("rgb_mean", Enumerable.Repeat(reveal ? (fog ? 10 : 30) : 0, 3).ToArray(), "sha256", fog ? "fogged" : "normal"),
                    Obj("rgb_mean", new[] { 0, 0, 0 }, "sha256", "black")
                };
                facts[name] = Obj("tick", 120, "campaign", "ALL1", "viewer", "Americans", "locked_then_unlocked", true, "map_sha256", hash, "active_types", Obj("GAPOWR", 1), "samples", samples, "camera", new[] { 1, 2 }, "sidebar_sha256", "same");
            }

        checks.Clear();
        Call(typeof(GpuChecks), "CheckFog", fixture, Obj("cases", cases), facts, checks);
        Check(Passed(checks), "fog visibility, independent runtime and pixel controls");
        ((JsonObject)Get(facts, "fog_true_reveal_true.samples.1")!)["rgb_mean"] = Node(new[] { 30, 30, 30 });
        checks.Clear();
        Call(typeof(GpuChecks), "CheckFog", fixture, Obj("cases", cases), facts, checks);
        Check(!B(checks, "explored_out_of_sight_is_darker_with_fog"), "fog rejects unchanged explored brightness");
        cases = new JsonArray();
        facts = new JsonObject();
        var definitions = new[]
        {
            ("control", 0),
            ("dim", 0),
            ("red", 0),
            ("green", 0),
            ("blue", 0),
            ("authored", 0),
            ("storm", 300),
            ("storm", 1000),
            ("authored", 300),
            ("authored", 1000),
            ("nuke_fast", 260),
            ("nuke_fast", 500),
            ("nuke_slow", 260),
            ("authored", 260),
            ("authored", 500),
            ("dominator_fast", 60),
            ("dominator_fast", 500),
            ("dominator_retained_control", 500),
            ("dominator_slow", 60),
            ("authored", 60)
        };
        foreach (var(name, tick)in definitions)
        {
            cases.Add(Obj("name", name, "tick", tick, "map", "map"));
            string terrain = name == "control" ? "base" : name == "dim" ? "dim" : name.StartsWith("authored") || name == "storm" && tick == 1000 || name == "nuke_fast" && tick == 500 ? "authored" : name is "dominator_retained_control" || name == "dominator_fast" && tick == 500 ? "retained" : name + tick;
            int[] palette = terrain == "base" ? new[]
            {
                0,
                0,
                0,
                0
            }

            : terrain == "authored" ? new[]
            {
                1,
                2,
                3,
                4
            }

            : terrain == "retained" ? new[]
            {
                1,
                2,
                3,
                5
            }

            : new[]
            {
                9,
                9,
                9,
                9
            };
            int[] rgb = name switch
            {
                "dim" => new[]
                {
                    5,
                    5,
                    5
                },
                "red" => new[]
                {
                    50,
                    0,
                    0
                },
                "green" => new[]
                {
                    0,
                    50,
                    0
                },
                "blue" => new[]
                {
                    0,
                    0,
                    50
                },
                _ => new[]
                {
                    50,
                    50,
                    50
                }
            };
            var cell = Obj("visible", Obj("revealed", true), "a_center", 127, "palette_light", palette);
            facts[$"{name}-{tick}"] = Obj("complete", true, "hidden", true, "render_ready", true, "tick", tick, "source_sha256", hash, "shroud", false, "fog_of_war", false, "cells", new[] { cell, cell, cell, cell }, "rgb_mean", rgb, "terrain_sha256", terrain, "sidebar_sha256", "sidebar", "command_results", new[] { Obj("bindings", Obj("/LaunchSuperWeapon/sw_type_id", Obj("type_id", "PsychicDominatorSpecial")), "owner", "SDK lighting") });
        }

        Directory.CreateDirectory(Path.Combine(fixture, "dominator_fast"));
        Write(Path.Combine(fixture, "dominator_fast", "runtime.json"), new JsonArray(Obj("tick", 500, "lighting", Obj("current_ambient", 61, "target_ambient", 61, "selected_profile", "Normal"))));
        checks.Clear();
        Call(typeof(GpuChecks), "CheckLight", fixture, Obj("cases", cases), facts, checks);
        Check(Passed(checks), "lighting channels, transient effects and retained ground controls");
        ((JsonObject)facts["red-0"]!)["rgb_mean"] = Node(new[] { 50, 3, 0 });
        checks.Clear();
        Call(typeof(GpuChecks), "CheckLight", fixture, Obj("cases", cases), facts, checks);
        Check(!B(checks, "red_pixels_channel"), "lighting rejects cross-channel leakage");
    }

    static void More(string temp)
    {
        var shp = new byte[80 + 3 * 384];
        void U16(int at, int value) => System.Buffers.Binary.BinaryPrimitives.WriteUInt16LittleEndian(shp.AsSpan(at), (ushort)value);
        void U32(int at, int value) => System.Buffers.Binary.BinaryPrimitives.WriteUInt32LittleEndian(shp.AsSpan(at), (uint)value);
        U16(2, 24);
        U16(4, 64);
        U16(6, 3);
        for (int frame = 0; frame < 3; frame++)
        {
            U16(12 + frame * 24, 24);
            U16(14 + frame * 24, 16);
            U32(28 + frame * 24, 80 + frame * 384);
            int start = 80 + frame * 384;
            shp[start] = 1;
            foreach (var(x, y)in new[]
            {
                (1, 1),
                (4 + frame, 1),
                (2, 2 + frame * 2)
            }

            )
                shp[start + y * 24 + x] = 255;
        }

        var path = Path.Combine(temp, "test.shp");
        File.WriteAllBytes(path, shp);
        var masks = Call(typeof(GpuChecks), "Shapes", path);
        var raw = new byte[800 * 600 * 4];
        for (int i = 0; i < raw.Length; i += 4)
        {
            raw[i] = raw[i + 1] = raw[i + 2] = 80;
            raw[i + 3] = 255;
        }

        Check(((JsonArray)Call(typeof(GpuChecks), "Rendered", raw, masks)).Count == 0, "speech-bubble blank negative");
        for (int frame = 0; frame < 3; frame++)
        {
            var pixels = (byte[])raw.Clone();
            for (int y = 0; y < 16; y++)
                for (int x = 0; x < 24; x++)
                {
                    byte color = shp[80 + frame * 384 + y * 24 + x];
                    if (color == 0)
                        continue;
                    int i = ((y + 300) * 800 + x + 420) * 4;
                    pixels[i] = pixels[i + 1] = pixels[i + 2] = (byte)(color == 255 ? 252 : 0);
                }

            var found = (JsonArray)Call(typeof(GpuChecks), "Rendered", pixels, masks);
            Check(Eq(found, new JsonArray(Obj("frame", frame + 1, "top_left", new[] { 420, 300 }))), "speech-bubble frame " + (frame + 1));
        }

        var terminal = Obj("tick", 300, "hash", "terminal", "recorded_hashes", new object[] { new object[] { 300, "terminal" } }, "state_hash_owners", new[] { new object[] { "trigger_runtime", "a" }, new object[] { "team_script_vm", "b" } });
        JsonObject Runtime(int pid) => Obj("startup", Obj("seed", 123), "process_id", pid, "native_checksums", Enumerable.Range(0, 300).ToArray(), "simulation_hashes", Enumerable.Range(1, 20).Select(i => new object[] { i * 15, "h" + i }).ToArray(), "mobile_objects", new[] { 1 }, "map_admission", Obj("effective_digest", "same", "file", "sdk-network.yrm", "generated", false, "capacity", 3, "source_sha256", "map"), "participant_count", 2, "active_participant_count", 2, "cpu_count", 0, "failure", null, "checksum_failure", "None", "actions", new[] { Obj("input", "tactical Move", "applied", true, "delay_frames", 10, "application_frame", 20, "native_frame", 10), Obj("input", "Stop", "applied", true, "delay_frames", 10, "application_frame", 30, "native_frame", 20) }, "observed_movement", true, "stopped_position", new[] { 1, 2 });
        JsonObject Lane(int pid)
        {
            var round = Obj("runtime", Runtime(pid), "terminal_simulation", terminal, "result", "Victory", "returned_to_room", true);
            return Obj("lan", Obj("rounds", new[] { round, round }, "returned_to_menu", true, "menu_return", Obj("settled", true, "scenario_retired", true, "session_retired", true, "setup_retired", true, "transport_retired", true, "visits_retired", true)));
        }

        var report = Obj("exit_codes", new[] { 0, 0 }, "terminated_owned_processes", Array.Empty<int>(), "receipts", Obj("host", Lane(1), "guest", Lane(2)), "inputs", Obj("multiplayer.map", "map"));
        var checks = new JsonObject();
        Call(typeof(LanChecks), "Pair", report, checks);
        Check(Passed(checks), "LAN two rounds transport and terminal receipts");
        foreach (string field in new[]
        {
            "startup.seed",
            "map_admission.effective_digest",
            "map_admission.generated",
            "failure"
        }

        )
        {
            var missing = (JsonObject)report.DeepClone();
            foreach (string role in new[]
            {
                "host",
                "guest"
            }

            )
            {
                var runtime = Get(missing, $"receipts.{role}.lan.rounds.0.runtime")!;
                int dot = field.LastIndexOf('.');
                ((JsonObject)(dot < 0 ? runtime : Get(runtime, field[..dot]))!).Remove(dot < 0 ? field : field[(dot + 1)..]);
            }

            Reject(() => Call(typeof(LanChecks), "Pair", missing, new JsonObject()), "LAN rejects missing " + field);
        }

        ((JsonArray)Get(report, "receipts.guest.lan.rounds.0.runtime.native_checksums")!)[42] = 999;
        checks.Clear();
        Call(typeof(LanChecks), "Pair", report, checks);
        Check(!B(checks, "round0_native_300_equal"), "LAN rejects checksum divergence");
        var receipt = Read(Path.Combine(temp, "capture.json"));
        var current = Obj("tick", 121, "scenario_timer", Obj("remaining", 344, "caption", "TSTXF9940F03"), "teams", new[] { Obj("id", 0, "members", new[] { 1 }, "cursor", 2) }, "active_types", Obj("E1", 1), "camera", Obj("focus_rate_bits", 0, "view_center_world_pixels", new[] { -600.0, 2730.0 }), "input_locked", false, "cursor_depth", 0);
        var messages = new List<object>();
        var visits = new List<JsonObject>();
        foreach (var(tick, message)in new[]
        {
            (31, "SDK repeated rule"),
            (61, "SDK repeated rule"),
            (80, "SDK saved guard finished"),
            (91, "SDK repeated rule"),
            (121, "SDK repeated rule")
        }

        )
        {
            messages.Add(new { text = message });
            visits.Add(Obj("tick", tick, "messages", messages.ToArray()));
        }

        receipt["runtime"] = Obj("game_mode_nonzero", false);
        receipt["opening"] = Obj("current", current, "exact_steps", Enumerable.Range(0, 121).Select(i => new { tick_before = i, tick_after = i + 1, binary_frame_before = i, binary_frame_after = i + 1 }).ToArray(), "observations", visits, "saw_countdown", true, "saw_lock", true, "saw_unlock", true, "unlocked_arrow_probe", Obj("press_admitted", true, "release_cleared", true), "unlocked_mouse_probe", Obj("capture_released", true, "released_buttons_admit_right_pan", true));
        Write(Path.Combine(temp, "capture.json"), receipt);
        var analyzed = Call(typeof(SaveRestore), "Analyze", temp, false, false);
        var tuple = (ValueTuple<JsonNode, byte[], JsonObject>)analyzed;
        Check(Passed((JsonObject)Get(tuple.Item3, "checks")!), "save/restore exact timeline and retained team");
        ((JsonObject)Get(receipt, "opening.current.scenario_timer")!)["remaining"] = 343;
        Write(Path.Combine(temp, "capture.json"), receipt);
        tuple = ((JsonNode, byte[], JsonObject))Call(typeof(SaveRestore), "Analyze", temp, false, false);
        Check(!B(tuple.Item3, "checks.countdown_keeps_original_start_and_title"), "save/restore rejects timer drift");
        var saves = new JsonObject();
        foreach (var(name, tick)in new[]
        {
            ("a", 40),
            ("b", 200),
            ("c", 45),
            ("d", 460)
        }

        )
        {
            bool done = name == "d";
            var objects = new List<JsonObject>
            {
                Obj("id", 1, "type", "E1", "alive", true, "health", 100)
            };
            objects.AddRange(Enumerable.Range(0, Math.Min(15, (tick - 1) / 30)).Select(i => Obj("id", 10 + i, "type", "ENGINEER", "alive", true, "health", 100)));
            var guard = Obj("id", 0, "type", 0, "script", 0, "state", Obj("members", new[] { Obj("id", 1) }, "cursor", done ? 2 : 0, "guard_timer", Obj("duration", 300, "start_frame", 2)));
            saves[name] = Obj("audit", Obj("description", "browser " + name, "tick", tick, "countdown", Obj("frames", 9000 - tick, "title", "countdown"), "objects", objects, "teams", new[] { guard }, "set_globals", done ? new[] { 0, 1 } : Array.Empty<int>(), "triggers", Obj("definitions", Obj("tag_types", new[] { Obj("name", "repeat", "trigger", 0) }), "triggers", new[] { Obj("type_index", 0, "timer", Obj("duration", 30, "start_frame", done ? 450 : 30), "enabled", !done) })));
        }

        checks = UiChecks.BrowserAnalysis(saves);
        Check(Passed(checks), "save-browser rollback, timers and reinforcement identities");
        ((JsonObject)Get(saves, "c.audit.countdown")!)["frames"] = 1;
        checks = UiChecks.BrowserAnalysis(saves);
        Check(!B(checks, "ordinary_countdown_keeps_original_anchor_and_caption"), "save-browser rejects countdown corruption");
    }

    static void I18n(string source, string temp)
    {
        var root = Path.Combine(temp, "i18n");
        Directory.CreateDirectory(Path.Combine(root, "tools"));
        var script = Path.Combine(root, "tools", "check_i18n.cs");
        File.Copy(source, script);
        var locales = Path.Combine(root, "crates", "i18n", "locales");
        var demo = Directory.CreateDirectory(Path.Combine(locales, "demo")).FullName;
        var mapTools = Directory.CreateDirectory(Path.Combine(locales, "map_tools")).FullName;
        var src = Directory.CreateDirectory(Path.Combine(root, "crates", "scene", "src")).FullName;
        var sourceFile = Path.Combine(src, "tool.rs");
        const string chinese = """{"demo":{"hello":"你好 %{name} %{name} %{名前} 30% { }"}}""";
        const string english = """{"demo":{"hello":"Hi %{名前} %{name} %{name} 30% { }"}}""";
        File.WriteAllText(Path.Combine(demo, "zh-CN.json"), chinese);
        File.WriteAllText(Path.Combine(mapTools, "zh-CN.json"), """{"map_tools":{"hint_2":"地图"}}""");
        File.WriteAllText(Path.Combine(mapTools, "en.json"), """{"map_tools":{"hint_2":"Map"}}""");
        File.WriteAllText(Path.Combine(src, "lib.rs"), """
            // tr!("ignored")
            /* outer /* nested */ tr!(ignored.comment); */
            let s = "tr!(ignored.example) ui.label(\"示例\")";
            let raw = r##"ui.label("示例") tr!("ignored") #"##;
            let quote = '"';
            macro_rules! pass { ($domain:ident.$name:ident) => { $crate::key!( $domain.$name ) }; }
            ra2_map_i18n::tr!(demo.hello, name = user, 名前 = name);
            #[cfg(test)] mod tests { fn f() { ui.button("测试"); tr!(ignored.fixture); } }
            #[test] fn fixture() { tr!("ignored"); }
            ui.label(crate::i18n::deferred!(
                map_tools.hint_2,
            ));
            key!(map_tools.hint_2);
            source!(map_tools.hint_2);
            """);
        void Case(string label, string? error = null, string rust = "", string translation = english)
        {
            File.WriteAllText(sourceFile, rust);
            File.WriteAllText(Path.Combine(demo, "en.json"), translation);
            var r = V.Run("dotnet", new[] { "run", script }, root, 120);
            var stderr = System.Text.Encoding.UTF8.GetString(r.Err);
            Check(error == null ? r.Code == 0 : r.Code != 0 && stderr.Contains(error), $"i18n {label} {stderr}");
        }

        Case("domains, macros, comments, tests, Unicode placeholders, literal percent and braces");
        Case("placeholder multiplicity", "placeholders differ", translation: english.Replace(" %{name} 30%", " 30%"));
        Case("placeholder name", "placeholders differ", translation: english.Replace("名前", "other"));
        Case("old placeholder", "legacy placeholder", translation: english.Replace("%{name}", "{name}"));
        Case("double braces cannot escape old placeholders", "legacy placeholder", translation: english.Replace("%{name}", "{{name}}"));
        Case("wrong root", "exactly one object named demo", translation: english.Replace("demo", "other"));
        Case("extra root", "exactly one object named demo", translation: english.Insert(1, "\"other\":{},"));
        Case("duplicate root", "exactly one object named demo", translation: english.Insert(1, "\"demo\":{},"));
        Case("flat catalog", "exactly one object named demo", translation: """{"hello":"Hi"}""");
        Case("missing ID", "missing [hello]", translation: """{"demo":{}}""");
        Case("extra ID", "unexpected [extra]", translation: """{"demo":{"hello":"Hi","extra":"text"}}""");
        Case("duplicate ID", "duplicate message", translation: """{"demo":{"hello":"a","hello":"b"}}""");
        Case("empty translation", "empty or invalid", translation: """{"demo":{"hello":"  "}}""");
        Case("control-only translation", "empty or invalid", translation: """{"demo":{"hello":"\u001c"}}""");
        Case("non-string translation", "empty or invalid", translation: """{"demo":{"hello":42}}""");
        Case("nested translation", "empty or invalid", translation: """{"demo":{"hello":{"child":"text"}}}""");
        Case("invalid key", "snake_case message ID", translation: """{"demo":{"helloWorld":"bad"}}""");
        Case("format specifier", "plain named placeholders", translation: english.Replace("%{name}", "%{name:03}"));
        Case("empty format specifier", "plain named placeholders", translation: english.Replace("%{name}", "%{name:}"));
        Case("conversion", "plain named placeholders", translation: english.Replace("%{name}", "%{name!r}"));
        Case("compatibility symbol", "plain named placeholders", translation: english.Replace("%{name}", "%{Ⓐ}"));
        File.WriteAllText(Path.Combine(demo, "zh-CN.json"), """{"demo":{"hello":"%{name"}}""");
        Case("reference catalog syntax", "expected '}'");
        File.WriteAllText(Path.Combine(demo, "zh-CN.json"), chinese);
        var stray = Path.Combine(locales, "en.json");
        File.WriteAllText(stray, english);
        Case("catalog outside domain", "expected <domain>/<locale>.json");
        File.Delete(stray);
        foreach (var file in new[] { "en.yml", "en.yaml", "en.toml", "extra.en.json" })
        {
            var shadow = Path.Combine(demo, file);
            File.WriteAllText(shadow, english);
            Case($"catalog shadowing English via {file}", "expected <domain>/<locale>.json");
            File.Delete(shadow);
        }
        var invalid = Directory.CreateDirectory(Path.Combine(locales, "bad-name"));
        Case("invalid domain", "snake_case domain");
        invalid.Delete();
        File.Delete(Path.Combine(mapTools, "en.json"));
        Case("missing English translations", "missing [en]");
        File.WriteAllText(Path.Combine(mapTools, "en.json"), """{"map_tools":{"hint_2":"Map"}}""");
        File.WriteAllText(Path.Combine(demo, "ja.json"), english);
        Case("third locale missing domain", "missing [ja]");
        File.WriteAllText(Path.Combine(mapTools, "ja.json"), """{"map_tools":{"hint_2":"地図"}}""");
        foreach (var macro in new[] { "tr", "deferred", "key", "source" })
            Case($"unknown {macro}! ID", "unknown message: demo.hint_2", $"ra2_map_i18n::{macro}!(demo.hint_2);");
        Case("legacy literal key", "expected tr!(domain.key_name)", "tr!(\"提示\");");
        Case("invalid key syntax", "expected tr!(domain.key_name)", "tr!(map_tools.Hint);");
        Case("production code after tests", "unknown message", "#[cfg(test)] mod tests {} tr!(map_tools.missing);");
        Case("untranslated hover text", "use tr!", "ui.button(\"SHP\").on_hover_text(format!(\"高度 {height}\"));");
        Case("untranslated checkbox", "use tr!", "ui.checkbox(&mut self.visible, \"显示预览\");");
        Case("untranslated selection label", "use tr!", "ui.selectable_value(&mut mode, Mode::Terrain,\n    \"地形\");");
        Case("indexed checkbox", "use tr!", "ui.checkbox(&mut flags[0], \"选项\");");
        Case("method call in color", "use tr!", "ui.colored_label(ui.visuals().error_fg_color, \"失败\");");
        Case("nested commas in color", "use tr!", "ui.colored_label(Color32::from_rgb(0, 10, 20), format_args!(\"失败 {n}\"));");
        Case("expression in selection", "use tr!", "ui.selectable_value(&mut mode, \"map\".to_owned(), \"地图\");");
        Case("macro in an earlier argument", "unknown message", "ui.selectable_value(&mut mode, tr!(demo.missing), \"SHP\");");
        Case("untranslated raw literal", "use tr!", "ui.label(r#\"高度\"#);");
        Case("legacy literal lookup", "use tr!", "ui.on_hover_text(i18n::text(\"提示\"));");
        var entryPoint = Path.Combine(Directory.CreateDirectory(Path.Combine(root, "src")).FullName, "main.rs");
        File.WriteAllText(entryPoint, "viewport.with_title(\"地图编辑器\");");
        Case("untranslated application title", "src/main.rs:1: use tr!");
        File.WriteAllText(entryPoint, "viewport.with_title(tr!(demo.missing));");
        Case("unknown application title", "src/main.rs:1: unknown message");
        File.WriteAllText(entryPoint, "viewport.with_title(tr!(map_tools.hint_2));");
        Case("identifiers, comments, schema labels and user text", rust: """
            ui.label("SHP"); // ui.label("示例")
            ui.label(user_text);
            ui.selectable_value(&mut mode, "地图".to_owned(), "SHP");
            ui.colored_label(Color32::from_rgb(0, 10, 20), tr!(map_tools.hint_2));
            ui.on_hover_text(i18n::text(schema.hint));
            ui.label(ra2_map_i18n::text(schema.label));
            """);
    }
}
