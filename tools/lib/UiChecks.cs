using System.Text.Json.Nodes;
using static V;

static class UiChecks
{
    static JsonObject Labels(GameFont font, byte[] raw, JsonNode? ranking)
    {
        bool Isolated(string text, int x, int y, int w, int h, int clip = 0) => font.Isolated(Desktop.Mask(raw, "yellow", x, y, w, h), text, clip);
        bool Find(string text) => font.Find(Desktop.Mask(raw, "cyan", 0, 0, 810, 70), text);
        var r = Obj("score_title", Isolated("Mission Score", 810, 0, 190, 45), "continue", Isolated("Continue", 850, 670, 90, 30), "yes", Isolated("Yes", 665, 487, 35, 15), "no", Isolated("No", 650, 520, 65, 25), "replay_question", Isolated("Would you like to replay this mission?", 295, 247, 270, 21), "stage_one", Find("SDK stage one"), "stage_two", Find("SDK stage two reached"), "inherited_flag", Find("SDK inherited flag seven"));
        if (ranking != null)
        {
            r["ranking_title"] = Isolated(S(ranking, "title"), 155, 8, 480, 24);
            r["ranking_message"] = Isolated(S(ranking, "message"), 155, 38, 480, 27);
            r["ranking_par"] = Isolated(S(ranking, "par"), 235, 492, 110, 26, 1);
            r["opposite_ranking_title"] = Isolated(S(ranking, "opposite_title"), 155, 8, 480, 24);
            r["opposite_ranking_message"] = Isolated(S(ranking, "opposite_message"), 155, 38, 480, 27);
        }

        return r;
    }

    public static int Results(string[] args, string self)
    {
        var a = new Cli(args, "Observe campaign results through foreground pixels and WASAPI.", "client fixtures output", "case");
        if (a.Help)
            return 0;
        var client = a.Path("client");
        var fixtures = a.Path("fixtures");
        var output = a.Path("output");
        var font = new GameFont(Path.Combine(fixtures, "game.fnt"));
        var selected = A(Read(Path.Combine(fixtures, "report.json")), "cases").Where(c => !a.Has("case") || S(c, "name") == a.Text("case")).ToArray();
        Require(selected.Length > 0, "Unknown case");
        NewDirectory(output);
        var reports = new JsonArray();
        var report = Obj("client_sha256", HashFile(client), "font_sha256", Hash(font.Raw), "verifier_sha256", HashFile(self), "verifier_sources", ToolSources(self));
        foreach (var c in selected)
        {
            string name = S(c, "name");
            Console.WriteLine("Observing " + name);
            reports.Add(ResultCase(font, client, Path.Combine(fixtures, name), Path.Combine(output, name), c));
            report["cases"] = Node(reports);
            report["passed"] = reports.Count == selected.Length && A(reports).All(r => B(r, "passed"));
            Write(Path.Combine(output, "report.json"), report);
        }

        Console.WriteLine(Path.Combine(output, "report.json"));
        return B(report, "passed") ? 0 : 1;
    }

