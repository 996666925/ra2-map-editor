#!/usr/bin/env dotnet
#:property TargetFramework=net10.0
#:property PublishAot=false
#:include lib/Verification.cs
using System.Diagnostics;
using System.Text;
using System.Text.Json;
using System.Text.Json.Nodes;
using static V;

return Guard(() => ArchiveAcceptance.Run(args));

// Connect to one disposable editor under an isolated LOCALAPPDATA. Start that
// editor with its working directory set to --editor-cwd before running this.
// Only the official bridge child is started/stopped by this script.
static class ArchiveAcceptance
{
    static readonly JsonSerializerOptions Compact = new()
    {
        Encoder = System.Text.Encodings.Web.JavaScriptEncoder.UnsafeRelaxedJsonEscaping
    };

    public static int Run(string[] args)
    {
        var cli = new Cli(args,
            "Verify explicit archive open/reload, source conflicts, Save As and loaded-original bytes through official rmcp. Replaces the disposable editor's map. --editor-cwd must be its actual working directory. --output must be new and on the same volume as --game-dir (read-only MIX hardlinks). Inherit the editor's isolated LOCALAPPDATA.",
            "game-dir editor-cwd", "bridge output client-id");
        if (cli.Help) return 0;
        string output = cli.Path("output", "target/agent-smoke-map-archive");
        string bridge = cli.Path("bridge", "target/debug/ra2-map-mcp.exe");
        string game = cli.Path("game-dir");
        string editorCwd = cli.Path("editor-cwd");
        string clientId = cli.Text("client-id", "archive-" + Guid.NewGuid().ToString("N"));
        Require(OperatingSystem.IsWindows(), "This fixture uses the existing Windows MIX hardlink helper");
        Require(File.Exists(bridge) && Directory.Exists(game) && Directory.Exists(editorCwd), "Provide an existing bridge, game directory and actual editor working directory");
        Require(clientId.Length is > 0 and <= 128, "Use a --client-id with 1..128 characters");
        Require(!Within(output, game) && !Within(editorCwd, game), "Fixture output and editor CWD must be outside the real game directory");
        Require(string.Equals(Path.GetPathRoot(output), Path.GetPathRoot(game), StringComparison.OrdinalIgnoreCase), "Choose --output on the game volume for read-only MIX hardlinks");
        string? local = Environment.GetEnvironmentVariable("LOCALAPPDATA");
        Require(!string.IsNullOrWhiteSpace(local), "Set LOCALAPPDATA to the disposable editor's isolated directory");
        string localRoot = Path.GetFullPath(local!);
        string normalLocal = Path.Combine(Environment.GetFolderPath(Environment.SpecialFolder.UserProfile), "AppData", "Local");
        Require(!SamePath(localRoot, normalLocal), "LOCALAPPDATA must be isolated from the normal Windows profile");
        NewDirectory(output);
        var checks = new JsonObject();
        var calls = new JsonArray();
        var report = Obj("sources", ToolSources(Self()), "bridge", bridge, "bridge_sha256", HashFile(bridge),
            "game_directory", game, "localappdata", localRoot, "editor_cwd_declared", editorCwd, "client_id", clientId);
        using var journal = new StreamWriter(new FileStream(Path.Combine(output, "calls.jsonl"), FileMode.CreateNew), new UTF8Encoding(false)) { AutoFlush = true };
        BridgeClient? client = null;
        var sentinels = new List<string>();
        void Check(string name, bool value, string message)
        {
            checks[name] = value;
            Require(value, message);
        }
        try
        {
            // V.Prepare hardlinks MIX archives and copies loose INI/PAL files.
            // Only our new expandmd slot is ever written or replaced.
            Prepare(game, output);
            string install = Path.Combine(output, "install");
            string archive = Enumerable.Range(0, 100).Reverse()
                .Select(slot => Path.Combine(install, $"expandmd{slot:00}.mix"))
                .FirstOrDefault(path => !File.Exists(path)) ?? throw new InvalidDataException("No free expandmd00..99 fixture slot");
            var realFiles = Directory.GetFiles(game).ToDictionary(path => path,
                path => (Length: new FileInfo(path).Length, Modified: File.GetLastWriteTimeUtc(path)), StringComparer.OrdinalIgnoreCase);
            string member = "acceptance-" + Guid.NewGuid().ToString("N") + ".map";
            string cwdMap = Path.Combine(editorCwd, member), cwdSidecar = cwdMap + ".assets.json";
            byte[] unrelated = Encoding.UTF8.GetBytes("unrelated CWD disk file; must never become the archive's save target\n");
            byte[] malformed = Encoding.UTF8.GetBytes("invalid sidecar JSON; explicit archive input must never read this\n");
            foreach (var (path, bytes) in new[] { (cwdMap, unrelated), (cwdSidecar, malformed) })
            {
                using var file = new FileStream(path, FileMode.CreateNew, FileAccess.Write);
                sentinels.Add(path);
                file.Write(bytes);
            }
            File.WriteAllBytes(Path.Combine(install, member), unrelated);
            report["fixture"] = Obj("directory", install, "archive", archive, "member", member,
                "cwd_disk", cwdMap, "cwd_sidecar", cwdSidecar, "mix_storage", "read-only hardlinks; independent new expansion archive");

            client = new BridgeClient(bridge, clientId, "archive", output, calls, journal);
            JsonNode Tool(string name, JsonObject input, bool error = false) => client.Tool(name, input, error);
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
                    var result = Tool(tool, tool == "editor_job" ? Obj("op", "get", "reference", id) : Obj("plan_id", id));
                    string status = S(result, "status");
                    if (status == expected) return result;
                    Require(status is "preparing" or "validating" or "committing" or "saving" or "queued" or "ready", $"Unexpected {id} status: {result}");
                    Require(timer.Elapsed < TimeSpan.FromSeconds(180), $"Timed out waiting for {id} => {expected}");
                    Thread.Sleep(100);
                }
            }
            JsonNode Document(string id, JsonObject operation, string mode = "preview") => Tool("document_edit",
                Obj("context_id", S(Ready(), "application_context_id"), "request_id", id, "mode", mode, "dirty_policy", "discard", "operation", operation));
            JsonNode Apply(JsonNode plan, string id, string expected = "applied")
            {
                string reference = S(plan, "plan_id");
                Tool("edit_apply", Obj("plan_id", reference, "generation", 1, "request_id", id));
                var result = Await("edit_status", reference, expected);
                Ready();
                return result;
            }
            JsonObject Open() => Obj("op", "open", "directory", install, "path", member, "source", "archive");
            JsonNode FileOperation(string operation, string path, string id, byte[]? expected = null)
            {
                var before = Ready();
                var accepted = Tool("file_prepare", Obj("context_id", S(Context(), "context_ref"), "request_id", id + "-prepare",
                    "operation", Obj("op", operation, "path", path, "overwrite", "deny")));
                string plan = S(accepted, "file_plan_id");
                var ready = Await("editor_job", plan, "ready");
                Require(!File.Exists(path), "File preparation wrote its output");
                if (expected != null)
                    Require(S(ready, "output.source") == "loaded_original" && Eq(Required(ready, "output.source_stamp"), Stamp(expected)), "Loaded-original preparation has the wrong byte source or stamp");
                Tool("file_apply", Obj("file_plan_id", plan, "generation", 1, "request_id", id + "-apply"));
                var complete = Await("editor_job", id + "-apply", "complete");
                Require(File.Exists(path), "File application did not create its output");
                if (expected != null)
                {
                    Require(File.ReadAllBytes(path).SequenceEqual(expected), "Loaded-original export differs from exact loaded bytes");
                    Require(Eq(Ready()["document"], before["document"]), "Loaded-original export changed document history, dirty state or target");
                }
                else Ready();
                return complete;
            }
            void Metadata(JsonNode plan, byte[] bytes, string kind, string? disk = null)
            {
                Require(S(plan, "map.source.kind") == kind && Eq(Required(plan, "map.source_stamp"), Stamp(bytes)), "Candidate source kind or exact byte stamp differs");
                Require(SamePath(S(plan, "map.directory"), install), "Candidate resource directory changed");
                if (kind == "archive")
                    Require(S(plan, "map.source.name") == member && S(plan, "map.source_origin").Contains(Path.GetFileName(archive), StringComparison.OrdinalIgnoreCase) && Field(plan, "map.target") == null, "Archive member, archive origin or target metadata differs");
                else
                    Require(disk != null && SamePath(S(plan, "map.source.path"), disk) && SamePath(S(plan, "map.target"), disk), "Disk reload did not retain its explicit save target");
            }

