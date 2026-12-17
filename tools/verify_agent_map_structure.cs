#!/usr/bin/env dotnet
#:property TargetFramework=net10.0
#:property PublishAot=false
#:include lib/Verification.cs
using System.Diagnostics;
using System.Text;
using System.Text.Json;
using System.Text.Json.Nodes;
using static V;

return Guard(() => StructureAcceptance.Run(args));

// Uses the existing official-rmcp stdio client pattern. Only bridge children are started/stopped.
// The caller must start one disposable editor under the same isolated LOCALAPPDATA first.
static class StructureAcceptance
{
    static readonly JsonSerializerOptions Compact = new()
    {
        Encoder = System.Text.Encodings.Web.JavaScriptEncoder.UnsafeRelaxedJsonEscaping
    };
    const int FirstWaypoint = 1000, Waypoints = 160;

    public static int Run(string[] args)
    {
        var cli = new Cli(args,
            "Verify complete resize/crop reports plus successful geometry migration and LocalSize preview/apply/undo/redo/save/reopen through the official MCP bridge. Replaces the map in one disposable editor; does not start or stop the editor. Inherit its isolated LOCALAPPDATA. Output must be a new directory.",
            "game-dir", "bridge output client-id");
        if (cli.Help) return 0;
        string output = cli.Path("output", "target/agent-smoke-map-structure");
        string bridge = cli.Path("bridge", "target/debug/ra2-map-mcp.exe");
        string game = cli.Path("game-dir");
        string clientId = cli.Text("client-id", "structure-" + Guid.NewGuid().ToString("N"));
        Require(File.Exists(bridge) && Directory.Exists(game), "Provide an existing --bridge and --game-dir");
        Require(clientId.Length is > 0 and <= 128, "Use a --client-id with 1..128 characters");
        string? local = Environment.GetEnvironmentVariable("LOCALAPPDATA");
        Require(!string.IsNullOrWhiteSpace(local), "Set LOCALAPPDATA to the same isolated directory used by the disposable editor");
        string localRoot = Path.GetFullPath(local!);
        string normalLocal = Path.Combine(Environment.GetFolderPath(Environment.SpecialFolder.UserProfile), "AppData", "Local");
        Require(!string.Equals(localRoot.TrimEnd('\\', '/'), Path.GetFullPath(normalLocal).TrimEnd('\\', '/'), StringComparison.OrdinalIgnoreCase),
            "LOCALAPPDATA must be isolated from the normal Windows profile before running this verifier");
        NewDirectory(output);
        var checks = new JsonObject();
        var calls = new JsonArray();
        var report = Obj("sources", ToolSources(Self()), "bridge", bridge, "bridge_sha256", HashFile(bridge),
            "game_directory", game, "localappdata", localRoot, "client_id", clientId,
            "fixture", Obj("size", new JsonArray(20, 20), "waypoint_first", FirstWaypoint, "waypoint_count", Waypoints));
        using var journal = new StreamWriter(new FileStream(Path.Combine(output, "calls.jsonl"), FileMode.CreateNew), new UTF8Encoding(false)) { AutoFlush = true };
        BridgeClient? main = null, foreign = null;

        void Check(string name, bool condition, string message)
        {
            checks[name] = condition;
            Require(condition, message);
        }
        try
        {
            main = new BridgeClient(bridge, clientId, "primary", output, calls, journal);
            var tools = A(main.Rpc("tools/list", new JsonObject()), "tools").Select(tool => S(tool, "name")).ToHashSet(StringComparer.Ordinal);
            foreach (string name in new[] { "editor_list_sessions", "editor_get_state", "editor_get_context", "editor_query", "map_inspect", "objects_edit", "document_edit", "edit_status", "edit_apply", "edit_discard", "history_step", "map_structure_edit", "map_structure_report", "file_prepare", "file_apply", "editor_job" })
                Require(tools.Contains(name), $"Missing MCP tool: {name}");
            JsonNode Tool(string name, JsonObject arguments, bool error = false) => main.Tool(name, arguments, error);
            JsonNode State() => Tool("editor_get_state", Obj("capture_context", true));
            JsonNode Context() => Tool("editor_get_context", Obj("scope", Obj("kind", "document")));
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
                    var input = tool == "editor_job" ? Obj("op", "get", "reference", id) : Obj("plan_id", id);
                    var result = Tool(tool, input);
                    string status = S(result, "status");
                    if (status == expected) return result;
                    Require(status is "preparing" or "validating" or "committing" or "saving" or "queued" or "ready", $"Unexpected {id} status: {result}");
                    Require(timer.Elapsed < TimeSpan.FromSeconds(180), $"Timed out waiting for {id} => {expected}");
                    Thread.Sleep(100);
                }
            }
            JsonArray Objects()
            {
                var context = Context();
                var rows = new JsonArray();
                int offset = 0;
                while (true)
                {
                    var page = Tool("editor_query", Obj("context_id", S(context, "context_ref"), "query", Obj("kind", "objects", "section", "Waypoints"), "offset", offset, "limit", 64));
                    foreach (var item in A(page, "items")) rows.Add(item.DeepClone());
                    if (Get(page, "next_offset") == null)
                    {
                        Require(rows.Count == I(page, "total"), "Waypoint query lost records");
                        return rows;
                    }
                    int next = I(page, "next_offset");
                    Require(next > offset, "Waypoint query made no progress");
                    offset = next;
                }
            }
            void Save(string path, string name, bool overwrite)
            {
                var accepted = Tool("file_prepare", Obj("context_id", S(Context(), "context_ref"), "request_id", name + "-prepare",
                    "operation", Obj("op", "save_map", "path", path, "overwrite", overwrite ? "if_unchanged" : "deny")));
                string id = S(accepted, "file_plan_id");
                Await("editor_job", id, "ready");
                Tool("file_apply", Obj("file_plan_id", id, "generation", 1, "request_id", name + "-apply"));
                Await("editor_job", id, "complete");
                Ready();
                Require(File.Exists(path), "Save did not create the byte observation file");
            }
            JsonArray Query(JsonObject query, string? candidate = null, string? applicationContext = null)
            {
                string context = applicationContext ?? S(Context(), "context_ref");
                var rows = new JsonArray();
                for (int offset = 0; ;)
                {
                    var input = Obj("context_id", context, "query", query, "offset", offset, "limit", 100);
                    if (candidate != null) input["candidate"] = Obj("plan_id", candidate, "generation", 1);
                    var page = Tool("editor_query", input);
                    if (candidate != null) Require(S(page, "source") == "exact_prepared_document", "Query did not read the exact prepared structural document");
                    foreach (var item in A(page, "items")) rows.Add(item.DeepClone());
                    if (Get(page, "next_offset") == null) { Require(rows.Count == I(page, "total"), "Structural query lost records"); return rows; }
                    int next = I(page, "next_offset"); Require(next > offset, "Structural query made no progress"); offset = next;
                }
            }
            JsonArray Sort(IEnumerable<JsonNode> rows) => new(rows.OrderBy(row => row.ToJsonString(), StringComparer.Ordinal).Select(row => row.DeepClone()).ToArray());
            string CellKey(JsonNode row) => $"{I(row, "cell.0"):D4},{I(row, "cell.1"):D4}";
            JsonArray CanonicalObjects(string? candidate = null, string? applicationContext = null) => Sort(A(Query(Obj("kind", "objects"), candidate, applicationContext)).Select(row => (JsonNode)Obj(
                "section", Required(row, "section"), "type_id", Required(row, "type_id"), "cell", Required(row, "cell"), "fields", Required(row, "fields"),
                "included", Required(row, "included"), "writable", Required(row, "writable"), "source", Required(row, "source"))));
            JsonNode Settings(string? candidate = null, string? applicationContext = null) => A(Query(Obj("kind", "map_settings"), candidate, applicationContext)).Single().DeepClone();
            JsonArray Terrain()
            {
                var context = Tool("editor_get_context", Obj("scope", Obj("kind", "whole_map")));
                var rows = new JsonArray();
                for (int offset = 0; ;)
                {
                    var page = Tool("map_inspect", Obj("context_ref", S(context, "context_ref"), "offset", offset));
                    foreach (var item in A(page, "items").Where(item => Get(item, "terrain") != null))
                        rows.Add(Obj("cell", Required(item, "cell"), "terrain", Required(item, "terrain"), "overlay", Required(item, "overlay")));
                    if (Get(page, "next_offset") == null) break;
                    int next = I(page, "next_offset"); Require(next == offset + 100, "Whole-map inspection skipped records"); offset = next;
                }
                Require(rows.Count == I(context, "scope.count") && A(rows).Select(CellKey).Distinct().Count() == rows.Count, "Whole-map inspection omitted or duplicated terrain cells");
                return Sort(A(rows));
            }
            JsonNode Snapshot() => Obj("settings", Settings(), "objects", CanonicalObjects(), "terrain", Terrain());
            JsonNode Source(JsonNode state) => Obj("name", Required(state, "map.name"), "target", Required(state, "document.target"),
                "map_target", Required(state, "map.target"), "theater", Required(state, "map.theater"), "resources", Required(state, "map.resource_revision"));
            void History(string direction)
            {
                var context = Context();
                Tool("history_step", Obj("context_ref", S(context, "context_ref"), "direction", direction, "expected_token", S(context, direction + "_token")));
                Ready();
            }
            bool SamePath(string left, string right)
            {
                string Normalize(string path)
                {
                    if (path.StartsWith("\\\\?\\UNC\\", StringComparison.OrdinalIgnoreCase)) path = "\\\\" + path[8..];
                    else if (path.StartsWith("\\\\?\\", StringComparison.Ordinal)) path = path[4..];
                    return Path.GetFullPath(path).TrimEnd('\\', '/');
                }
                return string.Equals(Normalize(left), Normalize(right), StringComparison.OrdinalIgnoreCase);
            }