    static JsonObject ResultCase(GameFont font, string client, string fixture, string output, JsonNode c)
    {
        NewDirectory(output);
        var samples = new JsonArray();
        var inputs = new JsonArray();
        double started = Desktop.Now;
        LoggedClient? child = null;
        OwnedWindow? window = null;
        int exit = -1;
        using var audio = new Loopback();
        try
        {
            child = new(client, fixture, Path.Combine(output, "client.log"));
            Thread.Sleep(8000);
            window = new(child.Process.Id);
            void Click(int x, int y, string label)
            {
                window.Click(x, y);
                inputs.Add(Obj("time", Desktop.Now - started, "action", label, "xy", new[] { x, y }));
            }

            window.Capture(Path.Combine(output, "menu.png"));
            Click(890, 268, "single-player");
            Thread.Sleep(2000);
            Click(890, 268, "new-campaign");
            Thread.Sleep(2000);
            window.Capture(Path.Combine(output, "campaign.png"));
            Click(395, 170, "allied-campaign");
            double origin = Desktop.Now;
            bool continued = false;
            while (Desktop.Now - origin < 40)
            {
                double elapsed = Desktop.Now - origin;
                string name = $"frame-{samples.Count:000}.png";
                var raw = window.Capture(Path.Combine(output, name));
                var facts = Labels(font, raw, Get(c, "ranking"));
                facts["time"] = elapsed;
                facts["path"] = name;
                facts["message_sha256"] = Hash(Crop(raw, 4000, 0, 0, 550, 65));
                facts["center_sha256"] = Hash(Crop(raw, 4000, 250, 260, 500, 190));
                facts["sidebar_sha256"] = Hash(Crop(raw, 4000, 810, 0, 190, 736));
                samples.Add(facts);
                if (elapsed >= 27 && !continued && S(c, "expected") != "None")
                {
                    window.Capture(Path.Combine(output, "before-answer.png"));
                    if (S(c, "expected") == "Victory")
                        Click(890, 683, "score-continue");
                    else
                        Click(680, 530, "replay-no");
                    continued = true;
                }

                Thread.Sleep(250);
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
                child?.Dispose();
                audio.Stop();
                Write(Path.Combine(output, "frames.json"), samples);
                Write(Path.Combine(output, "inputs.json"), inputs);
                audio.Save(output);
            }
        }

        var tones = Obj("660", Audio.Tone(audio.Mono(), audio.Rate, 660, 0.6), "880", Audio.Tone(audio.Mono(), audio.Rate, 880, 0.6));
        var frames = A(samples).ToArray();
        var before = frames.Where(s => N(s, "time") < 27).ToArray();
        var after = frames.Where(s => N(s, "time") > 28).ToArray();
        string expected = S(c, "expected");
        var checks = Obj("normal_exit", exit == 0, "finite_samples", audio.Samples.All(double.IsFinite), "no_audio_callback_errors", audio.Flags.Count == 0, "victory_eva_presence", B(tones, "660.passed") == (expected == "Victory"), "defeat_eva_presence", B(tones, "880.passed") == (expected == "Defeat"), "initial_authored_message", frames.Any(f => B(f, "stage_one")), "score_matches_outcome", before.Any(f => B(f, "score_title") && B(f, "continue")) == (expected == "Victory"), "replay_prompt_matches_outcome", before.Any(f => B(f, "yes") && B(f, "no") && B(f, "replay_question")) == (expected == "Defeat"));
        if (expected == "Victory")
        {
            checks["next_mission_and_inherited_flag"] = after.Any(f => B(f, "stage_two") && B(f, "inherited_flag"));
            if (Get(c, "ranking") != null)
            {
                checks["authored_rank_message_and_par_time"] = before.Any(f => new[] { "score_title", "continue", "ranking_title", "ranking_message", "ranking_par" }.All(k => B(f, k)));
                checks["opposite_ranking_absent"] = !before.Any(f => B(f, "opposite_ranking_title") || B(f, "opposite_ranking_message"));
            }
        }
        else if (expected == "Defeat")
        {
            checks["no_next_mission"] = !frames.Any(f => B(f, "stage_two"));
            checks["replay_prompt_dismissed"] = !frames.TakeLast(4).Any(f => B(f, "yes") && B(f, "no"));
        }
        else
            checks["control_stays_in_first_mission"] = !frames.Any(f => B(f, "stage_two"));
        return Obj("passed", Passed(checks), "checks", checks, "tones", tones, "case", c, "fixture_sha256", Obj(new[] { "first.ts", "sdk.ts", "install/first.map" }.SelectMany(p => new object? [] { p, HashFile(Path.Combine(fixture, p)) }).ToArray()), "rate", audio.Rate, "channels", audio.Channels, "audio_callback_flags", audio.Flags, "inputs", inputs, "frame_count", samples.Count, "scope", "Normal visible client, known text matched against the production font, actual outcome EVA tone loopback and campaign transition; no general OCR, original audio fidelity or native pixel parity claim.");
    }

