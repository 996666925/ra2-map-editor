#!/usr/bin/env dotnet
#:property TargetFramework=net10.0
#:property PublishAot=false
#:include lib/Verification.cs
using System.Diagnostics;
using System.Text;
using System.Text.Json;
using System.Text.Json.Nodes;
using static V;

return Guard(() => PathDraftAcceptance.Run(args));

// The runner owns one disposable editor; this client owns only its MCP bridge child.
static class PathDraftAcceptance
{
    static readonly JsonSerializerOptions Compact = new() { Encoder = System.Text.Encodings.Web.JavaScriptEncoder.UnsafeRelaxedJsonEscaping };
    static JsonObject Rect() => Obj("rectangle", new JsonArray(new JsonArray(56, 56), new JsonArray(111, 111)));
    static string CellKey(JsonNode row) => $"{I(row, "cell.0"):D5},{I(row, "cell.1"):D5}";
    static JsonArray Points(params int[][] points) => Arr(points.Select(point => (JsonNode)new JsonArray(point[0], point[1])));
    static JsonArray PathFor(string mode) => mode switch
    {
        "road_polyline" => Points([78, 68], [88, 78], [68, 84]),
        "cliff_polyline" => Points([70, 70], [86, 70], [86, 86]),
        "water_polyline" => Points([66, 66], [84, 66], [84, 72], [75, 72], [75, 84], [66, 84]),
        _ => throw new InvalidDataException("Unknown fixture mode")
    };
    static JsonObject Configuration(string mode, string symmetry = "off") => Obj("mode", mode, "base", null, "high_side", "right", "road_style", "paved",
        "symmetry", Obj("mode", symmetry, "horizontal_offset", 0, "vertical_offset", 0));
    static JsonObject PathOp(string op, params object?[] fields)
    {
        var operation = Obj(fields); operation["op"] = op;
        return Obj("op", "terrain_path", "operation", operation);
    }
    static JsonObject Identity(JsonNode plan) => Obj("plan_id", S(plan, "plan_id"), "generation", 1);
    static JsonNode Receipt(JsonNode value)
    {
        var copy = value.DeepClone().AsObject(); copy.Remove("image_available"); copy.Remove("image_hint");
        return copy;
    }
    static JsonNode PersistentDraft(JsonNode state)
    {
        // These are the retained user interaction. Accepted routing and the preview
        // are recomputed against the newly published map by the documented state API.
        var draft = Required(state, "draft");
        return Obj("max_points", I(state, "max_points"), "id", S(draft, "id"), "change_id", S(draft, "change_id"), "mode", S(draft, "mode"),
            "path", Required(draft, "path"), "path_total", I(draft, "path_total"), "path_truncated", B(draft, "path_truncated"),
            "configuration", Required(draft, "configuration"), "resolved_base", I(draft, "resolved_base"));
    }

