using System.Text.Json.Nodes;
using static V;

static class MediaChecks
{
    // Some ordinary observations predate EVA metadata; only positive metadata proves playback.
    internal static bool EvaObserved(IEnumerable<JsonNode> rows) => rows.Any(row => Get(row, "eva_active") != null && B(row, "eva_active") && Get(row, "eva_event") != null && S(row, "eva_event").Equals("SDKEVA", StringComparison.OrdinalIgnoreCase));
    public static int Run(string kind, string[] args, string self)
    {
        string required = kind == "audio" ? "client fixture output" : kind == "radar_media" ? "client paused unpaused control ffmpeg output" : "client fixture control-fixture output ffmpeg";
        var a = new Cli(args, $"Verify mission {kind} using Windows output.", required, kind == "audio" ? "timeout" : "", kind == "audio" ? "team-media" : "");
        if (a.Help)
            return 0;
        Require(OperatingSystem.IsWindows(), "Requires Windows");
        if (kind == "audio")
            return Tones(a, self);
        var client = a.Path("client");
        var output = a.Path("output");
        var sources = kind == "radar_media" ? new[]
        {
            a.Path("paused"),
            a.Path("unpaused"),
            a.Path("control")
        }

        : new[]
        {
            a.Path("fixture"),
            a.Path("control-fixture")
        };
        for (int i = 0; i < sources.Length; i++)
        {
            string source = sources[i];
            var text = File.ReadAllText(Path.Combine(source, "mission.ts"));
            Require(HashFile(Path.Combine(source, "SOV01UMD.MAP")) == HashFile(Path.Combine(source, "install", "SOV01UMD.MAP")), "Installed map differs from authored fixture");
            if (kind == "movie_audio")
            {
                Require(text.Contains("order.playMovie(m.movie(Movie.A01_P01e))") == (i == 0), "Expected --team-media and --team-media-control fixtures");
                var settings = Path.Combine(source, "settings", "VERA.INI");
                if (File.Exists(settings))
                    Require(File.ReadAllText(settings).Replace("\r\n", "\n").Contains("[Intro]\nPlay=no"), "Task-local settings must disable startup intro");
            }
            else if (kind == "intro_media")
            {
                var build = Read(Path.Combine(source, "intro-build.json"));
                Require(B(build, "passed") && B(build, "control") == (i == 1) && text.Contains("intro:m.movie(Movie.A01_P01e)") == (i == 0), "Expected intro-media and intro-media-control sources");
                Require(B(Read(Path.Combine(source, "intro-runtime.json")), "passed"), "Task runtime checks failed");
            }
            else
            {
                string expr = "action.playRadarMovie(m.movie(Movie.A01_P01e),";
                Require(text.Contains(expr) == (i < 2) && (i == 2 || text.Contains(expr + (i == 0 ? "true" : "false") + ")")), "Expected radar-paused, radar-unpaused and radar-control sources");
                Require(B(Read(Path.Combine(source, "radar-runtime-report.json")), "passed"), "Ordinary-frame radar audit failed");
            }
        }

        var ffmpeg = a.Path("ffmpeg");
        var bik = Path.Combine(sources[0], "A01_P01e.bik");
        if (kind != "movie_audio")
            Require(sources.All(s => HashFile(Path.Combine(s, "A01_P01e.bik")) == HashFile(bik)), "Reference movies differ");
        var referenceBytes = Audio.Decode(ffmpeg, "-i", bik, "-map", "0:a:0");
        var reference = Audio.Floats(referenceBytes);
        Require(reference.Length >= 2.8 * 8000 && reference.All(double.IsFinite) && Math.Sqrt(reference.Average(v => v * v)) >= 0.01, "Independent reference is too short, invalid or silent");
        double[][]? references = null;
        NewDirectory(output);
        File.WriteAllBytes(Path.Combine(output, "reference.f32"), referenceBytes);
        if (kind != "movie_audio")
        {
            var result = V.Run(ffmpeg, new[] { "-v", "error", "-nostdin", "-i", bik, "-map", "0:v:0", "-pix_fmt", "rgb24", "-f", "rawvideo", "pipe:1" }, timeout: 180);
            Require(result.Code == 0, "FFmpeg video decode failed");
            var video = result.Out;
            Require(video.Length == 45 * 110 * 140 * 3, "Expected forty-five 140x110 reference frames");
            File.WriteAllBytes(Path.Combine(output, "reference.rgb"), video);
            int count = kind == "intro_media" ? 55 * 140 * 3 : 110 * 140 * 3;
            references = Enumerable.Range(0, 45).Select(i =>
            {
                var frame = video.AsSpan(i * 110 * 140 * 3, count).ToArray().Select(v => (double)v).ToArray();
                double mean = frame.Average(), norm = Math.Sqrt(frame.Sum(v => (v - mean) * (v - mean)));
                return frame.Select(v => (v - mean) / Math.Max(norm, 1e-8)).ToArray();
            }).ToArray();
        }

        Environment.SetEnvironmentVariable("RUST_LOG", "info");
        var reports = new JsonObject();
        var runList = new JsonArray();
        JsonNode? error = null;
        var names = kind == "radar_media" ? new[]
        {
            "paused",
            "unpaused",
            "control"
        }

        : new[]
        {
            kind == "intro_media" ? "intro" : "movie",
            "control"
        };
        for (int i = 0; i < sources.Length; i++)
        {
            string name = names[i];
            bool control = i == sources.Length - 1;
            try
            {
                var r = Capture(client, sources[i], Path.Combine(output, name), control, ffmpeg, reference, () => MediaWindow.Run(client, sources[i], Path.Combine(output, name), control, kind == "intro_media" ? "intro" : kind == "radar_media" ? "radar" : "movie", references, kind == "radar_media" && i == 0, self));
                reports[name] = r;
                runList.Add(Node(r));
                Console.WriteLine($"{name}: passed={B(r, "passed")}");
            }
            catch (Exception e)
            {
                if (kind != "intro_media")
                    throw;
                var cleanup = Path.Combine(output, name, "cleanup.json");
                error = Obj("run", name, "type", e.GetType().Name, "message", e.Message, "cleanup", File.Exists(cleanup) ? Read(cleanup) : null);
                break;
            }
        }

        var reportAll = Obj("passed", reports.Count == sources.Length && reports.All(r => B(r.Value, "passed")), "runs", kind == "movie_audio" ? runList : reports);
        reportAll["verifier_sources"] = ToolSources(self);
        if (kind == "movie_audio")
        {
            reportAll["reference_bik_sha256"] = HashFile(bik);
            reportAll["reference_pcm_sha256"] = Hash(referenceBytes);
            reportAll["reference_seconds"] = reference.Length / 8000.0;
            reportAll["verifier_sha256"] = HashFile(self);
            var version = V.Run(ffmpeg, new[] { "-version" });
            reportAll["ffmpeg_version"] = System.Text.Encoding.UTF8.GetString(version.Out).Split('\n')[0].TrimEnd('\r');
            reportAll["scope"] = "OS WASAPI output time/frequency fingerprints matched to independent FFmpeg soundtrack decode, with visible movie timing and next() control; strict waveform correlation retained separately and may fail; no microphone, speaker/listener judgment, every-sample fidelity or original executable comparison";
        }
        else
        {
            var fingerprints = new JsonObject();
            foreach (var path in new[]
            {
                self,
                client,
                ffmpeg,
                bik,
                Path.Combine(output, "reference.rgb"),
                Path.Combine(output, "reference.f32"),
                Path.Combine(Path.GetDirectoryName(self)!, "lib", "Audio.cs"),
                Path.Combine(Path.GetDirectoryName(self)!, "lib", "MediaWindow.cs"),
                Path.Combine(Path.GetDirectoryName(self)!, "lib", "Desktop.cs")
            }

            )
                fingerprints[path] = HashFile(path);
            reportAll["fingerprints"] = fingerprints;
            if (kind == "intro_media")
            {
                reportAll["error"] = error;
                var fixtures = new JsonObject();
                foreach (var source in sources)
                    fixtures[source] = Obj("build", Read(Path.Combine(source, "intro-build.json")), "runtime", Get(Read(Path.Combine(source, "intro-runtime.json")), "checks"));
                reportAll["fixture_checks"] = fixtures;
            }

            reportAll["scope"] = kind == "intro_media" ? "Basic/Intro natural playback through the ordinary campaign menu, independent RGB decode and actual WASAPI soundtrack fingerprints, plus no-Intro control and subsequent TS task execution. Strict PCM waveform match is recorded separately, not a pass condition; no native fidelity, save/load playback or skip-input claim." : "Normal campaign GUI, independent decoded movie RGB and WASAPI time-frequency soundtrack matching for Action100/117 plus no-movie control. Not PCM sample equality, native game pixels, microphone/speakers, menu skipping, nested or save/load playback.";
        }

        Write(Path.Combine(output, "report.json"), reportAll);
        Console.WriteLine(Path.Combine(output, "report.json"));
        return B(reportAll, "passed") ? 0 : 1;
    }

