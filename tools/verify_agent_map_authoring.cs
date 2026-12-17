#!/usr/bin/env dotnet
#:property TargetFramework=net10.0
#:property PublishAot=false
#:include lib/Verification.cs
using System.Diagnostics;
using System.Text;
using System.Text.Json;
using System.Text.Json.Nodes;
using static V;

return Guard(() => AuthoringAcceptance.Run(args));

// Only bridge children are started. The caller supplies one isolated, disposable editor.
static class AuthoringAcceptance
{
    static readonly JsonSerializerOptions Compact = new() { Encoder = System.Text.Encodings.Web.JavaScriptEncoder.UnsafeRelaxedJsonEscaping };
    static JsonObject Rectangle(int x1, int y1, int x2, int y2) => Obj("rectangle", new JsonArray(new JsonArray(x1, y1), new JsonArray(x2, y2)));
    static JsonObject Identity(JsonNode plan) => Obj("plan_id", S(plan, "plan_id"), "generation", 1);
    static string CellKey(JsonNode row) => $"{I(row, "cell.0"):D5},{I(row, "cell.1"):D5}";
    static JsonArray Sorted(IEnumerable<JsonNode> items) => new(items.OrderBy(n => n.ToJsonString(), StringComparer.Ordinal).Select(n => n.DeepClone()).ToArray());
    public static int Run(string[] args)
    {
        var cli = new Cli(args, "Verify plateau, ramp, bridge and complete base nodes in one preview chain/commit, undo/redo, and save/reopen. First creates a blank baseline in one disposable editor. Does not start or stop the editor. Inherit its isolated LOCALAPPDATA; output must be new.", "game-dir", "bridge output client-id");
        if (cli.Help) return 0;
        string output = cli.Path("output", "target/agent-smoke-map-authoring");
        string bridge = cli.Path("bridge", "target/debug/ra2-map-mcp.exe");
        string game = cli.Path("game-dir");
        string clientId = cli.Text("client-id", "authoring-" + Guid.NewGuid().ToString("N"));
        Require(File.Exists(bridge) && Directory.Exists(game), "Provide an existing --bridge and --game-dir");
        string? local = Environment.GetEnvironmentVariable("LOCALAPPDATA");
        Require(!string.IsNullOrWhiteSpace(local), "Inherit the disposable editor's isolated LOCALAPPDATA");
        string normalLocal = Path.Combine(Environment.GetFolderPath(Environment.SpecialFolder.UserProfile), "AppData", "Local");
        Require(!string.Equals(Path.GetFullPath(local!).TrimEnd('\\', '/'), Path.GetFullPath(normalLocal).TrimEnd('\\', '/'), StringComparison.OrdinalIgnoreCase), "LOCALAPPDATA must be isolated from the normal Windows profile");
        NewDirectory(output);
        var checks = new JsonObject();
        var calls = new JsonArray();
        var report = Obj("sources", ToolSources(Self()), "bridge", bridge, "bridge_sha256", HashFile(bridge), "game_directory", game,
            "localappdata", local, "client_id", clientId, "unavailable", new JsonArray(),
            "fixture", Obj("size", new JsonArray(100, 100), "level", 4, "base", 4, "observation_rectangle", new JsonArray(new JsonArray(64, 64), new JsonArray(125, 125))),
            "coverage", Obj("baseline_creation", "new_blank apply; document replacement has no undo entry", "authoring", "all terrain and mission operations are preview descendants; final edit_apply is the only authoring commit",
                "candidate_terrain", "Sparse terrain candidates have no numeric inspection API. Numeric terrain checks use the committed map, undo/redo, and reopened map; candidate base nodes use exact editor_query data."));
        using var journal = new StreamWriter(new FileStream(Path.Combine(output, "calls.jsonl"), FileMode.CreateNew), new UTF8Encoding(false)) { AutoFlush = true };
        BridgeClient? client = null;
        void Check(string name, bool condition, string message) { checks[name] = condition; Require(condition, message); }
        try
        {
            client = new BridgeClient(bridge, clientId, "primary", output, calls, journal);
            JsonNode Tool(string name, JsonObject input, bool error = false) => client.Tool(name, input, error);
            var names = A(client.Rpc("tools/list", new JsonObject()), "tools").Select(n => S(n, "name")).ToHashSet();
            foreach (string name in new[] { "editor_list_sessions", "editor_get_state", "editor_get_context", "editor_query", "map_inspect", "terrain_edit", "mission_edit", "document_edit", "edit_status", "edit_apply", "history_step", "file_prepare", "file_apply", "editor_job" })
                Require(names.Contains(name), "Missing MCP tool: " + name);
            JsonNode State() => Tool("editor_get_state", Obj("capture_context", true));
            JsonNode Ready()
            {
                var timer = Stopwatch.StartNew();
                while (true)
                {
                    var state = State();
                    if (!B(state, "busy.loading") && !B(state, "busy.assets") && !B(state, "busy.refresh") && !B(state, "busy.saving") && !B(state, "busy.gesture") && !B(state, "busy.dialog")) return state;
                    Require(timer.Elapsed < TimeSpan.FromSeconds(180), "Editor did not become idle");
                    Thread.Sleep(100);
                }
            }
            JsonNode Await(string tool, string id, string expected)
            {
                var timer = Stopwatch.StartNew();
                while (true)
                {
                    var result = Tool(tool, tool == "editor_job" ? Obj("op", "get", "reference", id) : Obj("plan_id", id));
                    string status = S(result, "status");
                    if (status == expected) return result;
                    Require(status is "preparing" or "ready" or "validating" or "committing" or "saving" or "queued", "Unexpected status: " + result);
                    Require(timer.Elapsed < TimeSpan.FromSeconds(180), "Timed out waiting for " + id);
                    Thread.Sleep(100);
                }
            }
            JsonNode Context(JsonObject? scope = null) => Tool("editor_get_context", Obj("scope", scope ?? Rectangle(64, 64, 125, 125)));
            JsonArray Query(JsonNode context, JsonObject query, JsonNode? plan = null)
            {
                var rows = new JsonArray();
                for (int offset = 0; ;)
                {
                    var input = Obj("context_id", S(context, "context_ref"), "query", query, "offset", offset, "limit", 100);
                    if (plan != null) input["candidate"] = Identity(plan);
                    var page = Tool("editor_query", input);
                    foreach (var row in A(page, "items")) rows.Add(row.DeepClone());
                    if (Get(page, "next_offset") == null) { Require(rows.Count == I(page, "total"), "Query omitted rows"); return rows; }
                    int next = I(page, "next_offset"); Require(next > offset, "Query pagination made no progress"); offset = next;
                }
            }
            JsonArray Terrain(JsonNode context)
            {
                var rows = new List<JsonNode>();
                for (int offset = 0; ;)
                {
                    var page = Tool("map_inspect", Obj("context_ref", S(context, "context_ref"), "offset", offset));
                    foreach (var row in A(page, "items").Where(r => Get(r, "terrain") != null))
                        rows.Add(Obj("cell", Required(row, "cell"), "terrain", Required(row, "terrain"), "overlay", Required(row, "overlay")));
                    if (Get(page, "next_offset") == null) return new JsonArray(rows.OrderBy(CellKey, StringComparer.Ordinal).ToArray());
                    int next = I(page, "next_offset"); Require(next > offset, "Inspection made no progress"); offset = next;
                }
            }
            JsonArray Houses(JsonNode context, JsonNode? plan = null) => Sorted(A(Query(context, Obj("kind", "mission_definitions", "category", "house"), plan)));
            JsonArray HouseFields(JsonNode context, string house, JsonNode? plan = null) => Sorted(A(Query(context, Obj("kind", "mission_fields", "category", "house", "id", house), plan)));
            JsonArray Nodes(JsonNode context, string house, JsonNode? plan = null) => Query(context, Obj("kind", "base_nodes", "house", house), plan);
            void Save(string path, string request, bool overwrite = false)
            {
                var prepared = Tool("file_prepare", Obj("context_id", S(Context(), "context_ref"), "request_id", request + "-prepare", "operation", Obj("op", "save_map", "path", path, "overwrite", overwrite ? "if_unchanged" : "deny")));
                string id = S(prepared, "file_plan_id"); Await("editor_job", id, "ready");
                Tool("file_apply", Obj("file_plan_id", id, "generation", 1, "request_id", request + "-apply"));
                Await("editor_job", id, "complete"); Ready(); Require(File.Exists(path), "Save produced no map");
            }
            Check("one_isolated_editor", A(Tool("editor_list_sessions", new JsonObject()), "sessions").Count() == 1, "Expected one isolated editor");
            var initial = Ready(); report["initial_state"] = initial.DeepClone();
            var created = Tool("document_edit", Obj("context_id", S(initial, "application_context_id"), "request_id", "authoring-new", "mode", "apply", "dirty_policy", "discard",
                "operation", Obj("op", "new_blank", "directory", game, "options", Obj("title", "MCP map authoring acceptance", "theater", "TEMPERATE", "width", 100, "height", 100, "level", 4, "players", 2))));
            Await("edit_status", S(created, "plan_id"), "applied"); Ready();
            string baselinePath = Path.Combine(output, "baseline.map"); Save(baselinePath, "authoring-baseline-save");
            var baseline = Ready(); var context = Context();
            var beforeTerrain = Terrain(context); var beforeHouses = Houses(context);
            Write(Path.Combine(output, "baseline-terrain.json"), beforeTerrain); Write(Path.Combine(output, "baseline-houses.json"), beforeHouses);
            Check("blank_baseline", beforeTerrain.Count == 62 * 62 && A(beforeTerrain).All(r => I(r, "terrain.level") == 4 && I(r, "overlay.0") == 255) && Get(baseline, "document.undo_token") == null, "New map is not a flat blank baseline without history");
            report["baseline_document"] = Required(baseline, "document").DeepClone();

            var buildings = Query(context, Obj("kind", "object_types", "section", "Structures"));
            var templates = Query(context, Obj("kind", "terrain_templates"));
            var overlays = Query(context, Obj("kind", "overlay_types"));
            Write(Path.Combine(output, "building-catalog.json"), buildings); Write(Path.Combine(output, "terrain-catalog.json"), templates); Write(Path.Combine(output, "overlay-catalog.json"), overlays);
            var usable = A(buildings).Where(r => B(r, "renderable") && A(r, "footprint_offsets").Any()).OrderBy(r => A(r, "footprint_offsets").Count()).ThenBy(r => S(r, "type_id"), StringComparer.Ordinal).Take(2).ToArray();
            if (usable.Length < 2 || templates.Count == 0 || overlays.Count == 0)
            {
                ((JsonArray)report["unavailable"]!).Add(Obj("coverage", "actual_authoring_resources", "reason", "Need two renderable Structures, terrain templates and overlay catalog"));
                Check("actual_resources_available", false, "Required authoring resources unavailable");
            }
            Check("actual_resources_available", true, "Required resources unavailable");
            report["selected_buildings"] = new JsonArray(usable.Select(r => r.DeepClone()).ToArray());
            JsonNode? parent = null; int step = 0;
            JsonNode Preview(string tool, JsonNode scope, params JsonNode[] operations)
            {
                string request = "authoring-preview-" + (++step);
                var input = Obj("context_id", S(scope, "context_ref"), "request_id", request, "mode", "preview", "scope_policy", "expand", "protection_policy", "allow_mission", "operations", new JsonArray(operations));
                if (parent != null) input["parent"] = Identity(parent);
                var result = Tool(tool, input); Require(!B(result, "applied") && I(result, "changed_targets") > 0, "Preview did not retain edits");
                parent = result; Write(Path.Combine(output, request + ".json"), result);
                Check(request + "_live_unchanged", Eq(Ready()["document"], baseline["document"]), "Preview changed live document, history, target or dirty state");
                return result;
            }
            // Translated from the existing bridge and ramp planner regression geometries.
            Preview("terrain_edit", Context(Rectangle(68, 68, 79, 82)), Obj("op", "plateau", "base", 4));
            Preview("terrain_edit", Context(Rectangle(92, 68, 105, 82)), Obj("op", "plateau", "base", 4));
            Preview("terrain_edit", Context(Rectangle(80, 98, 98, 116)), Obj("op", "plateau", "base", 4));
            Preview("terrain_edit", context, Obj("op", "ramp", "start", new JsonArray(89, 116), "end", new JsonArray(89, 121), "base", 4));
            Preview("terrain_edit", context, Obj("op", "bridge", "start", new JsonArray(77, 75), "end", new JsonArray(96, 75), "kind", "concrete", "repair_huts", false));
            var candidateHouses = Houses(context, parent);
            if (!A(candidateHouses).Any(h => !B(h, "external")))
            {
                // This is a newly authored mission ID, then re-read from the registry before use.
                string authoredHouse = "MCPAUTHOR";
                Preview("mission_edit", context, Obj("op", "create", "kind", "house", "id", authoredHouse, "owner", authoredHouse));
                candidateHouses = Houses(context, parent);
            }
            var chosenHouse = A(candidateHouses).Where(h => !B(h, "external")).OrderBy(h => S(h, "id"), StringComparer.Ordinal).FirstOrDefault();
            Check("actual_house_registered", chosenHouse != null, "No registered candidate House is available");
            string house = S(chosenHouse!, "id"); report["selected_house"] = chosenHouse!.DeepClone();
            int initialNodeCount = Nodes(context, house, parent).Count;
            var nodeCells = new[] { new JsonArray(72, 74), new JsonArray(99, 74) };
            var expectedRaw = new List<string>();
            var nodeOperations = new JsonArray();
            for (int i = 0; i < 2; i++)
            {
                string type = S(usable[i], "type_id"); expectedRaw.Add($"{type},{I(nodeCells[i], "0")},{I(nodeCells[i], "1")}");
                nodeOperations.Add(Obj("op", "base_append", "house", house, "building", type, "cell", nodeCells[i]));
            }
            Preview("mission_edit", context, A(nodeOperations).Select(n => n.DeepClone()).ToArray());
            var expectedNodes = Nodes(context, house, parent); var expectedFields = HouseFields(context, house, parent);
            Write(Path.Combine(output, "candidate-base-nodes.json"), expectedNodes); Write(Path.Combine(output, "candidate-house-fields.json"), expectedFields);
            Check("candidate_complete_base_nodes", expectedNodes.Count == initialNodeCount + 2, "Candidate omitted base nodes");
            for (int i = 0; i < 2; i++)
            {
                var node = expectedNodes[initialNodeCount + i]!;
                byte[] raw = A(node, "raw_bytes").Select(v => checked((byte)I(v))).ToArray();
                Check("candidate_base_node_" + i, I(node, "index") == initialNodeCount + i && S(node, "building") == S(usable[i], "type_id") && Eq(node["cell"], nodeCells[i]) && !B(node, "control") && Encoding.UTF8.GetString(raw) == expectedRaw[i] && A(node, "matching_object_ids").Count() == 0, "Base-node fields/raw bytes differ from requested values");
            }
            Check("preview_numeric_live_terrain_unchanged", Eq(Terrain(context), beforeTerrain) && Eq(Houses(context), beforeHouses), "Preview changed live cells or House registry");
            var applyInput = Obj("plan_id", S(parent!, "plan_id"), "generation", 1, "request_id", "authoring-joint-apply");
            var applied = Tool("edit_apply", applyInput.DeepClone().AsObject());
            if (Get(applied, "status")?.GetValue<string>() == "preparing") applied = Await("edit_status", S(parent!, "plan_id"), "applied");
            var afterApply = Ready();
            Check("joint_commit_has_history", Get(afterApply, "document.undo_token") != null, "Joint authoring produced no undo transaction");
            var retry = Tool("edit_apply", applyInput);
            Check("joint_apply_exact_retry", S(applied, "transaction_ref") == S(retry, "transaction_ref") && Eq(Ready()["document"], afterApply["document"]), "Exact apply retry committed twice");
            context = Context(); var authoredTerrain = Terrain(context);
            var authoredHouses = Houses(context); var authoredNodes = Nodes(context, house); var authoredFields = HouseFields(context, house);
            Write(Path.Combine(output, "authored-terrain.json"), authoredTerrain); Write(Path.Combine(output, "authored-base-nodes.json"), authoredNodes); Write(Path.Combine(output, "authored-house-fields.json"), authoredFields);
            Check("committed_base_nodes_match_candidate", Eq(authoredNodes, expectedNodes) && Eq(authoredFields, expectedFields), "Committed base nodes or complete House fields differ from exact candidate");
            var cells = A(authoredTerrain).ToDictionary(CellKey);
            JsonNode At(int x, int y) => cells[$"{x:D5},{y:D5}"];
            Check("plateau_interiors_are_elevated", new[] { At(73, 75), At(99, 75), At(89, 107) }.All(r => I(r, "terrain.level") == 8), "Plateau interiors are not four levels above base");
            var rampCells = A(authoredTerrain).Where(r => I(r, "cell.0") >= 82 && I(r, "cell.0") <= 96 && I(r, "cell.1") >= 112 && I(r, "cell.1") <= 123).ToArray();
            var terrainGeometry = A(templates).Where(t => I(t, "variant") == 0 && Get(t, "template.cells") is JsonArray)
                .GroupBy(t => I(t, "raw")).ToDictionary(g => g.Key, g => (JsonArray)Required(g.First(), "template.cells"));
            bool Slope(JsonNode row)
            {
                int sub = I(row, "terrain.sub");
                return terrainGeometry.TryGetValue(I(row, "terrain.tile"), out var geometry) && sub < geometry.Count && geometry[sub] is JsonNode item && I(item, "slope") > 0;
            }
            Check("ramp_contains_actual_intermediate_slopes", rampCells.Where(r => I(r, "terrain.level") is >= 5 and <= 7 && Slope(r)).Select(r => I(r, "terrain.level")).Distinct().Count() == 3, "Ramp omitted actual slope TMP cells at intermediate levels 5,6,7");
            var deck = A(authoredTerrain).Where(r => I(r, "overlay.0") != 255).ToArray();
            Check("bridge_contains_catalog_backed_deck", deck.Length >= 3 && deck.All(r => I(r, "cell.1") == 75 && I(r, "cell.0") > 77 && I(r, "cell.0") < 96 && A(overlays).Any(o => I(o, "index") == I(r, "overlay.0") && S(o, "type_id").Contains("BRIDGE", StringComparison.OrdinalIgnoreCase) && A(o, "prepared_frames").Any(f => I(f) == I(r, "overlay.1")))), "Bridge deck is missing or does not resolve to actual catalog bridge overlay/frame");
            var bridgeHeadTypes = A(templates).Where(t => S(t, "label").Contains("bridg", StringComparison.OrdinalIgnoreCase) || S(t, "label").Contains("桥", StringComparison.Ordinal))
                .Select(t => I(t, "raw")).ToHashSet();
            Write(Path.Combine(output, "bridge-head-catalog.json"), new JsonArray(A(templates).Where(t => bridgeHeadTypes.Contains(I(t, "raw"))).Select(t => t.DeepClone()).ToArray()));
            Check("bridge_heads_change_actual_terrain", bridgeHeadTypes.Count > 0 && new[] { (75, 81), (91, 98) }.All(range => A(authoredTerrain).Any(r => I(r, "cell.0") >= range.Item1 && I(r, "cell.0") <= range.Item2 && Math.Abs(I(r, "cell.1") - 75) <= 4 && bridgeHeadTypes.Contains(I(r, "terrain.tile")) && I(r, "terrain.level") >= 4)), "Both bridge heads must contain actual catalog bridge TMP terrain");
            Write(Path.Combine(output, "bridge-deck.json"), new JsonArray(deck.Select(r => r.DeepClone()).ToArray()));
            void History(string direction)
            {
                var c = Context(); Tool("history_step", Obj("context_ref", S(c, "context_ref"), "direction", direction, "expected_token", S(c, direction + "_token"))); Ready();
            }
            History("undo"); var undone = Ready(); context = Context();
            Check("one_undo_restores_entire_joint_edit", Eq(Terrain(context), beforeTerrain) && Eq(Houses(context), beforeHouses) && Get(undone, "document.undo_token") == null && Get(undone, "document.redo_token") != null, "One undo did not restore blank terrain, overlays and House registry with no older authoring entries");
            History("redo"); context = Context();
            Check("one_redo_restores_exact_authored_data", Eq(Terrain(context), authoredTerrain) && Eq(Houses(context), authoredHouses) && Eq(Nodes(context, house), authoredNodes) && Eq(HouseFields(context, house), authoredFields), "Redo lost terrain, overlays, nodes or complete House fields");
            string savedPath = Path.Combine(output, "authored.map"); Save(savedPath, "authoring-save");
            report["saved_map_sha256"] = HashFile(savedPath);
            // Whole-map numeric inspection catches serialization changes beyond the construction region.
            var savedTerrain = Terrain(Context(Obj("kind", "whole_map"))); Write(Path.Combine(output, "saved-whole-map-terrain.json"), savedTerrain);
            var beforeOpen = Ready();
            var opened = Tool("document_edit", Obj("context_id", S(beforeOpen, "application_context_id"), "request_id", "authoring-reopen", "mode", "apply", "dirty_policy", "discard", "operation", Obj("op", "open", "directory", game, "path", savedPath)));
            Await("edit_status", S(opened, "plan_id"), "applied"); Ready(); context = Context();
            var reopenedTerrain = Terrain(Context(Obj("kind", "whole_map"))); var reopenedNodes = Nodes(context, house); var reopenedFields = HouseFields(context, house);
            Write(Path.Combine(output, "reopened-whole-map-terrain.json"), reopenedTerrain); Write(Path.Combine(output, "reopened-base-nodes.json"), reopenedNodes); Write(Path.Combine(output, "reopened-house-fields.json"), reopenedFields);
            Check("save_reopen_exact_whole_map_terrain_overlays", Eq(reopenedTerrain, savedTerrain), "Save/reopen changed actual whole-map terrain/subtiles/heights/ice or overlays/frames");
            Check("save_reopen_complete_base_nodes_and_house", Eq(reopenedNodes, expectedNodes) && Eq(reopenedFields, expectedFields) && Eq(Houses(context), authoredHouses), "Save/reopen lost complete node fields/raw bytes or House registry/fields");
            Check("same_isolated_editor_at_completion", S(Ready(), "instance_id") == S(initial, "instance_id") && A(Tool("editor_list_sessions", new JsonObject()), "sessions").Count() == 1, "Editor instance changed");
            report["final_document"] = Required(Ready(), "document").DeepClone(); checks["complete"] = true;
        }
        catch (Exception error)
        {
            checks["complete"] = false; report["failure"] = Obj("type", error.GetType().Name, "message", error.Message, "stack", error.StackTrace); Console.Error.WriteLine(error);
        }
        finally { client?.Dispose(); Write(Path.Combine(output, "calls.json"), Obj("checks", checks, "calls", calls, "sources", ToolSources(Self()))); }
        return Finish(output, report, checks);
    }
    sealed class BridgeClient : IDisposable
    {
        readonly Process process;
        readonly Task<string> stderr;
        readonly StreamWriter wire;
        readonly StreamWriter journal;
        readonly JsonArray calls;
        readonly string clientId, stderrPath;
        int sequence;
        bool disposed;

