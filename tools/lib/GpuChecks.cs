using System.Text.Json.Nodes;
using static V;

static class GpuChecks
{
    public static int Run(string kind, string[] args, string self)
    {
        string required = kind is "lighting" or "map_area" ? "client game fixture contract output" : kind == "fog" ? "client fixture output" : kind == "visibility" ? "client fixture pan-fixture contract output" : "client fixture control output";
        var a = new Cli(args, $"Verify mission {kind} using retained client GPU captures.", required, kind is "scene_pause" or "radar_pause" ? "repeats" : kind == "visibility" ? "reuse-visibility" : "", kind is "lighting" or "map_area" or "fog" ? "analyze-only" : kind == "talk_bubbles" ? "expiry" : "");
        if (a.Help)
            return 0;
        if (kind is "lighting" or "map_area" or "fog")
            return Manifest(kind, a, self);
        if (kind == "visibility")
            return Visibility(a, self);
        var client = a.Path("client");
        var fixture = a.Path("fixture");
        var control = a.Path("control");
        var output = a.Path("output");
        NewDirectory(output);
        var checks = new JsonObject();
        var observations = new JsonObject();
        var runs = new JsonArray();
        var report = Obj("passed", false);
        try
        {
            if (kind == "chrono_screen")
            {
                foreach (var(name, source)in new[]
                {
                    ("chrono", fixture),
                    ("control", control)
                }

                )
                {
                    checks[name + "_ordinary_frame_contract"] = B(Read(Path.Combine(source, "chrono-runtime-report.json")), "passed");
                    var group = new JsonObject();
                    observations[name] = group;
                    foreach (int tick in new[]
                    {
                        45,
                        55,
                        75,
                        100
                    }

                    )
                        group[tick.ToString()] = Chrono(Capture(client, source, output, $"{name}-{tick}", $"campaign-sov1-opening-tick-{tick}"), tick, false);
                    for (int repeat = 0; repeat < 2; repeat++)
                    {
                        var facts = Chrono(Capture(client, source, output, $"{name}-recovered-{repeat}", "campaign-sov1-opening-realtime-unlocked"), 181, true);
                        group[$"recovered-{repeat}"] = facts;
                        Merge(checks, Get(facts, "checks"), $"{name}_{repeat}_");
                    }
                }

                var c = observations["chrono"]!;
                var normal = observations["control"]!;
                checks["before_effect_is_not_white"] = N(c, "45.white_fraction") < 0.05;
                checks["warp_visibly_whitens_tactical_pixels"] = N(c, "55.mean_brightness") > N(normal, "55.mean_brightness") + 20;
                foreach (int tick in new[]
                {
                    75,
                    100
                }

                )
                {
                    checks[$"{tick}_white_tactical_output"] = N(c, $"{tick}.white_fraction") > 0.999;
                    checks[$"{tick}_sidebar_retains_nonwhite_chrome"] = N(c, $"{tick}.chrome_white_fraction") < 0.25;
                }

                checks["zero_duration_never_whitens"] = ((JsonObject)normal).All(p => N(p.Value, "white_fraction") < 0.05);
                checks["normal_tactical_pixels_return"] = Enumerable.Range(0, 2).All(repeat => N(c, $"recovered-{repeat}.white_fraction") < 0.05);
                for (int repeat = 0; repeat < 2; repeat++)
                {
                    double extra = N(c, $"recovered-{repeat}.wall_gap_ms") - N(normal, $"recovered-{repeat}.wall_gap_ms");
                    report[$"additional_service_wall_ms_{repeat}"] = extra;
                    checks[$"{repeat}_real_clock_admits_sixteen_service_frames"] = extra >= 256 && extra <= 768;
                }

                report["scope"] = "TS Action127 ordinary-frame/replay-service contract, real GPU whitening/white/retained chrome, and autonomous recovery through the existing real-clock campaign loop. Includes a duration-zero no-op control. Not native-game whole-scene pixel parity, sound fidelity, restart/nested effects or save/load.";
            }
            else if (kind is "scene_pause" or "radar_pause")
            {
                int repeats = a.Integer("repeats", 2);
                Require(repeats >= 1 && repeats <= 4, "repeats must be between 1 and 4");
                bool radar = kind == "radar_pause";
                if (radar)
                    Environment.SetEnvironmentVariable("RUST_LOG", "info");
                foreach (var(name, source)in new[]
                {
                    ("paused", fixture),
                    (radar ? "unpaused" : "control", control)
                }

                )
                {
                    checks[name + (radar ? "_ordinary_frame_contract" : "_ordinary_runtime_contract")] = B(Read(Path.Combine(source, radar ? "radar-runtime-report.json" : "scene-pause-runtime-report.json")), "passed");
                    if (radar)
                    {
                        var movie = A(Read(Path.Combine(source, "movie-inventory.json")), "movies").First(m => S(m, "id") == "A01_P01e");
                        checks[name + "_real_three_second_movie"] = B(movie, "installed") && S(movie, "metadata.source") == "movmd03.mix" && I(movie, "metadata.frames") == 45 && I(movie, "metadata.fps") == 15;
                        var subtitles = File.ReadAllBytes(Path.Combine(source, "subtitlemd.txt"));
                        checks[name + "_subtitle_published_unchanged"] = subtitles.SequenceEqual(File.ReadAllBytes(Path.Combine(source, "install", "subtitlemd.txt"))) && subtitles.AsSpan().StartsWith(new byte[] { 255, 254 });
                        var ts = File.ReadAllText(Path.Combine(source, "mission.ts"));
                        checks[name + "_subtitle_cues_not_injected_by_ts"] = "ABCD".All(letter => !ts.Contains($"SDK movie cue {letter}"));
                    }
                }

                for (int repeat = 0; repeat < repeats; repeat++)
                {
                    var pair = new JsonObject();
                    foreach (var(name, source)in new[]
                    {
                        ("paused", fixture),
                        (radar ? "unpaused" : "control", control)
                    }

                    )
                    {
                        var tag = $"{name}-{repeat}";
                        var folder = Capture(client, source, output, tag, "campaign-sov1-opening-realtime-unlocked");
                        string log = "";
                        if (radar)
                        {
                            File.Copy(Path.Combine(source, "logs", "ra2.log"), Path.Combine(folder, "runtime.log"));
                            log = File.ReadAllText(Path.Combine(folder, "runtime.log"));
                        }

                        var facts = radar ? Radar(folder, log, name == "paused") : Pause(folder);
                        pair[name] = facts;
                        Merge(checks, Get(facts, "checks"), radar ? tag + "_" : $"{repeat}_{name}_");
                    }

                    double extra = N(pair, "paused.wall_gap_ms") - N(pair, $"{(radar ? "unpaused" : "control")}.wall_gap_ms");
                    pair["additional_pause_ms"] = extra;
                    if (radar)
                        checks[$"{repeat}_additional_stall_matches_three_second_video"] = extra >= 2500 && extra <= 3500;
                    else
                    {
                        checks[$"{repeat}_additional_delay_matches_1920ms_pause"] = extra >= 1664 && extra <= 2176;
                        checks[$"{repeat}_paused_gap_includes_wall_deadline"] = N(pair, "paused.wall_gap_ms") >= 1856;
                        checks[$"{repeat}_control_has_no_comparable_stall"] = N(pair, "control.wall_gap_ms") > 0 && N(pair, "control.wall_gap_ms") < 1000;
                    }

                    runs.Add(pair);
                }

                report["scope"] = radar ? "Real Bink video callbacks at four media times, frozen scenario tick/timer for Action117 versus progressing Action100, autonomous end-of-movie recovery, retained lock and normal input. Final GPU output only; not in-movie pixel matching, audio fidelity, menu/skip/nested/save-load combinations." : "TS Action110 timed pause and real host wall-clock expiry, contrasted with a no-pause task. Logic timer, explicit lock retention, post-pause keyboard/mouse and final GPU output are checked. Not pause audio fidelity, nested consumers, save/load, paused movies or chrono-screen rendering.";
            }
            else if (kind == "talk_bubbles")
                Talk(a, client, fixture, control, output, checks, observations, report);
        }
        catch (Exception e)
        {
            checks["verification_completed"] = false;
            report["error"] = e.GetType().Name + ": " + e.Message;
        }

        if (observations.Count > 0)
            report["observations"] = observations;
        if (runs.Count > 0)
            report["runs"] = runs;
        Fingerprints(report, ("client_sha256", client), ("source_sha256", Path.Combine(fixture, "mission.ts")), ("control_source_sha256", Path.Combine(control, "mission.ts")), ("verifier_sha256", self));
        return Finish(output, report, checks);
    }

