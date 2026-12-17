#!/usr/bin/env dotnet
#:property TargetFramework=net10.0
#:property PublishAot=false
#:include lib/Verification.cs
using System.Diagnostics;
using System.Text;
using System.Text.Json;
using System.Text.Json.Nodes;
using static V;

return Guard(() => MapBrushAcceptance.Run(args));

// The caller owns one disposable editor and its isolated LOCALAPPDATA. This
// client starts only official MCP bridges, and never launches/stops an editor.
static class MapBrushAcceptance
{
    static readonly string[] Sections = ["Structures", "Units", "Infantry", "Aircraft", "Terrain", "Smudge"];
    static readonly JsonSerializerOptions Compact = new() { Encoder = System.Text.Encodings.Web.JavaScriptEncoder.UnsafeRelaxedJsonEscaping };
    static JsonObject Rect(int x1 = 60, int y1 = 60, int x2 = 112, int y2 = 112) => Obj("rectangle", PathCells([[x1,y1],[x2,y2]]));
    static JsonArray PathCells(int[][] cells) => Arr(cells.Select(c => (JsonNode)new JsonArray(c[0],c[1])));
    static JsonObject Identity(JsonNode plan) => Obj("plan_id", S(plan,"plan_id"), "generation", 1);
    static JsonArray Sorted(IEnumerable<JsonNode> rows) => Arr(rows.OrderBy(r => r.ToJsonString(),StringComparer.Ordinal));
    static JsonArray Normalize(JsonNode rows) => Sorted(A(rows).Select(r => (JsonNode)Obj("section",Required(r,"section"),"type_id",Required(r,"type_id"),"cell",Required(r,"cell"),"fields",Required(r,"fields"),"raw_bytes",Required(r,"raw_bytes"),"included",Required(r,"included"))));
    static JsonNode Receipt(JsonNode input)
    {
        var value=input.DeepClone().AsObject();
        foreach(string key in new[]{"saved_image","image_available","image_hint"})value.Remove(key);
        if(Get(value,"image") is JsonObject image)image.Remove("data");
        return value;
    }
    static JsonObject Brush(string section,string type,int[][] path,bool overlap=false)
    {
        var properties=section is "Structures" or "Units" or "Infantry" or "Aircraft" ? Obj("health",173,"facing",37) : new JsonObject();
        if(section=="Infantry")properties["fields"]=new JsonArray(Obj("index",5,"value","1"));
        return Obj("op","brush","section",section,"type_id",type,"path",PathCells(path),"owner","Neutral","properties",properties,"allow_overlap",overlap,"auto_walls",true);
    }