    public static JsonObject Capture(string client, string fixture, string output, bool control, string ffmpeg, double[] reference, Func<JsonObject> windowRunner)
    {
        using var audio = new Loopback();
        var window = windowRunner();
        Thread.Sleep(250);
        audio.Stop();
        audio.Save(output);
        var reduced = Audio.Decode(ffmpeg, "-f", "f32le", "-ar", audio.Rate.ToString(), "-ac", audio.Channels.ToString(), "-i", Path.Combine(output, "loopback.f32"));
        var recorded = Audio.Floats(reduced);
        var segments = new[]
        {
            (0.25, 1.6),
            (1.25, 1.3)
        };
        var matches = Arr(segments.Select(s => Audio.Match(recorded, reference, audio.Packets, audio.Rate, s.Item1, s.Item2)));
        var fingerprints = Arr(segments.Select(s => Audio.Match(recorded, reference, audio.Packets, audio.Rate, s.Item1, s.Item2, true)));
        var samples = audio.Samples;
        var checks = Obj("ordinary_window_checks", B(window, "passed"), "finite_samples", samples.All(double.IsFinite), "no_callback_errors", audio.Flags.Count == 0, "recording_samples_present", samples.Length > 0, "playback_recording_nonzero", control || (samples.Length > 0 && Math.Sqrt(samples.Average(v => v * v)) > 1e-5));
        if (control)
        {
            checks["soundtrack_absent_in_next_control"] = A(matches).All(m => N(m, "absolute_correlation") < 0.3);
            checks["spectral_fingerprints_absent_in_next_control"] = A(fingerprints).All(m => N(m, "correlation") < 0.6);
        }
        else
        {
            var observations = Read(Path.Combine(output, "frames.json"));
            var movie = A(window, "movie_frames").Select(v => I(v)).ToArray();
            double? start = movie.Length > 0 ? N(window, "observation_origin_perf_counter") + N(observations, movie[0] + ".time") : null;
            double? end = movie.Length > 0 ? N(window, "observation_origin_perf_counter") + N(observations, movie[^1] + ".time") : null;
            checks["two_spectral_fingerprints_match_output"] = A(fingerprints).All(m => N(m, "correlation") >= 0.9);
            checks["matches_during_visible_movie"] = start.HasValue && A(fingerprints).All(m => Get(m, "match_start_perf_counter") != null && N(m, "match_start_perf_counter") - N(m, "reference_offset_seconds") >= start - 0.6 && N(m, "match_start_perf_counter") - N(m, "reference_offset_seconds") <= start + 0.6 && N(m, "match_start_perf_counter") + N(m, "reference_length_seconds") <= end + 0.6);
        }

        var report = Obj("passed", Passed(checks), "checks", checks, "window", window, "device", audio.Device, "rate", audio.Rate, "channels", audio.Channels, "callback_flags", audio.Flags, "recorded_seconds", samples.Length / (double)(audio.Rate * audio.Channels), "waveform_matches", matches, "strict_waveform_match", A(matches).All(m => N(m, "absolute_correlation") >= 0.8), "spectral_fingerprints", fingerprints, "loopback_sha256", Hash(audio.Bytes));
        Write(Path.Combine(output, "audio-report.json"), report);
        return report;
    }

