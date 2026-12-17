#!/usr/bin/env dotnet
#:property TargetFramework=net10.0
#:property PublishAot=false
#:include lib/Verification.cs
using System.Diagnostics;
using System.Text;
using System.Text.Json.Nodes;
using static V;

return Guard(() => MapCutAcceptance.Run(args));

// The runner owns the disposable editor. This client controls it only through MCP.
static class MapCutAcceptance
{
    static JsonObject Rect(int x1, int y1, int x2, int y2) => Obj("rectangle", new JsonArray(new JsonArray(x1, y1), new JsonArray(x2, y2)));
    static string CellKey(JsonNode row) => $"{I(row, "cell.0"):D5},{I(row, "cell.1"):D5}";
    public static int Run(string[] args)
    {
        var cli = new Cli(args, "Verify plateau rectangle cuts, connected cliff line cuts and road axis locking through a disposable editor's official MCP bridge. Checks actual terrain, preview/apply/retry/undo/redo, rejected paths and save/reopen.", "game-dir", "bridge output client-id");
        if (cli.Help) return 0;
        string output = cli.Path("output", "target/agent-smoke-map-cut"), bridge = cli.Path("bridge", "target/debug/ra2-map-mcp.exe"), game = cli.Path("game-dir");
        Require(File.Exists(bridge) && Directory.Exists(game), "Provide an existing bridge and game directory");
        string? local = Environment.GetEnvironmentVariable("LOCALAPPDATA");
        Require(!string.IsNullOrWhiteSpace(local), "Inherit the isolated editor's LOCALAPPDATA");
        string normal = Path.Combine(Environment.GetFolderPath(Environment.SpecialFolder.UserProfile), "AppData", "Local");
        Require(!string.Equals(Path.GetFullPath(local!).TrimEnd('\\', '/'), Path.GetFullPath(normal).TrimEnd('\\', '/'), StringComparison.OrdinalIgnoreCase), "Use an isolated LOCALAPPDATA");
        NewDirectory(output);
        var calls = new JsonArray(); var checks = new JsonObject();
        var report = Obj("sources", ToolSources(Self()), "bridge_sha256", HashFile(bridge), "game_directory", game, "localappdata", local,
            "fixture", Obj("size", new JsonArray(60, 60), "level", 4, "plateau", Rect(40, 40, 64, 64), "nested_plateau", Rect(48, 48, 58, 58), "observation", Rect(23, 39, 76, 76)),
            "candidate_terrain", "Sparse terrain candidates do not expose numeric candidate inspection. Preview is checked for no live writes; committed, undone, redone and reopened cells are inspected independently.");
        using var journal = new StreamWriter(new FileStream(Path.Combine(output, "calls.jsonl"), FileMode.CreateNew), new UTF8Encoding(false)) { AutoFlush = true };
        using var process = Start(bridge, ["--client-id", cli.Text("client-id", "map-cut-" + Guid.NewGuid().ToString("N"))]);
        var stderr = process.StandardError.ReadToEndAsync(); int sequence = 0;
        void Send(JsonObject message) { message["jsonrpc"] = "2.0"; process.StandardInput.WriteLine(message.ToJsonString()); process.StandardInput.Flush(); }
        JsonNode Rpc(string method, JsonObject arguments)
        {
            int id = ++sequence; Send(Obj("id", id, "method", method, "params", arguments));
            while (true)
            {
                var line = process.StandardOutput.ReadLineAsync().WaitAsync(TimeSpan.FromSeconds(120)).GetAwaiter().GetResult();
                Require(line != null, "MCP bridge exited"); var response = JsonNode.Parse(line!)!;
                if (Get(response, "id") == null) continue;
                Require(I(response, "id") == id && Get(response, "error") == null, response.ToJsonString());
                return Required(response, "result").DeepClone();
            }
        }
        JsonNode Tool(string name, JsonObject arguments, bool expectedError = false)
        {
            var timer = Stopwatch.StartNew();
            while (true)
            {
                var response = Rpc("tools/call", Obj("name", name, "arguments", arguments));
                var result = Get(response, "structuredContent")?.DeepClone() ?? JsonNode.Parse(S(A(response, "content").First(c => S(c, "type") == "text"), "text"))!;
                bool failed = Get(response, "isError")?.GetValue<bool>() == true || Get(result, "error") != null;
                var evidence = Obj("tool", name, "input", arguments, "result", result, "is_error", failed, "expected_error", expectedError);
                calls.Add(evidence.DeepClone()); journal.WriteLine(evidence.ToJsonString());
                if (failed && Get(result, "error.code")?.GetValue<string>() == "editor_busy" && timer.Elapsed < TimeSpan.FromSeconds(30)) { Thread.Sleep(100); continue; }
                Require(failed == expectedError, $"{name}: expected error={expectedError}; {result}"); return result;
            }
        }
        void Check(string name, bool condition, string message) { checks[name] = condition; Require(condition, message); }
        JsonNode State() => Tool("editor_get_state", Obj("capture_context", true));
        JsonNode Ready()
        {
            var timer = Stopwatch.StartNew();
            while (true)
            {
                var state = State();
                if (S(state, "status") == "ready" && new[] { "loading", "assets", "refresh", "saving", "gesture", "dialog" }.All(key => !B(state, "busy." + key))) return state;
                Require(timer.Elapsed < TimeSpan.FromSeconds(180), "Editor did not become idle: " + state); Thread.Sleep(100);
            }
        }
        JsonNode Await(string tool, string field, string reference, string expected)
        {
            var timer = Stopwatch.StartNew();
            while (true)
            {
                var input = Obj(field, reference); if (tool == "editor_job") input["op"] = "get";
                var result = Tool(tool, input); string status = S(result, "status"); if (status == expected) return result;
                Require(status is not ("failed" or "cancelled" or "discarded" or "released"), result.ToJsonString());
                Require(timer.Elapsed < TimeSpan.FromSeconds(180), "Operation timed out: " + result); Thread.Sleep(100);
            }
        }
        JsonNode Context(JsonObject? scope = null) => Tool("editor_get_context", Obj("scope", scope ?? Rect(23, 39, 76, 76)));
        JsonArray Terrain()
        {
            var context = Context(); var rows = new List<JsonNode>();
            for (int offset = 0; ;)
            {
                var page = Tool("map_inspect", Obj("context_ref", S(context, "context_ref"), "offset", offset));
                rows.AddRange(A(page, "items").Where(row => Get(row, "terrain") != null).Select(row => (JsonNode)Obj("cell", Required(row, "cell"), "terrain", Required(row, "terrain"), "overlay", Required(row, "overlay"))));
                if (Get(page, "next_offset") == null) break;
                int next = I(page, "next_offset"); Require(next > offset, "Terrain inspection pagination made no progress"); offset = next;
            }
            Require(rows.Count == 2052 && rows.Select(CellKey).Distinct(StringComparer.Ordinal).Count() == rows.Count, "Observation must contain all 2052 cells exactly once");
            return Arr(rows.OrderBy(CellKey, StringComparer.Ordinal));
        }
        JsonArray Query(JsonObject query)
        {
            var context = Context(); var rows = new JsonArray();
            for (int offset = 0; ;)
            {
                var page = Tool("editor_query", Obj("context_id", S(context, "context_ref"), "query", query, "offset", offset, "limit", 100));
                foreach (var row in A(page, "items")) rows.Add(row.DeepClone());
                if (Get(page, "next_offset") == null) { Require(rows.Count == I(page, "total"), "Query omitted rows"); return rows; }
                int next = I(page, "next_offset"); Require(next > offset, "Query pagination made no progress"); offset = next;
            }
        }
        JsonNode At(JsonArray rows, int x, int y) => A(rows).Single(r => I(r, "cell.0") == x && I(r, "cell.1") == y);
        int Level(JsonArray rows, int x, int y) => I(At(rows, x, y), "terrain.level");
        void History(string direction)
        {
            var context = Context(); Tool("history_step", Obj("context_ref", S(context, "context_ref"), "direction", direction, "expected_token", S(context, direction + "_token"))); Ready();
        }
        JsonObject Arguments(string name, JsonNode[] operations, JsonObject? scope = null) => Obj("context_id", S(Context(scope), "context_ref"), "request_id", name + "-preview", "mode", "preview", "scope_policy", "expand", "operations", new JsonArray(operations));
        JsonArray Exercise(string name, JsonNode operation, Action<JsonArray, JsonNode> assert, JsonObject? scope = null)
        {
            var beforeState = Ready(); var before = Terrain();
            var input = Arguments(name, [operation], scope); var preview = Tool("terrain_edit", input.DeepClone().AsObject());
            Check(name + "_preview_retains_changes", !B(preview, "applied") && I(preview, "changed_targets") > 0, "Operation did not prepare real terrain changes");
            Check(name + "_preview_no_write", Eq(Ready()["document"], beforeState["document"]) && Eq(Terrain(), before), "Preview changed live terrain or history");
            var repeated = Tool("terrain_edit", input); Check(name + "_preview_retry", S(repeated, "plan_id") == S(preview, "plan_id") && Eq(Ready()["document"], beforeState["document"]), "Preview retry changed its candidate or live history");
            var applyInput = Obj("plan_id", S(preview, "plan_id"), "generation", 1, "request_id", name + "-apply");
            var applied = Tool("edit_apply", applyInput.DeepClone().AsObject());
            if (Get(applied, "status")?.GetValue<string>() == "preparing") applied = Await("edit_status", "plan_id", S(preview, "plan_id"), "applied");
            var afterState = Ready(); var after = Terrain();
            Check(name + "_actual_terrain_changed", !Eq(after, before), "Accepted operation did not change actual terrain"); assert(after, preview);
            Write(Path.Combine(output, name + "-before.json"), before); Write(Path.Combine(output, name + "-after.json"), after); Write(Path.Combine(output, name + "-preview.json"), preview);
            var retry = Tool("edit_apply", applyInput); Check(name + "_apply_retry", S(retry, "transaction_ref") == S(applied, "transaction_ref") && Eq(Ready()["document"], afterState["document"]) && Eq(Terrain(), after), "Apply retry changed actual terrain or history");
            History("undo"); Check(name + "_undo_exact", Eq(Terrain(), before), "One undo did not restore exact terrain/overlay data");
            History("redo"); Check(name + "_redo_exact", Eq(Terrain(), after), "One redo did not restore exact terrain/overlay data");
            return after;
        }
        void Reject(string name, params JsonNode[] operations)
        {
            var state = Ready(); var before = Terrain(); var input = Arguments(name, operations); input["mode"] = "apply";
            var result = Tool("terrain_edit", input, true);
            Check(name + "_rejected", Get(result, "error.code") != null, "Invalid operation did not return an error");
            Check(name + "_zero_write", Eq(Ready()["document"], state["document"]) && Eq(Terrain(), before), "Rejected operation changed terrain or history");
        }
        JsonObject Road(bool axisLock, int endY = 49, bool cut = false) => Obj("op", "road_segment", "start", new JsonArray(25, 45), "end", new JsonArray(34, endY), "style", "paved", "cut", cut, "axis_lock", axisLock);
        try
        {
            report["server"] = Rpc("initialize", Obj("protocolVersion", "2025-11-25", "capabilities", new JsonObject(), "clientInfo", Obj("name", "map-cut-acceptance", "version", "1")));
            Send(Obj("method", "notifications/initialized"));
            var names = A(Rpc("tools/list", new JsonObject()), "tools").Select(t => S(t, "name")).ToHashSet(StringComparer.Ordinal);
            foreach (string tool in new[] { "editor_list_sessions", "editor_get_state", "editor_get_context", "editor_query", "map_inspect", "terrain_edit", "edit_apply", "history_step", "document_edit", "edit_status", "editor_map_view_state", "file_prepare", "file_apply", "editor_job" }) Require(names.Contains(tool), "Missing MCP tool: " + tool);
            Check("isolated_editor", A(Tool("editor_list_sessions", new JsonObject()), "sessions").Count() == 1, "Expected one disposable editor");
            var initial = State(); report["initial_state"] = initial.DeepClone();
            var created = Tool("document_edit", Obj("context_id", S(initial, "application_context_id"), "request_id", "cut-new", "mode", "apply", "dirty_policy", "discard", "operation", Obj("op", "new_blank", "directory", game, "options", Obj("title", "Map cut verification", "theater", "TEMPERATE", "width", 60, "height", 60, "level", 4, "players", 2))));
            Await("edit_status", "plan_id", S(created, "plan_id"), "applied"); Ready();
            var blank = Terrain(); Check("blank_level_four", A(blank).All(row => I(row, "terrain.level") == 4 && I(row, "overlay.0") == 255), "New blank fixture has unexpected heights or overlays");
            var view = Required(Tool("editor_map_view_state", new JsonObject()),"state"); report["terrain_options"] = Required(view, "terrain_options").DeepClone();
            report["supported_road_styles"]=Required(view,"supported_road_styles").DeepClone();
            Check("paved_road_supported", A(view, "supported_road_styles").Any(style => S(style) == "paved"), "Current theater has no paved road support");
            var templates = Query(Obj("kind", "terrain_templates")); Write(Path.Combine(output, "terrain-catalog.json"), templates);
            var geometry = A(templates).Where(t => I(t, "variant") == 0 && Get(t, "template.cells") is JsonArray).GroupBy(t => I(t, "raw")).ToDictionary(g => g.Key, g => Required(g.First(), "template.cells").AsArray());
            // Road ends can have terrain kind 14; use the prepared road group, including its ends and slopes.
            var roadTemplates=A(templates).Where(t=>I(t,"variant")==0&&S(t,"label").StartsWith("Paved Road",StringComparison.OrdinalIgnoreCase)).ToArray();
            var roadTiles=roadTemplates.Select(t=>I(t,"raw")).ToHashSet();Write(Path.Combine(output,"paved-road-catalog.json"),Arr(roadTemplates));
            Check("actual_paved_road_templates",roadTiles.Count>0,"Current catalog has no prepared paved-road templates");
            bool IsRoad(JsonNode row) => roadTiles.Contains(I(row,"terrain.tile"))&&geometry.TryGetValue(I(row, "terrain.tile"), out var cells) && I(row, "terrain.sub") < cells.Count && cells[I(row, "terrain.sub")] is JsonNode;
            var plateau = Exercise("plateau", Obj("op", "plateau", "base", 4), (rows, _) => {
                Check("plateau_probe_heights", Level(rows, 45, 52) == 8 && Level(rows, 59, 52) == 8 && Level(rows, 35, 52) == 4, "Plateau did not raise its interior four levels above the surrounding ground");
            }, Rect(40, 40, 64, 64));
            var nested = Exercise("nested-plateau", Obj("op", "plateau", "base", 8), (rows, _) => {
                Check("nested_plateau_probe_heights", Level(rows, 53, 53) == 12 && Level(rows, 45, 52) == 8, "Nested plateau did not raise one additional tier");
            }, Rect(48, 48, 58, 58));
            Exercise("rectangle-cut", Obj("op", "plateau_cut_rectangle", "start", new JsonArray(44, 52), "end", new JsonArray(52, 55)), (rows, plan) => {
                Check("rectangle_cut_inferred_base", I(plan, "results.0.resolved.base") == 8, "Rectangle cut did not infer the actual selected upper-wall tier");
                var lowered=A(rows).Where(r=>I(r,"cell.0") is >=44 and <=52&&I(r,"cell.1") is >=52 and <=55&&I(r,"terrain.level")==8&&Level(nested,I(r,"cell.0"),I(r,"cell.1"))==12).ToArray();
                Check("rectangle_cut_numeric_sides", lowered.Length>0 && Level(rows, 55, 53) == 12 && Level(rows, 45, 48) == 8, "Rectangle cut did not lower selected upper-tier cells while preserving unselected terraces");
                Write(Path.Combine(output,"rectangle-cut-lowered-cells.json"),Arr(lowered));
            });
            History("undo"); Check("rectangle_returns_to_nested_plateau", Eq(Terrain(), nested), "Rectangle fixture did not restore the exact nested plateau");
            History("undo"); Check("nested_returns_to_plateau", Eq(Terrain(), plateau), "Nested fixture did not restore the exact single-tier plateau");
            var line = Exercise("line-cut-left", Obj("op", "cliff_cut_line", "start", new JsonArray(52, 36), "end", new JsonArray(52, 66), "side", "left", "target", 5), (rows, plan) => {
                Check("line_cut_resolved_wall", Eq(Get(plan, "results.0.resolved.wall"), new JsonArray(52, 39)) && I(plan, "results.0.resolved.base") == 4 && I(plan, "results.0.resolved.target") == 5, "Line cut did not resolve the first actual north wall and requested target");
                Check("line_cut_left_numeric_sides", Level(rows, 59, 52) == 5 && Level(rows, 45, 52) == 8, "Left line cut changed the wrong side or ignored target height");
            });
            History("undo"); Check("left_line_returns_to_plateau", Eq(Terrain(), plateau), "Left-line fixture did not restore the exact plateau");
            Exercise("line-cut-right", Obj("op", "cliff_cut_line", "start", new JsonArray(52, 36), "end", new JsonArray(52, 66), "side", "right"), (rows, plan) => {
                Check("line_cut_default_target", I(plan, "results.0.resolved.target") == 4, "Default line-cut target differs from selected base");
                Check("line_cut_right_numeric_sides", Level(rows, 45, 52) == 4 && Level(rows, 59, 52) == 8, "Right line cut changed the wrong side");
            });
            History("undo"); Check("right_line_returns_to_plateau", Eq(Terrain(), plateau), "Right-line fixture did not restore the exact plateau");
            Exercise("line-cut-clamped", Obj("op", "cliff_cut_line", "start", new JsonArray(52, 36), "end", new JsonArray(52, 66), "side", "left", "target", 127), (rows, plan) => {
                Check("line_cut_clamped_target", I(plan, "results.0.resolved.target") == 7 && Level(rows, 59, 52) == 7 && Level(rows, 45, 52) == 8, "GUI target clamping did not produce base+3 on the selected side");
            });
            History("undo"); Check("clamped_line_returns_to_plateau", Eq(Terrain(), plateau), "Clamped-line fixture did not restore the exact plateau");
            var locked = Exercise("road-locked", Road(true), (rows, _) => {
                Check("locked_road_actual_templates", IsRoad(At(rows, 25, 45)) && IsRoad(At(rows, 34, 45)) && !IsRoad(At(rows, 34, 49)), "Locked road did not follow the dominant map axis using actual road TMPs");
                Check("locked_road_preserves_plateau", Level(rows, 45, 52) == 8 && Level(rows, 59, 52) == 8, "Road changed the distant plateau");
            });
            History("undo"); Check("locked_road_returns_to_plateau", Eq(Terrain(), plateau), "Locked road did not undo to exact plateau");
            Exercise("road-explicit-axis", Road(false, 45), (rows, _) => Check("axis_lock_matches_explicit_projection", Eq(rows, locked), "Axis lock differs from drawing the explicitly projected endpoint"));
            History("undo"); Check("explicit_road_returns_to_plateau", Eq(Terrain(), plateau), "Explicit road did not undo to exact plateau");
            var diagonal = Exercise("road-unlocked", Road(false), (rows, _) => {
                Check("unlocked_road_reaches_actual_endpoint", IsRoad(At(rows, 25, 45)) && IsRoad(At(rows, 34, 49)) && !Eq(rows, locked), "Unlocked road did not reach the requested diagonal endpoint or ignored axis_lock");
            });
            History("undo"); Check("unlocked_road_returns_to_plateau", Eq(Terrain(), plateau), "Unlocked road did not undo to exact plateau");
            Exercise("road-removal-fixture", Road(true), (rows, _) => Check("road_removal_starts_from_straight_road", Eq(rows, locked), "Road-removal fixture differs from the verified locked road"));
            var cutUnlocked = Exercise("road-cut-forced-lock", Road(false, 49, true), (rows, _) => Check("road_cut_removes_actual_tiles", !IsRoad(At(rows, 30, 45)) && !Eq(rows, locked), "Road removal did not remove actual road terrain"));
            History("undo"); Check("road_cut_returns_to_straight_road", Eq(Terrain(), locked), "Road-cut fixture did not restore straight road");
            Exercise("road-cut-explicit-lock", Road(true, 49, true), (rows, _) => Check("road_cut_always_locks_axis", Eq(rows, cutUnlocked), "Road removal changed behavior when axis_lock was already enabled"));
            History("undo"); Check("final_road_returns_to_straight_road", Eq(Terrain(), locked), "Road removal undo changed straight road");
            Reject("line-no-wall", Obj("op", "cliff_cut_line", "start", new JsonArray(25, 58), "end", new JsonArray(34, 58), "side", "left"));
            Reject("road-zero-length", Obj("op", "road_segment", "start", new JsonArray(30, 56), "end", new JsonArray(30, 56), "style", "paved"));
            Reject("rectangle-outside", Obj("op", "plateau_cut_rectangle", "start", new JsonArray(0, 0), "end", new JsonArray(1, 1)));
            Reject("line-outside", Obj("op", "cliff_cut_line", "start", new JsonArray(0, 0), "end", new JsonArray(52, 66), "side", "left"));
            Reject("atomic-valid-then-invalid", Obj("op", "cliff_cut_line", "start", new JsonArray(52, 36), "end", new JsonArray(52, 66), "side", "left", "target", 5), Obj("op", "road_segment", "start", new JsonArray(30, 56), "end", new JsonArray(30, 56), "style", "paved"));
            Exercise("saved-line-cut", Obj("op", "cliff_cut_line", "start", new JsonArray(52, 36), "end", new JsonArray(52, 68), "side", "left", "target", 5), (rows, _) => Check("saved_map_contains_actual_cut_and_road", Level(rows, 59, 52) == 5 && Level(rows, 45, 52) == 8 && IsRoad(At(rows, 30, 45)), "Final save fixture must contain the applied cut and actual road"));
            var savedTerrain = Terrain(); Write(Path.Combine(output, "saved-terrain.json"), savedTerrain);
            string mapPath = Path.Combine(output, "cut.map");
            var prepared = Tool("file_prepare", Obj("context_id", S(Context(), "context_ref"), "request_id", "cut-save", "operation", Obj("op", "save_map", "path", mapPath, "overwrite", "deny")));
            Await("editor_job", "reference", S(prepared, "file_plan_id"), "ready");
            Tool("file_apply", Obj("file_plan_id", S(prepared, "file_plan_id"), "generation", 1, "request_id", "cut-save-apply")); Await("editor_job", "reference", "cut-save-apply", "complete"); Ready();
            string savedHash = HashFile(mapPath); var state = State();
            var opened = Tool("document_edit", Obj("context_id", S(state, "application_context_id"), "request_id", "cut-reopen", "mode", "apply", "operation", Obj("op", "open", "directory", game, "path", mapPath)));
            Await("edit_status", "plan_id", S(opened, "plan_id"), "applied"); var reopened = Ready(); var reopenedTerrain = Terrain(); Write(Path.Combine(output, "reopened-terrain.json"), reopenedTerrain);
            Check("save_reopen_exact_numeric_terrain", Eq(savedTerrain, reopenedTerrain) && HashFile(mapPath) == savedHash && !B(reopened, "document.dirty"), "Save/reopen changed actual terrain/overlays or file bytes");
            Check("same_isolated_editor", S(reopened, "instance_id") == S(initial, "instance_id") && A(Tool("editor_list_sessions", new JsonObject()), "sessions").Count() == 1, "Editor instance changed");
            report["saved_map"] = Obj("path", mapPath, "sha256", savedHash); report["final_document"] = Required(reopened, "document").DeepClone(); checks["complete"] = true;
        }
        catch (Exception error) { checks["complete"] = false; report["failure"] = Obj("type", error.GetType().Name, "message", error.Message, "stack", error.StackTrace); Console.Error.WriteLine(error); }
        finally
        {
            Write(Path.Combine(output, "calls.json"), calls); process.StandardInput.Close();
            if (!process.WaitForExit(5000)) process.Kill(true);
            File.WriteAllText(Path.Combine(output, "bridge-stderr.log"), stderr.WaitAsync(TimeSpan.FromSeconds(10)).GetAwaiter().GetResult());
        }
        return Finish(output, report, checks);
    }
}
