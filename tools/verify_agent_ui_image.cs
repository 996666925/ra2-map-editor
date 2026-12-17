#!/usr/bin/env dotnet
#:property TargetFramework=net10.0
#:property PublishAot=false
#:include lib/Verification.cs
using System.Diagnostics;
using System.Security.Cryptography;
using System.Text;
using System.Text.Json.Nodes;
using static V;

return Guard(() => UiImageAcceptance.Run(args));

// Actual official rmcp bridge; use a saved disposable map and isolated user directory.
static class UiImageAcceptance
{
    public static int Run(string[] args)
    {
        var cli=new Cli(args,"Verify prepared map UI PNG import and shared art binding through real rmcp.","","bridge output client-id png");
        if(cli.Help)return 0;
        var output=cli.Path("output","target/agent-smoke-ui-image");Directory.CreateDirectory(output);
        var source=cli.Path("png","target/agent-harness/ui-image-source.png");
        var sourceBytes=File.ReadAllBytes(source);
        var client=cli.Text("client-id","ui-image-runtime");
        using var process=new Process {StartInfo=new ProcessStartInfo(cli.Path("bridge","target/debug/ra2-map-mcp.exe")){RedirectStandardInput=true,RedirectStandardOutput=true,RedirectStandardError=true,UseShellExecute=false,CreateNoWindow=true,StandardOutputEncoding=Encoding.UTF8}};
        process.StartInfo.ArgumentList.Add("--client-id");process.StartInfo.ArgumentList.Add(client);Require(process.Start(),"Bridge did not start");
        var stderr=process.StandardError.ReadToEndAsync();int sequence=0;var evidence=new JsonArray();
        void Send(JsonObject message){message["jsonrpc"]="2.0";process.StandardInput.WriteLine(message.ToJsonString());process.StandardInput.Flush();}
        JsonNode Rpc(string method,JsonObject parameters){int id=++sequence;Send(Obj("id",id,"method",method,"params",parameters));while(true){var line=process.StandardOutput.ReadLineAsync().WaitAsync(TimeSpan.FromSeconds(90)).GetAwaiter().GetResult();Require(line!=null,"Bridge exited");var response=JsonNode.Parse(line!)!;if(response["id"]==null)continue;Require(response["id"]!.GetValue<int>()==id&&response["error"]==null,response.ToJsonString());return response["result"]!.DeepClone();}}
        JsonNode Tool(string name,JsonObject arguments,bool error=false){var response=Rpc("tools/call",Obj("name",name,"arguments",arguments));var failed=response["isError"]?.GetValue<bool>()==true;Require(failed==error,response.ToJsonString());var result=response["structuredContent"]?.DeepClone()??JsonNode.Parse(response["content"]!.AsArray().First(c=>S(c,"type")=="text")!["text"]!.GetValue<string>())!;evidence.Add(Obj("tool",name,"input",arguments.DeepClone(),"result",result.DeepClone()));Console.WriteLine($"{name}: error={failed} status={Get(result,"status")}");return result;}
        JsonNode State()=>Tool("editor_get_state",new JsonObject());
        JsonNode Ready(){var clock=Stopwatch.StartNew();while(true){var value=State();if(S(value,"status")=="ready"&&!B(value,"busy.assets")&&!B(value,"busy.refresh"))return value;Require(clock.Elapsed<TimeSpan.FromSeconds(120),"Map did not finish refreshing");Thread.Sleep(100);}}
        JsonNode Context()=>Tool("editor_get_context",Obj("scope",Obj("kind","document")));
        JsonNode AwaitFile(JsonNode prepared,string status){var clock=Stopwatch.StartNew();while(true){var value=Tool("editor_job",Obj("op","get","reference",S(prepared,"file_plan_id")));if(S(value,"status")==status)return value;Require(S(value,"status") is "preparing" or "saving",value.ToJsonString());Require(clock.Elapsed<TimeSpan.FromSeconds(90),"File timeout");Thread.Sleep(80);}}
        JsonNode Query(JsonNode context,JsonObject query)=>Tool("editor_query",Obj("context_id",S(context,"context_ref"),"query",query,"limit",100));
        void DocumentUnchanged(JsonNode initial)=>Require(Eq(State()["document"],initial["document"]),"File/resource operation changed document history");
        try {
            Rpc("initialize",Obj("protocolVersion","2025-11-25","capabilities",new JsonObject(),"clientInfo",Obj("name","ui-image-acceptance","version","1")));Send(Obj("method","notifications/initialized"));
            var discovery=Stopwatch.StartNew();while(true){var sessions=Tool("editor_list_sessions",new JsonObject());if(A(sessions,"sessions").Count()==1)break;Require(discovery.Elapsed<TimeSpan.FromSeconds(30),"Expected one isolated editor");Thread.Sleep(100);}
            var clock=Stopwatch.StartNew();while(true){var value=State();if(S(value,"status")=="ready"&&!B(value,"busy.assets")&&!B(value,"busy.refresh"))break;Require(clock.Elapsed<TimeSpan.FromSeconds(120),"Map not ready");Thread.Sleep(100);}
            var initial=State();var context=Context();
            var prepareArgs=Obj("context_id",S(context,"context_ref"),"request_id","ui-png-prepare","operation",Obj("op","import_ui_png","source",source));
            var prepared=Tool("file_prepare",prepareArgs.DeepClone().AsObject());var ready=AwaitFile(prepared,"ready");
            var path=S(ready,"path");var sidecar=S(ready,"output.sidecar");Require(!File.Exists(path)&&!File.Exists(sidecar),"Prepare wrote files; use a fresh map fixture");Require(I(ready,"output.size.0")==2&&I(ready,"output.size.1")==1&&B(ready,"output.partial_alpha"),"Actual PNG dimensions/alpha missing");
            Require(S(ready,"output.png_sha256")==Convert.ToHexString(SHA256.HashData(sourceBytes)).ToLowerInvariant(),"PNG input fingerprint differs");DocumentUnchanged(initial);
            var applyArgs=Obj("file_plan_id",S(prepared,"file_plan_id"),"generation",1,"request_id","ui-png-publish");Tool("file_apply",applyArgs.DeepClone().AsObject());var complete=AwaitFile(prepared,"complete");
            var pcx=File.ReadAllBytes(path);Require(S(complete,"output.pcx_sha256")==Convert.ToHexString(SHA256.HashData(pcx)).ToLowerInvariant(),"PCX bytes differ from frozen output");Require(pcx[0]==10&&pcx[3]==8&&pcx[65]==3&&BitConverter.ToUInt16(pcx,8)-BitConverter.ToUInt16(pcx,4)+1==2&&BitConverter.ToUInt16(pcx,10)-BitConverter.ToUInt16(pcx,6)+1==1,"Published file is not actual 2x1 direct PCX");
            Require(File.Exists(sidecar)&&S(complete,"output.sidecar_sha256")==Convert.ToHexString(SHA256.HashData(File.ReadAllBytes(sidecar))).ToLowerInvariant(),"Sidecar bytes differ");DocumentUnchanged(initial);
            var replay=Tool("file_apply",applyArgs.DeepClone().AsObject());Require(S(replay,"status")=="complete"&&Eq(replay["output"],complete["output"]),"File retry changed receipt");Require(File.ReadAllBytes(path).SequenceEqual(pcx),"Retry changed output");
            var name=S(complete,"output.name");var artItems=new List<JsonNode>();int offset=0;
            while(true){var art=Tool("editor_query",Obj("context_id",S(context,"context_ref"),"query",Obj("kind","map_ui_art"),"offset",offset,"limit",100));artItems.AddRange(A(art,"items").Select(item=>item.DeepClone()));if(art["next_offset"]==null)break;var next=I(art,"next_offset");Require(next>offset,"UiArt pagination did not advance");offset=next;}
            Require(artItems.Any(item=>S(item,"name")==name),"Published UiArt resource not loaded after complete pagination");
            var bad=Obj("context_id",S(context,"context_ref"),"request_id","ui-art-invalid","mode","apply","operations",new JsonArray(Obj("op","art_reference","name","Picture","resource","not_loaded_please_reject.pcx")));Tool("map_ui_edit",bad,true);DocumentUnchanged(initial);
            var tree=Query(context,Obj("kind","map_ui_tree"));Require(!A(tree,"items").Any(item=>S(item,"name")=="Picture"),"Fixture already contains Picture");
            var bindingArgs=Obj("context_id",S(context,"context_ref"),"request_id","ui-art-preview","mode","preview","operations",new JsonArray(Obj("op","create","name","Picture","kind","Image"),Obj("op","art_reference","name","Picture","resource",name)));
            var candidate=Tool("map_ui_edit",bindingArgs.DeepClone().AsObject());Require(!B(candidate,"applied"),"Preview applied document");DocumentUnchanged(initial);
            var bindApply=Obj("plan_id",S(candidate,"plan_id"),"generation",1,"request_id","ui-art-apply");var bound=Tool("edit_apply",bindApply.DeepClone().AsObject());Require(B(bound,"applied"),"Binding was not applied");var boundState=Ready();Require(!Eq(boundState["document"],initial["document"]),"Binding did not create history");
            var fresh=Context();var actual=Query(fresh,Obj("kind","map_ui_tree"));var picture=A(actual,"items").Single(item=>S(item,"name")=="Picture");Require(A(picture,"fields").Any(field=>S(field,"key")=="Art"&&S(field,"value")==name),"Actual document Art reference differs");
            Require(Eq(Tool("edit_apply",bindApply.DeepClone().AsObject()),bound),"Binding retry changed result");
            Tool("history_step",Obj("context_ref",S(fresh,"context_ref"),"direction","undo","expected_token",S(boundState,"document.undo_token")));
            var undone=Ready();Require(S(undone,"document.document_id")==S(initial,"document.document_id")&&Eq(undone["document"]!["undo_token"],initial["document"]!["undo_token"])&&B(undone,"document.dirty")==B(initial,"document.dirty"),"Single undo failed to restore original history");
            Require(!A(Query(Context(),Obj("kind","map_ui_tree")),"items").Any(item=>S(item,"name")=="Picture"),"Undo retained imported component");Require(File.ReadAllBytes(path).SequenceEqual(pcx)&&File.Exists(sidecar),"Map undo deleted file outputs");
            Require(File.ReadAllBytes(source).SequenceEqual(sourceBytes),"Source PNG changed");
            Console.WriteLine("PASS: zero-write prepare, actual PCX/sidecar publication and retry, actual resource binding, one-step undo and history preservation");return 0;
        } finally {Write(Path.Combine(output,"results.json"),Obj("client_id",client,"calls",evidence,"sources",ToolSources(Self())));process.StandardInput.Close();if(!process.WaitForExit(5000))process.Kill(true);File.WriteAllText(Path.Combine(output,"bridge-stderr.log"),stderr.GetAwaiter().GetResult());}
    }
}