    static int Tones(Cli a, string self)
    {
        var client = a.Path("client");
        var fixture = a.Path("fixture");
        var output = a.Path("output");
        double timeout = a.Number("timeout", 90);
        Require(double.IsFinite(timeout) && timeout >= 1 && timeout <= 120, "timeout must be between 1 and 120 seconds");
        Require(File.Exists(client), "Client executable does not exist");
        string source = File.ReadAllText(Path.Combine(fixture, "mission.ts"));
        bool team = a.Has("team-media");
        Require((team ? new[] { "order.playSound(m.assetSound('SdkTone'))", "order.playMusic(m.assetTheme('SdkMusic'))" } : new[] { "m.assetTheme('SdkMusic')", "m.assetEva('SdkEva')" }).All(source.Contains), "Fixture does not contain requested authored audio path");
        NewDirectory(output);
        double started = Desktop.Now;
        using var audio = new Loopback();
        Thread.Sleep(500);
        bool timedOut = false;
        int exit;
        try
        {
            var child = V.Run(client, new[] { "--shell-capture", team ? "campaign-sov1-opening-realtime-unlocked" : "campaign-all1-opening-tick-720", "--width", "800", "--height", "600", "--cursor-x", "400", "--cursor-y", "300", "--shell-capture-timeout-seconds", ((int)timeout).ToString(), "--output", Path.Combine(output, "capture") }, fixture, timeout + 5, Path.Combine(output, "client.log"));
            exit = child.Code;
        }
        catch (TimeoutException)
        {
            timedOut = true;
            exit = -1;
        }

        Thread.Sleep(250);
        audio.Stop();
        audio.Save(output);
        var samples = audio.Samples;
        var tones = Obj("sound", Audio.Tone(audio.Mono(), audio.Rate, 440, 0.1), "music", Audio.Tone(audio.Mono(), audio.Rate, 660, 0.6));
        if (!team)
            tones["eva"] = Audio.Tone(audio.Mono(), audio.Rate, 880, 0.4);
        string receiptPath = Path.Combine(output, "capture", "capture.json");
        var r = File.Exists(receiptPath) ? Read(receiptPath) : new JsonObject();
        var o = Get(r, "opening") ?? new JsonObject();
        string runtime = Path.Combine(fixture, "logs", "ra2.log");
        if (File.Exists(runtime))
            File.Copy(runtime, Path.Combine(output, "runtime.log"));
        var rows = Get(o, "observations") as JsonArray ?? new JsonArray();
        bool eva = EvaObserved(A(rows));
        string first = team ? "sound" : "music", second = team ? "music" : "eva";
        bool order = Get(tones, first + ".first_seconds") != null && Get(tones, second + ".first_seconds") != null && N(tones, first + ".first_seconds") < N(tones, second + ".first_seconds");
        var teamChecks = new JsonObject();
        bool authored;
        if (team)
        {
            var movies = A(Get(r, "route") ?? new JsonArray()).Where(row => Get(row, "action") != null && S(row, "action") == "movie Escape release").ToArray();
            teamChecks["ordinary_frame_request_contract"] = B(Read(Path.Combine(fixture, "team-media-runtime-report.json")), "passed");
            teamChecks["fullscreen_first_frame_presented_then_skipped"] = movies.Length == (source.Contains("order.playMovie(m.movie(Movie.A01_P01e))") ? 1 : 0) && movies.All(row => I(row, "movie_frame") == 0);
            var markers = A(rows).SelectMany(row => A(Get(row, "messages") ?? new JsonArray())).Select(m => S(m, "text")).ToHashSet();
            authored = new[]
            {
                "SDK team sound",
                "SDK team music",
                "SDK team movie returned"
            }.All(markers.Contains) && WallClock(o) && B(o, "saw_unlock") && Keyboard(o) && B(o, "unlocked_mouse_probe.released_buttons_admit_right_pan") && Passed(teamChecks);
        }
        else
            authored = Get(o, "current.tick") != null && I(o, "current.tick") == 720 && eva;
        bool passed = !timedOut && exit == 0 && samples.All(double.IsFinite) && audio.Flags.Count == 0 && authored && order && tones.All(t => B(t.Value, "passed"));
        var report = Obj("passed", passed, "client_exit", exit, "timed_out", timedOut, "client", client, "client_sha256", HashFile(client), "device", audio.Device, "sample_rate", audio.Rate, "channels", audio.Channels, "finite", samples.All(double.IsFinite), "callback_flags", audio.Flags, "recorded_seconds", samples.Length / (double)(audio.Rate * audio.Channels), "elapsed_seconds", Desktop.Now - started, "source_sha256", HashFile(Path.Combine(fixture, "mission.ts")), "tones", tones, "tone_order", new[] { first, second }, "tone_order_passed", order, "authored_path_passed", authored, "eva_observed_in_client", eva, "team_checks", teamChecks, "client_tick", Get(o, "current.tick"), "scope", "OS WASAPI output loopback of the generated TS campaign. Distinct custom tones verify team sound/music or trigger music/EVA output. Team captures check the existing client's fullscreen first-frame presentation followed by its automatic Escape, plus ordinary input recovery. Not natural movie completion or in-movie pixel comparison. Audio positions use the recorded sample timeline; WASAPI may omit inactive device periods. Not a speaker/listener judgment, retail fidelity, or internal Player PCM.");
        report["verifier_sources"] = ToolSources(self);
        if (!team)
            report["music_precedes_eva"] = order;
        Write(Path.Combine(output, "report.json"), report);
        Console.WriteLine(Path.Combine(output, "report.json"));
        return passed ? 0 : 1;
    }
}
