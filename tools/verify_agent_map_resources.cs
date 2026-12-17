#!/usr/bin/env dotnet
#:property TargetFramework=net10.0
#:property PublishAot=false
#:include lib/Verification.cs
using System.Diagnostics;
using System.Text.Json.Nodes;
using static V;

return Guard(() => MapResourcesAcceptance.Run(args));

// Run against one disposable editor; all map mutations use its official MCP bridge.
static class MapResourcesAcceptance
{
    public static int Run(string[] args)
    {
        var cli = new Cli(args, "Verify resource count, density, placement, protection and saved map data. Replaces the disposable editor's current map.",
            "game-dir", "bridge output client-id");
        if (cli.Help) return 0;
        string output = cli.Path("output", "target/agent-smoke-map-resources");
        string bridge = cli.Path("bridge", "target/debug/ra2-map-mcp.exe");
        string game = cli.Path("game-dir");
        Require(File.Exists(bridge) && Directory.Exists(game), "Provide an existing bridge and game directory");
        NewDirectory(output);
        var calls = new JsonArray();
        var checks = new JsonObject();
        var report = Obj("sources", ToolSources(Self()), "bridge_sha256", HashFile(bridge), "game_directory", game);
        using var process = Start(bridge, ["--client-id", cli.Text("client-id", "map-resources-" + Guid.NewGuid().ToString("N"))]);
        var stderr = process.StandardError.ReadToEndAsync();
        int sequence = 0;
        void Send(JsonObject message)
        {
            message["jsonrpc"] = "2.0";
            process.StandardInput.WriteLine(message.ToJsonString());
            process.StandardInput.Flush();
        }
        JsonNode Rpc(string method, JsonObject arguments)
        {
            int id = ++sequence;
            Send(Obj("id", id, "method", method, "params", arguments));
            while (true)
            {
                var line = process.StandardOutput.ReadLineAsync().WaitAsync(TimeSpan.FromSeconds(120)).GetAwaiter().GetResult();
                Require(line != null, "MCP bridge exited");
                var response = JsonNode.Parse(line!)!;
                if (Get(response, "id") == null) continue;
                Require(I(response, "id") == id && Get(response, "error") == null, response.ToJsonString());
                return Required(response, "result").DeepClone();
            }
        }
        JsonNode Tool(string name, JsonObject arguments, bool error = false)
        {
            var timer = Stopwatch.StartNew();
            while (true)
            {
                var response = Rpc("tools/call", Obj("name", name, "arguments", arguments));
                var result = Get(response, "structuredContent")?.DeepClone()
                    ?? JsonNode.Parse(S(A(response, "content").First(c => S(c, "type") == "text"), "text"))!;
                bool failed = Get(response, "isError")?.GetValue<bool>() == true || Get(result, "error") != null;
                calls.Add(Obj("tool", name, "input", arguments, "result", result, "is_error", failed));
                if (failed && Get(result, "error.code")?.GetValue<string>() == "editor_busy" && timer.Elapsed < TimeSpan.FromSeconds(30))
                {
                    Thread.Sleep(100);
                    continue;
                }
                Require(failed == error, $"{name}: expected error={error}; {result}");
                return result;
            }
        }
        void Check(string name, bool condition, string message)
        {
            checks[name] = condition;
            Require(condition, message);
        }
        JsonNode State() => Tool("editor_get_state", Obj("capture_context", true));
        JsonNode Ready()
        {
            var timer = Stopwatch.StartNew();
            while (true)
            {
                var state = State();
                if (S(state, "status") == "ready" && !B(state, "busy.assets") && !B(state, "busy.refresh")) return state;
                Require(timer.Elapsed < TimeSpan.FromSeconds(120), "Editor did not become ready");
                Thread.Sleep(100);
            }
        }
        JsonNode Await(string tool, string field, string reference, string expected)
        {
            var timer = Stopwatch.StartNew();
            while (true)
            {
                var arguments = Obj(field, reference);
                if (tool == "editor_job") arguments["op"] = "get";
                var status = Tool(tool, arguments);
                string value = S(status, "status");
                if (value == expected) return status;
                Require(value is not ("failed" or "cancelled" or "discarded"), status.ToJsonString());
                Require(timer.Elapsed < TimeSpan.FromSeconds(120), "Operation timed out: " + status);
                Thread.Sleep(100);
            }
        }
        JsonObject Rectangle() => Obj("rectangle", new JsonArray(new JsonArray(60, 60), new JsonArray(68, 68)));
        JsonNode Context(JsonObject? scope = null) => Tool("editor_get_context", Obj("scope", scope ?? Rectangle()));
        JsonArray Query(JsonObject query)
        {
            var context = Context();
            var items = new JsonArray();
            for (int offset = 0; ;)
            {
                var page = Tool("editor_query", Obj("context_id", S(context, "context_ref"), "query", query, "offset", offset, "limit", 100));
                foreach (var item in A(page, "items")) items.Add(item.DeepClone());
                if (Get(page, "next_offset") == null)
                {
                    Require(items.Count == I(page, "total"), "Query pagination omitted records");
                    return items;
                }
                int next = I(page, "next_offset");
                Require(next > offset, "Query pagination made no progress");
                offset = next;
            }
        }
        JsonArray Inspect()
        {
            var context = Context();
            var cells = new List<JsonNode>();
            for (int offset = 0; ;)
            {
                var page = Tool("map_inspect", Obj("context_ref", S(context, "context_ref"), "offset", offset));
                cells.AddRange(A(page, "items").Where(row => Get(row, "terrain") != null).Select(row => (JsonNode)Obj(
                    "cell", Required(row, "cell"), "terrain", Required(row, "terrain"), "overlay", Required(row, "overlay"),
                    "mission_protected", Required(row, "mission_protected"))));
                if (Get(page, "next_offset") == null)
                {
                    Require(cells.Count == 81, "Expected all 81 actual fixture cells");
                    return Arr(cells.OrderBy(CellKey, StringComparer.Ordinal));
                }
                int next = I(page, "next_offset");
                Require(next > offset, "Inspection pagination made no progress");
                offset = next;
            }
        }
        JsonNode Mission()
        {
            var result = new JsonObject();
            foreach (string section in new[] { "Triggers", "Tags", "Events", "Actions", "CellTags" })
                result[section] = Arr(A(Query(Obj("kind", "ini_fields", "section", section))).Select(row => (JsonNode)Obj("key", row["key"], "value", row["value"]))
                    .OrderBy(row => S(row, "key"), StringComparer.Ordinal));
            result["objects"] = Arr(A(Query(Obj("kind", "objects"))).Select(row => (JsonNode)Obj("section", row["section"], "type_id", row["type_id"], "cell", row["cell"], "fields", row["fields"]))
                .OrderBy(row => row.ToJsonString(), StringComparer.Ordinal));
            return result;
        }
        JsonObject Arguments(string id, JsonArray operations, string mode = "preview", JsonObject? scope = null) => Obj("context_id", S(Context(scope), "context_ref"), "request_id", id, "mode", mode, "operations", operations);
        JsonNode Apply(JsonNode plan, string id)
        {
            var arguments = Obj("plan_id", S(plan, "plan_id"), "generation", 1, "request_id", id);
            var applied = Tool("edit_apply", arguments.DeepClone().AsObject());
            var after = Ready();
            var retry = Tool("edit_apply", arguments);
            Check(id + "_exact_retry", Eq(Receipt(applied), Receipt(retry)) && Eq(State()["document"], after["document"]), "Apply retry changed its receipt or document");
            return applied;
        }
        void History(string direction)
        {
            var context = Context();
            Tool("history_step", Obj("context_ref", S(context, "context_ref"), "direction", direction, "expected_token", S(context, direction + "_token")));
            Ready();
        }
        JsonObject Resources(string kind, JsonObject quantity, string distribution = "uniform", string replace = "empty_only") => Obj("op", "resources", "resource", kind,
            "quantity", quantity, "seed", 71, "distribution", distribution, "replace", replace, "avoid", new JsonArray(new JsonArray(60, 60), new JsonArray(68, 68)));
        JsonNode Result(JsonNode plan) => Required(plan, "results.0.result");
        JsonNode Cell(JsonArray cells, int x, int y) => A(cells).Single(row => I(row, "cell.0") == x && I(row, "cell.1") == y);
        var overlays = new JsonArray();
        JsonNode OverlayType(JsonNode result)
        {
            var id = Required(result, "resource_id");
            if (id is JsonValue value && value.TryGetValue<int>(out int index)) return A(overlays).Single(row => I(row, "index") == index);
            return A(overlays).Single(row => S(row, "type_id") == S(id));
        }
        void VerifyPlan(string id, JsonNode result, int requested, JsonArray before, JsonArray after, JsonNode mission)
        {
            var type = OverlayType(result);
            int index = I(type, "index"), frame = I(result, "frame");
            var loaded = A(type, "prepared_frames").Select(value => I(value)).Where(value => value is >= 0 and <= 11).ToArray();
            Check(id + "_loaded_frame", loaded.Length > 0 && loaded.Max() == frame, "Resource frame does not match its actual loaded range");
            var placed = A(result, "cells").Select(row => (I(row, "0"), I(row, "1"))).ToHashSet();
            Check(id + "_exact_count", I(result, "requested") == requested && I(result, "placed") == requested && placed.Count == requested, "Resource quantity differs from the requested count");
            Check(id + "_avoid", !placed.Contains((60, 60)) && !placed.Contains((68, 68)), "Resource placement wrote avoided cells");
            foreach (var row in A(after))
            {
                int x = I(row, "cell.0"), y = I(row, "cell.1");
                var old = Cell(before, x, y);
                if (placed.Contains((x, y)))
                    Require(Eq(row["overlay"], new JsonArray(index, frame)) && Eq(row["terrain"], old["terrain"]), "Published resource differs from its placement receipt");
                else Require(Eq(row["overlay"], old["overlay"]) && Eq(row["terrain"], old["terrain"]), "Resource operation changed an unlisted cell");
            }
            Check(id + "_mission_preserved", Eq(Mission(), mission)
                && Eq(Cell(after, 61, 61)["overlay"], Cell(before, 61, 61)["overlay"])
                && Eq(Cell(after, 62, 62)["overlay"], Cell(before, 62, 62)["overlay"]), "Resource placement changed mission definitions, a tagged cell or a waypoint");
            Check(id + "_nonresource_preserved", Eq(Cell(after, 63, 63)["overlay"], Cell(before, 63, 63)["overlay"]), "Resource placement replaced a nonresource overlay");
        }
        JsonNode Scenario(string id, JsonObject operation, int? expectedCount = null, bool restore = true)
        {
            var before = Inspect();
            var document = State()["document"]!.DeepClone();
            var mission = Mission();
            var arguments = Arguments(id + "-preview", new JsonArray(operation.DeepClone()));
            var first = Tool("terrain_edit", arguments.DeepClone().AsObject());
            var result = Result(first);
            Check(id + "_preview_exact_retry", Eq(Receipt(Tool("terrain_edit", arguments)), Receipt(first)), "Preview retry differs");
            arguments["request_id"] = id + "-same-seed";
            var second = Tool("terrain_edit", arguments);
            Check(id + "_seed_deterministic", Eq(Result(second), result), "Same seed produced a different resource plan");
            Tool("edit_discard", Obj("plan_id", S(second, "plan_id"), "generation", 1, "request_id", id + "-discard-duplicate"));
            Check(id + "_preview_no_write", Eq(State()["document"], document) && Eq(Inspect(), before) && Eq(Mission(), mission), "Resource preview changed the live map");
            int count = expectedCount ?? I(result, "eligible_cells") * I(operation, "quantity.percent") / 100;
            Check(id + "_density_denominator", S(result, "density_denominator") == "eligible_cells" && S(result, "density_rounding") == "floor", "Unknown resource density denominator or rounding");
            Apply(first, id + "-apply");
            var after = Inspect();
            VerifyPlan(id, result, count, before, after, mission);
            History("undo");
            Check(id + "_undo", Eq(Inspect(), before) && Eq(Mission(), mission), "One undo did not restore exact cells and mission data");
            History("redo");
            Check(id + "_redo", Eq(Inspect(), after) && Eq(Mission(), mission), "Redo differs from applied resources");
            if (restore)
            {
                History("undo");
                Check(id + "_restored", Eq(Inspect(), before), "Scenario restoration differs");
            }
            return result;
        }
        try
        {
            report["server"] = Rpc("initialize", Obj("protocolVersion", "2025-11-25", "capabilities", new JsonObject(), "clientInfo", Obj("name", "map-resources-acceptance", "version", "1")));
            Send(Obj("method", "notifications/initialized"));
            Check("isolated_editor", A(Tool("editor_list_sessions", new JsonObject()), "sessions").Count() == 1, "Use one disposable editor session");
            var created = Tool("document_edit", Obj("context_id", S(State(), "application_context_id"), "request_id", "resources-new", "mode", "apply", "dirty_policy", "discard",
                "operation", Obj("op", "new_blank", "directory", game, "options", Obj("title", "Resource placement verification", "theater", "TEMPERATE", "width", 100, "height", 100, "level", 0, "players", 2))));
            Await("edit_status", "plan_id", S(created, "plan_id"), "applied");
            Ready();
            overlays = Query(Obj("kind", "overlay_types"));
            var wall = new[] { "NAWALL", "GAWALL", "GASAND", "GAFWLL" }.Select(id => A(overlays).FirstOrDefault(row => S(row, "type_id") == id && A(row, "prepared_frames").Any(frame => I(frame) == 0)))
                .FirstOrDefault(row => row != null);
            Require(wall != null, "Coverage unavailable: no real nonresource wall overlay with loaded frame zero");
            report["nonresource_overlay"] = wall!.DeepClone();
            Tool("terrain_edit", Arguments("resources-wall", new JsonArray(Obj("op", "overlay", "type_id", S(wall, "type_id"), "frame", 0, "auto_walls", false)), "apply",
                Obj("cells", new JsonArray(new JsonArray(63, 63)))));
            Tool("objects_edit", Arguments("resources-waypoint", new JsonArray(Obj("op", "waypoint", "index", 200, "cell", new JsonArray(62, 62))), "apply"));
            var unit = A(Query(Obj("kind", "object_types", "section", "Units"))).Where(row => B(row, "renderable") && A(row, "footprint_offsets").Count() == 1)
                .OrderBy(row => S(row, "type_id") == "MTNK" ? 0 : 1).FirstOrDefault();
            Require(unit != null, "Coverage unavailable: no actual one-cell unit type");
            report["occupied_unit"] = unit!.DeepClone();
            Tool("objects_edit", Arguments("resources-unit", new JsonArray(Obj("op", "place", "section", "Units", "type_id", S(unit, "type_id"), "cell", new JsonArray(64, 64))), "apply"));
            var missionArgs = Arguments("resources-mission", new JsonArray(Obj("op", "create", "kind", "trigger", "id", "RESOURCE_KEEP", "owner", "Neutral"),
                Obj("op", "create", "kind", "cell_tag", "id", "RESOURCE_CELL", "owner", "Neutral", "cell", new JsonArray(61, 61))), "apply");
            Tool("mission_edit", missionArgs);
            Ready();
            var fixture = Inspect();
            Check("mission_fixture", B(Cell(fixture, 61, 61), "mission_protected") && B(Cell(fixture, 62, 62), "mission_protected"), "Mission test cells are not protected");

            var uniform = Scenario("ore-uniform", Resources("ore", Obj("mode", "count", "count", 12)), 12);
            var compact = Scenario("ore-compact", Resources("ore", Obj("mode", "count", "count", 12), "compact"), 12);
            Check("distribution_changes_layout", !Eq(uniform["cells"], compact["cells"]), "Compact and uniform layouts did not differ");
            var center = A(compact, "cells").First();
            var distances = A(compact, "cells").Select(cell => Math.Max(Math.Abs(I(cell, "0") - I(center, "0")), Math.Abs(I(cell, "1") - I(center, "1")))).ToArray();
            Check("compact_distance_order", Eq(A(uniform, "cells").First(), center) && distances.SequenceEqual(distances.Order()), "Compact layout did not grow around its deterministic first cell");
            Check("fixture_capacity", I(uniform, "scope_cells") == 81 && I(uniform, "eligible_cells") == 75
                && I(uniform, "excluded.avoid") == 2 && I(uniform, "excluded.mission") == 2
                && I(uniform, "excluded.occupied") == 1 && I(uniform, "excluded.overlay") == 1 && I(uniform, "excluded.terrain") == 0,
                "Blank-land eligible count did not exclude avoid, mission, occupied and existing overlay cells");
            var beforeFailure = Inspect();
            var beforeDocument = State()["document"]!.DeepClone();
            var beforeMission = Mission();
            var rejected = Tool("terrain_edit", Arguments("resources-atomic-capacity", new JsonArray(Resources("ore", Obj("mode", "count", "count", 1)), Resources("ore", Obj("mode", "count", "count", 1000))), "apply"), true);
            Check("capacity_refusal_reason", rejected.ToJsonString().Contains("placement_incomplete", StringComparison.Ordinal), "Expected an actual eligible-capacity refusal");
            Check("capacity_refusal_atomic", Eq(State()["document"], beforeDocument) && Eq(Inspect(), beforeFailure) && Eq(Mission(), beforeMission), "Insufficient resource capacity partially applied a batch");
            foreach (var (name, point) in new[] { ("celltag", new JsonArray(61, 61)), ("waypoint", new JsonArray(62, 62)) })
            {
                Tool("terrain_edit", Arguments("resources-protected-" + name, new JsonArray(Resources("ore", Obj("mode", "count", "count", 1))), "apply", Obj("cells", new JsonArray(point))), true);
                Check(name + "_refusal_no_write", Eq(State()["document"], beforeDocument) && Eq(Inspect(), beforeFailure), "Protected-only refusal changed live cells");
            }
            foreach (var (name, quantity) in new[] {
                ("count-zero", Obj("mode", "count", "count", 0)),
                ("density-over-100", Obj("mode", "density", "percent", 101)),
                ("ambiguous-quantity", Obj("mode", "count", "count", 1, "percent", 25)) })
            {
                Tool("terrain_edit", Arguments("resources-invalid-" + name, new JsonArray(Resources("ore", quantity)), "apply"), true);
                Check(name + "_refusal_no_write", Eq(State()["document"], beforeDocument) && Eq(Inspect(), beforeFailure), "Invalid quantity changed the document");
            }
            Tool("terrain_edit", Arguments("resources-density-over-budget", new JsonArray(Resources("ore", Obj("mode", "density", "percent", 100))), "apply",
                Obj("rectangle", new JsonArray(new JsonArray(90, 90), new JsonArray(129, 129)))), true);
            Check("density_budget_refusal_no_write", Eq(State()["document"], beforeDocument) && Eq(Inspect(), beforeFailure), "Derived density over 1000 cells changed the document");
            var overrideArgs = Arguments("resources-explicit-mission-override", new JsonArray(Resources("ore", Obj("mode", "count", "count", 1))), scope: Obj("cells", new JsonArray(new JsonArray(61, 61))));
            overrideArgs["protection_policy"] = "allow_mission";
            var overridePlan = Tool("terrain_edit", overrideArgs);
            Check("mission_override_preview_no_write", Eq(State()["document"], beforeDocument), "Mission override preview changed the live map");
            Apply(overridePlan, "resources-explicit-mission-apply");
            Check("explicit_mission_override", I(Result(overridePlan), "placed") == 1 && I(Cell(Inspect(), 61, 61), "overlay.0") == I(Result(overridePlan), "resource_id")
                && Eq(Mission(), beforeMission), "Explicit mission policy did not preserve the graph while placing resource");
            History("undo");
            Check("mission_override_undo", Eq(Inspect(), beforeFailure) && Eq(Mission(), beforeMission), "Mission override undo did not restore exact content");
            var occupiedArgs = Arguments("resources-occupied-even-with-override", new JsonArray(Resources("ore", Obj("mode", "count", "count", 1))), "apply",
                Obj("cells", new JsonArray(new JsonArray(64, 64))));
            occupiedArgs["protection_policy"] = "allow_mission";
            var occupiedDocument = State()["document"]!.DeepClone();
            Tool("terrain_edit", occupiedArgs, true);
            Check("physical_occupancy_always_preserved", Eq(State()["document"], occupiedDocument) && Eq(Inspect(), beforeFailure), "Mission override bypassed physical object occupancy");
            var density = Scenario("ore-density", Resources("ore", Obj("mode", "density", "percent", 25)), restore: false);
            Check("density_eligible_math", I(density, "eligible_cells") == 75 && I(density, "requested") == 18, "Density did not use floor(eligible*percent/100)");
            var oldOre = Inspect();
            var replaced = Scenario("gems-replace", Resources("gems", Obj("mode", "density", "percent", 100), "uniform", "resources_only"), restore: false);
            Check("resource_only_replacement_count", I(replaced, "placed") == 75, "Resource-only replacement excluded existing ore or included protected content");
            int oreIndex = I(OverlayType(density), "index"), gemIndex = I(OverlayType(replaced), "index");
            var finalCells = Inspect();
            Check("ore_replaced_by_gems", oreIndex != gemIndex && A(oldOre).Where(row => I(row, "overlay.0") == oreIndex)
                .All(row => I(Cell(finalCells, I(row, "cell.0"), I(row, "cell.1")), "overlay.0") == gemIndex), "Existing ore cells were not replaced by gems");
            var beforeNoop = State()["document"]!.DeepClone();
            Tool("terrain_edit", Arguments("resources-empty-only-preserves-existing", new JsonArray(Resources("ore", Obj("mode", "count", "count", 1))), "apply"), true);
            Check("empty_only_preserves_existing_resources", Eq(State()["document"], beforeNoop) && Eq(Inspect(), finalCells), "Empty-only placement overwrote existing resources");
            var noChange = Tool("terrain_edit", Arguments("resources-same-content", new JsonArray(Resources("gems", Obj("mode", "density", "percent", 100), "uniform", "resources_only")), "apply"));
            Check("same_resource_receipt_no_write", I(Result(noChange), "placed") == 75 && I(Result(noChange), "changed_cells") == 0
                && Eq(State()["document"], beforeNoop) && Eq(Inspect(), finalCells), "Identical resource placement changed map history or misreported quantity");
            var zero = Tool("terrain_edit", Arguments("resources-zero-density", new JsonArray(Resources("ore", Obj("mode", "density", "percent", 0), "uniform", "resources_only")), "apply"));
            Check("zero_density_no_write", I(Result(zero), "placed") == 0 && I(Result(zero), "changed_cells") == 0
                && Eq(State()["document"], beforeNoop) && Eq(Inspect(), finalCells), "Zero density changed map history or resource data");

            var savedMission = Mission();
            string map = Path.Combine(output, "resources.map");
            var save = Tool("file_prepare", Obj("context_id", S(Context(), "context_ref"), "request_id", "resources-save", "operation", Obj("op", "save_map", "path", map, "overwrite", "deny")));
            Await("editor_job", "reference", S(save, "file_plan_id"), "ready");
            Tool("file_apply", Obj("file_plan_id", S(save, "file_plan_id"), "generation", 1, "request_id", "resources-save-apply"));
            Await("editor_job", "reference", "resources-save-apply", "complete");
            string digest = HashFile(map);
            var opened = Tool("document_edit", Obj("context_id", S(State(), "application_context_id"), "request_id", "resources-reopen", "mode", "apply", "operation", Obj("op", "open", "directory", game, "path", map)));
            Await("edit_status", "plan_id", S(opened, "plan_id"), "applied");
            Check("save_reopen", !B(Ready(), "document.dirty") && HashFile(map) == digest && Eq(Inspect(), finalCells) && Eq(Mission(), savedMission), "Resource save/reopen changed cells, frame values or mission data");
            report["saved_map"] = Obj("path", map, "sha256", digest);
            checks["complete"] = true;
        }
        catch (Exception exception)
        {
            checks["complete"] = false;
            report["failure"] = Obj("type", exception.GetType().Name, "message", exception.Message, "stack", exception.StackTrace);
            Console.Error.WriteLine(exception.Message);
        }
        finally
        {
            Write(Path.Combine(output, "calls.json"), calls);
            process.StandardInput.Close();
            if (!process.WaitForExit(5000)) process.Kill(true);
            File.WriteAllText(Path.Combine(output, "bridge-stderr.log"), stderr.WaitAsync(TimeSpan.FromSeconds(10)).GetAwaiter().GetResult());
        }
        return Finish(output, report, checks);
    }

    static string CellKey(JsonNode row) => $"{I(row, "cell.0"):D5},{I(row, "cell.1"):D5}";
    static JsonNode Receipt(JsonNode result)
    {
        var copy = result.DeepClone().AsObject();
        copy.Remove("saved_image");
        copy.Remove("image_available");
        copy.Remove("image_hint");
        if (Get(copy, "image") is JsonObject image) image.Remove("data");
        return copy;
    }
}
