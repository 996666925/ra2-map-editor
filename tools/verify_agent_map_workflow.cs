#!/usr/bin/env dotnet
#:property TargetFramework=net10.0
#:property PublishAot=false
#:include lib/Verification.cs
using System.Diagnostics;
using System.Text;
using System.Text.Json;
using System.Text.Json.Nodes;
using static V;

return Guard(() => WorkflowAcceptance.Run(args));

// The caller owns one disposable editor. This client starts/stops only its MCP bridge.
static class WorkflowAcceptance
{
    static readonly JsonSerializerOptions Compact = new() { Encoder = System.Text.Encodings.Web.JavaScriptEncoder.UnsafeRelaxedJsonEscaping };
    static JsonObject Rect(int x1, int y1, int x2, int y2) => Obj("rectangle", new JsonArray(new JsonArray(x1, y1), new JsonArray(x2, y2)));
    static JsonObject Identity(JsonNode plan) => Obj("plan_id", S(plan, "plan_id"), "generation", 1);
    static string Key(JsonNode row) => $"{I(row, "cell.0"):D4},{I(row, "cell.1"):D4}";
    static JsonArray Sort(IEnumerable<JsonNode> rows) => new(rows.OrderBy(r => r.ToJsonString(), StringComparer.Ordinal).Select(r => r.DeepClone()).ToArray());
    public static int Run(string[] args)
    {
        var cli = new Cli(args, "Verify GUI clipboard copy/import and exact frozen paste, bounded connected ground fill, inspection, selection/pick, reflected position/facing, startup-garrison movement with its complete mission graph, undo and saved maps. Uses one disposable editor under inherited isolated LOCALAPPDATA; never launches/stops the editor. Output must be new.", "game-dir", "bridge output client-id");
        if (cli.Help) return 0;
        string bridge = cli.Path("bridge", "target/debug/ra2-map-mcp.exe"), game = cli.Path("game-dir"), output = cli.Path("output", "target/agent-smoke-map-workflow");
        string clientId = cli.Text("client-id", "workflow-" + Guid.NewGuid().ToString("N"));
        Require(File.Exists(bridge) && Directory.Exists(game), "Provide an existing --bridge and --game-dir");
        string? local = Environment.GetEnvironmentVariable("LOCALAPPDATA");
        Require(!string.IsNullOrWhiteSpace(local), "Inherit the isolated editor's LOCALAPPDATA");
        string normal = Path.Combine(Environment.GetFolderPath(Environment.SpecialFolder.UserProfile), "AppData", "Local");
        Require(!string.Equals(Path.GetFullPath(local!).TrimEnd('\\','/'), Path.GetFullPath(normal).TrimEnd('\\','/'), StringComparison.OrdinalIgnoreCase), "Use isolated LOCALAPPDATA");
        NewDirectory(output);
        var checks = new JsonObject(); var calls = new JsonArray();
        var report = Obj("sources", ToolSources(Self()), "bridge_sha256", HashFile(bridge), "game_directory", game, "localappdata", local, "client_id", clientId,
            "unavailable", new JsonArray(), "observation_rectangle", new JsonArray(new JsonArray(60,60), new JsonArray(112,112)), "whole_map_scan", false);
        using var journal = new StreamWriter(new FileStream(Path.Combine(output,"calls.jsonl"),FileMode.CreateNew),new UTF8Encoding(false)) { AutoFlush = true };
        BridgeClient? client = null;
        void Check(string name, bool condition, string message) { checks[name] = condition; Require(condition,message); }
        try
        {
            client = new BridgeClient(bridge,clientId,"primary",output,calls,journal);
            JsonNode Tool(string name, JsonObject input, bool error = false) => client.Tool(name,input,error);
            var names = A(client.Rpc("tools/list",new JsonObject()),"tools").Select(t => S(t,"name")).ToHashSet();
            foreach (string name in new[] { "editor_list_sessions","editor_get_state","editor_get_context","editor_query","map_inspect","editor_map_view_state","editor_map_view_edit","objects_edit","terrain_edit","region_edit","document_edit","edit_status","edit_apply","history_step","file_prepare","file_apply","editor_job" })
                Require(names.Contains(name),"Missing MCP tool: "+name);
            JsonNode State() => Tool("editor_get_state",Obj("capture_context",true));
            JsonNode Ready()
            {
                var timer=Stopwatch.StartNew();
                while(true)
                {
                    var state=State();
                    if(!B(state,"busy.loading")&&!B(state,"busy.assets")&&!B(state,"busy.refresh")&&!B(state,"busy.saving")&&!B(state,"busy.gesture")&&!B(state,"busy.dialog")) return state;
                    Require(timer.Elapsed<TimeSpan.FromSeconds(180),"Editor did not become idle"); Thread.Sleep(100);
                }
            }
            JsonNode Await(string tool,string id,string expected)
            {
                var timer=Stopwatch.StartNew();
                while(true)
                {
                    var result=Tool(tool,tool=="editor_job"?Obj("op","get","reference",id):Obj("plan_id",id));
                    string status=S(result,"status"); if(status==expected)return result;
                    Require(status is "preparing" or "ready" or "validating" or "committing" or "saving" or "queued","Unexpected status: "+result);
                    Require(timer.Elapsed<TimeSpan.FromSeconds(180),"Timed out: "+id);Thread.Sleep(100);
                }
            }
            var expectedScopes=new Dictionary<string,HashSet<string>>(StringComparer.Ordinal);
            JsonNode Context(JsonObject? scope=null)
            {
                scope??=Rect(60,60,112,112);
                var captured=Tool("editor_get_context",Obj("scope",scope));
                var expected=new HashSet<string>(StringComparer.Ordinal);
                for(int x=I(scope,"rectangle.0.0");x<=I(scope,"rectangle.1.0");x++)
                    for(int y=I(scope,"rectangle.0.1");y<=I(scope,"rectangle.1.1");y++)expected.Add($"{x:D4},{y:D4}");
                Require(expected.Count==I(captured,"scope.count"),"Fixture rectangle includes unexpected unavailable cells");
                expectedScopes[S(captured,"context_ref")]=expected;return captured;
            }
            JsonNode View()=>Tool("editor_map_view_state",new JsonObject());
            int serial=0;
            JsonNode ViewEdit(params JsonNode[] operations)=>Tool("editor_map_view_edit",Obj("context_id",S(View(),"view_context_id"),"request_id","workflow-view-"+(++serial),"operations",new JsonArray(operations)));
            JsonArray Query(JsonNode context,JsonObject query,JsonNode? plan=null)
            {
                var rows=new JsonArray();
                for(int offset=0;;)
                {
                    var input=Obj("context_id",S(context,"context_ref"),"query",query,"offset",offset,"limit",100); if(plan!=null)input["candidate"]=Identity(plan);
                    var page=Tool("editor_query",input);foreach(var row in A(page,"items"))rows.Add(row.DeepClone());
                    if(Get(page,"next_offset")==null){Require(rows.Count==I(page,"total"),"Query omitted records");return rows;}
                    int next=I(page,"next_offset");Require(next>offset,"Query made no progress");offset=next;
                }
            }
            JsonArray Inspect(JsonNode context)
            {
                var rows=new JsonArray();
                for(int offset=0;;)
                {
                    var page=Tool("map_inspect",Obj("context_ref",S(context,"context_ref"),"offset",offset));
                    foreach(var row in A(page,"items"))rows.Add(row.DeepClone());
                    if(Get(page,"next_offset")==null)break;
                    int next=I(page,"next_offset");Require(next==offset+100,"Inspection pagination omitted records");offset=next;
                }
                var cells=A(rows).Where(r=>Get(r,"terrain")!=null).Select(Key).ToArray();
                var expected=expectedScopes[S(context,"context_ref")];
                Require(cells.Length==expected.Count&&cells.Distinct().Count()==cells.Length&&expected.SetEquals(cells),"Inspection did not return every frozen cell exactly once");
                return rows;
            }
            JsonArray Terrain(JsonNode context)=>Sort(A(Inspect(context)).Where(r=>Get(r,"terrain")!=null).Select(r=>(JsonNode)Obj("cell",Required(r,"cell"),"terrain",Required(r,"terrain"),"overlay",Required(r,"overlay"))));
            JsonArray RawObjects(JsonNode context,JsonNode? plan=null)=>Query(context,Obj("kind","objects"),plan);
            JsonArray Objects(JsonNode context,JsonNode? plan=null)=>Sort(A(RawObjects(context,plan)).Select(r=>(JsonNode)Obj("section",Required(r,"section"),"type_id",Required(r,"type_id"),"cell",Required(r,"cell"),"fields",Required(r,"fields"),"included",Required(r,"included"))));
            JsonObject Snapshot()=>Obj("terrain",Terrain(Context()),"objects",Objects(Context()));
            void Evidence(string name,JsonNode node)=>Write(Path.Combine(output,name+".json"),node);
            JsonNode Preview(string tool,JsonNode context,JsonNode[] operations,string policy="strict")
            {
                var before=Ready();var result=Tool(tool,Obj("context_id",S(context,"context_ref"),"request_id","workflow-preview-"+(++serial),"mode","preview","scope_policy",policy,"operations",new JsonArray(operations)));
                Check("preview_"+serial+"_is_read_only",!B(result,"applied")&&I(result,"changed_targets")>0&&Eq(Ready()["document"],before["document"]),"Preview edited map/history or retained no changes");return result;
            }
            void Apply(JsonNode plan,string name)
            {
                var input=Obj("plan_id",S(plan,"plan_id"),"generation",1,"request_id",name+"-apply");var applied=Tool("edit_apply",input.DeepClone().AsObject());
                if(Get(applied,"status")?.GetValue<string>()=="preparing")applied=Await("edit_status",S(plan,"plan_id"),"applied");
                var state=Ready();var retry=Tool("edit_apply",input);
                Check(name+"_exact_retry",S(applied,"transaction_ref")==S(retry,"transaction_ref")&&Eq(Ready()["document"],state["document"]),"Exact apply retry committed twice");
            }
            void History(string direction){var c=Context();Tool("history_step",Obj("context_ref",S(c,"context_ref"),"direction",direction,"expected_token",S(c,direction+"_token")));Ready();}
            void UndoRedo(string name,JsonNode before,JsonNode after)
            {
                History("undo");var undone=Snapshot();Evidence(name+"-undone",undone);Check(name+"_single_undo",Eq(undone,before),"One undo did not restore "+name);
                History("redo");Check(name+"_single_redo",Eq(Snapshot(),after),"Redo did not restore "+name);
            }
            void Save(string path,string request)
            {
                var prepared=Tool("file_prepare",Obj("context_id",S(Context(),"context_ref"),"request_id",request+"-prepare","operation",Obj("op","save_map","path",path,"overwrite","deny")));
                string id=S(prepared,"file_plan_id");Await("editor_job",id,"ready");Tool("file_apply",Obj("file_plan_id",id,"generation",1,"request_id",request+"-apply"));Await("editor_job",id,"complete");Ready();Require(File.Exists(path),"Save produced no map");
            }
            void Open(string path,string request)
            {
                var previous=Ready();var accepted=Tool("document_edit",Obj("context_id",S(previous,"application_context_id"),"request_id",request,"mode","apply","dirty_policy","discard","operation",Obj("op","open","directory",game,"path",path)));
                var published=Await("edit_status",S(accepted,"plan_id"),"applied");var state=Ready();
                Check(request+"_published_new_document",S(published,"status")=="applied"&&S(state,"document.document_id")!=S(previous,"document.document_id"),"Open did not publish a new document");
            }
            Check("one_isolated_editor",A(Tool("editor_list_sessions",new JsonObject()),"sessions").Count()==1,"Expected one isolated editor");
            var initial=Ready();report["initial_state"]=initial.DeepClone();
            var created=Tool("document_edit",Obj("context_id",S(initial,"application_context_id"),"request_id","workflow-new","mode","apply","dirty_policy","discard","operation",Obj("op","new_blank","directory",game,"options",Obj("title","MCP map workflow acceptance","theater","TEMPERATE","width",100,"height",100,"level",4,"players",2))));
            Await("edit_status",S(created,"plan_id"),"applied");Ready();var context=Context();
            var materials=Query(context,Obj("kind","terrain_materials"));var units=Query(context,Obj("kind","object_types","section","Units"));var buildings=Query(context,Obj("kind","object_types","section","Structures"));
            Evidence("ground-material-catalog",materials);Evidence("unit-catalog",units);Evidence("building-catalog",buildings);
            var unitChoices=A(units).Where(u=>B(u,"renderable")&&A(u,"footprint_offsets").Count()==1).DistinctBy(u=>S(u,"type_id"),StringComparer.Ordinal).OrderBy(u=>S(u,"type_id"),StringComparer.Ordinal).Take(2).ToArray();
            var unit=unitChoices.FirstOrDefault();var otherUnit=unitChoices.Skip(1).FirstOrDefault();
            var building=A(buildings).Where(u=>B(u,"renderable")&&A(u,"footprint_offsets").Count()>1&&A(u,"footprint_offsets").All(c=>I(c,"0") is >=0 and <=3&&I(c,"1") is >=0 and <=3)).OrderBy(u=>A(u,"footprint_offsets").Count()).ThenBy(u=>S(u,"type_id"),StringComparer.Ordinal).FirstOrDefault();
            int clear=I(A(Terrain(Context(Rect(65,65,65,65)))).Single(),"terrain.tile");
            var ground=A(materials).Where(m=>I(m,"material")!=clear&&new[]{"sand","rough","grass","pavement"}.Any(s=>S(m,"label").Contains(s,StringComparison.OrdinalIgnoreCase))).OrderBy(m=>I(m,"material")).FirstOrDefault();
            if(unit==null||otherUnit==null||building==null||ground==null||!A(materials).Any(m=>I(m,"material")==clear))
            {
                ((JsonArray)report["unavailable"]!).Add(Obj("coverage","catalog_fixture","reason","Need two distinct prepared one-cell unit types for filter exclusion controls, small multi-cell building, non-clear Sand/Rough/Grass/Pavement and clear fill materials"));
                Check("actual_resources_available",false,"Required workflow resources unavailable");
            }
            Check("actual_resources_available",true,"Resources unavailable");string unitType=S(unit!,"type_id"),otherUnitType=S(otherUnit!,"type_id"),buildingType=S(building!,"type_id");int material=I(ground!,"material");
            report["selected_resources"]=Obj("unit",unit,"different_type_control",otherUnit,"building",building,"ground",ground,"clear_material",clear);
            // Query the actual GUI placement roster rather than inventing an owner ID.
            var ownerState=View();Evidence("actual-placement-owner-roster",ownerState);
            var owners=A(ownerState,"state.materials.houses").Select(h=>h is JsonValue?S(h):S(h,"id")).Distinct(StringComparer.Ordinal).Take(2).ToArray();
            if(owners.Length<2)
            {
                ((JsonArray)report["unavailable"]!).Add(Obj("coverage","selection_filter_owner_exclusion","reason","Actual GUI placement roster has fewer than two distinct House/country owner IDs","roster",Required(ownerState,"state.materials.houses")));
                Check("actual_distinct_owners_available",false,"Cannot validate owner exclusion without two actual owner IDs");
            }
            Check("actual_distinct_owners_available",true,"Distinct owners unavailable");
            string owner=owners[0],otherOwner=owners[1];report["selected_owner"]=owner;report["different_owner_control"]=otherOwner;
            var fixture=Tool("objects_edit",Obj("context_id",S(context,"context_ref"),"request_id","workflow-fixture","mode","apply","protection_policy","allow_mission","operations",new JsonArray(
                Obj("op","place","section","Units","type_id",unitType,"cell",new JsonArray(72,82),"owner",owner,"properties",Obj("facing",37)),
                Obj("op","place","section","Units","type_id",otherUnitType,"cell",new JsonArray(84,82),"owner",owner),
                Obj("op","place","section","Units","type_id",unitType,"cell",new JsonArray(86,82),"owner",otherOwner),
                Obj("op","place","section","Structures","type_id",buildingType,"cell",new JsonArray(76,82),"owner",owner),Obj("op","waypoint","index",200,"cell",new JsonArray(68,78)))));
            Require(B(fixture,"applied"),"Object fixture did not apply");Ready();
            foreach(var box in new[]{Rect(65,65,67,67),Rect(65,71,66,72),Rect(71,81,73,83)})
            {
                var p=Preview("terrain_edit",Context(box),[Obj("op","ground","material",material,"auto_lat",false)]);Apply(p,"workflow-ground-fixture-"+serial);
            }
            var fixtureSnapshot=Snapshot();Evidence("fixture",fixtureSnapshot);
            // Actual foundation intersection plus mission protection reasons, with a one-cell scope.
            var offsets=A(building!,"footprint_offsets").Where(c=>I(c,"0")!=0||I(c,"1")!=0).ToArray();var edge=offsets.Last();int edgeX=76+I(edge,"0"),edgeY=82+I(edge,"1");
            var beforeRead=Ready();var intersection=Inspect(Context(Rect(edgeX,edgeY,edgeX,edgeY)));Evidence("foundation-intersection",intersection);
            var intersected=A(intersection).Single(r=>Get(r,"object_id")!=null&&S(r,"section")=="Structures");
            Check("inspect_foundation_intersection",Eq(intersected["cell"],new JsonArray(76,82))&&A(intersected,"footprint").Count()==A(building!,"footprint_offsets").Count()&&A(intersected,"footprint_in_scope").Count()==1&&B(intersected,"footprint_complete")&&B(intersected,"writable")&&!B(intersected,"included")&&!B(intersected,"read_only")&&S(intersected,"source")=="current_document","Inspection omitted exact foundation intersection metadata");
            var protectedRows=Inspect(Context(Rect(68,78,68,78)));Evidence("protected-waypoint-inspection",protectedRows);
            Check("inspect_actual_mission_protection",A(protectedRows).All(r=>B(r,"mission_protected")&&A(r,"protection_reasons").Any(reason=>S(reason,"code")=="mission_waypoint")&&I(r,"protection_reason_count")>=1),"Inspection omitted waypoint protection reasons");
            Check("inspection_does_not_edit",Eq(Ready()["document"],beforeRead["document"]),"Inspection edited the map");
            // Independent positive/exclusion controls ensure no individual AND predicate can be ignored.
            var beforeView=Ready();var sourceRect=new JsonArray(new JsonArray(70,80),new JsonArray(88,86));
            var filterFixture=A(RawObjects(Context())).Where(r=>Get(r,"cell")!=null&&I(r,"cell.0")>=70&&I(r,"cell.0")<=88&&I(r,"cell.1")>=80&&I(r,"cell.1")<=86).ToArray();
            Evidence("actual-filter-fixture",new JsonArray(filterFixture.Select(r=>r.DeepClone()).ToArray()));
            Check("actual_filter_exclusion_fixture",filterFixture.Length==4&&filterFixture.Any(r=>S(r,"section")=="Units"&&S(r,"type_id")==otherUnitType&&S(r,"fields.0")==owner&&Eq(r["cell"],new JsonArray(84,82)))&&filterFixture.Any(r=>S(r,"section")=="Units"&&S(r,"type_id")==unitType&&S(r,"fields.0")==otherOwner&&Eq(r["cell"],new JsonArray(86,82)))&&filterFixture.Any(r=>S(r,"section")=="Structures"&&S(r,"fields.0")==owner&&Eq(r["cell"],new JsonArray(76,82))),"Actual map lacks distinct type, owner or section exclusion controls");
            bool Selected(params (int X,int Y)[] expected)
            {
                var actual=A(View(),"state.selection.cells").Select(c=>$"{I(c,"0")},{I(c,"1")}").ToArray();
                return actual.Length==expected.Length&&actual.ToHashSet(StringComparer.Ordinal).SetEquals(expected.Select(p=>$"{p.X},{p.Y}"));
            }
            ViewEdit(Obj("op","selection_filter","action","replace","rectangle",sourceRect,"section","Units"));
            Check("selection_filter_section_exclusion",Selected((72,82),(84,82),(86,82)),"Section filter failed to include all three units and exclude the structure");
            ViewEdit(Obj("op","selection_filter","action","replace","rectangle",sourceRect,"section","Units","type_id",unitType));
            Check("selection_filter_type_exclusion",Selected((72,82),(86,82)),"Type filter failed to exclude the different-type unit while including both matching types");
            ViewEdit(Obj("op","selection_filter","action","replace","rectangle",sourceRect,"section","Units","owner",owner));
            Check("selection_filter_owner_exclusion",Selected((72,82),(84,82)),"Owner filter failed to exclude the different-owner unit while including both matching owners");
            ViewEdit(Obj("op","selection_filter","action","replace","rectangle",sourceRect,"section","Units","type_id",unitType,"owner",owner));
            Check("selection_filter_and",Eq(View()["state"]?["selection"]?["cells"],new JsonArray(new JsonArray(72,82))),"Filter did not select the exact matching unit anchor");
            ViewEdit(Obj("op","selection_filter","action","add","rectangle",sourceRect,"section","Structures","type_id",buildingType,"owner",owner));
            Check("selection_filter_add",A(View(),"state.selection.cells").Count()==2,"Add filter lost an anchor");
            ViewEdit(Obj("op","selection_filter","action","subtract","section","Structures","type_id",buildingType));
            Check("selection_filter_current_subtract",Eq(View()["state"]?["selection"]?["cells"],new JsonArray(new JsonArray(72,82))),"Current-selection subtraction differs");
            ViewEdit(Obj("op","selection_filter","action","replace","rectangle",sourceRect,"section","Aircraft"));
            Check("selection_filter_empty_clears",!A(View(),"state.selection.cells").Any(),"Empty matching filter did not clear selection");
            foreach(string source in new[]{"auto","object"})
            {
                ViewEdit(Obj("op","pick","cell",new JsonArray(72,82),"source",source));var picked=View();Evidence("pick-"+source,picked);
                Check("pick_"+source+"_actual_object",S(picked,"state.tool_id")=="place"&&S(picked,"state.materials.object.section")=="Units"&&S(picked,"state.materials.object.type_id")==unitType&&S(picked,"state.materials.owner")==owner,"Object pick did not set actual material/owner/tool");
            }
            ViewEdit(Obj("op","pick","cell",new JsonArray(65,65),"source","terrain"));var terrainPick=View();Evidence("pick-terrain",terrainPick);
            Check("pick_actual_terrain",S(terrainPick,"state.tool_id")=="terrain"&&S(terrainPick,"state.terrain_mode")=="subtile"&&B(terrainPick,"state.materials.subtiles")&&I(terrainPick,"state.materials.terrain.tile_id")==I(ground!,"tile_id"),"Terrain pick did not select exact catalog tile");
            Check("filter_pick_preserve_live_document",Eq(Ready()["document"],beforeView["document"])&&Eq(Snapshot(),fixtureSnapshot),"Filter/pick changed map/history/dirty state");
            // Copy and export the GUI clipboard in real UTF8 pages; retain exact text and hash.
            var regionLayers=Obj("terrain",true,"overlays",true,"units",true,"structures",true);
            ViewEdit(Obj("op","region_options","configuration",Obj("custom",true,"selection_action","replace","layers",regionLayers)),Obj("op","selection_rect","action","replace","min",new JsonArray(70,80),"max",new JsonArray(80,86)),Obj("op","clipboard_copy"));
            var copied=View();string content=S(copied,"state.clipboard.content_id");var text=new StringBuilder();
            for(int offset=0;;)
            {
                var page=Tool("editor_map_view_state",Obj("clipboard",Obj("content_id",content,"offset",offset,"limit",127)));text.Append(S(page,"clipboard_page.text"));
                if(Get(page,"clipboard_page.next_offset")==null){Require(Encoding.UTF8.GetByteCount(text.ToString())==I(page,"clipboard_page.utf8_bytes"),"Clipboard UTF8 pages omitted bytes");break;}
                int next=I(page,"clipboard_page.next_offset");Require(next>offset,"Clipboard paging made no progress");offset=next;
            }
            string clipboardText=text.ToString();File.WriteAllText(Path.Combine(output,"source.clipboard.txt"),clipboardText,new UTF8Encoding(false));
            Check("clipboard_hash_and_records",Hash(Encoding.UTF8.GetBytes(clipboardText)).Equals(content,StringComparison.OrdinalIgnoreCase)&&I(copied,"state.clipboard.records")==2&&I(copied,"state.clipboard.cells")==77,"Clipboard identity, exact bytes or record count differs");
            report["clipboard_sha256"]=content;
            void Paste(string name,int anchorX,int anchorY,bool import)
            {
                if(import){ViewEdit(Obj("op","clipboard_import","text",clipboardText));Check(name+"_import_identity",S(View(),"state.clipboard.content_id")==content,"Import did not restore exact clipboard");}
                var before=Snapshot();var beforeState=Ready();var c=Context();
                var preview=Preview("region_edit",c,[Obj("op","paste","content_id",content,"anchor",new JsonArray(anchorX,anchorY),"allow_overlap",false,"auto_lat",true,"auto_walls",true)]);
                var candidate=Objects(c,preview);Evidence(name+"-candidate-objects",candidate);
                int dx=anchorX-70,dy=anchorY-80;
                foreach(var source in A(RawObjects(c)).Where(r=>S(r,"section") is "Units" or "Structures"&&I(r,"cell.0")>=70&&I(r,"cell.0")<=80&&I(r,"cell.1")>=80&&I(r,"cell.1")<=86))
                {
                    var expected=source["fields"]!.DeepClone().AsArray();expected[3]=(I(source,"cell.0")+dx).ToString();expected[4]=(I(source,"cell.1")+dy).ToString();
                    Check(name+"_candidate_"+S(source,"section"),A(candidate).Any(r=>S(r,"section")==S(source,"section")&&Eq(r["cell"],new JsonArray(I(source,"cell.0")+dx,I(source,"cell.1")+dy))&&Eq(r["fields"],expected)),"Exact pasted candidate object fields differ");
                }
                // Replace the live clipboard with a different real capture, then clear it entirely.
                ViewEdit(Obj("op","selection_rect","action","replace","min",new JsonArray(65,65),"max",new JsonArray(65,65)),Obj("op","clipboard_copy"));
                Check(name+"_clipboard_changed",S(View(),"state.clipboard.content_id")!=content,"Alternate capture did not change clipboard");
                ViewEdit(Obj("op","clipboard_clear"));Check(name+"_clipboard_cleared",!B(View(),"state.clipboard.present"),"Clipboard did not clear");
                Check(name+"_preview_unchanged",Eq(Ready()["document"],beforeState["document"])&&Eq(Snapshot(),before),"Clipboard/preview edited live map");
                Apply(preview,name);Check(name+"_exact_frozen_candidate",Eq(Objects(Context()),candidate),"Apply used changed clipboard rather than exact prepared bytes");
                var after=Snapshot();var pastedCenter=A(after,"terrain").Single(r=>Eq(r["cell"],new JsonArray(72+dx,82+dy)));
                Check(name+"_actual_pasted_terrain",I(pastedCenter,"terrain.tile")==material&&I(pastedCenter,"terrain.level")==4&&I(pastedCenter,"overlay.0")==255,"Paste omitted actual source ground material/height/overlay");
                Evidence(name+"-before",before);Evidence(name+"-after",after);UndoRedo(name,before,after);
            }
            Paste("copy-paste",90,95,false);Paste("import-paste",100,105,true);
            // The seed's material is a deliberately bounded 3x3 island, with a disconnected control island.
            foreach(bool autoLat in new[]{false,true})
            {
                string name=autoLat?"ground-fill-lat":"ground-fill-exact";var before=Snapshot();var beforeState=Ready();var c=Context(Rect(66,66,66,66));
                var operation=Obj("op","ground_fill","seed",new JsonArray(66,66),"material",clear,"auto_lat",autoLat);
                var refusal=Tool("terrain_edit",Obj("context_id",S(c,"context_ref"),"request_id",name+"-strict","mode","preview","scope_policy","strict","operations",new JsonArray(operation.DeepClone())),true);
                Check(name+"_actual_strict_boundary_refusal",refusal.ToJsonString().Contains("scope_expansion_required",StringComparison.Ordinal)&&Eq(Ready()["document"],beforeState["document"])&&Eq(Snapshot(),before),"Strict fill refusal was not the actual scope boundary or edited live map");
                var preview=Preview("terrain_edit",c,[operation.DeepClone()],"expand");Check(name+"_bounded_scope",I(preview,"context.scope.count") is >=9 and <=81,"Connected fill escaped the small prepared island");Apply(preview,name);
                var after=Snapshot();var oldRows=A(before,"terrain").ToDictionary(Key);var newRows=A(after,"terrain").ToDictionary(Key);
                var changed=newRows.Where(p=>!Eq(p.Value,oldRows[p.Key])).Select(p=>p.Value).ToArray();
                Check(name+"_connected_ground",changed.Length>=9&&changed.Length<=81&&changed.All(r=>I(r,"cell.0") is >=63 and <=69&&I(r,"cell.1") is >=63 and <=69)&&Enumerable.Range(65,3).All(x=>Enumerable.Range(65,3).All(y=>I(newRows[$"{x:D4},{y:D4}"],"terrain.tile")==clear)),"Connected fill omitted island cells or crossed to disconnected material");
                Check(name+"_height_and_objects_preserved",A(after,"terrain").All(r=>I(r,"terrain.level")==I(oldRows[Key(r)],"terrain.level")&&I(r,"terrain.ice")==I(oldRows[Key(r)],"terrain.ice")&&Eq(r["overlay"],oldRows[Key(r)]["overlay"]))&&Eq(after["objects"],before["objects"]),"Ground fill changed heights, ice, overlays or objects");
                Evidence(name+"-before",before);Evidence(name+"-after",after);UndoRedo(name,before,after);
                if(!autoLat){History("undo");Check("ground_fill_restored_for_lat_case",Eq(Snapshot(),before),"Could not restore exact fill source");}
            }
            // Reflect a single directional object on both axes, using actual mapping plus independent numeric expectations.
            foreach(var mirror in new[]{("vertical",0,82,72,155),("horizontal",-40,78,88,27)})
            {
                var before=Snapshot();var c=Context(Rect(72,82,72,82));var mapping=Query(c,Obj("kind","symmetry_mapping","axis",mirror.Item1,"offset",mirror.Item2,"cells",new JsonArray(new JsonArray(72,82))));Evidence("mirror-"+mirror.Item1+"-mapping",mapping);
                Check("mirror_"+mirror.Item1+"_actual_mapping",mapping.Count==1&&B(mapping[0],"available")&&Eq(mapping[0]?["target"],new JsonArray(mirror.Item3,mirror.Item4)),"Queried reflection disagrees with independent coordinate expectations");
                var preview=Preview("region_edit",c,[Obj("op","mirror","axis",mirror.Item1,"offset",mirror.Item2,"layers",Obj("units",true),"allow_overlap",false,"auto_lat",true,"auto_walls",true)],"expand");
                var candidate=Objects(c,preview);Check("mirror_"+mirror.Item1+"_candidate_position_facing",A(candidate).Any(r=>S(r,"section")=="Units"&&S(r,"type_id")==unitType&&Eq(r["cell"],new JsonArray(mirror.Item3,mirror.Item4))&&int.Parse(S(r,"fields.5"),System.Globalization.CultureInfo.InvariantCulture)==mirror.Item5),"Reflected candidate position/facing differs from independent expectations");
                Apply(preview,"mirror-"+mirror.Item1);Check("mirror_"+mirror.Item1+"_exact_apply",Eq(Objects(Context()),candidate),"Mirror publication differs from candidate");var after=Snapshot();Evidence("mirror-"+mirror.Item1+"-after",after);UndoRedo("mirror-"+mirror.Item1,before,after);
            }
            // ObjectTypes identifies real resources; the typed preview planner checks effective Rules eligibility.
            JsonArray Ini(string section,JsonNode? plan=null)=>Sort(A(Query(Context(),Obj("kind","ini_fields","section",section),plan)).Select(r=>(JsonNode)Obj("key",Required(r,"key"),"value",Required(r,"value"),"raw_bytes",Required(r,"raw_bytes"))));
            var infantryCatalog=Query(Context(),Obj("kind","object_types","section","Infantry"));Evidence("garrison-infantry-catalog",infantryCatalog);
            var garrisonBuildings=A(buildings).Where(b=>B(b,"renderable")&&A(b,"footprint_offsets").Any()&&A(b,"footprint_offsets").All(c=>I(c,"0") is >=-5 and <=5&&I(c,"1") is >=-5 and <=5))
                .OrderBy(b=>S(b,"type_id")=="NABNKR"?0:1).ThenBy(b=>A(b,"footprint_offsets").Count()).ThenBy(b=>S(b,"type_id"),StringComparer.Ordinal).ToArray();
            var garrisonInfantry=A(infantryCatalog).Where(i=>B(i,"renderable")).OrderBy(i=>S(i,"type_id")=="E1"?0:1).ThenBy(i=>S(i,"type_id"),StringComparer.Ordinal).ToArray();
            Check("garrison_catalog_candidates_available",garrisonBuildings.Length>0&&garrisonInfantry.Length>0,"Actual catalog has no prepared building/infantry candidates for garrison verification");
            var qualificationBaseline=Snapshot();var qualificationState=Ready();Check("garrison_fixture_starts_without_configuration",Ini("EditorStartupGarrison").Count==0,"Unexpected pre-existing garrison configuration");
            JsonNode? garrisonFixture=null,garrisonBuilding=null,garrisonInfantryType=null;var qualification=new JsonArray();
            foreach(var candidateBuilding in garrisonBuildings)
            {
                foreach(var candidateInfantry in garrisonInfantry)
                {
                    var probe=client.Probe("objects_edit",Obj("context_id",S(Context(),"context_ref"),"request_id","workflow-garrison-qualify-"+(++serial),"mode","preview","protection_policy","allow_mission","operations",new JsonArray(
                        Obj("op","place","section","Structures","type_id",S(candidateBuilding,"type_id"),"cell",new JsonArray(90,70),"owner",owner,"properties",Obj("startup_garrison",Obj("op","set","value",S(candidateInfantry,"type_id")))))),out bool rejected);
                    qualification.Add(Obj("building",S(candidateBuilding,"type_id"),"infantry",S(candidateInfantry,"type_id"),"rejected",rejected,"result",probe));
                    Require(Eq(Ready()["document"],qualificationState["document"])&&Eq(Snapshot(),qualificationBaseline),"Garrison eligibility preview changed the live map or history");
                    if(!rejected){garrisonFixture=probe;garrisonBuilding=candidateBuilding;garrisonInfantryType=candidateInfantry;break;}
                    string reason=probe.ToJsonString();
                    bool noCapacity=reason.Contains("这类建筑没有可用的驻军容量",StringComparison.Ordinal)||reason.Contains("This building type has no usable garrison capacity",StringComparison.Ordinal);
                    bool notOccupier=reason.Contains("请选择具有驻军能力的步兵",StringComparison.Ordinal)||reason.Contains("Select infantry that can garrison a building",StringComparison.Ordinal);
                    Require(noCapacity||notOccupier,"Unexpected failure while qualifying actual garrison resources: "+probe);
                    if(noCapacity)break;
                }
                if(garrisonFixture!=null)break;
            }
            Evidence("garrison-resource-qualification",qualification);
            Check("actual_garrison_resources_available",garrisonFixture!=null&&garrisonBuilding!=null&&garrisonInfantryType!=null,"No actual catalog building/infantry pair supports startup garrison; scenario cannot pass");
            report["selected_garrison_resources"]=Obj("building",garrisonBuilding,"infantry",garrisonInfantryType,"qualification","typed objects_edit preview using effective Rules");
            Require(I(garrisonFixture!,"changed_targets")>0&&!B(garrisonFixture!,"applied"),"Garrison qualification did not retain a real candidate");Apply(garrisonFixture!,"garrison-fixture");
            string garrisonBuildingType=S(garrisonBuilding!,"type_id"),garrisonInfantryId=S(garrisonInfantryType!,"type_id");
            var configuration=A(Ini("EditorStartupGarrison")).Single();string buildingKey=S(configuration,"key"),configurationValue=S(configuration,"value");var deployment=configurationValue.Split(',');
            Require(deployment.Length==4&&deployment[0].StartsWith("EDGAR",StringComparison.Ordinal)&&int.TryParse(deployment[1],out int waypoint)&&waypoint is >=120 and <=18277&&deployment[2]==garrisonInfantryId&&int.TryParse(deployment[3],out int capacity)&&capacity is >=1 and <=255,"Generated garrison deployment has invalid identity, waypoint, infantry or capacity");
            string deploymentId=deployment[0];int privateWaypoint=int.Parse(deployment[1],System.Globalization.CultureInfo.InvariantCulture),garrisonCount=int.Parse(deployment[3],System.Globalization.CultureInfo.InvariantCulture);
            var garrisonSource=A(RawObjects(Context())).Single(r=>S(r,"section")=="Structures"&&S(r,"type_id")==garrisonBuildingType&&Eq(r["cell"],new JsonArray(90,70)));
            var garrisonFields=Required(garrisonSource,"fields").DeepClone().AsArray();
            string WaypointToken(int index){string token="";for(int ordinal=index+1;ordinal>0;ordinal/=26){ordinal--;token=(char)('A'+ordinal%26)+token;}return token;}
            string IniValue(string section,string key,JsonNode? plan=null)=>S(A(Ini(section,plan)).Single(r=>S(r,"key")==key),"value");
            JsonObject GarrisonGraph(JsonNode? plan=null)
            {
                var graph=new JsonObject();foreach(string section in new[]{"EditorStartupGarrison","TaskForces","ScriptTypes","TeamTypes","Triggers","Events","Actions","Tags",deploymentId+"F",deploymentId+"S",deploymentId+"T"})graph[section]=Ini(section,plan);return graph;
            }
            void AssertGarrison(string label,int x,int y,JsonNode? plan=null)
            {
                var c=Context();var record=A(RawObjects(c,plan)).Single(r=>S(r,"section")=="Structures"&&S(r,"type_id")==garrisonBuildingType&&Eq(r["cell"],new JsonArray(x,y)));
                var property=A(Query(c,Obj("kind","object_properties","object_id",S(record,"object_id")),plan)).Single(r=>S(r,"key")=="startup_garrison");
                Check(label+"_typed_garrison",S(property,"value")==garrisonInfantryId&&B(property,"writable")&&S(property,"source")=="managed_mission_graph","Typed garrison property was lost");
                // Buildings and waypoints are typed records; ini_fields returns ordinary INI fields.
                var expectedFields=garrisonFields.DeepClone().AsArray();expectedFields[3]=x.ToString(System.Globalization.CultureInfo.InvariantCulture);expectedFields[4]=y.ToString(System.Globalization.CultureInfo.InvariantCulture);
                Check(label+"_configuration",IniValue("EditorStartupGarrison",buildingKey,plan)==configurationValue&&Eq(record["fields"],expectedFields)
                    &&A(record,"raw_bytes").Select(b=>(byte)I(b)).SequenceEqual(Encoding.UTF8.GetBytes(string.Join(",",A(expectedFields).Select(f=>S(f)))))
                    &&B(record,"writable")&&!B(record,"included")&&S(record,"source")=="current_document","Garrison configuration or exact building record changed beyond its coordinates");
                foreach(var registry in new[]{("TaskForces","F"),("ScriptTypes","S"),("TeamTypes","T")})Check(label+"_registry_"+registry.Item1,A(Ini(registry.Item1,plan)).Count(r=>S(r,"value")==deploymentId+registry.Item2)==1,"Generated garrison definition registry missing or duplicated");
                Check(label+"_native_graph",IniValue("Triggers",deploymentId+"R",plan)==$"Neutral,<none>,Startup garrison {deploymentId},0,1,1,1,0"&&IniValue("Events",deploymentId+"R",plan)=="1,13,0,1"&&IniValue("Actions",deploymentId+"R",plan)==$"1,7,1,{deploymentId}T,0,0,0,0,A"&&IniValue("Tags",deploymentId+"G",plan)==$"0,Startup garrison {deploymentId},{deploymentId}R","Generated native trigger/tag/event/action graph differs");
                Check(label+"_team",IniValue(deploymentId+"T","House",plan)==owner&&IniValue(deploymentId+"T","Script",plan)==deploymentId+"S"&&IniValue(deploymentId+"T","TaskForce",plan)==deploymentId+"F"&&IniValue(deploymentId+"T","Waypoint",plan)==WaypointToken(privateWaypoint)&&IniValue(deploymentId+"T","Reinforce",plan)=="no"&&IniValue(deploymentId+"T","AreTeamMembersRecruitable",plan)=="no","Generated team binding or waypoint token differs");
                Check(label+"_force_and_script",IniValue(deploymentId+"F","0",plan)==$"{garrisonCount},{garrisonInfantryId}"&&IniValue(deploymentId+"S","0",plan)=="64,0"&&IniValue(deploymentId+"S","1",plan)=="5,1"&&IniValue(deploymentId+"S","2",plan)=="6,1","Generated task force or retry script differs");
                string waypointIndex=privateWaypoint.ToString(System.Globalization.CultureInfo.InvariantCulture),waypointValue=(y*1000+x).ToString(System.Globalization.CultureInfo.InvariantCulture);
                var managedWaypoints=A(RawObjects(c,plan)).Where(r=>S(r,"section")=="Waypoints").Where(r=>A(Query(c,Obj("kind","object_properties","object_id",S(r,"object_id")),plan)).Any(p=>S(p,"key")=="index"&&S(p,"value")==waypointIndex)).ToArray();
                Check(label+"_private_waypoint",managedWaypoints.Length==1&&Eq(managedWaypoints[0]["cell"],new JsonArray(x,y))
                    &&A(managedWaypoints[0],"fields").Count()==1&&S(A(managedWaypoints[0],"fields").Single())==waypointValue
                    &&A(managedWaypoints[0],"raw_bytes").Select(b=>(byte)I(b)).SequenceEqual(Encoding.ASCII.GetBytes(waypointValue)),"Private garrison waypoint identity, coordinates or exact bytes differ");
            }
            AssertGarrison("garrison_before_move",90,70);var garrisonBefore=Snapshot();var graphBefore=GarrisonGraph();Evidence("garrison-before-move",Obj("map",garrisonBefore,"graph",graphBefore));
            var garrisonRecord=A(RawObjects(Context())).Single(r=>S(r,"section")=="Structures"&&S(r,"type_id")==garrisonBuildingType&&Eq(r["cell"],new JsonArray(90,70)));
            var moveState=Ready();var garrisonMove=Tool("objects_edit",Obj("context_id",S(Context(),"context_ref"),"request_id","workflow-garrison-move","mode","preview","protection_policy","allow_mission","operations",new JsonArray(Obj("op","move","objects",new JsonArray(S(garrisonRecord,"object_id")),"delta",new JsonArray(12,0)))));
            Check("garrison_move_preview_read_only",!B(garrisonMove,"applied")&&I(garrisonMove,"changed_targets")>0&&Eq(Ready()["document"],moveState["document"])&&Eq(Snapshot(),garrisonBefore)&&Eq(GarrisonGraph(),graphBefore),"Garrison move preview changed live state");
            AssertGarrison("garrison_move_candidate",102,70,garrisonMove);Check("garrison_move_candidate_complete_graph",Eq(GarrisonGraph(garrisonMove),graphBefore),"Moving candidate changed or deleted garrison configuration/mission graph");
            Apply(garrisonMove,"garrison-move");AssertGarrison("garrison_move_applied",102,70);var garrisonAfter=Snapshot();Check("garrison_move_preserves_complete_graph",Eq(GarrisonGraph(),graphBefore),"Moving building changed or deleted garrison graph");Evidence("garrison-after-move",Obj("map",garrisonAfter,"graph",GarrisonGraph()));
            History("undo");AssertGarrison("garrison_move_undo",90,70);Check("garrison_move_single_undo",Eq(Snapshot(),garrisonBefore)&&Eq(GarrisonGraph(),graphBefore),"One undo did not restore building, private waypoint and complete garrison graph");
            History("redo");AssertGarrison("garrison_move_redo",102,70);Check("garrison_move_single_redo",Eq(Snapshot(),garrisonAfter)&&Eq(GarrisonGraph(),graphBefore),"One redo did not restore moved building, private waypoint and complete garrison graph");
            var final=Snapshot();var savedGarrisonGraph=GarrisonGraph();Evidence("saved-garrison-graph",savedGarrisonGraph);Evidence("saved-snapshot",final);string mapPath=Path.Combine(output,"workflow.map");Save(mapPath,"workflow-save");string savedHash=HashFile(mapPath);Open(mapPath,"workflow-reopen");
            var reopened=Snapshot();Evidence("reopened-snapshot",reopened);Check("save_reopen_exact_local_data",Eq(reopened,final)&&!B(Ready(),"document.dirty")&&HashFile(mapPath)==savedHash,"Save/reopen changed exact object fields, bounded terrain, overlays or file bytes");report["saved_map"]=Obj("path",mapPath,"sha256",savedHash);
            AssertGarrison("garrison_save_reopen",102,70);Check("garrison_save_reopen_complete_graph",Eq(GarrisonGraph(),savedGarrisonGraph),"Save/reopen lost exact garrison configuration, registries or mission definitions");Evidence("reopened-garrison-graph",GarrisonGraph());
            // Map-local resources make a real read-only include, without writing to the game directory.
            string includeDir=Path.Combine(output,"include-resources");Directory.CreateDirectory(includeDir);string includeName="workflow-include.ini";
            var originalBuilding=A(RawObjects(Context())).Single(r=>S(r,"section")=="Structures"&&Eq(r["cell"],new JsonArray(76,82)));
            var fields=originalBuilding["fields"]!.DeepClone().AsArray();fields[3]="85";fields[4]="85";
            File.WriteAllText(Path.Combine(includeDir,includeName),"[Structures]\r\n7701="+string.Join(",",A(fields).Select(f=>S(f)))+"\r\n",new UTF8Encoding(false));
            string includedMap=Path.Combine(output,"workflow-included.map");File.Copy(mapPath,includedMap);File.AppendAllText(includedMap,"\r\n[$Include]\r\n0="+includeName+"\r\n",Encoding.ASCII);
            Write(includedMap+".assets.json",Obj("directories",new JsonArray(Obj("path","include-resources","base","map"))));Open(includedMap,"workflow-open-included");
            beforeRead=Ready();int ix=85+I(edge,"0"),iy=85+I(edge,"1");var includedRows=Inspect(Context(Rect(ix,iy,ix,iy)));Evidence("included-foundation-inspection",includedRows);
            var included=A(includedRows).Single(r=>Get(r,"object_id")!=null&&B(r,"included")&&S(r,"section")=="Structures");
            Check("inspect_actual_included_read_only",S(included,"object_id").StartsWith("included:",StringComparison.Ordinal)&&Field(included,"object_ref")==null&&!B(included,"writable")&&B(included,"read_only")&&S(included,"source")=="resolved_include"&&B(included,"footprint_complete")&&Eq(included["cell"],new JsonArray(85,85))&&A(included,"footprint_in_scope").Count()==1&&A(included,"protection_reasons").Any(r=>S(r,"code")=="included_read_only"),"Actual include inspection omitted read-only provenance or foundation data");
            Check("include_inspection_preserves_document",Eq(Ready()["document"],beforeRead["document"]),"Include inspection edited document/history");
            Check("same_isolated_editor",S(Ready(),"instance_id")==S(initial,"instance_id")&&A(Tool("editor_list_sessions",new JsonObject()),"sessions").Count()==1,"Editor instance changed");report["final_document"]=Required(Ready(),"document").DeepClone();checks["complete"]=true;
        }
        catch(Exception error){checks["complete"]=false;report["failure"]=Obj("type",error.GetType().Name,"message",error.Message,"stack",error.StackTrace);Console.Error.WriteLine(error);}
        finally{client?.Dispose();Write(Path.Combine(output,"calls.json"),Obj("checks",checks,"calls",calls,"sources",ToolSources(Self())));}
        return Finish(output,report,checks);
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
                Rpc("initialize", Obj("protocolVersion", "2025-11-25", "capabilities", new JsonObject(), "clientInfo", Obj("name", "map-workflow-acceptance", "version", "1")));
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
        public JsonNode Tool(string name, JsonObject input, bool expectedError = false) => CallTool(name,input,expectedError,out _);
        public JsonNode Probe(string name,JsonObject input,out bool error) => CallTool(name,input,null,out error);
        JsonNode CallTool(string name,JsonObject input,bool? expectedError,out bool error)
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
            error = Get(response, "isError")?.GetValue<bool>() == true || Get(result, "error") != null;
            var evidence = Obj("client_id", clientId, "tool", name, "input", input, "result", result, "is_error", error, "expected_error", expectedError);
            calls.Add(evidence.DeepClone());
            journal.WriteLine(evidence.ToJsonString(Compact));
            Console.WriteLine($"{clientId} {name}: error={error} status={Get(result, "status")}");
            Require(!expectedError.HasValue || error == expectedError.Value, $"{name}: expected error={expectedError}; {result}");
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