    public static JsonObject Chrono(string folder, int tick, bool realtime)
    {
        var r = Read(Path.Combine(folder, "capture.json"));
        var raw = Frame(folder, r, 800, 600);
        var o = Get(r, "opening")!;
        var c = Get(o, "current")!;
        Require(I(c, "tick") == tick && B(o, "saw_lock") && I(c, "game_speed") == 2, "Missed authored tick/input/speed prerequisites");
        (double white, double mean) Region(int x, int y, int w, int h)
        {
            var bytes = Crop(raw, 3200, x, y, w, h);
            int count = bytes.Length / 4;
            return (Enumerable.Range(0, count).Count(i => bytes[i * 4] >= 250 && bytes[i * 4 + 1] >= 250 && bytes[i * 4 + 2] >= 250) / (double)count, Rgb(bytes).Average());
        }

        var world = Region(20, 50, 590, 490);
        var chrome = Region(650, 10, 140, 190);
        var facts = Obj("tick", tick, "white_fraction", world.white, "mean_brightness", world.mean, "chrome_white_fraction", chrome.white, "frame_sha256", Get(r, "frame.sha256"), "input_locked", Get(c, "input_locked"));
        if (realtime)
        {
            Require(WallClock(o), "Recovery must use ordinary host clock");
            var before = Marker(o, "SDK chrono start");
            var after = Marker(o, "SDK chrono finished");
            facts["wall_gap_ms"] = N(after, "wall_ms") - N(before, "wall_ms");
            facts["checks"] = Obj("logic_markers_run_at_authored_ticks", I(before, "tick") == 46 && I(after, "tick") == 151, "timer_advances_only_with_logic", N(before, "scenario_timer.remaining") - N(after, "scenario_timer.remaining") == 105, "prior_lock_retained_until_explicit_unlock", B(after, "input_locked"), "world_and_timer_continue_after_effect", N(c, "scenario_timer.remaining") == N(after, "scenario_timer.remaining") - 30, "input_and_cursor_restored", B(o, "saw_unlock") && !B(c, "input_locked") && I(c, "cursor_depth") == 0, "normal_keyboard_works", Keyboard(o), "normal_mouse_works", B(o, "unlocked_mouse_probe.released_buttons_admit_right_pan"));
        }

        return facts;
    }

    static JsonObject Pause(string folder)
    {
        var r = Read(Path.Combine(folder, "capture.json"));
        Frame(folder, r, 800, 600);
        var o = Get(r, "opening")!;
        var c = Get(o, "current")!;
        var before = Marker(o, "SDK pause start");
        var after = Marker(o, "SDK pause resumed");
        var checks = Obj("ordinary_wall_clock_not_exact_steps", WallClock(o), "authored_markers_in_order", I(before, "tick") == 46 && I(after, "tick") == 61, "native_game_speed_preserved", A(o, "observations").All(row => I(row, "game_speed") == 2), "logic_timer_advances_only_fifteen_frames", N(before, "scenario_timer.remaining") - N(after, "scenario_timer.remaining") == 15, "existing_lock_retained_until_explicit_unlock", B(before, "input_locked") && B(after, "input_locked"), "normal_logic_and_timer_continue", I(c, "tick") == 91 && N(c, "scenario_timer.remaining") == N(after, "scenario_timer.remaining") - 30, "final_input_and_cursor_restored", Unlocked(o), "normal_keyboard_input_works", Keyboard(o), "normal_mouse_input_works", Mouse(o));
        JsonObject Brief(JsonNode row) => Obj("tick", Get(row, "tick"), "wall_ms", Get(row, "wall_ms"), "timer", Get(row, "scenario_timer"));
        return Obj("checks", checks, "before", Brief(before), "after", Brief(after), "wall_gap_ms", N(after, "wall_ms") - N(before, "wall_ms"), "final_tick", Get(c, "tick"), "frame_sha256", Get(r, "frame.sha256"));
    }