    public static JsonObject BrowserAnalysis(JsonNode saves)
    {
        var rows = new[]
        {
            "a",
            "b",
            "c",
            "d"
        }.Select(n => Get(saves, n + ".audit")!).ToArray();
        var a = rows[0];
        var b = rows[1];
        var c = rows[2];
        var d = rows[3];
        JsonNode[] Types(JsonNode row, string kind) => A(row, "objects").Where(o => S(o, "type") == kind).ToArray();
        JsonNode Guard(JsonNode row)
        {
            var id = Get(Types(row, "E1")[0], "id");
            var teams = A(row, "teams").Where(t => A(t, "state.members").Count() == 1 && Eq(Get(t, "state.members.0.id"), id)).ToArray();
            Require(teams.Length == 1, "Expected exactly one original guard team");
            return teams[0];
        }

        JsonNode Repeat(JsonNode row)
        {
            var r = Get(row, "triggers")!;
            var index = Get(A(r, "definitions.tag_types").First(t => S(t, "name") == "repeat"), "trigger");
            return ((JsonArray)Get(r, "triggers")!).First(t => t != null && Eq(Get(t, "type_index"), index))!;
        }

        bool Global(JsonNode row, int value) => A(row, "set_globals").Any(v => I(v) == value);
        return Obj("four_browser_descriptions", rows.Select(r => S(r, "description")).SequenceEqual(new[] { "browser a", "browser b", "browser c", "browser d" }), "saved_and_loaded_frames_prove_rollback", 30 <= I(a, "tick") && I(a, "tick") < I(b, "tick") && I(a, "tick") <= I(c, "tick") && I(c, "tick") < I(b, "tick") && I(c, "tick") - I(a, "tick") <= 60, "ordinary_countdown_keeps_original_anchor_and_caption", rows.All(r => I(r, "countdown.frames") == 9000 - I(r, "tick") && Eq(Required(r, "countdown.title"), Required(a, "countdown.title"))), "original_guard_identity_health_and_owner_preserved", rows.Skip(1).All(r => Eq(Arr(Types(r, "E1")), Arr(Types(a, "E1")))), "same_guard_team_and_script_after_load", rows.Skip(1).All(r => new[] { "id", "type", "script" }.All(k => Eq(Required(Guard(r), k), Required(Guard(a), k)))), "guard_active_before_and_immediately_after_load", new[] { a, c }.All(r => I(Guard(r), "state.cursor") == 0 && !Global(r, 0)), "saved_guard_timer_anchor_and_duration_preserved", Eq(Get(Guard(a), "state.guard_timer"), Get(Guard(c), "state.guard_timer")) && Eq(Get(Guard(a), "state.guard_timer"), Obj("duration", 300, "start_frame", 2)), "guard_completes_after_restored_timer", I(Guard(d), "state.cursor") == 2 && Global(d, 0), "repeated_reinforcement_follows_saved_frame_clock", rows.All(r => Types(r, "ENGINEER").Length == Math.Min(15, Math.Max(0, (I(r, "tick") - 1) / 30))), "saved_repeat_timer_anchor_and_duration_preserved", Eq(Get(Repeat(a), "timer"), Get(Repeat(c), "timer")) && I(Repeat(a), "timer.duration") == 30, "saved_reinforcement_identities_preserved_after_load", Types(a, "ENGINEER").All(o => Types(c, "ENGINEER").Any(p => Eq(o, p)) && Types(d, "ENGINEER").Any(p => Eq(o, p))), "final_stop_rule_executed_and_no_extra_waves", I(d, "tick") > 451 && Global(d, 1) && Types(d, "ENGINEER").Length == 15 && !B(Repeat(d), "enabled") && Eq(Get(Repeat(d), "timer"), Obj("duration", 30, "start_frame", 450)), "all_observed_objects_alive", rows.All(r => A(r, "objects").All(o => B(o, "alive") && N(o, "health") > 0)));
    }