            var sessions = Tool("editor_list_sessions", new JsonObject());
            Check("one_isolated_editor", A(sessions, "sessions").Count() == 1, "Expected exactly one editor in isolated LOCALAPPDATA");
            report["initial_state"] = Ready().DeepClone();
            string instance = S(report, "initial_state.instance_id");
            var created = Tool("document_edit", Obj("context_id", S(report, "initial_state.application_context_id"), "request_id", "structure-new", "mode", "apply", "dirty_policy", "discard",
                "operation", Obj("op", "new_blank", "directory", game, "options", Obj("title", "Structural pagination verification", "theater", "TEMPERATE", "width", 20, "height", 20, "level", 0, "players", 2))));
            Await("edit_status", S(created, "plan_id"), "applied");
            Ready();
            for (int first = 0; first < Waypoints; first += 40)
            {
                var operations = new JsonArray();
                for (int index = first; index < Math.Min(first + 40, Waypoints); index++)
                    operations.Add(Obj("op", "waypoint", "index", FirstWaypoint + index, "cell", new JsonArray(20, 20)));
                var placementContext = Tool("editor_get_context", Obj("scope", Obj("rectangle", new JsonArray(new JsonArray(20, 20), new JsonArray(20, 20)))));
                Require(I(placementContext, "scope.count") == 1, "Waypoint fixture requires exactly its placement cell");
                var result = Tool("objects_edit", Obj("context_id", S(placementContext, "context_ref"), "request_id", "structure-waypoints-" + first,
                    "mode", "apply", "protection_policy", "allow_mission", "operations", operations));
                Require(B(result, "applied"), "Waypoint batch was not applied");
                Ready();
            }
            var waypoints = Objects();
            Write(Path.Combine(output, "waypoints.json"), waypoints);
            Check("fixture_contains_more_than_128_impacts", waypoints.Count >= Waypoints, "Expected all 160 placed waypoints in the live map");
            string mapPath = Path.Combine(output, "live.map");
            Save(mapPath, "structure-baseline-save", false);
            byte[] beforeBytes = File.ReadAllBytes(mapPath);
            File.WriteAllBytes(Path.Combine(output, "before-live.map"), beforeBytes);
            var baseline = Ready();
            var baselineObjects = Objects();
            report["baseline_document"] = Required(baseline, "document").DeepClone();
            report["baseline_sha256"] = Hash(beforeBytes);
            Require(!B(baseline, "document.dirty"), "Baseline byte observation must leave a clean saved map");
            void Unchanged()
            {
                var current = Ready();
                Require(S(current, "instance_id") == instance, "Connected editor instance changed");
                Require(Eq(current["document"], baseline["document"]), "Structural preview/report changed live document identity, revision, dirty state, target or history");
                Require(File.ReadAllBytes(mapPath).SequenceEqual(beforeBytes), "Structural preview/report wrote the saved live map");
            }

