using System.Text.Json.Nodes;
using static V;

static class SaveRestore
{
    static JsonNode Normalize(JsonNode row)
    {
        var n = (JsonObject)row.DeepClone();
        n.Remove("wall_ms");
        foreach (var m in A(n, "messages"))
            ((JsonObject)m).Remove("deadline_ms");
        return n;
    }

    static (JsonNode Receipt, byte[] Raw, JsonObject Facts) Analyze(string folder, bool menu = false, bool restored = false)
    {
        var r = Read(Path.Combine(folder, "capture.json"));
        var raw = Frame(folder, r, 800, 600);
        var o = Get(r, "opening")!;
        var c = Get(o, "current")!;
        var history = new JsonArray();
        JsonNode previous = new JsonArray();
        foreach (var row in A(o, "observations"))
        {
            var messages = Arr(A(row, "messages").Select(m => Get(m, "text")));
            if (!Eq(messages, previous))
            {
                history.Add(Obj("tick", Get(row, "tick"), "messages", messages));
                previous = messages;
            }
        }

        var events = new List<(int, string)>
        {
            (31, "SDK repeated rule"),
            (61, "SDK repeated rule"),
            (80, "SDK saved guard finished"),
            (91, "SDK repeated rule"),
            (121, "SDK repeated rule")
        };
        if (menu)
            events.Add((151, "SDK repeated rule"));
        var expected = new JsonArray();
        var texts = new List<string>();
        foreach (var(tick, text)in events)
        {
            texts.Add(text);
            expected.Add(Obj("tick", tick, "messages", texts));
        }

        int target = menu ? 167 : 121;
        var expectedTicks = menu && restored ? Enumerable.Range(0, 121).Concat(Enumerable.Range(0, 16)).Concat(Enumerable.Range(121, 46)) : Enumerable.Range(0, target);
        var steps = A(o, "exact_steps").ToArray();
        var ticks = expectedTicks.ToArray();
        var team = A(c, "teams").ToArray();
        var checks = Obj("ordinary_campaign", !B(r, "runtime.game_mode_nonzero"), "steps_follow_authored_timeline_and_explicit_loads", steps.Length == ticks.Length && steps.Zip(ticks).All(pair => Eq(pair.First, Obj("tick_before", pair.Second, "tick_after", pair.Second + 1, "binary_frame_before", pair.Second, "binary_frame_after", pair.Second + 1))), "countdown_keeps_original_start_and_title", I(c, "tick") == target && Eq(Get(c, "scenario_timer"), Obj("remaining", 465 - target, "caption", "TSTXF9940F03")) && B(o, "saw_countdown"), "repeated_rule_and_saved_team_finish_at_original_ticks", Eq(history, expected), "original_member_and_active_team_retained", team.Length == 1 && I(team[0], "id") == 0 && Eq(Get(team[0], "members"), Node(new[] { 1 })) && I(team[0], "cursor") == (menu ? 3 : 2) && Get(c, "active_types.E1")is not null && I(c, "active_types.E1") == 1, "camera_naturally_finishes_pan", N(c, "camera.focus_rate_bits") == 0 && Eq(Get(c, "camera.view_center_world_pixels"), Node(new[] { -600.0, 2730.0 })), "input_and_cursor_restore", Unlocked(o) && Keyboard(o) && Mouse(o));
        return (r, raw, Obj("checks", checks, "message_history", history));
    }