    public static int Browser(string[] args, string self)
    {
        var a = new Cli(args, "Exercise the normal foreground save/load browser.", "client auditor fixture output");
        if (a.Help)
            return 0;
        var client = a.Path("client");
        var auditor = a.Path("auditor");
        var fixture = a.Path("fixture");
        var output = a.Path("output");
        Require(!Directory.Exists(Path.Combine(fixture, "saves")), "Fixture saves directory must be new");
        Require(File.ReadAllText(Path.Combine(fixture, "mission.ts")).Contains("saved_guard"), "Expected mission_sdk_save_browser_fixture");
        var font = new GameFont(Path.Combine(fixture, "game.fnt"));
        NewDirectory(output);
        var checks = new JsonObject();
        var saves = new JsonObject();
        var inputs = new JsonArray();
        var captures = new JsonArray();
        var report = new JsonObject();
        var paths = new Dictionary<string, string>
        {
            {
                "verifier",
                self
            },
            {
                "window_helper",
                Path.Combine(Path.GetDirectoryName(self)!, "lib", "Desktop.cs")
            },
            {
                "font_helper",
                Path.Combine(Path.GetDirectoryName(self)!, "lib", "UiChecks.cs")
            },
            {
                "client",
                client
            },
            {
                "auditor",
                auditor
            },
            {
                "mission",
                Path.Combine(fixture, "mission.ts")
            },
            {
                "campaign",
                Path.Combine(fixture, "campaign.ts")
            },
            {
                "sdk",
                Path.Combine(fixture, "sdk.ts")
            },
            {
                "types",
                Path.Combine(fixture, "map.generated.ts")
            },
            {
                "map",
                Path.Combine(fixture, "install", "first.map")
            },
            {
                "font",
                Path.Combine(fixture, "game.fnt")
            },
            {
                "config",
                Path.Combine(fixture, "config.toml")
            },
            {
                "fixture_report",
                Path.Combine(fixture, "fixture.json")
            },
            {
                "publication_manifest",
                Path.Combine(fixture, "package", "manifest.json")
            }
        };
        foreach (var source in ToolSources(self))
            paths["verifier:" + source.Key] = Path.GetFullPath(Path.Combine(Path.GetDirectoryName(self)!, source.Key));
        var hashes = paths.ToDictionary(p => p.Key, p => HashFile(p.Value));
        var settings = Path.Combine(fixture, "settings", "VERA.INI");
        var original = File.ReadAllBytes(settings);
        double started = Desktop.Now;
        LoggedClient? child = null;
        OwnedWindow? window = null;
        bool forced = false;
        int exit = -1;
        try
        {
            child = new(client, fixture, Path.Combine(output, "client.log"));
            Thread.Sleep(8000);
            window = new(child.Process.Id);
            byte[] CaptureFrame(string name)
            {
                var path = Path.Combine(output, name + ".png");
                var raw = window.Capture(path);
                captures.Add(Obj("time", Desktop.Now - started, "path", Path.GetFileName(path), "sha256", HashFile(path), "bgra_sha256", Hash(raw), "countdown_title", font.Find(Desktop.Mask(raw, "yellow", 0, 670, 832, 35), "SDK browser countdown"), "guard_finished_message", font.Find(Desktop.Mask(raw, "cyan", 0, 0, 832, 80), "SDK saved guard finished"), "save_confirmation", font.Find(Desktop.Mask(raw, "yellow", 300, 250, 300, 55), "Mission Saved")));
                return raw;
            }

            void Click(int x, int y, string label)
            {
                window.Click(x, y, true);
                inputs.Add(Obj("time", Desktop.Now - started, "action", label, "xy", new[] { x, y }));
            }

            void Key(byte code, string label)
            {
                window.Key(code);
                inputs.Add(Obj("time", Desktop.Now - started, "action", label, "key", code));
            }

            void Title(byte[] raw, string expected)
            {
                bool found = font.Find(Desktop.Mask(raw, "yellow", 810, 0, 190, 40), expected);
                checks["title_" + expected.Replace(' ', '_') + "_" + captures.Count] = found;
                Require(found, "Unexpected page; expected " + expected);
            }

            void Save(string name)
            {
                Title(CaptureFrame("pause-" + name), "Game Options");
                Click(920, 289, "open-save-" + name);
                Thread.Sleep(500);
                Title(CaptureFrame("save-browser-" + name), "Save Mission");
                Click(350, 208, "select-new-slot-" + name);
                Click(350, 490, "focus-description-" + name);
                for (int i = 0; i < 79; i++)
                    window.Key(8);
                window.Text("browser " + name);
                inputs.Add(Obj("time", Desktop.Now - started, "action", "type-description", "text", "browser " + name));
                CaptureFrame("save-description-" + name);
                var dir = Path.Combine(fixture, "saves");
                var before = Directory.Exists(dir) ? Directory.GetFiles(dir).ToHashSet() : new HashSet<string>();
                Click(920, 239, "save-slot-" + name);
                var path = Desktop.Wait(() => Directory.Exists(dir) ? Directory.GetFiles(dir, "*.bin").FirstOrDefault(p => !before.Contains(p)) : null, p => p != null, 20, "Browser did not create " + name)!;
                Thread.Sleep(500);
                CaptureFrame("saved-confirmation-" + name);
                checks["save_confirmation_" + name] = B(captures[^1], "save_confirmation");
                var audit = Path.Combine(output, "save-" + name + ".json");
                var r = V.Run(auditor, new[] { path, audit });
                Require(r.Code == 0, "Save auditor failed: " + System.Text.Encoding.UTF8.GetString(r.Err));
                saves[name] = Obj("path", path, "sha256", HashFile(path), "audit", Read(audit));
                Key(13, "acknowledge-saved-" + name);
                Thread.Sleep(400);
                Title(CaptureFrame("saved-menu-" + name), "Game Options");
            }

            CaptureFrame("main-menu");
            Thread.Sleep(4000);
            Click(890, 268, "single-player");
            Thread.Sleep(3000);
            CaptureFrame("single-player-menu");
            Click(890, 268, "new-campaign");
            Thread.Sleep(3000);
            CaptureFrame("campaign-menu");
            Click(395, 170, "allied-campaign");
            Desktop.Wait(() => File.Exists(Path.Combine(fixture, "saves", "first.sav")), b => b, 40, "Campaign initial save");
            Thread.Sleep(2000);
            CaptureFrame("initial-game");
            Key(27, "pause-a");
            Thread.Sleep(500);
            Save("a");
            Click(920, 664, "resume-after-a");
            Thread.Sleep(5000);
            CaptureFrame("advanced-game");
            Key(27, "pause-b");
            Thread.Sleep(500);
            Save("b");
            Click(920, 264, "open-load-browser");
            Thread.Sleep(500);
            Title(CaptureFrame("load-browser-before-selection"), "Load Mission");
            Click(350, 222, "select-browser-a");
            CaptureFrame("load-browser-selected-a");
            Click(920, 239, "load-browser-a");
            var log = Path.Combine(fixture, "logs", "ra2.log");
            string expected = "Load: restored simulation from " + Path.GetRelativePath(fixture, S(saves, "a.path"));
            checks["production_load_commit_logged"] = Desktop.Wait(() => File.Exists(log) && ReadShared(log).Contains(expected), b => b, 40, "Production load commit");
            Desktop.Wait(() =>
            {
                CaptureFrame("load-redraw-" + captures.Count);
                return B(captures[^1], "countdown_title");
            }, b => b, 10, "Loaded game countdown not redrawn");
            CaptureFrame("loaded-game");
            Key(27, "pause-c");
            Thread.Sleep(500);
            Save("c");
            Click(920, 664, "resume-after-c");
            for (int i = 0; i < 34; i++)
            {
                Thread.Sleep(500);
                CaptureFrame($"continued-{i:00}");
            }

            CaptureFrame("continued-game");
            Key(27, "pause-d");
            Thread.Sleep(500);
            Save("d");
            Merge(checks, BrowserAnalysis(saves));
            checks["countdown_visible_before_and_after_load"] = new[]
            {
                "initial-game",
                "advanced-game",
                "loaded-game",
                "continued-game"
            }.All(name => B(A(captures).First(c => S(c, "path") == name + ".png"), "countdown_title"));
            checks["restored_guard_completion_message_visible"] = A(captures).Any(c => S(c, "path").StartsWith("continued-") && B(c, "guard_finished_message"));
        }
        catch (Exception e)
        {
            checks["verification_completed"] = false;
            report["error"] = e.GetType().Name + ": " + e.Message;
        }
        finally
        {
            try
            {
                if (child != null)
                {
                    child.Stop(window);
                    exit = child.Process.ExitCode;
                    forced = child.Forced;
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
                    File.WriteAllBytes(settings, original);
                }
            }
        }

        report["forced_termination"] = forced;
        checks["normal_process_exit"] = exit == 0 && !forced;
        report["source_sha256"] = Node(hashes);
        report["verifier_sources"] = ToolSources(self);
        report["source_paths"] = Node(paths);
        checks["all_input_files_unchanged"] = paths.All(p => HashFile(p.Value) == hashes[p.Key]);
        checks["all_browser_saves_unchanged"] = saves.All(s => HashFile(S(s.Value, "path")) == S(s.Value, "sha256"));
        checks["task_local_settings_restored"] = File.ReadAllBytes(settings).SequenceEqual(original);
        checks["four_browser_saves_created"] = saves.Count == 4;
        var sourceLog = Path.Combine(fixture, "logs", "ra2.log");
        if (File.Exists(sourceLog))
            File.Copy(sourceLog, Path.Combine(output, "runtime.log"));
        report["saves"] = saves;
        report["inputs"] = inputs;
        report["captures"] = captures;
        report["scope"] = "Normal visible campaign save/load browser input, four real production saves, listed SDK frame/countdown/team/reinforcement state and retained GPU screenshots. No exact load-boundary snapshot, full-state equality, network loading, native SAV or original-game pixel parity claim.";
        return Finish(output, report, checks);
    }

    static string ReadShared(string path)
    {
        using var stream = new FileStream(path, FileMode.Open, FileAccess.Read, FileShare.ReadWrite);
        using var reader = new StreamReader(stream);
        return reader.ReadToEnd();
    }
}