            var acceptedStructure = Tool("map_structure_edit", Obj("context_id", S(State(), "application_context_id"), "request_id", "structure-preview-clip", "mode", "preview", "protection_policy", "allow_mission",
                "operation", Obj("op", "resize", "width", 20, "height", 20, "offset", new JsonArray(20, 20), "local", new JsonArray(2, 2, 16, 12), "fill_level", 0, "delete_outside", false)));
            string plan = S(acceptedStructure, "plan_id");
            var blocked = Await("edit_status", plan, "blocked");
            report["blocked"] = blocked.DeepClone();
            Check("clipping_is_blocked_without_live_commit", !B(blocked, "applied") && I(blocked, "structure.affected_total") >= Waypoints && B(blocked, "structure.affected_truncated") && A(blocked, "structure.affected").Count() <= 128,
                "Clipping did not produce a blocked candidate with a truncated summary and >128 real impacts");
            Unchanged();

            var reportArgs = Required(blocked, "structure.affected_report.arguments").DeepClone().AsObject();
            Require(S(reportArgs, "plan_id") == plan && I(reportArgs, "generation") == 1 && I(reportArgs, "offset") == 0, "Summary does not provide the exact report continuation arguments");
            (JsonArray Items, string Hash, int Pages) FullReport(string name, string expectedStatus, int limit)
            {
                var query = reportArgs.DeepClone().AsObject();
                query["offset"] = 0;
                query["limit"] = limit;
                long offset = 0, total = -1;
                string? digest = null;
                int count = -1, pages = 0;
                using var collected = new MemoryStream();
                while (true)
                {
                    var response = Tool("map_structure_report", query.DeepClone().AsObject());
                    Require(S(response, "candidate_status") == expectedStatus && S(response, "source") == "retained_structure_affected" && S(response, "encoding") == "json_array_utf8_chunks", "Wrong retained report source or status");
                    Require(I(response, "generation") == 1 && S(response, "plan_id") == plan && S(response, "effect") == "read_only", "Report changed plan identity or effect");
                    Require(I(response, "max_response_utf8_bytes") == 16384 && Encoding.UTF8.GetByteCount(response.ToJsonString(Compact)) <= 16384, "Report exceeded the serialized UTF8 response budget");
                    var page = Required(response, "page");
                    Require(S(page, "offset_units") == "utf8_bytes" && Required(page, "offset").GetValue<long>() == offset, "Report offset is not the expected UTF8 byte position");
                    byte[] bytes = Encoding.UTF8.GetBytes(S(page, "text"));
                    Require(bytes.Length == I(page, "utf8_bytes") && bytes.Length <= limit, "Report text byte length differs");
                    digest ??= S(response, "report_sha256");
                    if (total < 0) { total = Required(page, "total_utf8_bytes").GetValue<long>(); count = I(response, "affected_total"); }
                    Require(digest == S(response, "report_sha256") && total == Required(page, "total_utf8_bytes").GetValue<long>() && count == I(response, "affected_total"), "Immutable report metadata changed between pages");
                    collected.Write(bytes);
                    pages++;
                    offset += bytes.Length;
                    if (Get(page, "next_offset") == null) { Require(offset == total, "Report stopped before its declared byte length"); break; }
                    Require(bytes.Length > 0 && Required(page, "next_offset").GetValue<long>() == offset, "Report pagination skipped bytes or made no progress");
                    query["offset"] = offset;
                    Require(pages <= 10000, "Report pagination did not terminate");
                }
                byte[] all = collected.ToArray();
                Require(Hash(all) == digest && digest == S(blocked, "structure.affected_report.sha256"), "Full affected report SHA256 differs from its immutable summary");
                var items = JsonNode.Parse(all)?.AsArray() ?? throw new InvalidDataException("Affected report is not a JSON array");
                Require(items.Count == count && count == I(blocked, "structure.affected_total"), "Full affected report dropped entries");
                File.WriteAllBytes(Path.Combine(output, name + ".json"), all);
                return (items, digest!, pages);
            }
            var complete = FullReport("affected-before-discard", "blocked", 127);
            var sources = complete.Items.Select(item => S(item, "source")).ToHashSet(StringComparer.Ordinal);
            var expected = Enumerable.Range(FirstWaypoint, Waypoints).Select(index => "Waypoints/" + index).ToArray();
            Check("every_placed_waypoint_is_in_the_full_report", complete.Pages > 1 && expected.All(sources.Contains), "Full report omitted one or more known affected waypoints");
            foreach (var item in complete.Items.Where(item => expected.Contains(S(item, "source"), StringComparer.Ordinal)))
                Require(Eq(item!["cell"], new JsonArray(20, 20)) && B(item, "blocking"), "Affected waypoint cells or blocking semantics differ");
            report["full_report"] = Obj("sha256", complete.Hash, "items", complete.Items.Count, "pages", complete.Pages, "limit", 127);
            Unchanged();