            Check("one_isolated_editor", A(Tool("editor_list_sessions", new JsonObject()), "sessions").Count() == 1, "Expected exactly one editor in isolated LOCALAPPDATA");
            string instance = S(Ready(), "instance_id");
            var created = Document("archive-new-fixture", Obj("op", "new_blank", "directory", install,
                "options", Obj("title", "Archive source acceptance", "theater", "TEMPERATE", "width", 20, "height", 20, "level", 0, "players", 2)), "apply");
            Await("edit_status", S(created, "plan_id"), "applied");
            Ready();
            string source = Path.Combine(output, "source.map");
            FileOperation("save_map", source, "archive-save-fixture");
            byte[] original = File.ReadAllBytes(source);
            WriteArchive(archive, member, original);
            var baseline = Ready();
            var opened = Document("archive-open", Open());
            var openReady = Await("edit_status", S(opened, "plan_id"), "ready");
            Metadata(openReady, original, "archive");
            Check("archive_preview_preserves_live_document", Eq(Ready()["document"], baseline["document"]), "Archive preview changed the live map");
            report["archive_open_ready"] = openReady.DeepClone();
            Apply(opened, "archive-open-apply");
            var archiveState = Ready();
            Check("explicit_archive_ignores_same_name_cwd_disk_sidecar_and_game_loose", Field(archiveState, "document.target") == null && !B(archiveState, "document.dirty") && S(archiveState, "map.title") == "Archive source acceptance", "Archive open selected loose bytes/sidecar or adopted a disk target");
            FileOperation("export_loaded_original", Path.Combine(output, "original-from-archive.map"), "archive-export-original", original);
            Check("archive_original_exact_bytes", true, "Archive original bytes differ");

