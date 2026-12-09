using System.Text.Json.Nodes;
using static V;

static class MediaWindow
{
    public static int RunPair(string[] args, string self)
    {
        var a = new Cli(args, "Verify visible mission movie playback using Windows output.", "client fixture control-fixture output");
        if (a.Help)
            return 0;
        Require(OperatingSystem.IsWindows(), "Requires Windows");
        var sources = new[]
        {
            a.Path("fixture"),
            a.Path("control-fixture")
        };
        for (int i = 0; i < sources.Length; i++)
        {
            var source = sources[i];
            Require(HashFile(Path.Combine(source, "SOV01UMD.MAP")) == HashFile(Path.Combine(source, "install", "SOV01UMD.MAP")), "Installed map differs from authored fixture");
            Require(File.ReadAllText(Path.Combine(source, "mission.ts")).Contains("order.playMovie(m.movie(Movie.A01_P01e))") == (i == 0), "Expected --team-media and --team-media-control fixtures");
            var settings = Path.Combine(source, "settings", "VERA.INI");
            if (File.Exists(settings))
                Require(File.ReadAllText(settings).Replace("\r\n", "\n").Contains("[Intro]\nPlay=no"), "Task-local settings must disable startup intro");
        }

        var output = a.Path("output");
        NewDirectory(output);
        var runs = new JsonArray();
        for (int i = 0; i < 2; i++)
            runs.Add(Run(a.Path("client"), sources[i], Path.Combine(output, i == 0 ? "movie" : "control"), i == 1, self: self));
        var report = Obj("passed", A(runs).All(r => B(r, "passed")), "runs", runs);
        Write(Path.Combine(output, "report.json"), report);
        Console.WriteLine(Path.Combine(output, "report.json"));
        return B(report, "passed") ? 0 : 1;
    }

    public static JsonObject Observe(byte[] raw, string kind, GameFont? font, double[][]? references)
    {
        byte[] Pixel(int x, int y) => raw.AsSpan((y * 1000 + x) * 4, 3).ToArray();
        if (kind == "movie")
        {
            bool game = Pixel(900, 60).Min() > 70 && Pixel(400, 100).Max() == 0;
            var mask = Enumerable.Range(640, 75).SelectMany(y => Enumerable.Range(750, 65).Select(x => (byte)(Pixel(x, y).Min() >= 250 ? 1 : 0))).ToArray();
            int cyan = Enumerable.Range(40, 13).Sum(y => Enumerable.Range(0, 150).Count(x =>
            {
                var p = Pixel(x, y);
                return p[0] > 150 && p[1] > 90 && p[2] < 80;
            }));
            return Obj("game", game, "movie_candidate", !game && Pixel(500, 300).Sum(b => (int)b) > 150, "subtitle_white_pixels", mask.Sum(b => (int)b), "subtitle_mask_sha256", Hash(mask), "movie_pixels_sha256", Hash(Crop(raw, 4000, 100, 100, 650, 500)), "third_message_cyan_pixels", cyan);
        }

        var sample = new List<double>();
        if (kind == "intro")
            for (int y = 0; y < 55; y++)
                for (int x = 0; x < 140; x++)
                {
                    var p = Pixel(31 + (int)((x + 0.5) * 937 / 140), (int)((y + 0.5) * 736 / 110));
                    sample.Add(p[2]);
                    sample.Add(p[1]);
                    sample.Add(p[0]);
                }
        else
            for (int y = 48; y < 158; y++)
                for (int x = 846; x < 986; x++)
                {
                    var p = Pixel(x, y);
                    sample.Add(p[2]);
                    sample.Add(p[1]);
                    sample.Add(p[0]);
                }

        double mean = sample.Average(), norm = Math.Sqrt(sample.Sum(v => (v - mean) * (v - mean)));
        var normalized = sample.Select(v => (v - mean) / Math.Max(norm, 1e-8)).ToArray();
        var correlations = references!.Select(row => row.Zip(normalized).Sum(p => p.First * p.Second)).ToArray();
        int best = Array.IndexOf(correlations, correlations.Max());
        if (kind == "intro")
        {
            var mask = Enumerable.Range(640, 75).SelectMany(y => Enumerable.Range(750, 65).Select(x => (byte)(Pixel(x, y).Min() >= 250 ? 1 : 0))).ToArray();
            return Obj("reference_frame", best, "video_correlation", correlations[best], "subtitle_white_pixels", mask.Sum(v => (int)v), "subtitle_mask_sha256", Hash(mask), "countdown_title", font!.Find(Desktop.Mask(raw, "subtitle", 0, 670, 832, 35), "SDK intro countdown"), "finished_message", font.Find(Desktop.Mask(raw, "cyan", 0, 0, 810, 110), "SDK intro finished"), "running_message", font.Find(Desktop.Mask(raw, "cyan", 0, 0, 810, 110), "SDK intro running"));
        }

        var radar = Crop(raw, 4000, 832, 28, 168, 152);
        var subtitle = Desktop.Mask(raw, "subtitle", 0, 0, 810, 160);
        var cyanMask = Desktop.Mask(raw, "cyan", 0, 0, 810, 160);
        return Obj("radar_sha256", Hash(radar), "video_reference_frame", best, "video_correlation", correlations[best], "cues", "ABCD".Where(c => font!.Find(subtitle, "SDK movie cue " + c)).Select(c => c.ToString()).ToArray(), "before_message", font!.Find(cyanMask, "SDK radar start"), "after_message", font.Find(cyanMask, "SDK radar finished"));
    }