            foreach (var bad in new[] { Obj("generation", 2), Obj("limit", 8193), Obj("limit", 3), Obj("offset", ulong.MaxValue) })
            {
                var invalid = reportArgs.DeepClone().AsObject();
                foreach (var field in bad) invalid[field.Key] = field.Value?.DeepClone();
                var failure = Tool("map_structure_report", invalid, true);
                Require(S(failure, "error.code") is not ("editor_busy" or "editor_unavailable" or "choose_instance"), "Invalid report request failed for an unrelated transport/editor reason");
                Unchanged();
            }
            Check("invalid_generation_limits_and_offset_reject_without_changes", true, "Invalid argument checks failed");
            var refusedApply = Tool("edit_apply", Obj("plan_id", plan, "generation", 1, "request_id", "structure-blocked-apply"), true);
            Require(S(refusedApply, "error.code") != "editor_busy", "Blocked apply was not tested at an idle editor");
            Unchanged();

            foreign = new BridgeClient(bridge, clientId + "-foreign", "foreign", output, calls, journal);
            Require(A(foreign.Tool("editor_list_sessions", new JsonObject()), "sessions").Count() == 1 && S(foreign.Tool("editor_get_state", new JsonObject()), "instance_id") == instance, "Foreign bridge did not connect to the same isolated editor");
            var isolated = foreign.Tool("map_structure_report", reportArgs.DeepClone().AsObject(), true);
            Check("foreign_client_cannot_read_retained_report", S(isolated, "error.code") == "structure_report_rejected", "Foreign client refusal did not come from report ownership validation");
            Unchanged();