    static JsonObject Radar(string folder, string log, bool paused)
    {
        var r = Read(Path.Combine(folder, "capture.json"));
        Frame(folder, r, 800, 600);
        var o = Get(r, "opening")!;
        var c = Get(o, "current")!;
        var before = Marker(o, "SDK radar start");
        var after = Marker(o, "SDK radar finished");
        var unlocked = A(o, "observations").First(row => I(row, "tick") >= 301 && !B(row, "input_locked"));
        var cues = "ABCD".Select(letter => Marker(o, $"SDK movie cue {letter}")).ToArray();
        var ticks = cues.Select(row => I(row, "tick")).ToArray();
        var walls = cues.Select(row => N(row, "wall_ms")).ToArray();
        var timers = cues.Select(row => N(row, "scenario_timer.remaining")).ToArray();
        var checks = Obj("real_wall_clock", WallClock(o), "authored_logic_markers", I(before, "tick") == 46 && I(after, "tick") == 241 && I(unlocked, "tick") == 301 && I(c, "tick") >= 301, "actual_movie_admitted", log.Contains($"Radar movie admitted: A01_P01e.BIK, source=movmd03.mix, pause={paused.ToString().ToLowerInvariant()}"), "distinct_video_times_reached", walls.Zip(walls.Skip(1)).All(x => x.First < x.Second) && walls[^1] - walls[0] >= 1700, "video_progression_matches_pause_mode", paused ? ticks.Distinct().Count() == 1 : ticks.Zip(ticks.Skip(1)).All(x => x.First < x.Second), "timer_matches_video_pause_mode", paused ? timers.Distinct().Count() == 1 : timers.Zip(timers.Skip(1)).All(x => x.First > x.Second), "timer_uses_logic_frames", N(before, "scenario_timer.remaining") - N(after, "scenario_timer.remaining") == 195, "prior_lock_retained", cues.All(row => B(row, "input_locked")) && B(after, "input_locked"), "subsequent_logic_and_timer_resume", I(c, "tick") - I(after, "tick") >= 60 && N(c, "scenario_timer.remaining") == N(after, "scenario_timer.remaining") - (I(c, "tick") - I(after, "tick")), "input_and_cursor_restored", Unlocked(o), "keyboard_restored", !B(o, "unlocked_arrow_probe.custom_binding") && Keyboard(o), "mouse_restored", Mouse(o), "movie_housing_retired", S(o, "radar_display.phase")is not "MovieOpening" and not "MovieRestoring", "native_speed_preserved", A(o, "observations").All(row => I(row, "game_speed") == 2));
        return Obj("checks", checks, "before", before, "after", after, "subtitle_cues", Arr(cues), "wall_gap_ms", N(after, "wall_ms") - N(before, "wall_ms"), "radar_display", Get(o, "radar_display"), "frame_sha256", Get(r, "frame.sha256"));
    }

    static int Manifest(string kind, Cli a, string self)
    {
        var client = a.Path("client");
        var fixture = a.Path("fixture");
        var output = a.Path("output");
        var manifest = Read(Path.Combine(fixture, "fixture.json"));
        if (kind == "map_area")
            Require(B(manifest, "passed"), "Ordinary geometry/checkpoint fixture must pass first");
        if (!a.Has("analyze-only"))
        {
            NewDirectory(output);
            if (kind != "fog")
                Prepare(a.Path("game"), output);
            foreach (var c in A(manifest, "cases"))
            {
                var name = kind == "fog" ? S(c, "name") : $"{S(c, "name")}-{I(c, "tick")}";
                string folder;
                if (kind == "fog")
                    folder = Capture(client, Path.Combine(fixture, name), output, name, $"campaign-all1-opening-tick-{I(c, "tick")}");
                else
                {
                    folder = Path.Combine(output, kind == "lighting" ? "capture-" + name : name);
                    var result = V.Run(client, new[] { "--tactical-capture", "map-observe-v1", "--profile", Path.Combine(fixture, S(c, "profile")), "--contract", a.Path("contract"), "--output", folder }, output, 130, Path.Combine(output, name + ".log"));
                    Console.WriteLine($"{name}: exit {result.Code}");
                    Require(result.Code == 0, $"Capture {name} failed; see retained log");
                }
            }

            var paths = new List<string>
            {
                client,
                Path.Combine(fixture, "fixture.json"),
                self
            };
            if (kind != "fog")
            {
                paths.Add(a.Path("contract"));
                paths.Add(Path.Combine(output, "config.toml"));
            }

            foreach (var c in A(manifest, "cases"))
            {
                var source = Path.Combine(fixture, S(c, "name"));
                if (kind == "fog")
                    paths.AddRange(new[] { "mission.ts", "sdk.ts", "ALL01UMD.MAP", "runtime.json", "config.toml" }.Select(n => Path.Combine(source, n)));
                else
                {
                    paths.Add(Path.Combine(fixture, S(c, "map")));
                    paths.Add(Path.Combine(fixture, S(c, "profile")));
                    paths.AddRange((kind == "lighting" ? new[] { "mission.ts", "sdk.ts", "runtime.json" } : new[] { "mission.ts", "sdk.ts", "continuous.json", "restored-165.json", "restored-195.json" }).Select(n => Path.Combine(source, n)));
                }
            }

            Write(Path.Combine(output, "inputs.json"), Obj(paths.Distinct().SelectMany(p => new object? [] { p, HashFile(p) }).ToArray()));
        }

        var checks = new JsonObject();
        var facts = new JsonObject();
        foreach (var c in A(manifest, "cases"))
        {
            var name = kind == "fog" ? S(c, "name") : $"{S(c, "name")}-{I(c, "tick")}";
            facts[name] = kind == "fog" ? ObserveFog(Path.Combine(output, name), Get(manifest, "cells")!) : kind == "lighting" ? ObserveLight(Path.Combine(output, "capture-" + name)) : ObserveArea(Path.Combine(output, name));
        }

        if (kind == "fog")
            CheckFog(fixture, manifest, facts, checks);
        else if (kind == "lighting")
            CheckLight(fixture, manifest, facts, checks);
        else
            CheckArea(fixture, manifest, facts, checks);
        var scope = kind == "fog" ? "Four TS campaign tasks, actual ALL1 opening client and raw flat terrain samples. Independent ordinary campaign simulation supplies sight/exploration observations; shell receipt does not expose those cells. No engine edits. Not moving scouts, elevated terrain, network, save compatibility or original-game pixel parity." : kind == "lighting" ? "Current fixed client, TS-created maps, existing Skirmish GPU capture, four terrain pixel samples, RGB/ambient inputs, transient effects and fade intervals. Dominator returns simulation ambient/RGB but retains per-cell Ground until a later refresh; independent control checks that behavior. No engine modifications. Not original-game parity, campaign GPU or full-state equivalence." : "TS Action40, twelve real Battle GPU frames, production radar recompose and normal minimap mouse conversion. Independent simulation checks original entity membership, flat terrain zones, retained building movement blockers, equal writers, and checkpoints at ticks165/195 through240. No engine edits. Not whole tactical clipping, elevation/bridges, all hierarchy levels, GUI load or full-state equivalence.";
        return Finish(output, Obj("facts", facts, "scope", scope, "verifier_sources", ToolSources(self)), checks);
    }

