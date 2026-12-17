#!/usr/bin/env dotnet
#:property TargetFramework=net10.0
#:property PublishAot=false
#:include lib/Verification.cs
using System.Diagnostics;
using System.Text;
using System.Text.Json.Nodes;
using static V;

return Guard(() => MapSymmetryAcceptance.Run(args));

// The runner owns the disposable editor. This client starts only the official MCP bridge.
static class MapSymmetryAcceptance
{
    static JsonObject Rect(int x1, int y1, int x2, int y2) => Obj("rectangle", new JsonArray(new JsonArray(x1,y1),new JsonArray(x2,y2)));
    static JsonArray Points(params int[][] points) => Arr(points.Select(p => (JsonNode)new JsonArray(p[0],p[1])));
    static JsonObject Axis(string mode="vertical", int offset=0) => Obj("mode",mode,"horizontal_offset",mode=="horizontal"?offset:0,"vertical_offset",mode=="vertical"?offset:0);
    static JsonObject Symmetric(string op, params object?[] fields) { var value=Obj(fields); value["op"]=op; value["symmetry"]=Axis(); return value; }
    static JsonObject Identity(JsonNode value) => Obj("plan_id",S(value,"plan_id"),"generation",1);
    static string CellKey(JsonNode value) => $"{I(value,"cell.0"):D5},{I(value,"cell.1"):D5}";
    static JsonNode Receipt(JsonNode value) { var copy=value.DeepClone().AsObject(); copy.Remove("image_available");copy.Remove("image_hint");return copy; }
    public static int Run(string[] args)
    {
        var cli=new Cli(args,"Verify explicit terrain joint symmetry with actual loaded TEMPERATE templates, directional bridgeheads/decks/huts, contours, water and roads. Uses one caller-owned disposable editor; missing resources fail.","game-dir","bridge output client-id");
        if(cli.Help)return 0;
        string output=cli.Path("output","target/agent-smoke-map-symmetry"),bridge=cli.Path("bridge","target/debug/ra2-map-mcp.exe"),game=cli.Path("game-dir");
        Require(File.Exists(bridge)&&Directory.Exists(game),"Provide an existing official bridge and game directory");
        string? local=Environment.GetEnvironmentVariable("LOCALAPPDATA");
        string normal=Path.Combine(Environment.GetFolderPath(Environment.SpecialFolder.UserProfile),"AppData","Local");
        Require(!string.IsNullOrWhiteSpace(local)&&!string.Equals(Path.GetFullPath(local!).TrimEnd('\\','/'),Path.GetFullPath(normal).TrimEnd('\\','/'),StringComparison.OrdinalIgnoreCase),"Inherit the disposable editor's isolated LOCALAPPDATA");
        NewDirectory(output);
        var calls=new JsonArray();var checks=new JsonObject();var saved=new JsonArray();
        var report=Obj("sources",ToolSources(Self()),"bridge_sha256",HashFile(bridge),"game_directory",game,"localappdata",local,
            "fixture",Obj("map_size",new JsonArray(80,80),"level",4,"observation",Rect(48,48,111,111)),
            "coverage","Official MCP only. Candidate cells/objects are inspected independently, then compared after exact apply/retry/undo/redo and disk reopen. Actual catalogs/planners are required; no skips or synthetic art.");
        using var journal=new StreamWriter(new FileStream(Path.Combine(output,"calls.jsonl"),FileMode.CreateNew),new UTF8Encoding(false)){AutoFlush=true};
        using var wire=new StreamWriter(new FileStream(Path.Combine(output,"stdio.jsonl"),FileMode.CreateNew),new UTF8Encoding(false)){AutoFlush=true};
        using var process=Start(bridge,["--client-id",cli.Text("client-id","map-symmetry-"+Guid.NewGuid().ToString("N"))]);
        var stderr=process.StandardError.ReadToEndAsync();int sequence=0;
        void Send(JsonObject message){message["jsonrpc"]="2.0";wire.WriteLine(Obj("direction","send","message",message).ToJsonString());process.StandardInput.WriteLine(message.ToJsonString());process.StandardInput.Flush();}
        JsonNode Rpc(string method,JsonObject arguments)
        {
            int id=++sequence;Send(Obj("id",id,"method",method,"params",arguments));
            while(true){var line=process.StandardOutput.ReadLineAsync().WaitAsync(TimeSpan.FromSeconds(180)).GetAwaiter().GetResult();Require(line!=null,"Official bridge exited");var response=JsonNode.Parse(line!)!;wire.WriteLine(Obj("direction","receive","message",response).ToJsonString());if(Get(response,"id")==null)continue;Require(I(response,"id")==id&&Get(response,"error")==null,response.ToJsonString());return Required(response,"result").DeepClone();}
        }
        JsonNode Tool(string name,JsonObject input,bool expectedError=false)
        {
            var timer=Stopwatch.StartNew();
            while(true){var response=Rpc("tools/call",Obj("name",name,"arguments",input));var result=Get(response,"structuredContent")?.DeepClone()??JsonNode.Parse(S(A(response,"content").First(c=>S(c,"type")=="text"),"text"))!;bool failed=Get(response,"isError")?.GetValue<bool>()==true||Get(result,"error")!=null;bool retryable=failed&&Get(result,"error.code")?.GetValue<string>()=="editor_busy"&&timer.Elapsed<TimeSpan.FromSeconds(30);var evidence=Obj("tool",name,"input",input,"result",result,"is_error",failed,"expected_error",expectedError||retryable,"retryable",retryable);calls.Add(evidence.DeepClone());journal.WriteLine(evidence.ToJsonString());if(retryable){Thread.Sleep(100);continue;}Require(failed==expectedError,$"{name}: expected error={expectedError}; {result}");return result;}
        }
        void Check(string name,bool condition,string message){checks[name]=condition;Require(condition,message);}
        JsonNode State()=>Tool("editor_get_state",Obj("capture_context",true));
        JsonNode Ready()
        {
            var timer=Stopwatch.StartNew();while(true){var state=State();if(S(state,"status")=="ready"&&!new[]{"loading","assets","refresh","saving","gesture","dialog"}.Any(key=>B(state,"busy."+key)))return state;Require(timer.Elapsed<TimeSpan.FromSeconds(180),"Editor did not become ready: "+state);Thread.Sleep(100);}
        }
        JsonNode Await(string tool,string id,string expected)
        {
            var timer=Stopwatch.StartNew();while(true){var value=Tool(tool,tool=="editor_job"?Obj("op","get","reference",id):Obj("plan_id",id));string status=S(value,"status");if(status==expected)return value;Require(status is not("failed" or "cancelled" or "discarded" or "released"),value.ToJsonString());Require(timer.Elapsed<TimeSpan.FromSeconds(180),"Operation timed out: "+value);Thread.Sleep(100);}
        }
        JsonNode Context(JsonNode? candidate=null,JsonNode? scope=null)
        {
            if(candidate!=null){Require(scope==null,"Use the spatial candidate's exact retained context and scope");return Required(candidate,"context");}
            return Tool("editor_get_context",Obj("scope",scope??Rect(48,48,111,111)));
        }
        JsonArray Query(JsonObject query,JsonNode? candidate=null,JsonNode? contextOverride=null)
        {
            var context=contextOverride??Context(candidate);var rows=new JsonArray();for(int offset=0;;){var input=Obj("context_id",S(context,"context_ref"),"query",query,"offset",offset,"limit",100);if(candidate!=null)input["candidate"]=Identity(candidate);var page=Tool("editor_query",input);foreach(var row in A(page,"items"))rows.Add(row.DeepClone());if(Get(page,"next_offset")==null){Require(rows.Count==I(page,"total"),"Query omitted actual rows");return rows;}int next=I(page,"next_offset");Require(next>offset,"Query made no progress");offset=next;}
        }
        JsonArray ReadTerrain(JsonNode context,JsonNode? candidate=null)
        {
            var rows=new List<JsonNode>();
            for(int offset=0;;){var input=Obj("context_ref",S(context,"context_ref"),"offset",offset);if(candidate!=null)input["candidate"]=Identity(candidate);var page=Tool("map_inspect",input);foreach(var row in A(page,"items").Where(row=>Get(row,"terrain")!=null))rows.Add(Obj("cell",Required(row,"cell"),"terrain",Required(row,"terrain"),"overlay",Required(row,"overlay")));if(Get(page,"next_offset")==null)break;int next=I(page,"next_offset");Require(next>offset,"Inspection made no progress");offset=next;}
            Require(rows.Count==I(context,"scope.count")&&rows.Select(CellKey).Distinct().Count()==rows.Count,"Inspection omitted/duplicated actual cells");
            return Arr(rows.OrderBy(CellKey,StringComparer.Ordinal));
        }
        JsonObject Snapshot(JsonNode? candidate=null,bool whole=false,JsonArray? extraScope=null)
        {
            Require(candidate==null||!whole,"Whole-map queries are reserved for the live document");
            JsonArray rows;var liveContexts=new List<JsonNode>();HashSet<string>? candidateKeys=null;JsonArray? candidateObjects=null;
            if(candidate!=null)
            {
                // Scoped authoring retains the complete affected region, which can
                // be smaller than the observation window. Read the candidate's
                // complete scope, then explicitly read those coordinates live.
                var candidateRows=ReadTerrain(Context(candidate),candidate);
                candidateObjects=Query(Obj("kind","objects"),candidate);
                var cells=Arr(A(candidateRows).Select(row=>Required(row,"cell").DeepClone())
                    .Concat(A(candidateObjects).Select(row=>Required(row,"cell").DeepClone()))
                    .GroupBy(cell=>cell.ToJsonString(),StringComparer.Ordinal).Select(group=>group.First()));
                candidateKeys=A(cells).Select(cell=>CellKey(Obj("cell",cell))).ToHashSet(StringComparer.Ordinal);
                var observationContext=Context();liveContexts.Add(observationContext);
                foreach(var chunk in A(cells).Chunk(4096))liveContexts.Add(Tool("editor_get_context",Obj("scope",Obj("cells",Arr(chunk)))));
                var terrain=A(ReadTerrain(observationContext)).ToDictionary(CellKey);
                foreach(var context in liveContexts.Skip(1))foreach(var row in A(ReadTerrain(context)))terrain[CellKey(row)]=row;
                foreach(var row in A(candidateRows))terrain[CellKey(row)]=row;
                rows=Arr(terrain.Values.OrderBy(CellKey,StringComparer.Ordinal));
            }
            else
            {
                if(whole)liveContexts.Add(Context(null,Obj("kind","whole_map")));
                else if(extraScope!=null)
                {
                    liveContexts.Add(Context());foreach(var chunk in A(extraScope).Chunk(4096))liveContexts.Add(Tool("editor_get_context",Obj("scope",Obj("cells",Arr(chunk)))));
                }
                else liveContexts.Add(Context());
                var terrain=new Dictionary<string,JsonNode>(StringComparer.Ordinal);foreach(var context in liveContexts)foreach(var row in A(ReadTerrain(context)))terrain[CellKey(row)]=row;
                rows=Arr(terrain.Values.OrderBy(CellKey,StringComparer.Ordinal));
            }
            if(!whole)Require(rows.Count>=4096,"Expected every observation cell and requested candidate scope cell");
            var liveObjects=liveContexts.SelectMany(context=>A(Query(Obj("kind","objects"),contextOverride:context))).Select(row=>(JsonNode)Obj("section",Required(row,"section"),"type_id",Required(row,"type_id"),"cell",Required(row,"cell"),"fields",Required(row,"fields"))).GroupBy(row=>row.ToJsonString(),StringComparer.Ordinal).Select(group=>group.First());
            IEnumerable<JsonNode> objectRows=liveObjects;
            if(candidate!=null)
            {
                objectRows=objectRows.Where(row=>!candidateKeys!.Contains(CellKey(row))).Concat(A(candidateObjects!).Select(row=>(JsonNode)Obj("section",Required(row,"section"),"type_id",Required(row,"type_id"),"cell",Required(row,"cell"),"fields",Required(row,"fields"))));
            }
            var objects=Arr(objectRows.OrderBy(row=>row.ToJsonString(),StringComparer.Ordinal));
            return Obj("terrain",rows,"objects",objects);
        }
        JsonNode Cell(JsonNode snapshot,int x,int y)=>A(snapshot,"terrain").Single(row=>I(row,"cell.0")==x&&I(row,"cell.1")==y);
        int Level(JsonNode snapshot,int x,int y)=>I(Cell(snapshot,x,y),"terrain.level");
        void Gui(string id,JsonNode operation){var view=Tool("editor_map_view_state",new JsonObject());Tool("editor_map_view_edit",Obj("context_id",S(view,"view_context_id"),"request_id",id,"operations",new JsonArray(operation.DeepClone())));}
        void History(string direction){var context=Context();Tool("history_step",Obj("context_ref",S(context,"context_ref"),"direction",direction,"expected_token",S(context,direction+"_token")));Ready();}
        void NewMap(string id){var initial=State();var created=Tool("document_edit",Obj("context_id",S(initial,"application_context_id"),"request_id",id+"-map","mode","apply","dirty_policy","discard","operation",Obj("op","new_blank","directory",game,"options",Obj("title","MCP explicit symmetry "+id,"theater","TEMPERATE","width",80,"height",80,"level",4,"players",2))));Await("edit_status",S(created,"plan_id"),"applied");Ready();}
        JsonObject EditArgs(string id,JsonNode operation,JsonNode? parent=null,JsonNode? scope=null)
        {
            var context=Context(parent,scope);var input=Obj("context_id",S(context,"context_ref"),"request_id",id,"mode","preview","scope_policy","expand","operations",new JsonArray(operation.DeepClone()));if(parent!=null)input["parent"]=Identity(parent);return input;
        }
        JsonNode Prepare(string id,JsonNode operation,JsonNode? parent=null,JsonNode? scope=null)=>Tool("terrain_edit",EditArgs(id,operation,parent,scope));
        void Apply(JsonNode plan,string id){var value=Tool("edit_apply",Obj("plan_id",S(plan,"plan_id"),"generation",1,"request_id",id));if(Get(value,"status")?.GetValue<string>()=="preparing")Await("edit_status",S(plan,"plan_id"),"applied");Ready();}
        JsonObject Exercise(string name,JsonNode operation,Action<JsonObject,JsonObject> assert,JsonNode? scope=null,JsonNode? parent=null)
        {
            var state=Ready();var input=EditArgs(name+"-preview",operation,parent,scope);var plan=Tool("terrain_edit",input.DeepClone().AsObject());
            Check(name+"_retained_candidate",!B(plan,"applied")&&I(plan,"changed_targets")>0,"Operation prepared no actual candidate changes");
            var candidateRows=ReadTerrain(Context(plan),plan);var candidateObjects=Query(Obj("kind","objects"),plan);
            var extraScope=Arr(A(candidateRows).Concat(A(candidateObjects)).Select(row=>Required(row,"cell").DeepClone()).GroupBy(cell=>cell.ToJsonString(),StringComparer.Ordinal).Select(group=>group.First()));
            var before=Snapshot(extraScope:extraScope);var expected=Snapshot(plan);Write(Path.Combine(output,name+"-candidate.json"),expected);assert(expected,before);
            Check(name+"_preview_zero_write",Eq(Snapshot(extraScope:extraScope),before)&&Eq(Ready()["document"],state["document"]),"Preview changed live map/history");
            Gui(name+"-later-gui-axis",Obj("op","symmetry","configuration",Axis("horizontal",7)));
            var retried=Tool("terrain_edit",input);
            Check(name+"_frozen_preview_retry",Eq(Receipt(retried),Receipt(plan))&&Eq(Snapshot(plan),expected)&&Eq(Snapshot(extraScope:extraScope),before),"Later GUI preference changed exact retry/candidate/live map");
            var applyInput=Obj("plan_id",S(plan,"plan_id"),"generation",1,"request_id",name+"-apply");var applied=Tool("edit_apply",applyInput.DeepClone().AsObject());if(Get(applied,"status")?.GetValue<string>()=="preparing")applied=Await("edit_status",S(plan,"plan_id"),"applied");
            var afterState=Ready();var after=Snapshot(extraScope:extraScope);Check(name+"_every_candidate_cell_and_object",Eq(after,expected),"Published terrain/overlays/objects differ from exact immutable candidate");
            var retry=Tool("edit_apply",applyInput);Check(name+"_apply_retry",S(retry,"transaction_ref")==S(applied,"transaction_ref")&&Eq(Snapshot(extraScope:extraScope),expected)&&Eq(Ready()["document"],afterState["document"]),"Apply retry changed transaction/map/history");
            History("undo");Check(name+"_one_undo",Eq(Snapshot(extraScope:extraScope),before),"One undo did not restore all prior observed terrain/objects");History("redo");Check(name+"_one_redo",Eq(Snapshot(extraScope:extraScope),expected),"Redo did not restore exact candidate");
            Write(Path.Combine(output,name+"-before.json"),before);Write(Path.Combine(output,name+"-after.json"),after);return expected;
        }
        void Reject(string name,JsonNode operation,JsonNode? scope=null)
        {
            var before=Snapshot();var state=Ready();var input=EditArgs(name,operation,scope:scope);input["mode"]="apply";var refusal=Tool("terrain_edit",input,true);
            Check(name+"_actual_refusal",Get(refusal,"error.code")!=null,"Missing structured refusal");Check(name+"_zero_write",Eq(Snapshot(),before)&&Eq(Ready()["document"],state["document"]),"Rejected joint operation wrote any observed map/history");
        }
        void SaveReopen(string name)
        {
            var before=Snapshot(whole:true);string path=Path.Combine(output,name+".map");var plan=Tool("file_prepare",Obj("context_id",S(Context(),"context_ref"),"request_id",name+"-save-prepare","operation",Obj("op","save_map","path",path,"overwrite","deny")));string id=S(plan,"file_plan_id");Await("editor_job",id,"ready");Tool("file_apply",Obj("file_plan_id",id,"generation",1,"request_id",name+"-save-apply"));Await("editor_job",id,"complete");var state=Ready();Require(File.Exists(path),"Save created no actual map file");string hash=HashFile(path);
            var opened=Tool("document_edit",Obj("context_id",S(state,"application_context_id"),"request_id",name+"-reopen","mode","apply","dirty_policy","discard","operation",Obj("op","open","source","disk","directory",game,"path",path)));Await("edit_status",S(opened,"plan_id"),"applied");var reopened=Ready();var after=Snapshot(whole:true);
            Check(name+"_complete_disk_roundtrip",Eq(after,before)&&HashFile(path)==hash&&!B(reopened,"document.dirty")&&S(reopened,"document.document_id")!=S(state,"document.document_id"),"Save/reopen changed complete numeric terrain/objects or file bytes");Write(Path.Combine(output,name+"-saved-whole.json"),before);Write(Path.Combine(output,name+"-reopened-whole.json"),after);saved.Add(Obj("path",path,"sha256",hash));
        }
        try
        {
            report["server"]=Rpc("initialize",Obj("protocolVersion","2025-11-25","capabilities",new JsonObject(),"clientInfo",Obj("name","map-symmetry-acceptance","version","1")));Send(Obj("method","notifications/initialized"));
            var tools=A(Rpc("tools/list",new JsonObject()),"tools").Select(row=>S(row,"name")).ToHashSet(StringComparer.Ordinal);
            foreach(string name in new[]{"editor_list_sessions","editor_get_state","editor_get_context","editor_query","map_inspect","terrain_edit","edit_apply","history_step","editor_map_view_state","editor_map_view_edit","document_edit","file_prepare","file_apply","editor_job"})Require(tools.Contains(name),"Missing MCP tool: "+name);
            Check("one_isolated_editor",A(Tool("editor_list_sessions",new JsonObject()),"sessions").Count()==1,"Expected one isolated disposable editor");string instance=S(State(),"instance_id");
            NewMap("catalog");var templates=Query(Obj("kind","terrain_templates"));var overlays=Query(Obj("kind","overlay_types"));var buildings=Query(Obj("kind","object_types","section","Structures"));
            Write(Path.Combine(output,"actual-terrain-catalog.json"),templates);Write(Path.Combine(output,"actual-overlay-catalog.json"),overlays);Write(Path.Combine(output,"actual-building-catalog.json"),buildings);
            var geometry=A(templates).Where(row=>I(row,"variant")==0&&Get(row,"template.cells")is JsonArray).GroupBy(row=>I(row,"raw")).ToDictionary(group=>group.Key,group=>Required(group.First(),"template.cells").AsArray());
            Check("real_geometry_required",geometry.Count>20,"Actual loaded terrain catalog is missing geometry");
            Check("real_bridge_decks_required",A(overlays).Any(row=>I(row,"index")==24&&S(row,"type_id")=="BRIDGE1"&&A(row,"prepared_frames").Any(frame=>I(frame)==0))&&A(overlays).Any(row=>I(row,"index")==25&&S(row,"type_id")=="BRIDGE2"&&A(row,"prepared_frames").Any(frame=>I(frame)==9)),"Actual directional bridge deck frames are missing");
            Check("real_repair_hut_required",A(buildings).Any(row=>S(row,"type_id")=="CABHUT"&&B(row,"renderable")&&A(row,"footprint_offsets").Any()),"Actual CABHUT art/foundation is missing");
            var blocker=new[]{"GOLD01","NAWALL","GAWALL"}.Select(id=>A(overlays).FirstOrDefault(row=>S(row,"type_id")==id&&I(row,"index")<255&&A(row,"prepared_frames").Any(frame=>I(frame)==0))).FirstOrDefault(row=>row!=null);Require(blocker!=null,"Need actual prepared non-bridge blocker overlay");string blockerId=S(blocker,"type_id");report["blocker_overlay"]=blocker!.DeepClone();
            JsonNode Geometry(JsonNode row){Require(geometry.TryGetValue(I(row,"terrain.tile"),out var cells),"Cell used terrain outside actual catalog");return cells![I(row,"terrain.sub")]??throw new InvalidDataException("Cell selected an absent template part");}
            bool Water(JsonNode snapshot,int x,int y)=>I(Geometry(Cell(snapshot,x,y)),"terrain")==9;
            var roadTiles=A(templates).Where(row=>I(row,"variant")==0&&S(row,"label").StartsWith("Paved Road",StringComparison.OrdinalIgnoreCase)).Select(row=>I(row,"raw")).ToHashSet();Check("actual_paved_road_templates",roadTiles.Count>0,"Actual prepared paved roads are unavailable");
            bool Road(JsonNode snapshot,int x,int y)=>roadTiles.Contains(I(Cell(snapshot,x,y),"terrain.tile"));
            void Both(string name,JsonObject expected,JsonObject before){var old=A(before,"terrain").ToDictionary(CellKey);var changed=A(expected,"terrain").Where(row=>!Eq(row,old[CellKey(row)])).ToArray();Check(name+"_both_logical_sides",changed.Any(row=>I(row,"cell.0")>I(row,"cell.1")+3)&&changed.Any(row=>I(row,"cell.1")>I(row,"cell.0")+3),"Joint candidate omitted either side of the explicit axis");Check(name+"_only_loaded_templates",changed.All(row=>geometry.ContainsKey(I(row,"terrain.tile"))),"Candidate used unregistered terrain");}

            // Both banks are authored independently; the bridge must plan their directional heads jointly.
            foreach(var (a,b) in new[]{(new[]{66,48},new[]{80,63}),(new[]{94,48},new[]{110,63})})
            foreach(bool reflected in new[]{false,true}){int[] start=reflected?[a[1],a[0]]:a,end=reflected?[b[1],b[0]]:b;var plan=Prepare($"bank-{a[0]}-{reflected}",Obj("op","plateau","base",4),scope:Rect(start[0],start[1],end[0],end[1]));Apply(plan,$"bank-{a[0]}-{reflected}-apply");}
            var high=Symmetric("bridge","start",new JsonArray(78,55),"end",new JsonArray(97,55),"kind","concrete","repair_huts",true);
            Exercise("high-bridge",high,(expected,before)=>{Both("high-bridge",expected,before);Check("bridge_directional_deck_frames",A(expected,"terrain").Any(row=>I(row,"overlay.0")==24&&I(row,"overlay.1")==0)&&A(expected,"terrain").Any(row=>I(row,"overlay.0")==25&&I(row,"overlay.1")==9),"Bridge did not use both native directional decks");var old=A(before,"terrain").ToDictionary(CellKey);var changed=A(expected,"terrain").Where(row=>!Eq(row["terrain"],old[CellKey(row)]["terrain"])).ToArray();var source=changed.Where(row=>I(row,"cell.0")>I(row,"cell.1")+8).Select(row=>I(row,"terrain.tile")).ToHashSet();var reflected=changed.Where(row=>I(row,"cell.1")>I(row,"cell.0")+8).Select(row=>I(row,"terrain.tile")).ToHashSet();Check("bridge_directional_heads",source.Count>=2&&reflected.Count>=2&&!source.SetEquals(reflected),"Bridgeheads were absent or copied without directional recompilation");var huts=A(expected,"objects").Where(row=>S(row,"type_id")=="CABHUT").ToArray();Check("bridge_both_pair_huts",huts.Length==4&&huts.Select(CellKey).Distinct().Count()==4&&huts.All(row=>S(row,"fields.0")=="Neutral"),"Joint bridge did not place exactly four unique neutral repair huts");});SaveReopen("high-bridge");
            // Recreate banks before blocking only the reflected deck, so source is independently valid.
            NewMap("conflict");foreach(var (a,b) in new[]{(new[]{66,48},new[]{80,63}),(new[]{94,48},new[]{110,63})})foreach(bool reflected in new[]{false,true}){int[] start=reflected?[a[1],a[0]]:a,end=reflected?[b[1],b[0]]:b;var plan=Prepare($"conflict-bank-{a[0]}-{reflected}",Obj("op","plateau","base",4),scope:Rect(start[0],start[1],end[0],end[1]));Apply(plan,$"conflict-bank-{a[0]}-{reflected}-apply");}
            var blockerPlan=Prepare("reflected-blocker",Obj("op","overlay","type_id",blockerId,"frame",0,"auto_walls",false),scope:Obj("cells",Points([55,86])));Apply(blockerPlan,"reflected-blocker-apply");
            var sourceOnly=Prepare("source-still-valid",Obj("op","bridge","start",new JsonArray(78,55),"end",new JsonArray(97,55),"kind","concrete"));Check("conflict_source_independently_valid",I(sourceOnly,"changed_targets")>0,"Blocker unexpectedly invalidated the source bridge");
            Reject("bridge-reflected-conflict",high);Reject("inactive-axis-offset-validation",Obj("op","water","symmetry",Obj("mode","off","horizontal_offset",80,"vertical_offset",0)));
            Reject("open-cliff-explicit-boundary",Symmetric("cliff_polyline","path",Points([60,60],[74,60]),"base",4,"high_left",false));
            Reject("pit-cliff-explicit-boundary",Symmetric("cliff_polyline","path",Points([60,60],[74,60],[74,74],[60,74],[60,60]),"base",4,"high_left",true));

            NewMap("joint-plateau");var plateau=Exercise("joint-plateau",Symmetric("plateau","base",4),(expected,before)=>{Both("plateau",expected,before);Check("plateau_union_heights",Level(expected,66,56)==8&&Level(expected,56,66)==8&&Level(expected,61,61)==8&&Level(expected,85,85)==4,"Near-axis plateau union has wrong interior/exterior heights");Check("plateau_no_internal_face",I(Geometry(Cell(expected,61,61)),"height")==0&&I(Geometry(Cell(expected,61,61)),"slope")==0,"Near-axis union retained an internal cliff face");},Rect(60,48,74,62));
            NewMap("joint-cliff");Exercise("joint-cliff",Symmetric("cliff_polyline","path",Points([60,48],[74,48],[74,62],[60,62],[60,48]),"base",4,"high_left",false),(expected,before)=>{Both("cliff",expected,before);Check("closed_cliff_equals_plateau_union",Eq(expected,plateau),"Closed raised contour differs from the identical logical plateau union");});

            NewMap("shifted-water");var shifted=Symmetric("water");shifted["symmetry"]=Axis(offset:5);
            var water=Exercise("shifted-water",shifted,(expected,before)=>{Both("water",expected,before);Check("water_shifted_centers",Water(expected,97,62)&&Water(expected,67,92)&&!Water(expected,55,97),"Water ignored shifted axis or selected wrong reflected footprint");},Rect(90,55,104,69));
            Exercise("shifted-water-cut",Symmetric("water","cut",true).WithAxis(5),(expected,_)=>Check("water_cut_both_centers",!Water(expected,97,62)&&!Water(expected,67,92),"Water cut did not operate on both shifted logical inputs"),Rect(90,55,104,69));
            NewMap("water-polyline");var polygon=Points([90,55],[108,55],[108,73],[90,73]);
            var wetParent=Prepare("wet-parent",Symmetric("water_polyline","path",polygon));var wet=Snapshot(wetParent);
            Exercise("shore-repair-parent",Symmetric("shore_repair"),(expected,before)=>{Both("shore-repair",expected,before);Check("shore_repair_joint_complete_parent",Eq(expected,wet)&&Water(expected,98,63)&&Water(expected,63,98),"Repair changed an already complete joint shoreline or omitted either wet footprint");},parent:wetParent);
            NewMap("water-polyline-publish");Exercise("water-polyline",Symmetric("water_polyline","path",polygon),(expected,before)=>{Both("water-polyline",expected,before);Check("polygon_both_wet",Water(expected,98,63)&&Water(expected,63,98),"Polygon planner omitted a logical water interior");});
            NewMap("water-outline");Exercise("water-outline",Symmetric("water_outline","path",Points([60,70],[63,65],[68,61],[72,60],[75,63],[79,65],[81,70],[80,74],[76,78],[71,80],[66,78],[62,75])),(expected,before)=>{Both("water-outline",expected,before);Check("outline_real_wet_center",Water(expected,70,70),"Closed outline did not fit its actual water interior");});SaveReopen("water-outline");

            NewMap("road-parent");var overlayParent=Prepare("road-parent-overlay",Obj("op","overlay","type_id",blockerId,"frame",0,"auto_walls",false),scope:Obj("cells",Points([108,88])));
            var road=Symmetric("road","path",Points([90,55],[104,55],[110,63]),"style","paved");road["symmetry"]=Axis(offset:3);
            Exercise("road-parent",road,(expected,before)=>{Both("road",expected,before);Check("road_joint_resolved_endpoints",Road(expected,90,55)&&Road(expected,110,63)&&Road(expected,58,87)&&Road(expected,66,107),"Road did not reflect actual routed endpoints across explicit shifted axis");Check("road_parent_not_remirrored",I(Cell(expected,108,88),"overlay.0")==I(blocker!,"index")&&I(Cell(expected,91,105),"overlay.0")==255,"Road mirrored an earlier parent candidate overlay");},parent:overlayParent);SaveReopen("road-parent");
            NewMap("road-axis");var locked=Exercise("road-axis",Symmetric("road_segment","start",new JsonArray(90,55),"end",new JsonArray(104,59),"style","paved","axis_lock",true),(expected,before)=>{Both("road-axis",expected,before);Check("road_axis_projects_before_reflection",Road(expected,104,55)&&Road(expected,55,104)&&!Road(expected,104,59)&&!Road(expected,59,104),"Road axis lock did not project logical endpoint before mirroring");});
            History("undo");var projected=Prepare("road-explicit-projection",Symmetric("road_segment","start",new JsonArray(90,55),"end",new JsonArray(104,55),"style","paved","axis_lock",false));Check("road_locked_equals_explicit_projection",Eq(Snapshot(projected),locked),"Axis-locked joint route differs from its explicit projected endpoints");
            Check("same_isolated_instance",S(Ready(),"instance_id")==instance&&A(Tool("editor_list_sessions",new JsonObject()),"sessions").Count()==1,"Disposable editor changed during acceptance");report["saved_maps"]=saved;checks["complete"]=true;
        }
        catch(Exception error){checks["complete"]=false;report["failure"]=Obj("type",error.GetType().Name,"message",error.Message,"stack",error.StackTrace);Console.Error.WriteLine(error);}
        finally{Write(Path.Combine(output,"calls.json"),calls);process.StandardInput.Close();if(!process.WaitForExit(5000))process.Kill(true);File.WriteAllText(Path.Combine(output,"bridge-stderr.log"),stderr.WaitAsync(TimeSpan.FromSeconds(10)).GetAwaiter().GetResult());}
        return Finish(output,report,checks);
    }
    static JsonObject WithAxis(this JsonObject value,int offset){value["symmetry"]=Axis(offset:offset);return value;}
}