    public static int Run(string[] args)
    {
        var cli = new Cli(args, "Verify exact deferred road, cliff and water GUI paths using the official MCP bridge and actual loaded terrain. Replaces one caller-owned disposable editor's map. Inherit isolated LOCALAPPDATA; output must be new.", "game-dir", "bridge output client-id");
        if (cli.Help) return 0;
        string output = cli.Path("output", "target/agent-smoke-map-path-draft"), bridge = cli.Path("bridge", "target/debug/ra2-map-mcp.exe"), game = cli.Path("game-dir");
        string clientId = cli.Text("client-id", "path-draft-" + Guid.NewGuid().ToString("N"));
        Require(File.Exists(bridge) && Directory.Exists(game), "Provide existing bridge and game directory");
        string? local = Environment.GetEnvironmentVariable("LOCALAPPDATA");
        Require(!string.IsNullOrWhiteSpace(local), "Inherit the disposable editor's isolated LOCALAPPDATA");
        string normal = Path.Combine(Environment.GetFolderPath(Environment.SpecialFolder.UserProfile), "AppData", "Local");
        Require(!string.Equals(Path.GetFullPath(local!).TrimEnd('\\', '/'), Path.GetFullPath(normal).TrimEnd('\\', '/'), StringComparison.OrdinalIgnoreCase), "LOCALAPPDATA must be isolated");
        NewDirectory(output);
        var checks = new JsonObject(); var calls = new JsonArray();
        var report = Obj("sources", ToolSources(Self()), "bridge", bridge, "bridge_sha256", HashFile(bridge), "game_directory", game, "localappdata", local, "client_id", clientId,
            "coverage", "Actual TEMPERATE catalog and level-4 blank maps; typed GUI confirmed vertices and retained candidate terrain, not pointer input or synthetic templates. Missing planners/art fail.");
        using var journal = new StreamWriter(new FileStream(Path.Combine(output, "calls.jsonl"), FileMode.CreateNew), new UTF8Encoding(false)) { AutoFlush = true };
        BridgeClient? client = null;
        void Check(string name, bool condition, string message) { checks[name] = condition; Require(condition, message); }
        try
        {
            client = new BridgeClient(bridge, clientId, "primary", output, calls, journal);
            JsonNode Tool(string name, JsonObject input, bool error = false) => client.Tool(name, input, error);
            var names = A(client.Rpc("tools/list", new JsonObject()), "tools").Select(tool => S(tool, "name")).ToHashSet(StringComparer.Ordinal);
            foreach (string name in new[] { "editor_list_sessions", "editor_get_state", "editor_get_context", "editor_map_view_state", "editor_map_view_edit", "editor_query", "map_inspect", "terrain_edit", "map_settings_edit", "document_edit", "edit_status", "edit_apply", "edit_discard", "history_step", "file_prepare", "file_apply", "editor_job" }) Require(names.Contains(name), "Missing MCP tool: " + name);
            JsonNode State() => Tool("editor_get_state", Obj("capture_context", true));
            JsonNode Ready(bool allowPath = false)
            {
                var timer = Stopwatch.StartNew();
                while (true)
                {
                    var state = State();
                    if (!new[] { "loading", "assets", "refresh", "saving", "dialog" }.Any(key => B(state, "busy." + key)) && (allowPath || !B(state, "busy.gesture"))) return state;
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
            JsonNode Context(JsonNode? candidate = null, bool whole = false, JsonNode? scope = null)
            {
                var input = Obj("scope", scope ?? (whole ? Obj("kind", "whole_map") : Rect()));
                if (candidate != null) input["candidate"] = Identity(candidate);
                return Tool("editor_get_context", input);
            }
            JsonNode View() => Tool("editor_map_view_state", new JsonObject());
            JsonNode Draft() => Required(View(), "state.terrain_path").DeepClone();
            JsonArray ReadPath(JsonNode draft, string part)
            {
                var rows = new JsonArray();
                for (int offset = 0; ;)
                {
                    var result = Tool("editor_map_view_state", Obj("terrain_path", Obj("content_id", S(draft, "draft.content_id"), "part", part, "offset", offset, "limit", 2)));
                    var page = Required(result, "state.terrain_path.page");
                    Require(S(page, "content_id") == S(draft, "draft.content_id") && S(page, "part") == part && I(page, "offset") == offset && A(page, "cells").Count() <= 2, "Path page binding or bounded ordered offset differs");
                    foreach (var row in A(page, "cells")) rows.Add(row.DeepClone());
                    if (Field(page, "next_offset") == null) { Require(rows.Count == I(page, "total"), "Path pages omitted confirmed points"); return rows; }
                    int next = I(page, "next_offset"); Require(next == offset + A(page, "cells").Count() && next > offset, "Path pagination skipped or repeated points"); offset = next;
                }
            }
            JsonNode Gui(string request, params JsonNode[] operations)
            {
                var view = View(); return Tool("editor_map_view_edit", Obj("context_id", S(view, "view_context_id"), "request_id", request, "operations", Arr(operations)));
            }
            void Cancel(string request) { if (Field(Draft(), "draft") != null) Gui(request, Obj("op", "cancel_interaction")); }
            JsonArray Terrain(JsonNode? candidate = null, bool whole = false, JsonNode? contextOverride = null)
            {
                var context = contextOverride ?? (candidate == null ? Context(null, whole) : Required(candidate, "context")); var rows = new List<JsonNode>();
                for (int offset = 0; ;)
                {
                    var input = Obj("context_ref", S(context, "context_ref"), "offset", offset);
                    if (candidate != null) input["candidate"] = Identity(candidate);
                    var page = Tool("map_inspect", input);
                    foreach (var row in A(page, "items").Where(row => Get(row, "terrain") != null)) rows.Add(Obj("cell", Required(row, "cell"), "terrain", Required(row, "terrain"), "overlay", Required(row, "overlay")));
                    if (Get(page, "next_offset") == null) break;
                    int next = I(page, "next_offset"); Require(next > offset, "Inspection made no progress"); offset = next;
                }
                Require(rows.Count == I(context, "scope.count") && rows.Select(CellKey).Distinct().Count() == rows.Count, "Inspection omitted or duplicated actual cells");
                return Arr(rows.OrderBy(CellKey, StringComparer.Ordinal));
            }
            JsonArray Query(JsonObject query)
            {
                var context = Context(); var rows = new JsonArray();
                for (int offset = 0; ;)
                {
                    var page = Tool("editor_query", Obj("context_id", S(context, "context_ref"), "query", query, "offset", offset, "limit", 100));
                    foreach (var row in A(page, "items")) rows.Add(row.DeepClone());
                    if (Get(page, "next_offset") == null) { Require(rows.Count == I(page, "total"), "Query lost records"); return rows; }
                    int next = I(page, "next_offset"); Require(next > offset, "Query made no progress"); offset = next;
                }
            }
            JsonObject EditArgs(string request, JsonNode operation, JsonNode? parent = null, JsonNode? scope = null)
            {
                var context = Context(parent, scope: scope); var input = Obj("context_id", S(context, "context_ref"), "request_id", request, "mode", "preview", "scope_policy", "expand", "protection_policy", "preserve_mission", "operations", new JsonArray(operation.DeepClone()));
                if (parent != null) input["parent"] = Identity(parent);
                return input;
            }
            JsonNode Prepare(string request, JsonNode draft)
            {
                var input = EditArgs(request, Obj("op", "path_draft", "source_draft_id", S(draft, "draft.id"), "source_content_id", S(draft, "draft.content_id")));
                var prepared = Tool("terrain_edit", input);
                Require(!B(prepared, "applied") && I(prepared, "changed_targets") > 0, "Exact path preparation has no retained terrain changes");
                var retried = Tool("terrain_edit", input);
                Check(request + "_full_preview_retry", Eq(Receipt(prepared), Receipt(retried)), "Preview exact retry changed fields beyond image hints");
                var result = Required(prepared, "results.0.result");
                Check(request + "_exact_binding_and_no_warning", S(result, "source_draft_id") == S(draft, "draft.id") && S(result, "source_content_id") == S(draft, "draft.content_id")
                    && S(result, "mode") == S(draft, "draft.mode") && I(result, "points") == A(draft, "draft.path").Count() && Field(result, "warning") == null, "Path result binding/vertices differ or actual geometry has a warning");
                Write(Path.Combine(output, request + ".json"), prepared); return prepared;
            }
            JsonObject ApplyArgs(JsonNode plan, string request) => Obj("plan_id", S(plan, "plan_id"), "generation", 1, "request_id", request);
            JsonNode Apply(JsonNode plan, string request) { var result = Tool("edit_apply", ApplyArgs(plan, request)); Require(B(result, "applied"), "Candidate was not applied"); return result; }
            void Discard(JsonNode plan, string request) => Tool("edit_discard", Obj("plan_id", S(plan, "plan_id"), "generation", 1, "request_id", request));
            void Completion(JsonNode receipt, JsonNode draft, bool completed, string reason, string name)
            {
                var rows = A(receipt, "terrain_path_draft_completion").ToArray();
                Check(name, rows.Length == 1 && S(rows[0], "source_draft_id") == S(draft, "draft.id") && S(rows[0], "source_content_id") == S(draft, "draft.content_id") && B(rows[0], "completed") == completed && S(rows[0], "reason") == reason, "Wrong exact-path completion receipt");
            }
            void History(string direction, JsonNode? knownContext = null)
            {
                var context = knownContext ?? Context(); Tool("history_step", Obj("context_ref", S(context, "context_ref"), "direction", direction, "expected_token", S(context, direction + "_token"))); Ready();
            }
            JsonNode Begin(string request, string mode, JsonArray path, JsonNode? config = null)
            {
                Cancel(request + "-cancel"); config ??= Configuration(mode);
                Gui(request + "-new", PathOp("new", "start", path[0], "configuration", config));
                if (path.Count > 1) Gui(request + "-append", PathOp("append", "points", Arr(path.Skip(1))));
                var draft = Draft();
                Check(request + "_full_confirmed_path", Eq(draft["draft"]?["path"], path) && Eq(draft["draft"]?["configuration"], config)
                    && S(draft, "draft.mode") == mode && I(draft, "draft.resolved_base") == 4 && S(draft, "draft.content_id").Length == 64 && S(draft, "draft.id").Length > 0 && S(draft, "draft.change_id").Length > 0, "GUI did not retain the complete actual path/configuration/identities");
                return draft;
            }
            void Save(string path, string request)
            {
                var plan = Tool("file_prepare", Obj("context_id", S(Context(), "context_ref"), "request_id", request + "-prepare", "operation", Obj("op", "save_map", "path", path, "overwrite", "deny")));
                string id = S(plan, "file_plan_id"); Await("editor_job", id, "ready");
                Tool("file_apply", Obj("file_plan_id", id, "generation", 1, "request_id", request + "-apply")); Await("editor_job", id, "complete"); Ready(); Require(File.Exists(path), "Save created no map bytes");
            }

            Check("one_isolated_editor", A(Tool("editor_list_sessions", new JsonObject()), "sessions").Count() == 1, "Expected one isolated editor");
            string instance = S(Ready(), "instance_id"); var savedMaps = new JsonArray();
            foreach (string mode in new[] { "road_polyline", "cliff_polyline", "water_polyline" })
            {
                string tag = mode; var initial = Ready();
                var created = Tool("document_edit", Obj("context_id", S(initial, "application_context_id"), "request_id", tag + "-new-map", "mode", "apply", "dirty_policy", "discard",
                    "operation", Obj("op", "new_blank", "directory", game, "options", Obj("title", "MCP exact " + mode, "theater", "TEMPERATE", "width", 100, "height", 100, "level", 4, "players", 2))));
                Await("edit_status", S(created, "plan_id"), "applied"); var baselineState = Ready(); var baseline = Terrain(); Write(Path.Combine(output, tag + "-baseline.json"), baseline);
                Check(tag + "_real_flat_baseline", baseline.Count == 56 * 56 && A(baseline).All(row => I(row, "terrain.level") == 4 && I(row, "overlay.0") == 255) && Field(baselineState, "document.undo_token") == null, "Need actual flat blank terrain and empty history");
                var path = PathFor(mode); var config = Configuration(mode); var draft = Begin(tag + "-draft", mode, path, config);
                Check(tag + "_complete_paged_confirmed_path", Eq(ReadPath(draft, "path"), path) && Eq(Draft(), draft), "Read pages changed draft or lost/reordered confirmed vertices");
                Check(tag + "_valid_actual_planner", B(draft, "draft.valid") && Field(draft, "draft.error") == null && I(draft, "draft.preview.terrain_cells") > 0, "Actual loaded planner cannot build fixture; coverage cannot be skipped");
                var beforeTrim = draft;
                Gui(tag + "-truncate", PathOp("truncate", "keep", 2)); var trimmed = Draft();
                Check(tag + "_truncate_retains_identity", Eq(trimmed["draft"]?["path"], Arr(path.Take(2))) && S(trimmed, "draft.id") == S(draft, "draft.id") && S(trimmed, "draft.content_id") != S(draft, "draft.content_id"), "Truncate failed to retain the exact prefix with new content generation");
                Gui(tag + "-append-rest", PathOp("append", "points", Arr(path.Skip(2)))); draft = Draft();
                Check(tag + "_append_restores_content_with_new_generation", Eq(draft["draft"]?["path"], path) && S(draft, "draft.id") == S(beforeTrim, "draft.id") && S(draft, "draft.content_id") != S(beforeTrim, "draft.content_id"), "Append lost full vertices or ABA identity protection");
                var changedConfig = config.DeepClone().AsObject(); changedConfig["road_style"] = "dirt";
                Gui(tag + "-config-change", PathOp("configuration", "configuration", changedConfig)); var configured = Draft();
                Gui(tag + "-config-restore", PathOp("configuration", "configuration", config)); draft = Draft();
                Check(tag + "_configuration_aba_generation", S(configured, "draft.id") == S(draft, "draft.id") && Eq(configured["draft"]?["configuration"], changedConfig) && Eq(draft["draft"]?["configuration"], config) && S(configured, "draft.content_id") != S(draft, "draft.content_id"), "Frozen configuration changes did not preserve identity and invalidate old content");
                Check(tag + "_gui_edits_preserve_document_and_terrain", Eq(Ready(true)["document"], baselineState["document"]) && Eq(Terrain(), baseline), "Draft editing wrote live terrain or history");
                var prepared = Prepare(tag + "-preview", draft); var expected = Terrain(prepared); Write(Path.Combine(output, tag + "-candidate.json"), expected);
                var templates = Query(Obj("kind", "terrain_templates")); var rawTiles = A(templates).Select(row => I(row, "raw")).ToHashSet();
                Write(Path.Combine(output, tag + "-actual-templates.json"), templates);
                var beforeByCell = A(baseline).ToDictionary(CellKey); var changedCells = A(expected).Where(row => !Eq(row, beforeByCell[CellKey(row)])).ToArray();
                Check(tag + "_uses_real_catalog_terrain", templates.Count > 0 && changedCells.Length > 0 && changedCells.All(row => rawTiles.Contains(I(row, "terrain.tile"))), "Candidate did not resolve every changed cell to the actual loaded catalog");
                Check(tag + "_preview_preserves_complete_draft_and_map", Eq(Draft(), draft) && Eq(Ready(true)["document"], baselineState["document"]) && Eq(Terrain(), baseline) && !Eq(expected, baseline), "Preview mutated draft/map or produced no terrain");
                var applied = Apply(prepared, tag + "-apply"); Completion(applied, draft, true, "published_exact_draft", tag + "_exact_completion");
                var appliedState = Ready(); var after = Terrain(contextOverride: applied["context"]);
                Check(tag + "_apply_matches_every_candidate_cell", Eq(after, expected) && Field(Draft(), "draft") == null, "Applied terrain/overlays differ from immutable candidate or exact draft was not cleared");
                var later = Begin(tag + "-later", mode, Points([100, 100]), config); var retryState = State(); var retry = Tool("edit_apply", ApplyArgs(prepared, tag + "-apply"));
                var retryDraft = Draft(); var retryDoc = State(); var retryTerrain = after.DeepClone();
                Write(Path.Combine(output, tag + "-retry.json"), Obj("original", applied, "retry", retry, "draft_before", later, "draft_after", retryDraft, "document_before", retryState["document"], "document_after", retryDoc["document"]));
                Check(tag + "_retry_full_receipt", Eq(Receipt(retry), Receipt(applied)), "Exact retry changed a field beyond image hints");
                Check(tag + "_retry_preserves_later_draft", Eq(retryDraft, later), "Exact retry cleared or changed a later draft");
                Check(tag + "_retry_preserves_document_and_terrain", Eq(retryDoc["document"], retryState["document"]) && Eq(retryTerrain, after), "Retry changed map/history");
                History("undo", applied["context"]); Check(tag + "_undo_complete_terrain_history_and_cancel", Eq(Terrain(), baseline) && Field(Draft(), "draft") == null && Eq(Field(Ready(), "document.undo_token"), Field(baselineState, "document.undo_token")), "One undo did not restore all terrain/history and cancel transient draft");
                History("redo"); Check(tag + "_redo_exact_candidate", Eq(Terrain(), expected) && Field(Draft(), "draft") == null && S(Ready(), "document.undo_token") == S(appliedState, "document.undo_token"), "Redo differs or recreates GUI draft");
                string saved = Path.Combine(output, tag + ".map"); Save(saved, tag + "-save"); string hash = HashFile(saved); var whole = Terrain(whole: true); var savedState = Ready();
                var opened = Tool("document_edit", Obj("context_id", S(savedState, "application_context_id"), "request_id", tag + "-reopen", "mode", "apply", "dirty_policy", "discard", "operation", Obj("op", "open", "source", "disk", "directory", game, "path", saved)));
                Await("edit_status", S(opened, "plan_id"), "applied"); var reopenedState = Ready(); var reopened = Terrain(whole: true);
                Write(Path.Combine(output, tag + "-saved-whole-map.json"), whole); Write(Path.Combine(output, tag + "-reopened-whole-map.json"), reopened);
                Check(tag + "_save_reopen_every_terrain_overlay", Eq(reopened, whole) && !B(reopenedState, "document.dirty") && HashFile(saved) == hash && S(reopenedState, "document.document_id") != S(savedState, "document.document_id"), "Disk reopen changed complete terrain/overlays or did not create clean document");
                savedMaps.Add(Obj("mode", mode, "path", saved, "sha256", hash));
            }
            report["saved_maps"] = savedMaps;

            // Controls use another real blank map, so all route cases are independent of saved maps.
            var controlInitial = Ready(); var controlCreated = Tool("document_edit", Obj("context_id", S(controlInitial, "application_context_id"), "request_id", "controls-new-map", "mode", "apply", "dirty_policy", "discard",
                "operation", Obj("op", "new_blank", "directory", game, "options", Obj("title", "MCP path controls", "theater", "TEMPERATE", "width", 100, "height", 100, "level", 4, "players", 2))));
            Await("edit_status", S(controlCreated, "plan_id"), "applied"); Ready(); var controlTerrain = Terrain(); var controlState = State();
            var roadPath = PathFor("road_polyline"); var roadConfig = Configuration("road_polyline");
            var prefixPath = Arr(roadPath.Take(2)); var prefixDraft = Begin("accepted-prefix", "road_polyline", prefixPath, roadConfig);
            var accepted = Required(prefixDraft, "draft.accepted_road_path");
            Check("road_prefix_complete_bounded_summary", !B(accepted, "truncated") && I(accepted, "count") == A(accepted, "cells").Count() && I(accepted, "count") > 2 && S(accepted, "content_id").Length == 64, "RoadRoute has no complete actual accepted centerline");
            Check("road_complete_paged_accepted_centerline", Eq(ReadPath(prefixDraft, "accepted_road_path"), accepted["cells"]) && Eq(Draft(), prefixDraft), "Paged accepted centerline lost points or changed draft");
            var prefixPlan = Prepare("accepted-prefix-preview", prefixDraft); var prefixTerrain = Terrain(prefixPlan);
            Gui("accepted-prefix-extend", PathOp("append", "points", Arr(roadPath.Skip(2)))); var extendedDraft = Draft();
            var extendedAccepted = Required(extendedDraft, "draft.accepted_road_path");
            Check("road_append_retains_exact_accepted_centerline", !B(extendedAccepted, "truncated") && I(extendedAccepted, "count") > I(accepted, "count")
                && Eq(Arr(A(extendedAccepted, "cells").Take(I(accepted, "count"))), accepted["cells"]), "Appending a later leg recomputed the accepted first staircase");
            var extendedPlan = Prepare("accepted-extended-preview", extendedDraft); var extendedTerrain = Terrain(extendedPlan);
            var extendedCells = A(extendedTerrain).ToDictionary(CellKey); var originalCells = A(controlTerrain).ToDictionary(CellKey);
            var prefixEvidence = A(prefixTerrain).Where(row => I(row, "cell.1") <= 72 && !Eq(row, originalCells[CellKey(row)])).ToArray();
            Check("road_candidate_preserves_first_leg_terrain", prefixEvidence.Length > 0 && prefixEvidence.All(row => Eq(row, extendedCells[CellKey(row)])), "Extended candidate changed the previously accepted first-leg terrain");
            Gui("accepted-prefix-truncate", PathOp("truncate", "keep", 2)); var restoredPrefix = Draft();
            var restoredPlan = Prepare("accepted-restored-preview", restoredPrefix); var restoredTerrain = Terrain(restoredPlan);
            Check("road_truncate_restores_exact_prefix_candidate", Eq(restoredTerrain, prefixTerrain) && Eq(restoredPrefix["draft"]?["accepted_road_path"]?["cells"], accepted["cells"])
                && S(restoredPrefix, "draft.id") == S(prefixDraft, "draft.id") && S(restoredPrefix, "draft.content_id") != S(prefixDraft, "draft.content_id"), "Truncate lost accepted route or ABA generation");
            Discard(prefixPlan, "discard-prefix"); Discard(extendedPlan, "discard-extended"); Discard(restoredPlan, "discard-restored");
            Check("discard_keeps_complete_path_and_live_map", Eq(Draft(), restoredPrefix) && Eq(Terrain(), controlTerrain) && Eq(State()["document"], controlState["document"]), "Discard changed draft, terrain or history");
            var discardedError = Tool("edit_apply", ApplyArgs(restoredPlan, "discarded-apply-refused"), true);
            Check("discarded_apply_keeps_complete_path", S(discardedError, "error.code") == "edit_rejected" && Eq(Draft(), restoredPrefix) && Eq(Terrain(), controlTerrain) && Eq(State()["document"], controlState["document"]), "Discarded apply cleared draft or altered map");
            var staleContent = Tool("terrain_edit", EditArgs("stale-content-refused", Obj("op", "path_draft", "source_draft_id", S(prefixDraft, "draft.id"), "source_content_id", S(prefixDraft, "draft.content_id"))), true);
            Check("old_content_generation_rejected_after_aba", S(staleContent, "error.code") == "edit_rejected" && Eq(Draft(), restoredPrefix) && Eq(Terrain(), controlTerrain), "Old ABA content was accepted or rejection changed live state");
            var staleRead = Tool("editor_map_view_state", Obj("terrain_path", Obj("content_id", S(prefixDraft, "draft.content_id"), "part", "path", "offset", 0, "limit", 2)), true);
            Check("old_generation_paged_read_rejected_without_changes", Get(staleRead, "error") != null && Eq(Draft(), restoredPrefix) && Eq(State()["document"], controlState["document"]), "Old generation paged read returned current points or changed state");
            var boundOperation = Obj("op", "path_draft", "source_draft_id", S(restoredPrefix, "draft.id"), "source_content_id", S(restoredPrefix, "draft.content_id"));
            var mixedInput = EditArgs("mixed-path-root-refused", boundOperation);
            mixedInput["operations"] = new JsonArray(boundOperation.DeepClone(), Obj("op", "road", "path", roadPath, "style", "paved"));
            var mixedError = Tool("terrain_edit", mixedInput, true);
            Check("bound_path_must_be_sole_root_operation", S(mixedError, "error.code") == "edit_rejected" && S(mixedError, "error.message").Contains("sole operation", StringComparison.Ordinal)
                && Eq(Draft(), restoredPrefix) && Eq(Terrain(), controlTerrain) && Eq(State()["document"], controlState["document"]), "Mixed exact-path candidate was accepted or failed for an unrelated reason or changed state");
            var parentControl = Prepare("root-only-parent-control", restoredPrefix);
            var nestedError = Tool("terrain_edit", EditArgs("nested-bound-path-refused", boundOperation, parentControl), true);
            Check("bound_path_cannot_rebind_under_parent", S(nestedError, "error.code") == "edit_rejected" && S(nestedError, "error.message").Contains("root candidate", StringComparison.Ordinal)
                && Eq(Draft(), restoredPrefix) && Eq(Terrain(), controlTerrain) && Eq(State()["document"], controlState["document"]), "Nested path binding was accepted or changed state");
            Discard(parentControl, "root-only-parent-discard");
            Gui("invalid-road-path", PathOp("path", "points", Points([78, 68], [78, 68]))); var invalid = Draft();
            Check("invalid_path_remains_fully_readable", !B(invalid, "draft.valid") && Field(invalid, "draft.error") != null && Eq(invalid["draft"]?["path"], Points([78, 68], [78, 68])) && S(invalid, "draft.id") == S(prefixDraft, "draft.id"), "Invalid planner geometry was lost or silently committed");
            var invalidError = Tool("terrain_edit", EditArgs("invalid-path-refused", Obj("op", "path_draft", "source_draft_id", S(invalid, "draft.id"), "source_content_id", S(invalid, "draft.content_id"))), true);
            Check("invalid_path_prepare_preserves_live_state", S(invalidError, "error.code") == "edit_rejected" && Eq(Draft(), invalid) && Eq(Terrain(), controlTerrain) && Eq(State()["document"], controlState["document"]), "Invalid path preparation changed live state");
            Cancel("invalid-path-cleanup");

            foreach (string change in new[] { "path_changed", "path_aba", "configuration_aba", "same_content_new_identity", "exact_descendant", "overwrite_descendant", "symmetry" })
            {
                var before = Terrain(); var beforeState = State();
                var config = change == "symmetry" ? Configuration("road_polyline", "vertical") : roadConfig;
                var source = Begin(change + "-draft", "road_polyline", roadPath, config);
                Check(change + "_actual_planner_valid", B(source, "draft.valid") && Field(source, "draft.error") == null, "Actual road planner cannot build lifecycle fixture");
                var parent = Prepare(change + "-preview", source); var expected = Terrain(parent); var finalPlan = parent;
                if (change is "path_changed" or "path_aba")
                {
                    Gui(change + "-modify", PathOp("append", "points", Points([68, 96])));
                    if (change == "path_aba") Gui(change + "-restore", PathOp("truncate", "keep", roadPath.Count));
                }
                else if (change == "configuration_aba")
                {
                    var changed = roadConfig.DeepClone().AsObject(); changed["road_style"] = "dirt";
                    Gui(change + "-modify", PathOp("configuration", "configuration", changed)); Gui(change + "-restore", PathOp("configuration", "configuration", roadConfig));
                }
                else if (change == "same_content_new_identity") Begin(change + "-replace", "road_polyline", roadPath, config);
                else if (change == "exact_descendant")
                {
                    finalPlan = Tool("map_settings_edit", EditArgs(change + "-child", Obj("op", "author", "author", "Exact frozen GUI path descendant"), parent));
                    Check("descendant_keeps_parent_exact_terrain", Eq(Terrain(finalPlan), expected) && Eq(Terrain(parent), expected), "Cross-domain child changed immutable path output or parent");
                }
                else if (change == "overwrite_descendant")
                {
                    var baseCells = A(before).ToDictionary(CellKey); var overwritten = A(expected).First(row => !Eq(row["terrain"], baseCells[CellKey(row)]["terrain"]));
                    int originalRaw = I(baseCells[CellKey(overwritten)], "terrain.tile"); var clear = A(Query(Obj("kind", "terrain_templates"))).First(row => I(row, "raw") == originalRaw && I(row, "variant") == 0);
                    var oneCell = Obj("cells", new JsonArray(Required(overwritten, "cell").DeepClone()));
                    finalPlan = Tool("terrain_edit", EditArgs(change + "-child", Obj("op", "stamp", "tile_id", I(clear, "tile_id"), "variant", 0, "subtile", 0, "cell", Required(overwritten, "cell"), "whole_template", false, "base_level", 4, "auto_lat", false), parent, oneCell));
                    var descendant = Terrain(finalPlan);
                    Check("descendant_overwrites_one_exact_path_output", !Eq(descendant, expected) && Eq(Terrain(parent), expected), "Overwrite child did not change path terrain or mutated retained parent");
                    expected = descendant;
                }
                var current = Draft();
                if (change is "path_changed" or "path_aba" or "configuration_aba")
                    Check(change + "_same_identity_distinct_content_generation", S(current, "draft.id") == S(source, "draft.id") && S(current, "draft.change_id") != S(source, "draft.change_id") && S(current, "draft.content_id") != S(source, "draft.content_id"), "Changed/ABA fixture did not establish distinct generation");
                if (change is "path_aba" or "configuration_aba" or "same_content_new_identity")
                    Check(change + "_restored_exact_content", Eq(current["draft"]?["path"], source["draft"]?["path"]) && Eq(current["draft"]?["configuration"], source["draft"]?["configuration"])
                        && (change != "same_content_new_identity" || S(current, "draft.id") != S(source, "draft.id")), "ABA/new identity fixture did not restore exact path/configuration");
                if (change == "symmetry")
                {
                    var baseCells = A(before).ToDictionary(CellKey); var changedCells = A(expected).Where(row => !Eq(row, baseCells[CellKey(row)])).ToArray();
                    Check("symmetry_contains_real_terrain_on_both_sides", changedCells.Any(row => I(row, "cell.0") > I(row, "cell.1") + 2) && changedCells.Any(row => I(row, "cell.1") > I(row, "cell.0") + 2), "Symmetric candidate omitted real reflected terrain");
                    var centerline = ReadPath(source, "accepted_road_path");
                    var mapping = Query(Obj("kind", "symmetry_mapping", "axis", "vertical", "offset", 0, "cells", centerline)); var candidateCells = A(expected).ToDictionary(CellKey);
                    Check("symmetry_reflects_every_accepted_road_cell", mapping.Count == centerline.Count && A(mapping).All(row => B(row, "available") && Eq(row["target"], new JsonArray(I(row, "cell.1"), I(row, "cell.0")))
                        && new[] { Required(row, "cell"), Required(row, "target") }.All(at => { string cell = CellKey(Obj("cell", at)); return !Eq(candidateCells[cell]["terrain"], baseCells[cell]["terrain"]); })), "An accepted road traversal cell or its actual reflected target lacks road terrain");
                }
                var receipt = Apply(finalPlan, change + "-apply"); bool completed = change is "exact_descendant" or "symmetry";
                Completion(receipt, source, completed, completed ? "published_exact_draft" : change == "overwrite_descendant" ? "terrain_changed_in_descendant" : "draft_changed_or_replaced", change + "_completion");
                Ready(allowPath: !completed);
                var after = Terrain(); var afterDraft = Draft();
                Check(change + "_publishes_exact_candidate_and_preserves_newer_draft", Eq(after, expected) && (completed ? Field(afterDraft, "draft") == null : Field(afterDraft, "draft") != null && Eq(PersistentDraft(afterDraft), PersistentDraft(current))), "Published output differs or a later/changed interaction was changed or cleared");
                Write(Path.Combine(output, change + "-evidence.json"), Obj("source", source, "current_before_apply", current, "current_after_apply", afterDraft, "receipt", receipt, "candidate", expected, "after", after));
                History("undo"); Check(change + "_one_undo_restores_all_terrain_and_history", Eq(Terrain(), before) && Field(Draft(), "draft") == null && Eq(Field(State(), "document.undo_token"), Field(beforeState, "document.undo_token")), "One undo failed to restore complete terrain/history and cancel interaction");
            }
            Check("saved_maps_untouched_by_later_controls", savedMaps.All(row => HashFile(S(row, "path")) == S(row, "sha256")), "Later controls overwrote saved map bytes");
            Check("same_single_editor_at_completion", S(Ready(), "instance_id") == instance && A(Tool("editor_list_sessions", new JsonObject()), "sessions").Count() == 1, "Editor instance changed");
            checks["complete"] = true;
        }
        catch (Exception error) { checks["complete"] = false; report["failure"] = Obj("type", error.GetType().Name, "message", error.Message, "stack", error.StackTrace); Console.Error.WriteLine(error); }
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
                Rpc("initialize", Obj("protocolVersion", "2025-11-25", "capabilities", new JsonObject(), "clientInfo", Obj("name", "map-path-draft-acceptance", "version", "1")));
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
            var started = DateTimeOffset.UtcNow; var timer = Stopwatch.StartNew();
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
            var evidence = Obj("started_utc", started.ToString("O"), "elapsed_ms", timer.Elapsed.TotalMilliseconds, "client_id", clientId, "tool", name, "input", input, "result", result, "is_error", error, "expected_error", expectedError);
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
