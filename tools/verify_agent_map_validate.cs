#!/usr/bin/env dotnet
#:property TargetFramework=net10.0
#:property PublishAot=false
#:include lib/Verification.cs
using System.Diagnostics;
using System.Text;
using System.Text.Json;
using System.Text.Json.Nodes;
using static V;

return Guard(() => ValidateAcceptance.Run(args));

// The runner owns the disposable editor; this client owns only its bridge processes.
static class ValidateAcceptance
{
    static readonly JsonSerializerOptions Compact = new() { Encoder = System.Text.Encodings.Web.JavaScriptEncoder.UnsafeRelaxedJsonEscaping };
    static JsonObject Identity(JsonNode plan) => Obj("plan_id", S(plan, "plan_id"), "generation", 1);
    static byte[] Author(byte[] original, string author)
    {
        string source = Encoding.ASCII.GetString(original), key = "Author=", suffix = "\r\n";
        int start = source.IndexOf(key, StringComparison.Ordinal), end = source.IndexOf(suffix, start, StringComparison.Ordinal);
        Require(start >= 0 && end >= start && source.IndexOf(key, start + key.Length, StringComparison.Ordinal) < 0, "Fixture must have one Author line");
        return Encoding.ASCII.GetBytes(source[..(start + key.Length)] + author + source[end..]);
    }
    public static int Run(string[] args)
    {
        var cli = new Cli(args, "Verify full diagnostics on unsaved maps and exact current, root and descendant candidates through official MCP. Use one disposable editor and its isolated LOCALAPPDATA.", "game-dir", "bridge output client-id");
        if (cli.Help) return 0;
        string game = cli.Path("game-dir"), output = cli.Path("output", "target/agent-smoke-map-validate"), bridge = cli.Path("bridge", "target/debug/ra2-map-mcp.exe");
        string clientId = cli.Text("client-id", "validate-" + Guid.NewGuid().ToString("N"));
        string local = Path.GetFullPath(Environment.GetEnvironmentVariable("LOCALAPPDATA") ?? throw new InvalidDataException("Set isolated LOCALAPPDATA"));
        Require(File.Exists(bridge) && Directory.Exists(game), "Provide an existing game and bridge");
        Require(!string.Equals(local.TrimEnd('\\'), Path.Combine(Environment.GetFolderPath(Environment.SpecialFolder.UserProfile), "AppData", "Local").TrimEnd('\\'), StringComparison.OrdinalIgnoreCase), "Use an isolated Windows profile");
        NewDirectory(output);
        var checks = new JsonObject(); var calls = new JsonArray();
        var report = Obj("sources", ToolSources(Self()), "bridge", bridge, "bridge_sha256", HashFile(bridge), "game_directory", game, "localappdata", local);
        using var journal = new StreamWriter(new FileStream(Path.Combine(output, "calls.jsonl"), FileMode.CreateNew), new UTF8Encoding(false)) { AutoFlush = true };
        Client? client = null, other = null;
        void Check(string name, bool condition, string message) { checks[name] = condition; Require(condition, message); }
        try
        {
            Prepare(game, output); string install = Path.Combine(output, "install");
            var realFiles = Directory.GetFiles(game).ToDictionary(path => path, path => (Length: new FileInfo(path).Length, Modified: File.GetLastWriteTimeUtc(path)), StringComparer.OrdinalIgnoreCase);
            client = new Client(bridge, clientId, output, calls, journal);
            JsonNode Tool(string name, JsonObject input, bool error = false) => client.Tool(name, input, error);
            JsonNode Ready()
            {
                var timer = Stopwatch.StartNew();
                while (true)
                {
                    var state = Tool("editor_get_state", Obj("capture_context", true));
                    if (!B(state, "busy.loading") && !B(state, "busy.assets") && !B(state, "busy.refresh") && !B(state, "busy.saving") && !B(state, "busy.gesture") && !B(state, "busy.dialog")) return state;
                    Require(timer.Elapsed < TimeSpan.FromSeconds(180), "Editor did not become idle"); Thread.Sleep(100);
                }
            }
            JsonNode Context() => Tool("editor_get_context", Obj("scope", Obj("kind", "document")));
            JsonNode Await(string id, string expected, bool edit = false)
            {
                var timer = Stopwatch.StartNew();
                while (true)
                {
                    var value = edit ? Tool("edit_status", Obj("plan_id", id)) : Tool("editor_job", Obj("op", "get", "reference", id));
                    if (S(value, "status") == expected) return value;
                    Require(S(value, "status") is "preparing" or "validating" or "saving" or "queued", "Unexpected terminal status: " + value);
                    Require(timer.Elapsed < TimeSpan.FromSeconds(180), "Job timeout"); Thread.Sleep(100);
                }
            }
            JsonNode Full(string id)
            {
                var done = Await(id, "complete"); var text = new StringBuilder(); int offset = 0, total;
                while (true)
                {
                    var page = Tool("editor_validation_report", Obj("job_id", id, "section", "json", "offset", offset));
                    total = I(page, "page.total"); text.Append(S(page, "page.text"));
                    if (Field(page, "page.next_offset") == null) break;
                    int next = I(page, "page.next_offset"); Require(next > offset, "Report pagination did not advance"); offset = next;
                }
                Require(text.ToString().EnumerateRunes().Count() == total && Hash(Encoding.UTF8.GetBytes(text.ToString())) == S(done, "output.report_sha256"), "Full report count or SHA256 differs");
                return JsonNode.Parse(text.ToString())!;
            }
            JsonNode Validate(string request, string context, JsonObject? candidate = null, bool strict = false, bool dependencies = false)
            {
                var input = Obj("context_id", context, "request_id", request, "strict", strict, "dependencies", dependencies);
                if (candidate != null) input["candidate"] = candidate.DeepClone();
                return Tool("editor_validate", input);
            }
            JsonNode[] Pages(string id, string section)
            {
                var result = new List<JsonNode>(); int offset = 0;
                while (true)
                {
                    var page = Tool("editor_validation_report", Obj("job_id", id, "section", section, "offset", offset, "limit", 1));
                    result.AddRange(A(page, "page.items").Select(item => Required(item, "value").DeepClone()));
                    if (Field(page, "page.next_offset") == null) { Require(result.Count == I(page, "page.total"), "Report item count differs"); return result.ToArray(); }
                    int next = I(page, "page.next_offset"); Require(next > offset, "Item pagination did not advance"); offset = next;
                }
            }
            JsonNode AuthorEdit(string request, string author, bool apply = false, JsonNode? context = null) => Tool("map_settings_edit", Obj("context_id", S(context ?? Context(), "context_ref"), "request_id", request, "mode", apply ? "apply" : "preview", "operations", new JsonArray(Obj("op", "author", "author", author))));
            void Exact(string name, JsonNode full, byte[] expected, bool? passed = null)
            {
                Check(name + "_exact_snapshot", S(full, "command") == "validate_snapshot" && S(full, "maps.0.source_sha256") == Hash(expected) && I(full, "maps.0.byte_length") == expected.Length && Field(full, "maps.0.output") == null && S(full, "resource_config_source") == "captured_effective_configuration", "Snapshot bytes, resource source or output differ");
                if (passed.HasValue) Check(name + "_result", B(full, "passed") == passed.Value && B(full, "maps.0.passed") == passed.Value, "Unexpected validation result");
                Write(Path.Combine(output, name + "-report.json"), full);
            }
            void NoChange(string name, JsonNode basis)
            {
                Check(name, Eq(Field(Ready(), "document"), Field(basis, "document")), "Validation changed current document, target, dirty or history");
            }
            Check("one_isolated_editor", A(Tool("editor_list_sessions", new JsonObject()), "sessions").Count() == 1, "Expected one isolated editor");
            var created = Tool("document_edit", Obj("context_id", S(Ready(), "application_context_id"), "request_id", "snapshot-new", "mode", "apply", "dirty_policy", "discard", "operation", Obj("op", "new_blank", "directory", install, "options", Obj("title", "Snapshot checks", "author", "", "theater", "TEMPERATE", "width", 20, "height", 20, "level", 0, "players", 2))));
            Await(S(created, "plan_id"), "applied", true); Ready();
            // Export only the immutable original to establish independent exact bytes. This never saves the current map.
            string originalPath = Path.Combine(output, "original.map");
            var export = Tool("file_prepare", Obj("context_id", S(Context(), "context_ref"), "request_id", "snapshot-original", "operation", Obj("op", "export_loaded_original", "path", originalPath, "overwrite", "deny")));
            Await(S(export, "file_plan_id"), "ready"); Tool("file_apply", Obj("file_plan_id", S(export, "file_plan_id"), "generation", 1, "request_id", "snapshot-original-write")); Await(S(export, "file_plan_id"), "complete");
            byte[] original = File.ReadAllBytes(originalPath);
            var initial = Ready();
            Check("current_is_unsaved", Field(initial, "document.target") == null && B(initial, "document.dirty"), "New map acquired a save target or lost dirty state");
            string originalContext = S(Context(), "context_ref");
            var startInput = Obj("context_id", originalContext, "request_id", "snapshot-current-frozen", "strict", false, "dependencies", false);
            var started = Tool("editor_validate", startInput.DeepClone().AsObject()); string firstId = S(started, "job_id");
            AuthorEdit("snapshot-later-edit", "Later author", true); var edited = Ready();
            var frozen = Full(firstId); Exact("current-frozen", frozen, original, true);
            Check("later_edit_survives_capture", S(frozen, "maps.0.source.kind") == "current_document" && Eq(Field(frozen, "maps.0.source.document_revision"), Field(initial, "document.revision")) && Eq(Field(Ready(), "document"), Field(edited, "document")), "Validation followed a later edit or changed it");
            Check("exact_retry_returns_original_receipt", Eq(Tool("editor_validate", startInput.DeepClone().AsObject()), started), "Retry captured a different snapshot");
            var conflict = startInput.DeepClone().AsObject(); conflict["strict"] = true; Tool("editor_validate", conflict, true);
            Tool("editor_validate", Obj("context_id", originalContext, "request_id", "stale-context"), true);
            checks["request_retry_and_conflict"] = true;

            var current = Ready();
            var currentReceipt = Validate("snapshot-current-later", S(Context(), "context_ref")); var currentReport = Full(S(currentReceipt, "job_id"));
            Exact("current-unsaved", currentReport, Author(original, "Later author"), true); NoChange("current_validation_preserves_state", current);
            var preview = AuthorEdit("snapshot-preview", "Candidate author");
            var omitted = Full(S(Validate("snapshot-ordinary-omitted", S(Context(), "context_ref")), "job_id"));
            Exact("ordinary-context-without-candidate", omitted, Author(original, "Later author"), true);
            Check("ordinary_context_omission_is_current", S(omitted, "maps.0.source.kind") == "current_document", "An ordinary context guessed a pending candidate");
            var ordinary = Full(S(Validate("snapshot-ordinary", S(Context(), "context_ref"), Identity(preview)), "job_id"));
            Exact("ordinary-candidate", ordinary, Author(original, "Candidate author"), true);
            Check("ordinary_candidate_identity", S(ordinary, "maps.0.source.plan_id") == S(preview, "plan_id") && S(Tool("edit_status", Obj("plan_id", S(preview, "plan_id"))), "status") == "ready", "Candidate identity or lifecycle changed");
            var child = AuthorEdit("snapshot-preview-child", "Child author", context: Required(preview, "context"));
            var descendant = Full(S(Validate("snapshot-ordinary-child", S(child, "context.context_ref"), Identity(child)), "job_id"));
            Exact("ordinary-descendant", descendant, Author(original, "Child author"), true); NoChange("ordinary_candidates_preserve_state", current);

            string rootContext = S(Ready(), "application_context_id");
            var root = Tool("document_edit", Obj("context_id", rootContext, "request_id", "snapshot-root", "mode", "preview", "dirty_policy", "discard", "operation", Obj("op", "open", "path", originalPath, "directory", install, "source", "disk")));
            Await(S(root, "plan_id"), "ready", true);
            var rootReport = Full(S(Validate("snapshot-root-validate", rootContext, Identity(root)), "job_id")); Exact("application-root", rootReport, original, true);
            var shadow = Tool("editor_get_context", Obj("candidate", Identity(root), "scope", Obj("kind", "document")));
            var shadowFirst = AuthorEdit("snapshot-root-first", "Root first", context: shadow);
            var shadowChild = AuthorEdit("snapshot-root-child", "Root nested", context: Required(shadowFirst, "context"));
            var rootNested = Full(S(Validate("snapshot-root-nested", S(shadowChild, "context.context_ref"), Identity(shadowChild)), "job_id"));
            Exact("application-descendant", rootNested, Author(original, "Root nested"), true);
            Check("application_descendant_identity", S(rootNested, "maps.0.source.plan_id") == S(shadowChild, "plan_id") && S(rootNested, "maps.0.source.root_plan_id") == S(root, "plan_id"), "Nested application candidate lost its root identity");
            var implicitReport = Full(S(Validate("snapshot-root-implicit", S(shadowChild, "context.context_ref")), "job_id")); Exact("application-context-basis", implicitReport, Author(original, "Root nested"), true);
            NoChange("candidates_preserve_state", current);
            Tool("editor_validate", Obj("context_id", rootContext, "request_id", "snapshot-bad-generation", "candidate", Obj("plan_id", S(root, "plan_id"), "generation", 2)), true);
            other = new Client(bridge, clientId + "-other", output, calls, journal);
            other.Tool("editor_validate", Obj("context_id", rootContext, "request_id", "snapshot-foreign", "candidate", Identity(root)), true);
            other.Tool("editor_job", Obj("op", "get", "reference", firstId), true); other.Tool("editor_validation_report", Obj("job_id", firstId), true);
            Tool("edit_discard", Obj("plan_id", S(shadowChild, "plan_id"), "generation", 1, "request_id", "snapshot-discard-child"));
            Tool("editor_validate", Obj("context_id", S(shadowChild, "context.context_ref"), "request_id", "snapshot-discarded", "candidate", Identity(shadowChild)), true);
            checks["generation_client_and_discard_protection"] = true;

            byte[] invalid = original.Concat(Encoding.ASCII.GetBytes("\r\n[VeraWasm]\r\nApi=2.0\r\nRulesSize=8\r\n[VeraWasmRulesPack]\r\n1=AAAA\r\n")).ToArray();
            string invalidPath = Path.Combine(output, "invalid-wasm.map"); File.WriteAllBytes(invalidPath, invalid);
            var invalidRoot = Tool("document_edit", Obj("context_id", S(Ready(), "application_context_id"), "request_id", "snapshot-invalid-root", "mode", "preview", "dirty_policy", "discard", "operation", Obj("op", "open", "path", invalidPath, "directory", install, "source", "disk")));
            Await(S(invalidRoot, "plan_id"), "ready", true);
            string invalidContext = S(Tool("editor_get_context", Obj("candidate", Identity(invalidRoot), "scope", Obj("kind", "document"))), "context_ref");
            var invalidStart = Validate("snapshot-invalid-check", invalidContext, Identity(invalidRoot), true, true);
            // This malformed later sidecar must never replace the already captured effective resource options.
            byte[] lateSidecar = Encoding.ASCII.GetBytes("broken sidecar after capture"); File.WriteAllBytes(invalidPath + ".assets.json", lateSidecar);
            var invalidReport = Full(S(invalidStart, "job_id")); Exact("invalid-full-diagnostics", invalidReport, invalid, false);
            Check("full_wasm_validation_and_dependencies", A(invalidReport, "maps.0.issues").Any(issue => S(issue, "code") == "WASM_MODULE") && A(invalidReport, "maps.0.issues").Any(issue => S(issue, "code") == "VALIDATION_FAILED") && Field(invalidReport, "maps.0.dependencies") != null && B(invalidReport, "strict") && B(invalidReport, "dependencies") && Field(invalidReport, "maps.0.resource_config_sha256") == null, "Full validator, dependency audit or frozen resources missing");
            string invalidJob = S(invalidStart, "job_id");
            var summaries = Pages(invalidJob, "maps"); var issues = Pages(invalidJob, "issues");
            Check("paged_summary_and_issue_codes", summaries.Length == 1 && S(summaries[0], "source_sha256") == Hash(invalid) && I(summaries[0], "issue_count") == A(invalidReport, "maps.0.issues").Count() && issues.Select(issue => S(issue, "code")).SequenceEqual(A(invalidReport, "maps.0.issues").Select(issue => S(issue, "code"))), "Paged summaries or issue codes differ from full report");
            foreach (string section in new[] { "dependencies", "warnings", "files" })
                Check("paged_" + section + "_count", Pages(invalidJob, section).Length == A(invalidReport, "maps.0.dependencies." + section).Count(), "Paged dependency report count differs: " + section);
            Check("late_sidecar_unchanged", File.ReadAllBytes(invalidPath + ".assets.json").SequenceEqual(lateSidecar), "Validation wrote the later sidecar");
            File.Delete(invalidPath + ".assets.json");
            bool cancelledSnapshot = false; var cancelAttempts = new JsonArray();
            for (int attempt = 0; attempt < 3 && !cancelledSnapshot; attempt++)
            {
                var cancel = Validate("snapshot-cancel-" + attempt, S(Context(), "context_ref"), dependencies: true); string cancelId = S(cancel, "job_id");
                var cancelled = client.Tool("editor_job", Obj("op", "cancel", "reference", cancelId, "request_id", "snapshot-cancel-now-" + attempt), allowCompletedCancellation: true);
                if (Get(cancelled, "error") != null)
                {
                    var completed = Full(cancelId); cancelAttempts.Add(Obj("job_id", cancelId, "result", "completed_before_cancel", "report", completed));
                    continue;
                }
                var timer = Stopwatch.StartNew(); JsonNode cancelStatus;
                do { cancelStatus = Tool("editor_job", Obj("op", "get", "reference", cancelId)); Require(timer.Elapsed < TimeSpan.FromSeconds(180), "Cancelled worker did not exit"); if (B(cancelStatus, "worker_occupied")) Thread.Sleep(100); } while (B(cancelStatus, "worker_occupied"));
                cancelledSnapshot = S(cancelled, "status") == "cancelled" && B(cancelled, "late_result_discarded") && S(cancelStatus, "status") == "cancelled";
                cancelAttempts.Add(Obj("job_id", cancelId, "result", cancelled, "settled", cancelStatus));
                Tool("editor_validation_report", Obj("job_id", cancelId), true);
            }
            report["cancellation_attempts"] = cancelAttempts;
            Check("cancellation_discards_late_snapshot", cancelledSnapshot, "No snapshot was cancelled with its late result discarded");
            var released = Tool("editor_job", Obj("op", "release", "reference", firstId, "request_id", "snapshot-release")); Tool("editor_validation_report", Obj("job_id", firstId), true);
            Check("release_discards_report", S(released, "status") == "released" && Field(released, "output") == null, "Released report remains accessible");
            NoChange("all_validation_preserves_live_state", current);
            Check("fixtures_and_game_unchanged", File.ReadAllBytes(originalPath).SequenceEqual(original) && File.ReadAllBytes(invalidPath).SequenceEqual(invalid) && Directory.GetFiles(game).Length == realFiles.Count && realFiles.All(pair => new FileInfo(pair.Key).Length == pair.Value.Length && File.GetLastWriteTimeUtc(pair.Key) == pair.Value.Modified), "Validation changed source or game files");
            report["final_document"] = Required(Ready(), "document").DeepClone(); checks["complete"] = true;
        }
        catch (Exception error) { checks["complete"] = false; report["failure"] = Obj("type", error.GetType().Name, "message", error.Message, "stack", error.StackTrace); Console.Error.WriteLine(error); }
        finally { other?.Dispose(); client?.Dispose(); report["checks"] = checks; report["calls"] = calls; report["pass"] = Passed(checks); Write(Path.Combine(output, "report.json"), report); }
        Console.WriteLine($"{(Passed(checks) ? "PASS" : "FAIL")}: {checks.Count} checks; {calls.Count} MCP calls; {output}"); return Passed(checks) ? 0 : 1;
    }
    sealed class Client : IDisposable
    {
        readonly Process process; readonly Task<string> stderr; readonly JsonArray calls; readonly StreamWriter journal; readonly string id, errorPath; int sequence;
        public Client(string bridge, string id, string output, JsonArray calls, StreamWriter journal)
        {
            this.id = id; this.calls = calls; this.journal = journal; errorPath = Path.Combine(output, id + "-bridge-stderr.log");
            process = new Process { StartInfo = new ProcessStartInfo(bridge) { RedirectStandardInput = true, RedirectStandardOutput = true, RedirectStandardError = true, UseShellExecute = false, CreateNoWindow = true, StandardOutputEncoding = Encoding.UTF8 } };
            process.StartInfo.ArgumentList.Add("--client-id"); process.StartInfo.ArgumentList.Add(id); Require(process.Start(), "Bridge failed"); stderr = process.StandardError.ReadToEndAsync();
            Rpc("initialize", Obj("protocolVersion", "2025-11-25", "capabilities", new JsonObject(), "clientInfo", Obj("name", "snapshot-validate-acceptance", "version", "1"))); Send(Obj("method", "notifications/initialized"));
        }
        void Send(JsonObject value) { value["jsonrpc"] = "2.0"; process.StandardInput.WriteLine(value.ToJsonString(Compact)); process.StandardInput.Flush(); }
        JsonNode Rpc(string method, JsonObject parameters)
        {
            int expected = ++sequence; Send(Obj("id", expected, "method", method, "params", parameters));
            while (true) { string? line = process.StandardOutput.ReadLineAsync().WaitAsync(TimeSpan.FromSeconds(120)).GetAwaiter().GetResult(); Require(line != null, "Bridge exited"); var response = JsonNode.Parse(line!)!; if (response["id"] == null) continue; Require(I(response, "id") == expected && response["error"] == null, response.ToJsonString()); return response["result"]!.DeepClone(); }
        }
        public JsonNode Tool(string name, JsonObject input, bool expectedError = false, bool allowCompletedCancellation = false)
        {
            var response = Rpc("tools/call", Obj("name", name, "arguments", input)); var result = response["structuredContent"]?.DeepClone() ?? JsonNode.Parse(S(A(response, "content").First(item => S(item, "type") == "text"), "text"))!;
            Require(Encoding.UTF8.GetByteCount(result.ToJsonString(Compact)) < 7168, "MCP response exceeded budget"); bool error = response["isError"]?.GetValue<bool>() == true || Get(result, "error") != null;
            if (allowCompletedCancellation && error && Get(result, "error.message")?.GetValue<string>().Contains("Only a preparing batch can be cancelled", StringComparison.Ordinal) == true) expectedError = true;
            var entry = Obj("client_id", id, "tool", name, "input", input, "result", result, "is_error", error, "expected_error", expectedError); calls.Add(entry.DeepClone()); journal.WriteLine(entry.ToJsonString(Compact));
            Console.WriteLine($"{name}: error={error}; status={Get(result, "status")}"); Require(error == expectedError, $"{name}: expected error={expectedError}; {result}"); return result;
        }
        public void Dispose() { process.StandardInput.Close(); if (!process.WaitForExit(5000)) process.Kill(true); File.WriteAllText(errorPath, stderr.WaitAsync(TimeSpan.FromSeconds(10)).GetAwaiter().GetResult(), new UTF8Encoding(false)); process.Dispose(); }
    }
}