            Tool("edit_discard", Obj("plan_id", plan, "generation", 1, "request_id", "structure-discard"));
            Require(S(Tool("edit_status", Obj("plan_id", plan)), "status") == "discarded", "Candidate did not discard");
            var discarded = FullReport("affected-after-discard", "discarded", 4096);
            Check("discard_preserves_complete_report", complete.Hash == discarded.Hash && Eq(complete.Items, discarded.Items), "Discard lost or changed the immutable impact report");
            Check("live_waypoints_and_history_preserved", Eq(Objects(), baselineObjects), "Preview/discard changed live waypoint records");
            Unchanged();
            // Save the same clean target solely to observe exact current document bytes again.
            Save(mapPath, "structure-final-byte-observation", true);
            byte[] afterBytes = File.ReadAllBytes(mapPath);
            File.WriteAllBytes(Path.Combine(output, "after-live.map"), afterBytes);
            Check("live_bytes_unchanged", beforeBytes.SequenceEqual(afterBytes), "Current live bytes changed during blocked structural planning/report/discard");
            Check("live_document_dirty_revision_target_undo_redo_unchanged", Eq(Ready()["document"], baseline["document"]), "Byte observation or structure workflow changed live history/dirty state");

            // Successful structure work starts only after all blocked/discard invariants
            // above have been checked. The saved map is now an independently observable source.
            void SuccessfulStructure(string name, int width, int height, JsonArray offset, JsonArray localBounds, int fillLevel, bool migrate)
            {
                var before = Snapshot();
                var beforeState = Ready();
                var beforeSource = Source(beforeState);
                void SceneLabel(JsonNode state, string stage) => Check(name + "_" + stage + "_scene_label",
                    S(state, "map.source_name") == S(beforeState, "map.source_name") || SamePath(S(state, "map.source_name"), S(state, "map.target")),
                    "Scene rebuild adopted an unrelated source label at " + stage);
                string beforeId = S(beforeState, "document.document_id");
                byte[] savedBefore = File.ReadAllBytes(mapPath);
                string applicationContext = S(beforeState, "application_context_id");
                var accepted = Tool("map_structure_edit", Obj("context_id", applicationContext, "request_id", name + "-preview", "mode", "preview",
                    "protection_policy", migrate ? "allow_mission" : "preserve_mission",
                    "operation", Obj("op", "resize", "width", width, "height", height, "offset", offset, "local", localBounds, "fill_level", fillLevel, "delete_outside", false)));
                string candidateId = S(accepted, "plan_id");
                var prepared = Await("edit_status", candidateId, "ready");
                var candidateSettings = Settings(candidateId, applicationContext);
                var candidateObjects = CanonicalObjects(candidateId, applicationContext);
                var expectedSettings = Required(before, "settings").DeepClone();
                expectedSettings["size"] = new JsonArray(width, height);
                expectedSettings["local"] = localBounds.DeepClone();
                Check(name + "_exact_prepared_settings", Eq(candidateSettings, expectedSettings) && Eq(prepared["structure"]?["size"], new JsonArray(width, height))
                    && Eq(prepared["structure"]?["local"], localBounds) && I(prepared, "structure.fill_level") == fillLevel,
                    "Prepared dimensions/LocalSize differ from the requested legal structure");
                var expectedObjects = Required(before, "objects").DeepClone().AsArray();
                if (migrate)
                {
                    // For the explicit 20 -> 24 fixture and projected offset [1,1],
                    // the independently expected logical translation is [+2,+4].
                    Require(A(expectedObjects).All(row => S(row, "section") == "Waypoints"), "Successful migration fixture contains unexpected non-waypoint records");
                    foreach (var row in A(expectedObjects))
                    {
                        int x = I(row, "cell.0") + 2, y = I(row, "cell.1") + 4;
                        row["cell"] = new JsonArray(x, y);
                        row["fields"]![0] = (y * 1000 + x).ToString(System.Globalization.CultureInfo.InvariantCulture);
                    }
                    expectedObjects = Sort(A(expectedObjects));
                    Check(name + "_migration_summary", I(prepared, "structure.records_moved") == expectedObjects.Count
                        && I(prepared, "structure.terrain_removed") == 0 && I(prepared, "structure.overlays_removed") == 0 && I(prepared, "structure.terrain_added") > 0,
                        "Successful expansion clipped content or omitted migration/addition evidence");
                }
                else
                    Check(name + "_no_geometry_migration", I(prepared, "structure.records_moved") == 0 && I(prepared, "structure.references_moved") == 0
                        && I(prepared, "structure.terrain_added") == 0 && I(prepared, "structure.terrain_removed") == 0 && I(prepared, "structure.overlays_removed") == 0,
                        "LocalSize-only candidate performed geometry migration");
                Check(name + "_exact_prepared_objects", Eq(candidateObjects, expectedObjects), "Prepared object positions/encoded waypoint coordinates differ from independent expectations");
                Check(name + "_unblocked_without_deletion", !B(prepared, "applied") && S(prepared, "undo_policy") == "one_history_step"
                    && I(prepared, "structure.affected_total") == 0 && !B(prepared, "structure.delete_outside"), "Successful fixture is blocked or requires deleting content");
                Check(name + "_preview_preserves_live", Eq(Ready()["document"], beforeState["document"]) && Eq(Source(Ready()), beforeSource)
                    && Eq(Snapshot(), before) && File.ReadAllBytes(mapPath).SequenceEqual(savedBefore), "Structural preview changed live data, history, source or saved bytes");

                var applyInput = Obj("plan_id", candidateId, "generation", 1, "request_id", name + "-apply");
                Tool("edit_apply", applyInput.DeepClone().AsObject());
                var applied = Await("edit_status", candidateId, "applied");
                var appliedState = Ready();
                SceneLabel(appliedState, "apply");
                var after = Snapshot();
                Check(name + "_exact_apply", B(applied, "applied") && S(applied, "undo_policy") == "one_history_step"
                    && Eq(after["settings"], candidateSettings) && Eq(after["objects"], candidateObjects)
                    && S(appliedState, "document.document_id") == beforeId && B(appliedState, "document.dirty")
                    && Eq(Source(appliedState), beforeSource) && File.ReadAllBytes(mapPath).SequenceEqual(savedBefore),
                    "Apply diverged from the exact prepared candidate, source identity or saved bytes");
                var retry = Tool("edit_apply", applyInput);
                Check(name + "_exact_apply_retry", S(retry, "status") == "applied"
                    && S(applied, "structure.transaction_ref") == S(retry, "structure.transaction_ref")
                    && Eq(Ready()["document"], appliedState["document"]), "Structural apply retry committed another history step");
                var oldTerrain = A(before, "terrain").ToDictionary(CellKey);
                var newTerrain = A(after, "terrain").ToDictionary(CellKey);
                if (migrate)
                {
                    var translated = oldTerrain.Values.ToDictionary(row => $"{I(row, "cell.0") + 2:D4},{I(row, "cell.1") + 4:D4}");
                    Check(name + "_every_old_cell_migrated_exactly", translated.All(pair => newTerrain.TryGetValue(pair.Key, out var row)
                        && Eq(row["terrain"], pair.Value["terrain"]) && Eq(row["overlay"], pair.Value["overlay"])),
                        "Expansion lost or changed a translated terrain/overlay cell");
                    var added = newTerrain.Where(pair => !translated.ContainsKey(pair.Key)).Select(pair => pair.Value).ToArray();
                    Check(name + "_new_cells_use_requested_fill", newTerrain.Count > oldTerrain.Count && added.Length == I(prepared, "structure.terrain_added")
                        && added.All(row => I(row, "terrain.tile") == 0 && I(row, "terrain.sub") == 0 && I(row, "terrain.level") == fillLevel
                            && I(row, "terrain.ice") == 0 && Eq(row["overlay"], new JsonArray(255, 0))),
                        "New terrain cells do not use the requested fill or expansion count");
                    var movedWaypoints = A(after, "objects").Where(row => S(row, "type_id").StartsWith("WP ", StringComparison.Ordinal)
                        && int.TryParse(S(row, "type_id")[3..], out int index) && index >= FirstWaypoint && index < FirstWaypoint + Waypoints).ToArray();
                    Check(name + "_all_160_waypoints_migrated", movedWaypoints.Length == Waypoints
                        && movedWaypoints.All(row => Eq(row["cell"], new JsonArray(22, 24)) && S(row, "fields.0") == "24022"),
                        "One or more known mission waypoints failed to migrate to [22,24]");
                }
                else Check(name + "_terrain_and_objects_unchanged", Eq(before["terrain"], after["terrain"]) && Eq(before["objects"], after["objects"]), "LocalSize-only apply changed map cells or objects");
                Write(Path.Combine(output, name + "-before.json"), before);
                Write(Path.Combine(output, name + "-candidate.json"), Obj("status", prepared, "settings", candidateSettings, "objects", candidateObjects));
                Write(Path.Combine(output, name + "-after.json"), after);

                History("undo");
                var undone = Snapshot();
                var undoneState = Ready();
                var undoChecks = Obj("settings", Eq(undone["settings"], before["settings"]), "objects", Eq(undone["objects"], before["objects"]),
                    "terrain", Eq(undone["terrain"], before["terrain"]), "document_id", S(undoneState, "document.document_id") == beforeId,
                    "source", Eq(Source(undoneState), beforeSource), "undo_token", Eq(Field(undoneState, "document.undo_token"), Field(beforeState, "document.undo_token")),
                    "dirty", B(undoneState, "document.dirty") == B(beforeState, "document.dirty"));
                Write(Path.Combine(output, name + "-undo-diagnostic.json"), Obj("checks", undoChecks, "source_before", beforeSource,
                    "source_after_undo", Source(undoneState), "scene_label_before", Required(beforeState, "map.source_name"), "scene_label_after_undo", Required(undoneState, "map.source_name"),
                    "before_document", Required(beforeState, "document"), "undo_document", Required(undoneState, "document")));
                SceneLabel(undoneState, "undo");
                Check(name + "_one_undo_restores_exact_data", undoChecks.All(pair => pair.Value!.GetValue<bool>()), "One undo failed to restore data, prior transaction, dirty state or source");
                History("redo");
                SceneLabel(Ready(), "redo");
                Check(name + "_one_redo_restores_exact_data", Eq(Snapshot(), after) && S(Ready(), "document.document_id") == beforeId
                    && Eq(Source(Ready()), beforeSource) && S(Ready(), "document.undo_token") == S(appliedState, "document.undo_token"),
                    "One redo failed to restore the exact applied data/history/source");

                Save(mapPath, name + "-save", true);
                string savedHash = HashFile(mapPath);
                var savedState = Ready();
                SceneLabel(savedState, "save");
                Check(name + "_save_is_clean", !B(savedState, "document.dirty") && Eq(Snapshot(), after)
                    && Eq(Source(savedState), beforeSource), "Save changed successful structural data or source identity");
                File.Copy(mapPath, Path.Combine(output, name + "-saved.map"));
                var open = Tool("document_edit", Obj("context_id", S(savedState, "application_context_id"), "request_id", name + "-reopen", "mode", "apply", "dirty_policy", "discard",
                    "operation", Obj("op", "open", "directory", game, "path", mapPath, "source", "disk")));
                var published = Await("edit_status", S(open, "plan_id"), "applied");
                var reopenedState = Ready();
                SceneLabel(reopenedState, "reopen");
                var reopened = Snapshot();
                Check(name + "_save_reopen_exact_data", S(published, "status") == "applied" && S(reopenedState, "document.document_id") != S(savedState, "document.document_id")
                    && !B(reopenedState, "document.dirty") && Eq(reopened, after) && HashFile(mapPath) == savedHash,
                    "Saved map did not reopen as a new clean document with exact geometry, terrain, overlays and waypoint fields");
                Check(name + "_reopen_keeps_disk_source", SamePath(S(reopenedState, "map.source_name"), mapPath)
                    && SamePath(S(reopenedState, "document.target"), mapPath) && SamePath(S(reopenedState, "map.target"), mapPath)
                    && S(reopenedState, "map.resource_revision") == S(savedState, "map.resource_revision")
                    && S(reopenedState, "map.theater") == S(savedState, "map.theater"), "Reopen changed the intended disk source, target or resource catalog");
                Write(Path.Combine(output, name + "-reopened.json"), reopened);
                report[name] = Obj("plan_id", candidateId, "transaction_ref", Required(applied, "structure.transaction_ref"), "saved_sha256", savedHash,
                    "source_before", beforeSource, "source_reopened", Source(reopenedState), "reopened_document", Required(reopenedState, "document"));
            }
            SuccessfulStructure("successful-resize", 24, 24, new JsonArray(1, 1), new JsonArray(2, 2, 20, 16), 2, true);
            SuccessfulStructure("legal-local-size", 24, 24, new JsonArray(0, 0), new JsonArray(3, 3, 18, 14), 2, false);
            Check("same_single_editor_at_completion", A(Tool("editor_list_sessions", new JsonObject()), "sessions").Count() == 1, "Isolated editor session count changed");
            report["after_sha256"] = Hash(afterBytes);
            report["final_document"] = Required(Ready(), "document").DeepClone();
            checks["complete"] = true;
        }
        catch (Exception error)
        {
            checks["complete"] = false;
            report["failure"] = Obj("type", error.GetType().Name, "message", error.Message, "stack", error.StackTrace);
            Console.Error.WriteLine(error);
        }
        finally
        {
            foreign?.Dispose();
            main?.Dispose();
            Write(Path.Combine(output, "calls.json"), Obj("checks", checks, "calls", calls, "sources", ToolSources(Self())));
        }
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
                Rpc("initialize", Obj("protocolVersion", "2025-11-25", "capabilities", new JsonObject(), "clientInfo", Obj("name", "map-structure-acceptance", "version", "1")));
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