    static JsonObject ObserveFog(string folder, JsonNode cells)
    {
        var r = Read(Path.Combine(folder, "capture.json"));
        var raw = Frame(folder, r, 800, 600);
        var o = Get(r, "opening")!;
        var c = Get(o, "current")!;
        var camera = Get(c, "camera_origin")!;
        var samples = new JsonArray();
        foreach (var cell in A(cells))
        {
            int rx = I(cell, "0"), ry = I(cell, "1");
            int x = (int)Math.Round((rx - ry) * 30 - N(camera, "0")), y = (int)Math.Round((rx + ry) * 15 + 30 - N(camera, "1"));
            Require(x >= 12 && x < 620 && y >= 8 && y < 550, "Sample outside tactical viewport");
            var pixels = Crop(raw, 3200, x - 10, y - 4, 20, 8);
            samples.Add(Obj("cell", cell, "center", new[] { x, y }, "rgb_mean", Rgb(pixels), "sha256", Hash(pixels)));
        }

        return Obj("tick", Get(c, "tick"), "viewer", Get(c, "fog_viewer"), "camera", camera, "locked_then_unlocked", B(o, "saw_lock") && B(o, "saw_unlock") && !B(c, "input_locked"), "map_sha256", Get(r, "selected_map_source.source_sha256"), "campaign", Get(r, "startup.campaign.id"), "active_types", Get(c, "active_types"), "samples", samples, "sidebar_sha256", Hash(Crop(raw, 3200, 640, 0, 155, 550)));
    }

    static void CheckFog(string fixture, JsonNode manifest, JsonObject facts, JsonObject checks)
    {
        string? sdk = null;
        foreach (var c in A(manifest, "cases"))
        {
            var name = S(c, "name");
            var f = facts[name]!;
            var source = Path.Combine(fixture, name);
            checks[name + "_campaign_tick_viewer"] = N(f, "tick") == N(c, "tick") && S(f, "campaign") == "ALL1" && S(f, "viewer") == "Americans";
            checks[name + "_authored_lock_unlock"] = B(f, "locked_then_unlocked");
            checks[name + "_map_binding"] = S(f, "map_sha256") == HashFile(Path.Combine(source, "ALL01UMD.MAP")) && S(f, "map_sha256") == HashFile(Path.Combine(source, "install", "ALL01UMD.MAP"));
            checks[name + "_original_power_plant"] = Eq(Get(f, "active_types"), Obj("GAPOWR", 1));
            var runtime = Get(Read(Path.Combine(source, "runtime.json")), "-1")!;
            var cells = Get(runtime, "cells")!;
            checks[name + "_independent_simulation_flags"] = I(runtime, "tick") == 120 && B(runtime, "fog") == B(c, "fog") && S(runtime, "viewer") == "Americans";
            checks[name + "_independent_sight_exploration"] = B(cells, "0.visible") && B(cells, "0.revealed") && !B(cells, "1.visible") && B(cells, "1.revealed") == B(c, "reveal") && !B(cells, "2.visible") && !B(cells, "2.revealed");
            sdk ??= HashFile(Path.Combine(source, "sdk.ts"));
            checks[name + "_fixture_sdk_consistent"] = HashFile(Path.Combine(source, "sdk.ts")) == sdk;
        }

        JsonNode Sample(bool fog, bool reveal, int index) => Get(facts, $"fog_{fog.ToString().ToLowerInvariant()}_reveal_{reveal.ToString().ToLowerInvariant()}.samples.{index}")!;
        double Energy(JsonNode row) => A(row, "rgb_mean").Sum(v => N(v));
        var normal = Sample(false, true, 1);
        var fogged = Sample(true, true, 1);
        var values = facts.Select(p => p.Value!).ToArray();
        var energies = values.Select(f => Energy(Get(f, "samples.0")!)).ToArray();
        checks["explored_out_of_sight_is_darker_with_fog"] = Energy(normal) > 20 && Energy(fogged) < Energy(normal) * 0.8;
        checks["explored_out_of_sight_pixels_differ"] = S(normal, "sha256") != S(fogged, "sha256");
        checks["camera_identical_across_controls"] = values.All(f => Eq(Get(f, "camera"), Get(values[0], "camera")));
        checks["sidebar_identical_across_controls"] = values.Select(f => S(f, "sidebar_sha256")).Distinct().Count() == 1;
        checks["visible_terrain_brightness_within_ten_percent"] = energies.Min() > 20 && energies.Max() / energies.Min() < 1.1;
        checks["unexplored_terrain_black_across_controls"] = values.All(f => Energy(Get(f, "samples.2")!) == 0);
        checks["without_reveal_target_is_black"] = new[]
        {
            false,
            true
        }.All(f => Energy(Sample(f, false, 1)) == 0);
    }

    static JsonObject ObserveArea(string folder)
    {
        var r = Read(Path.Combine(folder, "capture.json"));
        var raw = Frame(folder, r, 1024, 768, true);
        var radar = Crop(raw, 4096, 860, 28, 158, 152);
        return Obj("complete", S(r, "status") == "COMPLETE" && B(r, "render.ready"), "tick", Get(r, "final.simulation_tick"), "source_sha256", Get(r, "map_source.source_sha256"), "radar_sha256", Hash(radar), "radar_rgb_mean", Rgb(radar).Average(), "camera", Get(r, "render.camera.top_left"), "gestures", Get(r, "observations.gesture_input.receipts") ?? new JsonArray());
    }

    static void CheckArea(string fixture, JsonNode manifest, JsonObject facts, JsonObject checks)
    {
        checks["ordinary_geometry_and_checkpoints"] = B(manifest, "passed");
        foreach (var c in A(manifest, "cases"))
        {
            var name = $"{S(c, "name")}-{I(c, "tick")}";
            var f = facts[name]!;
            checks[name + "_complete_tick_map"] = B(f, "complete") && N(f, "tick") == N(c, "tick") && S(f, "source_sha256") == HashFile(Path.Combine(fixture, S(c, "map")));
            checks[name + "_radar_has_pixels"] = N(f, "radar_rgb_mean") > 10;
            if (I(c, "tick") != 0)
            {
                var rows = A(f, "gestures").ToArray();
                checks[name + "_ordinary_minimap_input"] = rows.Length == 1 && B(rows[0], "neutral_input_restored") && N(rows[0], "issue_after_step") == N(c, "tick") - 1 && Eq(Get(rows[0], "minimap.resolved_position"), Node(new[] { 940, 100 }));
                Require(rows.Length == 1, "Expected one minimap gesture");
                double x = N(rows[0], "minimap.cell.0"), y = N(rows[0], "minimap.cell.1");
                bool cropped = (S(c, "name") != "control" && I(c, "tick")is 165 or 195) || (S(c, "name") == "shrink" && I(c, "tick") == 240);
                int left = cropped ? 20 : 2, top = cropped ? 20 : 4, w = cropped ? 24 : 60, h = cropped ? 24 : 54;
                checks[name + "_radar_target_uses_active_geometry"] = 64 + top * 2 < x + y && x + y <= 66 + (top + h) * 2 && x - y < (left + w) * 2 - 64 && y - x < 64 - left * 2;
            }
        }

        JsonNode? Target(string name) => Get(facts, name + ".gestures.0.minimap.cell");
        foreach (int tick in new[]
        {
            165,
            195,
            240
        }

        )
        {
            checks[$"shrink_{tick}_radar_pixels_differ_from_full"] = S(facts, $"shrink-{tick}.radar_sha256") != S(facts, $"control-{tick}.radar_sha256");
            checks[$"shrink_{tick}_same_click_targets_different_cell"] = !Eq(Target($"shrink-{tick}"), Target($"control-{tick}"));
        }

        checks["equal_writer_keeps_cropped_target"] = Eq(Target("cycle-165"), Target("cycle-195")) && Eq(Target("cycle-195"), Target("shrink-195"));
        checks["restoration_restores_radar_target"] = Eq(Target("cycle-240"), Target("control-240"));
        checks["restoration_restores_radar_pixels"] = S(facts, "cycle-240.radar_sha256") == S(facts, "control-240.radar_sha256");
        checks["initial_radar_pixels_identical"] = new[]
        {
            "control",
            "shrink",
            "cycle"
        }.Select(n => S(facts, n + "-0.radar_sha256")).Distinct().Count() == 1;
    }