            var conflictBaseline = Ready();
            var conflict = Document("archive-conflict-candidate", Open());
            var conflictReady = Await("edit_status", S(conflict, "plan_id"), "ready");
            Metadata(conflictReady, original, "archive");
            byte[] replacement = original.Concat(Encoding.UTF8.GetBytes("\r\n; external archive replacement B\r\n")).ToArray();
            WriteArchive(archive, member, replacement);
            var failed = Apply(conflict, "archive-conflict-apply", "failed");
            Check("changed_archive_candidate_refused_atomically", S(failed, "error_detail").Contains("changed", StringComparison.OrdinalIgnoreCase) && Eq(Ready()["document"], conflictBaseline["document"]), "Changed archive candidate did not fail with unchanged live document");
            FileOperation("export_loaded_original", Path.Combine(output, "original-after-conflict.map"), "archive-conflict-original", original);
            report["conflict"] = failed.DeepClone();

            var reload = Document("archive-reload", Obj("op", "reload"));
            var reloadReady = Await("edit_status", S(reload, "plan_id"), "ready");
            Metadata(reloadReady, replacement, "archive");
            Apply(reload, "archive-reload-apply");
            Check("archive_reload_observes_external_replacement_and_keeps_no_target", Field(Ready(), "document.target") == null, "Archive reload adopted a loose disk target");
            FileOperation("export_loaded_original", Path.Combine(output, "replacement-from-archive.map"), "archive-replacement-original", replacement);
            report["archive_reload_ready"] = reloadReady.DeepClone();

            var edit = Tool("map_settings_edit", Obj("context_id", S(Context(), "context_ref"), "request_id", "archive-unsaved-author", "mode", "apply",
                "operations", new JsonArray(Obj("op", "author", "author", "Unsaved archive acceptance author"))));
            Require(B(edit, "applied") && B(Ready(), "document.dirty"), "Archive edit did not dirty the current map");
            string saved = Path.Combine(output, "saved-as.map");
            FileOperation("save_map", saved, "archive-save-as");
            byte[] savedBytes = File.ReadAllBytes(saved);
            var savedState = Ready();
            Check("save_as_sets_clean_disk_target_with_current_edits", SamePath(S(savedState, "document.target"), saved) && !B(savedState, "document.dirty") && !savedBytes.SequenceEqual(replacement), "Save As did not save current edits and set a clean target");
            FileOperation("export_loaded_original", Path.Combine(output, "original-after-save-as.map"), "archive-save-as-original", replacement);
            Check("save_as_retains_original_archive_bytes", true, "Save As replaced loaded-original bytes");

