#!/usr/bin/env dotnet
#:property TargetFramework=net10.0
#:property PublishAot=false
#:include lib/Verification.cs
using System.Diagnostics;
using System.Text;
using System.Text.Json.Nodes;
using static V;

return Guard(() => MapDrawingAcceptance.Run(args));

// Connects to one disposable editor. It never starts or stops the editor itself.
static class MapDrawingAcceptance
{
    static readonly string[] Sections = ["Structures", "Units", "Infantry", "Aircraft", "Terrain", "Smudge"];

    public static int Run(string[] args)
    {
        var cli = new Cli(args,
            "Verify map selection, object scatter, water drawing and saved maps through the official MCP bridge. The connected editor is disposable: its map will be replaced.",
            "game-dir", "bridge output client-id theater");
        if (cli.Help) return 0;
        string output = cli.Path("output", "target/agent-smoke-map-drawing");
        string bridge = cli.Path("bridge", "target/debug/ra2-map-mcp.exe");
        string game = cli.Path("game-dir");
        Require(File.Exists(bridge) && Directory.Exists(game), "Provide an existing bridge and game directory");
        NewDirectory(output);

        var checks = new JsonObject();
        var unavailable = new JsonArray();
        var calls = new JsonArray();
        var report = Obj("sources", ToolSources(Self()), "bridge_sha256", HashFile(bridge),
            "game_directory", game, "unavailable", unavailable);
        using var process = Start(bridge, ["--client-id", cli.Text("client-id", "map-drawing-" + Guid.NewGuid().ToString("N"))]);
        var stderr = process.StandardError.ReadToEndAsync();
        int sequence = 0;

        void Send(JsonObject message)
        {
            message["jsonrpc"] = "2.0";
            process.StandardInput.WriteLine(message.ToJsonString());
            process.StandardInput.Flush();
        }
        JsonNode Rpc(string method, JsonObject parameters)
        {
            int id = ++sequence;
            Send(Obj("id", id, "method", method, "params", parameters));
            while (true)
            {
                var line = process.StandardOutput.ReadLineAsync().WaitAsync(TimeSpan.FromSeconds(90)).GetAwaiter().GetResult();
                Require(line != null, "MCP bridge exited before responding");
                var response = JsonNode.Parse(line!)!;
                if (Get(response, "id") == null) continue;
                Require(I(response, "id") == id, "Unexpected MCP response id");
                Require(Get(response, "error") == null, response.ToJsonString());
                return Required(response, "result").DeepClone();
            }
        }
        (JsonNode Result, bool Error) Call(string name, JsonObject arguments)
        {
            var timer = Stopwatch.StartNew();
            while (true)
            {
                var response = Rpc("tools/call", Obj("name", name, "arguments", arguments));
                JsonNode? result = Get(response, "structuredContent")?.DeepClone();
                if (result == null)
                {
                    var text = A(response, "content").Where(c => S(c, "type") == "text")
                        .Select(c => S(c, "text")).FirstOrDefault();
                    Require(text != null, "Missing structured or text tool response");
                    try { result = JsonNode.Parse(text!); }
                    catch (System.Text.Json.JsonException) { result = Obj("message", text); }
                }
                Require(result != null, "Empty tool response");
                bool error = Get(response, "isError")?.GetValue<bool>() == true || Get(result, "error") != null;
                calls.Add(Obj("tool", name, "input", arguments, "result", result, "is_error", error));
                if (error && Get(result, "error.code")?.GetValue<string>() == "editor_busy" && timer.Elapsed < TimeSpan.FromSeconds(30))
                {
                    Thread.Sleep(100);
                    continue;
                }
                return (result!, error);
            }
        }
        JsonNode Tool(string name, JsonObject arguments, bool error = false)
        {
            var actual = Call(name, arguments);
            Require(actual.Error == error, $"{name}: expected error={error}; {actual.Result}");
            return actual.Result;
        }
        void Check(string name, bool condition, string message)
        {
            checks[name] = condition;
            Require(condition, message);
        }
        void Missing(string name, JsonNode detail)
        {
            checks[name] = false;
            unavailable.Add(Obj("coverage", name, "detail", detail));
            Console.WriteLine($"UNAVAILABLE: {name}: {detail.ToJsonString()}");
        }
        JsonNode State() => Tool("editor_get_state", Obj("capture_context", true));
        JsonNode Ready()
        {
            var clock = Stopwatch.StartNew();
            while (true)
            {
                var state = State();
                if (S(state, "status") == "ready" && !B(state, "busy.assets") && !B(state, "busy.refresh")) return state;
                Require(clock.Elapsed < TimeSpan.FromSeconds(120), "Editor resources did not become ready");
                Thread.Sleep(100);
            }
        }
        JsonNode Await(string tool, string field, string id, string expected)
        {
            var clock = Stopwatch.StartNew();
            while (true)
            {
                var arguments = Obj(field, id);
                if (tool == "editor_job") arguments["op"] = "get";
                var status = Tool(tool, arguments);
                string value = S(status, "status");
                if (value == expected) return status;
                Require(value is not ("failed" or "cancelled" or "discarded" or "released"), status.ToJsonString());
                Require(clock.Elapsed < TimeSpan.FromSeconds(120), $"Timed out waiting for {id}: {status}");
                Thread.Sleep(100);
            }
        }
        JsonNode Context(JsonObject? scope = null) => Tool("editor_get_context", Obj("scope", scope ?? Obj("kind", "document")));
        JsonObject Rectangle(int min, int max) => Obj("rectangle", new JsonArray(new JsonArray(min, min), new JsonArray(max, max)));
        JsonNode View() => Tool("editor_map_view_state", new JsonObject());
        JsonNode ViewEdit(string id, params JsonNode[] operations) => Tool("editor_map_view_edit",
            Obj("context_id", S(View(), "view_context_id"), "request_id", id, "operations", new JsonArray(operations)));
        JsonArray Query(JsonNode context, JsonObject query, JsonObject? candidate = null)
        {
            var items = new JsonArray();
            for (int offset = 0; ;)
            {
                var arguments = Obj("context_id", S(context, "context_ref"), "query", query, "offset", offset, "limit", 100);
                if (candidate != null) arguments["candidate"] = candidate.DeepClone();
                var page = Tool("editor_query", arguments);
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
        JsonArray Terrain(JsonNode context)
        {
            var items = new List<JsonNode>();
            for (int offset = 0; ;)
            {
                var page = Tool("map_inspect", Obj("context_ref", S(context, "context_ref"), "offset", offset));
                foreach (var item in A(page, "items").Where(item => Get(item, "terrain") != null))
                    items.Add(Obj("cell", Required(item, "cell"), "terrain", Required(item, "terrain"), "overlay", Required(item, "overlay")));
                if (Get(page, "next_offset") == null) return Arr(items.OrderBy(CellKey, StringComparer.Ordinal));
                int next = I(page, "next_offset");
                Require(next > offset, "Inspection pagination made no progress");
                offset = next;
            }
        }
        JsonArray Objects(JsonNode context, JsonObject? candidate = null) => NormalizeObjects(Query(context, Obj("kind", "objects"), candidate));
        void Discard(JsonNode plan, string request) => Tool("edit_discard", Obj("plan_id", S(plan, "plan_id"), "generation", 1, "request_id", request));
        JsonNode History(string direction)
        {
            var context = Context();
            var result = Tool("history_step", Obj("context_ref", S(context, "context_ref"), "direction", direction,
                "expected_token", S(context, direction + "_token")));
            Ready();
            return result;
        }
        JsonNode Apply(JsonNode plan, string id)
        {
            var arguments = Obj("plan_id", S(plan, "plan_id"), "generation", 1, "request_id", id);
            var applied = Tool("edit_apply", arguments.DeepClone().AsObject());
            var after = Ready();
            var retry = Tool("edit_apply", arguments.DeepClone().AsObject());
            Check(id + "_exact_retry", Eq(Receipt(applied), Receipt(retry)) && Eq(State()["document"], after["document"]),
                "Apply retry changed its receipt or edited twice");
            return applied;
        }
        JsonNode ReadPng(string name, string context, string resourceRevision, JsonObject? candidate = null)
        {
            var before = Ready();
            var arguments = Obj("context_id", context, "rectangle", new JsonArray(new JsonArray(52, 52), new JsonArray(112, 112)));
            if (candidate != null) arguments["candidate"] = candidate.DeepClone();
            var response = Rpc("tools/call", Obj("name", "editor_image", "arguments", arguments));
            var result = Get(response, "structuredContent")?.DeepClone()
                ?? JsonNode.Parse(S(A(response, "content").First(item => S(item, "type") == "text"), "text"))!;
            bool error = Get(response, "isError")?.GetValue<bool>() == true || Get(result, "error") != null;
            calls.Add(Obj("tool", "editor_image", "input", arguments, "result", result, "is_error", error));
            Check(name + "_render_ready", !error && S(result, "preview_status") == "ready" && !B(result, "applied"), "editor_image did not render a read-only PNG: " + result);
            Check(name + "_source_identity", S(result, "context.context_ref") == context && S(result, "resource_revision") == resourceRevision
                && S(result, "image.resource_revision") == resourceRevision && I(result, "generation") == 1
                && (candidate == null ? Field(result, "candidate_ref") == null : S(result, "candidate_ref") == S(candidate, "plan_id")), "Rendered PNG has the wrong current/candidate context, plan or resource revision");
            var images = A(response, "content").Where(item => S(item, "type") == "image").ToArray();
            Check(name + "_standard_mcp_image", images.Length == 1 && S(images[0], "mimeType") == "image/png" && Get(result, "image.data") == null, "Expected one standard MCP PNG content block, separate from structured metadata");
            byte[] png = Convert.FromBase64String(S(images.Single(), "data"));
            string path = Path.Combine(output, name + ".png"); File.WriteAllBytes(path, png);
            var rgba = DecodePng(png, out int width, out int height);
            Check(name + "_complete_png", width == I(result, "image.width") && height == I(result, "image.height") && rgba.Length == width * height * 4, "Decoded PNG dimensions/complete RGBA scanlines differ from image metadata");
            int visiblePixels = 0; var visibleColors = new HashSet<uint>();
            for (int at = 0; at < rgba.Length; at += 4)
                if (rgba[at + 3] != 0) { visiblePixels++; visibleColors.Add(System.Buffers.Binary.BinaryPrimitives.ReadUInt32LittleEndian(rgba.AsSpan(at, 4))); }
            Check(name + "_nonempty_pixels", visiblePixels > 0 && visibleColors.Count > 1, "Rendered PNG is entirely transparent or its visible pixels are a single color");
            var after = Ready();
            Check(name + "_preserves_live_history", Eq(after["document"], before["document"]), "Rendering changed live document revision, dirty state, target or undo/redo history");
            var evidence = Obj("path", path, "png_sha256", Hash(png), "png_bytes", png.Length, "width", width, "height", height, "decoded_rgba_bytes", rgba.Length, "decoded_rgba_sha256", Hash(rgba),
                "visible_pixels", visiblePixels, "distinct_visible_rgba_colors", visibleColors.Count, "document_before", Required(before, "document"), "document_after", Required(after, "document"),
                "context_id", context, "candidate", candidate, "resource_revision", resourceRevision, "response", result,
                "assertion_scope", "Standard MCP PNG transport, source identity, complete decoding and nonempty pixels; no visual-quality or model image-review claim");
            Write(Path.Combine(output, name + ".json"), evidence); report[name] = evidence.DeepClone();
            return evidence;
        }

        try
        {
            report["server"] = Rpc("initialize", Obj("protocolVersion", "2025-11-25", "capabilities", new JsonObject(),
                "clientInfo", Obj("name", "map-drawing-acceptance", "version", "1")));
            Send(Obj("method", "notifications/initialized"));
            var names = A(Rpc("tools/list", new JsonObject()), "tools").Select(tool => S(tool, "name")).ToHashSet();
            foreach (string name in new[] { "editor_map_view_state", "editor_map_view_edit", "objects_edit", "terrain_edit", "map_inspect", "editor_query", "edit_apply", "edit_discard", "history_step", "document_edit", "file_prepare", "file_apply", "editor_image" })
                Require(names.Contains(name), $"Missing MCP tool {name}");
            var sessions = Tool("editor_list_sessions", new JsonObject());
            Check("isolated_editor", A(sessions, "sessions").Count() == 1, "Run with exactly one disposable editor session");
            var initial = State();
            var created = Tool("document_edit", Obj("context_id", S(initial, "application_context_id"), "request_id", "drawing-new", "mode", "apply", "dirty_policy", "discard",
                "operation", Obj("op", "new_blank", "directory", game, "options", Obj("title", "Map drawing verification", "theater", cli.Text("theater", "TEMPERATE"), "width", 100, "height", 100, "level", 4, "players", 2))));
            Await("edit_status", "plan_id", S(created, "plan_id"), "applied");
            Ready();

            var baseline = State();
            var polygonArguments = Obj("context_id", S(View(), "view_context_id"), "request_id", "drawing-polygon", "operations",
                new JsonArray(Obj("op", "tool", "tool", "region"), Obj("op", "selection_polygon", "action", "replace", "vertices",
                    new JsonArray(new JsonArray(60, 60), new JsonArray(68, 60), new JsonArray(68, 68), new JsonArray(60, 68)))));
            var polygon = Tool("editor_map_view_edit", polygonArguments.DeepClone().AsObject());
            Check("polygon_exact_retry", Eq(Tool("editor_map_view_edit", polygonArguments), polygon), "Selection retry receipt differs");
            var expected = Enumerable.Range(60, 9).SelectMany(x => Enumerable.Range(60, 9).Select(y => (x, y))).ToHashSet();
            Check("selection_polygon", Selected(View()).SetEquals(expected), "Polygon did not select exactly its inclusive rectangle");
            var frozen = Context(Obj("kind", "selection"));
            Check("selection_scope", I(frozen, "scope.count") == expected.Count && Cells(Terrain(frozen)).SetEquals(expected), "Selection scope differs from visible cells");
            ViewEdit("drawing-expand-edge", Obj("op", "selection_expand", "steps", 2, "neighborhood", "edge"));
            expected = Expand(expected, 2, false);
            Check("selection_expand_edge", Selected(View()).SetEquals(expected), "Edge expansion cells differ");
            ViewEdit("drawing-expand-corners", Obj("op", "selection_expand", "steps", 1, "neighborhood", "edge_and_corner"));
            expected = Expand(expected, 1, true);
            Check("selection_expand_corners", Selected(View()).SetEquals(expected), "Corner expansion cells differ");
            Check("frozen_selection_scope", Terrain(frozen).Count == 81, "Frozen scope followed later selection changes");
            Check("selection_does_not_edit", Eq(State()["document"], baseline["document"]), "Selection changed document, history or dirty state");

            var scatterContext = Context(Rectangle(92, 125));
            var catalog = new JsonObject();
            var operations = new JsonArray();
            foreach (string section in Sections)
            {
                var types = Query(scatterContext, Obj("kind", "object_types", "section", section));
                var type = types.Where(t => B(t, "renderable"))
                    .OrderBy(t => A(t, "footprint_offsets").Count()).ThenBy(t => S(t, "type_id"), StringComparer.Ordinal).FirstOrDefault();
                if (type == null)
                {
                    var refusal = Tool("objects_edit", Obj("context_id", S(scatterContext, "context_ref"), "request_id", "drawing-unavailable-" + section, "mode", "preview",
                        "operations", new JsonArray(Scatter(section, "__MISSING_DRAWING_TYPE__", 1))), true);
                    Missing("scatter_" + section, Obj("reason", "No renderable catalog type", "catalog", types, "refusal", refusal));
                    continue;
                }
                catalog[section] = type.DeepClone();
                operations.Add(Scatter(section, S(type, "type_id"), 3));
            }
            report["selected_types"] = catalog.DeepClone();

            if (operations.Count > 0)
            {
                baseline = State();
                var before = Objects(scatterContext);
                var arguments = Obj("context_id", S(scatterContext, "context_ref"), "request_id", "drawing-scatter-preview", "mode", "preview", "operations", operations);
                var first = Tool("objects_edit", arguments.DeepClone().AsObject());
                Check("scatter_preview_exact_retry", Eq(Receipt(Tool("objects_edit", arguments)), Receipt(first)), "Scatter preview retry differs");
                arguments["request_id"] = "drawing-scatter-same-seed";
                var second = Tool("objects_edit", arguments);
                Check("scatter_seed_deterministic", Eq(Placements(first), Placements(second)), "Same seed produced different placements");
                var candidate = Obj("plan_id", S(first, "plan_id"), "generation", 1);
                var expectedObjects = Objects(scatterContext, candidate);
                Check("scatter_candidate_count", expectedObjects.Count == before.Count + operations.Count * 3, "Candidate omitted objects");
                Check("scatter_preview_does_not_edit", Eq(State()["document"], baseline["document"]), "Scatter preview changed document");
                Discard(second, "drawing-discard-same-seed");
                Apply(first, "drawing-scatter-apply");
                Check("scatter_apply_matches_preview", Eq(Objects(Context()), expectedObjects), "Applied objects differ from candidate");
                foreach (var operation in operations)
                {
                    string section = S(operation!, "section");
                    Check("scatter_" + section, A(expectedObjects).Count(o => S(o, "section") == section) == A(before).Count(o => S(o, "section") == section) + 3,
                        $"Scatter did not add three {section} objects");
                }
                History("undo");
                Check("scatter_undo", Eq(Objects(Context()), before), "One undo did not restore original objects");
                History("redo");
                Check("scatter_redo", Eq(Objects(Context()), expectedObjects), "Redo did not restore scattered objects");

                var small = catalog.OrderBy(p => p.Key is "Terrain" or "Smudge" ? 0 : 1)
                    .FirstOrDefault(p => A(p.Value, "footprint_offsets").Count() == 1);
                if (small.Value != null)
                {
                    var one = Context(Obj("cells", new JsonArray(new JsonArray(140, 140))));
                    var valid = Scatter(small.Key, S(small.Value, "type_id"), 1);
                    var capacityProbe = Call("objects_edit", Obj("context_id", S(one, "context_ref"), "request_id", "drawing-one-cell-probe", "mode", "preview", "operations", new JsonArray(valid.DeepClone())));
                    if (capacityProbe.Error) Missing("scatter_atomic_capacity_refusal", capacityProbe.Result);
                    else
                    {
                        Discard(capacityProbe.Result, "drawing-one-cell-discard");
                        baseline = State();
                        var original = Objects(Context());
                        var rejected = Tool("objects_edit", Obj("context_id", S(one, "context_ref"), "request_id", "drawing-capacity-refusal", "mode", "apply",
                            "operations", new JsonArray(valid.DeepClone(), Scatter(small.Key, S(small.Value, "type_id"), 2))), true);
                        Check("scatter_capacity_reason", rejected.ToJsonString().Contains("objects fit", StringComparison.Ordinal), "Refusal was not an actual capacity failure");
                        Check("scatter_atomic_capacity_refusal", Eq(State()["document"], baseline["document"]) && Eq(Objects(Context()), original), "Capacity failure partially applied its batch");
                    }
                }
                else Missing("scatter_atomic_capacity_refusal", Obj("reason", "No one-cell renderable type available"));
            }
            checks["scatter_all_six_sections"] = Sections.All(section => Get(checks, "scatter_" + section)?.GetValue<bool>() == true);

            var waterCases = new[]
            {
                Obj("op", "water_polyline", "path", PathCells([[60,60],[78,60],[78,66],[69,66],[69,78],[60,78]])),
                Obj("op", "water_outline", "path", PathCells([[60,70],[63,65],[68,61],[72,60],[75,63],[79,65],[81,70],[80,74],[76,78],[71,80],[66,78],[62,75]]))
            };
            foreach (var operation in waterCases)
            {
                string name = S(operation, "op");
                var context = Context(Rectangle(52, 88));
                var before = Terrain(context);
                baseline = State();
                var arguments = Obj("context_id", S(context, "context_ref"), "request_id", "drawing-" + name + "-preview", "mode", "preview", "scope_policy", "expand", "operations", new JsonArray(operation.DeepClone()));
                var prepared = Call("terrain_edit", arguments.DeepClone().AsObject());
                if (prepared.Error)
                {
                    Missing(name, prepared.Result);
                    Check(name + "_refusal_atomic", Eq(State()["document"], baseline["document"]), "Unavailable water operation changed document");
                    continue;
                }
                Check(name + "_preview_has_changes", I(prepared.Result, "changed_targets") > 0, "Water preview contains no changes");
                Check(name + "_preview_exact_retry", Eq(Receipt(Tool("terrain_edit", arguments)), Receipt(prepared.Result)), "Water preview retry differs");
                Check(name + "_preview_does_not_edit", Eq(State()["document"], baseline["document"]) && Eq(Terrain(context), before), "Water preview edited live terrain");
                Apply(prepared.Result, "drawing-" + name + "-apply");
                var after = Terrain(Context(Rectangle(52, 88)));
                Check(name + "_applied", !Eq(after, before), "Water apply did not change terrain");
                History("undo");
                Check(name + "_undo", Eq(Terrain(Context(Rectangle(52, 88))), before), "One water undo did not restore exact terrain");
                History("redo");
                Check(name + "_redo", Eq(Terrain(Context(Rectangle(52, 88))), after), "Water redo differs");
                // Each shore planner starts from dry terrain; the final outline remains for save/reopen.
                if (name == "water_polyline")
                {
                    History("undo");
                    Check(name + "_restored_for_next_case", Eq(Terrain(Context(Rectangle(52, 88))), before), "Polyline restoration differs");
                }
                checks[name] = true;
            }

            var savedObjects = Objects(Context());
            var savedTerrain = Terrain(Context(Rectangle(52, 88)));
            string mapPath = Path.Combine(output, "drawing.map");
            var save = Tool("file_prepare", Obj("context_id", S(Context(), "context_ref"), "request_id", "drawing-save", "operation", Obj("op", "save_map", "path", mapPath, "overwrite", "deny")));
            Await("editor_job", "reference", S(save, "file_plan_id"), "ready");
            Tool("file_apply", Obj("file_plan_id", S(save, "file_plan_id"), "generation", 1, "request_id", "drawing-save-apply"));
            Await("editor_job", "reference", "drawing-save-apply", "complete");
            Require(File.Exists(mapPath), "Save did not create its map");
            string savedHash = HashFile(mapPath);
            var opened = Tool("document_edit", Obj("context_id", S(State(), "application_context_id"), "request_id", "drawing-reopen", "mode", "apply",
                "operation", Obj("op", "open", "directory", game, "path", mapPath)));
            Await("edit_status", "plan_id", S(opened, "plan_id"), "applied");
            var final = Ready();
            Check("save_reopen_clean", !B(final, "document.dirty") && HashFile(mapPath) == savedHash, "Reopen changed the file or left a dirty map");
            Check("save_reopen_objects", Eq(Objects(Context()), savedObjects), "Save/reopen changed object fields or positions");
            Check("save_reopen_terrain", Eq(Terrain(Context(Rectangle(52, 88))), savedTerrain), "Save/reopen changed water terrain");
            report["saved_map"] = Obj("path", mapPath, "sha256", savedHash);
            // Render the final live drawing, then the exact prepared reopen candidate of those same authored bytes.
            var imageBaseline = Ready();
            var currentPng = ReadPng("final-current", S(imageBaseline, "application_context_id"), S(imageBaseline, "map.resource_revision"));
            var imageCandidate = Tool("document_edit", Obj("context_id", S(imageBaseline, "application_context_id"), "request_id", "drawing-image-open-preview", "mode", "preview",
                "operation", Obj("op", "open", "directory", game, "path", mapPath)));
            var imageReady = Await("edit_status", "plan_id", S(imageCandidate, "plan_id"), "ready");
            var imageIdentity = Obj("plan_id", S(imageCandidate, "plan_id"), "generation", 1);
            Check("exact_image_candidate_prepared_read_only", !B(imageReady, "applied") && S(imageReady, "plan_id") == S(imageCandidate, "plan_id") && I(imageReady, "generation") == 1
                && Eq(Ready()["document"], imageBaseline["document"]), "Preparing the exact image candidate edited live document/history or changed candidate identity");
            var candidatePng = ReadPng("exact-open-candidate", S(imageBaseline, "application_context_id"), S(imageReady, "map.resource_revision"), imageIdentity);
            Check("current_and_exact_candidate_pixels_match", I(currentPng, "width") == I(candidatePng, "width") && I(currentPng, "height") == I(candidatePng, "height")
                && S(currentPng, "decoded_rgba_sha256") == S(candidatePng, "decoded_rgba_sha256"), "Identical saved drawing bytes and logical rectangle rendered different current/candidate RGBA pixels");
            Check("candidate_png_preserves_live_data", Eq(Objects(Context()), savedObjects) && Eq(Terrain(Context(Rectangle(52, 88))), savedTerrain), "Candidate PNG preparation/rendering edited live objects or water terrain");
            Discard(imageCandidate, "drawing-image-candidate-discard");
            Check("candidate_png_discard_preserves_live", Eq(Ready()["document"], imageBaseline["document"]), "Discarding the rendered candidate changed live revision, history, target or dirty state");
            checks["complete"] = unavailable.Count == 0;
        }
        catch (Exception exception)
        {
            checks["complete"] = false;
            report["failure"] = Obj("type", exception.GetType().Name, "message", exception.Message, "stack", exception.StackTrace);
            Console.Error.WriteLine(exception.Message);
        }
        finally
        {
            report["unavailable"] = unavailable.DeepClone();
            Write(Path.Combine(output, "calls.json"), calls);
            process.StandardInput.Close();
            if (!process.WaitForExit(5000)) process.Kill(true);
            File.WriteAllText(Path.Combine(output, "bridge-stderr.log"), stderr.WaitAsync(TimeSpan.FromSeconds(10)).GetAwaiter().GetResult());
        }
        return Finish(output, report, checks);
    }

    static JsonObject Scatter(string section, string type, int count) => Obj("op", "scatter", "section", section,
        "types", new JsonArray(type), "count", count, "seed", 71, "spacing", 2, "avoid", new JsonArray(new JsonArray(100, 100)));
    // Independent RGBA8 decoder, following the existing map-UI PNG acceptance decoder.
    static byte[] DecodePng(byte[] png, out int width, out int height)
    {
        Require(png.Length >= 33 && png.AsSpan(0, 8).SequenceEqual(new byte[] { 137, 80, 78, 71, 13, 10, 26, 10 }), "PNG signature/header missing");
        uint UInt(int at) => System.Buffers.Binary.BinaryPrimitives.ReadUInt32BigEndian(png.AsSpan(at, 4));
        static uint Crc(ReadOnlySpan<byte> bytes)
        {
            uint crc = uint.MaxValue;
            foreach (byte value in bytes) { crc ^= value; for (int bit = 0; bit < 8; bit++) crc = (crc >> 1) ^ ((crc & 1) != 0 ? 0xedb88320u : 0u); }
            return ~crc;
        }
        width = height = 0; bool header = false, ended = false; int dataChunks = 0;
        using var packed = new MemoryStream();
        for (int at = 8; at < png.Length;)
        {
            Require(png.Length - at >= 12, "Truncated PNG chunk header");
            uint length = UInt(at); Require(length <= int.MaxValue && (long)at + 12 + length <= png.Length, "Truncated/oversized PNG chunk");
            int count = (int)length; string type = Encoding.ASCII.GetString(png, at + 4, 4);
            Require(Crc(png.AsSpan(at + 4, count + 4)) == UInt(at + 8 + count), "PNG chunk CRC differs: " + type);
            if (!header) Require(type == "IHDR" && count == 13, "PNG must begin with a 13-byte IHDR");
            if (type == "IHDR")
            {
                Require(!header && count == 13, "Duplicate/invalid IHDR");
                Require(UInt(at + 8) is >= 1 and <= 1024 && UInt(at + 12) is >= 1 and <= 1024, "PNG dimensions outside editor_image bounds");
                width = (int)UInt(at + 8); height = (int)UInt(at + 12);
                Require(png[at + 16] == 8 && png[at + 17] == 6 && png[at + 18] == 0 && png[at + 19] == 0 && png[at + 20] == 0, "Expected standard noninterlaced RGBA8 PNG"); header = true;
            }
            else if (type == "IDAT") { packed.Write(png, at + 8, count); dataChunks++; }
            else if (type == "IEND") { Require(count == 0 && at + 12 == png.Length, "Invalid IEND or trailing PNG bytes"); ended = true; }
            at += count + 12;
        }
        Require(header && ended && dataChunks > 0 && packed.Length > 0, "PNG lacks complete header, data or end chunks");
        int stride = checked(width * 4); var scan = new byte[checked((stride + 1) * height)]; packed.Position = 0;
        using (var zip = new System.IO.Compression.ZLibStream(packed, System.IO.Compression.CompressionMode.Decompress))
        {
            zip.ReadExactly(scan); Require(zip.ReadByte() == -1, "PNG contains excess inflated scanline bytes");
        }
        var rgba = new byte[checked(stride * height)];
        static int Paeth(int a, int b, int c) { int p = a + b - c, pa = Math.Abs(p - a), pb = Math.Abs(p - b), pc = Math.Abs(p - c); return pa <= pb && pa <= pc ? a : pb <= pc ? b : c; }
        for (int y = 0; y < height; y++)
        {
            int filter = scan[y * (stride + 1)]; Require(filter <= 4, "Invalid PNG scanline filter");
            for (int x = 0; x < stride; x++)
            {
                int a = x >= 4 ? rgba[y * stride + x - 4] : 0, b = y > 0 ? rgba[(y - 1) * stride + x] : 0, c = y > 0 && x >= 4 ? rgba[(y - 1) * stride + x - 4] : 0;
                int add = filter switch { 0 => 0, 1 => a, 2 => b, 3 => (a + b) / 2, 4 => Paeth(a, b, c), _ => throw new InvalidDataException("Invalid PNG filter") };
                rgba[y * stride + x] = unchecked((byte)(scan[y * (stride + 1) + 1 + x] + add));
            }
        }
        return rgba;
    }
    static JsonArray PathCells(int[][] cells) => Arr(cells.Select(cell => (JsonNode)new JsonArray(cell[0], cell[1])));
    static string CellKey(JsonNode item) => $"{I(item, "cell.0"):D5},{I(item, "cell.1"):D5}";
    static HashSet<(int, int)> Cells(JsonArray items) => A(items).Select(item => (I(item, "cell.0"), I(item, "cell.1"))).ToHashSet();
    static HashSet<(int, int)> Selected(JsonNode view) => A(view, "state.selection.cells").Select(cell => (I(cell, "0"), I(cell, "1"))).ToHashSet();
    static HashSet<(int, int)> Expand(HashSet<(int X, int Y)> input, int steps, bool corners)
    {
        var result = new HashSet<(int, int)>(input);
        for (int step = 0; step < steps; step++)
            foreach (var (x, y) in result.ToArray())
                for (int dx = -1; dx <= 1; dx++)
                    for (int dy = -1; dy <= 1; dy++)
                        if (corners || dx == 0 || dy == 0) result.Add((x + dx, y + dy));
        return result;
    }
    static JsonArray NormalizeObjects(JsonArray items) => Arr(A(items).Select(item => (JsonNode)Obj("section", Required(item, "section"), "type_id", Required(item, "type_id"),
        "cell", Required(item, "cell"), "fields", Required(item, "fields"))).OrderBy(item => item.ToJsonString(), StringComparer.Ordinal));
    static JsonArray Placements(JsonNode result) => Arr(A(result, "results").Select(item => (JsonNode)Obj("operation", Required(item, "operation"),
        "placed", Required(item, "placed"), "placements", Required(item, "placements"))));
    static JsonNode Receipt(JsonNode value)
    {
        var copy = value.DeepClone().AsObject();
        copy.Remove("saved_image");
        copy.Remove("image_available");
        copy.Remove("image_hint");
        if (Get(copy, "image") is JsonObject image) image.Remove("data");
        return copy;
    }
}