    static JsonObject Compare(JsonNode restored, JsonNode continuous, byte[] raw, byte[] other) => Obj("checks", Obj("all_final_observed_fields_match_except_wall_and_message_deadlines", Eq(Normalize(Get(restored, "opening.current")!), Normalize(Get(continuous, "opening.current")!)), "final_sidebar_pixels_match", Crop(raw, 3200, 633, 0, 167, 600).SequenceEqual(Crop(other, 3200, 633, 0, 167, 600))), "whole_frame_pixels_match", raw.SequenceEqual(other), "different_pixels", Enumerable.Range(0, raw.Length / 4).Count(i => !raw.AsSpan(i * 4, 4).SequenceEqual(other.AsSpan(i * 4, 4))));
    static JsonObject Restore(JsonNode o)
    {
        var saved = Get(o, "save_restore") ?? throw new InvalidDataException("Capture did not run production restore path");
        var payload = File.ReadAllBytes(S(saved, "path"));
        var before = Get(saved, "saved_runtime")!;
        var after = Get(saved, "loaded_runtime")!;
        var progress = BitConverter.Int32BitsToSingle(I(Get(saved, "view_before"), "focus_progress_bits"));
        JsonNode Clean(JsonNode row)
        {
            var n = (JsonObject)row.DeepClone();
            n.Remove("startup_admission");
            ((JsonObject)Get(n, "active_rules")!).Remove("simulation_config_hash");
            ((JsonObject)Get(n, "rng")!).Remove("scenario");
            return n;
        }

        var checks = Obj("real_saved_payload_matches_receipt", payload.Length == I(saved, "byte_length") && payload.Length > 1_000_000 && Hash(payload) == S(saved, "sha256"), "save_and_restore_at_same_mid_pan_frame", I(before, "tick") == 50 && I(after, "tick") == 50 && I(before, "binary_frame") == 50 && I(after, "binary_frame") == 50 && Eq(Get(saved, "view_before"), Get(saved, "view_after")) && progress >= 0.25 && progress < 1, "outgoing_lock_cursor_depth_retained", I(saved, "cursor_depth_before") == -1 && I(saved, "cursor_depth_after") == -1, "production_restore_owner_committed", B(before, "startup_admission.campaign_installation") && B(after, "startup_admission.saved_world_restored"), "remaining_immediate_runtime_fields_match", Eq(Clean(before), Clean(after)));
        return Obj("checks", checks, "saved_tick", Get(before, "tick"), "save_sha256", Get(saved, "sha256"), "save_bytes", payload.Length, "camera_progress", progress, "full_immediate_runtime_matches", Eq(before, after), "rules_digest_before", Get(before, "active_rules.simulation_config_hash"), "rules_digest_after", Get(after, "active_rules.simulation_config_hash"), "rng_streams_match", Obj(new[] { "main", "scenario", "mapgen" }.SelectMany(k => new object? [] { k, Eq(Get(before, "rng." + k), Get(after, "rng." + k)) }).ToArray()));
    }