    static JsonObject ObserveLight(string folder)
    {
        var r = Read(Path.Combine(folder, "capture.json"));
        var raw = Frame(folder, r, 1024, 768, true);
        var cells = new JsonArray();
        var crops = new List<byte>();
        foreach (var cell in A(r, "observations.frames.-1.terrain"))
        {
            var render = Get(cell, "render")!;
            int x = (int)Math.Round(N(render, "cell_center_world.0") - N(render, "camera_top_left.0")), y = (int)Math.Round(N(render, "cell_center_world.1") - N(render, "camera_top_left.1"));
            Require(x >= 15 && x < 840 && y >= 8 && y < 730, "Terrain sample outside unobstructed viewport");
            crops.AddRange(Crop(raw, 4096, x - 10, y - 4, 20, 8));
            cells.Add(Obj("cell", Get(cell, "cell"), "palette_light", Get(render, "palette_light"), "atlas", Get(render, "atlas_key"), "visible", Get(cell, "local_visibility"), "a_center", Get(render, "a_center"), "pixel_center", new[] { x, y }));
        }

        var pixels = crops.ToArray();
        return Obj("complete", S(r, "status") == "COMPLETE", "tick", Get(r, "final.simulation_tick"), "hidden", Get(r, "lifecycle.window_hidden"), "render_ready", Get(r, "render.ready"), "source_sha256", Get(r, "map_source.source_sha256"), "cells", cells, "rgb_mean", Rgb(pixels), "terrain_sha256", Hash(pixels), "sidebar_sha256", Hash(Crop(raw, 4096, 860, 0, 160, 700)), "command_results", Get(r, "observations.commands") ?? new JsonArray(), "shroud", Get(r, "loaded_session.options.shroud"), "fog_of_war", Get(r, "loaded_session.options.fog_of_war"));
    }

    static void CheckLight(string fixture, JsonNode manifest, JsonObject f, JsonObject checks)
    {
        foreach (var c in A(manifest, "cases"))
        {
            var name = $"{S(c, "name")}-{I(c, "tick")}";
            var item = f[name]!;
            checks[name + "_complete"] = B(item, "complete") && B(item, "hidden") && B(item, "render_ready") && N(item, "tick") == N(c, "tick");
            checks[name + "_source"] = S(item, "source_sha256") == HashFile(Path.Combine(fixture, S(c, "map")));
            checks[name + "_four_unshrouded_samples"] = !B(item, "shroud") && !B(item, "fog_of_war") && A(item, "cells").Count() == 4 && A(item, "cells").All(c => B(c, "visible.revealed") && I(c, "a_center") == 127);
        }

        checks["dim_pixels_darker"] = A(f, "dim-0.rgb_mean").Sum(v => N(v)) < A(f, "control-0.rgb_mean").Sum(v => N(v)) * 0.65;
        var names = new[]
        {
            "red",
            "green",
            "blue"
        };
        for (int channel = 0; channel < 3; channel++)
        {
            var rgb = A(f, names[channel] + "-0.rgb_mean").Select(v => N(v)).ToArray();
            checks[names[channel] + "_pixels_channel"] = rgb[channel] > 10 && Enumerable.Range(0, 3).Where(i => i != channel).All(i => rgb[i] < 1);
            checks[names[channel] + "_sidebar_unaffected"] = S(f, names[channel] + "-0.sidebar_sha256") == S(f, "control-0.sidebar_sha256");
        }

        checks["dim_sidebar_unaffected"] = S(f, "dim-0.sidebar_sha256") == S(f, "control-0.sidebar_sha256");
        checks["authored_pixels_differ"] = S(f, "authored-0.terrain_sha256") != S(f, "control-0.terrain_sha256");
        checks["authored_palette_differs"] = !Eq(Get(f, "authored-0.cells.0.palette_light"), Get(f, "control-0.cells.0.palette_light"));
        foreach (var(name, tick, returned)in new[]
        {
            ("storm", 300, 1000),
            ("nuke_fast", 260, 500),
            ("dominator_fast", 60, 500)
        }

        )
        {
            checks[name + "_terrain_pixels_change"] = S(f, $"{name}-{tick}.terrain_sha256") != S(f, $"authored-{tick}.terrain_sha256");
            checks[name + "_terrain_palette_changes"] = !Eq(Get(f, $"{name}-{tick}.cells.0.palette_light"), Get(f, $"authored-{tick}.cells.0.palette_light"));
            if (name != "dominator_fast")
                checks[name + "_terrain_returns"] = S(f, $"{name}-{returned}.terrain_sha256") == S(f, $"authored-{returned}.terrain_sha256");
        }

        var returnedPalette = A(f, "dominator_fast-500.cells.0.palette_light").Take(3);
        checks["dominator_returned_rgb"] = Eq(Arr(returnedPalette), Arr(A(f, "authored-500.cells.0.palette_light").Take(3)));
        checks["dominator_retained_ground_palette"] = Eq(Arr(A(f, "dominator_fast-500.cells").Select(c => Get(c, "palette_light"))), Arr(A(f, "dominator_retained_control-500.cells").Select(c => Get(c, "palette_light"))));
        checks["dominator_retained_ground_pixels"] = S(f, "dominator_fast-500.terrain_sha256") == S(f, "dominator_retained_control-500.terrain_sha256");
        var normal = Get(A(Read(Path.Combine(fixture, "dominator_fast", "runtime.json"))).First(row => I(row, "tick") == 500), "lighting")!;
        checks["dominator_simulation_ambient_returned"] = I(normal, "current_ambient") == 61 && I(normal, "target_ambient") == 61 && S(normal, "selected_profile") == "Normal";
        checks["dominator_not_initial_cell_pixels"] = S(f, "dominator_fast-500.terrain_sha256") != S(f, "authored-500.terrain_sha256");
        foreach (var(name, tick)in new[]
        {
            ("nuke", 260),
            ("dominator", 60)
        }

        )
            checks[name + "_interval_changes_pixels"] = S(f, $"{name}_fast-{tick}.terrain_sha256") != S(f, $"{name}_slow-{tick}.terrain_sha256");
        foreach (var name in new[]
        {
            "dominator_fast-60",
            "dominator_slow-60"
        }

        )
        {
            var commands = A(f, name + ".command_results").ToArray();
            checks[name + "_ordinary_launch"] = commands.Length == 1 && S(Get(commands[0], "bindings")!["/LaunchSuperWeapon/sw_type_id"], "type_id") == "PsychicDominatorSpecial" && S(commands[0], "owner") == "SDK lighting";
        }
    }

