#!/usr/bin/env dotnet
#:property TargetFramework=net10.0
#:property PublishAot=false
#:include lib/Verification.cs
using System.Diagnostics;
using System.Text;
using System.Text.Json.Nodes;
using System.Security.Cryptography;
using static V;

return Guard(()=>CompositionAcceptance.Run(args));

static class CompositionAcceptance
{
    public static int Run(string[] args)
    {
        var cli=new Cli(args,"Verify actual composition controls through official rmcp.","","bridge output client-id source", "full extended jobs");if(cli.Help)return 0;
        var output=cli.Path("output","target/agent-smoke-composition");Directory.CreateDirectory(output);
        using var process=new Process {StartInfo=new ProcessStartInfo(cli.Path("bridge","target/debug/ra2-map-mcp.exe")){RedirectStandardInput=true,RedirectStandardOutput=true,RedirectStandardError=true,UseShellExecute=false,CreateNoWindow=true,StandardOutputEncoding=Encoding.UTF8}};
        process.StartInfo.ArgumentList.Add("--client-id");process.StartInfo.ArgumentList.Add(cli.Text("client-id","composition-runtime"));Require(process.Start(),"Bridge did not start");var stderr=process.StandardError.ReadToEndAsync();int sequence=0;var evidence=new JsonArray();
        void Send(JsonObject message){message["jsonrpc"]="2.0";process.StandardInput.WriteLine(message.ToJsonString());process.StandardInput.Flush();}
        JsonNode Rpc(string method,JsonObject parameters){int id=++sequence;Send(Obj("id",id,"method",method,"params",parameters));while(true){var line=process.StandardOutput.ReadLineAsync().WaitAsync(TimeSpan.FromSeconds(90)).GetAwaiter().GetResult();Require(line!=null,"Bridge exited");var response=JsonNode.Parse(line!)!;if(response["id"]==null)continue;Require(response["id"]!.GetValue<int>()==id&&response["error"]==null,response.ToJsonString());return response["result"]!.DeepClone();}}
        JsonNode Tool(string name,JsonObject arguments,bool error=false){var response=Rpc("tools/call",Obj("name",name,"arguments",arguments));Require((response["isError"]?.GetValue<bool>()==true)==error,response.ToJsonString());var result=response["structuredContent"]?.DeepClone()??JsonNode.Parse(response["content"]!.AsArray().First(c=>S(c,"type")=="text")!["text"]!.GetValue<string>())!;evidence.Add(Obj("tool",name,"input",arguments.DeepClone(),"result",result.DeepClone()));Console.WriteLine($"{name}: error={error}");return result;}
        JsonNode State()=>Tool("editor_get_state",new JsonObject());
        JsonNode Read()=>Tool("editor_composition_state",new JsonObject());
        JsonObject EditArgs(JsonNode state,string id,JsonObject op)=>Obj("context_id",S(state,"composition_context_id"),"request_id",id,"operation",op);
        JsonNode Edit(string id,JsonObject op)=>Tool("editor_composition_edit",EditArgs(Read(),id,op));
        try {
            Rpc("initialize",Obj("protocolVersion","2025-11-25","capabilities",new JsonObject(),"clientInfo",Obj("name","composition-acceptance","version","1")));Send(Obj("method","notifications/initialized"));
            var clock=Stopwatch.StartNew();while(true){if(A(Tool("editor_list_sessions",new JsonObject()),"sessions").Count()==1)break;Require(clock.Elapsed<TimeSpan.FromSeconds(30),"Expected one isolated editor");Thread.Sleep(100);}
            clock.Restart();while(true){var state=State();if(S(state,"status")=="ready"&&!B(state,"busy.assets")&&!B(state,"busy.refresh"))break;Require(clock.Elapsed<TimeSpan.FromSeconds(120),"Map not ready");Thread.Sleep(100);}
            var initial=State();var first=Read();Require(!B(first,"state.open")&&B(first,"state.available"),"Use a clean closed workspace");
            void Unchanged()=>Require(Eq(State()["document"],initial["document"]),"Composition draft changed map/dirty/history");
            if(cli.Has("jobs")) {
                JsonNode GetJob(string id)=>Tool("editor_job",Obj("op","get","reference",id));
                JsonNode AwaitJob(JsonNode accepted,string expected){var id=S(accepted,"observation.last_job.job_id");var timer=Stopwatch.StartNew();while(true){var state=GetJob(id);if(S(state,"status")==expected)return state;Require(S(state,"status")=="preparing",state.ToJsonString());Require(timer.Elapsed<TimeSpan.FromSeconds(120),"Composition timeout");Thread.Sleep(100);}}
                JsonNode Release(string id,string request)=>Tool("editor_job",Obj("op","release","reference",id,"request_id",request));
                Edit("composition61-begin",Obj("op","begin"));
                Edit("composition61-show",Obj("op","show"));Edit("composition61-fit",Obj("op","fit"));Edit("composition61-focus",Obj("op","focus","index",0));
                var draft=Read();
                Tool("editor_job",Obj("op","get","reference","composition-job-missing"),true);Require(Eq(Read()["state"],draft["state"]),"Unknown job changed draft");
                var firstJob=AwaitJob(Edit("composition61-preview-first",Obj("op","preview")),"complete");var firstId=S(firstJob,"job_id");var firstPreparation=Read()["state"]!["preparation"]!.DeepClone();Require(Eq(firstJob["output"],firstPreparation),"Generic job differs from ready preparation");
                var beforeRefusal=Read();Tool("editor_job",Obj("op","cancel","reference",firstId,"request_id","composition61-finished-cancel"),true);Require(Eq(Read()["state"],beforeRefusal["state"]),"Terminal cancel changed ready draft");
                var secondJob=AwaitJob(Edit("composition61-preview-second",Obj("op","preview")),"complete");var secondId=S(secondJob,"job_id");var secondPreparation=Read()["state"]!["preparation"]!.DeepClone();Require(!Eq(firstPreparation,secondPreparation)&&Eq(secondJob["output"],secondPreparation),"No independent second preparation");Unchanged();
                Require(S(Release(firstId,"composition61-release-old"),"status")=="released","Old result not released");Require(Eq(Read()["state"]!["preparation"],secondPreparation),"Releasing old result dropped new preparation");Require(S(GetJob(firstId),"status")=="released","Released job not queryable");
                var releaseArgs=Obj("op","release","reference",secondId,"request_id","composition61-release-current");var released=Tool("editor_job",releaseArgs.DeepClone().AsObject());Require(S(released,"status")=="released","Current result not released");Require(Read()["state"]!["preparation"]==null,"Own released preparation remains ready");
                var thirdJob=AwaitJob(Edit("composition61-preview-third",Obj("op","preview")),"complete");var thirdPreparation=Read()["state"]!["preparation"]!.DeepClone();Require(Eq(Tool("editor_job",releaseArgs.DeepClone().AsObject()),released),"Release retry differs");Require(Eq(Read()["state"]!["preparation"],thirdPreparation),"Old release retry cleared new preview");Unchanged();
                var source=cli.Path("source","target/agent-harness/map-ui-view55-fixture.map");var importJob=AwaitJob(Edit("composition61-import",Obj("op","import","path",source)),"complete");var beforeRelease=Read();Release(S(importJob,"job_id"),"composition61-release-import");var afterRelease=Read();Require(Eq(beforeRelease["state"],afterRelease["state"])&&Eq(beforeRelease["layers"],afterRelease["layers"]),"Import result release removed layers");Unchanged();
                Edit("composition61-cancel",Obj("op","cancel"));Require(S(GetJob(S(thirdJob,"job_id")),"status")=="complete","Cancelled workspace lost retained job");Require(Eq(Read()["state"],first["state"]),"Workspace not restored");Unchanged();
                Console.WriteLine("PASS: live composition jobs via editor_job, exact release retry, old/current preview ownership, imported-layer retention and full workspace restoration");return 0;
            }
            if(cli.Has("extended")) {
                JsonNode AwaitJob(JsonNode accepted,string expected){var id=S(accepted,"observation.last_job.job_id");var timer=Stopwatch.StartNew();while(true){var state=Tool("editor_composition_state",Obj("job_id",id));var job=Get(state,"observation.last_job")!;if(S(job,"status")==expected)return state;Require(S(job,"status")=="preparing",job.ToJsonString());Require(timer.Elapsed<TimeSpan.FromSeconds(120),"Composition timeout");Thread.Sleep(100);}}
                var source=cli.Path("source","target/agent-harness/map-ui-view55-fixture.map");
                Edit("composition60-begin",Obj("op","begin"));
                var original=Read();
                Tool("editor_composition_edit",EditArgs(original,"composition60-relative",Obj("op","import_many","paths",new JsonArray(source,"relative.map"))),true);Require(Eq(Read()["state"],original["state"]),"Relative batch changed state");
                var missing=Edit("composition60-missing",Obj("op","import_many","paths",new JsonArray(source,Path.Combine(output,"missing.map"))));var failed=AwaitJob(missing,"failed");Require(Eq(failed["state"],original["state"])&&Eq(failed["layers"],original["layers"]),"Failed batch left partial layers");Require(S(failed,"observation.last_job.output.error_detail").Contains("missing.map",StringComparison.Ordinal),"Missing failing source");Unchanged();
                var importArgs=EditArgs(Read(),"composition60-import",Obj("op","import_many","paths",new JsonArray(source,source)));var accepted=Tool("editor_composition_edit",importArgs.DeepClone().AsObject());var imported=AwaitJob(accepted,"complete");
                var hash=Convert.ToHexString(SHA256.HashData(File.ReadAllBytes(source)));var outputs=A(imported,"observation.last_job.output.layers").ToArray();Require(I(imported,"layers.total")==3&&outputs.Length==2&&outputs.Select((item,i)=>I(item,"index")==i+1&&S(item,"source_sha256").Equals(hash,StringComparison.OrdinalIgnoreCase)&&I(item,"byte_length")==new FileInfo(source).Length).All(x=>x),"Batch source hashes or order differ");
                var beforeRetry=Read();Require(Eq(Tool("editor_composition_edit",importArgs.DeepClone().AsObject()),accepted),"Batch retry receipt differs");Require(Eq(Read()["state"],beforeRetry["state"]),"Batch retry duplicated layers");
                Edit("composition60-layers",Obj("op","layers","operations",new JsonArray(Obj("op","rename","index",1,"name","First layer"),Obj("op","rename","index",2,"name","Second layer"),Obj("op","select","index",1),Obj("op","reorder","index",1,"to",2),Obj("op","remove","index",1))));
                var reordered=Read();Require(I(reordered,"layers.total")==2&&I(reordered,"state.selected_index")==1&&S(reordered,"layers.items.1.name")=="First layer","Selection identity lost through reorder/remove");Unchanged();
                var prepared=AwaitJob(Edit("composition60-preview",Obj("op","preview")),"complete");var prep=Field(prepared,"state.preparation")!.DeepClone();
                Edit("composition60-camera-set",Obj("op","camera_set","center_world",new JsonArray(100,200),"zoom",2));
                Edit("composition60-camera-pan",Obj("op","camera_pan","delta_world",new JsonArray(25,-50)));
                Edit("composition60-camera-zoom",Obj("op","camera_zoom","zoom",4,"anchor_world",new JsonArray(225,250)));
                var camera=Read();Require(Eq(Field(camera,"state.camera.center_world"),new JsonArray(175.0,200.0))&&N(camera,"state.camera.zoom")==4,"Anchored zoom math differs");Require(Eq(Field(camera,"state.preparation"),prep),"Camera invalidated unchanged preparation");
                foreach(var bad in new[]{Obj("op","camera_set","center_world",new JsonArray(0,0),"zoom",0),Obj("op","camera_pan","delta_world",new JsonArray(10000000,0)),Obj("op","camera_zoom","zoom",0.01,"anchor_world",new JsonArray(10000000,0))}){Tool("editor_composition_edit",EditArgs(Read(),"composition60-bad-"+evidence.Count,bad),true);Require(Eq(Read()["state"],camera["state"]),"Invalid camera moved or dropped preparation");}
                Unchanged();Edit("composition60-cancel",Obj("op","cancel"));Require(Eq(Read()["state"],first["state"]),"Cancel did not restore original workspace and camera");Unchanged();
                Console.WriteLine("PASS: atomic ordered batch import/hash/retry, selection through reorder/remove, shared anchored camera and exact preparation/cancel restoration");return 0;
            }
            if(cli.Has("full")) {
                JsonNode Context()=>Tool("editor_get_context",Obj("scope",Obj("kind","document")));
                JsonNode Query(string kind)=>Tool("editor_query",Obj("context_id",S(Context(),"context_ref"),"query",Obj("kind",kind)));
                JsonNode Ready(){var timer=Stopwatch.StartNew();while(true){var state=State();if(S(state,"status")=="ready"&&!B(state,"busy.assets")&&!B(state,"busy.refresh"))return state;Require(timer.Elapsed<TimeSpan.FromSeconds(120),"Refresh did not complete");Thread.Sleep(100);}}
                JsonNode AwaitJob(JsonNode accepted,string expected){var id=S(accepted,"observation.last_job.job_id");var timer=Stopwatch.StartNew();while(true){var state=Tool("editor_composition_state",Obj("job_id",id));var job=Get(state,"observation.last_job")!;if(S(job,"status")==expected)return state;Require(S(job,"status")=="preparing",job.ToJsonString());Require(timer.Elapsed<TimeSpan.FromSeconds(120),"Composition timeout");Thread.Sleep(100);}}
                var originalSettings=Query("map_settings");var originalView=Tool("editor_map_view_state",new JsonObject());
                Edit("composition-full-begin",Obj("op","begin"));
                Tool("editor_composition_edit",EditArgs(Read(),"composition-relative",Obj("op","import","path","relative.map")),true);Unchanged();
                var source=cli.Path("source","target/agent-harness/map-ui-view55-fixture.map");
                var missing=Edit("composition-missing",Obj("op","import","path",Path.Combine(output,"missing.map")));var failed=AwaitJob(missing,"failed");Require(S(failed,"observation.last_job.output.error_detail").Length>0,"Missing failure reason");Unchanged();
                var importing=Edit("composition-import",Obj("op","import","path",source));var imported=AwaitJob(importing,"complete");
                Require(S(imported,"observation.last_job.output.source_sha256").Equals(Convert.ToHexString(SHA256.HashData(File.ReadAllBytes(source))),StringComparison.OrdinalIgnoreCase),"Frozen source hash differs");Require(I(imported,"layers.total")==2&&I(imported,"observation.last_job.output.index")==1,"No actual imported layer");Unchanged();
                var beforeRetry=Read();Require(Eq(Tool("editor_composition_edit",EditArgsForRetry(importing,evidence))["state"],importing["state"]),"Import receipt differs");Require(Eq(Read()["state"],beforeRetry["state"]),"Import retry duplicated layer");
                Edit("composition-position",Obj("op","layers","operations",new JsonArray(Obj("op","rename","index",1,"name","Imported 中文地图"),Obj("op","offset","index",1,"value",new JsonArray(4,4)))));
                var preview=AwaitJob(Edit("composition-preview-old",Obj("op","preview")),"complete");var oldId=S(preview,"state.preparation.preparation_id");Require(S(preview,"state.preparation.snapshot_sha256").Length==64&&I(preview,"state.preparation.size.0")>0,"Missing actual prepared output");Unchanged();
                Edit("composition-move-after-preview",Obj("op","layers","operations",new JsonArray(Obj("op","offset","index",1,"value",new JsonArray(6,6)))));
                Tool("editor_composition_edit",EditArgs(Read(),"composition-old-prepare",Obj("op","apply","preparation_id",oldId)),true);Unchanged();
                preview=AwaitJob(Edit("composition-preview",Obj("op","preview")),"complete");Unchanged();
                Edit("composition-full-camera",Obj("op","camera_set","center_world",new JsonArray(100,200),"zoom",2));Require(Eq(Read()["state"]?["preparation"],preview["state"]?["preparation"]),"Moving camera lost ready preparation");
                var applyArgs=EditArgs(Read(),"composition-apply",Obj("op","apply","preparation_id",S(preview,"state.preparation.preparation_id")));var applied=Tool("editor_composition_edit",applyArgs.DeepClone().AsObject());Require(!B(applied,"state.open")&&S(applied,"undo_policy")=="single_map_transaction","Apply did not finish");
                var appliedState=Ready();Require(B(appliedState,"document.dirty")&&!Eq(appliedState["document"],initial["document"]),"Apply did not modify map");Require(Eq(Tool("editor_composition_edit",applyArgs.DeepClone().AsObject()),applied),"Apply retry receipt differs");Require(Eq(State()["document"],appliedState["document"]),"Apply retry wrote again");
                Write(Path.Combine(output,"prepared.json"),Get(preview,"state.preparation")!);Write(Path.Combine(output,"applied-settings.json"),Query("map_settings"));
                Tool("history_step",Obj("context_ref",S(Context(),"context_ref"),"direction","undo","expected_token",S(appliedState,"document.undo_token")));var restored=Ready();Require(!B(restored,"document.dirty")&&Eq(Field(restored,"document.undo_token"),Field(initial,"document.undo_token")),"Single undo did not restore clean history");Require(Eq(Query("map_settings")["items"],originalSettings["items"]),"Undo did not restore settings");
                var view=Tool("editor_map_view_state",new JsonObject());Tool("editor_map_view_edit",Obj("context_id",S(view,"view_context_id"),"request_id","composition-restore-camera","operations",new JsonArray(Obj("op","mode","mode",Get(originalView,"state.mode")!.DeepClone()),Obj("op","camera_set","center_world",Get(originalView,"state.camera.center_world")!.DeepClone(),"zoom",Get(originalView,"state.camera.zoom")!.DeepClone()))));
                var restoredView=Tool("editor_map_view_state",new JsonObject());Require(Eq(Field(restoredView,"state.camera"),Field(originalView,"state.camera"))&&Eq(Field(restoredView,"state.mode"),Field(originalView,"state.mode")),"Camera or mode did not restore");
                Console.WriteLine("PASS: real source import/hash, failed import recovery, frozen preview/stale refusal, one apply/exact retry and single undo");return 0;
            }
            var beginArgs=EditArgs(first,"composition-begin",Obj("op","begin"));var begin=Tool("editor_composition_edit",beginArgs.DeepClone().AsObject());Require(B(begin,"state.open")&&B(begin,"state.cancel_available"),"No real draft");Unchanged();
            var actual=Read();Require(I(actual,"layers.total")>=1&&I(actual,"layers.items.0.index")==0,"Missing actual base layer");var page=Tool("editor_composition_state",Obj("offset",0,"limit",1));Require(S(page,"composition_context_id")==S(actual,"composition_context_id"),"Pagination changed draft baseline");
            var changed=Edit("composition-layers",Obj("op","layers","operations",new JsonArray(Obj("op","rename","index",0,"name","Agent 中文图层"),Obj("op","offset","index",0,"value",new JsonArray(-7,12)))));var after=Read();Require(S(after,"layers.items.0.name")=="Agent 中文图层"&&Eq(Get(after,"layers.items.0.offset"),new JsonArray(-7,12)),"Shared layer state differs");Unchanged();
            Tool("editor_composition_edit",EditArgs(actual,"composition-stale",Obj("op","layers","operations",new JsonArray(Obj("op","offset","index",0,"value",new JsonArray(90,90))))),true);Require(Eq(Read()["state"],after["state"]),"Stale request changed draft");
            Tool("editor_composition_edit",EditArgs(Read(),"composition-invalid-batch",Obj("op","layers","operations",new JsonArray(Obj("op","offset","index",0,"value",new JsonArray(23,45)),Obj("op","remove","index",0)))),true);Require(Eq(Read()["state"],after["state"]),"Invalid batch left partial changes");Unchanged();
            var originalReceipt=Tool("editor_composition_edit",beginArgs.DeepClone().AsObject());Require(Eq(originalReceipt,begin),"Exact begin receipt differs");Require(Eq(Read()["state"],after["state"]),"Begin retry reset later draft");
            Edit("composition-show",Obj("op","show"));Thread.Sleep(300);var shown=Read();Require(B(shown,"state.map_page"),"Show did not select actual map page");
            Edit("composition-focus",Obj("op","focus","index",0));Unchanged();
            Edit("composition-cancel",Obj("op","cancel"));Require(Eq(Read()["state"],first["state"]),"Cancel did not restore original full controls/workspace");Unchanged();
            // Old cancel receipt cannot close a newly created workspace.
            var newBegin=Edit("composition-new-begin",Obj("op","begin"));var newRead=Read();Tool("editor_composition_edit",EditArgs(shown,"composition-cancel-stale",Obj("op","cancel")),true);Require(Eq(Read()["state"],newRead["state"]),"Old context cancelled newer workspace");Edit("composition-final-cancel",Obj("op","cancel"));Require(Eq(Read()["state"],first["state"]),"Second cancel differs");Unchanged();
            Console.WriteLine("PASS: actual shared composition draft, pagination, atomic/stale refusal, exact retry and document restoration");return 0;
        } finally {Write(Path.Combine(output,"results.json"),Obj("calls",evidence,"sources",ToolSources(Self())));process.StandardInput.Close();if(!process.WaitForExit(5000))process.Kill(true);File.WriteAllText(Path.Combine(output,"bridge-stderr.log"),stderr.GetAwaiter().GetResult());}
    }
    static JsonObject EditArgsForRetry(JsonNode accepted,JsonArray evidence) => evidence.Last(c=>S(c,"tool")=="editor_composition_edit"&&S(c,"result.observation.last_job.job_id")==S(accepted,"observation.last_job.job_id"))!["input"]!.DeepClone().AsObject();
}
