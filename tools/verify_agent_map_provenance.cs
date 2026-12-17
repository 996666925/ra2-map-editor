#!/usr/bin/env dotnet
#:property TargetFramework=net10.0
#:property PublishAot=false
#:include lib/Verification.cs
using System.Diagnostics;
using System.Text;
using System.Text.Json;
using System.Text.Json.Nodes;
using static V;

return Guard(() => ProvenanceAcceptance.Run(args));

// The runner owns one isolated editor; this client owns only its official rmcp bridge.
static class ProvenanceAcceptance
{
    static readonly JsonSerializerOptions Compact = new() { Encoder = System.Text.Encodings.Web.JavaScriptEncoder.UnsafeRelaxedJsonEscaping };
    public static int Run(string[] args)
    {
        var cli = new Cli(args, "Verify actual composition provenance, UTF8 source-page continuations, stale/invalid cursors and independent layer-pack save/reopen using one disposable editor.", "game-dir", "bridge output client-id");
        if (cli.Help) return 0;
        string bridge = cli.Path("bridge", "target/debug/ra2-map-mcp.exe"), game = cli.Path("game-dir"), output = cli.Path("output", "target/agent-smoke-map-provenance");
        string clientId = cli.Text("client-id", "provenance-" + Guid.NewGuid().ToString("N"));
        string local = Environment.GetEnvironmentVariable("LOCALAPPDATA") ?? "";
        Require(local.Length > 0 && !Path.GetFullPath(local).Equals(Path.Combine(Environment.GetFolderPath(Environment.SpecialFolder.UserProfile), "AppData", "Local"), StringComparison.OrdinalIgnoreCase), "Use inherited isolated LOCALAPPDATA");
        NewDirectory(output);
        var report = Obj("sources", ToolSources(Self()), "bridge", bridge, "bridge_sha256", HashFile(bridge), "localappdata", local, "client_id", clientId,
            "layer_pack_format", "embedded independent [YRMapEditorLayersPack]", "standalone_pack_export", false);
        var checks = new JsonObject(); var calls = new JsonArray();
        using var journal = new StreamWriter(new FileStream(Path.Combine(output, "calls.jsonl"), FileMode.CreateNew), new UTF8Encoding(false)) { AutoFlush = true };
        BridgeClient? client = null;
        void Check(string key, bool value, string message) { checks[key] = value; Require(value, message); }
        try
        {
            client = new BridgeClient(bridge, clientId, output, calls, journal);
            JsonNode Tool(string name, JsonObject input, bool error = false) => client.Tool(name, input, error);
            JsonNode State() => Tool("editor_get_state", Obj("capture_context", true));
            JsonNode Ready()
            {
                var timer = Stopwatch.StartNew();
                while (true)
                {
                    var state = State();
                    // An open composition workspace is itself a modal editor surface.
                    if (!B(state, "busy.loading") && !B(state, "busy.assets") && !B(state, "busy.refresh") && !B(state, "busy.saving") && !B(state, "busy.gesture")) return state;
                    Require(timer.Elapsed.TotalSeconds < 180, "Editor did not become idle"); Thread.Sleep(100);
                }
            }
            JsonNode Await(string tool, string id, string status)
            {
                var timer = Stopwatch.StartNew();
                while (true)
                {
                    var row = Tool(tool, tool == "editor_job" ? Obj("op", "get", "reference", id) : Obj("plan_id", id));
                    if (S(row, "status") == status) return row;
                    Require(S(row, "status") is "preparing" or "ready" or "validating" or "committing" or "saving" or "queued", "Unexpected terminal state: " + row);
                    Require(timer.Elapsed.TotalSeconds < 180, "Timed out: " + id); Thread.Sleep(100);
                }
            }
            JsonNode Context() => Tool("editor_get_context", Obj("scope", Obj("kind", "document")));
            JsonNode Read() => Tool("editor_composition_state", new JsonObject());
            JsonNode Edit(string id, JsonObject operation) => Tool("editor_composition_edit", Obj("context_id", S(Read(), "composition_context_id"), "request_id", id, "operation", operation));
            JsonNode CompositionJob(JsonNode accepted)
            {
                string id = S(accepted, "observation.last_job.job_id");
                Await("editor_job", id, "complete"); return Read();
            }
            void Save(string path, string id)
            {
                var plan = Tool("file_prepare", Obj("context_id", S(Context(), "context_ref"), "request_id", id + "-prepare", "operation", Obj("op", "save_map", "path", path, "overwrite", "deny")));
                Await("editor_job", S(plan, "file_plan_id"), "ready");
                Tool("file_apply", Obj("file_plan_id", S(plan, "file_plan_id"), "generation", 1, "request_id", id + "-apply"));
                Await("editor_job", S(plan, "file_plan_id"), "complete"); Ready(); Require(File.Exists(path), "Save did not produce a map");
            }
            JsonArray Layers()
            {
                var layers = new JsonArray();
                for (int offset = 0; ;)
                {
                    var page = Tool("editor_composition_state", Obj("offset", offset, "limit", 2));
                    foreach (var layer in A(page, "layers.items")) layers.Add(layer.DeepClone());
                    if (Get(page, "layers.next_offset") == null) { Require(layers.Count == I(page, "layers.total"), "Layer pagination omitted entries"); return layers; }
                    int next = I(page, "layers.next_offset"); Require(next > offset, "Layer pagination did not advance"); offset = next;
                }
            }
            var reconstructed = new JsonArray();
            void VerifySource(JsonNode layer, string path, string fileHash, long fileLength, string stage)
            {
                var provenance = Required(layer, "provenance");
                Require(S(provenance, "source_sha256").Equals(fileHash, StringComparison.OrdinalIgnoreCase) && N(provenance, "byte_length") == fileLength, "Imported source bytes/hash differ");
                Require(B(provenance, "source_truncated") && S(provenance, "source").Length == 240, "Long source display did not expose truncation");
                string pathHash = Hash(Encoding.UTF8.GetBytes(path));
                Require(S(provenance, "source_content_id") == pathHash && I(provenance, "source_total_utf8_bytes") == Encoding.UTF8.GetByteCount(path), "Path identity or UTF8 length differs");
                Require(S(provenance, "source_read.tool") == "editor_composition_state", "Missing typed source-read instruction");
                var arguments = Required(provenance, "source_read.arguments").DeepClone().AsObject();
                arguments["source_page"]!["limit"] = 127;
                var combined = new StringBuilder(); int pages = 0, offset = 0;
                while (true)
                {
                    var response = Tool("editor_composition_state", arguments);
                    Require(S(response, "effect") == "read_only" && S(response, "undo_policy") == "no_map_history" && Get(response, "state") == null && Get(response, "layers") == null && Get(response, "observation") == null, "Source response mixed in normal workspace/job state");
                    Require(Encoding.UTF8.GetByteCount(response.ToJsonString(Compact)) <= 16384, "Source response exceeds the full envelope budget");
                    var page = Required(response, "source_page"); string text = S(page, "text"); int bytes = Encoding.UTF8.GetByteCount(text);
                    Require(I(page, "offset") == offset && I(page, "utf8_bytes") == bytes && bytes <= 127 && S(page, "offset_units") == "utf8_bytes", "UTF8 source-page accounting differs");
                    Require(S(page, "content_id") == pathHash && S(page, "full_sha256") == pathHash && I(page, "total_utf8_bytes") == Encoding.UTF8.GetByteCount(path), "Source page identity differs");
                    combined.Append(text); offset += bytes; pages++;
                    if (Get(page, "next_offset") == null) { Require(Get(page, "next_arguments") == null, "EOF still has continuation arguments"); break; }
                    Require(I(page, "next_offset") == offset && bytes > 0, "Continuation offset did not exactly advance");
                    // Follow the complete server-provided continuation without reconstructing its shape.
                    arguments = Required(page, "next_arguments").DeepClone().AsObject();
                }
                Require(pages > 1 && combined.ToString() == path && Hash(Encoding.UTF8.GetBytes(combined.ToString())) == pathHash, "Source pages did not reconstruct exact full path");
                reconstructed.Add(Obj("stage", stage, "index", I(layer, "index"), "path", combined.ToString(), "path_sha256", pathHash, "utf8_bytes", offset, "pages", pages, "source_sha256", fileHash, "byte_length", fileLength));
            }
            Check("one_isolated_editor", A(Tool("editor_list_sessions", new JsonObject()), "sessions").Count() == 1, "Expected one isolated editor");
            var initial = Ready();
            var created = Tool("document_edit", Obj("context_id", S(initial, "application_context_id"), "request_id", "provenance-new", "mode", "apply", "dirty_policy", "discard", "operation", Obj("op", "new_blank", "directory", game, "options", Obj("title", "Provenance source fixture", "theater", "TEMPERATE", "width", 20, "height", 20, "level", 0, "players", 2))));
            Await("edit_status", S(created, "plan_id"), "applied"); Ready();
            string original = Path.Combine(output, "original.map"); Save(original, "provenance-original");
            string originalHash = HashFile(original); long originalLength = new FileInfo(original).Length;
            string folder = output;
            for (int part = 0; part < 4; part++) folder = Path.Combine(folder, "中文来源目录" + part + new string('图', 60));
            Directory.CreateDirectory(folder);
            string sourceA = Path.Combine(folder, "来源甲.map"), sourceB = Path.Combine(folder, "来源乙.map");
            File.Copy(original, sourceA); File.Copy(original, sourceB);
            report["original"] = Obj("path", original, "sha256", originalHash, "byte_length", originalLength);
            var baseline = Ready()["document"]!.DeepClone();
            Edit("provenance-begin", Obj("op", "begin"));
            CompositionJob(Edit("provenance-import-many", Obj("op", "import_many", "paths", new JsonArray(sourceA, sourceB, sourceA))));
            var imported = Layers(); Require(imported.Count == 4, "Expected base plus three independent imported layers");
            var paths = new[] { sourceA, sourceB, sourceA };
            var readBefore = Read();
            for (int index = 1; index <= 3; index++) VerifySource(imported[index]!, paths[index - 1], originalHash, originalLength, "imported");
            Check("source_pages_read_only", Eq(Ready()["document"], baseline) && Eq(Read()["state"], readBefore["state"]), "Source queries modified document/history or composition draft");
            Check("all_imports_complete", reconstructed.Count == 3, "Not all imported paths were reconstructed");
            var cursor = Required(imported[1], "provenance.source_read.arguments").DeepClone().AsObject();
            foreach (var invalid in new[] { ("small-limit", "limit", 3L), ("large-limit", "limit", 2049L), ("past-end", "offset", (long)Encoding.UTF8.GetByteCount(sourceA) + 1), ("missing-layer", "layer_index", 999L) })
            {
                var bad = cursor.DeepClone().AsObject(); bad["source_page"]![invalid.Item2] = invalid.Item3;
                Tool("editor_composition_state", bad, true);
            }
            byte[] pathBytes = Encoding.UTF8.GetBytes(sourceA); int chinese = Array.FindIndex(pathBytes, value => value >= 128);
            var badBoundary = cursor.DeepClone().AsObject(); badBoundary["source_page"]!["offset"] = chinese + 1; Tool("editor_composition_state", badBoundary, true);
            var badIdentity = cursor.DeepClone().AsObject(); badIdentity["source_page"]!["content_id"] = new string('0', 64); Tool("editor_composition_state", badIdentity, true);
            Check("invalid_cursors_read_only", Eq(Read()["state"], readBefore["state"]) && Eq(Ready()["document"], baseline), "Invalid cursors changed state");
            Edit("provenance-reorder", Obj("op", "layers", "operations", new JsonArray(Obj("op", "reorder", "index", 1, "to", 2))));
            Tool("editor_composition_state", cursor.DeepClone().AsObject(), true);
            Check("stale_source_index_refused", Eq(Ready()["document"], baseline), "Stale source query edited the document");
            Edit("provenance-order-restore", Obj("op", "layers", "operations", new JsonArray(Obj("op", "reorder", "index", 2, "to", 1))));
            Check("draft_only_until_apply", Eq(Ready()["document"], baseline), "Imports or queries changed the formal document");
            var prepared = CompositionJob(Edit("provenance-preview", Obj("op", "preview")));
            Edit("provenance-apply", Obj("op", "apply", "preparation_id", S(prepared, "state.preparation.preparation_id"))); Ready();
            string composite = Path.Combine(output, "independent-layer-pack.map"); Save(composite, "provenance-composite");
            Check("independent_pack_saved", Encoding.ASCII.GetString(File.ReadAllBytes(composite)).Contains("[YRMapEditorLayersPack]", StringComparison.Ordinal), "Saved map has no independent layer pack");
            string compositeHash = HashFile(composite);
            var opened = Tool("document_edit", Obj("context_id", S(Ready(), "application_context_id"), "request_id", "provenance-reopen", "mode", "apply", "dirty_policy", "discard", "operation", Obj("op", "open", "directory", game, "path", composite)));
            Await("edit_status", S(opened, "plan_id"), "applied"); Ready();
            Edit("provenance-restored-begin", Obj("op", "begin"));
            var restored = Layers(); Require(restored.Count == 4, "Saved independent layers did not reopen");
            var restoredDocument = Ready()["document"]!.DeepClone(); var restoredState = Read()["state"]!.DeepClone();
            for (int index = 1; index <= 3; index++) VerifySource(restored[index]!, paths[index - 1], originalHash, originalLength, "reopened_pack");
            Check("pack_provenance_retained", reconstructed.Count == 6 && Eq(Ready()["document"], restoredDocument) && Eq(Read()["state"], restoredState), "Restored source paths/hash/bytes changed or query wrote state");
            Edit("provenance-restored-cancel", Obj("op", "cancel"));
            Check("restored_workspace_cancel_read_only", Eq(Ready()["document"], restoredDocument), "Cancelling the restored workspace changed the formal document");
            Check("source_and_saved_files_unchanged", HashFile(original) == originalHash && HashFile(sourceA) == originalHash && HashFile(sourceB) == originalHash && HashFile(composite) == compositeHash, "Read-only provenance verification changed an input or saved map");
            report["reconstructed_sources"] = reconstructed; report["saved_map"] = Obj("path", composite, "sha256", compositeHash, "independent_layers", restored.Count);
            checks["complete"] = true;
        }
        catch (Exception error) { checks["complete"] = false; report["failure"] = Obj("type", error.GetType().Name, "message", error.Message, "stack", error.StackTrace); Console.Error.WriteLine(error); }
        finally { client?.Dispose(); Write(Path.Combine(output, "calls.json"), Obj("checks", checks, "calls", calls, "sources", ToolSources(Self()))); }
        return Finish(output, report, checks);
    }