    public static int Run(string[] args)
    {
        var cli=new Cli(args,"Verify all six real-resource path brushes through the official MCP bridge: interpolation, anchor/foundation deduplication, skip reports, policy rejection, frozen candidates/descendants/retries, single undo/redo, save and independent reopen/disk readback. Replaces one disposable editor map; output must be fresh and LOCALAPPDATA isolated.","game-dir","bridge output client-id");
        if(cli.Help)return 0;
        string bridge=cli.Path("bridge","target/debug/ra2-map-mcp.exe"),game=cli.Path("game-dir"),output=cli.Path("output","target/agent-smoke-map-brush");
        string clientId=cli.Text("client-id","brush-"+Guid.NewGuid().ToString("N"));
        Require(File.Exists(bridge)&&Directory.Exists(game),"Provide an existing --bridge and --game-dir");
        string? local=Environment.GetEnvironmentVariable("LOCALAPPDATA");
        Require(!string.IsNullOrWhiteSpace(local),"Inherit the disposable editor's isolated LOCALAPPDATA");
        string normal=Path.Combine(Environment.GetFolderPath(Environment.SpecialFolder.UserProfile),"AppData","Local");
        Require(!string.Equals(Path.GetFullPath(local!).TrimEnd('\\','/'),Path.GetFullPath(normal).TrimEnd('\\','/'),StringComparison.OrdinalIgnoreCase),"Use isolated LOCALAPPDATA");
        NewDirectory(output);
        var calls=new JsonArray();var checks=new JsonObject();var catalog=new JsonObject();
        var report=Obj("sources",ToolSources(Self()),"bridge_sha256",HashFile(bridge),"game_directory",game,"localappdata",local,"client_id",clientId,"selected_resources",catalog,"unavailable",new JsonArray(),"observation_rectangle",Required(Rect(),"rectangle"));
        using var journal=new StreamWriter(new FileStream(Path.Combine(output,"calls.jsonl"),FileMode.CreateNew),new UTF8Encoding(false)){AutoFlush=true};
        BridgeClient? client=null;
        var frozen=new Dictionary<string,JsonArray>(StringComparer.Ordinal);
        void Check(string name,bool condition,string message){checks[name]=condition;Require(condition,message);}
        void Evidence(string name,JsonNode value)=>Write(Path.Combine(output,name+".json"),value);
        try
        {
            client=new BridgeClient(bridge,clientId,"primary",output,calls,journal);
            JsonNode Tool(string tool,JsonObject input,bool error=false)=>client.Tool(tool,input,error);
            JsonNode State()=>Tool("editor_get_state",Obj("capture_context",true));
            JsonNode Ready()
            {
                var timer=Stopwatch.StartNew();
                while(true)
                {
                    var state=State();
                    if(new[]{"loading","assets","refresh","saving","gesture","dialog"}.All(key=>!B(state,"busy."+key)))return state;
                    Require(timer.Elapsed<TimeSpan.FromSeconds(180),"Editor did not become idle");Thread.Sleep(100);
                }
            }
            JsonNode Await(string tool,string reference,string status)
            {
                var timer=Stopwatch.StartNew();
                while(true)
                {
                    var result=Tool(tool,tool=="editor_job"?Obj("op","get","reference",reference):Obj("plan_id",reference));
                    string actual=S(result,"status");if(actual==status)return result;
                    Require(actual is "preparing" or "ready" or "validating" or "committing" or "saving" or "queued","Unexpected operation status: "+result);
                    Require(timer.Elapsed<TimeSpan.FromSeconds(180),"Operation timed out: "+result);Thread.Sleep(100);
                }
            }
            JsonNode Context(JsonObject? scope=null,JsonNode? candidate=null)
            {
                var input=Obj("scope",scope??Rect());if(candidate!=null)input["candidate"]=Identity(candidate);
                return Tool("editor_get_context",input);
            }
            JsonArray Query(JsonNode context,JsonObject query,JsonNode? candidate=null)
            {
                var result=new JsonArray();
                for(int offset=0;;)
                {
                    var input=Obj("context_id",S(context,"context_ref"),"query",query,"offset",offset,"limit",100);
                    if(candidate!=null)input["candidate"]=Identity(candidate);
                    var page=Tool("editor_query",input);foreach(var row in A(page,"items"))result.Add(row.DeepClone());
                    if(Get(page,"next_offset")==null){Require(result.Count==I(page,"total"),"Query omitted records");return result;}
                    int next=I(page,"next_offset");Require(next>offset,"Query pagination made no progress");offset=next;
                }
            }
            JsonArray Raw(JsonNode? candidate=null)=>Query(candidate==null?Context():Required(candidate,"context"),Obj("kind","objects"),candidate);
            JsonArray Objects(JsonNode? candidate=null)=>Normalize(Raw(candidate));
            JsonArray Terrain(JsonNode? candidate=null)
            {
                var context=candidate==null?Context():Required(candidate,"context");var cells=new JsonArray();
                for(int offset=0;;)
                {
                    var input=Obj("context_ref",S(context,"context_ref"),"offset",offset);if(candidate!=null)input["candidate"]=Identity(candidate);
                    var page=Tool("map_inspect",input);
                    foreach(var row in A(page,"items").Where(r=>Get(r,"terrain")!=null))cells.Add(Obj("cell",Required(row,"cell"),"terrain",Required(row,"terrain"),"overlay",Required(row,"overlay"),"mission_protected",Required(row,"mission_protected")));
                    if(Get(page,"next_offset")==null)break;
                    int next=I(page,"next_offset");Require(next>offset,"Inspection pagination made no progress");offset=next;
                }
                Require(cells.Count==53*53&&A(cells).Select(c=>Required(c,"cell").ToJsonString()).Distinct().Count()==cells.Count,"Expected all 2809 fixture cells exactly once");
                return Sorted(A(cells));
            }
            JsonObject Snapshot(JsonNode? candidate=null)=>Obj("objects",Objects(candidate),"terrain",Terrain(candidate));
            JsonNode Edit(string name,JsonArray operations,string mode="preview",JsonNode? context=null,string scope="strict",string protection="preserve",JsonNode? parent=null,bool error=false)
            {
                var input=Obj("context_id",S(context??Context(),"context_ref"),"request_id",name,"mode",mode,"scope_policy",scope,"operations",operations);
                // The contract's default protection policy preserves mission bindings.
                if(protection!="preserve")input["protection_policy"]=protection;
                if(parent!=null)input["parent"]=Identity(parent);
                return Tool("objects_edit",input,error);
            }
            JsonNode Result(JsonNode plan,int index=0)=>Required(plan,"results."+index);
            void Discard(JsonNode plan,string name)=>Tool("edit_discard",Obj("plan_id",S(plan,"plan_id"),"generation",1,"request_id",name));
            JsonNode Apply(JsonNode plan,string name)
            {
                frozen[S(plan,"plan_id")]=Objects(plan);
                var input=Obj("plan_id",S(plan,"plan_id"),"generation",1,"request_id",name+"-apply");
                var applied=Tool("edit_apply",input.DeepClone().AsObject());
                if(Get(applied,"status")?.GetValue<string>()=="preparing")applied=Await("edit_status",S(plan,"plan_id"),"applied");
                var after=Ready();var retry=Tool("edit_apply",input);
                Check(name+"_exact_apply_retry",S(applied,"transaction_ref")==S(retry,"transaction_ref")&&Eq(Ready()["document"],after["document"]),"Exact apply retry duplicated history or changed its transaction receipt");
                return applied;
            }
            void History(string direction)
            {
                var context=Context();Tool("history_step",Obj("context_ref",S(context,"context_ref"),"direction",direction,"expected_token",S(context,direction+"_token")));Ready();
            }
            void UndoRedo(string name,JsonNode before,JsonNode after)
            {
                History("undo");Check(name+"_single_undo",Eq(Snapshot(),before),"One undo did not restore all objects, fields, terrain and overlays");
                History("redo");Check(name+"_single_redo",Eq(Snapshot(),after),"One redo did not restore the exact published brush");
            }
            void VerifyReport(string name,JsonNode result,int[][] path)
            {
                var expanded=Expand(path);int samples=expanded.Count,unique=expanded.Distinct().Count();
                Check(name+"_interpolated_samples",I(result,"path_samples")==samples&&I(result,"visited")==unique&&I(result,"duplicate_points")==samples-unique,"Path sample/visited/duplicate counts differ from independent integer interpolation");
                int placed=I(result,"placed"),skipped=I(result,"skipped"),footprints=I(result,"footprint_duplicates");
                Check(name+"_complete_accounting",placed+skipped+footprints==unique&&A(result,"placements").Count()==placed&&A(result,"object_ids").Count()==placed&&A(result,"object_ids").Select(id=>S(id)).Distinct().Count()==placed,"Brush report omitted/double-counted an anchor, placement or object identity");
                int reasonCount=((JsonObject)Required(result,"skip_counts")).Sum(pair=>I(pair.Value));
                Check(name+"_bounded_skip_report",reasonCount==skipped&&A(result,"skips").Count()==Math.Min(32,skipped)&&I(result,"skips_truncated")==Math.Max(0,skipped-32)&&A(result,"skips").All(s=>new[]{"fixed_grid","outside_map","terrain_occupied","placement_invalid"}.Contains(S(s,"reason"))&&S(s,"detail").Length is >0 and <=320),"Skip report is incomplete, unbounded or has an unknown reason");
            }
            void VerifyPublished(string name,JsonNode plan,JsonArray before,JsonArray after)
            {
                var expected=frozen[S(plan,"plan_id")];Check(name+"_frozen_candidate_exact",Eq(after,expected),"Published objects differ from retained candidate bytes");
                int delta=A(plan,"results").Sum(r=>I(r,"placed"));Check(name+"_published_count",after.Count==before.Count+delta,"Published object count differs from exact placements");
            }
            var tools=client.Rpc("tools/list",new JsonObject());Evidence("official-tool-list",tools);
            Check("brush_schema_discovered",A(tools,"tools").Single(t=>S(t,"name")=="objects_edit").ToJsonString().Contains("\"brush\"",StringComparison.Ordinal),"Official rmcp objects_edit schema does not expose brush");
            Check("one_isolated_editor",A(Tool("editor_list_sessions",new JsonObject()),"sessions").Count()==1,"Expected exactly one disposable editor in isolated LOCALAPPDATA");
            var initial=Ready();report["initial_state"]=initial.DeepClone();
            var created=Tool("document_edit",Obj("context_id",S(initial,"application_context_id"),"request_id","brush-new","mode","apply","dirty_policy","discard","operation",Obj("op","new_blank","directory",game,"options",Obj("title","MCP object brush acceptance","theater","TEMPERATE","width",100,"height",100,"level",4,"players",2))));
            Await("edit_status",S(created,"plan_id"),"applied");Ready();
            Check("fixture_scope_fully_available",I(Context(),"scope.count")==53*53,"Fixture rectangle includes unavailable map cells");
            foreach(string section in Sections)
            {
                var choices=Query(Context(),Obj("kind","object_types","section",section));Evidence("catalog-"+section,choices);
                var prepared=A(choices).Where(t=>B(t,"renderable")&&A(t,"footprint_offsets").All(c=>I(c,"0") is >=0 and <=3&&I(c,"1") is >=0 and <=3));
                if(section=="Structures")prepared=prepared.Where(t=>A(t,"footprint_offsets").Any(c=>I(c,"0")>0));
                var selected=prepared.OrderBy(t=>A(t,"footprint_offsets").Count()).ThenBy(t=>S(t,"type_id"),StringComparer.Ordinal).FirstOrDefault();
                if(selected==null)((JsonArray)report["unavailable"]!).Add(Obj("section",section,"reason","No prepared actual type with the required bounded foundation"));
                Check("actual_resource_"+section,selected!=null,"Required actual renderable "+section+" resource unavailable; coverage cannot pass");catalog[section]=selected!.DeepClone();
            }
            report["selected_resources"]=catalog.DeepClone();
            var originalTerrain=Terrain();
            foreach(var (section,index) in Sections.Select((s,i)=>(s,i)))
            {
                string name="six-"+section,type=S(catalog[section],"type_id");int y=62+8*index;
                int[][] path=[[64,y],[72,y],[72,y],[68,y+4],[64,y]];
                var operation=Brush(section,type,path,section=="Structures");var before=Snapshot();var state=Ready();var context=Context();
                var input=Obj("context_id",S(context,"context_ref"),"request_id",name+"-preview","mode","preview","operations",new JsonArray(operation));
                var plan=Tool("objects_edit",input.DeepClone().AsObject());var result=Result(plan);Evidence(name+"-preview",plan);VerifyReport(name,result,path);
                Check(name+"_exact_preview_retry",Eq(Receipt(plan),Receipt(Tool("objects_edit",input))),"Exact brush preview retry changed the retained candidate or report");
                Check(name+"_read_only_preview",!B(plan,"applied")&&I(plan,"changed_targets")>0&&Eq(Ready()["document"],state["document"])&&Eq(Snapshot(),before),"Brush preview edited live map/history or prepared no actual changes");
                Check(name+"_exact_candidate_readback",Eq(Snapshot(plan)["terrain"],before["terrain"]),"Candidate map_inspect did not preserve the terrain snapshot for an object-only brush");
                var offsets=A(catalog[section],"footprint_offsets").Select(c=>(I(c,"0"),I(c,"1"))).ToArray();
                var expected=ExpectedPlacements(path,offsets);Check(name+"_exact_interpolation_and_footprints",Eq(Required(result,"placements"),Arr(expected.Select(c=>(JsonNode)Obj("cell",new JsonArray(c.X,c.Y),"type_id",type))))&&I(result,"skipped")==0,"Real-resource brush placements differ from independent interpolation/foundation suppression");
                Check(name+"_repeat_anchor_dedup",I(result,"duplicate_points")>0,"Repeated/retraced anchors were not exercised");
                if(section=="Structures")Check("foundation_dedup_even_with_overlap",I(result,"footprint_duplicates")>0,"Allow-overlap building brush failed to exercise same-stroke foundation suppression");
                var candidate=Objects(plan);Check(name+"_candidate_count",candidate.Count==Required(before,"objects").AsArray().Count+I(result,"placed"),"Frozen candidate omitted/duplicated real brush objects");
                var applied=Apply(plan,name);var after=Snapshot();VerifyPublished(name,plan,Required(before,"objects").AsArray(),Required(after,"objects").AsArray());
                // Apply receipts resolve planning IDs against published records.
                var ids=A(Result(applied),"object_ids").Select(id=>S(id)).ToHashSet(StringComparer.Ordinal);
                var published=A(Raw()).Where(r=>ids.Contains(S(r,"object_id"))).ToArray();
                Check(name+"_all_reported_ids_exist",published.Length==I(result,"placed")&&published.All(r=>S(r,"section")==section&&S(r,"type_id")==type),"Reported brush IDs did not resolve to the promised records");
                if(section is "Structures" or "Units" or "Infantry" or "Aircraft")
                {
                    int facingIndex=section=="Infantry"?7:5;
                    Check(name+"_explicit_owner_health_facing",published.All(r=>S(r,"fields.0")=="Neutral"&&S(r,"fields.2")=="173"&&S(r,"fields."+facingIndex)=="37"),"Mobile/building brush did not preserve explicit owner, health and facing");
                }
                if(section=="Infantry")Check("infantry_subcell_and_fields",published.All(r=>S(r,"fields.0")=="Neutral"&&S(r,"fields.2")=="173"&&S(r,"fields.5")=="1"),"Infantry brush did not preserve owner, health and explicit GUI subcell");
                Check(name+"_terrain_preserved",Eq(after["terrain"],originalTerrain),"Ordinary object brush changed terrain/overlays");
                Evidence(name+"-applied",after);UndoRedo(name,before,after);
            }

            // Failed anchors are visited once; fully skipped brushes produce no history.
            void Noop(string name,JsonObject operation,string reason,int skipped)
            {
                var before=Snapshot();var state=Ready();var path=A(operation,"path").Select(c=>new[]{I(c,"0"),I(c,"1")}).ToArray();
                var result=Edit(name,new JsonArray(operation),"apply",scope:"expand");var row=Result(result);VerifyReport(name,row,path);
                Check(name+"_expected_skip_reason",I(row,"placed")==0&&I(row,"skipped")==skipped&&I(row,"skip_counts."+reason)==skipped,"Fully skipped brush failed for the expected concrete reason");
                Check(name+"_no_transaction",I(result,"changed_targets")==0&&Field(result,"transaction_ref")==null&&Eq(Ready()["document"],state["document"])&&Eq(Snapshot(),before),"Fully skipped brush created history or edited map data");Evidence(name,result);
            }
            Noop("skip-unit-occupied",Brush("Units",S(catalog["Units"],"type_id"),[[64,70],[64,70]]),"placement_invalid",1);
            Noop("skip-tree-even-with-overlap",Brush("Terrain",S(catalog["Terrain"],"type_id"),[[64,94],[64,94]],true),"terrain_occupied",1);
            Noop("skip-outside-map-truncation",Brush("Units",S(catalog["Units"],"type_id"),[[0,0],[0,40]]),"outside_map",41);
            Noop("skip-fixed-grid",Brush("Units",S(catalog["Units"],"type_id"),[[65535,65535]]),"fixed_grid",1);
            var mixedBefore=Snapshot();var mixedState=Ready();int[][] mixedPath=[[0,0],[60,60],[0,0]];
            var mixed=Edit("mixed-valid-invalid-preview",new JsonArray(Brush("Units",S(catalog["Units"],"type_id"),mixedPath)),scope:"expand");VerifyReport("mixed-valid-invalid",Result(mixed),mixedPath);
            Check("mixed_path_continues_after_illegal_points",I(Result(mixed),"placed")>0&&I(Result(mixed),"skipped")>0&&I(Result(mixed),"skip_counts.outside_map")==I(Result(mixed),"skipped")&&Eq(Ready()["document"],mixedState["document"]),"Mixed brush rejected/skipped valid anchors or changed live map during preview");
            Apply(mixed,"mixed-valid-invalid");var mixedAfter=Snapshot();VerifyPublished("mixed-valid-invalid",mixed,Required(mixedBefore,"objects").AsArray(),Required(mixedAfter,"objects").AsArray());UndoRedo("mixed-valid-invalid",mixedBefore,mixedAfter);

            // Existing-object overlap is explicit, while a repeated anchor still places once.
            var overlapBefore=Snapshot();var overlap=Edit("existing-overlap-preview",new JsonArray(Brush("Units",S(catalog["Units"],"type_id"),[[64,70],[64,70]],true)));
            Check("explicit_existing_overlap",I(Result(overlap),"placed")==1&&I(Result(overlap),"skipped")==0&&I(Result(overlap),"duplicate_points")==1,"Existing-object overlap did not preserve same-stroke anchor deduplication");
            Apply(overlap,"existing-overlap");var overlapAfter=Snapshot();UndoRedo("existing-overlap",overlapBefore,overlapAfter);
            var subcellBefore=Snapshot();var subcellOp=Brush("Infantry",S(catalog["Infantry"],"type_id"),[[64,78],[64,78]]);subcellOp["properties"]!["fields"]=new JsonArray(Obj("index",5,"value","0"));
            var subcell=Edit("different-infantry-subcell",new JsonArray(subcellOp));Check("different_subcell_shares_existing_cell",I(Result(subcell),"placed")==1&&I(Result(subcell),"skipped")==0,"Different infantry subcell incorrectly conflicts with existing infantry");Apply(subcell,"different-subcell");UndoRedo("different-subcell",subcellBefore,Snapshot());

            // Atomic policy errors must reject an entire multi-operation candidate.
            var guardBefore=Snapshot();var guardState=Ready();
            var scopeDenied=Edit("scope-atomic-rejection",new JsonArray(Brush("Units",S(catalog["Units"],"type_id"),[[85,85]]),Brush("Units",S(catalog["Units"],"type_id"),[[86,85]])),"apply",Context(Obj("cells",PathCells([[85,85]]))),error:true);
            Check("scope_rejected_whole_batch",scopeDenied.ToJsonString().Contains("scope_expansion_required",StringComparison.Ordinal)&&Eq(Ready()["document"],guardState["document"])&&Eq(Snapshot(),guardBefore),"Scope violation was silently skipped or partially committed");
            var waypoint=Edit("brush-protection-fixture",new JsonArray(Obj("op","waypoint","index",200,"cell",new JsonArray(92,92))),"apply");Ready();
            var protectedBefore=Snapshot();var protectedState=Ready();
            var missionDenied=Edit("mission-atomic-rejection",new JsonArray(Brush("Units",S(catalog["Units"],"type_id"),[[90,90]]),Brush("Units",S(catalog["Units"],"type_id"),[[92,92]])),"apply",error:true);
            Check("mission_rejected_whole_batch",missionDenied.ToJsonString().Contains("mission_content_protected",StringComparison.Ordinal)&&Eq(Ready()["document"],protectedState["document"])&&Eq(Snapshot(),protectedBefore),"Protected anchor was silently skipped or partially committed");
            var allowed=Edit("mission-explicit-override-preview",new JsonArray(Brush("Units",S(catalog["Units"],"type_id"),[[92,92]])),protection:"allow_mission");
            Apply(allowed,"mission-explicit-override");var allowedAfter=Snapshot();Check("explicit_mission_policy_retains_waypoint",A(Objects()).Count(r=>S(r,"section")=="Waypoints"&&Eq(r["cell"],new JsonArray(92,92)))==1,"Mission override lost its protected waypoint");UndoRedo("mission-explicit-override",protectedBefore,allowedAfter);
            foreach(var (name,op,reason) in new[]{("unknown-type",Brush("Units","__MISSING_REAL_BRUSH_TYPE__",[[0,0]]),"Type is not registered"),("properties-type",Brush("Units",S(catalog["Units"],"type_id"),[[0,0]]),"not properties.type_id"),("sample-budget",Brush("Units",S(catalog["Units"],"type_id"),[[0,0],[5000,5000]]),"4096")})
            {
                if(name=="properties-type")op["properties"]!["type_id"]=S(catalog["Units"],"type_id");
                var before=Snapshot();var state=Ready();var rejected=Edit("invalid-"+name,new JsonArray(op),"apply",error:true);
                Check(name+"_configuration_rejected_atomically",rejected.ToJsonString().Contains(reason,StringComparison.Ordinal)&&Eq(Ready()["document"],state["document"])&&Eq(Snapshot(),before),"Invalid configuration was treated as an ignorable anchor or rejected for an unrelated reason");
            }

            // A descendant continues the exact unpublished parent. Changing live GUI
            // brush preferences cannot replace either candidate's explicit parameters.
            var chainBefore=Snapshot();var chainState=Ready();
            var parent=Edit("frozen-parent",new JsonArray(Brush("Units",S(catalog["Units"],"type_id"),[[85,64],[89,64]])));
            var frozenParent=Objects(parent);var parentContext=Context(candidate:parent);
            var child=Edit("frozen-descendant",new JsonArray(Brush("Infantry",S(catalog["Infantry"],"type_id"),[[85,70],[89,70]])),context:parentContext,parent:parent);
            var frozenChild=Objects(child);
            Check("descendant_explicit_frozen_parent_composition",frozenChild.Count==frozenParent.Count+5&&Eq(Objects(parent),frozenParent)&&Eq(Ready()["document"],chainState["document"])&&Eq(Snapshot(),chainBefore),"Descendant changed its frozen parent/live map or omitted parent objects");
            var view=Tool("editor_map_view_state",new JsonObject());Tool("editor_map_view_edit",Obj("context_id",S(view,"view_context_id"),"request_id","change-live-brush-preferences","operations",new JsonArray(Obj("op","object_material","section","Terrain","type_id",S(catalog["Terrain"],"type_id")),Obj("op","tool_parameters","parameters",Obj("infantry_subcell",2,"allow_overlap",true)))));
            Check("candidate_frozen_after_live_preferences_change",Eq(Objects(parent),frozenParent)&&Eq(Objects(child),frozenChild)&&Eq(Ready()["document"],chainState["document"]),"Live GUI preferences changed frozen brush candidate bytes");
            Apply(child,"descendant");var chainAfter=Snapshot();Check("descendant_exact_publication",Eq(chainAfter["objects"],frozenChild),"Final descendant failed to publish exact parent+child objects");UndoRedo("descendant",chainBefore,chainAfter);Evidence("frozen-descendant-applied",chainAfter);
            var discardBefore=Snapshot();var discardState=Ready();var discardParent=Edit("discard-parent",new JsonArray(Brush("Units",S(catalog["Units"],"type_id"),[[102,64]])));
            var discardChild=Edit("discard-child",new JsonArray(Brush("Units",S(catalog["Units"],"type_id"),[[104,64]])),parent:discardParent);
            Discard(discardParent,"discard-ancestor");Tool("edit_apply",Obj("plan_id",S(discardChild,"plan_id"),"generation",1,"request_id","discarded-child-cannot-apply"),true);
            Check("ancestor_discard_invalidates_descendant",Eq(Ready()["document"],discardState["document"])&&Eq(Snapshot(),discardBefore),"Discarded ancestor/descendant changed live data or could still publish");

            var final=Snapshot();var finalRaw=Raw();Evidence("saved-snapshot",final);Evidence("saved-raw-objects",finalRaw);
            foreach(string section in Sections)Check("saved_all_six_"+section,A(finalRaw).Any(r=>S(r,"section")==section),"Final saved map lacks brush coverage for "+section);
            string mapPath=Path.Combine(output,"brush.map");var save=Tool("file_prepare",Obj("context_id",S(Context(),"context_ref"),"request_id","brush-save","operation",Obj("op","save_map","path",mapPath,"overwrite","deny")));
            Await("editor_job",S(save,"file_plan_id"),"ready");Tool("file_apply",Obj("file_plan_id",S(save,"file_plan_id"),"generation",1,"request_id","brush-save-apply"));Await("editor_job","brush-save-apply","complete");Ready();Require(File.Exists(mapPath),"Save produced no map bytes");
            string hash=HashFile(mapPath);report["saved_map"]=Obj("path",mapPath,"sha256",hash);
            // Independent byte reader: compare physical object values, without using
            // map_inspect/editor_query as the oracle for the serialized file.
            var disk=ReadObjectSections(mapPath);Evidence("independent-disk-objects",disk);
            foreach(string section in Sections.Concat(new[]{"Waypoints"}))
            {
                var expected=A(finalRaw).Where(r=>S(r,"section")==section).Select(r=>Convert.ToHexString(A(r,"raw_bytes").Select(b=>(byte)I(b)).ToArray())).Order(StringComparer.Ordinal).ToArray();
                var actual=A(disk,section).Select(row=>S(row,"hex")).Order(StringComparer.Ordinal).ToArray();
                Check("independent_disk_"+section,expected.SequenceEqual(actual),"Serialized map has missing, duplicated or altered "+section+" records");
            }
            client.Dispose();client=new BridgeClient(bridge,clientId+"-independent","independent",output,calls,journal);report["independent_client_id"]=clientId+"-independent";
            var preOpen=Ready();var reopened=Tool("document_edit",Obj("context_id",S(preOpen,"application_context_id"),"request_id","independent-reopen","mode","apply","dirty_policy","discard","operation",Obj("op","open","directory",game,"path",mapPath)));
            Await("edit_status",S(reopened,"plan_id"),"applied");var finalState=Ready();var readback=Snapshot();Evidence("independent-reopened-snapshot",readback);
            Check("independent_reopen_exact_data",Eq(readback,final)&&!B(finalState,"document.dirty")&&HashFile(mapPath)==hash&&S(finalState,"document.document_id")!=S(preOpen,"document.document_id"),"Independent client/reopen changed exact objects, fields, terrain, overlays or file bytes");
            Check("same_disposable_editor",S(finalState,"instance_id")==S(initial,"instance_id")&&A(Tool("editor_list_sessions",new JsonObject()),"sessions").Count()==1,"Acceptance switched editor instances");report["final_document"]=Required(finalState,"document").DeepClone();checks["complete"]=true;
        }
        catch(Exception error){checks["complete"]=false;report["failure"]=Obj("type",error.GetType().Name,"message",error.Message,"stack",error.StackTrace);Console.Error.WriteLine(error);}
        finally{client?.Dispose();Write(Path.Combine(output,"calls.json"),Obj("calls",calls,"sources",ToolSources(Self())));}
        return Finish(output,report,checks);
    }

