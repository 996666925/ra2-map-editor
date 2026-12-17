#!/usr/bin/env dotnet
#:property TargetFramework=net10.0
#:property PublishAot=false
#:include lib/Verification.cs
using System.Diagnostics;
using System.Security.Cryptography;
using System.Text;
using System.Text.Json;
using System.Text.Json.Nodes;
using static V;

return Guard(() => IniAcceptance.Run(args));

// The caller owns the disposable editor. This client starts/stops only its bridge child.
static class IniAcceptance
{
    static readonly JsonSerializerOptions Compact = new() { Encoder = System.Text.Encodings.Web.JavaScriptEncoder.UnsafeRelaxedJsonEscaping };
    static readonly string[] CustomSections = ["MCPPhysical", "MCPKeyDup", "MCPSectionDup", "MCPLogical"];
    static readonly HashSet<string> DerivedSections = ["Preview", "PreviewPack", "Digest"];
    sealed record PhysicalLine(int Index, int Start, int End, string Section, string? Key, int ValueStart, int ValueEnd);
    sealed record ExpectedRow(string Section, string Key, byte[] Bytes, JsonObject Entry);
    static byte[] Text(string text) => Encoding.ASCII.GetBytes(text);
    // byte[] is otherwise serialized as base64 by System.Text.Json.
    static JsonArray Bytes(IEnumerable<byte> bytes) => Arr(bytes.Select(b => (JsonNode?)JsonValue.Create((int)b)));
    static byte[] Raw(JsonNode node) => A(node, "raw_bytes").Select(n => checked((byte)I(n))).ToArray();
    static JsonObject Identity(JsonNode plan) => Obj("plan_id", S(plan, "plan_id"), "generation", 1);
    static JsonObject Physical(JsonNode row, byte[]? value, byte[]? expected = null) => Obj("op", "ini_entry", "target", Required(row, "target"),
        "value", value == null ? Obj("op", "delete") : Obj("op", "set", "bytes", Bytes(value)), "expected", Bytes(expected ?? Raw(row)));
    static JsonObject Logical(string section, string key, string? value, JsonObject? expected = null)
    {
        var operation = Obj("op", "ini", "section", section, "key", key, "value", value == null ? Obj("op", "inherit") : Obj("op", "set", "value", value));
        if (expected != null) operation["expected"] = expected.DeepClone();
        return operation;
    }
    static JsonObject ExpectBytes(byte[] bytes) => Obj("kind", "bytes", "bytes", Bytes(bytes));
    static bool Space(byte b) => b is 9 or 10 or 11 or 12 or 13 or 32;
    // Independent byte spans for the deliberately simple physical fixture, not editor output.
    static List<PhysicalLine> Lines(byte[] source)
    {
        var lines = new List<PhysicalLine>(); string section = "";
        for (int start = 0; start < source.Length;)
        {
            int lf = Array.IndexOf(source, (byte)10, start), end = lf < 0 ? source.Length : lf + 1;
            int left = start, right = end;
            while (left < right && Space(source[left])) left++;
            while (right > left && Space(source[right - 1])) right--;
            if (left < right && source[left] == '[')
            {
                int close = Array.IndexOf(source, (byte)']', left + 1, right - left - 1);
                if (close >= 0) section = Encoding.ASCII.GetString(source, left + 1, close - left - 1);
            }
            string? key = null; int valueStart = end, valueEnd = end;
            if (left < right && source[left] != '[' && source[left] != ';')
            {
                int eq = Array.IndexOf(source, (byte)'=', left, right - left);
                if (eq >= 0)
                {
                    int keyEnd = eq; while (keyEnd > left && Space(source[keyEnd - 1])) keyEnd--;
                    key = Encoding.ASCII.GetString(source, left, keyEnd - left);
                    valueStart = eq + 1; while (valueStart < right && Space(source[valueStart])) valueStart++;
                    int comment = Array.IndexOf(source, (byte)';', eq + 1, right - eq - 1);
                    valueEnd = comment < 0 ? right : comment;
                    while (valueEnd > valueStart && Space(source[valueEnd - 1])) valueEnd--;
                    valueEnd = Math.Max(valueStart, valueEnd);
                }
            }
            lines.Add(new(lines.Count, start, end, section, key, valueStart, valueEnd)); start = end;
        }
        return lines;
    }
    static byte[] Slice(byte[] bytes, int start, int end) => bytes.AsSpan(start, end - start).ToArray();
    static JsonArray Expected(IEnumerable<ExpectedRow> rows, string section, string digest)
    {
        var physical = rows.Where(r => r.Section == section).ToArray();
        bool duplicateSection = section is "MCPPhysical" or "MCPSectionDup";
        var seen = new HashSet<string>(StringComparer.Ordinal); var result = new JsonArray();
        foreach (var row in physical)
        {
            bool effective = row.Bytes.Length > 0 && seen.Add(row.Key);
            result.Add(Obj("target", Obj("source_sha256", digest, "section", section, "key", row.Key, "entry", row.Entry),
                "section", section, "key", row.Key, "raw_bytes", Bytes(row.Bytes), "value", Encoding.UTF8.GetString(row.Bytes),
                "effective", effective, "effective_source", "document_logical_reader", "native_effective_ambiguous", duplicateSection || physical.Count(r => r.Key == row.Key) > 1,
                "dialect", "vanilla", "writable", true, "write_blocker", null));
        }
        return result;
    }
    static List<ExpectedRow> Rows(byte[] source) => Lines(source).Where(l => l.Key != null)
        .Select(l => new ExpectedRow(l.Section, l.Key!, Slice(source, l.ValueStart, l.ValueEnd), Obj("kind", "line", "line", l.Index))).ToList();
    static byte[] Patch(byte[] source, IReadOnlyDictionary<int, byte[]?> changes, byte[] pending)
    {
        using var output = new MemoryStream();
        foreach (var line in Lines(source))
        {
            // Authored document snapshots invalidate these derived publication sections.
            if (DerivedSections.Contains(line.Section)) continue;
            if (!changes.TryGetValue(line.Index, out var replacement)) output.Write(source.AsSpan(line.Start, line.End - line.Start));
            else if (replacement != null)
            {
                output.Write(source.AsSpan(line.Start, line.ValueStart - line.Start)); output.Write(replacement);
                output.Write(source.AsSpan(line.ValueEnd, line.End - line.ValueEnd));
            }
        }
        // MCPLogical is deliberately the final physical section, ending in CRLF.
        output.Write(Text("Pending=")); output.Write(pending); output.Write(Text("\r\n")); return output.ToArray();
    }
    static byte[] PublishedBytes(byte[] authored, byte[] baseline)
    {
        using var output = new MemoryStream();
        foreach (var line in Lines(authored).Where(l => !DerivedSections.Contains(l.Section))) output.Write(authored.AsSpan(line.Start, line.End - line.Start));
        // The test makes no visible map edits. The same blank map has the exact baseline preview.
        foreach (var line in Lines(baseline).Where(l => l.Section is "Preview" or "PreviewPack")) output.Write(baseline.AsSpan(line.Start, line.End - line.Start));
        byte[] prefix = output.ToArray();
        Require(prefix.Length > 0 && prefix[^1] == 10, "Expected publication prefix must end with a newline");
        output.Write(Text("[Digest]\r\n1=" + Convert.ToBase64String(SHA1.HashData(prefix)) + "\r\n")); return output.ToArray();
    }
    static JsonNode StableReceipt(JsonNode receipt)
    {
        var copy = receipt.DeepClone();
        void Trim(JsonNode? node)
        {
            if (node is JsonObject obj)
            {
                foreach (string key in new[] { "image", "saved_image", "image_available", "image_hint" }) obj.Remove(key);
                foreach (var value in obj.ToArray()) Trim(value.Value);
            }
            else if (node is JsonArray array) foreach (var value in array) Trim(value);
        }
        Trim(copy); return copy;
    }
    public static int Run(string[] args)
    {
        var cli = new Cli(args, "Verify physical INI targets, exact raw bytes, duplicate rows, atomic compare-and-set, candidate isolation, protections, retries, undo/redo and exact save/reopen via official MCP. Replaces one caller-owned disposable editor's map. Inherit its isolated LOCALAPPDATA; output must be new. Live fixture requires vanilla INI semantics; Ares differences remain native-test coverage.", "game-dir", "bridge output client-id");
        if (cli.Help) return 0;
        string output = cli.Path("output", "target/agent-smoke-map-ini"), bridge = cli.Path("bridge", "target/debug/ra2-map-mcp.exe"), game = cli.Path("game-dir");
        string clientId = cli.Text("client-id", "ini-" + Guid.NewGuid().ToString("N"));
        Require(File.Exists(bridge) && Directory.Exists(game), "Provide an existing --bridge and --game-dir");
        string? local = Environment.GetEnvironmentVariable("LOCALAPPDATA");
        Require(!string.IsNullOrWhiteSpace(local), "Inherit the disposable editor's isolated LOCALAPPDATA");
        string normal = Path.Combine(Environment.GetFolderPath(Environment.SpecialFolder.UserProfile), "AppData", "Local");
        Require(!string.Equals(Path.GetFullPath(local!).TrimEnd('\\', '/'), Path.GetFullPath(normal).TrimEnd('\\', '/'), StringComparison.OrdinalIgnoreCase), "LOCALAPPDATA must be isolated from the normal Windows profile");
        NewDirectory(output); var checks = new JsonObject(); var calls = new JsonArray();
        var report = Obj("sources", ToolSources(Self()), "bridge", bridge, "bridge_sha256", HashFile(bridge), "game_directory", game,
            "localappdata", local, "client_id", clientId, "unavailable", new JsonArray(),
            "coverage", Obj("live_dialect", "vanilla", "ares", "Not exercised by this client; dialect differences require native tests",
                "publication", "Exact complete expected bytes independently patch physical spans, retain every other authored byte, reuse the unchanged blank baseline Preview/PreviewPack, and calculate its SHA-1 Digest with .NET",
                "validation", "Physical INI reports field constraints and lighting/crate validation; this client does not claim semantic validation of arbitrary mod rules"));
        using var journal = new StreamWriter(new FileStream(Path.Combine(output, "calls.jsonl"), FileMode.CreateNew), new UTF8Encoding(false)) { AutoFlush = true };
        BridgeClient? client = null;
        void Check(string name, bool condition, string message) { checks[name] = condition; Require(condition, message); }
        try
        {
            client = new BridgeClient(bridge, clientId, output, calls, journal);
            JsonNode Tool(string name, JsonObject input, bool error = false) => client.Tool(name, input, error);
            var names = A(client.Rpc("tools/list", new JsonObject()), "tools").Select(n => S(n, "name")).ToHashSet();
            foreach (string name in new[] { "editor_list_sessions", "editor_get_state", "editor_get_context", "editor_query", "map_settings_edit", "document_edit", "edit_status", "edit_apply", "edit_discard", "history_step", "file_prepare", "file_apply", "editor_job" }) Require(names.Contains(name), "Missing MCP tool: " + name);
            JsonNode State() => Tool("editor_get_state", Obj("capture_context", true));
            JsonNode Ready()
            {
                var timer = Stopwatch.StartNew();
                while (true)
                {
                    var state = State();
                    if (new[] { "loading", "assets", "refresh", "saving", "gesture", "dialog" }.All(k => !B(state, "busy." + k))) return state;
                    Require(timer.Elapsed < TimeSpan.FromSeconds(180), "Editor did not become idle"); Thread.Sleep(100);
                }
            }
            JsonNode Await(string tool, string id, string expected)
            {
                var timer = Stopwatch.StartNew();
                while (true)
                {
                    var result = Tool(tool, tool == "editor_job" ? Obj("op", "get", "reference", id) : Obj("plan_id", id)); string status = S(result, "status");
                    if (status == expected) return result;
                    Require(status is "preparing" or "ready" or "validating" or "committing" or "saving" or "queued", "Unexpected status: " + result);
                    Require(timer.Elapsed < TimeSpan.FromSeconds(180), "Timed out waiting for " + id); Thread.Sleep(100);
                }
            }
            JsonNode Context() => Tool("editor_get_context", Obj("scope", Obj("kind", "document")));
            JsonArray Query(string section, JsonNode? plan = null)
            {
                var context = Context(); var rows = new JsonArray();
                for (int offset = 0; ;)
                {
                    var input = Obj("context_id", S(context, "context_ref"), "query", Obj("kind", "ini_entries", "section", section), "offset", offset, "limit", CustomSections.Contains(section) ? 3 : 100);
                    if (plan != null) input["candidate"] = Identity(plan);
                    var page = Tool("editor_query", input);
                    foreach (var row in A(page, "items")) rows.Add(row.DeepClone());
                    if (Get(page, "next_offset") == null) { Require(rows.Count == I(page, "total"), "Physical query omitted rows: " + section); return rows; }
                    int next = I(page, "next_offset"); Require(next > offset, "Physical query pagination made no progress"); offset = next;
                }
            }
            string[] observed = [..CustomSections, "Basic", "Map", "Waypoints", "IsoMapPack5", "TaskForces", "MCPINIFORCE"];
            JsonObject Snapshot(JsonNode? plan = null) => Obj(observed.SelectMany(section => new object?[] { section, Query(section, plan) }).ToArray());
            void Save(string path, string request)
            {
                var prepared = Tool("file_prepare", Obj("context_id", S(Context(), "context_ref"), "request_id", request + "-prepare", "operation", Obj("op", "save_map", "path", path, "overwrite", "deny")));
                string id = S(prepared, "file_plan_id"); Await("editor_job", id, "ready");
                Tool("file_apply", Obj("file_plan_id", id, "generation", 1, "request_id", request + "-apply")); Await("editor_job", id, "complete"); Ready(); Require(File.Exists(path), "Save produced no map");
            }
            void Open(string path, string request)
            {
                var opened = Tool("document_edit", Obj("context_id", S(State(), "application_context_id"), "request_id", request, "mode", "apply", "dirty_policy", "discard", "operation", Obj("op", "open", "directory", game, "path", path)));
                Await("edit_status", S(opened, "plan_id"), "applied"); Ready();
            }
            void History(string direction)
            {
                var context = Context(); Tool("history_step", Obj("context_ref", S(context, "context_ref"), "direction", direction, "expected_token", S(context, direction + "_token"))); Ready();
            }
            JsonObject Request(string id, string mode, IEnumerable<JsonNode> operations, JsonNode? parent = null, string? context = null)
            {
                var request = Obj("context_id", context ?? S(Context(), "context_ref"), "request_id", id, "mode", mode, "operations", Arr(operations));
                if (parent != null) request["parent"] = Identity(parent); return request;
            }
            int rejected = 0;
            void Reject(string name, IEnumerable<JsonNode> operations, string? context = null)
            {
                var before = Ready(); var rows = Snapshot();
                Tool("map_settings_edit", Request("ini-reject-" + (++rejected), "apply", operations, context: context), true);
                Check(name + "_zero_write", Eq(Ready()["document"], before["document"]) && Eq(Snapshot(), rows), name + " changed live physical rows, document revision, history, target or dirty state");
            }
            Check("one_isolated_editor", A(Tool("editor_list_sessions", new JsonObject()), "sessions").Count() == 1, "Expected one isolated editor");
            var initial = Ready(); report["initial_state"] = initial.DeepClone();
            var created = Tool("document_edit", Obj("context_id", S(initial, "application_context_id"), "request_id", "ini-new", "mode", "apply", "dirty_policy", "discard",
                "operation", Obj("op", "new_blank", "directory", game, "options", Obj("title", "MCP physical INI acceptance", "theater", "TEMPERATE", "width", 32, "height", 32, "level", 4, "players", 2))));
            Await("edit_status", S(created, "plan_id"), "applied"); Ready();
            string baselinePath = Path.Combine(output, "baseline.map"); Save(baselinePath, "ini-baseline-save"); byte[] baseline = File.ReadAllBytes(baselinePath);
            using var fixture = new MemoryStream(); fixture.Write(baseline);
            fixture.Write(Text("\r\n[MCPPhysical]\r\n; preserved unknown comment: ")); fixture.Write([0x80, 0xff, 0xfe]); fixture.Write(Text("\r\nShadow=first\r\nShadow=second\r\nEmpty=\r\nKeep=opaque-")); fixture.Write([0x80, 0xff, 0xfe]);
            fixture.Write(Text("\r\n\r\n[MCPPhysical]\r\n  Shadow  = third ; preserve duplicate neighbour comment\r\n  Edit = old-")); fixture.Write([0x80, 0xff]);
            fixture.Write(Text("  ; preserve inline comment\r\nLast=tail\r\n[MCPKeyDup]\r\nX=alpha\r\nX=beta\r\n[MCPSectionDup]\r\nOnly=one\r\n[MCPSectionDup]\r\nOther=two\r\n[TaskForces]\r\nMCPINI=MCPINIFORCE\r\n[MCPINIFORCE]\r\nName=MCP INI guard\r\nGroup=-1\r\n0=1,E1\r\n[MCPLogical]\r\nUnique=old-logical\r\nEmpty=\r\n; final preserved comment: ")); fixture.Write([0xfe, 0x80]); fixture.Write(Text("\r\n"));
            byte[] source = fixture.ToArray(); string sourceHash = Hash(source), fixturePath = Path.Combine(output, "physical-fixture.map"); File.WriteAllBytes(fixturePath, source);
            Open(fixturePath, "ini-fixture-open"); var basis = Ready(); var beforeRows = Snapshot(); var sourceRows = Rows(source);
            report["fixture"] = Obj("path", fixturePath, "sha256", sourceHash, "size", source.Length); report["basis_document"] = Required(basis, "document").DeepClone(); Write(Path.Combine(output, "before-physical-rows.json"), beforeRows);
            Check("fixture_clean_without_history", !B(basis, "document.dirty") && Get(basis, "document.undo_token") == null, "Opened fixture must be clean with no previous history");
            foreach (string section in CustomSections) Check("complete_exact_physical_query_" + section, Eq(beforeRows[section], Expected(sourceRows, section, sourceHash)), "Physical query folded duplicates, changed raw bytes, selected the wrong effective row or returned a wrong zero-based line target: " + section);
            var physical = A(beforeRows, "MCPPhysical").ToArray(); var shadows = physical.Where(r => S(r, "key") == "Shadow").ToArray();
            Check("duplicates_have_distinct_source_lines", shadows.Length == 3 && shadows.Select(r => I(r, "target.entry.line")).Distinct().Count() == 3 && shadows.Count(r => B(r, "effective")) == 1 && B(shadows[0], "effective"), "Duplicate rows or vanilla first-value semantics were lost");
            JsonNode originalEdit = physical.Single(r => S(r, "key") == "Edit"), originalEmpty = physical.Single(r => S(r, "key") == "Empty");
            JsonNode unique = A(beforeRows, "MCPLogical").Single(r => S(r, "key") == "Unique"), logicalEmpty = A(beforeRows, "MCPLogical").Single(r => S(r, "key") == "Empty");
            JsonObject FirstValid() => Physical(shadows[1], Text("must-not-commit"));
            Reject("second_expected_mismatch_is_atomic", [FirstValid(), Physical(originalEdit, Text("wrong"), Text("not-the-original"))]);
            Reject("wrong_context", [FirstValid()], "missing-ini-context-" + Guid.NewGuid().ToString("N"));
            var badDigest = Required(shadows[1], "target").DeepClone(); badDigest["source_sha256"] = new string('0', 64);
            var wrongBaseline = FirstValid(); wrongBaseline["target"] = badDigest; Reject("wrong_source_baseline", [FirstValid(), wrongBaseline]);
            var wrongKey = FirstValid(); wrongKey["target"]!["key"] = "DifferentKey"; Reject("mismatched_target_key", [FirstValid(), wrongKey]);
            var wrongLine = FirstValid(); wrongLine["target"]!["entry"]!["line"] = int.MaxValue; Reject("nonexistent_physical_line", [FirstValid(), wrongLine]);
            var missingExpected = FirstValid(); missingExpected.Remove("expected"); Reject("physical_expected_is_mandatory", [FirstValid(), missingExpected]);
            foreach (var invalid in new[] { ("nul", new byte[] { 65, 0, 66 }), ("lf", new byte[] { 65, 10, 66 }), ("cr", new byte[] { 65, 13, 66 }), ("semicolon", new byte[] { 65, 59, 66 }), ("over_480_bytes", Enumerable.Repeat((byte)65, 481).ToArray()) })
                Reject("invalid_value_" + invalid.Item1, [FirstValid(), Physical(originalEdit, invalid.Item2)]);
            Reject("logical_expected_mismatch", [FirstValid(), Logical("MCPLogical", "Unique", "wrong", ExpectBytes(Text("wrong")))]);
            Reject("logical_missing_does_not_match_empty", [FirstValid(), Logical("MCPLogical", "Empty", "wrong", Obj("kind", "missing"))]);
            Reject("vanilla_duplicate_key_logical_set", [FirstValid(), Logical("MCPKeyDup", "X", "ambiguous")]);
            Reject("vanilla_duplicate_section_logical_set", [FirstValid(), Logical("MCPSectionDup", "Only", "ambiguous")]);
            var protectedRows = new[] {
                ("typed_format", A(beforeRows, "Basic").Single(r => S(r, "key") == "NewINIFormat")),
                ("typed_map", A(beforeRows, "Map").First(r => S(r, "key") != "VeraIce")),
                ("spatial", A(beforeRows, "Waypoints").First()),
                ("packed", A(beforeRows, "IsoMapPack5").First()),
                ("mission_registry", A(beforeRows, "TaskForces").Single(r => S(r, "key") == "MCPINI")),
                ("mission_definition", A(beforeRows, "MCPINIFORCE").Single(r => S(r, "key") == "Name")) };
            foreach (var (name, row) in protectedRows)
            {
                Check(name + "_advertises_write_blocker", !B(row, "writable") && !string.IsNullOrWhiteSpace(S(row, "write_blocker")), "Protected field was advertised as writable: " + name);
                Reject(name + "_physical_protection", [FirstValid(), Physical(row, Text("forbidden"))]);
                Reject(name + "_logical_protection", [FirstValid(), Logical(S(row, "section"), S(row, "key"), "forbidden")]);
            }
            var deletePreview = Tool("map_settings_edit", Request("ini-delete-all-preview", "preview", [Logical("MCPKeyDup", "X", null, ExpectBytes(Text("alpha")))]));
            Check("legacy_delete_removes_all_shadows_in_candidate", Query("MCPKeyDup", deletePreview).Count == 0 && Eq(Ready()["document"], basis["document"]) && Eq(Snapshot(), beforeRows), "Legacy logical delete left shadows or changed live data");
            Tool("edit_discard", Obj("plan_id", S(deletePreview, "plan_id"), "generation", 1, "request_id", "ini-delete-all-discard"));
            byte[] secondBytes = [..Text("second-edited-"), 0x80, 0xff, 0xfe], editBytes = [..Text("new-physical-"), 0xfe, 0x80], emptyBytes = Text("explicit-empty-cas"), pendingBytes = [..Text("pending-physical-"), 0x80, 0xff];
            var operations = new JsonNode[] { Physical(shadows[1], secondBytes), Physical(shadows[2], null), Physical(originalEdit, editBytes), Physical(originalEmpty, emptyBytes),
                Logical("MCPLogical", "Unique", "new-logical", ExpectBytes(Raw(unique))), Logical("MCPLogical", "Empty", "logical-empty-cas", ExpectBytes(Raw(logicalEmpty))),
                Logical("MCPLogical", "Pending", "pending-seed", Obj("kind", "missing")) };
            var previewInput = Request("ini-joint-preview", "preview", operations); string originalContext = S(previewInput, "context_id");
            var preview = Tool("map_settings_edit", previewInput.DeepClone().AsObject());
            Check("preview_retains_changes_without_apply", !B(preview, "applied") && I(preview, "changed_targets") == 7, "Preview did not retain seven independent physical/pending targets");
            var previewRetry = Tool("map_settings_edit", previewInput.DeepClone().AsObject());
            Check("preview_exact_retry", Eq(StableReceipt(preview), StableReceipt(previewRetry)), "Exact preview retry changed its plan or receipt");
            var changes = new Dictionary<int, byte[]?> { [I(shadows[1], "target.entry.line")] = secondBytes, [I(shadows[2], "target.entry.line")] = null,
                [I(originalEdit, "target.entry.line")] = editBytes, [I(originalEmpty, "target.entry.line")] = emptyBytes,
                [I(unique, "target.entry.line")] = Text("new-logical"), [I(logicalEmpty, "target.entry.line")] = Text("logical-empty-cas") };
            List<ExpectedRow> CandidateRows(byte[] pending) => sourceRows.Where(r => !changes.TryGetValue(I(r.Entry, "line"), out var bytes) || bytes != null)
                .Select(r => changes.TryGetValue(I(r.Entry, "line"), out var bytes) ? r with { Bytes = bytes! } : r)
                .Append(new ExpectedRow("MCPLogical", "Pending", pending, Obj("kind", "pending"))).ToList();
            var seedRows = CandidateRows(Text("pending-seed")); var firstCandidate = Snapshot(preview);
            foreach (string section in CustomSections) Check("candidate_exact_rows_" + section, Eq(firstCandidate[section], Expected(seedRows, section, sourceHash)), "Candidate changed a duplicate neighbour or failed exact physical set/delete: " + section);
            Check("candidate_query_and_preview_do_not_mutate_live", Eq(Ready()["document"], basis["document"]) && Eq(Snapshot(), beforeRows), "Preview/candidate query changed live bytes, history, target or dirty state");
            var pendingRow = A(firstCandidate, "MCPLogical").Single(r => S(r, "key") == "Pending");
            Check("pending_entry_has_exact_target", S(pendingRow, "target.entry.kind") == "pending" && S(pendingRow, "target.source_sha256") == sourceHash && Raw(pendingRow).SequenceEqual(Text("pending-seed")), "Pending physical target is not query-derived");
            var child = Tool("map_settings_edit", Request("ini-pending-physical-preview", "preview", [Physical(pendingRow, pendingBytes)], preview));
            var expectedRows = CandidateRows(pendingBytes); var candidate = Snapshot(child); Write(Path.Combine(output, "candidate-physical-rows.json"), candidate);
            foreach (string section in CustomSections) Check("descendant_exact_rows_" + section, Eq(candidate[section], Expected(expectedRows, section, sourceHash)), "Physical pending edit lost parent changes or exact bytes: " + section);
            Check("parent_candidate_remains_immutable", Eq(Snapshot(preview), firstCandidate), "Descendant changed its retained parent candidate");
            foreach (var result in A(child, "results").Where(r => S(r, "operation.op") == "ini_entry"))
            {
                string section = S(result, "operation.target.section"), key = S(result, "operation.target.key");
                var effective = A(candidate, section).SingleOrDefault(r => S(r, "key") == key && B(r, "effective"));
                Require(Eq(Field(result, "effective_raw_bytes"), effective == null ? null : Required(effective, "raw_bytes")) && Eq(Field(result, "effective_target"), effective == null ? null : Required(effective, "target")), "Physical receipt did not report actual post-batch effective bytes/target");
                Require(S(result, "effective_source") == "document_logical_reader" && effective != null && B(result, "native_effective_ambiguous") == B(effective, "native_effective_ambiguous"), "Physical receipt did not distinguish document lookup from ambiguous native duplicate lookup");
                Require(S(result, "validation_scope") == "field_constraints_and_lighting_crates" && I(result, "diagnostics.error_count") >= 0 && I(result, "diagnostics.issue_count") >= I(result, "diagnostics.error_count"), "Physical receipt lacks bounded validation and diagnostics metadata");
            }
            Check("physical_receipts_report_effective_values_and_diagnostics", true, "Missing physical receipt evidence");
            Check("all_candidate_work_leaves_live_unchanged", Eq(Ready()["document"], basis["document"]) && Eq(Snapshot(), beforeRows), "Candidate descendants changed the live document");
            var applyInput = Obj("plan_id", S(child, "plan_id"), "generation", 1, "request_id", "ini-joint-apply");
            var applied = Tool("edit_apply", applyInput.DeepClone().AsObject());
            if (Get(applied, "status")?.GetValue<string>() == "preparing") applied = Await("edit_status", S(child, "plan_id"), "applied");
            var afterApply = Ready(); var committed = Snapshot();
            Check("one_joint_commit_matches_candidate", Eq(committed, candidate) && B(afterApply, "document.dirty") && Get(afterApply, "document.undo_token") != null, "Joint commit differs from exact candidate or has no history");
            var applyRetry = Tool("edit_apply", applyInput.DeepClone().AsObject());
            Check("apply_exact_retry_is_one_transaction", S(applied, "transaction_ref") == S(applyRetry, "transaction_ref") && Eq(Ready()["document"], afterApply["document"]) && Eq(Snapshot(), committed), "Exact apply retry published twice or changed data");
            Reject("stale_original_context", [Physical(shadows[0], Text("stale"))], originalContext);
            History("undo"); var undone = Ready();
            Check("one_undo_restores_every_physical_and_logical_change", Eq(Snapshot(), beforeRows) && Get(undone, "document.undo_token") == null && Get(undone, "document.redo_token") != null && !B(undone, "document.dirty"), "One undo failed to restore exact fixture values, rows, empty/missing fields and clean state");
            History("redo"); Check("one_redo_restores_exact_joint_edit", Eq(Snapshot(), committed) && Get(Ready(), "document.redo_token") == null, "One redo failed to restore the complete committed batch");
            byte[] authored = Patch(source, changes, pendingBytes), expectedPublished = PublishedBytes(authored, baseline);
            File.WriteAllBytes(Path.Combine(output, "expected-authored-snapshot.map"), authored); File.WriteAllBytes(Path.Combine(output, "expected-published.map"), expectedPublished);
            string savedPath = Path.Combine(output, "ini-authored.map"); Save(savedPath, "ini-authored-save"); byte[] saved = File.ReadAllBytes(savedPath);
            Check("saved_complete_file_matches_independent_bytes", saved.SequenceEqual(expectedPublished), "Saved map differs from independent complete expected bytes, including unknown bytes, duplicate neighbours, comments, whitespace, CRLF, unchanged preview and SHA-1 footer");
            Check("fixture_source_file_remains_unchanged", File.ReadAllBytes(fixturePath).SequenceEqual(source), "Save As changed the original fixture file");
            Open(savedPath, "ini-authored-reopen"); var reopened = Ready(); var reopenedRows = Snapshot(); Write(Path.Combine(output, "reopened-physical-rows.json"), reopenedRows);
            var publishedRows = Rows(expectedPublished); string savedHash = Hash(saved);
            foreach (string section in CustomSections) Check("reopened_exact_bytes_values_and_targets_" + section, Eq(reopenedRows[section], Expected(publishedRows, section, savedHash)), "Reopen changed physical entries, raw values, duplicate/effective semantics or exact new source-line targets: " + section);
            Check("reopened_clean_and_exact_disk_bytes", !B(reopened, "document.dirty") && Get(reopened, "document.undo_token") == null && File.ReadAllBytes(savedPath).SequenceEqual(expectedPublished), "Reopen changed saved bytes or retained stale history");
            Reject("pre_reopen_target_rejected_on_new_baseline", [Physical(originalEdit, Text("old-target"), editBytes)]);
            string resavedPath = Path.Combine(output, "ini-authored-resaved.map"); Save(resavedPath, "ini-authored-resave");
            Check("reopened_resave_exact_complete_file", File.ReadAllBytes(resavedPath).SequenceEqual(expectedPublished), "Saving reopened INI introduced byte drift");
            Check("same_isolated_editor_at_completion", S(Ready(), "instance_id") == S(initial, "instance_id") && A(Tool("editor_list_sessions", new JsonObject()), "sessions").Count() == 1, "Editor instance changed");
            report["byte_observations"] = Obj("baseline_sha256", Hash(baseline), "fixture_sha256", sourceHash, "expected_authored_sha256", Hash(authored), "expected_published_sha256", Hash(expectedPublished), "saved_sha256", savedHash, "resaved_sha256", HashFile(resavedPath));
            report["rejected_batches"] = rejected; report["final_document"] = Required(Ready(), "document").DeepClone(); checks["complete"] = true;
        }
        catch (Exception error) { checks["complete"] = false; report["failure"] = Obj("type", error.GetType().Name, "message", error.Message, "stack", error.StackTrace); Console.Error.WriteLine(error); }
        finally { client?.Dispose(); Write(Path.Combine(output, "calls.json"), Obj("checks", checks, "calls", calls, "sources", ToolSources(Self()))); }
        return Finish(output, report, checks);
    }
    sealed class BridgeClient : IDisposable
    {
        readonly Process process;
        readonly Task<string> stderr;
        readonly StreamWriter wire, journal;
        readonly JsonArray calls;
        readonly string clientId, stderrPath;
        int sequence; bool disposed;
        public BridgeClient(string bridge, string clientId, string output, JsonArray calls, StreamWriter journal)
        {
            this.calls = calls; this.journal = journal; this.clientId = clientId; stderrPath = Path.Combine(output, "primary-bridge-stderr.log");
            wire = new StreamWriter(new FileStream(Path.Combine(output, "primary-stdio.jsonl"), FileMode.CreateNew), new UTF8Encoding(false)) { AutoFlush = true };
            var info = new ProcessStartInfo(bridge) { RedirectStandardInput = true, RedirectStandardOutput = true, RedirectStandardError = true, UseShellExecute = false, CreateNoWindow = true, StandardInputEncoding = new UTF8Encoding(false), StandardOutputEncoding = Encoding.UTF8, StandardErrorEncoding = Encoding.UTF8 };
            info.ArgumentList.Add("--client-id"); info.ArgumentList.Add(clientId);
            process = Process.Start(info) ?? throw new IOException("Official MCP bridge did not start"); stderr = process.StandardError.ReadToEndAsync();
            try { Rpc("initialize", Obj("protocolVersion", "2025-11-25", "capabilities", new JsonObject(), "clientInfo", Obj("name", "map-ini-acceptance", "version", "1"))); Send(Obj("method", "notifications/initialized")); }
            catch { Dispose(); throw; }
        }
        void Log(string direction, JsonNode message) => wire.WriteLine(Obj("direction", direction, "client_id", clientId, "message", message).ToJsonString(Compact));
        void Send(JsonObject message) { message["jsonrpc"] = "2.0"; Log("send", message); process.StandardInput.WriteLine(message.ToJsonString(Compact)); process.StandardInput.Flush(); }
        public JsonNode Rpc(string method, JsonObject parameters)
        {
            int id = ++sequence; Send(Obj("id", id, "method", method, "params", parameters));
            while (true)
            {
                string? line = process.StandardOutput.ReadLineAsync().WaitAsync(TimeSpan.FromSeconds(180)).GetAwaiter().GetResult(); Require(line != null, "MCP bridge exited before responding");
                var response = JsonNode.Parse(line!) ?? throw new InvalidDataException("Empty MCP response"); Log("receive", response);
                if (Get(response, "id") == null) continue;
                Require(I(response, "id") == id && Get(response, "error") == null, response.ToJsonString()); return Required(response, "result").DeepClone();
            }
        }
        public JsonNode Tool(string name, JsonObject input, bool expectedError = false)
        {
            var response = Rpc("tools/call", Obj("name", name, "arguments", input)); var result = Get(response, "structuredContent")?.DeepClone();
            if (result == null)
            {
                string text = S(A(response, "content").First(item => S(item, "type") == "text"), "text");
                try { result = JsonNode.Parse(text); } catch (JsonException) { result = Obj("message", text); }
            }
            Require(result != null, "Empty MCP tool result"); bool error = Get(response, "isError")?.GetValue<bool>() == true || Get(result, "error") != null;
            var evidence = Obj("client_id", clientId, "tool", name, "input", input, "result", result, "is_error", error, "expected_error", expectedError); calls.Add(evidence.DeepClone()); journal.WriteLine(evidence.ToJsonString(Compact));
            Console.WriteLine($"{clientId} {name}: error={error} status={Get(result, "status")}"); Require(error == expectedError, $"{name}: expected error={expectedError}; {result}"); return result!;
        }
        public void Dispose()
        {
            if (disposed) return; disposed = true;
            try { process.StandardInput.Close(); if (!process.WaitForExit(5000)) { process.Kill(true); process.WaitForExit(5000); } File.WriteAllText(stderrPath, stderr.WaitAsync(TimeSpan.FromSeconds(10)).GetAwaiter().GetResult(), new UTF8Encoding(false)); }
            catch (Exception error) { File.WriteAllText(stderrPath, "Bridge cleanup: " + error, new UTF8Encoding(false)); }
            finally { wire.Dispose(); process.Dispose(); }
        }
    }
}
