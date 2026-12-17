#!/usr/bin/env dotnet
#:property TargetFramework=net10.0
#:property PublishAot=false
#:include lib/Verification.cs
using System.Diagnostics;
using System.Text;
using System.Text.Json.Nodes;
using static V;

return Guard(() => LibraryAcceptance.Run(args));

// Real official rmcp bridge, disposable editor and isolated personal library only.
static class LibraryAcceptance
{
    public static int Run(string[] args)
    {
        var cli=new Cli(args,"Verify personal mission library through the actual rmcp server.","","bridge output client-id","receipt-only");
        if(cli.Help)return 0;
        var output=cli.Path("output","target/agent-smoke-library");Directory.CreateDirectory(output);
        using var process=new Process {StartInfo=new ProcessStartInfo(cli.Path("bridge","target/debug/ra2-map-mcp.exe")) {RedirectStandardInput=true,RedirectStandardOutput=true,RedirectStandardError=true,UseShellExecute=false,CreateNoWindow=true,StandardOutputEncoding=Encoding.UTF8}};
        var client=cli.Text("client-id","library-runtime");process.StartInfo.ArgumentList.Add("--client-id");process.StartInfo.ArgumentList.Add(client);
        Require(process.Start(),"Bridge did not start");var stderr=process.StandardError.ReadToEndAsync();
        int sequence=0;var evidence=new JsonArray();
        void Send(JsonObject message){message["jsonrpc"]="2.0";process.StandardInput.WriteLine(message.ToJsonString());process.StandardInput.Flush();}
        JsonNode Rpc(string method,JsonObject parameters){int id=++sequence;Send(Obj("id",id,"method",method,"params",parameters));while(true){var line=process.StandardOutput.ReadLineAsync().WaitAsync(TimeSpan.FromSeconds(60)).GetAwaiter().GetResult();Require(line!=null,"Bridge exited");var response=JsonNode.Parse(line!)!;if(response["id"]==null)continue;Require(response["id"]!.GetValue<int>()==id&&response["error"]==null,response.ToJsonString());return response["result"]!.DeepClone();}}
        JsonNode Tool(string name,JsonObject arguments,bool error=false){var response=Rpc("tools/call",Obj("name",name,"arguments",arguments));var failed=response["isError"]?.GetValue<bool>()==true;Require(failed==error,response.ToJsonString());var result=response["structuredContent"]?.DeepClone()??JsonNode.Parse(response["content"]!.AsArray().First(c=>S(c,"type")=="text")!["text"]!.GetValue<string>())!;evidence.Add(Obj("tool",name,"input",arguments.DeepClone(),"result",result.DeepClone()));Console.WriteLine($"{name}: error={failed} applied={result["applied"]}");return result;}
        JsonNode State()=>Tool("editor_get_state",new JsonObject());
        JsonNode Context()=>Tool("editor_get_context",Obj("scope",Obj("kind","document")));
        JsonNode Library()=>Tool("editor_mission_library_state",new JsonObject());
        JsonObject EditArgs(JsonNode baseline,string request,JsonObject operation)=>Obj("context_id",S(baseline,"library_context_id"),"request_id",request,"operation",operation);
        JsonNode AwaitDocument(JsonNode prepared){var id=S(prepared,"plan_id");var clock=Stopwatch.StartNew();while(true){var state=Tool("edit_status",Obj("plan_id",id));var status=S(state,"status");if(status=="applied"&&B(state,"applied"))return state;Require(status is "preparing" or "validating" or "committing" or "ready",state.ToJsonString());Require(clock.Elapsed<TimeSpan.FromSeconds(90),"Document timeout");Thread.Sleep(80);}}
        void Close(){var state=Tool("editor_get_state",Obj("capture_context",true));var prepared=Tool("document_edit",Obj("context_id",S(state,"application_context_id"),"request_id","library-close","mode","apply","dirty_policy","discard","operation",Obj("op","close")));AwaitDocument(prepared);Require(State()["document"]==null,"Document did not close");}
        try {
            Rpc("initialize",Obj("protocolVersion","2025-11-25","capabilities",new JsonObject(),"clientInfo",Obj("name","library-acceptance","version","1")));Send(Obj("method","notifications/initialized"));
            var discovery=Stopwatch.StartNew();JsonNode sessions;
            do {sessions=Tool("editor_list_sessions",new JsonObject());if(A(sessions,"sessions").Any())break;Require(discovery.Elapsed<TimeSpan.FromSeconds(30),"No isolated editor appeared");Thread.Sleep(100);}while(true);
            Require(A(sessions,"sessions").Count()==1,"Use one isolated editor");
            if(cli.Has("receipt-only")) {
                var saved=Read(Path.Combine(output,"restart-requests.json"));var replay=Tool("editor_mission_library_edit",saved["save_args"]!.DeepClone().AsObject());Require(JsonNode.DeepEquals(replay,saved["save_result"]),"Restart save receipt changed");
                var restoredRemove=Tool("editor_mission_library_edit",saved["remove_args"]!.DeepClone().AsObject());Require(JsonNode.DeepEquals(restoredRemove,saved["remove_result"]),"Restart remove receipt changed");Require(I(Library(),"total")==0,"Restart replay recreated a template");
                Console.WriteLine("PASS: actual restarted editor returned exact library receipts without recreating files");return 0;
            }
            var clock=Stopwatch.StartNew();while(true){var current=State();if(S(current,"status")=="ready"&&!B(current,"busy.assets")&&!B(current,"busy.refresh"))break;Require(clock.Elapsed<TimeSpan.FromSeconds(90),"Editor not ready");Thread.Sleep(100);}
            var initial=State();Require(!B(initial,"document.dirty"),"Use clean disposable map");
            var empty=Library();Require(I(empty,"total")==0,"Use an empty isolated personal library");
            var context=Context();var source=Tool("mission_edit",Obj("context_id",S(context,"context_ref"),"request_id","library-source","mode","apply","operations",new JsonArray(Obj("op","trigger_template","template","empty"))));var trigger=S(source,"results.0.result.id");var afterSource=State();
            var saveArgs=EditArgs(empty,"library-save-a",Obj("op","save_current","document_context_id",S(source,"context.context_ref"),"trigger",trigger,"name","中文模板"));var first=Tool("editor_mission_library_edit",saveArgs.DeepClone().AsObject());Require(B(first,"applied"),"Template not saved");
            Require(JsonNode.DeepEquals(Tool("editor_mission_library_edit",saveArgs.DeepClone().AsObject()),first),"Exact save retry changed receipt");
            Require(JsonNode.DeepEquals(State()["document"],afterSource["document"]),"Saving changed document/history");
            var one=Library();Require(I(one,"total")==1&&S(one,"items.0.id")==S(first,"entry.id"),"Saved item missing");
            Tool("editor_mission_library_edit",EditArgs(empty,"library-stale",Obj("op","remove","id",S(first,"entry.id"),"expected_file_sha256",S(first,"entry.file_sha256"))),true);Require(I(Library(),"total")==1,"Stale baseline removed a file");
            var fresh=Context();var second=Tool("editor_mission_library_edit",EditArgs(one,"library-save-b",Obj("op","save_current","document_context_id",S(fresh,"context_ref"),"trigger",trigger,"name","中文模板")));Require(S(second,"entry.id")!=S(first,"entry.id"),"Same display name overwrote identity");
            var both=Library();Require(I(both,"total")==2,"Same-name templates not retained");
            var page=Tool("editor_mission_library_state",Obj("query","中文","offset",0,"limit",1));Require(I(page,"items.0.byte_length")>0&&I(page,"next_offset")==1,"Actual pagination missing");var page2=Tool("editor_mission_library_state",Obj("query","中文","offset",1,"limit",1));Require(page2["next_offset"]==null&&S(page,"items.0.id")!=S(page2,"items.0.id"),"Pagination duplicated/skipped entries");Require(S(page,"library_context_id")==S(page2,"library_context_id"),"Identical full library baseline not reused");
            var documentContext=Context();var reference=Obj("id",S(first,"entry.id"),"expected_package_sha256",S(first,"entry.package_sha256"),"remaps",new JsonArray());var query=reference.DeepClone().AsObject();query["kind"]="mission_template_preview";var preview=Tool("editor_query",Obj("context_id",S(documentContext,"context_ref"),"query",query,"limit",100));
            var remaps=new JsonArray();foreach(var requirement in A(preview,"items").Where(r=>S(r,"kind")=="requirement"))remaps.Add(Obj("source",requirement!["source"]!.DeepClone(),"target",S(requirement,"source.id")));
            var operation=reference.DeepClone().AsObject();operation["op"]="package_import_template";operation["remaps"]=remaps;
            var importArgs=Obj("context_id",S(documentContext,"context_ref"),"request_id","library-import-preview","mode","preview","operations",new JsonArray(operation));var plan=Tool("mission_edit",importArgs.DeepClone().AsObject());Require(!B(plan,"applied"),"Preview changed map");
            var libraryBeforeDelete=Library();var removeArgs=EditArgs(libraryBeforeDelete,"library-remove-a",Obj("op","remove","id",S(first,"entry.id"),"expected_file_sha256",S(first,"entry.file_sha256")));var removed=Tool("editor_mission_library_edit",removeArgs.DeepClone().AsObject());Require(B(removed,"applied"),"Template not deleted");Require(JsonNode.DeepEquals(Tool("editor_mission_library_edit",removeArgs.DeepClone().AsObject()),removed),"Exact remove retry failed");
            Require(JsonNode.DeepEquals(Tool("mission_edit",importArgs.DeepClone().AsObject()),plan),"Preview retry reread deleted file");
            var applyArgs=Obj("plan_id",S(plan,"plan_id"),"generation",1,"request_id","library-import-apply");var applied=Tool("edit_apply",applyArgs.DeepClone().AsObject());Require(B(applied,"applied"),"Frozen import failed after removal");Require(JsonNode.DeepEquals(Tool("edit_apply",applyArgs),applied),"Frozen candidate applied twice");
            var afterImport=Context();Tool("history_step",Obj("context_ref",S(afterImport,"context_ref"),"direction","undo","expected_token",S(afterImport,"undo_token")));var undone=State();Require(S(undone,"document.undo_token")==S(afterSource,"document.undo_token"),"Import did not undo in one history step");
            var wrong=EditArgs(Library(),"library-wrong-hash",Obj("op","remove","id",S(second,"entry.id"),"expected_file_sha256",new string('0',64)));Tool("editor_mission_library_edit",wrong,true);Require(I(Library(),"total")==1,"Wrong hash changed files");
            Close();var noMap=Library();Require(I(noMap,"total")==1,"Library unavailable without map");var secondRemove=Tool("editor_mission_library_edit",EditArgs(noMap,"library-remove-b",Obj("op","remove","id",S(second,"entry.id"),"expected_file_sha256",S(second,"entry.file_sha256"))));Require(B(secondRemove,"applied")&&I(Library(),"total")==0,"No-map remove failed");
            Write(Path.Combine(output,"restart-requests.json"),Obj("save_args",saveArgs,"save_result",first,"remove_args",removeArgs,"remove_result",removed));
            Console.WriteLine("PASS: exact persistence/retry, same names, actual pagination, stale/hash refusals, frozen import after removal, one-step undo and no-map library operations");return 0;
        } finally {Write(Path.Combine(output,cli.Has("receipt-only")?"restart-results.json":"results.json"),Obj("client_id",client,"calls",evidence,"sources",ToolSources(Self())));process.StandardInput.Close();if(!process.WaitForExit(5000))process.Kill(true);File.WriteAllText(Path.Combine(output,"bridge-stderr.log"),stderr.GetAwaiter().GetResult());}
    }
}