    // Integer rational interpolation deliberately implemented here rather than
    // calling editor planners; this also handles retracing and zero-length legs.
    static List<(int X,int Y)> Expand(int[][] path)
    {
        var result=new List<(int,int)>();int[] previous=path[0];
        foreach(var at in path)
        {
            int n=Math.Max(Math.Abs(at[0]-previous[0]),Math.Abs(at[1]-previous[1]));
            for(int i=0;i<=n;i++)result.Add(n==0?(at[0],at[1]):((previous[0]*(n-i)+at[0]*i+n/2)/n,(previous[1]*(n-i)+at[1]*i+n/2)/n));
            previous=at;
        }
        return result;
    }
    static List<(int X,int Y)> ExpectedPlacements(int[][] path,(int X,int Y)[] offsets)
    {
        var visited=new HashSet<(int,int)>();var occupied=new HashSet<(int,int)>();var placements=new List<(int,int)>();
        foreach(var point in Expand(path))
        {
            if(!visited.Add(point))continue;
            var footprint=offsets.Select(o=>(point.X+o.X,point.Y+o.Y)).ToArray();if(footprint.Any(occupied.Contains))continue;
            placements.Add(point);foreach(var cell in footprint)occupied.Add(cell);
        }
        return placements;
    }
    static JsonObject ReadObjectSections(string map)
    {
        var result=new JsonObject();foreach(string s in Sections.Concat(new[]{"Waypoints"}))result[s]=new JsonArray();
        string section="";
        // Latin1 is a reversible byte mapping; no locale-dependent INI decoding.
        foreach(string line in Encoding.Latin1.GetString(File.ReadAllBytes(map)).Split('\n'))
        {
            string raw=line.TrimEnd('\r');string text=raw.Trim();
            if(text.StartsWith('[')&&text.EndsWith(']')){section=text[1..^1];continue;}
            if(!result.ContainsKey(section)||text.Length==0||text.StartsWith(';')||text.StartsWith('#'))continue;
            int equals=raw.IndexOf('=');Require(equals>0,"Malformed physical object line in saved map");
            string value=raw[(equals+1)..];((JsonArray)result[section]!).Add(Obj("key",raw[..equals],"hex",Convert.ToHexString(Encoding.Latin1.GetBytes(value))));
        }
        return result;
    }

