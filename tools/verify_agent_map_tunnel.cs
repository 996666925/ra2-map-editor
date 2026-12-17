#!/usr/bin/env dotnet
#:property TargetFramework=net10.0
#:property PublishAot=false
#:include lib/Verification.cs
using System.Diagnostics;
using System.Globalization;
using System.Text;
using System.Text.Json;
using System.Text.Json.Nodes;
using static V;

return Guard(() => TunnelAcceptance.Run(args));

// Starts only its official bridge child. The caller owns one disposable isolated editor.
static class TunnelAcceptance
{
    static readonly JsonSerializerOptions Compact = new() { Encoder = System.Text.Encodings.Web.JavaScriptEncoder.UnsafeRelaxedJsonEscaping };
    static readonly string[] Sections = ["Tubes", "TunnelReverse", "TunnelPortalFacing", "TunnelPortalBackup"];
    static JsonObject Rect() => Obj("rectangle", new JsonArray(new JsonArray(64, 64), new JsonArray(125, 125)));
    static JsonArray PathAt(int y) => new(Enumerable.Range(76, 17).Select(x => (JsonNode)new JsonArray(x, y)).ToArray());
    static JsonArray Vertices(int y) => new(new JsonArray(76, y), new JsonArray(92, y));
    static JsonObject Tunnel(string op, params object?[] fields)
    {
        var operation = Obj(fields); operation["op"] = op;
        return Obj("op", "tunnel", "operation", operation);
    }
    static JsonArray Sorted(IEnumerable<JsonNode> rows) => Arr(rows.OrderBy(row => row.ToJsonString(), StringComparer.Ordinal));
    static string CellKey(JsonNode row) => $"{I(row, "cell.0"):D5},{I(row, "cell.1"):D5}";
    static JsonObject Identity(JsonNode plan) => Obj("plan_id", S(plan, "plan_id"), "generation", 1);
    static string Raw(JsonNode row) => Encoding.UTF8.GetString(A(row, "raw_bytes").Select(v => checked((byte)I(v))).ToArray());
    static JsonNode Receipt(JsonNode result)
    {
        // Cached rendered receipts add these hints after stripping inline image data.
        // Keep every transaction, result, completion, context and other field exact.
        var copy = result.DeepClone().AsObject();
        copy.Remove("image_available");
        copy.Remove("image_hint");
        return copy;
    }

