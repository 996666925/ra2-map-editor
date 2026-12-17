#!/usr/bin/env dotnet
#:property TargetFramework=net10.0
#:property PublishAot=false
#:include lib/Verification.cs
using System.Diagnostics;
using System.Security.Cryptography;
using System.Text;
using System.Text.Json.Nodes;
using static V;

return Guard(()=>HdExportAcceptance.Run(args));

static class HdExportAcceptance
{
    public static int Run(string[] args)
    {
        var cli=new Cli(args,"Verify current unsaved HD export through official rmcp and actual VERA.","","bridge output client-id engine","receipt-only");if(cli.Help)return 0;
        var output=cli.Path("output","target/agent-smoke-hd-export");Directory.CreateDirectory(output);
        var engine=cli.Path("engine","H:/Projects/ra2/vera20k/target/release/vera20k.exe");var client=cli.Text("client-id","hd-export-runtime");
        using var process=new Process {StartInfo=new ProcessStartInfo(cli.Path("bridge","target/debug/ra2-map-mcp.exe")){RedirectStandardInput=true,RedirectStandardOutput=true,RedirectStandardError=true,UseShellExecute=false,CreateNoWindow=true,StandardOutputEncoding=Encoding.UTF8}};
        process.StartInfo.ArgumentList.Add("--client-id");process.StartInfo.ArgumentList.Add(client);Require(process.Start(),"Bridge did not start");var stderr=process.StandardError.ReadToEndAsync();int sequence=0;var evidence=new JsonArray();
        void Send(JsonObject message){message["jsonrpc"]="2.0";process.StandardInput.WriteLine(message.ToJsonString());process.StandardInput.Flush();}
        JsonNode Rpc(string method,JsonObject parameters){int id=++sequence;Send(Obj("id",id,"method",method,"params",parameters));while(true){var line=process.StandardOutput.ReadLineAsync().WaitAsync(TimeSpan.FromSeconds(90)).GetAwaiter().GetResult();Require(line!=null,"Bridge exited");var response=JsonNode.Parse(line!)!;if(response["id"]==null)continue;Require(response["id"]!.GetValue<int>()==id&&response["error"]==null,response.ToJsonString());return response["result"]!.DeepClone();}}
        JsonNode Tool(string name,JsonObject arguments,bool error=false){var response=Rpc("tools/call",Obj("name",name,"arguments",arguments));Require((response["isError"]?.GetValue<bool>()==true)==error,response.ToJsonString());var result=response["structuredContent"]?.DeepClone()??JsonNode.Parse(response["content"]!.AsArray().First(c=>S(c,"type")=="text")!["text"]!.GetValue<string>())!;evidence.Add(Obj("tool",name,"input",arguments.DeepClone(),"result",result.DeepClone()));Console.WriteLine($"{name}: error={error} status={Get(result,"status")}");return result;}
        JsonNode State()=>Tool("editor_get_state",new JsonObject());
        JsonNode Context()=>Tool("editor_get_context",Obj("scope",Obj("kind","document")));
        JsonNode AwaitFile(JsonNode plan,string status){var clock=Stopwatch.StartNew();while(true){var value=Tool("editor_job",Obj("op","get","reference",S(plan,"file_plan_id")));if(S(value,"status")==status)return value;Require(S(value,"status") is "preparing" or "saving",value.ToJsonString());Require(clock.Elapsed<TimeSpan.FromSeconds(240),"HD export timeout");Thread.Sleep(500);}}
        void Unchanged(JsonNode before)=>Require(Eq(State()["document"],before["document"]),"HD export changed document/dirty/history");
        JsonObject Prepare(JsonNode context,string id,string path,string exe,string overwrite="deny")=>Obj("context_id",S(context,"context_ref"),"request_id",id,"operation",Obj("op","export_hd_preview","path",path,"engine",exe,"overwrite",overwrite));
        try {
            Rpc("initialize",Obj("protocolVersion","2025-11-25","capabilities",new JsonObject(),"clientInfo",Obj("name","hd-export-acceptance","version","1")));Send(Obj("method","notifications/initialized"));
            var discovery=Stopwatch.StartNew();while(true){if(A(Tool("editor_list_sessions",new JsonObject()),"sessions").Count()==1)break;Require(discovery.Elapsed<TimeSpan.FromSeconds(30),"Expected one isolated editor");Thread.Sleep(100);}
            if(cli.Has("receipt-only")){var retry=Read(Path.Combine(output,"retry.json")).AsObject();var priorComplete=Read(Path.Combine(output,"complete.json"));var restartInitial=State();var priorStamp=File.GetLastWriteTimeUtc(S(priorComplete,"path"));Require(Eq(Tool("file_apply",retry)["output"],priorComplete["output"]),"Restart receipt differs");Require(File.GetLastWriteTimeUtc(S(priorComplete,"path"))==priorStamp,"Restart retry republished PNG");Unchanged(restartInitial);Console.WriteLine("PASS: HD restart receipt preserved exact output without publication");return 0;}
            var loading=Stopwatch.StartNew();while(true){var state=State();if(S(state,"status")=="ready"&&!B(state,"busy.assets")&&!B(state,"busy.refresh"))break;Require(loading.Elapsed<TimeSpan.FromSeconds(120),"Map not ready");Thread.Sleep(100);}
            var initial=State();var old=Context();
            Tool("map_settings_edit",Obj("context_id",S(old,"context_ref"),"request_id","hd-unsaved-author","mode","apply","operations",new JsonArray(Obj("op","author","author","Unsaved HD author"))));
            var baseline=State();Require(B(baseline,"document.dirty"),"Expected unsaved author edit");var context=Context();
            var path=Path.Combine(output,"current.png");
            Tool("file_prepare",Prepare(old,"hd-stale",path,engine),true);Unchanged(baseline);
            Tool("file_prepare",Prepare(Context(),"hd-relative",path,"relative.exe"),true);Unchanged(baseline);
            var missing=Tool("file_prepare",Prepare(Context(),"hd-missing",Path.Combine(output,"missing.png"),Path.Combine(output,"missing.exe")));AwaitFile(missing,"failed");Unchanged(baseline);
            var arguments=Prepare(Context(),"hd-prepare",path,engine);var prepared=Tool("file_prepare",arguments.DeepClone().AsObject());var ready=AwaitFile(prepared,"ready");
            Require(!File.Exists(path)&&S(ready,"output.source")=="current_unsaved_document"&&S(ready,"output.document_id")==S(baseline,"document.document_id"),"HD prepare wrote target or captured wrong document");
            Require(S(ready,"output.engine_sha256").Equals(Convert.ToHexString(SHA256.HashData(File.ReadAllBytes(engine))),StringComparison.OrdinalIgnoreCase),"Engine identity differs");Require(S(ready,"output.snapshot_sha256").Length==64&&I(ready,"output.size.0")>0&&I(ready,"output.size.1")>0,"Missing snapshot/output metadata");
            Unchanged(baseline);
            var apply=Obj("file_plan_id",S(prepared,"file_plan_id"),"generation",1,"request_id","hd-apply");Tool("file_apply",apply.DeepClone().AsObject());var complete=AwaitFile(prepared,"complete");var png=File.ReadAllBytes(path);
            Require(S(complete,"output.png_sha256").Equals(Convert.ToHexString(SHA256.HashData(png)),StringComparison.OrdinalIgnoreCase),"PNG hash differs");Require(png.AsSpan(0,8).SequenceEqual(new byte[]{137,80,78,71,13,10,26,10}),"Not PNG");
            int width=System.Buffers.Binary.BinaryPrimitives.ReadInt32BigEndian(png.AsSpan(16,4)),height=System.Buffers.Binary.BinaryPrimitives.ReadInt32BigEndian(png.AsSpan(20,4));Require(width==I(complete,"output.size.0")&&height==I(complete,"output.size.1")&&width<=4096&&height<=4096,"Actual PNG dimensions differ");
            var stamp=File.GetLastWriteTimeUtc(path);Require(Eq(Tool("file_apply",apply.DeepClone().AsObject())["output"],complete["output"]),"Exact receipt differs");Require(File.GetLastWriteTimeUtc(path)==stamp,"Retry republished PNG");Unchanged(baseline);
            var conflict=Path.Combine(output,"conflict.png");var conflictPlan=Tool("file_prepare",Prepare(Context(),"hd-conflict",conflict,engine));AwaitFile(conflictPlan,"ready");File.WriteAllText(conflict,"external writer");Tool("file_apply",Obj("file_plan_id",S(conflictPlan,"file_plan_id"),"generation",1,"request_id","hd-conflict-apply"));AwaitFile(conflictPlan,"failed");Require(File.ReadAllText(conflict)=="external writer","HD export overwrote external edit");Unchanged(baseline);
            Tool("history_step",Obj("context_ref",S(Context(),"context_ref"),"direction","undo","expected_token",S(baseline,"document.undo_token")));var restored=State();Require(!B(restored,"document.dirty"),"Undo did not restore clean document");
            Write(Path.Combine(output,"retry.json"),apply);Write(Path.Combine(output,"complete.json"),complete);Write(Path.Combine(output,"pixels.json"),Obj("width",width,"height",height,"png_sha256",Convert.ToHexString(SHA256.HashData(png)),"source","actual_vera_map_picture"));
            Console.WriteLine("PASS: actual VERA current unsaved snapshot PNG, zero destination writes during preparation, exact receipt, target conflict, failures and document recovery");return 0;
        } finally {Write(Path.Combine(output,cli.Has("receipt-only")?"restart-results.json":"results.json"),Obj("client_id",client,"calls",evidence,"sources",ToolSources(Self())));process.StandardInput.Close();if(!process.WaitForExit(5000))process.Kill(true);File.WriteAllText(Path.Combine(output,"bridge-stderr.log"),stderr.GetAwaiter().GetResult());}
    }
}