    record Mask((int X, int Y)[] White, (int X, int Y)[] Black);
    static Mask[] Shapes(string path)
    {
        var d = File.ReadAllBytes(path);
        int U16(int o) => System.Buffers.Binary.BinaryPrimitives.ReadUInt16LittleEndian(d.AsSpan(o));
        int U32(int o) => checked((int)System.Buffers.Binary.BinaryPrimitives.ReadUInt32LittleEndian(d.AsSpan(o)));
        Require(U16(0) == 0 && U16(2) == 24 && U16(4) == 64 && U16(6) == 3, "Requires the declared three-frame test SHP");
        return Enumerable.Range(0, 3).Select(i =>
        {
            int offset = U32(28 + i * 24);
            Require(U16(8 + i * 24) == 0 && U16(10 + i * 24) == 0 && U16(12 + i * 24) == 24 && U16(14 + i * 24) == 16 && d[16 + i * 24] == 0 && offset + 384 <= d.Length, "Unexpected test SHP frame");
            var pixels = d.AsSpan(offset, 384).ToArray();
            var white = pixels.Where(p => p != 0).GroupBy(p => p).OrderByDescending(g => g.Count()).First().Key;
            return new Mask(Enumerable.Range(0, 384).Where(j => pixels[j] == white).Select(j => (j % 24, j / 24)).ToArray(), Enumerable.Range(0, 384).Where(j => pixels[j] != 0 && pixels[j] != white).Select(j => (j % 24, j / 24)).ToArray());
        }).ToArray();
    }

    static JsonArray Rendered(byte[] raw, Mask[] masks)
    {
        var bright = new HashSet<(int, int)>();
        var dark = new HashSet<(int, int)>();
        for (int y = 260; y < 350; y++)
            for (int x = 360; x < 500; x++)
            {
                int p = (y * 800 + x) * 4;
                if (raw[p] >= 220 && raw[p + 1] >= 220 && raw[p + 2] >= 220)
                    bright.Add((x, y));
                if (raw[p] <= 35 && raw[p + 1] <= 35 && raw[p + 2] <= 35)
                    dark.Add((x, y));
            }

        var found = new List<(int F, int X, int Y)>();
        for (int i = 0; i < masks.Length; i++)
        {
            var m = masks[i];
            foreach (var(x, y)in bright)
            {
                int ox = x - m.White[0].X, oy = y - m.White[0].Y;
                if (m.White.All(p => bright.Contains((ox + p.X, oy + p.Y))) && m.Black.All(p => dark.Contains((ox + p.X, oy + p.Y))))
                    found.Add((i + 1, ox, oy));
            }
        }

        return Arr(found.OrderBy(x => x.F).ThenBy(x => x.X).ThenBy(x => x.Y).Select(x => Obj("frame", x.F, "top_left", new[] { x.X, x.Y })));
    }

    static void Talk(Cli a, string client, string fixture, string control, string output, JsonObject checks, JsonObject observations, JsonObject report)
    {
        var masks = Shapes(Path.Combine(fixture, "talkbubl.shp"));
        var blank = Enumerable.Range(0, 800 * 600).SelectMany(_ => new byte[] { 80, 80, 80, 255 }).ToArray();
        bool detector = Rendered(blank, masks).Count == 0;
        for (int i = 0; i < masks.Length; i++)
        {
            var raw = (byte[])blank.Clone();
            foreach (var(points, color)in new[]
            {
                (masks[i].White, (byte)252),
                (masks[i].Black, (byte)0)
            }

            )
                foreach (var(x, y)in points)
                {
                    int p = ((y + 300) * 800 + x + 420) * 4;
                    raw[p] = raw[p + 1] = raw[p + 2] = color;
                    raw[p + 3] = 255;
                }

            detector &= Eq(Rendered(raw, masks), Arr(new[] { Obj("frame", i + 1, "top_left", new[] { 420, 300 }) }));
        }

        checks["detector_rejects_blank_and_distinguishes_all_frames"] = detector;
        Require(File.ReadAllBytes(Path.Combine(fixture, "talkbubl.shp")).SequenceEqual(File.ReadAllBytes(Path.Combine(control, "talkbubl.shp"))), "Control must use the same shape resource");
        checks["ordinary_runtime_cues"] = B(Read(Path.Combine(fixture, "talk-runtime-report.json")), "passed");
        checks["control_has_no_cues"] = B(Read(Path.Combine(control, "talk-runtime-report.json")), "passed");
        var expected = a.Has("expiry") ? new (int Tick, int? Frame)[]
        {
            (46, 1),
            (120, null)
        }

        : new (int, int? )[]
        {
            (60, 1),
            (90, 2),
            (120, 2),
            (150, null),
            (180, 3),
            (210, null)
        };
        foreach (var(name, source)in new[]
        {
            ("authored", fixture),
            ("control", control)
        }

        )
        {
            var group = new JsonObject();
            observations[name] = group;
            foreach (var(tick, want)in expected)
            {
                var folder = Capture(client, source, output, $"{name}-{tick}", $"campaign-all1-opening-tick-{tick}");
                var r = Read(Path.Combine(folder, "capture.json"));
                var raw = Frame(folder, r, 800, 600);
                var o = Get(r, "opening")!;
                var c = Get(o, "current")!;
                Require(I(c, "tick") == tick && B(o, "saw_lock") && B(o, "saw_unlock") && !B(c, "input_locked") && A(c, "teams").Count() == 1 && Eq(Get(c, "camera.view_center_world_pixels"), Node(new[] { -1800.0, 2130.0 })) && N(c, "camera.zoom") == 1, "Capture missed authored actor/camera/input prerequisites");
                var shapes = Rendered(raw, masks);
                group[tick.ToString()] = Obj("tick", tick, "rendered_shapes", shapes, "members", Get(c, "teams.0.members"), "frame_sha256", Get(r, "frame.sha256"), "wall_ms", Get(c, "wall_ms"), "message_visits", Arr(A(o, "observations").Where(row => Get(row, "messages")is JsonArray { Count: > 0 }).Select(row => Obj("tick", Get(row, "tick"), "wall_ms", Get(row, "wall_ms")))));
                int? wanted = name == "authored" ? want : null;
                checks[$"{name}_{tick}_shape"] = Eq(Arr(A(shapes).Select(s => Get(s, "frame"))), Node(wanted.HasValue ? new[] { wanted.Value } : Array.Empty<int>()));
            }
        }

        var first = Get(observations, $"authored.{expected[0].Item1}.members");
        checks["same_original_actor_across_all_captures"] = observations.All(g => ((JsonObject)g.Value!).All(p => Eq(Get(p.Value, "members"), first)));
        if (a.Has("expiry"))
        {
            var cues = A(Read(Path.Combine(fixture, "talk-runtime-report.json")), "cues").ToArray();
            checks["single_cue_without_clear_or_replacement"] = cues.Length == 1 && I(cues[0], "value") == 1 && I(cues[0], "tick") == 46;
            checks["native_duration_is_thirty_16ms_buckets"] = cues.Length == 1 && I(cues[0], "duration") == 30;
            var ages = new JsonObject();
            foreach (int tick in new[]
            {
                46,
                120
            }

            )
            {
                var f = Get(observations, $"authored.{tick}")!;
                var request = A(f, "message_visits").First(row => I(row, "tick") == 46);
                ages[tick.ToString()] = N(f, "wall_ms") - N(request, "wall_ms");
            }

            report["observed_wall_age_ms"] = ages;
            checks["visible_before_wall_deadline"] = N(ages, "46") >= 0 && N(ages, "46") < 480;
            checks["absent_after_wall_deadline"] = N(ages, "120") >= 480;
        }

        report["shape_sha256"] = HashFile(Path.Combine(fixture, "talkbubl.shp"));
        report["scope"] = a.Has("expiry") ? "Current-client GPU display then natural wall-clock expiry of a single TS speech bubble, plus no-cue controls. Uses declared test artwork; not original artwork or GUI save/load." : "Current-client hidden GPU output of a TS-recruited actor and declared test SHP; three frames, missing-team no-op, team/global clear. Not original artwork, natural wall-clock expiry, whole-scene parity or GUI save/load.";
    }