        public BridgeClient(string bridge, string clientId, string label, string output, JsonArray calls, StreamWriter journal)
        {
            this.calls = calls; this.journal = journal; this.clientId = clientId;
            stderrPath = Path.Combine(output, label + "-bridge-stderr.log");
            wire = new StreamWriter(new FileStream(Path.Combine(output, label + "-stdio.jsonl"), FileMode.CreateNew), new UTF8Encoding(false)) { AutoFlush = true };
            var info = new ProcessStartInfo(bridge)
            {
                RedirectStandardInput = true, RedirectStandardOutput = true, RedirectStandardError = true,
                UseShellExecute = false, CreateNoWindow = true,
                StandardInputEncoding = new UTF8Encoding(false), StandardOutputEncoding = Encoding.UTF8, StandardErrorEncoding = Encoding.UTF8
            };
            info.ArgumentList.Add("--client-id"); info.ArgumentList.Add(clientId);
            process = Process.Start(info) ?? throw new IOException("Official MCP bridge did not start");
            stderr = process.StandardError.ReadToEndAsync();
            try
            {
                Rpc("initialize", Obj("protocolVersion", "2025-11-25", "capabilities", new JsonObject(), "clientInfo", Obj("name", "map-authoring-acceptance", "version", "1")));
                Send(Obj("method", "notifications/initialized"));
            }
            catch { Dispose(); throw; }
        }
        void Log(string direction, JsonNode message) => wire.WriteLine(Obj("direction", direction, "client_id", clientId, "message", message).ToJsonString(Compact));
        void Send(JsonObject message)
        {
            message["jsonrpc"] = "2.0";
            Log("send", message);
            process.StandardInput.WriteLine(message.ToJsonString(Compact));
            process.StandardInput.Flush();
        }
        public JsonNode Rpc(string method, JsonObject parameters)
        {
            int id = ++sequence;
            Send(Obj("id", id, "method", method, "params", parameters));
            while (true)
            {
                string? line = process.StandardOutput.ReadLineAsync().WaitAsync(TimeSpan.FromSeconds(180)).GetAwaiter().GetResult();
                Require(line != null, "MCP bridge exited before responding");
                var response = JsonNode.Parse(line!) ?? throw new InvalidDataException("Empty MCP response");
                Log("receive", response);
                if (Get(response, "id") == null) continue;
                Require(I(response, "id") == id && Get(response, "error") == null, response.ToJsonString());
                return Required(response, "result").DeepClone();
            }
        }
        public JsonNode Tool(string name, JsonObject input, bool expectedError = false)
        {
            var response = Rpc("tools/call", Obj("name", name, "arguments", input));
            var result = Get(response, "structuredContent")?.DeepClone();
            if (result == null)
            {
                string text = S(A(response, "content").First(item => S(item, "type") == "text"), "text");
                try { result = JsonNode.Parse(text); }
                catch (JsonException) { result = Obj("message", text); }
            }
            Require(result != null, "Empty MCP tool result");
            bool error = Get(response, "isError")?.GetValue<bool>() == true || Get(result, "error") != null;
            var evidence = Obj("client_id", clientId, "tool", name, "input", input, "result", result, "is_error", error, "expected_error", expectedError);
            calls.Add(evidence.DeepClone());
            journal.WriteLine(evidence.ToJsonString(Compact));
            Console.WriteLine($"{clientId} {name}: error={error} status={Get(result, "status")}");
            Require(error == expectedError, $"{name}: expected error={expectedError}; {result}");
            return result!;
        }
        public void Dispose()
        {
            if (disposed) return;
            disposed = true;
            try
            {
                process.StandardInput.Close();
                if (!process.WaitForExit(5000)) { process.Kill(true); process.WaitForExit(5000); }
                File.WriteAllText(stderrPath, stderr.WaitAsync(TimeSpan.FromSeconds(10)).GetAwaiter().GetResult(), new UTF8Encoding(false));
            }
            catch (Exception error) { File.WriteAllText(stderrPath, "Bridge cleanup: " + error, new UTF8Encoding(false)); }
            finally { wire.Dispose(); process.Dispose(); }
        }
    }
}