    sealed class BridgeClient : IDisposable
    {
        readonly Process process; readonly Task<string> stderr; readonly StreamWriter wire, journal; readonly JsonArray calls; readonly string output; int sequence;
        public BridgeClient(string bridge, string clientId, string output, JsonArray calls, StreamWriter journal)
        {
            this.output = output; this.calls = calls; this.journal = journal;
            wire = new StreamWriter(new FileStream(Path.Combine(output, "stdio.jsonl"), FileMode.CreateNew), new UTF8Encoding(false)) { AutoFlush = true };
            var info = new ProcessStartInfo(bridge) { RedirectStandardInput = true, RedirectStandardOutput = true, RedirectStandardError = true, UseShellExecute = false, CreateNoWindow = true, StandardInputEncoding = new UTF8Encoding(false), StandardOutputEncoding = Encoding.UTF8, StandardErrorEncoding = Encoding.UTF8 };
            info.ArgumentList.Add("--client-id"); info.ArgumentList.Add(clientId);
            process = Process.Start(info) ?? throw new IOException("Official rmcp bridge did not start"); stderr = process.StandardError.ReadToEndAsync();
            try { Rpc("initialize", Obj("protocolVersion", "2025-11-25", "capabilities", new JsonObject(), "clientInfo", Obj("name", "map-provenance-acceptance", "version", "1"))); Send(Obj("method", "notifications/initialized")); }
            catch { Dispose(); throw; }
        }
        void Send(JsonObject message) { message["jsonrpc"] = "2.0"; wire.WriteLine(Obj("direction", "send", "message", message).ToJsonString(Compact)); process.StandardInput.WriteLine(message.ToJsonString(Compact)); process.StandardInput.Flush(); }
        public JsonNode Rpc(string method, JsonObject parameters)
        {
            int id = ++sequence; Send(Obj("id", id, "method", method, "params", parameters));
            while (true)
            {
                string? line = process.StandardOutput.ReadLineAsync().WaitAsync(TimeSpan.FromSeconds(180)).GetAwaiter().GetResult(); Require(line != null, "MCP bridge exited");
                var response = JsonNode.Parse(line!)!; wire.WriteLine(Obj("direction", "receive", "message", response).ToJsonString(Compact));
                if (Get(response, "id") == null) continue;
                Require(I(response, "id") == id && Get(response, "error") == null, response.ToJsonString()); return Required(response, "result").DeepClone();
            }
        }
        public JsonNode Tool(string name, JsonObject input, bool expectedError)
        {
            var response = Rpc("tools/call", Obj("name", name, "arguments", input));
            var result = Get(response, "structuredContent")?.DeepClone();
            if (result == null) { string text = S(A(response, "content").First(item => S(item, "type") == "text"), "text"); try { result = JsonNode.Parse(text); } catch (JsonException) { result = Obj("message", text); } }
            Require(result != null, "Empty MCP tool result"); bool error = Get(response, "isError")?.GetValue<bool>() == true || Get(result, "error") != null;
            var evidence = Obj("tool", name, "input", input, "result", result, "is_error", error, "expected_error", expectedError); calls.Add(evidence.DeepClone()); journal.WriteLine(evidence.ToJsonString(Compact));
            Console.WriteLine($"{name}: error={error} status={Get(result, "status")}"); Require(error == expectedError, $"{name}: expected error={expectedError}; {result}"); return result!;
        }
        public void Dispose()
        {
            try { process.StandardInput.Close(); if (!process.WaitForExit(5000)) { process.Kill(true); process.WaitForExit(5000); } File.WriteAllText(Path.Combine(output, "bridge-stderr.log"), stderr.WaitAsync(TimeSpan.FromSeconds(10)).GetAwaiter().GetResult()); }
            finally { wire.Dispose(); process.Dispose(); }
        }
    }
}