    sealed class BridgeClient : IDisposable
    {
        readonly Process process;readonly Task<string> stderr;readonly StreamWriter wire,journal;readonly JsonArray calls;readonly string clientId,stderrPath;int sequence;bool disposed;
        public BridgeClient(string bridge,string clientId,string label,string output,JsonArray calls,StreamWriter journal)
        {
            this.clientId=clientId;this.calls=calls;this.journal=journal;stderrPath=Path.Combine(output,label+"-bridge-stderr.log");
            wire=new StreamWriter(new FileStream(Path.Combine(output,label+"-stdio.jsonl"),FileMode.CreateNew),new UTF8Encoding(false)){AutoFlush=true};
            var info=new ProcessStartInfo(bridge){RedirectStandardInput=true,RedirectStandardOutput=true,RedirectStandardError=true,UseShellExecute=false,CreateNoWindow=true,StandardInputEncoding=new UTF8Encoding(false),StandardOutputEncoding=Encoding.UTF8,StandardErrorEncoding=Encoding.UTF8};
            info.ArgumentList.Add("--client-id");info.ArgumentList.Add(clientId);process=Process.Start(info)??throw new IOException("Official MCP bridge did not start");stderr=process.StandardError.ReadToEndAsync();
            try{Rpc("initialize",Obj("protocolVersion","2025-11-25","capabilities",new JsonObject(),"clientInfo",Obj("name","map-brush-acceptance","version","1")));Send(Obj("method","notifications/initialized"));}catch{Dispose();throw;}
        }
        void Log(string direction,JsonNode message)=>wire.WriteLine(Obj("direction",direction,"client_id",clientId,"message",message).ToJsonString(Compact));
        void Send(JsonObject message){message["jsonrpc"]="2.0";Log("send",message);process.StandardInput.WriteLine(message.ToJsonString(Compact));process.StandardInput.Flush();}
        public JsonNode Rpc(string method,JsonObject parameters)
        {
            int id=++sequence;Send(Obj("id",id,"method",method,"params",parameters));
            while(true)
            {
                string? line=process.StandardOutput.ReadLineAsync().WaitAsync(TimeSpan.FromSeconds(180)).GetAwaiter().GetResult();Require(line!=null,"MCP bridge exited before response");
                var response=JsonNode.Parse(line!)??throw new InvalidDataException("Empty MCP response");Log("receive",response);if(Get(response,"id")==null)continue;
                Require(I(response,"id")==id&&Get(response,"error")==null,response.ToJsonString());return Required(response,"result").DeepClone();
            }
        }
        public JsonNode Tool(string name,JsonObject input,bool expectedError=false)
        {
            var timer=Stopwatch.StartNew();
            while(true)
            {
                var response=Rpc("tools/call",Obj("name",name,"arguments",input));var result=Get(response,"structuredContent")?.DeepClone();
                if(result==null){string text=S(A(response,"content").First(c=>S(c,"type")=="text"),"text");try{result=JsonNode.Parse(text);}catch(JsonException){result=Obj("message",text);}}
                Require(result!=null,"Empty MCP tool result");bool failed=Get(response,"isError")?.GetValue<bool>()==true||Get(result,"error")!=null;
                var evidence=Obj("client_id",clientId,"tool",name,"input",input,"result",result,"is_error",failed,"expected_error",expectedError);calls.Add(evidence.DeepClone());journal.WriteLine(evidence.ToJsonString(Compact));
                if(failed&&Get(result,"error.code")?.GetValue<string>()=="editor_busy"&&timer.Elapsed<TimeSpan.FromSeconds(30)){Thread.Sleep(100);continue;}
                Console.WriteLine($"{clientId} {name}: error={failed} status={Get(result,"status")}");Require(failed==expectedError,$"{name}: expected error={expectedError}; {result}");return result!;
            }
        }
        public void Dispose()
        {
            if(disposed)return;disposed=true;
            try{process.StandardInput.Close();if(!process.WaitForExit(5000)){process.Kill(true);process.WaitForExit(5000);}File.WriteAllText(stderrPath,stderr.WaitAsync(TimeSpan.FromSeconds(10)).GetAwaiter().GetResult(),new UTF8Encoding(false));}
            catch(Exception error){File.WriteAllText(stderrPath,"Bridge cleanup: "+error,new UTF8Encoding(false));}
            finally{wire.Dispose();process.Dispose();}
        }
    }
}