    public static int Run(string[] args, string self)
    {
        var a = new Cli(args, "Verify ordinary campaign save/load state.", "client fixture output", "menu-fixture");
        if (a.Help)
            return 0;
        var client = a.Path("client");
        var fixture = a.Path("fixture");
        var output = a.Path("output");
        var source = File.ReadAllText(Path.Combine(fixture, "mission.ts"));
        Require(source.Contains("m.team('saved_guard'") && source.Contains("SDK repeated rule"), "Fixture must be generated with --camera-restore");
        NewDirectory(output);
        Environment.SetEnvironmentVariable("RUST_LOG", "info");
        var checks = new JsonObject();
        var runs = new JsonObject();
        var report = new JsonObject();
        try
        {
            var captures = new Dictionary<string, (JsonNode Receipt, byte[] Raw, JsonObject Facts)>();
            foreach (var(name, checkpoint)in new[]
            {
                ("restored", "campaign-sov1-opening-restore-unlocked"),
                ("continuous", "campaign-sov1-opening-unlocked")
            }

            )
            {
                var folder = Capture(client, fixture, output, name, checkpoint);
                File.Copy(Path.Combine(fixture, "logs", "ra2.log"), Path.Combine(folder, "runtime.log"));
                var c = Analyze(folder);
                captures[name] = c;
                runs[name] = c.Facts;
                Merge(checks, Get(c.Facts, "checks"), name + "_");
            }

            var restore = Restore(Get(captures["restored"].Receipt, "opening")!);
            report["restore"] = restore;
            Merge(checks, Get(restore, "checks"), "restore_");
            checks["continuous_has_no_manual_restore"] = Get(captures["continuous"].Receipt, "opening.save_restore")is null;
            var pair = Compare(captures["restored"].Receipt, captures["continuous"].Receipt, captures["restored"].Raw, captures["continuous"].Raw);
            Merge(checks, Get(pair, "checks"));
            report["whole_frame_pixels_match"] = Node(Get(pair, "whole_frame_pixels_match"));
            report["different_pixels"] = Node(Get(pair, "different_pixels"));
            if (a.Has("menu-fixture"))
            {
                var menu = a.Path("menu-fixture");
                captures.Clear();
                foreach (var(name, checkpoint)in new[]
                {
                    ("menu-restored", "campaign-all1-opening-load-unlocked"),
                    ("menu-continuous", "campaign-all1-opening-tick-167")
                }

                )
                {
                    var folder = Capture(client, menu, output, name, checkpoint);
                    File.Copy(Path.Combine(menu, "logs", "ra2.log"), Path.Combine(folder, "runtime.log"));
                    var c = Analyze(folder, true, name == "menu-restored");
                    captures[name] = c;
                    runs[name] = c.Facts;
                    Merge(checks, Get(c.Facts, "checks"), name + "_");
                }

                var o = Get(captures["menu-restored"].Receipt, "opening")!;
                var load = Get(o, "load_while_locked") ?? throw new InvalidDataException("Capture did not load unlocked save through in-game menu");
                var saves = new JsonObject();
                bool real = true;
                foreach (var name in new[]
                {
                    "pre_lock_save",
                    "unlocked_save"
                }

                )
                {
                    var bytes = File.ReadAllBytes(S(o, name));
                    real &= bytes.Length > 1_000_000;
                    saves[name] = Obj("bytes", bytes.Length, "sha256", Hash(bytes));
                }

                var menuChecks = Obj("two_real_saves_created", real, "menu_load_replaces_lock_with_saved_unlocked_state", I(load, "depth_before") == -1 && !B(load, "locked_after") && I(load, "depth_after") == 0, "one_cursor_and_normal_drag_after_menu_load", I(load, "cursor_instances_after") == 1 && B(load, "right_drag_pans_after"));
                report["menu_load"] = Obj("checks", menuChecks, "load", load, "saves", saves);
                Merge(checks, menuChecks, "menu_");
                var comparison = Compare(captures["menu-restored"].Receipt, captures["menu-continuous"].Receipt, captures["menu-restored"].Raw, captures["menu-continuous"].Raw);
                report["menu_comparison"] = comparison;
                Merge(checks, Get(comparison, "checks"), "menu_");
                report["menu_source_sha256"] = HashFile(Path.Combine(menu, "mission.ts"));
            }
        }
        catch (Exception e)
        {
            checks["verification_completed"] = false;
            report["error"] = e.GetType().Name + ": " + e.Message;
        }

        report["runs"] = runs;
        report["verifier_sources"] = ToolSources(self);
        report["sha256"] = Obj("client", HashFile(client), "mission", HashFile(Path.Combine(fixture, "mission.ts")), "map", HashFile(Path.Combine(fixture, "SOV01UMD.MAP")), "verifier", HashFile(self));
        report["scope"] = "Production client save/preparation/commit and GPU resource restore in mid-pan; TS countdown, active team, repeated trigger, continued camera/input and final sidebar. Uses existing exact ordinary-frame diagnostics. Not save-browser clicks, multiplayer, native SAV compatibility, every saved field or whole-frame pixel equivalence. Raw runtime differences, Scenario RNG reset and TypeLoad digest mutation remain explicit.";
        return Finish(output, report, checks);
    }
}
