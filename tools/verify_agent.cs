#!/usr/bin/env dotnet
#:property TargetFramework=net10.0
#:property PublishAot=false
#:include lib/Verification.cs
using System.Diagnostics;
using System.Text;
using System.Text.Json.Nodes;
using static V;

return V.Guard(() => AgentSmoke.Run(args));

// Protocol test driver for the real rmcp executable and a running disposable editor.
// Agent/model evaluation belongs to an external harness; this verifies deterministic invariants.
static class AgentSmoke
{
    public static int Run(string[] args)
    {
        var cli = new Cli(args, "Exercise the real MCP bridge against one running editor on a disposable map. Enable Agent access first.", "", "bridge output game-dir client-id", "jobs-only geometry-only random-only continuations-only exports-only symmetry-only selection-only tool-parameters-only materials-only region-options-only clipboard-only terrain-options-only interaction-only tunnel-draft-only mission-graph-only graph-navigation-only");
        if (cli.Help) return 0;
        var output = cli.Path("output", "target/agent-smoke");
        Directory.CreateDirectory(output);
        using var process = new Process { StartInfo = new ProcessStartInfo(cli.Path("bridge", "target/debug/ra2-map-mcp.exe")) {
            RedirectStandardInput = true, RedirectStandardOutput = true, RedirectStandardError = true,
            UseShellExecute = false, CreateNoWindow = true, StandardOutputEncoding = Encoding.UTF8,
        }};
        var clientId=cli.Text("client-id","runtime-smoke-"+Guid.NewGuid().ToString("N"));
        process.StartInfo.ArgumentList.Add("--client-id"); process.StartInfo.ArgumentList.Add(clientId);
        Require(process.Start(), "Bridge did not start");
        var errors = process.StandardError.ReadToEndAsync();
        var sequence = 0;
        var evidence = new JsonArray();
        void Send(JsonObject message) { message["jsonrpc"] = "2.0"; process.StandardInput.WriteLine(message.ToJsonString()); process.StandardInput.Flush(); }
        var replies=new Dictionary<int,JsonNode>();
        JsonNode AwaitResponse(int id)
        {
            if(replies.Remove(id,out var retained))return retained;
            while(true) {
                var line=process.StandardOutput.ReadLineAsync().WaitAsync(TimeSpan.FromSeconds(45)).GetAwaiter().GetResult();
                Require(line!=null,"MCP server exited");var response=JsonNode.Parse(line!)!;
                if(response["id"]==null)continue;
                var received=response["id"]!.GetValue<int>();Require(response["error"]==null,response.ToJsonString());var result=response["result"]!.DeepClone();
                if(received==id)return result;replies.Add(received,result);
            }
        }
        JsonNode Rpc(string method, JsonObject parameters)
        {
            var id=++sequence;Send(Obj("id",id,"method",method,"params",parameters));return AwaitResponse(id);
        }
        JsonNode Tool(string name, JsonObject arguments)
        {
            var deadline=Stopwatch.StartNew();
            JsonNode response;
            do {
                response = Rpc("tools/call", Obj("name", name, "arguments", arguments));
                if(response["structuredContent"]?["error"]?["code"]?.GetValue<string>()!="editor_busy") break;
                Thread.Sleep(100);
            } while(deadline.Elapsed < TimeSpan.FromSeconds(20));
            Require(response["isError"]?.GetValue<bool>() != true, response.ToJsonString());
            var value = response["structuredContent"]?.DeepClone() ?? JsonNode.Parse(response["content"]!.AsArray().First(c => S(c, "type") == "text")!["text"]!.GetValue<string>())!;
            foreach (var content in response["content"]!.AsArray()) {
                if (S(content, "type") != "image") continue;
                var png = Convert.FromBase64String(S(content, "data"));
                Require(png.AsSpan(0, 8).SequenceEqual(new byte[] {137,80,78,71,13,10,26,10}), "Invalid PNG");
                var path = $"{sequence:00}-{name}.png"; File.WriteAllBytes(Path.Combine(output, path), png); value["saved_image"] = path;
            }
            evidence.Add(Obj("tool", name, "result", value.DeepClone()));
            Console.WriteLine($"{name}: applied={value["applied"]} placed={value["placed"]} image={value["preview_status"]}");
            return value;
        }
        JsonNode Undo(JsonNode context) => Tool("history_step", Obj("context_ref", S(context,"context_ref"), "direction", "undo", "expected_token", S(context,"undo_token")));
        JsonNode AwaitPlan(string tool, string field, string id, string expected)
        {
            var watch=Stopwatch.StartNew();
            do {
                var state=tool=="editor_job"?Tool(tool,Obj("op","get","reference",id)):Tool(tool,Obj(field,id));
                var status=S(state,"status");
                if(status==expected)return state;
                Require(status is "preparing" or "validating" or "committing" or "saving" or "ready",state.ToJsonString());
                Thread.Sleep(100);
            }while(watch.Elapsed<TimeSpan.FromSeconds(90));
            throw new TimeoutException($"{id} did not reach {expected}");
        }
        try {
            var initialized = Rpc("initialize", Obj("protocolVersion", "2025-11-25", "capabilities", new JsonObject(), "clientInfo", Obj("name", "ra2-runtime-smoke", "version", "1")));
            Send(Obj("method", "notifications/initialized"));
            var definitions = Rpc("tools/list", new JsonObject())["tools"]!.AsArray();
            foreach (var name in new[]{"editor_get_context","history_step","editor_get_state","editor_capabilities","objects_edit","terrain_edit","region_edit","map_settings_edit","mission_edit","map_ui_edit","editor_query","document_edit","map_structure_edit","editor_image","file_prepare","file_apply","editor_job"})
                Require(definitions.Any(t => S(t,"name")==name), $"Missing tool {name}");
            var discovery=Stopwatch.StartNew();
            JsonArray sessions;
            do {
                sessions=Tool("editor_list_sessions",new JsonObject())["sessions"]!.AsArray();
                if(sessions.Count>0)break;
                Thread.Sleep(100);
            }while(discovery.Elapsed<TimeSpan.FromSeconds(15));
            Require(sessions.Count == 1, "Use a single disposable editor");
            if(cli.Has("receipt-request")) {
                Require(cli.Has("client-id"),"Persistent receipt inspection requires the original --client-id");
                var receipt=Tool("editor_job",Obj("op","get","reference",cli.Text("receipt-request","")));
                Require(S(receipt,"status")=="file_published"&&B(receipt,"applied")&&S(receipt,"scene_status")=="reopen_or_refresh_after_restart","Resource file receipt did not survive editor restart");
                evidence.Insert(0,Obj("server",initialized,"client_id",clientId,"sources",ToolSources(Self())));
                Console.WriteLine("PASS: actual editor restart retained the resource file receipt without reapplying it");
                return 0;
            }
            if(cli.Has("graph-navigation-only")) {
                JsonNode NavState()=>Tool("editor_mission_graph_state",new JsonObject());
                JsonObject NavArgs(JsonNode baseline,string id,JsonNode op)=>Obj("context_id",S(baseline,"graph_context_id"),"request_id",id,"operation",op);
                JsonNode NavEdit(string id,JsonNode op)=>Tool("editor_mission_graph_edit",NavArgs(NavState(),id,op));
                var navDocument=Tool("editor_get_state",new JsonObject())["document"]!.DeepClone();var navInitial=NavState();Require(!B(navInitial,"state.window_open"),"Start with closed task window");
                var navSnapshot=S(navInitial,"state.snapshot_id");var navEdges=Tool("editor_mission_graph_state",Obj("edges",Obj("snapshot_id",navSnapshot,"offset",0,"limit",10)));var navEdge=A(navEdges,"edges_page.items").First(e=>I(e,"source.row")==1&&Get(e,"source.event")?.GetValue<bool>()==false);var navEdgeRef=Obj("snapshot_id",navSnapshot,"index",I(navEdge,"index"));
                NavEdit("nav-show",Obj("op","show"));var navShown=NavState();Require(B(navShown,"state.window_open")&&B(navShown,"state.graph_page_open")&&B(navShown,"state.workspace.document_current"),"Actual Graph page did not survive UI initialization");
                var navOpenArgs=NavArgs(navShown,"nav-variable",Obj("op","open_definition","node",Obj("kind","variable","id","7")));var navOpenReceipt=Tool("editor_mission_graph_edit",navOpenArgs.DeepClone().AsObject());var navVariable=NavState();Require(S(navVariable,"state.workspace.definition.kind")=="Variable"&&S(navVariable,"state.workspace.definition.id")=="7"&&B(navVariable,"state.workspace.back_available"),"Variable form not opened");
                var navLocateArgs=NavArgs(navVariable,"nav-source",Obj("op","locate_source","edge",navEdgeRef));var navLocateReceipt=Tool("editor_mission_graph_edit",navLocateArgs.DeepClone().AsObject());var navLocated=NavState();Require(S(navLocated,"state.workspace.definition.kind")=="Trigger"&&S(navLocated,"state.workspace.definition.id")=="GRAPH_A"&&S(navLocated,"state.workspace.section")=="Actions"&&I(navLocated,"state.workspace.instruction_rows.1")==1,"Actual source row not selected");
                Require(JsonNode.DeepEquals(Tool("editor_mission_graph_edit",navOpenArgs),navOpenReceipt)&&JsonNode.DeepEquals(NavState()["state"],navLocated["state"]),"Old exact open retry navigated away from source");
                void NavReject(JsonObject arguments,string name){var rejected=Rpc("tools/call",Obj("name","editor_mission_graph_edit","arguments",arguments));Require(B(rejected,"isError"),"Invalid navigation accepted");evidence.Add(Obj("tool",name,"result",rejected));Require(JsonNode.DeepEquals(NavState()["state"],navLocated["state"]),"Rejected navigation changed workspace");}
                NavReject(NavArgs(navVariable,"nav-stale",Obj("op","hide")),"navigation_stale_expected_error");NavReject(NavArgs(navLocated,"nav-bad-edge",Obj("op","locate_source","edge",Obj("snapshot_id","old","index",0))),"navigation_edge_expected_error");
                NavEdit("nav-back",Obj("op","back"));Require(S(NavState(),"state.workspace.definition.kind")=="Variable"&&S(NavState(),"state.workspace.definition.id")=="7","Real navigation back failed");
                NavEdit("nav-show-again",Obj("op","show"));Require(B(NavState(),"state.graph_page_open")&&!B(NavState(),"state.workspace.dirty"),"Variable to Graph left invalid form");
                NavEdit("nav-trigger",Obj("op","open_definition","node",Obj("kind","trigger","id","GRAPH_B")));Require(S(NavState(),"state.workspace.section")=="Events"&&S(NavState(),"state.workspace.definition.id")=="GRAPH_B","Open definition stayed on Graph");
                NavEdit("nav-hide",Obj("op","hide"));Require(!B(NavState(),"state.window_open"),"Task hide failed");
                Require(JsonNode.DeepEquals(Tool("editor_get_state",new JsonObject())["document"],navDocument),"Task navigation changed map/history/application");Console.WriteLine("PASS: actual Graph initialization, definitions/source row/back/show/hide, exact old retry, stale/edge rejection, unchanged map history/application");return 0;
            }
            if(cli.Has("mission-graph-only")) {
                JsonNode Graph()=>Tool("editor_mission_graph_state",new JsonObject());
                JsonObject GraphArgs(JsonNode baseline,string id,JsonNode operation)=>Obj("context_id",S(baseline,"graph_context_id"),"request_id",id,"operation",operation);
                JsonNode GraphEdit(JsonNode baseline,string id,JsonNode operation)=>Tool("editor_mission_graph_edit",GraphArgs(baseline,id,operation));
                var graphDocument=Tool("editor_get_state",new JsonObject())["document"]!.DeepClone();

                var graphInitial=Graph();Require(S(graphInitial,"state.query")==""&&Get(graphInitial,"state.focus")==null&&Get(graphInitial,"state.selected")==null&&S(graphInitial,"state.direction")=="both"&&!B(graphInitial,"state.window_open"),"Start with closed default graph");
                var graphSet=GraphEdit(graphInitial,"graph-camera-set",Obj("op","camera_set","zoom",0.5,"pan_points",new JsonArray(20,30)));
                var graphBeforePan=Graph();Require(Get(graphBeforePan,"state.camera.zoom")!.GetValue<double>()==0.5,"Actual graph camera set failed");
                var graphPanArgs=GraphArgs(graphBeforePan,"graph-pan",Obj("op","pan","delta_points",new JsonArray(10,-5)));
                var graphPanReceipt=Tool("editor_mission_graph_edit",graphPanArgs.DeepClone().AsObject());var graphPanned=Graph();
                Require(JsonNode.DeepEquals(Get(graphPanned,"state.camera.pan_points"),new JsonArray(30,25)),"Actual graph pan failed");
                Require(JsonNode.DeepEquals(Tool("editor_mission_graph_edit",graphPanArgs),graphPanReceipt)&&JsonNode.DeepEquals(Graph()["state"],graphPanned["state"]),"Exact graph retry applied twice");
                void RejectGraph(JsonNode baseline,string id,JsonNode operation){var rejected=Rpc("tools/call",Obj("name","editor_mission_graph_edit","arguments",GraphArgs(baseline,id,operation)));Require(B(rejected,"isError"),"Invalid graph edit accepted");evidence.Add(Obj("tool","graph_expected_error","request_id",id,"result",rejected));Require(JsonNode.DeepEquals(Graph()["state"],graphPanned["state"]),"Rejected graph edit changed state");}
                RejectGraph(graphBeforePan,"graph-stale",Obj("op","pan","delta_points",new JsonArray(1,1)));
                RejectGraph(graphPanned,"graph-invalid-page",Obj("op","page","node_page",9999,"edge_page",0));
                var graphZoomed=GraphEdit(Graph(),"graph-zoom",Obj("op","zoom","factor",2,"anchor_points",new JsonArray(100,100)));var graphAfterZoom=Graph();
                Require(Get(graphAfterZoom,"state.camera.zoom")!.GetValue<double>()==1&&JsonNode.DeepEquals(Get(graphAfterZoom,"state.camera.pan_points"),new JsonArray(-40,-50)),"Graph zoom anchor drifted");
                GraphEdit(Graph(),"graph-search",Obj("op","search","query","No such graph fixture"));var graphSearched=Graph();Require(S(graphSearched,"state.query")=="No such graph fixture"&&I(graphSearched,"state.gui_page.nodes")==0,"Graph search failed");
                var graphStalePage=Rpc("tools/call",Obj("name","editor_mission_graph_state","arguments",Obj("nodes",Obj("snapshot_id",S(graphInitial,"state.snapshot_id"),"offset",0,"limit",5))));Require(B(graphStalePage,"isError"),"Old graph page accepted");evidence.Add(Obj("tool","graph_page_expected_error","result",graphStalePage));
                GraphEdit(Graph(),"graph-direction",Obj("op","direction","direction","upstream"));Require(S(Graph(),"state.direction")=="upstream","Graph direction failed");
                GraphEdit(Graph(),"graph-reset",Obj("op","reset"));var graphReset=Graph();Require(S(graphReset,"state.snapshot_id")==S(graphInitial,"state.snapshot_id")&&B(graphReset,"state.camera.fit")&&B(graphReset,"state.camera.reset_pending"),"Graph logical reset failed");
                var graphPages=Tool("editor_mission_graph_state",Obj("nodes",Obj("snapshot_id",S(graphReset,"state.snapshot_id"),"offset",0,"limit",5),"edges",Obj("snapshot_id",S(graphReset,"state.snapshot_id"),"offset",0,"limit",5)));
                Require(Get(graphPages,"nodes_page.items") is JsonArray&&Get(graphPages,"edges_page.items") is JsonArray&&Encoding.UTF8.GetByteCount(graphPages.ToJsonString())<7168,"Graph pages incomplete or too large");
                GraphEdit(Graph(),"graph-one",Obj("op","one_to_one"));Require(Get(Graph(),"state.camera.zoom")!.GetValue<double>()==1,"Graph actual size failed");
                GraphEdit(Graph(),"graph-layout",Obj("op","auto_layout"));Require(B(Graph(),"state.camera.fit"),"Graph layout failed");
                GraphEdit(Graph(),"graph-camera-restore",Obj("op","camera_set","zoom",Get(graphInitial,"state.camera.zoom")!.DeepClone(),"pan_points",Get(graphInitial,"state.camera.pan_points")!.DeepClone()));
                GraphEdit(Graph(),"graph-final-reset",Obj("op","reset"));Require(JsonNode.DeepEquals(Graph()["state"],graphInitial["state"]),"Graph state not fully restored");
                Require(JsonNode.DeepEquals(Tool("editor_get_state",new JsonObject())["document"],graphDocument),"Graph changed application/document/history");
                Console.WriteLine("PASS: actual shared graph camera/search/direction/pages, exact retry, stale/invalid atomicity and unchanged document/application/history");return 0;
            }
            if(cli.Has("tunnel-draft-only")) {
                JsonNode View()=>Tool("editor_map_view_state",new JsonObject());
                JsonNode Edit(JsonNode view,string id,params JsonNode[] ops)=>Tool("editor_map_view_edit",Obj("context_id",S(view,"view_context_id"),"request_id",id,"operations",new JsonArray(ops)));
                JsonObject Tunnel(string op,params object?[] fields) {var value=Obj(fields);value["op"]=op;return Obj("op","tunnel","operation",value);}
                var initial=View();Require(!B(initial,"state.interaction.active")&&S(initial,"state.tool_id")=="select","Use idle disposable editor");
                var document=Tool("editor_get_state",new JsonObject())["document"]!.DeepClone();
                var configuration=initial["state"]!["tunnel"]!["configuration"]!.DeepClone().AsObject();configuration["auto_art"]=false;configuration["art"]=Obj("mode","auto");
                var draftArguments=Obj("context_id",S(initial,"view_context_id"),"request_id","tunnel-draft-set","operations",new JsonArray(Obj("op","tool","tool","tunnel"),Tunnel("configuration","configuration",configuration),Tunnel("path","points",new JsonArray(new JsonArray(20,20),new JsonArray(23,20)),"exit_facing",7)));
                var result=Tool("editor_map_view_edit",draftArguments.DeepClone().AsObject());Require(JsonNode.DeepEquals(Tool("editor_map_view_edit",draftArguments),result),"Tunnel draft retry mismatch");var draft=View();
                Require(JsonNode.DeepEquals(draft["state"]!["tunnel"]!["draft"]!["path"],new JsonArray(new JsonArray(20,20),new JsonArray(21,20),new JsonArray(22,20),new JsonArray(23,20)))&&I(draft,"state.tunnel.draft.exit_facing")==7&&B(draft,"state.tunnel.draft.path_valid"),"Actual interpolated tunnel draft mismatch");
                void Reject(string id,params JsonNode[] ops){var rejected=Rpc("tools/call",Obj("name","editor_map_view_edit","arguments",Obj("context_id",S(draft,"view_context_id"),"request_id",id,"operations",new JsonArray(ops))));Require(B(rejected,"isError")&&JsonNode.DeepEquals(View()["state"],draft["state"]),"Rejected tunnel draft changed state");}
                Reject("tunnel-draft-new-blocked",Tunnel("new"));Reject("tunnel-draft-invalid-path",Tunnel("path","points",new JsonArray(new JsonArray(20,20),new JsonArray(65535,65535)),"exit_facing",1));Reject("tunnel-draft-invalid-family",Tunnel("configuration","configuration",Obj("auto_art",true,"art",Obj("mode","family","id",65535))));
                Edit(draft,"tunnel-draft-append",Tunnel("append","points",new JsonArray(new JsonArray(23,22))),Tunnel("truncate","keep",3));var shortened=View();Require(JsonNode.DeepEquals(shortened["state"]!["tunnel"]!["draft"]!["path"],new JsonArray(new JsonArray(20,20),new JsonArray(21,20),new JsonArray(22,20))),"Append/truncate did not use actual GUI path");
                Edit(shortened,"tunnel-draft-empty",Tunnel("path","points",new JsonArray(),"exit_facing",2));var empty=View();Require(!B(empty,"state.tunnel.draft.path_valid")&&empty["state"]!["tunnel"]!["draft"]!["path"]!.AsArray().Count==0,"Empty draft must be present but incomplete");
                Edit(empty,"tunnel-draft-cancel",Obj("op","cancel_interaction"));var idle=View();Edit(idle,"tunnel-draft-restore",Tunnel("configuration","configuration",initial["state"]!["tunnel"]!["configuration"]!.DeepClone()));Require(JsonNode.DeepEquals(View()["state"],initial["state"]),"Full tunnel view restore failed");Require(JsonNode.DeepEquals(Tool("editor_get_state",new JsonObject())["document"],document),"Tunnel draft changed document/history");
                evidence.Insert(0,Obj("server",initialized,"client_id",clientId,"sources",ToolSources(Self())));Console.WriteLine("PASS: actual GUI tunnel path/configuration, interpolation, retry, atomic rejection, append/truncate and full restore");return 0;
            }
            if(cli.Has("interaction-only")) {
                JsonNode View()=>Tool("editor_map_view_state",new JsonObject());
                JsonObject Arguments(JsonNode view,string id,params JsonNode[] ops)=>Obj("context_id",S(view,"view_context_id"),"request_id",id,"operations",new JsonArray(ops));
                JsonNode Edit(JsonNode view,string id,params JsonNode[] ops)=>Tool("editor_map_view_edit",Arguments(view,id,ops));
                var initial=View();Require(!B(initial,"state.interaction.active")&&S(initial,"state.tool_id")=="select","Use idle disposable editor");
                var document=Tool("editor_get_state",new JsonObject())["document"]!.DeepClone();
                Edit(initial,"interaction-idle",Obj("op","cancel_interaction"));Require(JsonNode.DeepEquals(View()["state"],initial["state"]),"Idle cancellation changed state");
                Edit(initial,"interaction-tunnel1",Obj("op","tool","tool","tunnel"));var draft=View();Require(B(draft,"state.interaction.active")&&I(draft,"state.interaction.tunnel.points")==0,"Actual GUI tunnel draft missing");
                var cancel=Arguments(draft,"interaction-cancel1",Obj("op","cancel_interaction"));var result=Tool("editor_map_view_edit",cancel.DeepClone().AsObject());
                Require(S(result,"effect")=="interaction_cancel"&&S(result,"undo_policy")=="no_committed_history"&&B(result,"rollback_pending_only"),"Cancellation effect contract missing");
                var idle=View();Require(JsonNode.DeepEquals(idle["state"],initial["state"]),"First cancellation did not restore view");
                Edit(idle,"interaction-tunnel2",Obj("op","tool","tool","tunnel"));var second=View();Require(S(second,"state.interaction.tunnel.id")!=S(draft,"state.interaction.tunnel.id"),"Equal new draft reused identity");
                Require(JsonNode.DeepEquals(Tool("editor_map_view_edit",cancel),result),"Exact cancellation retry mismatch");Require(JsonNode.DeepEquals(View()["state"],second["state"]),"Old cancellation replay cancelled new draft");
                var stale=Rpc("tools/call",Obj("name","editor_map_view_edit","arguments",Arguments(initial,"interaction-stale",Obj("op","cancel_interaction"))));Require(B(stale,"isError"),"Stale cancellation was accepted");Require(JsonNode.DeepEquals(View()["state"],second["state"]),"Stale cancellation changed draft");
                var mixed=Rpc("tools/call",Obj("name","editor_map_view_edit","arguments",Arguments(second,"interaction-mixed",Obj("op","cancel_interaction"),Obj("op","camera_pan","delta_world",new JsonArray(10,20)))));Require(B(mixed,"isError"),"Mixed cancellation was accepted");Require(JsonNode.DeepEquals(View()["state"],second["state"]),"Mixed cancellation changed draft");
                Edit(second,"interaction-cancel2",Obj("op","cancel_interaction"));Require(JsonNode.DeepEquals(View()["state"],initial["state"]),"Full interaction restore failed");Require(JsonNode.DeepEquals(Tool("editor_get_state",new JsonObject())["document"],document),"Interaction changed document/history");
                evidence.Insert(0,Obj("server",initialized,"client_id",clientId,"sources",ToolSources(Self())));Console.WriteLine("PASS: actual GUI tunnel cancellation, idle no-op, retry preserving new draft, stale/mixed rejection and history restore");return 0;
            }
            if(cli.Has("terrain-options-only")) {
                JsonNode View()=>Tool("editor_map_view_state",new JsonObject());
                JsonNode Edit(JsonNode view,string id,params JsonNode[] ops)=>Tool("editor_map_view_edit",Obj("context_id",S(view,"view_context_id"),"request_id",id,"operations",new JsonArray(ops)));
                var initial=View();var document=Tool("editor_get_state",new JsonObject())["document"]!.DeepClone();var config=initial["state"]!["terrain_options"]!.DeepClone().AsObject();
                config["bridge_kind"]="low_concrete";config["bridge_repair_huts"]=true;config["cliff_high_side"]="right";config["cliff_repair_base"]=123;config["cliff_brush_width"]=17;config["shore_brush_width"]=29;config["plateau_cut_method"]="two_point";config["cut_side"]="right";config["cut_height"]=Obj("mode","fixed","level",126);
                var styles=initial["state"]!["supported_road_styles"]!.AsArray();if(styles.Count>0)config["road_style"]=styles.Last()!.DeepClone();
                var terrainArguments=Obj("context_id",S(initial,"view_context_id"),"request_id","terrain-options-set","operations",new JsonArray(Obj("op","terrain_options","configuration",config)));
                var result=Tool("editor_map_view_edit",terrainArguments.DeepClone().AsObject());Require(JsonNode.DeepEquals(Tool("editor_map_view_edit",terrainArguments),result),"Terrain configuration retry mismatch");var terrainView=View();Require(JsonNode.DeepEquals(terrainView["state"]!["terrain_options"],config),"Actual terrain configuration mismatch");Require(S(terrainView,"state.tool_id")==S(initial,"state.tool_id"),"Preferences activated a tool");
                var bad=Rpc("tools/call",Obj("name","editor_map_view_edit","arguments",Obj("context_id",S(terrainView,"view_context_id"),"request_id","terrain-options-invalid","operations",new JsonArray(Obj("op","terrain_options","configuration",initial["state"]!["terrain_options"]!.DeepClone()),Obj("op","camera_focus_cell","cell",new JsonArray(65535,65535))))));Require(B(bad,"isError")&&JsonNode.DeepEquals(View()["state"],terrainView["state"]),"Invalid batch changed terrain preferences");
                bad=Rpc("tools/call",Obj("name","editor_map_view_edit","arguments",Obj("context_id",S(terrainView,"view_context_id"),"request_id","terrain-options-height-invalid","operations",new JsonArray(Obj("op","tool_parameters","parameters",Obj("template_height",Obj("mode","fixed","level",124))),Obj("op","terrain_mode","mode","plateau")))));Require(B(bad,"isError")&&JsonNode.DeepEquals(View()["state"],terrainView["state"]),"Invalid plateau height was not atomic");
                Edit(terrainView,"terrain-options-cliff",Obj("op","tool_parameters","parameters",Obj("template_height",Obj("mode","fixed","level",127))),Obj("op","terrain_mode","mode","cliff_polyline"));terrainView=View();Require(S(terrainView,"state.terrain_mode")=="cliff_polyline"&&I(terrainView,"state.tool_parameters.template_height.level")==127,"Cliff polyline must retain height 127");
                Edit(terrainView,"terrain-options-restore",Obj("op","terrain_options","configuration",initial["state"]!["terrain_options"]!.DeepClone()),Obj("op","tool_parameters","parameters",initial["state"]!["tool_parameters"]!.DeepClone()),Obj("op","terrain_mode","mode",S(initial,"state.terrain_mode")),Obj("op","tool","tool",S(initial,"state.tool_id")));Require(JsonNode.DeepEquals(View()["state"],initial["state"]),"Full terrain view restore failed");Require(JsonNode.DeepEquals(Tool("editor_get_state",new JsonObject())["document"],document),"Terrain preferences changed document/history");
                evidence.Insert(0,Obj("server",initialized,"client_id",clientId,"sources",ToolSources(Self())));Console.WriteLine("PASS: actual specialized terrain preferences, independent sizes, retry, height validation and full history restore");return 0;
            }
            if(cli.Has("clipboard-only")) {
                JsonNode View()=>Tool("editor_map_view_state",new JsonObject());
                JsonNode Edit(JsonNode view,string id,params JsonNode[] ops)=>Tool("editor_map_view_edit",Obj("context_id",S(view,"view_context_id"),"request_id",id,"operations",new JsonArray(ops)));
                var initial=View();Require(!B(initial,"state.clipboard.present"),"Use disposable editor with empty clipboard");
                var document=Tool("editor_get_state",new JsonObject())["document"]!.DeepClone();
                var copy=Obj("context_id",S(initial,"view_context_id"),"request_id","clipboard-copy","operations",new JsonArray(Obj("op","selection_cells","action","replace","cells",new JsonArray(new JsonArray(20,20),new JsonArray(21,20))),Obj("op","clipboard_copy"),Obj("op","tool","tool","paste")));
                var set=Tool("editor_map_view_edit",copy.DeepClone().AsObject());Require(JsonNode.DeepEquals(set,Tool("editor_map_view_edit",copy)),"Exact clipboard retry mismatch");
                var copied=View();Require(B(copied,"state.clipboard.present")&&S(copied,"state.tool_id")=="paste"&&I(copied,"state.clipboard.cells")==2,"Copy then Paste handoff failed");
                var content=S(copied,"state.clipboard.content_id");var text=new StringBuilder();var offset=0;
                do {
                    var page=Tool("editor_map_view_state",Obj("clipboard",Obj("content_id",content,"offset",offset,"limit",97)));
                    Require(JsonNode.DeepEquals(page["state"],copied["state"]),"Page modified view state");text.Append(S(page,"clipboard_page.text"));
                    if(page["clipboard_page"]!["next_offset"]==null)break;offset=I(page,"clipboard_page.next_offset");
                }while(true);
                var raw=text.ToString();Require(Convert.ToHexString(System.Security.Cryptography.SHA256.HashData(Encoding.UTF8.GetBytes(raw))).Equals(content,StringComparison.OrdinalIgnoreCase),"Exact page SHA mismatch");
                void Reject(string tool,JsonObject args) {var result=Rpc("tools/call",Obj("name",tool,"arguments",args));Require(B(result,"isError"),"Expected atomic rejection");Require(JsonNode.DeepEquals(View()["state"],copied["state"]),"Rejected request changed state");}
                Reject("editor_map_view_edit",Obj("context_id",S(copied,"view_context_id"),"request_id","clipboard-invalid-clear","operations",new JsonArray(Obj("op","clipboard_clear"))));
                Reject("editor_map_view_edit",Obj("context_id",S(copied,"view_context_id"),"request_id","clipboard-invalid-import","operations",new JsonArray(Obj("op","clipboard_import","text","RA2MAP_REGION_V1\nbroken"))));
                Reject("editor_map_view_state",Obj("clipboard",Obj("content_id","wrong","offset",0,"limit",97)));
                Edit(copied,"clipboard-clear",Obj("op","tool","tool","select"),Obj("op","clipboard_clear"));var cleared=View();Require(!B(cleared,"state.clipboard.present"),"Clear failed");
                Edit(cleared,"clipboard-import",Obj("op","clipboard_import","text",raw),Obj("op","tool","tool","paste"));var imported=View();Require(JsonNode.DeepEquals(imported["state"],copied["state"]),"Exact text import failed");
                var restore=new JsonArray(Obj("op","tool","tool","select"),Obj("op","clipboard_clear"),Obj("op","selection_clear","target","all"));
                if(initial["state"]!["selection"]!["cells"] is JsonArray cells&&cells.Count>0)restore.Add(Obj("op","selection_cells","action","replace","cells",cells.DeepClone()));
                if(initial["state"]!["selection"]!["object_id"] is JsonValue selected)restore.Add(Obj("op","selection_object","object_id",selected.DeepClone()));
                restore.Add(Obj("op","tool","tool",S(initial,"state.tool_id")));
                Tool("editor_map_view_edit",Obj("context_id",S(imported,"view_context_id"),"request_id","clipboard-restore","operations",restore));
                Require(JsonNode.DeepEquals(View()["state"],initial["state"]),"Full clipboard/view restore failed");Require(JsonNode.DeepEquals(Tool("editor_get_state",new JsonObject())["document"],document),"Clipboard changed document history");
                evidence.Insert(0,Obj("server",initialized,"client_id",clientId,"sources",ToolSources(Self())));Console.WriteLine("PASS: real GUI clipboard handoff, exact paging/import/retry, atomic rejection and history preservation");return 0;
            }
            if(cli.Has("region-options-only")) {
                JsonNode View()=>Tool("editor_map_view_state",new JsonObject());
                JsonNode Edit(JsonNode view,string id,params JsonNode[] ops)=>Tool("editor_map_view_edit",Obj("context_id",S(view,"view_context_id"),"request_id",id,"operations",new JsonArray(ops)));
                var initial=View();var document=Tool("editor_get_state",new JsonObject())["document"]!.DeepClone();
                var layers=Obj("terrain",true,"overlays",true,"structures",true,"units",true,"infantry",true,"aircraft",true,"trees",true,"smudges",true,"waypoints",true,"cell_tags",true);
                var configuration=Obj("layers",layers,"custom",true,"selection_action","subtract");
                var arguments=Obj("context_id",S(initial,"view_context_id"),"request_id","region-options-set","operations",new JsonArray(Obj("op","region_options","configuration",configuration),Obj("op","display","option","objects","enabled",false),Obj("op","display","option","overlays","enabled",false),Obj("op","display","option","waypoints","enabled",false),Obj("op","display","option","task_labels","enabled",false)));
                var set=Tool("editor_map_view_edit",arguments.DeepClone().AsObject());Require(JsonNode.DeepEquals(Tool("editor_map_view_edit",arguments),set),"Region preferences retry mismatch");
                var view=View();Require(JsonNode.DeepEquals(view["state"]!["region_options"],configuration),"Actual GUI region preferences mismatch");
                var effective=layers.DeepClone().AsObject();foreach(var pair in effective.ToArray())effective[pair.Key]=pair.Key=="terrain";
                Require(JsonNode.DeepEquals(view["state"]!["effective_region_layers"],effective),"Hidden layer filtering did not preserve only terrain");
                var clear=configuration.DeepClone();clear["custom"]=false;
                var bad=Rpc("tools/call",Obj("name","editor_map_view_edit","arguments",Obj("context_id",S(view,"view_context_id"),"request_id","region-options-invalid","operations",new JsonArray(Obj("op","region_options","configuration",clear),Obj("op","camera_focus_cell","cell",new JsonArray(65535,65535))))));
                Require(bad["isError"]?.GetValue<bool>()==true,bad.ToJsonString());evidence.Add(Obj("tool","editor_map_view_edit_expected_error","result",bad));Require(JsonNode.DeepEquals(View()["state"],view["state"]),"Invalid batch partly changed preferences");
                view=View();Edit(view,"region-options-reveal",Obj("op","display","option","objects","enabled",true),Obj("op","display","option","overlays","enabled",true),Obj("op","display","option","waypoints","enabled",true),Obj("op","display","option","task_labels","enabled",true));view=View();Require(JsonNode.DeepEquals(view["state"]!["effective_region_layers"],layers),"Showing layers did not restore retained checkboxes");
                var none=configuration.DeepClone();foreach(var pair in none["layers"]!.AsObject().ToArray())none["layers"]![pair.Key]=false;none["custom"]=false;none["selection_action"]="add";
                Edit(view,"region-options-none",Obj("op","region_options","configuration",none));view=View();Require(JsonNode.DeepEquals(view["state"]!["region_options"],none)&&JsonNode.DeepEquals(view["state"]!["effective_region_layers"],none["layers"]),"Empty participant layers should be allowed");
                Require(JsonNode.DeepEquals(view["state"]!["selection"],initial["state"]!["selection"]),"Region preferences altered existing selection");
                var restore=new JsonArray(Obj("op","region_options","configuration",initial["state"]!["region_options"]!.DeepClone()));foreach(var key in new[]{"objects","overlays","waypoints","task_labels"})restore.Add(Obj("op","display","option",key,"enabled",B(initial,"state.display."+key)));
                Tool("editor_map_view_edit",Obj("context_id",S(view,"view_context_id"),"request_id","region-options-restore","operations",restore));Require(JsonNode.DeepEquals(View()["state"],initial["state"]),"Full region preferences/view restore mismatch");Require(JsonNode.DeepEquals(Tool("editor_get_state",new JsonObject())["document"],document),"Region preferences edited document/history");
                evidence.Insert(0,Obj("server",initialized,"client_id",clientId,"tool_count",definitions.Count,"tool_schema_bytes",Encoding.UTF8.GetByteCount(definitions.ToJsonString()),"sources",ToolSources(Self())));Console.WriteLine("PASS: actual GUI region defaults and all ten layers, hidden effective filtering, empty layers, exact retry, atomic rejection, unchanged selection/document and full restore");return 0;
            }
            if(cli.Has("materials-only")) {
                JsonNode View()=>Tool("editor_map_view_state",new JsonObject());
                JsonNode Edit(JsonNode view,string id,params JsonNode[] ops)=>Tool("editor_map_view_edit",Obj("context_id",S(view,"view_context_id"),"request_id",id,"operations",new JsonArray(ops)));
                var initial=View();var document=Tool("editor_get_state",Obj("capture_context",true));
                JsonNode Query(string kind,params object?[] filter) {var q=Obj("kind",kind);for(var i=0;i<filter.Length;i+=2)q[(string)filter[i]!]=JsonValue.Create(filter[i+1]);return Tool("editor_query",Obj("context_id",S(document,"context.context_ref"),"query",q,"limit",100));}
                var materialObjects=Query("object_types","section","Units");var tank=A(materialObjects,"items").First(o=>B(o,"renderable"))!;
                var overlays=Query("overlay_types");var overlay=A(overlays,"items").First(o=>B(o,"writable")&&A(o,"prepared_frames").Any())!;
                var terrains=Query("terrain_templates");var terrain=A(terrains,"items").First(o=>B(o,"can_fill"))!;
                JsonNode Terrain(JsonNode value,bool subtiles)=>Obj("op","terrain_material","tile_id",I(value,"tile_id"),"variant",I(value,"variant"),"subtile",I(value,"subtile"),"subtiles",subtiles);
                var view=initial;
                var arguments=Obj("context_id",S(view,"view_context_id"),"request_id","materials-object","operations",new JsonArray(Obj("op","object_material","section",S(tank,"section"),"type_id",S(tank,"type_id")),Obj("op","placement_owner","owner","Special")));
                var set=Tool("editor_map_view_edit",arguments.DeepClone().AsObject());Require(JsonNode.DeepEquals(Tool("editor_map_view_edit",arguments),set),"Material exact retry mismatch");
                view=View();Require(S(view,"state.tool_id")=="place"&&S(view,"state.materials.object.type_id")==S(tank,"type_id")&&S(view,"state.materials.owner")=="Special","Object material/owner GUI mismatch");
                void Reject(JsonNode badArgs) {var before=View();var bad=Rpc("tools/call",Obj("name","editor_map_view_edit","arguments",badArgs));Require(bad["isError"]?.GetValue<bool>()==true,bad.ToJsonString());evidence.Add(Obj("tool","editor_map_view_edit_expected_error","result",bad));Require(JsonNode.DeepEquals(before["state"],View()["state"]),"Rejected material changed actual GUI state");}
                Reject(Obj("context_id",S(view,"view_context_id"),"request_id","materials-invalid","operations",new JsonArray(Obj("op","placement_owner","owner","Neutral"),Obj("op","object_material","section","Units","type_id","__MISSING_AGENT_MATERIAL__"))));
                view=View();Edit(view,"materials-overlay-reset",Obj("op","tool_parameters","parameters",Obj("overlay_frame",17)),Obj("op","overlay_material","type_id",S(overlay,"type_id")));
                view=View();Require(S(view,"state.tool_id")=="overlay"&&I(view,"state.tool_parameters.overlay_frame")==0&&S(view,"state.materials.overlay.type_id")==S(overlay,"type_id"),"Overlay selection did not reset earlier frame");
                Edit(view,"materials-overlay-frame",Obj("op","overlay_material","type_id",S(overlay,"type_id")),Obj("op","tool_parameters","parameters",Obj("overlay_frame",I(view,"state.tool_parameter_limits.overlay_frame_max"))));
                view=View();Require(I(view,"state.tool_parameters.overlay_frame")==I(view,"state.tool_parameter_limits.overlay_frame_max"),"Selected overlay frame maximum mismatch");
                if(I(view,"state.tool_parameter_limits.overlay_frame_max")<255)Reject(Obj("context_id",S(view,"view_context_id"),"request_id","materials-frame-invalid","operations",new JsonArray(Obj("op","overlay_material","type_id",S(overlay,"type_id")),Obj("op","tool_parameters","parameters",Obj("overlay_frame",I(view,"state.tool_parameter_limits.overlay_frame_max")+1)))));
                view=View();Edit(view,"materials-subtile",Terrain(terrain,true));view=View();Require(S(view,"state.terrain_mode")=="subtile"&&B(view,"state.materials.subtiles"),"Subtile material mode mismatch");
                Edit(view,"materials-fill",Obj("op","terrain_mode","mode","fill"),Terrain(terrain,false));view=View();Require(S(view,"state.terrain_mode")=="fill"&&I(view,"state.materials.terrain.tile_id")==I(terrain,"tile_id"),"Fill selection was not retained");
                Edit(view,"materials-template",Obj("op","terrain_mode","mode","template"),Terrain(terrain,false));view=View();Require(S(view,"state.terrain_mode")=="template"&&!B(view,"state.materials.subtiles"),"Template material mode mismatch");
                var stale=initial;Reject(Obj("context_id",S(stale,"view_context_id"),"request_id","materials-stale","operations",new JsonArray(Obj("op","placement_owner","owner","Neutral"))));
                view=View();var original=initial["state"]!;var originalTerrain=original["materials"]!["terrain"]!;
                Edit(view,"materials-restore",Obj("op","object_material","section",S(original,"materials.object.section"),"type_id",S(original,"materials.object.type_id")),Obj("op","placement_owner","owner",S(original,"materials.owner")),Obj("op","overlay_material","type_id",S(original,"materials.overlay.type_id")),Terrain(originalTerrain,B(original,"materials.subtiles")),Obj("op","tool_parameters","parameters",original["tool_parameters"]!.DeepClone()),Obj("op","terrain_mode","mode",S(original,"terrain_mode")),Obj("op","tool","tool",S(original,"tool_id")));
                Require(JsonNode.DeepEquals(View()["state"],initial["state"]),"Full material/view state did not restore");Require(JsonNode.DeepEquals(Tool("editor_get_state",new JsonObject())["document"],document["document"]),"Material selection edited document/history");
                evidence.Insert(0,Obj("server",initialized,"client_id",clientId,"tool_count",definitions.Count,"tool_schema_bytes",Encoding.UTF8.GetByteCount(definitions.ToJsonString()),"sources",ToolSources(Self())));
                Console.WriteLine("PASS: actual catalog material/owner handoff, sequential frame reset, exact retry, atomic rejection, stale context and full GUI/document restore");return 0;
            }
            if(cli.Has("tool-parameters-only")) {
                JsonNode View()=>Tool("editor_map_view_state",new JsonObject());
                JsonNode Edit(JsonNode view,string id,params JsonNode[] operations)=>Tool("editor_map_view_edit",Obj("context_id",S(view,"view_context_id"),"request_id",id,"operations",new JsonArray(operations)));
                var initial=View();Require(B(initial,"state.available"),"Open a disposable editable map first");
                var document=Tool("editor_get_state",new JsonObject())["document"]!.DeepClone();
                var args1=Obj("context_id",S(initial,"view_context_id"),"request_id","tool-params-set","operations",new JsonArray(Obj("op","tool_parameters","parameters",Obj("brush_size",7,"erase_brush_size",11,"fill_brush_size",13,"fill_style","brush","height_target",90,"template_height",Obj("mode","fixed","level",19)))));
                var changed=Tool("editor_map_view_edit",args1.DeepClone().AsObject());Require(JsonNode.DeepEquals(Tool("editor_map_view_edit",args1),changed),"Parameter retry changed receipt");
                var view=View();var p=view["state"]!["tool_parameters"]!;
                Require(I(p,"brush_size")==7&&I(p,"erase_brush_size")==11&&I(p,"fill_brush_size")==13&&I(p,"height_target")==90&&I(p,"template_height.level")==19,"Actual GUI parameters mismatch");
                var bad=Rpc("tools/call",Obj("name","editor_map_view_edit","arguments",Obj("context_id",S(view,"view_context_id"),"request_id","tool-params-invalid","operations",new JsonArray(Obj("op","terrain_mode","mode","raise"),Obj("op","tool_parameters","parameters",Obj("smooth_heights",true,"height_absolute",true))))));
                Require(bad["isError"]?.GetValue<bool>()==true,"Invalid smooth height accepted");evidence.Add(Obj("tool","tool-params-expected-rejection","result",bad));Require(JsonNode.DeepEquals(View()["state"],view["state"]),"Invalid parameter batch partially applied");
                Edit(view,"tool-params-inactive",Obj("op","terrain_mode","mode","raise"),Obj("op","tool_parameters","parameters",Obj("smooth_heights",false,"height_absolute",true)));
                view=View();Require(S(view,"state.terrain_mode")=="raise"&&I(view,"state.tool_parameters.height_target")==90,"Inactive height was clamped");
                Edit(view,"tool-params-picking",Obj("op","terrain_mode","mode","height_fill"));view=View();Require(B(view,"state.height_picking"),"Height fill did not use GUI picking activation");
                Edit(view,"tool-params-picking-order1",Obj("op","terrain_mode","mode","template"),Obj("op","terrain_mode","mode","height_fill"),Obj("op","tool_parameters","parameters",Obj("flatten_level",3)));view=View();Require(!B(view,"state.height_picking"),"Explicit height after activation did not end picking");
                Edit(view,"tool-params-picking-order2",Obj("op","terrain_mode","mode","template"),Obj("op","tool_parameters","parameters",Obj("flatten_level",4)),Obj("op","terrain_mode","mode","height_fill"));view=View();Require(B(view,"state.height_picking"),"Activation after explicit height did not begin picking");
                Edit(view,"tool-params-template",Obj("op","terrain_mode","mode","template"),Obj("op","tool_parameters","parameters",Obj("template_height",Obj("mode","follow_ground"))));view=View();Require(!B(view,"state.height_picking")&&S(view,"state.tool_parameters.template_height.mode")=="follow_ground","Template follow/picking mismatch");
                Edit(view,"tool-params-restore",Obj("op","tool_parameters","parameters",initial["state"]!["tool_parameters"]!.DeepClone()),Obj("op","terrain_mode","mode",S(initial,"state.terrain_mode")),Obj("op","tool","tool",S(initial,"state.tool_id")));
                Require(JsonNode.DeepEquals(View()["state"],initial["state"]),"Full parameter/tool state did not restore");Require(JsonNode.DeepEquals(Tool("editor_get_state",new JsonObject())["document"],document),"Tool preferences edited document/history");
                evidence.Insert(0,Obj("server",initialized,"client_id",clientId,"tool_count",definitions.Count,"tool_schema_bytes",Encoding.UTF8.GetByteCount(definitions.ToJsonString()),"sources",ToolSources(Self())));
                Console.WriteLine("PASS: actual GUI parameter roundtrip, independent brush sizes, latent height, atomic rejection, exact retry, sequential mode/picking side effects and unchanged document");return 0;
            }
            if(cli.Has("selection-only")) {
                Require(cli.Has("game-dir"),"Selection handoff requires real resources");
                var state=Tool("editor_get_state",Obj("capture_context",true));
                var created=Tool("document_edit",Obj("context_id",S(state,"application_context_id"),"request_id","selection-new","mode","apply","dirty_policy","discard","operation",Obj("op","new_blank","directory",cli.Path("game-dir",""),"options",Obj("title","Selection runtime","theater","TEMPERATE","width",32,"height",32,"level",0,"players",2))));
                AwaitPlan("editor_job","reference",S(created,"plan_id"),"applied");
                JsonNode View()=>Tool("editor_map_view_state",new JsonObject());
                JsonNode Edit(JsonNode context,string request,params JsonNode[] ops)=>Tool("editor_map_view_edit",Obj("context_id",S(context,"view_context_id"),"request_id",request,"operations",new JsonArray(ops)));
                var initial=Tool("editor_get_state",new JsonObject());
                var view=View();
                var arguments=Obj("context_id",S(view,"view_context_id"),"request_id","selection-set","operations",new JsonArray(Obj("op","selection_cells","action","replace","cells",new JsonArray(new JsonArray(32,30),new JsonArray(32,32))),Obj("op","tool","tool","region")));
                var set=Tool("editor_map_view_edit",arguments.DeepClone().AsObject());
                Require(JsonNode.DeepEquals(Tool("editor_map_view_edit",arguments),set),"Selection retry did not retain exact receipt");
                view=View();Require(I(view,"state.selection.cells.0.0")==32&&A(view,"state.selection.cells").Count()==2&&S(view,"state.tool_id")=="region","Actual GUI selection/tool mismatch");
                var frozen=Tool("editor_get_context",Obj("scope",Obj("kind","selection")));
                Require(I(frozen,"scope.count")==2,"GUI selection was not captured");
                void Reject(JsonNode context,string id,params JsonNode[] ops) {
                    var bad=Rpc("tools/call",Obj("name","editor_map_view_edit","arguments",Obj("context_id",S(context,"view_context_id"),"request_id",id,"operations",new JsonArray(ops))));
                    Require(bad["isError"]?.GetValue<bool>()==true,"Invalid view edit accepted");evidence.Add(Obj("tool","selection-expected-rejection","result",bad));
                }
                Reject(view,"selection-invalid",Obj("op","selection_clear","target","all"),Obj("op","tool","tool","paste"));
                Require(JsonNode.DeepEquals(View()["state"],view["state"]),"Invalid batch partially changed selection");
                var changed=Edit(view,"selection-change",Obj("op","selection_cells","action","replace","cells",new JsonArray(new JsonArray(30,32))),Obj("op","tool","tool","select"));
                Reject(view,"selection-stale",Obj("op","tool","tool","terrain"));
                var inspected=Tool("map_inspect",Obj("context_ref",S(frozen,"context_ref")));
                var frozenCells=A(inspected,"items").Where(item=>item["terrain"]!=null).Select(item=>item["cell"]!.DeepClone()).ToArray();
                Require(JsonNode.DeepEquals(new JsonArray(frozenCells),frozen["scope"]!["cells"]),"Frozen context followed the new GUI selection");
                var query=Tool("editor_query",Obj("context_id",S(frozen,"context_ref"),"query",Obj("kind","objects","section","Waypoints")));
                var id=S(query["items"]!.AsArray().First()!,"object_id");
                view=View();Edit(view,"selection-object",Obj("op","selection_object","object_id",id),Obj("op","tool","tool","move"));
                view=View();Require(S(view,"state.selection.object_id")==id&&S(view,"state.tool_id")=="move","Object move tool handoff mismatch");
                Reject(view,"selection-final-prerequisite",Obj("op","selection_clear","target","object"));
                Require(JsonNode.DeepEquals(View()["state"],view["state"]),"Clearing required object partially applied");
                Edit(view,"selection-rectangle",Obj("op","tool","tool","region"),Obj("op","selection_rect","action","replace","min",new JsonArray(31,30),"max",new JsonArray(33,32)),Obj("op","selection_cells","action","subtract","cells",new JsonArray(new JsonArray(32,30))));
                view=View();Require(A(view,"state.selection.cells").Count()==8&&view["state"]!["selection"]!["object_id"]==null,"Rectangle/subtract selection mismatch");
                Edit(view,"selection-clear",Obj("op","tool","tool","select"),Obj("op","selection_clear","target","all"));
                var final=Tool("editor_get_state",new JsonObject());
                Require(JsonNode.DeepEquals(initial["document"],final["document"]),"Selection changed document/history/dirty");
                Require(A(View(),"state.selection.cells").Count()==0,"Clear selection failed");
                evidence.Insert(0,Obj("server",initialized,"client_id",clientId,"tool_count",definitions.Count,"tool_schema_bytes",Encoding.UTF8.GetByteCount(definitions.ToJsonString()),"sources",ToolSources(Self())));
                Console.WriteLine("PASS: GUI selection/tool handoff, atomic prerequisite rejection, exact retry, stale view, frozen scope and unchanged document");
                return 0;
            }
            if(cli.Has("symmetry-only")) {
                Require(cli.Has("game-dir"),"Symmetry requires real resources");var game=cli.Path("game-dir","");
                JsonNode State()=>Tool("editor_get_state",Obj("capture_context",true));
                JsonNode Context()=>Tool("editor_get_context",Obj("scope",Obj("cells",new JsonArray(new JsonArray(32,30),new JsonArray(32,32)))));
                JsonNode Objects(JsonNode context,JsonNode? candidate=null) {
                    var args=Obj("context_id",context.DeepClone(),"query",Obj("kind","objects","section","Waypoints"));if(candidate!=null)args["candidate"]=candidate.DeepClone();return Tool("editor_query",args);
                }
                var initial=State();
                var created=Tool("document_edit",Obj("context_id",S(initial,"application_context_id"),"request_id","symmetry-new","mode","apply","dirty_policy","discard","operation",Obj("op","new_blank","directory",game,"options",Obj("title","Symmetry runtime","theater","TEMPERATE","width",32,"height",32,"level",0,"players",2))));
                AwaitPlan("editor_job","reference",S(created,"plan_id"),"applied");
                var view=Tool("editor_map_view_state",new JsonObject());var originalConfig=view["state"]!["symmetry"]!.DeepClone();var baseline=State();
                var config=Obj("mode","horizontal","horizontal_offset",-3,"vertical_offset",4);
                var viewArgs=Obj("context_id",S(view,"view_context_id"),"request_id","symmetry-config","operations",new JsonArray(Obj("op","symmetry","configuration",config.DeepClone())));
                var changed=Tool("editor_map_view_edit",viewArgs.DeepClone().AsObject());
                Require(JsonNode.DeepEquals(Tool("editor_map_view_edit",viewArgs),changed),"Symmetry retry changed receipt");
                var actual=Tool("editor_map_view_state",new JsonObject());Require(JsonNode.DeepEquals(actual["state"]!["symmetry"],config),"Actual GUI config mismatch");
                var bad=Rpc("tools/call",Obj("name","editor_map_view_edit","arguments",Obj("context_id",S(actual,"view_context_id"),"request_id","symmetry-invalid-config","operations",new JsonArray(Obj("op","symmetry","configuration",Obj("mode","off","horizontal_offset",0,"vertical_offset",0)),Obj("op","symmetry","configuration",Obj("mode","vertical","horizontal_offset",32,"vertical_offset",0))))));
                Require(bad["isError"]?.GetValue<bool>()==true,"Invalid symmetry config accepted");evidence.Add(Obj("tool","symmetry-config-rejection","result",bad));
                Require(JsonNode.DeepEquals(Tool("editor_map_view_state",new JsonObject())["state"],actual["state"]),"Invalid config partially applied");
                Require(JsonNode.DeepEquals(State()["document"],baseline["document"]),"Configuration changed document/history");
                var restored=Tool("editor_map_view_edit",Obj("context_id",S(actual,"view_context_id"),"request_id","symmetry-config-restore","operations",new JsonArray(Obj("op","symmetry","configuration",originalConfig))));
                var c=Context();
                var seeded=Tool("objects_edit",Obj("context_id",S(c,"context_ref"),"request_id","symmetry-source","mode","apply","operations",new JsonArray(Obj("op","waypoint","index",200,"cell",new JsonArray(32,30)),Obj("op","waypoint","index",201,"cell",new JsonArray(32,32)))));
                c=Context();var before=Objects(c["context_ref"]!);baseline=State();
                var mapping=Tool("editor_query",Obj("context_id",S(c,"context_ref"),"query",Obj("kind","symmetry_mapping","axis","vertical","offset",0,"cells",new JsonArray(new JsonArray(32,30),new JsonArray(32,32),new JsonArray(0,0)))));
                Require(JsonNode.DeepEquals(mapping["items"]![0]!["target"],new JsonArray(30,32))&&B(mapping,"items.1.on_axis")&&!B(mapping,"items.2.available"),"Incorrect logical reflection");
                var mirrorArgs=Obj("context_id",S(c,"context_ref"),"request_id","symmetry-strict","mode","preview","operations",new JsonArray(Obj("op","mirror","axis","vertical","offset",0,"layers",Obj("waypoints",true))));
                var strict=Rpc("tools/call",Obj("name","region_edit","arguments",mirrorArgs.DeepClone()));Require(strict["isError"]?.GetValue<bool>()==true,"Mirror escaped strict scope");evidence.Add(Obj("tool","symmetry-scope-rejection","result",strict));
                mirrorArgs["request_id"]="symmetry-preview";mirrorArgs["scope_policy"]="expand";mirrorArgs["protection_policy"]="allow_mission";
                var plan=Tool("region_edit",mirrorArgs);var identity=Obj("plan_id",S(plan,"plan_id"),"generation",1);
                var expected=Objects(c["context_ref"]!,identity);Require(I(expected,"total")==I(before,"total")+1,"Mirror duplicated axis waypoint or omitted copy");
                var imageQuery=plan["image_query"]!; var candidateImage=Tool(S(imageQuery,"tool"),imageQuery["arguments"]!.DeepClone().AsObject());
                Require(S(candidateImage,"preview_status")=="ready"&&candidateImage["saved_image"]!=null,"Candidate image was not rendered");
                Require(JsonNode.DeepEquals(State()["document"],baseline["document"]),"Preview changed document");
                var symmetryApplyArgs=Obj("plan_id",S(plan,"plan_id"),"generation",1,"request_id","symmetry-publish");var symmetryApplied=Tool("edit_apply",symmetryApplyArgs.DeepClone().AsObject());var symmetryRetried=Tool("edit_apply",symmetryApplyArgs);
                JsonNode Receipt(JsonNode value) {var copy=value.DeepClone().AsObject();copy.Remove("saved_image");copy.Remove("image_available");copy.Remove("image_hint");if(copy["image"] is JsonObject img)img.Remove("data");return copy;}
                Require(JsonNode.DeepEquals(Receipt(symmetryRetried),Receipt(symmetryApplied)),"Mirror apply retry changed transaction receipt");
                Require(JsonNode.DeepEquals(Objects(symmetryApplied["context"]!["context_ref"]!)["items"],expected["items"]),"Published result differs from preview");
                var symmetryUndone=Undo(symmetryApplied["context"]!);Require(JsonNode.DeepEquals(Objects(symmetryUndone["context_ref"]!)["items"],before["items"]),"One undo did not restore source");
                var symmetryRedone=Tool("history_step",Obj("context_ref",S(symmetryUndone,"context_ref"),"direction","redo","expected_token",S(symmetryUndone,"redo_token")));
                Require(JsonNode.DeepEquals(Objects(symmetryRedone["context_ref"]!)["items"],expected["items"]),"Redo differs");
                var mapPath=Path.Combine(output,"symmetry.map");var save=Tool("file_prepare",Obj("context_id",S(symmetryRedone,"context_ref"),"request_id","symmetry-save","operation",Obj("op","save_map","path",mapPath,"overwrite","deny")));
                AwaitPlan("editor_job","reference",S(save,"file_plan_id"),"ready");Tool("file_apply",Obj("file_plan_id",S(save,"file_plan_id"),"generation",1,"request_id","symmetry-save-apply"));AwaitPlan("editor_job","reference","symmetry-save-apply","complete");
                var bytes=File.ReadAllBytes(mapPath);var saved=State();var reopen=Tool("document_edit",Obj("context_id",S(saved,"application_context_id"),"request_id","symmetry-reopen","mode","apply","operation",Obj("op","open","directory",game,"path",mapPath)));AwaitPlan("editor_job","reference",S(reopen,"plan_id"),"applied");
                var final=Objects(Context()["context_ref"]!);Require(I(final,"total")==I(expected,"total"),"Save/reopen lost mirrored records");
                Require(A(final,"items").Any(r=>JsonNode.DeepEquals(r!["cell"],new JsonArray(30,32))),"Serialized mirror coordinate mismatch");Require(File.ReadAllBytes(mapPath).SequenceEqual(bytes),"Reopen rewrote disk");
                evidence.Insert(0,Obj("server",initialized,"client_id",clientId,"tool_count",definitions.Count,"tool_schema_bytes",Encoding.UTF8.GetByteCount(definitions.ToJsonString()),"sources",ToolSources(Self())));
                Console.WriteLine("PASS: actual symmetry config/retry/atomic rejection, logical mapping, scope guard, exact mirror/PNG, axis deduplication, one undo/redo and save/reopen");return 0;
            }
            if(cli.Has("exports-only")) {
                Require(cli.Has("game-dir"),"Export validation requires real resources");
                var game=cli.Path("game-dir","");
                JsonNode State()=>Tool("editor_get_state",Obj("capture_context",true));
                JsonNode MapContext()=>Tool("editor_get_context",Obj("scope",Obj("kind","document")));
                JsonNode Prepare(string op,string path,string id,string overwrite="deny")=>Tool("file_prepare",Obj("context_id",op=="export_preview_pack"?S(State(),"application_context_id"):S(MapContext(),"context_ref"),"request_id",id,"operation",Obj("op",op,"path",path,"overwrite",overwrite)));
                JsonObject ApplyArgs(JsonNode p,string id)=>Obj("file_plan_id",S(p,"file_plan_id"),"generation",1,"request_id",id);
                var initial=State();
                var created=Tool("document_edit",Obj("context_id",S(initial,"application_context_id"),"request_id","exports-new","mode","apply","dirty_policy","discard","operation",Obj("op","new_blank","directory",game,"options",Obj("title","Export runtime","theater","TEMPERATE","width",32,"height",32,"level",0,"players",2))));
                AwaitPlan("editor_job","reference",S(created,"plan_id"),"applied");
                var missingPath=Path.Combine(output,"missing.png");
                var missing=Prepare("export_preview_pack",missingPath,"exports-missing");
                Require(S(AwaitPlan("editor_job","reference",S(missing,"file_plan_id"),"failed"),"status")=="failed"&&!File.Exists(missingPath),"Missing PreviewPack wrote an output");
                var mapPath=Path.Combine(output,"source.map");
                var save=Prepare("save_map",mapPath,"exports-save");
                AwaitPlan("editor_job","reference",S(save,"file_plan_id"),"ready");
                Tool("file_apply",ApplyArgs(save,"exports-save-apply"));
                AwaitPlan("editor_job","reference","exports-save-apply","complete");
                var saved=State();
                var opened=Tool("document_edit",Obj("context_id",S(saved,"application_context_id"),"request_id","exports-open","mode","apply","operation",Obj("op","open","directory",game,"path",mapPath)));
                AwaitPlan("editor_job","reference",S(opened,"plan_id"),"applied");
                var originalBytes=File.ReadAllBytes(mapPath);
                Tool("map_settings_edit",Obj("context_id",S(MapContext(),"context_ref"),"request_id","exports-unsaved-author","mode","apply","operations",new JsonArray(Obj("op","author","author","Unsaved export author"))));
                var baseline=State();Require(B(baseline,"document.dirty"),"Need unsaved changes");
                var copiedPath=Path.Combine(output,"loaded-original.map");
                var original=Prepare("export_loaded_original",copiedPath,"exports-original");
                var ready=AwaitPlan("editor_job","reference",S(original,"file_plan_id"),"ready");
                Require(!File.Exists(copiedPath)&&S(ready,"output.source")=="loaded_original","Original preview wrote a file or misreported its source");
                var originalArgs=ApplyArgs(original,"exports-original-apply");Tool("file_apply",originalArgs.DeepClone().AsObject());
                AwaitPlan("editor_job","reference","exports-original-apply","complete");
                Require(File.ReadAllBytes(copiedPath).SequenceEqual(originalBytes),"Original export contains unsaved edits or rewrote bytes");
                var writeTime=File.GetLastWriteTimeUtc(copiedPath);Tool("file_apply",originalArgs);
                Require(File.GetLastWriteTimeUtc(copiedPath)==writeTime,"Original retry wrote the file again");
                var pngPath=Path.Combine(output,"preview.png");
                var png=Prepare("export_preview_pack",pngPath,"exports-preview");
                var pngReady=AwaitPlan("editor_job","reference",S(png,"file_plan_id"),"ready");
                Require(I(pngReady,"output.dimensions.0")>0&&!File.Exists(pngPath),"PNG not prepared exactly without output");
                Tool("file_apply",ApplyArgs(png,"exports-preview-apply"));AwaitPlan("editor_job","reference","exports-preview-apply","complete");
                Require(File.ReadAllBytes(pngPath).AsSpan(0,8).SequenceEqual(new byte[]{137,80,78,71,13,10,26,10}),"Not a PNG");
                var conflictPath=Path.Combine(output,"conflict.map");
                var conflict=Prepare("export_loaded_original",conflictPath,"exports-conflict");
                AwaitPlan("editor_job","reference",S(conflict,"file_plan_id"),"ready");
                File.WriteAllText(conflictPath,"external edit");Tool("file_apply",ApplyArgs(conflict,"exports-conflict-apply"));
                AwaitPlan("editor_job","reference","exports-conflict-apply","failed");Require(File.ReadAllText(conflictPath)=="external edit","Export overwrote external edit");
                var cancelledPath=Path.Combine(output,"cancelled.map");
                var cancelled=Prepare("export_loaded_original",cancelledPath,"exports-cancelled");
                Require(S(Tool("editor_job",Obj("op","cancel","reference",S(cancelled,"file_plan_id"),"request_id","exports-cancel")),"status")=="discarded","Export cancellation rejected");
                Require(S(Tool("editor_job",Obj("op","get","reference","exports-cancelled")),"status")=="discarded"&&!File.Exists(cancelledPath),"Export cancellation left a ready receipt or output");
                var blocked=Rpc("tools/call",Obj("name","file_prepare","arguments",Obj("context_id",S(MapContext(),"context_ref"),"request_id","exports-no-source-overwrite","operation",Obj("op","export_loaded_original","path",mapPath,"overwrite","if_unchanged"))));
                Require(blocked["isError"]?.GetValue<bool>()==true,"Export overwrote the current source");evidence.Add(Obj("tool","file_prepare-source-protection","result",blocked));
                Require(JsonNode.DeepEquals(baseline["document"],State()["document"]),"Export changed map identity/dirty/target/history");
                Require(File.ReadAllBytes(mapPath).SequenceEqual(originalBytes),"Export changed loaded source bytes");
                Require(!File.Exists(copiedPath+".assets.json")&&!File.Exists(copiedPath+".yr-editor.json"),"Export created save sidecars");
                evidence.Insert(0,Obj("server",initialized,"client_id",clientId,"tool_count",definitions.Count,"tool_schema_bytes",Encoding.UTF8.GetByteCount(definitions.ToJsonString()),"sources",ToolSources(Self())));
                Console.WriteLine("PASS: loaded original exact bytes, authored PreviewPack PNG, missing preview/conflict/cancel/source protection, exact retry and unchanged unsaved document");return 0;
            }
            if(cli.Has("continuations-only")) {
                Require(cli.Has("game-dir"),"Continuation validation requires real resources");
                var game=cli.Path("game-dir","");
                JsonNode State()=>Tool("editor_get_state",Obj("capture_context",true));
                JsonObject Identity(JsonNode plan)=>Obj("plan_id",S(plan,"plan_id"),"generation",1);
                JsonNode Context(JsonNode plan)=>Tool("editor_get_context",Obj("candidate",Identity(plan),"scope",Obj("kind","document")));
                JsonNode Settings(JsonNode continuationContext)=>Tool("editor_query",Obj("context_id",S(continuationContext,"context_ref"),"query",Obj("kind","map_settings")));
                var initial=State();
                if(initial["document"]!=null) {
                    var closed=Tool("document_edit",Obj("context_id",S(initial,"application_context_id"),"request_id","continue-close","mode","apply","dirty_policy","discard","operation",Obj("op","close")));
                    AwaitPlan("edit_status","plan_id",S(closed,"plan_id"),"applied");
                }
                var baseline=State();
                Require(baseline["document"]==null,"No-map baseline required");
                var root=Tool("document_edit",Obj("context_id",S(baseline,"application_context_id"),"request_id","continue-new","mode","preview","operation",Obj("op","new_blank","directory",game,"options",Obj("title","Unpublished runtime","theater","TEMPERATE","width",40,"height",40,"level",0,"players",2))));
                AwaitPlan("edit_status","plan_id",S(root,"plan_id"),"ready");
                var continuationContext=Context(root);
                Require(S(continuationContext,"kind")=="candidate"&&continuationContext["document_id"]==null,"Candidate context pretends to be a live map");
                var continuationSettings=Tool("map_settings_edit",Obj("context_id",S(continuationContext,"context_ref"),"request_id","continue-settings","mode","preview","operations",new JsonArray(Obj("op","author","author","Runtime continuation"))));
                var ui=Tool("map_ui_edit",Obj("context_id",S(continuationSettings,"context.context_ref"),"request_id","continue-ui","mode","preview","operations",new JsonArray(Obj("op","create","name","CandidateLabel","kind","Text","layout",Obj("hold","TopLeft","x",12,"y",14,"width",120,"height",24)))));
                var exact=Context(ui);
                Require(S(Settings(exact),"items.0.author")=="Runtime continuation","Implicit parent lost settings");
                var continuationTree=Tool("editor_query",Obj("context_id",S(exact,"context_ref"),"query",Obj("kind","map_ui_tree")));
                Require(I(continuationTree,"total")==1,"Candidate UI missing");
                Require(State()["document"]==null,"Preview published a document");
                Tool("editor_image",Obj("context_id",S(exact,"context_ref"),"candidate",Identity(ui),"rectangle",new JsonArray(new JsonArray(30,30),new JsonArray(40,40))));
                var bad=Rpc("tools/call",Obj("name","editor_query","arguments",Obj("context_id",S(exact,"context_ref"),"candidate",Obj("plan_id",S(root,"plan_id"),"generation",2),"query",Obj("kind","map_settings"))));
                Require(bad["isError"]?.GetValue<bool>()==true,"Wrong root generation accepted");
                evidence.Add(Obj("tool","editor_query-invalid-generation","result",bad));
                var continuationApplyArgs=Obj("plan_id",S(ui,"plan_id"),"generation",1,"request_id","continue-publish");
                Tool("edit_apply",continuationApplyArgs.DeepClone().AsObject());
                var published=AwaitPlan("editor_job","reference","continue-publish","applied");
                Require(S(Tool("edit_apply",continuationApplyArgs),"status")=="applied","Exact publication retry lost receipt");
                Require(S(Tool("edit_status",Obj("plan_id",S(root,"plan_id"))),"status")=="included_in_commit","Root did not become included");
                Require(S(Tool("edit_status",Obj("plan_id",S(continuationSettings,"plan_id"))),"status")=="included_in_commit","Sparse ancestor did not become included");
                var live=Tool("editor_get_context",Obj("scope",Obj("kind","document")));
                Require(S(Settings(live),"items.0.author")=="Runtime continuation","Published bytes differ");
                Require(live["undo_token"]==null,"Document switch fabricated history");
                var liveState=State();
                var structural=Tool("map_structure_edit",Obj("context_id",S(liveState,"application_context_id"),"request_id","continue-resize","mode","preview","protection_policy","allow_mission","operation",Obj("op","resize","width",44,"height",44,"offset",new JsonArray(0,0),"local",new JsonArray(2,2,40,36),"fill_level",1,"delete_outside",false)));
                AwaitPlan("edit_status","plan_id",S(structural,"plan_id"),"ready");
                var continuationStructuralContext=Context(structural);
                var child=Tool("map_settings_edit",Obj("context_id",S(continuationStructuralContext,"context_ref"),"request_id","continue-struct-author","mode","preview","operations",new JsonArray(Obj("op","author","author","Runtime resized continuation"))));
                Require(S(State(),"document.document_id")==S(liveState,"document.document_id"),"Structure preview replaced live document");
                Tool("edit_apply",Obj("plan_id",S(child,"plan_id"),"generation",1,"request_id","continue-struct-publish"));
                AwaitPlan("editor_job","reference","continue-struct-publish","applied");
                var resized=Tool("editor_get_context",Obj("scope",Obj("kind","document")));
                var resizedSettings=Settings(resized);
                Require(I(resizedSettings,"items.0.size.0")==44&&S(resizedSettings,"items.0.author")=="Runtime resized continuation","Structural continuation lost changes");
                var continuationUndone=Undo(resized);var undoSettings=Settings(continuationUndone);
                Require(I(undoSettings,"items.0.size.0")==40&&S(undoSettings,"items.0.author")=="Runtime continuation","One undo failed to restore full baseline");
                var continuationRedone=Tool("history_step",Obj("context_ref",S(continuationUndone,"context_ref"),"direction","redo","expected_token",S(continuationUndone,"redo_token")));
                Require(JsonNode.DeepEquals(Settings(continuationRedone)["items"],resizedSettings["items"]),"One redo lost exact changes");
                var mapPath=Path.Combine(output,"continued.map");Require(!File.Exists(mapPath),"Use fresh output");
                Tool("file_prepare",Obj("context_id",S(continuationRedone,"context_ref"),"request_id","continue-save","operation",Obj("op","save_map","path",mapPath,"overwrite","deny")));
                var file=AwaitPlan("editor_job","reference","continue-save","ready");
                Tool("file_apply",Obj("file_plan_id",S(file,"file_plan_id"),"generation",1,"request_id","continue-save-apply"));
                AwaitPlan("editor_job","reference","continue-save-apply","complete");
                var disk=File.ReadAllBytes(mapPath);Require(disk.Length>0,"No saved map");
                var saved=State();
                var opened=Tool("document_edit",Obj("context_id",S(saved,"application_context_id"),"request_id","continue-open","mode","preview","operation",Obj("op","open","directory",game,"path",mapPath)));
                AwaitPlan("edit_status","plan_id",S(opened,"plan_id"),"ready");
                var openContext=Context(opened);
                var edited=Tool("map_settings_edit",Obj("context_id",S(openContext,"context_ref"),"request_id","continue-open-author","mode","preview","operations",new JsonArray(Obj("op","author","author","Opened candidate edit"))));
                Tool("edit_apply",Obj("plan_id",S(edited,"plan_id"),"generation",1,"request_id","continue-open-publish"));
                AwaitPlan("editor_job","reference","continue-open-publish","applied");
                var reopened=State();
                Require(B(reopened,"document.dirty")&&NormalizePath(S(reopened,"document.target"))==NormalizePath(mapPath),"Edited open lost dirty/target provenance");
                Require(File.ReadAllBytes(mapPath).SequenceEqual(disk),"Preview/publication wrote source file");
                var cancellation=Tool("document_edit",Obj("context_id",S(reopened,"application_context_id"),"request_id","continue-cancel-root","mode","preview","dirty_policy","discard","operation",Obj("op","new_blank","directory",game,"options",Obj("title","Cancelled runtime","theater","TEMPERATE","width",40,"height",40,"level",0,"players",2))));
                AwaitPlan("edit_status","plan_id",S(cancellation,"plan_id"),"ready");
                var cancelContext=Context(cancellation);
                var cancelChild=Tool("map_settings_edit",Obj("context_id",S(cancelContext,"context_ref"),"request_id","continue-cancel-child","mode","preview","operations",new JsonArray(Obj("op","author","author","Cancelled"))));
                var cancelGrandchild=Tool("map_ui_edit",Obj("context_id",S(cancelChild,"context.context_ref"),"request_id","continue-cancel-grandchild","mode","preview","operations",new JsonArray(Obj("op","create","name","CancelledLabel","kind","Text","layout",Obj("width",100,"height",20)))));
                Require(S(Tool("editor_job",Obj("op","cancel","reference","continue-cancel-child","request_id","continue-cancel-sparse")),"status")=="discarded","Sparse descendant did not cancel by original request");
                Require(S(Tool("editor_job",Obj("op","get","reference","continue-cancel-child")),"status")=="discarded","Original sparse preparation receipt remained ready");
                Require(S(Tool("editor_job",Obj("op","get","reference",S(cancelGrandchild,"plan_id"))),"status")=="stale","Sparse cancellation left its descendant usable");
                Require(S(Tool("edit_status",Obj("plan_id",S(cancellation,"plan_id"))),"status")=="ready","Sparse cancellation discarded its root");
                cancelContext=Context(cancellation);
                var replacementChild=Tool("map_settings_edit",Obj("context_id",S(cancelContext,"context_ref"),"request_id","continue-cancel-replacement-child","mode","preview","operations",new JsonArray(Obj("op","author","author","Cancelled replacement"))));
                Tool("editor_job",Obj("op","cancel","reference",S(cancellation,"plan_id"),"request_id","continue-cancel"));
                Require(S(Tool("editor_job",Obj("op","get","reference",S(replacementChild,"plan_id"))),"status")=="stale","Ancestor cancellation left descendant usable");
                Require(JsonNode.DeepEquals(State()["document"],reopened["document"]),"Cancellation changed live map");
                evidence.Insert(0,Obj("server",initialized,"client_id",clientId,"tool_count",definitions.Count,"tool_schema_bytes",Encoding.UTF8.GetByteCount(definitions.ToJsonString()),"sources",ToolSources(Self())));
                Console.WriteLine("PASS: unpublished contexts, implicit cross-domain continuation, exact publication, identity/history, cancellation, image, save and edited-open provenance");return 0;
            }
            if(cli.Has("random-only")) {
                var randomCapability=Tool("editor_capabilities",Obj("domain","document","query","document.random.parameters/recommend/fresh_seed"));
                Require(!B(randomCapability,"coverage_complete")&&A(randomCapability,"items").Any(item=>S(item,"id")=="document.random.parameters/recommend/fresh_seed"&&S(item,"status")=="implemented"),"Completed random draft group or remaining coverage was misreported");
                var randomLoading=Stopwatch.StartNew();
                while(true) {
                    var ready=Tool("editor_get_state",new JsonObject());
                    if(!B(ready,"busy.loading")&&!B(ready,"busy.assets")&&!B(ready,"busy.refresh"))break;
                    Require(randomLoading.Elapsed<TimeSpan.FromSeconds(90),"Random validation must wait for map loading");
                    Thread.Sleep(100);
                }
                Require(definitions.Any(t=>S(t,"name")=="editor_random_state")&&definitions.Any(t=>S(t,"name")=="editor_random_edit"),"Random draft tools missing");
                var documentBefore=Tool("editor_get_state",Obj("capture_context",true));
                var initial=Tool("editor_random_state",new JsonObject());
                var original=initial["options"]!.DeepClone();
                Require(A(initial,"dimensions").Count()==2,"Actual geometry missing");
                Require(initial["applicability"]!=null&&B(initial,"valid"),"Applicability/validation missing");
                var configured=original.DeepClone();
                configured["seed"]=40001;configured["ore"]=false;
                configured["parameters"]!["vegetation"]=17;
                configured["extras"]!["ore_variant"]=9;
                var replaced=Tool("editor_random_edit",Obj("context_id",S(initial,"draft_context_id"),"request_id","random-replace","operations",new JsonArray(Obj("op","replace","options",configured))));
                var patched=Tool("editor_random_edit",Obj("context_id",S(replaced,"context.draft_context_id"),"request_id","random-parameters","operations",new JsonArray(Obj("op","parameters","parameters",Obj("water",99,"tiberium",87,"urban_enabled",false)))));
                var recommended=Tool("editor_random_edit",Obj("context_id",S(patched,"context.draft_context_id"),"request_id","random-recommend","operations",new JsonArray(Obj("op","recommend","landscape","mountainous"))));
                var expected=original.DeepClone();
                expected["seed"]=40001;expected["ore"]=false;expected["landscape"]="mountainous";
                expected["parameters"]!["vegetation"]=17;expected["parameters"]!["water"]=10;
                expected["parameters"]!["ruggedness"]=70;expected["parameters"]!["tiberium"]=87;
                expected["parameters"]!["urban_enabled"]=false;expected["extras"]!["ore_variant"]=9;
                Require(JsonNode.DeepEquals(recommended["context"]!["options"],expected),"Recommendation reset unrelated manual values");
                Require(!B(recommended,"context.applicability.tiberium")&&I(recommended,"context.options.parameters.tiberium")==87,"Disabled parameter was lost");
                var seedArgs=Obj("context_id",S(recommended,"context.draft_context_id"),"request_id","random-fresh-seed","operations",new JsonArray(Obj("op","fresh_seed")));
                var randomFresh=Tool("editor_random_edit",seedArgs.DeepClone().AsObject());
                Require(I(randomFresh,"context.options.seed")!=40001,"Seed did not change");
                Require(JsonNode.DeepEquals(Tool("editor_random_edit",seedArgs),randomFresh),"Seed retry generated again or changed receipt");
                var actual=Tool("editor_random_state",new JsonObject());
                Require(JsonNode.DeepEquals(actual["options"],randomFresh["context"]!["options"]),"Actual draft differs from receipt");
                var badOptions=actual["options"]!.DeepClone();badOptions["title"]=" ";
                var invalid=Rpc("tools/call",Obj("name","editor_random_edit","arguments",Obj("context_id",S(actual,"draft_context_id"),"request_id","random-invalid","operations",new JsonArray(Obj("op","fresh_seed"),Obj("op","replace","options",badOptions)))));
                Require(invalid["isError"]?.GetValue<bool>()==true,"Invalid draft batch accepted");
                var afterInvalid=Tool("editor_random_state",new JsonObject());
                Require(JsonNode.DeepEquals(afterInvalid["options"],actual["options"])&&S(afterInvalid,"draft_revision")==S(actual,"draft_revision"),"Invalid batch partially changed draft or revision");
                var stale=Rpc("tools/call",Obj("name","editor_random_edit","arguments",Obj("context_id",S(initial,"draft_context_id"),"request_id","random-stale","operations",new JsonArray(Obj("op","fresh_seed")))));
                Require(stale["isError"]?.GetValue<bool>()==true,"Stale random context accepted");
                Tool("editor_random_edit",Obj("context_id",S(afterInvalid,"draft_context_id"),"request_id","random-restore","operations",new JsonArray(Obj("op","replace","options",original.DeepClone()))));
                Require(JsonNode.DeepEquals(Tool("editor_random_state",new JsonObject())["options"],original),"Draft restore mismatch");
                var documentAfter=Tool("editor_get_state",new JsonObject());
                Require(JsonNode.DeepEquals(documentAfter["document"],documentBefore["document"]),"Random draft changed active map identity/dirty/history");
                if(documentAfter["document"]!=null) {
                    var close=Tool("document_edit",Obj("context_id",S(documentBefore,"application_context_id"),"request_id","random-close","mode","apply","dirty_policy","discard","operation",Obj("op","close")));
                    AwaitPlan("edit_status","plan_id",S(close,"plan_id"),"applied");
                }
                var noMap=Tool("editor_get_state",new JsonObject());Require(noMap["document"]==null,"Map did not close");
                var noMapDraft=Tool("editor_random_state",new JsonObject());
                var noMapSeed=Tool("editor_random_edit",Obj("context_id",S(noMapDraft,"draft_context_id"),"request_id","random-no-map-seed","operations",new JsonArray(Obj("op","fresh_seed"))));
                Require(I(noMapSeed,"context.options.seed")!=I(noMapDraft,"options.seed"),"Draft requires an open map");
                Tool("editor_random_edit",Obj("context_id",S(noMapSeed,"context.draft_context_id"),"request_id","random-no-map-restore","operations",new JsonArray(Obj("op","replace","options",original.DeepClone()))));
                Require(JsonNode.DeepEquals(Tool("editor_random_state",new JsonObject())["options"],original),"No-map draft restore mismatch");
                evidence.Insert(0,Obj("server",initialized,"client_id",clientId,"tool_count",definitions.Count,"schema_bytes",Encoding.UTF8.GetByteCount(definitions.ToJsonString()),"sources",ToolSources(Self())));
                Console.WriteLine("PASS: real random draft, complete recipe, sparse parameters, recommendation, seed retry, atomic rejection, restore, unchanged document and no-map editing");
                return 0;
            }
            var loading=Stopwatch.StartNew();
            while(true) {
                var state=Tool("editor_get_state",new JsonObject());
                if(S(state,"status")=="ready"&&!B(state,"busy.loading")&&!B(state,"busy.assets")&&!B(state,"busy.refresh"))break;
                Require(loading.Elapsed<TimeSpan.FromSeconds(90),"Editor did not finish loading");
                Thread.Sleep(250);
            }
            if(cli.Has("geometry-only")) {
                Require(cli.Has("game-dir"),"Geometry validation includes save/reopen; provide --game-dir");
                var jobSchema=definitions.Single(t=>S(t,"name")=="editor_job")!["inputSchema"]!;
                Require(jobSchema["properties"]?["op"]!=null&&jobSchema["properties"]?["reference"]!=null&&jobSchema["oneOf"]!=null,"Root field hints or strict job union missing");
                var geometryBaseline=Tool("editor_get_state",Obj("capture_context",true));
                var geometryContext=Tool("editor_get_context",Obj("scope",Obj("kind","document")));
                JsonObject Box(string name,string hold,int x,int y,int width)=>Obj("op","create","name",name,"kind","Bar","layout",Obj("hold",hold,"x",x,"y",y,"width",width,"height",20));
                var screen=Obj("width",800,"height",600);
                var selected=new JsonArray("C","B","A");
                var geometryOps=new JsonArray(Box("A","TopLeft",10,5,20),Box("B","TopRight",710,30,30),Box("C","TopLeft",170,50,40),
                    Obj("op","drag","name","B","dx",10,"dy",0,"grid","px8"),
                    Obj("op","resize","name","A","screen",screen.DeepClone(),"handle","right","dx",5,"dy",0,"grid","px4"),
                    Obj("op","reanchor","name","B","screen",screen.DeepClone(),"anchor","BottomRight"),
                    Obj("op","distribute","names",selected.DeepClone(),"screen",screen.DeepClone(),"axis","horizontal"),
                    Obj("op","align","names",selected.DeepClone(),"screen",screen.DeepClone(),"alignment","bottom"));
                var geometryPlan=Tool("map_ui_edit",Obj("context_id",S(geometryContext,"context_ref"),"request_id","geometry-preview","mode","preview","operations",geometryOps));
                JsonNode Geometry(JsonNode contextId,JsonNode? candidate=null) {
                    var arguments=Obj("context_id",contextId.DeepClone(),"query",Obj("kind","map_ui_geometry","screen",screen.DeepClone()),"limit",100);
                    if(candidate!=null)arguments["candidate"]=candidate.DeepClone();
                    return Tool("editor_query",arguments);
                }
                var geometryIdentity=Obj("plan_id",S(geometryPlan,"plan_id"),"generation",1);
                var geometryExpected=Geometry(geometryContext["context_ref"]!,geometryIdentity);
                foreach(var pair in new[]{("A",new[]{10,50,26,20}),("B",new[]{88,50,30,20}),("C",new[]{170,50,40,20})}) {
                    var row=A(geometryExpected,"items").Single(row=>S(row,"name")==pair.Item1)!;
                    Require(JsonNode.DeepEquals(row["rect"],JsonNode.Parse(System.Text.Json.JsonSerializer.Serialize(pair.Item2))),$"Unexpected geometry for {pair.Item1}");
                }
                Require(JsonNode.DeepEquals(Tool("editor_get_state",new JsonObject())["document"],geometryBaseline["document"]),"Geometry preview changed document/history");
                var invalidArgs=Obj("context_id",S(geometryContext,"context_ref"),"request_id","geometry-invalid","mode","apply","parent",geometryIdentity.DeepClone(),"operations",new JsonArray(Obj("op","drag","name","A","dx",1,"dy",0),Obj("op","align","names",new JsonArray("B","b"),"screen",screen.DeepClone(),"alignment","left")));
                var invalid=Rpc("tools/call",Obj("name","map_ui_edit","arguments",invalidArgs));
                Require(invalid["isError"]?.GetValue<bool>()==true,"Duplicate geometry selection was accepted");
                evidence.Add(Obj("tool","map_ui_edit-invalid","result",invalid.DeepClone()));
                Require(JsonNode.DeepEquals(Tool("editor_get_state",new JsonObject())["document"],geometryBaseline["document"]),"Invalid geometry partially applied");
                Require(JsonNode.DeepEquals(Geometry(geometryContext["context_ref"]!,geometryIdentity),geometryExpected),"Rejected child changed its immutable parent");
                var geometryApplyArgs=Obj("plan_id",S(geometryPlan,"plan_id"),"generation",1,"request_id","geometry-apply");
                var geometryApplied=Tool("edit_apply",geometryApplyArgs.DeepClone().AsObject());
                Require(JsonNode.DeepEquals(Tool("edit_apply",geometryApplyArgs),geometryApplied),"Geometry replay changed receipt");
                var geometryUndone=Undo(geometryApplied["context"]!);
                Require(I(Geometry(geometryUndone["context_ref"]!),"total")==0,"Undo did not remove whole geometry batch");
                var geometryRedone=Tool("history_step",Obj("context_ref",S(geometryUndone,"context_ref"),"direction","redo","expected_token",S(geometryUndone,"redo_token")));
                var geometryFinal=Geometry(geometryRedone["context_ref"]!);
                Require(JsonNode.DeepEquals(geometryFinal["items"],geometryExpected["items"]),"Redo geometry mismatch");
                var mapPath=Path.Combine(output,"geometry.map");Require(!File.Exists(mapPath),"Use a fresh output directory");
                var prepared=Tool("file_prepare",Obj("context_id",S(geometryRedone,"context_ref"),"request_id","geometry-save","operation",Obj("op","save_map","path",mapPath,"overwrite","deny")));
                var fileReady=AwaitPlan("editor_job","reference","geometry-save","ready");
                Tool("file_apply",Obj("file_plan_id",S(fileReady,"file_plan_id"),"generation",1,"request_id","geometry-save-apply"));
                AwaitPlan("editor_job","reference","geometry-save-apply","complete");
                var disk=File.ReadAllBytes(mapPath);
                var savedState=Tool("editor_get_state",Obj("capture_context",true));
                var closed=Tool("document_edit",Obj("context_id",S(savedState,"application_context_id"),"request_id","geometry-close","mode","apply","dirty_policy","discard","operation",Obj("op","close")));
                AwaitPlan("edit_status","plan_id",S(closed,"plan_id"),"applied");
                var noMap=Tool("editor_get_state",Obj("capture_context",true));
                var reopened=Tool("document_edit",Obj("context_id",S(noMap,"application_context_id"),"request_id","geometry-reopen","mode","apply","operation",Obj("op","open","path",mapPath,"directory",cli.Path("game-dir",""))));
                AwaitPlan("edit_status","plan_id",S(reopened,"plan_id"),"applied");
                var reopenedContext=Tool("editor_get_context",Obj("scope",Obj("kind","document")));
                Require(JsonNode.DeepEquals(Geometry(reopenedContext["context_ref"]!)["items"],geometryExpected["items"]),"Save/reopen changed exact geometry");
                Require(File.ReadAllBytes(mapPath).SequenceEqual(disk),"Reopening rewrote disk map");
                evidence.Insert(0,Obj("server",initialized,"client_id",clientId,"tool_count",definitions.Count,"tool_schema_bytes",Encoding.UTF8.GetByteCount(definitions.ToJsonString()),"sources",ToolSources(Self())));
                Console.WriteLine("PASS: exact map UI geometry, shared drag/resize/snap/anchor, align/distribute, immutable candidates, atomic rejection, replay, single undo/redo and disk save/reopen");return 0;
            }
            if(cli.Has("jobs-only")) {
                var jobsBaseline=Tool("editor_get_state",Obj("capture_context",true));
                var jobsContext=Tool("editor_get_context",Obj("scope",Obj("kind","document")));
                var jobsParent=Tool("map_settings_edit",Obj("context_id",S(jobsContext,"context_ref"),"request_id","jobs-parent","mode","preview","operations",new JsonArray(Obj("op","author","author","candidate author"))));
                var jobsChild=Tool("map_settings_edit",Obj("context_id",S(jobsContext,"context_ref"),"request_id","jobs-child","mode","preview","parent",Obj("plan_id",S(jobsParent,"plan_id"),"generation",1),"operations",new JsonArray(Obj("op","rename","title","child candidate"))));
                Require(S(Tool("editor_job",Obj("op","get","reference","jobs-parent")),"status")=="ready","Preparation identity did not resolve sparse plan");
                var jobsCancelArgs=Obj("op","cancel","reference","jobs-parent","request_id","jobs-cancel-parent");
                var jobsCancelled=Tool("editor_job",jobsCancelArgs.DeepClone().AsObject());
                Require(S(jobsCancelled,"status")=="discarded","Sparse candidate did not cancel");
                Require(JsonNode.DeepEquals(Tool("editor_job",jobsCancelArgs),jobsCancelled),"Cancel retry did not reuse receipt");
                Require(S(Tool("editor_job",Obj("op","get","reference",S(jobsChild,"plan_id"))),"status")=="stale","Cancelled ancestor left child usable");
                Require(S(Tool("editor_job",Obj("op","get","reference","jobs-parent")),"status")=="discarded","Cancelled preparation receipt remained ready");
                var jobsFilePath=Path.Combine(output,"must-not-exist.map");
                var jobsFile=Tool("file_prepare",Obj("context_id",S(jobsContext,"context_ref"),"request_id","jobs-file","operation",Obj("op","save_map","path",jobsFilePath,"overwrite","deny")));
                Require(S(Tool("editor_job",Obj("op","release","reference","jobs-file","request_id","jobs-release-file")),"status")=="discarded","File candidate did not release");
                Require(!File.Exists(jobsFilePath),"Cancelled file preparation wrote output");
                var jobsClose=Tool("document_edit",Obj("context_id",S(jobsBaseline,"application_context_id"),"request_id","jobs-close-plan","mode","preview","dirty_policy","discard","operation",Obj("op","close")));
                Require(S(Tool("editor_job",Obj("op","release","reference",S(jobsClose,"plan_id"),"request_id","jobs-release-close")),"status")=="discarded","Document plan did not release");
                Require(JsonNode.DeepEquals(Tool("editor_get_state",new JsonObject())["document"],jobsBaseline["document"]),"Cancelling previews changed document/history");
                var jobsApplied=Tool("map_settings_edit",Obj("context_id",S(jobsContext,"context_ref"),"request_id","jobs-applied","mode","apply","operations",new JsonArray(Obj("op","author","author","applied author"))));
                var jobsAfter=Tool("editor_get_state",Obj("capture_context",true));
                Require(S(Tool("editor_job",Obj("op","cancel","reference","jobs-applied","request_id","jobs-cancel-applied")),"status")=="applied","Applied cancellation fabricated an undo");
                var jobsAppliedStatus=Tool("editor_job",Obj("op","get","reference","jobs-applied"));Require(S(jobsAppliedStatus,"status")=="applied"&&S(jobsAppliedStatus,"transaction_ref")==S(jobsApplied,"transaction_ref"),"Releasing applied work changed its transaction");
                Require(JsonNode.DeepEquals(Tool("editor_get_state",new JsonObject())["document"],jobsAfter["document"]),"Applied cancellation changed history");
                var jobsActuallyClose=Tool("document_edit",Obj("context_id",S(jobsAfter,"application_context_id"),"request_id","jobs-actual-close","mode","apply","dirty_policy","discard","operation",Obj("op","close")));
                AwaitPlan("edit_status","plan_id",S(jobsActuallyClose,"plan_id"),"applied");
                Require(S(Tool("editor_get_state",new JsonObject()),"status")=="no_document","Close did not remove map");
                Require(S(Tool("editor_job",Obj("op","get","reference","jobs-actual-close")),"status")=="applied","Document request identity unreadable with no map");
                Require(S(Tool("editor_job",Obj("op","get","reference","jobs-child")),"status")=="stale","Sparse status requires an open map");
                Require(S(Tool("editor_job",Obj("op","release","reference","jobs-child","request_id","jobs-release-child-no-map")),"status")=="discarded","Sparse release requires an open map");
                Require(S(Tool("editor_job",Obj("op","get","reference","jobs-file")),"status")=="discarded","Late file preparation resurrected after close");
                Require(S(Tool("editor_job",Obj("op","get","reference","jobs-resource")),"status")=="discarded","Resource cancellation did not finish original receipt");
                evidence.Insert(0,Obj("server",initialized,"client_id",clientId,"tool_count",definitions.Count,"sources",ToolSources(Self())));
                Console.WriteLine("PASS: universal live jobs, request/plan identities, cancelled ancestors/late work, unchanged previews/applied history and no-map cancellation");return 0;
            }
            var originalView=Tool("editor_map_view_state",new JsonObject());
            Require(B(originalView,"state.available"),"Actual map view is unavailable");
            var viewEditArgs=Obj("context_id",S(originalView,"view_context_id"),"request_id","view-flags-camera","operations",JsonNode.Parse("""[{"op":"display","option":"lighting","enabled":false},{"op":"display","option":"objects","enabled":false},{"op":"camera_set","center_world":[800,1200],"zoom":2}]"""));
            var editedView=Tool("editor_map_view_edit",viewEditArgs.DeepClone().AsObject());
            Require(B(editedView,"applied")&&!B(editedView,"context.state.display.lighting")&&!B(editedView,"context.state.display.objects"),"Map display flags were not changed");
            var repeatedView=Tool("editor_map_view_edit",viewEditArgs);
            Require(S(repeatedView,"context.view_context_id")==S(editedView,"context.view_context_id"),"Map view deduplication lost its original receipt");
            var currentView=Tool("editor_map_view_state",new JsonObject());
            Require(JsonNode.DeepEquals(currentView["state"]!["camera"]!["center_world"],new JsonArray(800,1200)),"Map camera set was not published");
            var changedRetry=viewEditArgs.DeepClone().AsObject();
            changedRetry["context_id"]=S(currentView,"view_context_id");
            var changedRetryResponse=Rpc("tools/call",Obj("name","editor_map_view_edit","arguments",changedRetry));
            Require(S(changedRetryResponse,"structuredContent.error.code")=="request_id_conflict","Changed retry context was accepted");
            Require(JsonNode.DeepEquals(Get(changedRetryResponse,"structuredContent.error.different_fields"),new JsonArray("context_id")),"Retry conflict did not identify the changed context");
            Require(S(changedRetryResponse,"structuredContent.error.recovery.arguments.ref")=="view-flags-camera","Retry conflict lost the original receipt lookup");
            evidence.Add(Obj("tool","editor_map_view_edit","expected_rejection","changed_retry_context","response",changedRetryResponse));
            var staleView=Rpc("tools/call",Obj("name","editor_map_view_edit","arguments",Obj("context_id",S(originalView,"view_context_id"),"request_id","view-stale","operations",new JsonArray(Obj("op","camera_pan","delta_world",new JsonArray(20,20))))));
            Require(staleView["isError"]?.GetValue<bool>()==true,"Stale view context was accepted");
            evidence.Add(Obj("tool","editor_map_view_edit","expected_rejection","stale_view_context","response",staleView.DeepClone()));
            var invalidView=Rpc("tools/call",Obj("name","editor_map_view_edit","arguments",Obj("context_id",S(currentView,"view_context_id"),"request_id","view-atomic-invalid","operations",JsonNode.Parse("""[{"op":"display","option":"overlays","enabled":false},{"op":"camera_focus_cell","cell":[65535,65535]}]"""))));
            Require(invalidView["isError"]?.GetValue<bool>()==true,"Invalid view batch was accepted");
            evidence.Add(Obj("tool","editor_map_view_edit","expected_rejection","invalid_atomic_batch","response",invalidView.DeepClone()));
            var afterInvalidView=Tool("editor_map_view_state",new JsonObject());
            Require(JsonNode.DeepEquals(afterInvalidView["state"],currentView["state"]),"Invalid map view batch leaked a partial edit");
            var zoomedView=Tool("editor_map_view_edit",Obj("context_id",S(afterInvalidView,"view_context_id"),"request_id","view-anchor-pan","operations",JsonNode.Parse("""[{"op":"camera_zoom","zoom":4,"anchor_world":[900,1250]},{"op":"camera_pan","delta_world":[25,-10]}]""")));
            Require(JsonNode.DeepEquals(zoomedView["context"]!["state"]!["camera"]!["center_world"],new JsonArray(875,1215)),"Anchored zoom/pan does not preserve world coordinates");
            var flatView=Tool("editor_map_view_edit",Obj("context_id",S(zoomedView,"context.view_context_id"),"request_id","view-flat-focus","operations",JsonNode.Parse("""[{"op":"mode","mode":"flat"},{"op":"camera_focus_cell","cell":[60,60],"zoom":2},{"op":"display","option":"flat_heights","enabled":false}]""")));
            Require(S(flatView,"context.state.mode")=="flat"&&!B(flatView,"context.state.display.flat_heights"),"Flat map display did not publish");
            var fittedView=Tool("editor_map_view_edit",Obj("context_id",S(flatView,"context.view_context_id"),"request_id","view-framework-fit","operations",JsonNode.Parse("""[{"op":"mode","mode":"framework"},{"op":"camera_fit"}]""")));
            Require(S(fittedView,"context.state.mode")=="framework"&&!B(fittedView,"context.state.camera.fit_pending"),"Map fit was not resolved on the actual viewport");
            var restoreViewOps=new JsonArray(Obj("op","mode","mode",S(originalView,"state.mode")));
            foreach(var flag in originalView["state"]!["display"]!.AsObject())restoreViewOps.Add(Obj("op","display","option",flag.Key,"enabled",flag.Value!.GetValue<bool>()));
            restoreViewOps.Add(Obj("op","camera_set","center_world",originalView["state"]!["camera"]!["center_world"]!.DeepClone(),"zoom",originalView["state"]!["camera"]!["zoom"]!.DeepClone()));
            Tool("editor_map_view_edit",Obj("context_id",S(fittedView,"context.view_context_id"),"request_id","view-restore","operations",restoreViewOps));
            var restoredView=Tool("editor_map_view_state",new JsonObject());
            Require(JsonNode.DeepEquals(restoredView["state"]!["document"],originalView["state"]!["document"]),"View edits changed document identity or revision");
            Require(JsonNode.DeepEquals(restoredView["state"]!["display"],originalView["state"]!["display"]),"Display flags did not restore");
            var context = Tool("editor_get_context", Obj("scope", JsonNode.Parse("{\"rectangle\":[[60,60],[70,70]]}")));
            Require(context["defaults"]!["trees"]!.AsArray().Count > 0, "Wait for real asset library preparation");
            var preview = Tool("map_settings_edit", Obj("context_id", S(context,"context_ref"), "request_id", "smoke-author-preview", "mode", "preview", "operations", new JsonArray(Obj("op","author","author","MCP smoke"))));
            Require(!B(preview,"applied") && S(preview,"preview_status") == "not_requested", "Candidate creation waited for an image");
            var applyArgs = Obj("plan_id", S(preview,"plan_id"), "generation",1,"request_id", "smoke-author-apply");
            var applied = Tool("edit_apply", applyArgs.DeepClone().AsObject());
            Require(B(applied,"applied"), "Apply failed");
            var duplicate = Tool("edit_apply", applyArgs); Require(S(duplicate,"transaction_ref") == S(applied,"transaction_ref"), "Duplicate applied twice");
            var recovered = Tool("editor_job", Obj("op","get","reference", "smoke-author-apply")); Require(S(recovered,"transaction_ref") == S(applied,"transaction_ref"), "Recovery lost result");
            if(applied["image_query"] is JsonNode appliedImageQuery) { var image=Tool(S(appliedImageQuery,"tool"),appliedImageQuery["arguments"]!.DeepClone().AsObject());Require(S(image,"preview_status")=="ready","Explicit image failed"); }
            Undo(applied["context"]!);
            var documentContext=Tool("editor_get_context",Obj("scope",Obj("kind","document")));
            var settings=Tool("map_settings_edit",Obj("context_id",S(documentContext,"context_ref"),"request_id","full-settings","mode","preview","operations",JsonNode.Parse("""[{"op":"rename","title":"MCP full runtime"},{"op":"information","section":"MultiplayerDialogSettings","key":"Money","value":{"op":"set","value":"12345"}},{"op":"room_option","key":"GameSpeed","target":"default","value":3},{"op":"room_option","key":"Credits","target":"forced","value":20000}]""")));
            var mission=Tool("mission_edit",Obj("context_id",S(documentContext,"context_ref"),"request_id","full-mission","mode","preview","parent",Obj("plan_id",S(settings,"plan_id"),"generation",1),"operations",JsonNode.Parse("[{\"op\":\"create\",\"kind\":\"script\",\"id\":\"SCRIPT1\",\"owner\":\"Neutral\"},{\"op\":\"instruction_rows\",\"kind\":\"script\",\"id\":\"SCRIPT1\",\"edit\":{\"op\":\"insert\",\"index\":0}},{\"op\":\"instruction_set\",\"kind\":\"script\",\"id\":\"SCRIPT1\",\"index\":0,\"instruction\":{\"kind\":\"script\",\"opcode\":5,\"parameter\":30}}]")));
            var layout=Tool("map_ui_edit",Obj("context_id",S(documentContext,"context_ref"),"request_id","full-layout","mode","preview","parent",Obj("plan_id",S(mission,"plan_id"),"generation",1),"operations",JsonNode.Parse("""[{"op":"create","name":"Panel","kind":"Row","fields":[]},{"op":"create","name":"Counter","kind":"Text","parent":"Panel","fields":[{"key":"Value","value":{"op":"set","value":"Credits"}}]},{"op":"clone","name":"Counter","new_name":"OtherCounter"},{"op":"template","template":"status","name":"Status"},{"op":"nudge","name":"Status","dx":10,"dy":-3}]""")));
            var tree=Tool("editor_query",Obj("context_id",S(documentContext,"context_ref"),"candidate",Obj("plan_id",S(layout,"plan_id"),"generation",1),"query",Obj("kind","map_ui_tree")));
            Require(I(tree,"total")==6,"Candidate layout lost components");
            var statusPanel=A(tree,"items").First(p=>S(p,"name")=="Status");
            Require(A(statusPanel!,"fields").Any(f=>S(f,"key")=="X"&&S(f,"value")=="14"),"Template nudge does not respect TopRight Hold");
            var room=Tool("editor_query",Obj("context_id",S(documentContext,"context_ref"),"candidate",Obj("plan_id",S(layout,"plan_id"),"generation",1),"query",Obj("kind","room_options")));
            Require(A(room,"items").Any(f=>S(f,"key")=="Credits"&&I(f,"forced")==20000),"Candidate room locks were not preserved");
            var script=Tool("editor_query",Obj("context_id",S(documentContext,"context_ref"),"candidate",Obj("plan_id",S(layout,"plan_id"),"generation",1),"query",Obj("kind","mission_fields","category","script","id","SCRIPT1")));
            Require(A(script,"items").Any(f=>S(f,"key")=="0"&&S(f,"value")=="5,30"),"Candidate chain lost script edits");
            var chainArgs=Obj("plan_id",S(layout,"plan_id"),"generation",1,"request_id","full-chain-apply");
            var chain=Tool("edit_apply",chainArgs.DeepClone().AsObject());
            var repeated=Tool("edit_apply",chainArgs);
            Require(S(chain,"transaction_ref")==S(repeated,"transaction_ref"),"Candidate chain applied twice");
            var reuseContext=Tool("editor_get_context",Obj("scope",Obj("kind","document")));
            var emptyTrigger=Tool("mission_edit",Obj("context_id",S(reuseContext,"context_ref"),"request_id","reuse-empty","mode","apply","operations",new JsonArray(Obj("op","trigger_template","template","empty"))));
            var triggerId=S(emptyTrigger,"results.0.result.id");
            Require(triggerId.Length>0,"Trigger template lost its stable ID");
            var inline=Tool("mission_edit",Obj("context_id",S(emptyTrigger,"context.context_ref"),"request_id","reuse-inline","mode","apply","operations",new JsonArray(Obj("op","row_insert","trigger",triggerId,"list","actions","index",0,"opcode",56),Obj("op","inline_create","slot",Obj("source_kind","trigger","source_id",triggerId,"field","Actions","row",0,"index",2),"definition",Obj("kind","variable","name","Runtime inline variable","owner","Neutral")),Obj("op","trigger_color","triggers",new JsonArray(triggerId),"color","Sky Blue"))));
            var exportedPackage=Tool("editor_query",Obj("context_id",S(inline,"context.context_ref"),"query",Obj("kind","mission_package_export","trigger",triggerId),"limit",100));
            var package=string.Concat(A(exportedPackage,"items").OrderBy(row=>I(row,"chunk")).Select(row=>S(row,"data_base64")));
            Require(Convert.FromBase64String(package).Length>0,"Empty exported mission package");
            File.WriteAllBytes(Path.Combine(output,"acceptance.r2logic"),Convert.FromBase64String(package));
            var packagePreview=Tool("editor_query",Obj("context_id",S(inline,"context.context_ref"),"query",Obj("kind","mission_package_preview","package_base64",package,"remaps",new JsonArray()),"limit",100));
            Require(!B(packagePreview,"items.0.ready"),"Same-name external references were trusted implicitly");
            var remaps=new JsonArray();
            foreach(var requirement in A(packagePreview,"items").Where(row=>S(row,"kind")=="requirement"))remaps.Add(Obj("source",requirement!["source"]!.DeepClone(),"target",S(requirement,"source.id")));
            var importPlan=Tool("mission_edit",Obj("context_id",S(inline,"context.context_ref"),"request_id","reuse-package","mode","preview","operations",new JsonArray(Obj("op","package_import","package_base64",package,"remaps",remaps))));
            var importApplied=Tool("edit_apply",Obj("plan_id",S(importPlan,"plan_id"),"generation",1,"request_id","reuse-package-apply"));
            Require(B(importApplied,"applied"),"Exact package candidate failed to apply");
            var markers=Tool("editor_query",Obj("context_id",S(importApplied,"context.context_ref"),"query",Obj("kind","trigger_markers","trigger",triggerId)));
            Require(S(markers,"items.0.color")=="Sky Blue","Trigger marker was not preserved");
            var fresh=Tool("editor_get_context",Obj("scope",Obj("kind","whole_map")));
            Require(I(fresh,"scope.count")>4096&&I(fresh,"scope.cells.0.0")>=0,"Whole map scope is missing");
            Require(A(Tool("map_inspect",Obj("context_ref",S(fresh,"context_ref"))),"items").Count()==100,"Whole map inspection is not paginated");
            var spatial=Tool("editor_get_context",Obj("scope",JsonNode.Parse("{\"rectangle\":[[60,60],[70,70]]}")));
            var treeType=S(context,"defaults.trees.0");
            var objects=Tool("objects_edit",Obj("context_id",S(spatial,"context_ref"),"request_id","full-object-alias","mode","apply","operations",new JsonArray(Obj("op","place","section","Terrain","type_id",treeType,"cell",new JsonArray(62,62),"alias","tree"),Obj("op","copy","object_id","@tree","cell",new JsonArray(64,62),"alias","copy"))));
            Require(B(objects,"applied"),"Typed object placement failed");
            var moved=Tool("region_edit",Obj("context_id",S(objects,"context.context_ref"),"request_id","full-region","mode","apply","scope_policy","expand","operations",new JsonArray(Obj("op","copy","anchor",new JsonArray(75,75),"layers",Obj("trees",true)))));
            Require(B(moved,"applied"),"Shared region copy failed");
            var tunnelContext=Tool("editor_get_context",Obj("scope",Obj("cells",new JsonArray(new JsonArray(55,55)))));
            var tunnel=Tool("terrain_edit",Obj("context_id",S(tunnelContext,"context_ref"),"request_id","full-tunnel","mode","apply","scope_policy","expand","operations",new JsonArray(Obj("op","tunnel","path",new JsonArray(new JsonArray(55,55),new JsonArray(60,55)),"exit_facing",6,"auto_art",false))));
            var tunnels=Tool("editor_query",Obj("context_id",S(tunnel,"context.context_ref"),"query",Obj("kind","tunnels")));
            Require(A(tunnels,"items").Any(t=>I(t,"entry_direction")==2&&I(t,"exit_facing")==6),"Tunnel direction semantics differ from UI");
            var structureState=Tool("editor_get_state",Obj("capture_context",true));
            var beforeStructureDocument=S(structureState,"document.document_id");
            var structure=Tool("map_structure_edit",Obj("context_id",S(structureState,"application_context_id"),"request_id","full-structure-preview","mode","preview","protection_policy","allow_mission","operation",Obj("op","resize","width",104,"height",104,"offset",new JsonArray(0,0),"local",new JsonArray(2,2,100,96),"fill_level",0,"delete_outside",false)));
            AwaitPlan("edit_status","plan_id",S(structure,"plan_id"),"ready");
            var structureIdentity=Obj("plan_id",S(structure,"plan_id"),"generation",1);
            var structuralQuery=Tool("editor_query",Obj("context_id",S(structureState,"application_context_id"),"candidate",structureIdentity.DeepClone(),"query",Obj("kind","map_settings")));
            Require(I(structuralQuery,"items.0.size.0")==104,"Structural candidate query used the live geometry");
            var structuralImage=Tool("editor_image",Obj("context_id",S(structureState,"application_context_id"),"candidate",structureIdentity.DeepClone(),"rectangle",new JsonArray(new JsonArray(60,60),new JsonArray(70,70))));
            Require(S(structuralImage,"preview_status")=="ready","Prepared structural image failed");
            var structuralApply=Tool("edit_apply",Obj("plan_id",S(structure,"plan_id"),"generation",1,"request_id","full-structure-apply"));
            if(S(structuralApply,"status")!="applied")AwaitPlan("edit_status","plan_id",S(structure,"plan_id"),"applied");
            var structuralContext=Tool("editor_get_context",Obj("scope",Obj("kind","document")));
            Require(S(structuralContext,"document_id")==beforeStructureDocument,"Resize replaced document identity");
            Undo(structuralContext);
            var afterUndo=Tool("editor_get_context",Obj("scope",Obj("kind","document")));
            var oldSize=Tool("editor_query",Obj("context_id",S(afterUndo,"context_ref"),"query",Obj("kind","map_settings")));
            Require(I(oldSize,"items.0.size.0")==100,"Resize did not undo once");
            Tool("history_step",Obj("context_ref",S(afterUndo,"context_ref"),"direction","redo","expected_token",S(afterUndo,"redo_token")));
            Tool("editor_get_context",Obj("scope",Obj("kind","document"))); // Wait for the matching structural scene.
            if(cli.Has("game-dir")) {
                var game=cli.Path("game-dir");
                var state=Tool("editor_get_state",Obj("capture_context",true,"scope",Obj("kind","document")));
                var mapPath=Path.Combine(output,"saved.map");
                Require(!File.Exists(mapPath),"Use a new output folder for save/reopen verification");
                var save=Tool("file_prepare",Obj("context_id",S(state,"context.context_ref"),"request_id","full-prepare-save","operation",Obj("op","save_map","path",mapPath,"overwrite","deny")));
                AwaitPlan("editor_job","",S(save,"file_plan_id"),"ready");
                var saveArgs=Obj("file_plan_id",S(save,"file_plan_id"),"generation",1,"request_id","full-apply-save");
                Tool("file_apply",saveArgs.DeepClone().AsObject());
                AwaitPlan("editor_job","","full-apply-save","complete");
                Require(File.Exists(mapPath)&&new FileInfo(mapPath).Length>0,"Save did not write a map");
                var disk=File.ReadAllText(mapPath);
                Require(disk.Contains("MCP full runtime")&&disk.Contains("[VeraUI.Panel]")&&disk.Contains("[SCRIPT1]")&&disk.Contains("[Tubes]"),"Saved map lost cross-domain edits");
                Tool("file_apply",saveArgs); // Durable receipt reuse must not write twice.
                state=Tool("editor_get_state",Obj("capture_context",true));
                var close=Tool("document_edit",Obj("context_id",S(state,"application_context_id"),"request_id","full-close","mode","apply","operation",Obj("op","close")));
                if(S(close,"status")!="applied")AwaitPlan("edit_status","plan_id",S(close,"plan_id"),"applied");
                state=Tool("editor_get_state",Obj("capture_context",true));Require(S(state,"status")=="no_document","Close retained a map");

                Require(!B(Tool("editor_map_view_state",new JsonObject()),"state.available"),"Map view reports available after close");
                Tool("editor_query",Obj("context_id",S(state,"application_context_id"),"query",Obj("kind","recoveries")));
                var opened=Tool("document_edit",Obj("context_id",S(state,"application_context_id"),"request_id","full-reopen","mode","apply","operation",Obj("op","open","directory",game,"path",mapPath)));
                AwaitPlan("edit_status","plan_id",S(opened,"plan_id"),"applied");
                state=Tool("editor_get_state",Obj("capture_context",true,"scope",Obj("kind","document")));
                var reopened=Tool("editor_query",Obj("context_id",S(state,"context.context_ref"),"query",Obj("kind","map_ui_tree")));
                Require(I(reopened,"total")==6,"Reopened map lost UI components");
                Require(!B(state,"document.dirty"),"Reopened saved map is dirty");
                var recoveryPath=Path.Combine(output,"acceptance.yrrec");
                var recoveredTarget=Path.Combine(output,"recovered-target.map");
                var header=Encoding.UTF8.GetBytes(Obj("version",1,"name","Runtime recovery","directory",game,"target",recoveredTarget,"expected",null,"resource_profile",state["map"]!["resource_revision"]!.DeepClone(),"reads_ares",null).ToJsonString());
                var originalBytes=File.ReadAllBytes(mapPath);
                using(var writer=new BinaryWriter(File.Create(recoveryPath))) {
                    writer.Write(Encoding.ASCII.GetBytes("YRREC01\n"));writer.Write((uint)header.Length);writer.Write(header);writer.Write(originalBytes);
                }
                var recovery=Tool("document_edit",Obj("context_id",S(state,"application_context_id"),"request_id","full-recovery-preview","mode","preview","operation",Obj("op","restore_recovery","path",recoveryPath)));
                AwaitPlan("edit_status","plan_id",S(recovery,"plan_id"),"ready");
                var recoveryIdentity=Obj("plan_id",S(recovery,"plan_id"),"generation",1);
                var recoveredSettings=Tool("editor_query",Obj("context_id",S(state,"application_context_id"),"candidate",recoveryIdentity.DeepClone(),"query",Obj("kind","map_settings")));
                Require(I(recoveredSettings,"items.0.size.0")==104,"Recovery did not retain the resized map");
                Tool("editor_image",Obj("context_id",S(state,"application_context_id"),"candidate",recoveryIdentity,"rectangle",new JsonArray(new JsonArray(60,60),new JsonArray(70,70))));
                Tool("edit_apply",Obj("plan_id",S(recovery,"plan_id"),"generation",1,"request_id","full-recovery-apply"));
                AwaitPlan("edit_status","plan_id",S(recovery,"plan_id"),"applied");
                var restoredState=Tool("editor_get_state",Obj("capture_context",true));
                Require(B(restoredState,"document.dirty")&&S(restoredState,"document.target")==recoveredTarget,"Restored dirty/target provenance is wrong");
                Require(restoredState["document"]!["undo_token"]==null,"Recovery restored unsupported undo history");
                Require(S(restoredState,"map.name")=="Runtime recovery","Recovery label was replaced with its renderer source path");
                Require(File.ReadAllBytes(mapPath).SequenceEqual(originalBytes)&&!File.Exists(recoveredTarget),"Recovery modified an original map");
            }
            evidence.Insert(0, Obj("server", initialized, "client_id",clientId,"tool_count", definitions.Count,"tool_schema_bytes",Encoding.UTF8.GetByteCount(definitions.ToJsonString()),"sources",ToolSources(Self())));
            Write(Path.Combine(output,"results.json"), evidence);
            Console.WriteLine("PASS: preview/PNG, cross-domain candidates, room options, map UI, scripts, inline references, markers, mission packages, object aliases, regions, tunnels, whole-map pagination, deduplication, structural candidates and history"+(cli.Has("game-dir")?", durable save/reopen and exact recovery":""));
            return 0;
        } finally {
            process.StandardInput.Close();
            if(!process.WaitForExit(5000)) process.Kill(entireProcessTree:true);
            File.WriteAllText(Path.Combine(output,"bridge.log"), errors.GetAwaiter().GetResult());
            Write(Path.Combine(output,"results.json"), evidence);
        }
    }
    static string NormalizePath(string path) {
        var full=Path.GetFullPath(path);
        return full.StartsWith(@"\\?\UNC\",StringComparison.OrdinalIgnoreCase)?@"\\"+full[8..]:full.StartsWith(@"\\?\",StringComparison.Ordinal)?full[4..]:full;
    }
}
