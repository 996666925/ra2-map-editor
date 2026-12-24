#!/usr/bin/env dotnet
#:property TargetFramework=net10.0
#:property PublishAot=false
#:include lib/Verification.cs
using System.Diagnostics;
using System.Text;
using System.Text.Json.Nodes;
using static V;

return Guard(() => AgentSmoke.Run(args));

// Exercises the public 15-tool protocol through the actual rmcp stdio process.
// Live checks require one disposable editor; this tool never starts or stops it.
static class AgentSmoke
{
    static readonly string[] Tools = [
        "help", "get_editor_state", "query_map", "render_map", "edit_terrain",
        "edit_objects", "edit_region", "edit_map_settings", "edit_mission", "edit_ui",
        "manage_document", "save_or_export", "validate_and_playtest", "editor_view", "wasm_extension"
    ];

    public static int Run(string[] args)
    {
        var cli = new Cli(args,
            "Verify the 15-tool MCP protocol. --protocol-only needs no editor. Live authoring needs --game-dir and one disposable editor with Agent access and isolated LOCALAPPDATA; it creates and saves a test map. Never launches a game.",
            "", "bridge output game-dir client-id instance-id", "protocol-only");
        if (cli.Help) return 0;
        string bridge = cli.Path("bridge", "target/debug/ra2-map-mcp.exe");
        string output = cli.Path("output", "target/agent-smoke-" + DateTime.UtcNow.ToString("yyyyMMdd-HHmmss-fff"));
        Require(File.Exists(bridge), "Build ra2-map-mcp or supply --bridge");
        bool protocolOnly = cli.Has("protocol-only");
        string? game = null;
        if (!protocolOnly)
        {
            Require(cli.Has("game-dir"), "Live authoring requires --game-dir; use --protocol-only for checks without an editor");
            game = cli.Path("game-dir");
            Require(Directory.Exists(game), "Game directory does not exist");
            string? local = Environment.GetEnvironmentVariable("LOCALAPPDATA");
            string normal = Path.Combine(Environment.GetFolderPath(Environment.SpecialFolder.UserProfile), "AppData", "Local");
            Require(!string.IsNullOrWhiteSpace(local) &&
                !string.Equals(Path.GetFullPath(local).TrimEnd('\\', '/'), Path.GetFullPath(normal).TrimEnd('\\', '/'), StringComparison.OrdinalIgnoreCase),
                "Live checks require the disposable editor's isolated LOCALAPPDATA");
        }
        NewDirectory(output);
        var evidence = new JsonArray();
        var checks = new JsonObject();
        var report = Obj("passed", false, "scope", protocolOnly ? "stdio protocol and help; no live editor" : "stdio protocol and disposable-map authoring; no game launched",
            "bridge_sha256", HashFile(bridge), "sources", ToolSources(Self()), "checks", checks);
        report["checks"] = checks;
        using var process = new Process { StartInfo = new ProcessStartInfo(bridge) {
            RedirectStandardInput = true, RedirectStandardOutput = true, RedirectStandardError = true,
            UseShellExecute = false, CreateNoWindow = true,
            StandardInputEncoding = new UTF8Encoding(false), StandardOutputEncoding = Encoding.UTF8,
        }};
        process.StartInfo.ArgumentList.Add("--client-id");
        process.StartInfo.ArgumentList.Add(cli.Text("client-id", "mcp-smoke-" + Guid.NewGuid().ToString("N")));
        Require(process.Start(), "MCP bridge did not start");
        var errors = process.StandardError.ReadToEndAsync();
        int sequence = 0;
        void Check(string name, bool condition)
        {
            checks[name] = condition;
            Require(condition, name);
            Console.WriteLine("PASS " + name);
        }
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
                string? line = process.StandardOutput.ReadLineAsync().WaitAsync(TimeSpan.FromSeconds(90)).GetAwaiter().GetResult();
                Require(line != null, "MCP bridge exited before responding");
                var response = JsonNode.Parse(line!)!;
                if (response["id"] == null) continue;
                Require(I(response, "id") == id, "Unexpected JSON-RPC response ID");
                Require(response["error"] == null, response.ToJsonString());
                return Required(response, "result").DeepClone();
            }
        }
        JsonNode Tool(string name, JsonObject arguments, bool expectError = false)
        {
            var response = Rpc("tools/call", Obj("name", name, "arguments", arguments));
            // Writes can return before the following scene refresh has finished.
            // Only retry the explicit preflight rejection; uncertain writes are never retried.
            var readyDeadline = DateTime.UtcNow.AddSeconds(15);
            while (!expectError && response["structuredContent"]?["error"]?["code"]?.GetValue<string>() == "editor_busy" && DateTime.UtcNow < readyDeadline)
            {
                Thread.Sleep(50);
                response = Rpc("tools/call", Obj("name", name, "arguments", arguments));
            }
            var value = response["structuredContent"]?.DeepClone()
                ?? JsonNode.Parse(S(A(response, "content").First(c => S(c, "type") == "text"), "text"))!;
            Require((response["isError"]?.GetValue<bool>() == true) == expectError, response.ToJsonString());
            foreach (var content in A(response, "content").Where(c => S(c, "type") == "image"))
            {
                byte[] png = Convert.FromBase64String(S(content, "data"));
                Require(png.Length >= 8 && png.AsSpan(0, 8).SequenceEqual(new byte[] {137, 80, 78, 71, 13, 10, 26, 10}), "Invalid PNG image");
                string path = $"{sequence:000}-{name}.png";
                File.WriteAllBytes(Path.Combine(output, path), png);
                value["saved_image"] = path;
            }
            evidence.Add(Obj("tool", name, "arguments", arguments, "result", value));
            return value;
        }
        static JsonArray Rectangle() => new(new JsonArray(100, 100), new JsonArray(102, 102));
        static JsonObject Scope() => Obj("rectangle", Rectangle());
        void WaitReady()
        {
            var deadline = DateTime.UtcNow.AddSeconds(20);
            while (DateTime.UtcNow < deadline)
            {
                var state = Tool("get_editor_state", new JsonObject());
                if (state["busy"] is JsonObject busy && busy.All(p => p.Value?.GetValue<bool>() == false)) return;
                Thread.Sleep(50);
            }
            throw new TimeoutException("Editor did not finish refreshing");
        }
        try
        {
            report["server"] = Rpc("initialize", Obj("protocolVersion", "2025-11-25", "capabilities", new JsonObject(), "clientInfo", Obj("name", "ra2-mcp-smoke", "version", "2")));
            Send(Obj("method", "notifications/initialized"));
            var definitions = A(Rpc("tools/list", new JsonObject()), "tools").ToArray();
            Check("exact_public_tool_catalog", definitions.Length == Tools.Length && definitions.Select(t => S(t, "name")).ToHashSet().SetEquals(Tools));
            int bytes = Encoding.UTF8.GetByteCount(new JsonArray(definitions.Select(t => t.DeepClone()).ToArray()).ToJsonString());
            report["tool_schema_bytes"] = bytes;
            Check("compact_tool_schemas", bytes < 32768);
            Check("overview_without_editor", S(Tool("help", new JsonObject()), "topic") == "overview");
            foreach (string topic in new[] { "terrain", "objects", "region", "settings", "mission", "ui", "document", "files", "query", "view", "composition", "playtest", "extension" })
            {
                var guide = Tool("help", Obj("topic", topic));
                Check("help_" + topic, S(guide, "topic") == topic);
            }
            foreach (var pair in new[] { ("terrain", "plateau"), ("objects", "waypoint"), ("document", "new_blank"), ("files", "save_map"), ("playtest", "playtest_run"), ("extension", "project_build"), ("query", "terrain_catalog"), ("query", "terrain_details"), ("query", "terrain_atlas") })
            {
                var schema = Tool("help", Obj("topic", pair.Item1, "op", pair.Item2));
                Check("schema_" + pair.Item2, schema["schema"] is JsonObject && schema["warning"] == null);
            }
            Check("invalid_arguments_include_schema", Tool("edit_terrain", Obj("op", "plateau", "mode", "invalid"), true)["error"]?["op_schema"] is JsonObject);
            Check("unknown_tools_rejected", S(Tool("unknown_tool", new JsonObject(), true), "error.code") == "unknown_tool");

            if (!protocolOnly)
            {
                var binding = Obj("list_sessions", true);
                if (cli.Has("instance-id")) binding["instance_id"] = cli.Text("instance-id", "");
                var initial = Tool("get_editor_state", binding);
                Check("editor_bound", A(initial, "sessions").Any());
                var created = Tool("manage_document", Obj("op", "new_blank", "directory", game!,
                    "options", Obj("title", "MCP smoke", "theater", "TEMPERATE", "width", 100, "height", 100, "level", 0, "players", 2)));
                Check("new_document_applied", S(created, "status") == "applied");
                Check("diamond_geometry_available", Tool("get_editor_state", new JsonObject())["geometry"] is JsonObject);
                Tool("query_map", Obj("kind", "terrain_materials"));
                var catalog = Tool("query_map", Obj("kind", "terrain_catalog", "view", "materials"));
                string materialRef = S(A(catalog, "items").First(), "material_ref");
                var details = Tool("query_map", Obj("kind", "terrain_details", "reference", materialRef));
                Check("terrain_details_resolve_reference", S(A(details, "items").First(), "usage.operation.op") == "ground");
                foreach (string atlasMode in new[] { "appearance", "geometry" })
                {
                    var atlas = Tool("query_map", Obj("kind", "terrain_atlas", "mode", atlasMode, "references", new JsonArray(materialRef)));
                    Check("terrain_atlas_" + atlasMode, atlas["saved_image"] != null && S(atlas, "mode") == atlasMode);
                }
                var groundPreview = Tool("edit_terrain", Obj("op", "ground", "material_ref", materialRef, "auto_lat", false, "mode", "preview", "scope", Scope()));
                Check("terrain_reference_prepares_preview", groundPreview["preview_id"] != null && !B(groundPreview, "applied"));
                Tool("manage_document", Obj("op", "discard_preview", "preview_id", S(groundPreview, "preview_id")));
                var preview = Tool("edit_terrain", Obj("mode", "preview", "operations", new JsonArray(Obj("op", "height", "mode", "set", "change", Obj("op", "to", "level", 2))), "scope", Scope()));
                string previewId = S(preview, "preview_id");
                Check("preview_retained", S(Tool("manage_document", Obj("op", "preview_status", "preview_id", previewId)), "status") == "ready");
                Check("candidate_png", Tool("render_map", Obj("rectangle", Rectangle(), "preview_id", previewId))["saved_image"] != null);
                Tool("manage_document", Obj("op", "discard_preview", "preview_id", previewId));
                var height = Tool("edit_terrain", Obj("operations", new JsonArray(Obj("op", "height", "mode", "set", "change", Obj("op", "to", "level", 2))), "scope", Scope()));
                Check("terrain_committed", B(height, "applied"));
                Tool("manage_document", Obj("op", "undo"));
                Tool("manage_document", Obj("op", "redo"));
                Tool("edit_region", Obj("op", "copy", "scope", Scope(), "scope_policy", "expand", "anchor", new JsonArray(105, 100), "layers", Obj("terrain", true)));
                Tool("edit_objects", Obj("op", "waypoint", "index", 0, "cell", new JsonArray(100, 100), "scope", Scope(), "scope_policy", "expand", "protection_policy", "allow_mission"));
                Tool("edit_map_settings", Obj("op", "rename", "title", "MCP verified"));
                WaitReady();
                Tool("edit_mission", Obj("op", "graph_state"));
                Tool("edit_ui", Obj("op", "view_state"));
                Tool("editor_view", Obj("op", "view_state"));
                Tool("wasm_extension", Obj("op", "state"));
                var validation = Tool("validate_and_playtest", Obj("op", "validate"));
                Check("validation_report_available", validation["maps"] != null);
                string savedPath = Path.Combine(output, "verified.map");
                var saved = Tool("save_or_export", Obj("op", "save_map", "path", savedPath, "overwrite", "deny"));
                Check("map_published", S(saved, "status") == "complete" && File.Exists(savedPath));
                Tool("manage_document", Obj("op", "close"));
                Tool("manage_document", Obj("op", "open", "directory", game!, "path", savedPath));
                Check("saved_title_roundtrips", S(Tool("get_editor_state", new JsonObject()), "map.title") == "MCP verified");
                Check("all_public_tools_exercised", evidence.Select(e => S(e, "tool")).ToHashSet().IsSupersetOf(Tools));
            }
            report["passed"] = true;
            Console.WriteLine("PASS public MCP verification: " + output);
            return 0;
        }
        finally
        {
            process.StandardInput.Close();
            if (!process.WaitForExit(5000)) process.Kill(entireProcessTree: true);
            File.WriteAllText(Path.Combine(output, "bridge.log"), errors.GetAwaiter().GetResult());
            Write(Path.Combine(output, "report.json"), report);
            Write(Path.Combine(output, "calls.json"), evidence);
        }
    }
}