    public static JsonObject Run(string client, string fixture, string output, bool control, string kind = "movie", double[][]? references = null, bool pause = false, string? self = null)
    {
        // Validate the font before changing task-local settings.
        GameFont? font = kind == "movie" ? null : new GameFont(Path.Combine(fixture, "game.fnt"));
        NewDirectory(output);
        var settings = Path.Combine(fixture, "settings", "VERA.INI");
        byte[]? original = File.Exists(settings) ? File.ReadAllBytes(settings) : null;
        Directory.CreateDirectory(Path.GetDirectoryName(settings)!);
        string defaults = "[Intro]\nPlay=no\n[VERA]\nFullScreen=no\nSkipStartupLogo=yes\nLockCursor=no\n";
        var text = kind == "intro" ? defaults : original == null ? defaults : System.Text.Encoding.UTF8.GetString(original);
        File.WriteAllText(settings, text.Replace("SkipStartupLogo=no", "SkipStartupLogo=yes").Replace("LockCursor=yes", "LockCursor=no"), new System.Text.UTF8Encoding(false));
        LoggedClient? child = null;
        OwnedWindow? window = null;
        var samples = new JsonArray();
        double started = 0;
        int exit = -1;
        bool restored = false;
        try
        {
            child = new(client, fixture, Path.Combine(output, "client.log"));
            Thread.Sleep(8000);
            window = new(child.Process.Id, kind == "intro");
            window.Capture(Path.Combine(output, "menu.png"));
            window.Click(890, 268, kind == "intro");
            Thread.Sleep(2000);
            window.Capture(Path.Combine(output, "single-player.png"));
            window.Click(890, 268, kind == "intro");
            Thread.Sleep(2000);
            window.Capture(Path.Combine(output, "campaign.png"));
            window.Click(395, 535, kind == "intro");
            started = Desktop.Now;
            while (Desktop.Now - started < (kind == "intro" ? 14 : 22))
            {
                string name = $"frame-{samples.Count:000}";
                double observed = Desktop.Now;
                var raw = window.Capture(Path.Combine(output, name + ".png"));
                var f = Observe(raw, kind, font, references);
                f["time"] = observed - started;
                f["path"] = name + ".png";
                if (kind == "intro")
                {
                    f["bgra_sha256"] = Hash(raw);
                    f["png_sha256"] = HashFile(Path.Combine(output, name + ".png"));
                }

                if (kind == "radar")
                    File.WriteAllBytes(Path.Combine(output, name + "-radar.bgra"), Crop(raw, 4000, 832, 28, 168, 152));
                samples.Add(f);
                Thread.Sleep(100);
            }
        }
        finally
        {
            try
            {
                if (child != null)
                {
                    child.Stop(window);
                    exit = child.Process.ExitCode;
                }
            }
            finally
            {
                try
                {
                    child?.Dispose();
                }
                finally
                {
                    if (original == null)
                        File.Delete(settings);
                    else
                        File.WriteAllBytes(settings, original);
                }

                restored = original == null ? !File.Exists(settings) : File.ReadAllBytes(settings).SequenceEqual(original);
                Write(Path.Combine(output, "frames.json"), samples);
                if (kind == "intro")
                    Write(Path.Combine(output, "cleanup.json"), Obj("client_exit_code", exit, "settings_restored", restored));
                var log = Path.Combine(fixture, "logs", "ra2.log");
                if (File.Exists(log))
                    File.Copy(log, Path.Combine(output, "runtime.log"), true);
            }
        }

        var frames = A(samples).ToArray();
        double gap = frames.Zip(frames.Skip(1)).Select(p => N(p.Second, "time") - N(p.First, "time")).DefaultIfEmpty(double.PositiveInfinity).Max();
        var checks = Obj("clean_exit", exit == 0, "sampling_gap_under_half_second", gap < 0.5);
        var report = Obj("control", control, "observation_origin_perf_counter", started, "max_sampling_gap_seconds", gap);
        var movie = new List<int>();
        if (kind == "movie")
        {
            int first = Array.FindIndex(frames, f => B(f, "game"));
            if (first < 0)
                first = frames.Length;
            for (int i = first + 1; i < frames.Length; i++)
                if (B(frames[i], "movie_candidate") && !B(frames[i], "game"))
                    movie.Add(i);
            var stable = new JsonArray();
            foreach (int i in movie)
                if (I(frames[i], "subtitle_white_pixels") > 1000 && (stable.Count == 0 || S(stable[^1], "sha256") != S(frames[i], "subtitle_mask_sha256")))
                    stable.Add(Obj("sha256", Get(frames[i], "subtitle_mask_sha256"), "frame", i, "path", Get(frames[i], "path"), "time", Get(frames[i], "time"), "pixels", Get(frames[i], "subtitle_white_pixels")));
            double? duration = movie.Count > 0 && movie[^1] + 1 < frames.Length ? N(frames[movie[^1] + 1], "time") - N(frames[movie[0]], "time") : null;
            checks["game_seen"] = first < frames.Length;
            checks["game_and_third_message_afterwards"] = frames.Skip(movie.Count > 0 ? movie[^1] + 1 : first).Any(f => B(f, "game") && I(f, "third_message_cyan_pixels") > 50);
            checks["movie_presence_matches_control"] = (movie.Count > 0) != control;
            if (!control)
            {
                checks["three_second_visible_interval"] = duration.HasValue && duration >= 2.7 && duration <= 3.4;
                checks["four_ordered_subtitle_masks"] = stable.Count == 4;
                checks["moving_movie_pixels"] = movie.Select(i => S(frames[i], "movie_pixels_sha256")).Distinct().Count() >= 8;
            }

            report["first_game_frame"] = first;
            report["visible_interval_seconds"] = duration;
            report["subtitle_masks"] = stable;
            report["scope"] = "normal campaign GUI; no Escape; displayed pixels and subsequent message; subtitle mask labels require visual review; no movie audio or native pixel parity";
        }
        else
        {
            movie = Enumerable.Range(0, frames.Length).Where(i => N(frames[i], "video_correlation") >= 0.9).ToList();
            double duration = movie.Count > 0 ? N(frames[movie[^1]], "time") - N(frames[movie[0]], "time") : 0;
            checks["settings_restored"] = restored;
            if (kind == "intro")
            {
                var game = Enumerable.Range(0, frames.Length).Where(i => B(frames[i], "countdown_title")).ToArray();
                var subtitles = new JsonArray();
                foreach (int i in movie)
                    if (I(frames[i], "subtitle_white_pixels") > 1000 && (subtitles.Count == 0 || S(subtitles[^1], "sha256") != S(frames[i], "subtitle_mask_sha256")))
                        subtitles.Add(Obj("frame", i, "time", Get(frames[i], "time"), "sha256", Get(frames[i], "subtitle_mask_sha256")));
                checks["task_countdown_title_visible"] = game.Length > 0;
                checks["task_first_and_subsequent_rule_messages_visible"] = frames.Any(f => B(f, "finished_message")) && frames.Any(f => B(f, "running_message"));
                checks["movie_presence_matches_intro_control"] = (movie.Count > 0) != control;
                checks["subtitle_presence_matches_intro_control"] = (subtitles.Count > 0) != control;
                if (!control)
                {
                    checks["three_seconds_of_independently_matched_movie_pixels"] = duration >= 2.5 && duration <= 3.4;
                    checks["multiple_decoded_frames_visible"] = movie.Select(i => I(frames[i], "reference_frame")).Distinct().Count() >= 10;
                    checks["late_movie_frames_visible_before_natural_return"] = movie.Count > 0 && movie.Max(i => I(frames[i], "reference_frame")) >= 40;
                    checks["four_distinct_ordered_subtitle_masks"] = subtitles.Count == 4 && A(subtitles).Select(s => S(s, "sha256")).Distinct().Count() == 4;
                    checks["intro_finishes_before_task_countdown_appears"] = movie.Count > 0 && game.Length > 0 && movie[^1] < game[0];
                    checks["task_still_runs_after_intro"] = movie.Count > 0 && frames.Skip(movie[^1] + 1).Any(f => B(f, "running_message") && B(f, "countdown_title"));
                }

                report["subtitle_masks"] = subtitles;
                report["first_game_frame"] = game.Length > 0 ? game[0] : null;
                report["scope"] = "Ordinary campaign Intro, independent RGB reference frames, four known subtitle masks and GAME.FNT task messages. No playback skip or engine diagnostics. Subtitle mask order is not general OCR; no original-game pixel equality.";
            }
            else
            {
                var cues = new JsonObject();
                foreach (char letter in "ABCD")
                    cues[letter.ToString()] = frames.FirstOrDefault(f => A(f, "cues").Any(c => S(c) == letter.ToString()))is JsonNode row ? N(row, "time") : null;
                double? after = frames.FirstOrDefault(f => B(f, "after_message"))is JsonNode af ? N(af, "time") : null;
                checks["initial_authored_message"] = frames.Any(f => B(f, "before_message"));
                checks["subsequent_authored_message"] = after.HasValue;
                checks["movie_presence_matches_control"] = (movie.Count > 0) != control;
                checks["subtitle_presence_matches_control"] = cues.Any(p => p.Value != null) != control;
                if (!control)
                {
                    checks["three_seconds_of_actual_movie_pixels"] = duration >= 2.5 && duration <= 3.4;
                    checks["multiple_decoded_frames_visible"] = movie.Select(i => I(frames[i], "video_reference_frame")).Distinct().Count() >= 8;
                    checks["all_four_subtitles_in_order"] = cues.All(p => p.Value != null) && cues.Zip(cues.Skip(1)).All(p => N(p.First.Value) < N(p.Second.Value));
                    checks["message_timing_matches_pause_mode"] = movie.Count > 0 && after.HasValue && (after > N(frames[movie[^1]], "time")) == pause;
                    checks["subsequent_message_visible_after_movie"] = movie.Count > 0 && frames.Skip(movie[^1] + 1).Any(f => B(f, "after_message"));
                }

                report["pause_simulation"] = pause;
                report["cue_times"] = cues;
                report["after_message_seconds"] = after;
                report["scope"] = "Ordinary foreground campaign window; known GAME.FNT phrases and RGB correlation with independently decoded 140x110 Bink frames; no engine diagnostics or native pixel parity.";
            }
        }

        report["movie_frames"] = Node(movie);
        report["checks"] = checks;
        report["passed"] = Passed(checks);
        report["client_sha256"] = HashFile(client);
        if (self != null)
            report["verifier_sources"] = ToolSources(self);
        if (self != null)
            report["verifier_sha256"] = HashFile(self);
        var names = kind == "movie" ? new[]
        {
            "mission.ts",
            "sdk.ts",
            "SOV01UMD.MAP",
            "subtitlemd.txt"
        }

        : new[]
        {
            "mission.ts",
            "sdk.ts",
            "SOV01UMD.MAP",
            "subtitlemd.txt",
            "game.fnt",
            "config.toml"
        };
        report["inputs"] = Obj(names.SelectMany(n => new object? [] { n, HashFile(Path.Combine(fixture, n)) }).ToArray());
        return report;
    }
}
