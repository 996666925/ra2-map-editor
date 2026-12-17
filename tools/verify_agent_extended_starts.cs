#!/usr/bin/env dotnet
#:property TargetFramework=net10.0
#:property PublishAot=false
#:include lib/Verification.cs
using System.Diagnostics;
using System.Text.Json.Nodes;
using static V;

return Guard(() => ExtendedStartsAcceptance.Run(args));

// Uses one disposable editor through the official bridge; does not launch an editor.
static class ExtendedStartsAcceptance
{
    static readonly string[] GraphSections = ["Triggers", "Tags", "Events", "Actions"];

    public static int Run(string[] args)
    {
        var cli = new Cli(args, "Verify 120 player starts and shared startup-owner graphs. The connected editor's map will be replaced.",
            "game-dir", "bridge output client-id");
        if (cli.Help) return 0;
        string output = cli.Path("output", "target/agent-smoke-extended-starts");
        string bridge = cli.Path("bridge", "target/debug/ra2-map-mcp.exe");
        string game = cli.Path("game-dir");
        Require(File.Exists(bridge) && Directory.Exists(game), "Provide an existing bridge and game directory");
        NewDirectory(output);
        var checks = new JsonObject();
        var calls = new JsonArray();
        var report = Obj("sources", ToolSources(Self()), "bridge_sha256", HashFile(bridge), "game_directory", game);
        using var process = Start(bridge, ["--client-id", cli.Text("client-id", "extended-starts-" + Guid.NewGuid().ToString("N"))]);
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
        JsonNode Context() => Tool("editor_get_context", Obj("scope", Obj("kind", "document")));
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
        JsonArray Query(JsonObject query, JsonObject? candidate = null)
        {
            var context = Context();
            var items = new JsonArray();
            for (int offset = 0; ;)
            {
                var arguments = Obj("context_id", S(context, "context_ref"), "query", query, "offset", offset, "limit", 100);
                if (candidate != null) arguments["candidate"] = candidate.DeepClone();
                var page = Tool("editor_query", arguments);
                foreach (var item in A(page, "items")) items.Add(item.DeepClone());
                if (Get(page, "next_offset") == null)
                {
                    Require(items.Count == I(page, "total"), "Pagination omitted records");
                    return items;
                }
                int next = I(page, "next_offset");
                Require(next > offset, "Pagination made no progress");
                offset = next;
            }
        }
        JsonArray Ini(string section, JsonObject? candidate = null) => Arr(A(Query(Obj("kind", "ini_fields", "section", section), candidate))
            .Select(row => (JsonNode)Obj("key", Required(row, "key"), "value", Required(row, "value")))
            .OrderBy(row => S(row, "key"), StringComparer.Ordinal));
        JsonObject Graph(JsonObject? candidate = null)
        {
            var graph = new JsonObject();
            foreach (string section in GraphSections) graph[section] = Ini(section, candidate);
            return graph;
        }
        JsonArray Objects() => Query(Obj("kind", "objects"));
        JsonNode Snapshot() => Obj("objects", Arr(A(Objects()).Select(row => (JsonNode)Obj("section", row["section"], "type_id", row["type_id"], "cell", row["cell"], "fields", row["fields"]))
            .OrderBy(row => row.ToJsonString(), StringComparer.Ordinal)), "graph", Graph(), "basic", Ini("Basic"));
        JsonObject EditArgs(string request, JsonArray operations, string mode = "preview") => Obj("context_id", S(Tool("editor_get_context", Obj("scope", Obj("kind", "whole_map"))), "context_ref"),
            "request_id", request, "mode", mode, "scope_policy", "expand", "protection_policy", "allow_mission", "operations", operations);
        JsonNode History(string direction)
        {
            var context = Context();
            var result = Tool("history_step", Obj("context_ref", S(context, "context_ref"), "direction", direction, "expected_token", S(context, direction + "_token")));
            Ready();
            return result;
        }
        JsonNode Apply(JsonNode preview, string request)
        {
            var arguments = Obj("plan_id", S(preview, "plan_id"), "generation", 1, "request_id", request);
            var applied = Tool("edit_apply", arguments.DeepClone().AsObject());
            var after = Ready();
            var retried = Tool("edit_apply", arguments);
            Check(request + "_exact_retry", Eq(Receipt(applied), Receipt(retried)) && Eq(State()["document"], after["document"]), "Apply retry changed its receipt or document");
            return applied;
        }
        JsonNode Property(string objectId, JsonObject? candidate = null) => A(Query(Obj("kind", "object_properties", "object_id", objectId), candidate))
            .Single(field => S(field, "key") == "startup_owner");
        JsonArray TechObjects() => Arr(A(Objects()).Where(row => S(row, "section") is "Units" or "Structures"));
        void Owners(int? slot, JsonObject? candidate = null)
        {
            foreach (var row in A(TechObjects()))
            {
                var field = Property(S(row, "object_id"), candidate);
                Require(slot == null ? Field(field, "value") == null : I(field, "value") == slot, "Startup owner readback differs");
                Require(B(field, "writable"), "Generated startup-owner graph is not editable");
            }
        }
        JsonArray OwnerPatch(int? slot) => Arr(A(TechObjects()).Select(row => (JsonNode)Obj("op", "patch", "object_id", S(row, "object_id"),
            "properties", Obj("startup_owner", slot == null ? Obj("op", "clear") : Obj("op", "set", "slot", slot)))));
        void RejectSlot(int slot, string request)
        {
            var before = State();
            var snapshot = Snapshot();
            var tech = A(TechObjects()).ToArray();
            var operations = new JsonArray(Obj("op", "patch", "object_id", S(tech[0], "object_id"), "properties", Obj("health", 128)),
                Obj("op", "patch", "object_id", S(tech[1], "object_id"), "properties", Obj("startup_owner", Obj("op", "set", "slot", slot))));
            Tool("objects_edit", EditArgs(request, operations, "apply"), true);
            Check(request, Eq(State()["document"], before["document"]) && Eq(Snapshot(), snapshot), "Rejected owner batch partially changed objects or its graph");
        }
        void SaveReopen(string stem)
        {
            string path = Path.Combine(output, stem + ".map");
            var snapshot = Snapshot();
            var prepared = Tool("file_prepare", Obj("context_id", S(Context(), "context_ref"), "request_id", stem + "-save",
                "operation", Obj("op", "save_map", "path", path, "overwrite", "deny")));
            Await("editor_job", "reference", S(prepared, "file_plan_id"), "ready");
            Tool("file_apply", Obj("file_plan_id", S(prepared, "file_plan_id"), "generation", 1, "request_id", stem + "-save-apply"));
            Await("editor_job", "reference", stem + "-save-apply", "complete");
            string digest = HashFile(path);
            var reopened = Tool("document_edit", Obj("context_id", S(State(), "application_context_id"), "request_id", stem + "-reopen", "mode", "apply",
                "operation", Obj("op", "open", "directory", game, "path", path)));
            Await("edit_status", "plan_id", S(reopened, "plan_id"), "applied");
            Check(stem + "_save_reopen", !B(Ready(), "document.dirty") && digest == HashFile(path) && Eq(Snapshot(), snapshot), "Save/reopen changed objects, starting points or graph");
            report[stem + "_map"] = Obj("path", path, "sha256", digest);
        }
        try
        {
            report["server"] = Rpc("initialize", Obj("protocolVersion", "2025-11-25", "capabilities", new JsonObject(), "clientInfo", Obj("name", "extended-starts-acceptance", "version", "1")));
            Send(Obj("method", "notifications/initialized"));
            Check("isolated_editor", A(Tool("editor_list_sessions", new JsonObject()), "sessions").Count() == 1, "Use one disposable editor session");
            var created = Tool("document_edit", Obj("context_id", S(State(), "application_context_id"), "request_id", "starts-new", "mode", "apply", "dirty_policy", "discard",
                "operation", Obj("op", "new_blank", "directory", game, "options", Obj("title", "Extended starts verification", "theater", "TEMPERATE", "width", 100, "height", 100, "level", 0, "players", 2))));
            Await("edit_status", "plan_id", S(created, "plan_id"), "applied");
            Ready();
            var place = new JsonArray();
            var types = new JsonObject();
            foreach (string section in new[] { "Units", "Structures" })
            {
                string preferred = section == "Units" ? "MTNK" : "GAPOWR";
                var type = A(Query(Obj("kind", "object_types", "section", section))).Where(t => B(t, "renderable"))
                    .OrderBy(t => S(t, "type_id") == preferred ? 0 : 1).ThenBy(t => A(t, "footprint_offsets").Count()).FirstOrDefault();
                Require(type != null, "Coverage unavailable: no real renderable " + section + " type");
                types[section] = type!.DeepClone();
                place.Add(Obj("op", "place", "section", section, "type_id", S(type, "type_id"), "cell", section == "Units" ? new JsonArray(64, 64) : new JsonArray(80, 80)));
            }
            report["selected_types"] = types;
            Tool("objects_edit", EditArgs("starts-place", place, "apply"));
            Ready();
            Check("two_real_objects", TechObjects().Count == 2, "Expected one real unit and one real building");
            Owners(null);
            RejectSlot(119, "unconfigured_slot119_refused_atomically");

            var beforePlayers = Snapshot();
            var beforeState = State();
            var playersArgs = EditArgs("starts-players-preview", new JsonArray(Obj("op", "players", "count", 120)));
            var players = Tool("map_settings_edit", playersArgs.DeepClone().AsObject());
            Check("players_preview_does_not_write", Eq(State()["document"], beforeState["document"]), "Player preview changed live document");
            Check("players_preview_exact_retry", Eq(Receipt(Tool("map_settings_edit", playersArgs)), Receipt(players)), "Players preview retry differs");
            Apply(players, "starts-players-apply");
            var basic = Query(Obj("kind", "ini_fields", "section", "Basic"));
            Check("players120_configured", A(basic).Any(row => S(row, "key") == "MaxPlayers" && S(row, "value") == "120")
                && A(Query(Obj("kind", "objects", "section", "Waypoints"))).Count(row => S(row, "type_id").StartsWith("WP ", StringComparison.Ordinal)
                    && int.TryParse(S(row, "type_id")[3..], out int index) && index >= 0 && index < 120) == 120,
                "120 starts were not configured");
            var afterPlayers = Snapshot();
            History("undo");
            Check("players_undo", Eq(Snapshot(), beforePlayers), "Players undo did not restore the original starts");
            History("redo");
            Check("players_redo", Eq(Snapshot(), afterPlayers), "Players redo differs");
            RejectSlot(120, "slot120_refused_atomically");

            var beforeOwners = Snapshot();
            var originalGraph = Graph();
            beforeState = State();
            var ownerArgs = EditArgs("starts-owner-preview", OwnerPatch(119));
            var owners = Tool("objects_edit", ownerArgs.DeepClone().AsObject());
            var candidate = Obj("plan_id", S(owners, "plan_id"), "generation", 1);
            Owners(119, candidate);
            var candidateGraph = Graph(candidate);
            var managedAction = A(candidateGraph, "Actions").Single(row => S(row, "key").StartsWith("EDSTART", StringComparison.Ordinal));
            string graphId = S(managedAction, "key");
            Check("candidate_action4594", S(managedAction, "value") == "1,14,0,4594,0,0,0,0,A", "Slot119 action parameter differs");
            foreach (string section in GraphSections)
                Check("candidate_shared_" + section, A(candidateGraph, section).Count(row => S(row, "key").StartsWith("EDSTART", StringComparison.Ordinal)) == 1
                    && A(candidateGraph, section).Any(row => S(row, "key") == graphId), "Objects did not share one complete generated graph");
            Check("owner_preview_does_not_write", Eq(State()["document"], beforeState["document"]) && Eq(Snapshot(), beforeOwners), "Owner preview wrote live graph");
            Check("owner_preview_exact_retry", Eq(Receipt(Tool("objects_edit", ownerArgs)), Receipt(owners)), "Owner preview retry differs");
            Apply(owners, "starts-owner-apply");
            Owners(119);
            Check("owner_apply_graph", Eq(Graph(), candidateGraph), "Applied graph differs from preview");
            History("undo");
            Owners(null);
            Check("owner_undo", Eq(Snapshot(), beforeOwners), "Owner undo left objects or generated graph changed");
            var reapplied = Tool("objects_edit", EditArgs("starts-owner-second-preview", OwnerPatch(119)));
            Apply(reapplied, "starts-owner-second-apply");
            Owners(119);
            SaveReopen("starts119");
            Owners(119);

            var tech = A(TechObjects()).ToArray();
            var firstClear = Tool("objects_edit", EditArgs("starts-clear-first-preview", new JsonArray(Obj("op", "patch", "object_id", S(tech[0], "object_id"), "properties", Obj("startup_owner", Obj("op", "clear"))))));
            Apply(firstClear, "starts-clear-first-apply");
            Check("shared_graph_retained", Field(Property(S(tech[0], "object_id")), "value") == null && I(Property(S(tech[1], "object_id")), "value") == 119
                && A(Graph(), "Actions").Any(row => S(row, "value") == "1,14,0,4594,0,0,0,0,A"), "Clearing one object removed a still referenced graph");
            var lastClear = Tool("objects_edit", EditArgs("starts-clear-last-preview", OwnerPatch(null)));
            Apply(lastClear, "starts-clear-last-apply");
            Owners(null);
            Check("unused_graph_collected", Eq(Graph(), originalGraph), "Clearing the final owner left generated trigger/tag/event/action entries");
            SaveReopen("starts-cleared");
            Owners(null);
            Check("cleared_graph_stays_collected", Eq(Graph(), originalGraph), "Save/reopen restored a cleared generated graph");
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