    static readonly int[] VisibilityTicks =
    {
        0,
        30,
        32,
        60,
        90,
        120,
        122,
        150,
        180,
        210,
        250,
        270,
        300,
        360,
        420,
        600
    };
    static (JsonObject Facts, byte[] Raw, int Stride) VisibilityFrame(string root, string name)
    {
        var folder = Path.Combine(root, "capture-" + name);
        var r = Read(Path.Combine(folder, "capture.json"));
        var raw = Frame(folder, r, 1024, 768, true);
        var observed = Get(r, "observations.frames.-1")!;
        var sidebar = Get(r, "observations.sidebar.frames.-1")!;
        var cells = new JsonObject();
        var world = new JsonObject();
        foreach (var row in A(observed, "terrain"))
        {
            var key = string.Join(',', A(row, "cell").Select(v => I(v)));
            cells[key] = Node(Get(row, "local_visibility"));
            world[key] = Node(Get(row, "render.cell_center_world"));
        }

        Png(Path.Combine(root, $"preview-{name}.png"), raw, 1024, 768, 4096);
        return (Obj("tick", Get(r, "final.simulation_tick"), "complete", S(r, "status") == "COMPLETE", "hidden", Get(r, "lifecycle.window_hidden"), "render_ready", Get(r, "render.ready"), "camera", Get(r, "render.camera.top_left"), "cells", cells, "cell_world", world, "sidebar_rendered", Get(sidebar, "rendered"), "sidebar", Get(sidebar, "sidebar"), "instances", Get(r, "render.instance_counts"), "gestures", Get(r, "observations.gesture_input"), "frame_sha256", Get(r, "frame.sha256")), raw, 4096);
    }

    static JsonObject AnalyzeVisibility(string root)
    {
        var names = VisibilityTicks.Select(t => t.ToString()).Append("event-review").ToArray();
        var captures = names.ToDictionary(n => n, n => VisibilityFrame(root, n));
        var facts = new JsonObject();
        foreach (var p in captures)
            facts[p.Key] = p.Value.Facts;
        var checks = new JsonObject();
        bool Revealed(string name, string cell) => B(facts, $"{name}.cells.{cell}.revealed");
        bool Centered(string name, string cell)
        {
            var f = facts[name]!;
            return Math.Abs(N(f, "camera.0") + 428 - N(f, $"cell_world.{cell}.0")) <= 1 && Math.Abs(N(f, "camera.1") + 368 - N(f, $"cell_world.{cell}.1")) <= 1;
        }

        byte[] Cameo(string name, string type)
        {
            var c = captures[name];
            var item = A(c.Facts, "sidebar.items").First(i => S(i, "type_id") == type);
            return Crop(c.Raw, c.Stride, I(item, "rect.0"), I(item, "rect.1"), I(item, "rect.2"), I(item, "rect.3"));
        }

        long Energy(byte[] p) => Enumerable.Range(0, p.Length / 4).Sum(i => (long)p[i * 4] + p[i * 4 + 1] + p[i * 4 + 2]);
        var flash = Cameo("30", "E1");
        var normal = Cameo("32", "E1");
        var expired = Cameo("122", "E1");
        checks["all_captures_complete_hidden_and_ready"] = facts.All(f => B(f.Value, "complete") && B(f.Value, "hidden") && B(f.Value, "render_ready") && B(f.Value, "sidebar_rendered"));
        checks["all_requested_ticks_reached"] = VisibilityTicks.All(t => I(facts, t + ".tick") == t) && I(facts, "event-review.tick") == 210;
        checks["initial_target_and_far_cell_shrouded"] = !Revealed("0", "80,100") && !Revealed("0", "115,100");
        checks["local_reveal_opens_target_but_not_far_cell"] = Revealed("30", "80,100") && Revealed("30", "85,100") && !Revealed("30", "115,100");
        checks["local_conceal_closes_target"] = !Revealed("60", "80,100") && !Revealed("60", "85,100");
        checks["zone_reveal_reaches_far_cell"] = Revealed("90", "80,100") && Revealed("90", "115,100");
        checks["reshroud_closes_target_and_keeps_own_base_sight"] = !Revealed("120", "80,100") && B(facts, "120.cells.40,100.visible");
        checks["whole_map_reveal_opens_all_watched_cells"] = ((JsonObject)Get(facts, "150.cells")!).All(p => B(p.Value, "revealed"));
        checks["grow_shroud_preserves_whole_map_reveal"] = ((JsonObject)Get(facts, "180.cells")!).All(p => B(p.Value, "revealed"));
        checks["jump_centers_target"] = Centered("30", "80,100");
        checks["home_changes_camera"] = !Eq(Get(facts, "210.camera"), Get(facts, "180.camera"));
        checks["authored_infantry_tab_rendered"] = S(facts, "30.sidebar.active_tab") == "infantry";
        checks["authored_building_tab_rendered"] = S(facts, "210.sidebar.active_tab") == "building";
        checks["selected_cameo_visibly_pulses"] = Energy(flash) > Energy(normal) * 1.15;
        checks["selected_cameo_returns_to_normal_after_deadline"] = expired.SequenceEqual(normal);
        checks["other_cameo_unchanged_during_pulse"] = Cameo("30", "ENGINEER").SequenceEqual(Cameo("32", "ENGINEER"));
        checks["radar_online_before_outage"] = I(facts, "270.instances.minimap") > 0;
        checks["radar_outage_hides_minimap"] = I(facts, "300.instances.minimap") == 0 && I(facts, "360.instances.minimap") == 0;
        checks["radar_recovers_after_duration_and_open_animation"] = I(facts, "600.instances.minimap") > 0;
        checks["remapped_key_reviews_authored_radar_alert"] = Centered("event-review", "100,85") && !Eq(Get(facts, "event-review.camera"), Get(facts, "210.camera"));
        return Obj("checks", checks, "captures", facts, "cameo_rgb_sums", Obj("flashed", Energy(flash), "normal", Energy(normal), "expired", Energy(expired)));
    }