    public static int Run(string[] args)
    {
        var cli = new Cli(args, "Verify exact GUI tunnel draft handoff through the official MCP bridge, real catalog portals/Tubes, safe completion and retries, undo/redo and save/reopen. Replaces one disposable editor's map. Inherit isolated LOCALAPPDATA; output must be new.", "game-dir", "bridge output client-id");
        if (cli.Help) return 0;
        string output = cli.Path("output", "target/agent-smoke-map-tunnel");
        string bridge = cli.Path("bridge", "target/debug/ra2-map-mcp.exe");
        string game = cli.Path("game-dir");
        string clientId = cli.Text("client-id", "tunnel-" + Guid.NewGuid().ToString("N"));
        Require(File.Exists(bridge) && Directory.Exists(game), "Provide existing --bridge and --game-dir");
        Require(clientId.Length is > 0 and <= 128, "Use --client-id with 1..128 characters");
        string? local = Environment.GetEnvironmentVariable("LOCALAPPDATA");
        Require(!string.IsNullOrWhiteSpace(local), "Inherit the disposable editor's isolated LOCALAPPDATA");
        string normal = Path.Combine(Environment.GetFolderPath(Environment.SpecialFolder.UserProfile), "AppData", "Local");
        Require(!string.Equals(Path.GetFullPath(local!).TrimEnd('\\', '/'), Path.GetFullPath(normal).TrimEnd('\\', '/'), StringComparison.OrdinalIgnoreCase), "LOCALAPPDATA must be isolated");
        NewDirectory(output);
        var checks = new JsonObject(); var calls = new JsonArray();
        var report = Obj("sources", ToolSources(Self()), "bridge", bridge, "bridge_sha256", HashFile(bridge), "game_directory", game,
            "localappdata", local, "client_id", clientId, "fixture", Obj("size", new JsonArray(100, 100), "level", 4,
                "main_path", PathAt(80), "independent_secondary_path", PathAt(100)),
            "coverage", "Real blank TEMPERATE map and actual loaded catalog only; GUI path/configuration commands, not synthetic pointer gestures. Missing resources or absent portal placement fail.");
        using var journal = new StreamWriter(new FileStream(Path.Combine(output, "calls.jsonl"), FileMode.CreateNew), new UTF8Encoding(false)) { AutoFlush = true };
        BridgeClient? client = null;
        void Check(string name, bool condition, string message) { checks[name] = condition; Require(condition, message); }
        try
        {
            client = new BridgeClient(bridge, clientId, "primary", output, calls, journal);
            JsonNode Tool(string name, JsonObject input, bool error = false) => client.Tool(name, input, error);
            var tools = A(client.Rpc("tools/list", new JsonObject()), "tools").Select(n => S(n, "name")).ToHashSet(StringComparer.Ordinal);
            foreach (string name in new[] { "editor_list_sessions", "editor_get_state", "editor_get_context", "editor_map_view_state", "editor_map_view_edit", "editor_query", "map_inspect", "terrain_edit", "map_settings_edit", "document_edit", "edit_status", "edit_apply", "edit_discard", "history_step", "file_prepare", "file_apply", "editor_job" })
                Require(tools.Contains(name), "Missing MCP tool: " + name);
            JsonNode State() => Tool("editor_get_state", Obj("capture_context", true));
            JsonNode Ready()
            {
                var timer = Stopwatch.StartNew();
                while (true)
                {
                    var state = State();
                    if (!new[] { "loading", "assets", "refresh", "saving", "gesture", "dialog" }.Any(key => B(state, "busy." + key))) return state;
                    Require(timer.Elapsed < TimeSpan.FromSeconds(180), "Editor did not become idle"); Thread.Sleep(100);
                }
            }
            JsonNode Await(string tool, string id, string expected)
            {
                var timer = Stopwatch.StartNew();
                while (true)
                {
                    var result = Tool(tool, tool == "editor_job" ? Obj("op", "get", "reference", id) : Obj("plan_id", id));
                    string status = S(result, "status"); if (status == expected) return result;
                    Require(status is "preparing" or "ready" or "validating" or "committing" or "saving" or "queued", "Unexpected terminal status: " + result);
                    Require(timer.Elapsed < TimeSpan.FromSeconds(180), "Timed out waiting for " + id); Thread.Sleep(100);
                }
            }
            JsonNode Context(bool whole = false) => Tool("editor_get_context", Obj("scope", whole ? Obj("kind", "whole_map") : Rect()));
            JsonNode View() => Tool("editor_map_view_state", new JsonObject());
            JsonNode Gui(string request, params JsonNode[] operations)
            {
                var view = View();
                return Tool("editor_map_view_edit", Obj("context_id", S(view, "view_context_id"), "request_id", request, "operations", Arr(operations)));
            }
            JsonNode Draft() => Required(View(), "state.tunnel").DeepClone();
            JsonArray Query(JsonObject query, JsonNode? candidate = null)
            {
                var context = Context(); var rows = new JsonArray();
                for (int offset = 0; ;)
                {
                    var input = Obj("context_id", S(context, "context_ref"), "query", query, "offset", offset, "limit", 100);
                    if (candidate != null) input["candidate"] = Identity(candidate);
                    var page = Tool("editor_query", input);
                    foreach (var row in A(page, "items")) rows.Add(row.DeepClone());
                    if (Get(page, "next_offset") == null) { Require(rows.Count == I(page, "total"), "Query lost records"); return rows; }
                    int next = I(page, "next_offset"); Require(next > offset, "Query made no progress"); offset = next;
                }
            }
            JsonArray Terrain(bool whole = false)
            {
                var context = Context(whole); var rows = new List<JsonNode>();
                for (int offset = 0; ;)
                {
                    var page = Tool("map_inspect", Obj("context_ref", S(context, "context_ref"), "offset", offset));
                    foreach (var row in A(page, "items").Where(row => Get(row, "terrain") != null))
                        rows.Add(Obj("cell", Required(row, "cell"), "terrain", Required(row, "terrain"), "overlay", Required(row, "overlay")));
                    if (Get(page, "next_offset") == null) break;
                    int next = I(page, "next_offset"); Require(next > offset, "Inspection made no progress"); offset = next;
                }
                Require(rows.Count == I(context, "scope.count") && rows.Select(CellKey).Distinct().Count() == rows.Count, "Inspection omitted or duplicated terrain");
                return Arr(rows.OrderBy(CellKey, StringComparer.Ordinal));
            }
            JsonArray Ini(string section, JsonNode? candidate = null) => Sorted(A(Query(Obj("kind", "ini_fields", "section", section), candidate))
                .Select(row => (JsonNode)Obj("key", Required(row, "key"), "value", Required(row, "value"))));
            JsonNode Graph(JsonNode? candidate = null)
            {
                var graph = new JsonObject(); foreach (string section in Sections) graph[section] = Ini(section, candidate); return graph;
            }
            JsonNode Snapshot() => Obj("terrain", Terrain(), "tunnels", Sorted(A(Query(Obj("kind", "tunnels")))), "graph", Graph());
            JsonObject EditArgs(string request, params JsonNode[] operations) => Obj("context_id", S(Context(), "context_ref"), "request_id", request,
                "mode", "preview", "scope_policy", "expand", "protection_policy", "preserve_mission", "operations", Arr(operations));
            JsonObject Operation(JsonNode state, bool bound = true)
            {
                var op = Obj("op", "tunnel", "path", Required(state, "draft.path"), "replace_key", Field(state, "draft.replace_key"),
                    "exit_facing", I(state, "draft.exit_facing"), "auto_art", B(state, "configuration.auto_art"));
                if (bound) op["source_draft_id"] = S(state, "draft.id");
                if (S(state, "configuration.art.mode") == "family") op["art_family"] = I(state, "configuration.art.id");
                return op;
            }
            JsonNode Prepare(string request, JsonNode draft, bool bound = true)
            {
                var prepared = Tool("terrain_edit", EditArgs(request, Operation(draft, bound)));
                Require(!B(prepared, "applied") && I(prepared, "changed_targets") > 0, "Tunnel preparation made no retained change");
                Write(Path.Combine(output, request + ".json"), prepared); return prepared;
            }
            JsonObject ApplyArgs(JsonNode plan, string request) => Obj("plan_id", S(plan, "plan_id"), "generation", 1, "request_id", request);
            JsonNode Apply(JsonNode plan, string request)
            {
                var applied = Tool("edit_apply", ApplyArgs(plan, request));
                Require(B(applied, "applied"), "Tunnel apply was not published"); Ready(); return applied;
            }
            void Completion(JsonNode receipt, JsonNode draft, bool completed, string name)
            {
                var handoffs = A(receipt, "tunnel_draft_completion").ToArray();
                Check(name, handoffs.Length == 1 && S(handoffs[0], "source_draft_id") == S(draft, "draft.id")
                    && B(handoffs[0], "completed") == completed
                    && S(handoffs[0], "reason") == (completed ? "published_exact_draft" : "draft_changed_or_replaced"), "Wrong exact-draft completion receipt");
            }
            void History(string direction)
            {
                var context = Context(); Tool("history_step", Obj("context_ref", S(context, "context_ref"), "direction", direction, "expected_token", S(context, direction + "_token"))); Ready();
            }
            void Cancel(string request)
            {
                if (Field(Draft(), "draft") != null) Gui(request, Obj("op", "cancel_interaction"));
            }
            void Save(string path, string request)
            {
                var plan = Tool("file_prepare", Obj("context_id", S(Context(), "context_ref"), "request_id", request + "-prepare",
                    "operation", Obj("op", "save_map", "path", path, "overwrite", "deny")));
                string id = S(plan, "file_plan_id"); Await("editor_job", id, "ready");
                Tool("file_apply", Obj("file_plan_id", id, "generation", 1, "request_id", request + "-apply")); Await("editor_job", id, "complete"); Ready();
                Require(File.Exists(path), "Save did not create map bytes");
            }

            Check("one_isolated_editor", A(Tool("editor_list_sessions", new JsonObject()), "sessions").Count() == 1, "Expected one isolated editor");
            var initial = Ready(); string instance = S(initial, "instance_id");
            var created = Tool("document_edit", Obj("context_id", S(initial, "application_context_id"), "request_id", "tunnel-new", "mode", "apply", "dirty_policy", "discard",
                "operation", Obj("op", "new_blank", "directory", game, "options", Obj("title", "MCP tunnel draft lifecycle", "theater", "TEMPERATE", "width", 100, "height", 100, "level", 4, "players", 2))));
            Await("edit_status", S(created, "plan_id"), "applied"); Ready();
            var baseline = Snapshot(); var baselineState = Ready();
            Write(Path.Combine(output, "baseline.json"), baseline);
            Check("real_flat_terrain_baseline", A(baseline, "terrain").Count() == 62 * 62 && A(baseline, "terrain").All(row => I(row, "terrain.level") == 4 && I(row, "overlay.0") == 255)
                && A(baseline, "tunnels").Count() == 0 && Field(baselineState, "document.undo_token") == null, "Need a real level-4 blank map with no preexisting tunnel/history");
            var templates = Query(Obj("kind", "terrain_templates")); var tunnelState = Draft();
            Write(Path.Combine(output, "terrain-catalog.json"), templates); Write(Path.Combine(output, "initial-tunnel-state.json"), tunnelState);
            var families = A(tunnelState, "art_families").ToArray();
            Check("actual_tunnel_family_available", families.Length > 0, "No real loaded tunnel art family; acceptance cannot skip portal coverage");
            var family = families[0]; int familyId = I(family, "id");
            var xTemplate = A(templates).FirstOrDefault(t => I(t, "tile_id") == I(family, "x_tile") && I(t, "variant") == 0 && I(t, "template.width") == 4 && I(t, "template.height") == 3);
            var yTemplate = A(templates).FirstOrDefault(t => I(t, "tile_id") == I(family, "y_tile") && I(t, "variant") == 0 && I(t, "template.width") == 3 && I(t, "template.height") == 4);
            Check("family_resolves_to_actual_tmp_templates", xTemplate != null && yTemplate != null, "Tunnel family does not resolve to both real portal TMP templates");
            int[] portalRaw = [I(xTemplate!, "raw"), I(yTemplate!, "raw")];
            report["selected_family"] = Obj("family", family, "x_template", xTemplate, "y_template", yTemplate);
            var configuration = Obj("auto_art", true, "art", Obj("mode", "family", "id", familyId));
            JsonNode StartDraft(string request, int y)
            {
                Cancel(request + "-cancel");
                Gui(request, Obj("op", "tool", "tool", "tunnel"), Tunnel("configuration", "configuration", configuration), Tunnel("new"), Tunnel("path", "points", Vertices(y), "exit_facing", 2));
                var draft = Draft();
                Check(request + "_real_interpolated_draft", B(draft, "draft.path_valid") && Eq(draft["draft"]?["path"], PathAt(y))
                    && I(draft, "draft.exit_facing") == 2 && Eq(draft["configuration"], configuration) && Field(draft, "draft.replace_key") == null,
                    "GUI did not publish the independent full interpolated route/configuration");
                return draft;
            }
            var mainDraft = StartDraft("main-draft", 80);
            var beforePreview = Ready(); var mainPlan = Prepare("main-preview", mainDraft);
            var candidateTunnels = Query(Obj("kind", "tunnels"), mainPlan); var candidateGraph = Graph(mainPlan);
            Check("preview_preserves_exact_gui_draft", Eq(Draft(), mainDraft), "Preview consumed or modified GUI draft");
            Check("preview_preserves_live_document_and_terrain", Eq(Ready()["document"], beforePreview["document"]) && Eq(Snapshot(), baseline), "Preview wrote map/history/terrain");
            var candidateRoute = A(candidateTunnels).Single();
            Check("candidate_complete_route", Eq(candidateRoute["path"], PathAt(80)) && Eq(candidateRoute["entry"], new JsonArray(76, 80)) && Eq(candidateRoute["exit"], new JsonArray(92, 80))
                && I(candidateRoute, "entry_direction") == 2 && I(candidateRoute, "exit_facing") == 2 && A(candidateRoute, "steps").Count() == 16 && A(candidateRoute, "steps").All(step => I(step) == 2)
                && Field(candidateRoute, "error") == null, "Candidate route differs from independently expected 17-cell eastbound path");
            var applied = Apply(mainPlan, "main-apply"); Completion(applied, mainDraft, true, "apply_completes_exact_original_draft");
            var result = Required(applied, "results.0.result"); string key = S(result, "key");
            Check("apply_places_real_portal_art", B(result, "has_art") && Field(result, "art_warning") == null, "Real portal art was not placed; warnings do not satisfy portal acceptance");
            var completedDraft = Draft();
            Check("applied_draft_cleared_and_actual_tunnel_selected", Field(completedDraft, "draft") == null && S(completedDraft, "selected_key") == key, "Apply did not clear/select its exact GUI draft");
            var authored = Snapshot(); var appliedState = Ready();
            Check("actual_tubes_match_exact_candidate", Eq(authored["tunnels"], Sorted(A(candidateTunnels))) && Eq(authored["graph"], candidateGraph), "Published Tubes/metadata differ from prepared candidate");
            var route = A(authored, "tunnels").Single(); string reverseKey = S(route, "generated_reverse_key");
            string expectedForward = "76,80,2,92,80," + string.Join(",", Enumerable.Repeat("2", 16)) + ",-1";
            string expectedReverse = "92,80,6,76,80," + string.Join(",", Enumerable.Repeat("6", 16)) + ",-1";
            var tubes = A(authored, "graph.Tubes").ToDictionary(row => S(row, "key"));
            Check("independent_forward_reverse_bytes_and_facing", tubes.Count == 2 && S(tubes[key], "value") == expectedForward && S(tubes[reverseKey], "value") == expectedReverse
                && Raw(route) == expectedForward && A(authored, "graph.TunnelPortalFacing").Single(row => S(row, "key") == key)["value"]!.GetValue<string>() == "2"
                && A(authored, "graph.TunnelReverse").Single(row => S(row, "key") == key)["value"]!.GetValue<string>() == reverseKey, "Raw forward/reverse route or explicit facing/link metadata differs");
            var originalCells = A(baseline, "terrain").ToDictionary(CellKey); var authoredCells = A(authored, "terrain").ToDictionary(CellKey);
            var backups = A(authored, "graph.TunnelPortalBackup").ToArray(); var backupCells = new HashSet<string>(StringComparer.Ordinal);
            foreach (var backup in backups)
            {
                int[] f = S(backup, "value").Split(',').Select(value => int.Parse(value, CultureInfo.InvariantCulture)).ToArray();
                Require(f.Length == 10, "Portal backup omitted original or placed terrain values"); string at = $"{f[0]:D5},{f[1]:D5}";
                Require(backupCells.Add(at) && originalCells.ContainsKey(at) && authoredCells.ContainsKey(at), "Portal backup cell duplicated or outside inspection");
                bool Matches(JsonNode row, int offset) => I(row, "terrain.tile") == f[offset] && I(row, "terrain.sub") == f[offset + 1] && I(row, "terrain.level") == f[offset + 2] && I(row, "terrain.ice") == f[offset + 3];
                Require(Matches(originalCells[at], 2) && Matches(authoredCells[at], 6) && portalRaw.Contains(f[6]), "Portal backup did not describe actual catalog terrain before/after");
            }
            Check("both_portals_have_exact_backed_terrain", backups.Length > 0 && new[] { 76, 92 }.All(x => backupCells.Any(at => { var row = authoredCells[at]; return Math.Abs(I(row, "cell.0") - x) <= 3 && Math.Abs(I(row, "cell.1") - 80) <= 3; }))
                && authoredCells.All(pair => backupCells.Contains(pair.Key) || Eq(pair.Value, originalCells[pair.Key])), "Portal footprints/backup ownership are incomplete or unrelated terrain changed");
            Write(Path.Combine(output, "authored.json"), authored); Write(Path.Combine(output, "main-applied.json"), applied);
            var newer = StartDraft("later-draft", 94); var retryState = Ready();
            var retry = Tool("edit_apply", ApplyArgs(mainPlan, "main-apply"));
            var retryDraft = Draft(); var afterRetryState = Ready(); var retryMap = Snapshot();
            Write(Path.Combine(output, "main-retry.json"), Obj("original", applied, "retry", retry,
                "draft_before", newer, "draft_after", retryDraft, "document_before", retryState["document"], "document_after", afterRetryState["document"],
                "receipt_equal_without_image_hints", Eq(Receipt(retry), Receipt(applied)), "map_equal", Eq(retryMap, authored)));
            Check("exact_retry_preserves_complete_business_receipt", Eq(Receipt(retry), Receipt(applied)), "Exact retry changed a receipt field other than cached image hints");
            Check("exact_retry_preserves_later_draft", Eq(retryDraft, newer), "Exact retry touched a later GUI draft");
            Check("exact_retry_preserves_document_and_history", Eq(afterRetryState["document"], retryState["document"]), "Exact retry changed the document or history");
            Check("exact_retry_preserves_complete_map", Eq(retryMap, authored), "Exact retry committed map or terrain again");
            History("undo");
            // Shared GUI history cancels transient gestures; it never restores a completed draft.
            Check("one_undo_restores_full_path_portals_and_history", Eq(Snapshot(), baseline) && Field(Draft(), "draft") == null && Eq(Field(Ready(), "document.undo_token"), Field(baselineState, "document.undo_token"))
                && S(Ready(), "document.document_id") == S(appliedState, "document.document_id"), "One undo did not restore full terrain/Tubes/metadata and previous history or cancel transient draft");
            History("redo");
            Check("one_redo_restores_full_path_portals_and_history", Eq(Snapshot(), authored) && Field(Draft(), "draft") == null && S(Ready(), "document.undo_token") == S(appliedState, "document.undo_token"), "One redo lost complete tunnel/portal state or recreated a transient draft");
            Cancel("before-save-cancel");
            string saved = Path.Combine(output, "tunnel.map"); Save(saved, "tunnel-save");
            var allTerrain = Terrain(true); Write(Path.Combine(output, "saved-whole-map-terrain.json"), allTerrain);
            var savedState = Ready(); string savedHash = HashFile(saved);
            var opened = Tool("document_edit", Obj("context_id", S(savedState, "application_context_id"), "request_id", "tunnel-reopen", "mode", "apply", "dirty_policy", "discard",
                "operation", Obj("op", "open", "source", "disk", "directory", game, "path", saved)));
            Await("edit_status", S(opened, "plan_id"), "applied"); var reopenedState = Ready(); var reopened = Snapshot(); var reopenedTerrain = Terrain(true);
            Write(Path.Combine(output, "reopened.json"), reopened); Write(Path.Combine(output, "reopened-whole-map-terrain.json"), reopenedTerrain);
            Check("save_reopen_complete_tubes_paths_portals_metadata", Eq(reopened, authored) && Eq(reopenedTerrain, allTerrain) && !B(reopenedState, "document.dirty") && HashFile(saved) == savedHash
                && S(reopenedState, "document.document_id") != S(savedState, "document.document_id"), "Explicit disk reopen did not preserve full route/portals/metadata as a new clean document");
            report["saved_map"] = Obj("path", saved, "sha256", savedHash);

            // Every following attempt uses a disjoint second route; successful cases are undone.
            var guardDraft = StartDraft("guard-draft", 100); var guardState = Ready();
            var mismatched = Operation(guardDraft); mismatched["exit_facing"] = 3;
            var wrong = Tool("terrain_edit", EditArgs("failed-mismatched-prepare", mismatched), true);
            Check("mismatched_binding_rejected_without_clearing", S(wrong, "error.code") == "edit_rejected" && Eq(Draft(), guardDraft) && Eq(Snapshot(), reopened) && Eq(Ready()["document"], guardState["document"]), "Mismatched bound configuration was accepted or changed live state");
            var duplicate = Operation(guardDraft, false);
            var failedBatch = Tool("terrain_edit", EditArgs("failed-batch-prepare", Operation(guardDraft), duplicate), true);
            Check("late_prepare_failure_preserves_draft_and_atomic_map", S(failedBatch, "error.code") == "edit_rejected" && Eq(Draft(), guardDraft) && Eq(Snapshot(), reopened) && Eq(Ready()["document"], guardState["document"]), "Late tunnel failure consumed draft or partially published route/art");
            var discarded = Prepare("discarded-preview", guardDraft);
            Tool("edit_discard", Obj("plan_id", S(discarded, "plan_id"), "generation", 1, "request_id", "discard-plan"));
            Check("discard_preserves_exact_draft_and_map", Eq(Draft(), guardDraft) && Eq(Snapshot(), reopened) && Eq(Ready()["document"], guardState["document"]), "Discard changed map/history/draft");
            var discardedError = Tool("edit_apply", ApplyArgs(discarded, "discarded-apply-refused"), true);
            Check("discarded_apply_preserves_draft", S(discardedError, "error.code") == "edit_rejected" && Eq(Draft(), guardDraft)
                && Eq(Snapshot(), reopened) && Eq(Ready()["document"], guardState["document"]), "Rejected discarded apply cleared draft or failed for an unrelated reason");
            var stale = Prepare("stale-preview", guardDraft);
            Tool("map_settings_edit", Obj("context_id", S(Context(), "context_ref"), "request_id", "intervening-author", "mode", "apply", "operations", new JsonArray(Obj("op", "author", "author", "Tunnel stale candidate control")))); Ready();
            var staleState = Ready();
            var staleError = Tool("edit_apply", ApplyArgs(stale, "stale-apply-refused"), true);
            Check("stale_apply_preserves_draft_and_current_map", S(staleError, "error.code") == "edit_rejected" && Eq(Draft(), guardDraft)
                && Eq(Snapshot(), reopened) && Eq(Ready()["document"], staleState["document"]), "Stale candidate consumed interaction, wrote old map or failed for an unrelated reason");
            History("undo"); Cancel("after-stale-cancel");
            foreach (string change in new[] { "path_changed", "path_aba", "configuration_aba", "same_content_new_identity", "ordinary_unbound" })
            {
                var draft = StartDraft(change + "-draft", 100); var before = Snapshot(); var beforeState = Ready();
                var plan = Prepare(change + "-preview", draft, change != "ordinary_unbound");
                if (change is "path_changed" or "path_aba")
                {
                    Gui(change + "-modify", Tunnel("path", "points", new JsonArray(new JsonArray(76, 100), new JsonArray(92, 101)), "exit_facing", 3));
                    if (change == "path_aba") Gui(change + "-restore", Tunnel("path", "points", Vertices(100), "exit_facing", 2));
                }
                else if (change == "configuration_aba")
                {
                    Gui(change + "-modify", Tunnel("configuration", "configuration", Obj("auto_art", false, "art", Obj("mode", "family", "id", familyId))));
                    Gui(change + "-restore", Tunnel("configuration", "configuration", configuration));
                }
                else if (change == "same_content_new_identity") StartDraft(change + "-replace", 100);
                var current = Draft();
                if (change is "path_changed" or "path_aba" or "configuration_aba")
                    Check(change + "_same_identity_new_generation", S(current, "draft.id") == S(draft, "draft.id") && S(current, "draft.change_id") != S(draft, "draft.change_id"),
                        "Manual-change fixture did not preserve identity with a distinct mutation generation");
                if (change is "path_aba" or "configuration_aba" or "same_content_new_identity")
                    Check(change + "_content_restored_with_distinct_generation", Eq(current["draft"]?["path"], draft["draft"]?["path"]) && Eq(current["configuration"], draft["configuration"])
                        && S(current, "draft.change_id") != S(draft, "draft.change_id") && (change != "same_content_new_identity" || S(current, "draft.id") != S(draft, "draft.id")), "ABA/new draft fixture failed to establish changed identity/generation");
                var receipt = Apply(plan, change + "-apply");
                if (change == "ordinary_unbound") Check("ordinary_route_has_no_completion_claim", Get(receipt, "tunnel_draft_completion") == null, "Ordinary tunnel claimed GUI draft");
                else Completion(receipt, draft, false, change + "_not_completed");
                var after = Snapshot();
                Check(change + "_candidate_published_draft_preserved", Eq(Draft(), current) && A(after, "tunnels").Count() == A(before, "tunnels").Count() + 1
                    && A(after, "tunnels").Any(row => Eq(row["path"], PathAt(100)) && I(row, "exit_facing") == 2), "Unchanged candidate did not publish exactly, or later/modified GUI draft was cleared");
                Write(Path.Combine(output, change + "-evidence.json"), Obj("original_draft", draft, "current_draft", current, "receipt", receipt, "after", after));
                History("undo");
                Check(change + "_undo_restores_map_cancels_draft", Eq(Snapshot(), before) && Field(Draft(), "draft") == null
                    && Eq(Field(Ready(), "document.undo_token"), Field(beforeState, "document.undo_token")), "Undo failed to restore exact map/history or cancel transient draft");
                Cancel(change + "-cleanup");
            }
            Check("original_saved_bytes_untouched_by_later_edits", HashFile(saved) == savedHash, "Later draft/candidate work rewrote saved map bytes");
            Check("same_single_editor_at_completion", S(Ready(), "instance_id") == instance && A(Tool("editor_list_sessions", new JsonObject()), "sessions").Count() == 1, "Editor instance changed");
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
                Rpc("initialize", Obj("protocolVersion", "2025-11-25", "capabilities", new JsonObject(), "clientInfo", Obj("name", "map-tunnel-acceptance", "version", "1")));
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