            byte[] diskReplacement = savedBytes.Concat(Encoding.UTF8.GetBytes("\r\n; external saved disk replacement C\r\n")).ToArray();
            File.WriteAllBytes(saved, diskReplacement);
            WriteArchive(archive, member, original.Concat(Encoding.UTF8.GetBytes("\r\n; different archive replacement D\r\n")).ToArray());
            var diskReload = Document("archive-saved-disk-reload", Obj("op", "reload"));
            var diskReady = Await("edit_status", S(diskReload, "plan_id"), "ready");
            Metadata(diskReady, diskReplacement, "disk", saved);
            Apply(diskReload, "archive-saved-disk-reload-apply");
            FileOperation("export_loaded_original", Path.Combine(output, "original-after-disk-reload.map"), "archive-disk-reload-original", diskReplacement);
            Check("save_as_reload_uses_disk_and_replaces_loaded_original", SamePath(S(Ready(), "document.target"), saved) && !B(Ready(), "document.dirty"), "Saved-map reload did not use clean disk source");
            report["disk_reload_ready"] = diskReady.DeepClone();
            Check("cwd_sentinels_preserved", File.ReadAllBytes(cwdMap).SequenceEqual(unrelated) && File.ReadAllBytes(cwdSidecar).SequenceEqual(malformed), "Workflow wrote unrelated CWD files");
            Check("real_game_directory_metadata_unchanged", Directory.GetFiles(game).Length == realFiles.Count && realFiles.All(pair => File.Exists(pair.Key) && new FileInfo(pair.Key).Length == pair.Value.Length && File.GetLastWriteTimeUtc(pair.Key) == pair.Value.Modified), "Real game directory file metadata changed during the verifier");
            Check("same_single_editor_at_completion", S(Ready(), "instance_id") == instance && A(Tool("editor_list_sessions", new JsonObject()), "sessions").Count() == 1, "Connected editor instance changed");
            report["byte_observations"] = Obj("archive_original_sha256", Hash(original), "archive_replacement_sha256", Hash(replacement), "saved_as_sha256", Hash(savedBytes), "disk_replacement_sha256", Hash(diskReplacement));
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
            client?.Dispose();
            foreach (string path in sentinels)
            {
                try { File.Delete(path); }
                catch (Exception error) { checks["cwd_fixture_cleanup"] = false; report["cleanup_error"] = error.Message; }
            }
            Write(Path.Combine(output, "calls.json"), Obj("checks", checks, "calls", calls, "sources", ToolSources(Self())));
        }
        return Finish(output, report, checks);
    }

    static string NormalPath(string path) => Path.GetFullPath(path).Replace("\\\\?\\", "").TrimEnd('\\', '/');
    static bool SamePath(string left, string right) => string.Equals(NormalPath(left), NormalPath(right), StringComparison.OrdinalIgnoreCase);
    static bool Within(string path, string directory) => SamePath(path, directory) || NormalPath(path).StartsWith(NormalPath(directory) + Path.DirectorySeparatorChar, StringComparison.OrdinalIgnoreCase);
    static JsonObject Stamp(byte[] bytes)
    {
        ulong hash = 0xcbf29ce484222325;
        foreach (byte value in bytes) hash = unchecked((hash ^ value) * 0x100000001b3);
        return Obj("len", (ulong)bytes.Length, "hash", hash);
    }
    static void WriteArchive(string path, string member, byte[] bytes)
    {
        // Match the engine's uppercase Westwood-padded CRC32 MIX member ID.
        var name = Encoding.ASCII.GetBytes(member.ToUpperInvariant()).ToList();
        int residue = name.Count % 4;
        if (residue != 0)
        {
            byte fill = name[name.Count - residue];
            name.Add((byte)residue);
            while (name.Count % 4 != 0) name.Add(fill);
        }
        uint hash = 0xffffffff;
        foreach (byte value in name)
        {
            hash ^= value;
            for (int bit = 0; bit < 8; bit++) hash = (hash >> 1) ^ ((hash & 1) != 0 ? 0xedb88320u : 0u);
        }
        // Windows cannot truncate an mmap'd file. Retain the old backing file.
        if (File.Exists(path)) File.Move(path, path + ".retired-" + Guid.NewGuid().ToString("N"));
        using var file = new BinaryWriter(new FileStream(path, FileMode.CreateNew), Encoding.UTF8);
        file.Write(0u); file.Write((ushort)1); file.Write((uint)bytes.Length);
        file.Write(~hash); file.Write(0u); file.Write((uint)bytes.Length); file.Write(bytes);
    }

    // The transport is the same official bridge client used by the structure verifier.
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
                Rpc("initialize", Obj("protocolVersion", "2025-11-25", "capabilities", new JsonObject(), "clientInfo", Obj("name", "map-archive-acceptance", "version", "1")));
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