    static int Visibility(Cli a, string self)
    {
        var client = a.Path("client");
        var fixture = a.Path("fixture");
        var pan = a.Path("pan-fixture");
        var output = a.Path("output");
        var contract = a.Path("contract");
        string? reuse = a.Has("reuse-visibility") ? a.Path("reuse-visibility") : null;
        var names = VisibilityTicks.Select(t => t.ToString()).Append("event-review").ToArray();
        if (reuse != null)
        {
            var previous = Read(Path.Combine(reuse, "report.json"));
            foreach (var(key, path)in new[]
            {
                ("client_sha256", client),
                ("source_sha256", Path.Combine(fixture, "mission.ts")),
                ("contract_sha256", contract)
            }

            )
                Require(S(previous, key) == HashFile(path), "Reuse fingerprint mismatch: " + key);
            foreach (var name in names)
            {
                var r = Read(Path.Combine(reuse, "capture-" + name, "capture.json"));
                foreach (var(path, hash)in new[]
                {
                    (Path.Combine(fixture, $"profile-{name}.json"), S(r, "profile.sha256")),
                    (Path.Combine(fixture, "config.toml"), S(r, "inputs.config.sha256")),
                    (S(r, "map_source.path"), S(r, "map_source.source_sha256"))
                }

                )
                    Require(HashFile(path) == hash, "Reuse input changed: " + path);
            }

            AnalyzeVisibility(reuse);
        }

        NewDirectory(output);
        JsonObject report;
        var checks = new JsonObject();
        try
        {
            foreach (var name in names)
            {
                var folder = Path.Combine(output, "capture-" + name);
                if (reuse != null)
                    CopyTree(Path.Combine(reuse, "capture-" + name), folder);
                else
                {
                    var result = V.Run(client, new[] { "--tactical-capture", "map-observe-v1", "--profile", Path.Combine(fixture, $"profile-{name}.json"), "--contract", contract, "--output", folder }, fixture, 130, Path.Combine(output, $"client-{name}.log"));
                    Require(result.Code == 0, $"Capture {name}: client exit {result.Code}");
                }
            }

            foreach (int tick in new[]
            {
                30,
                60,
                90,
                150
            }

            )
                Capture(client, pan, output, $"pan-{tick}", $"campaign-all1-opening-tick-{tick}");
            report = AnalyzeVisibility(output);
            Merge(checks, Get(report, "checks"));
            var facts = new JsonObject();
            foreach (int tick in new[]
            {
                30,
                60,
                90,
                150
            }

            )
            {
                var folder = Path.Combine(output, $"pan-{tick}");
                var r = Read(Path.Combine(folder, "capture.json"));
                var raw = Frame(folder, r, 800, 600);
                Png(Path.Combine(output, $"preview-pan-{tick}.png"), raw, 800, 600, 3200);
                facts[tick.ToString()] = Obj("tick", Get(r, "opening.current.tick"), "camera", Get(r, "opening.current.camera"), "origin", Get(r, "opening.current.camera_origin"), "frame_sha256", Get(r, "frame.sha256"));
            }

            bool Near(string key, double x, double y) => Math.Abs(N(facts, key + ".camera.view_center_world_pixels.0") - x) <= 1 && Math.Abs(N(facts, key + ".camera.view_center_world_pixels.1") - y) <= 1;
            checks["pan_capture_ticks_reached"] = new[]
            {
                30,
                60,
                90,
                150
            }.All(t => I(facts, t + ".tick") == t);
            checks["pan_starts_at_authored_base_waypoint"] = Near("30", -1800, 2130);
            checks["pan_has_active_intermediate_frame"] = N(facts, "60.camera.focus_rate_bits") != 0 && N(facts, "60.camera.focus_progress_bits") != 0 && !Eq(Get(facts, "60.camera.view_center_world_pixels"), Get(facts, "30.camera.view_center_world_pixels")) && !Eq(Get(facts, "60.camera.view_center_world_pixels"), Get(facts, "90.camera.view_center_world_pixels"));
            checks["pan_finishes_at_authored_target"] = Near("90", -600, 2730) && N(facts, "90.camera.focus_rate_bits") == 0;
            checks["home_returns_to_local_base"] = Near("150", -1620, 2265) && N(facts, "150.camera.focus_rate_bits") == 0;
            report["pan_captures"] = facts;
            var local = Read(Path.Combine(fixture, "local-size-report.json"));
            report["local_size"] = local;
            checks["headless_local_size_runtime"] = B(local, "passed");
        }
        catch (Exception e)
        {
            report = Obj("analysis_error", e.Message);
            checks["verification_completed"] = false;
        }

        report["scope"] = "Current-client GPU fog/sidebar/camera/minimap and radar review, plus ordinary headless LocalSize authority. Selected cameo pixels and camera motion are checked; PNG previews support inspection. Not native-game pixel parity, all zone geometry, GPU LocalSize clipping or GUI save/load acceptance. Radar review uses isolated configurable J binding.";
        Fingerprints(report, ("client_sha256", client), ("source_sha256", Path.Combine(fixture, "mission.ts")), ("pan_source_sha256", Path.Combine(pan, "mission.ts")), ("contract_sha256", contract));
        report["reused_visibility_capture_root"] = reuse;
        report["verifier_sources"] = ToolSources(self);
        return Finish(output, report, checks);
    }
}
