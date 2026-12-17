#!/usr/bin/env dotnet
#:property TargetFramework=net10.0
#:property PublishAot=false
#:include lib/Verification.cs
using System.Diagnostics;
using System.Security.Cryptography;
using System.Text;
using System.Text.Json.Nodes;
using static V;

return Guard(() => ExtensionAcceptance.Run(args));

// Run against one disposable editor with a clean map and no embedded modules.
static class ExtensionAcceptance
{
    public static int Run(string[] args)
    {
        var cli = new Cli(args,"Verify extension projects, modules and watches through the actual rmcp server.","","bridge output client-id","receipt-only install-dependencies");
        if (cli.Help) return 0;
        var output=cli.Path("output","target/agent-smoke-extension");Directory.CreateDirectory(output);
        using var process=new Process {StartInfo=new ProcessStartInfo(cli.Path("bridge","target/debug/ra2-map-mcp.exe")){RedirectStandardInput=true,RedirectStandardOutput=true,RedirectStandardError=true,UseShellExecute=false,CreateNoWindow=true,StandardOutputEncoding=Encoding.UTF8}};
        var client=cli.Text("client-id","extension-runtime");process.StartInfo.ArgumentList.Add("--client-id");process.StartInfo.ArgumentList.Add(client);
        Require(process.Start(),"Bridge did not start");var stderr=process.StandardError.ReadToEndAsync();
        int sequence=0;var evidence=new JsonArray();
        void Send(JsonObject message){message["jsonrpc"]="2.0";process.StandardInput.WriteLine(message.ToJsonString());process.StandardInput.Flush();}
        JsonNode Rpc(string method,JsonObject parameters){int id=++sequence;Send(Obj("id",id,"method",method,"params",parameters));while(true){var line=process.StandardOutput.ReadLineAsync().WaitAsync(TimeSpan.FromSeconds(60)).GetAwaiter().GetResult();Require(line!=null,"Bridge exited");var response=JsonNode.Parse(line!)!;if(response["id"]==null)continue;Require(response["id"]!.GetValue<int>()==id&&response["error"]==null,response.ToJsonString());return response["result"]!.DeepClone();}}
        JsonNode Tool(string name,JsonObject arguments,bool error=false){var response=Rpc("tools/call",Obj("name",name,"arguments",arguments));Require((response["isError"]?.GetValue<bool>()==true)==error,response.ToJsonString());var result=response["structuredContent"]?.DeepClone()??JsonNode.Parse(response["content"]!.AsArray().First(c=>S(c,"type")=="text")!["text"]!.GetValue<string>())!;evidence.Add(Obj("tool",name,"input",arguments.DeepClone(),"result",result.DeepClone()));Console.WriteLine($"{name}: {result["status"]}");return result;}
        JsonNode State()=>Tool("editor_extension_state",new JsonObject());
        JsonObject EditArgs(string request,JsonObject operation,JsonNode? state=null)=>Obj("context_id",S(state??State(),"extension_context_id"),"request_id",request,"operation",operation);
        JsonNode Await(JsonNode running,string expected="complete"){var clock=Stopwatch.StartNew();while(true){var result=Tool("editor_job",Obj("op","get","reference",S(running,"job_id")));var status=S(result,"status");if(status is "complete" or "failed" or "cancelled"){Require(status==expected,result.ToJsonString());return result;}Require(status is "running" or "cancelling",result.ToJsonString());Require(clock.Elapsed<TimeSpan.FromSeconds(130),"Extension timeout");Thread.Sleep(80);}}
        JsonNode Edit(string request,JsonObject operation)=>Await(Tool("editor_extension_edit",EditArgs(request,operation)));
        string ReportText(string reference){var text=new StringBuilder();int offset=0;while(true){var page=Tool("editor_extension_report",Obj("job_id",reference,"offset",offset));text.Append(S(page,"page.text"));if(page["page"]!["next_offset"]==null){Require(Convert.ToHexStringLower(SHA256.HashData(Encoding.UTF8.GetBytes(text.ToString())))==S(page,"page.report_sha256"),"Report digest mismatch");return text.ToString();}int next=I(page,"page.next_offset");Require(next>offset,"Report pagination did not advance");offset=next;}}
        JsonNode Report(JsonNode job)=>JsonNode.Parse(ReportText(S(job,"job_id")))!;
        JsonNode Module(JsonNode state,string kind)=>A(state,"state.modules").Single(m=>S(m,"kind")==kind)!;
        byte[] Bytes(byte version)=>new byte[]{0,97,115,109,1,0,0,0,0,2,1,version};
        JsonNode Pending(string kind){var clock=Stopwatch.StartNew();while(true){var state=State();var source=A(state,"state.watch.sources").Single(s=>S(s,"kind")==kind)!;if(source["pending_sha256"]!=null)return source;Require(clock.Elapsed<TimeSpan.FromSeconds(15),"Stable source version not detected");Thread.Sleep(120);}}
        try {
            Rpc("initialize",Obj("protocolVersion","2025-11-25","capabilities",new JsonObject(),"clientInfo",Obj("name","extension-acceptance","version","1")));Send(Obj("method","notifications/initialized"));
            var discovery=Stopwatch.StartNew();while(true){int count=A(Tool("editor_list_sessions",new JsonObject()),"sessions").Count();Require(count<=1,"Use one isolated editor");if(count==1)break;Require(discovery.Elapsed<TimeSpan.FromSeconds(30),"No isolated editor appeared");Thread.Sleep(100);}
            if(cli.Has("receipt-only")){var saved=Read(Path.Combine(output,"restart-requests.json"));foreach(var item in A(saved,"requests")){var replay=Tool("editor_extension_edit",item!["arguments"]!.DeepClone().AsObject());var original=item["result"]!;Require(S(replay,"job_id")==S(original,"job_id")&&S(replay,"status")==S(original,"status")&&S(replay,"report_sha256")==S(original,"report_sha256"),"Restart receipt changed its job or report identity");Require(ReportText(S(replay,"job_id"))==S(item,"report_text"),"Restart report changed");Require(ReportText(S(item,"arguments.request_id"))==S(item,"report_text"),"Restart request alias report changed");}Console.WriteLine("PASS: exact extension receipts and full reports survived restart");return 0;}
            var ready=Stopwatch.StartNew();while(true){var state=Tool("editor_get_state",new JsonObject());if(S(state,"status")=="ready"&&!B(state,"busy.assets")&&!B(state,"busy.refresh")&&state["document"]!=null)break;Require(ready.Elapsed<TimeSpan.FromSeconds(90),"Editor did not finish loading its disposable map");Thread.Sleep(100);}
            var initial=State();Require(A(initial,"state.modules").Count()==2&&A(initial,"state.modules").All(m=>!B(m,"embedded")),"Use a disposable map without embedded modules");
            var project=Path.Combine(output,"扩展项目");Require(!Directory.Exists(project),"Use a new output directory");
            var createArgs=EditArgs("extension-create",Obj("op","project_create","path",project,"language","typescript"),initial);var created=Await(Tool("editor_extension_edit",createArgs.DeepClone().AsObject()));Require(File.Exists(Path.Combine(project,"package.json")),"Actual project missing");var createRetry=Tool("editor_extension_edit",createArgs.DeepClone().AsObject());Require(S(createRetry,"job_id")==S(created,"job_id")&&S(createRetry,"status")=="complete"&&S(createRetry,"report_sha256")==S(created,"report_sha256"),"Create retry changed its completed job or report");Require(ReportText(S(createRetry,"job_id"))==ReportText(S(created,"job_id")),"Create retry changed full report");var createdReport=ReportText(S(created,"job_id"));
            Tool("editor_extension_edit",EditArgs("extension-stale",Obj("op","project_check"),initial),true);
            var inspected=Report(Edit("extension-check",Obj("op","project_check")));Require(S(inspected,"language")=="typescript"&&A(inspected,"modules").Count()==2,"Project inspection failed");
            Report(Edit("extension-open",Obj("op","project_open","path",project)));
            var missingDependencies=Await(Tool("editor_extension_edit",EditArgs("extension-build-missing",Obj("op","project_build","embed",true))),"failed");Report(missingDependencies);Require(A(State(),"state.modules").All(m=>!B(m,"embedded")),"Failed build changed embedded modules");
            if(cli.Has("install-dependencies")) {
                using var npm=new Process{StartInfo=new ProcessStartInfo("cmd.exe"){WorkingDirectory=project,RedirectStandardOutput=true,RedirectStandardError=true,UseShellExecute=false,CreateNoWindow=true}};
                npm.StartInfo.ArgumentList.Add("/d");npm.StartInfo.ArgumentList.Add("/c");npm.StartInfo.ArgumentList.Add("npm.cmd install --ignore-scripts --no-audit --no-fund");Require(npm.Start(),"npm did not start");var npmOut=npm.StandardOutput.ReadToEndAsync();var npmErr=npm.StandardError.ReadToEndAsync();bool npmFinished=npm.WaitForExit(120000);if(!npmFinished){npm.Kill(true);Require(npm.WaitForExit(5000),"npm did not stop after timeout");}File.WriteAllText(Path.Combine(output,"npm-install.log"),npmOut.GetAwaiter().GetResult()+npmErr.GetAwaiter().GetResult());Require(npmFinished,"npm install timeout; inspect npm-install.log");Require(npm.ExitCode==0,"npm install failed; inspect npm-install.log");
                var built=Edit("extension-build-real",Obj("op","project_build","embed",true));var buildReport=Report(built);Require(B(buildReport,"build.all_modules_verified"),"Build did not verify all outputs");foreach(var module in A(buildReport,"build.outputs")){var bytes=File.ReadAllBytes(S(module,"path"));Require(Convert.ToHexStringLower(SHA256.HashData(bytes))==S(module,"sha256"),"Built output digest mismatch");Require(S(Module(State(),S(module,"kind")),"sha256")==S(module,"sha256"),"Embedded build differs from real output");}Edit("extension-clear-built",Obj("op","module_remove","kinds",new JsonArray("rules","ui")));
            }
            var rules=Path.Combine(output,"rules.wasm");var ui=Path.Combine(output,"ui.wasm");File.WriteAllBytes(rules,Bytes((byte)'a'));File.WriteAllBytes(ui,Bytes((byte)'b'));
            Report(Edit("extension-validate",Obj("op","module_validate","kind","rules","source",Obj("kind","file","path",rules))));
            Report(Edit("extension-import",Obj("op","module_import","modules",new JsonArray(Obj("kind","rules","path",rules),Obj("kind","ui","path",ui)))));
            var imported=State();Require(B(Module(imported,"rules"),"embedded")&&B(Module(imported,"ui"),"embedded"),"Joint import missing");
            var exported=Path.Combine(output,"导出.wasm");var exportArgs=EditArgs("extension-export",Obj("op","module_export","kind","rules","path",exported,"overwrite","never"));var exportResult=Await(Tool("editor_extension_edit",exportArgs.DeepClone().AsObject()));Require(File.ReadAllBytes(exported).SequenceEqual(Bytes((byte)'a')),"Exported bytes differ");Require(S(exportResult,"output.actual_result.export.module.sha256")==Convert.ToHexStringLower(SHA256.HashData(Bytes((byte)'a'))),"Durable export receipt lost actual bytes");var exportedReport=ReportText(S(exportResult,"job_id"));
            var refused=Tool("editor_extension_edit",EditArgs("extension-no-overwrite",Obj("op","module_export","kind","rules","path",exported,"overwrite","never")),true);Require(S(refused,"error.code")=="editor_operation_rejected"&&S(refused,"error.message").Contains("Target exists"),"Existing-target export was not rejected clearly");Require(File.ReadAllBytes(exported).SequenceEqual(Bytes((byte)'a')),"Refused export changed target");
            Edit("extension-watch",Obj("op","watch_start","kind","rules","path",rules));File.WriteAllBytes(rules,Bytes((byte)'c'));var pending=Pending("rules");
            Tool("editor_extension_edit",EditArgs("extension-wrong-sha",Obj("op","watch_dismiss","kind","rules","expected_sha256",new string('0',64))),true);
            Tool("editor_extension_edit",EditArgs("extension-dismiss",Obj("op","watch_dismiss","kind","rules","expected_sha256",S(pending,"pending_sha256"))));
            File.WriteAllBytes(rules,Bytes((byte)'d'));pending=Pending("rules");Edit("extension-reimport",Obj("op","watch_reimport","kind","rules","expected_sha256",S(pending,"pending_sha256")));
            Require(S(Module(State(),"rules"),"sha256")==Convert.ToHexStringLower(SHA256.HashData(Bytes((byte)'d'))),"Stable version was not imported");
            Tool("editor_extension_edit",EditArgs("extension-stop",Obj("op","watch_stop","kind",null)));Require(!A(State(),"state.watch.sources").Any(),"Stop-all left a watch running");
            Edit("extension-remove",Obj("op","module_remove","kinds",new JsonArray("rules","ui")));Require(A(State(),"state.modules").All(m=>!B(m,"embedded")),"Modules were not removed");
            var closeReady=Stopwatch.StartNew();while(true){var state=Tool("editor_get_state",new JsonObject());if(S(state,"status")=="ready"&&!B(state,"busy.assets")&&!B(state,"busy.refresh")&&state["document"]!=null)break;Require(closeReady.Elapsed<TimeSpan.FromSeconds(90),"Editor did not settle before close");Thread.Sleep(100);}var closeContext=Tool("editor_get_state",Obj("capture_context",true));var close=Tool("document_edit",Obj("context_id",S(closeContext,"application_context_id"),"request_id","extension-close","mode","apply","dirty_policy","discard","operation",Obj("op","close")));var clock=Stopwatch.StartNew();while(true){var result=Tool("edit_status",Obj("plan_id",S(close,"plan_id")));if(B(result,"applied"))break;Require(clock.Elapsed<TimeSpan.FromSeconds(90),"Close timeout");Thread.Sleep(80);}
            Require(State()["state"]!["document"]==null,"Map remained open");
            var noMapProject=Path.Combine(output,"无地图项目");Edit("extension-create-no-map",Obj("op","project_create","path",noMapProject,"language","typescript"));Require(File.Exists(Path.Combine(noMapProject,"package.json")),"No-map project missing");
            Report(Edit("extension-validate-no-map",Obj("op","module_validate","kind","ui","source",Obj("kind","file","path",ui))));
            Write(Path.Combine(output,"restart-requests.json"),Obj("requests",new JsonArray(Obj("arguments",createArgs,"result",created,"report_text",createdReport),Obj("arguments",exportArgs,"result",exportResult,"report_text",exportedReport))));
            Console.WriteLine("PASS: project creation and inspection, exact retries, paged reports, joint modules, actual export bytes, no-overwrite, stable watch versions, stop-all, removal and no-map commands");return 0;
        } finally {Write(Path.Combine(output,cli.Has("receipt-only")?"restart-results.json":"results.json"),Obj("client_id",client,"calls",evidence,"sources",ToolSources(Self())));process.StandardInput.Close();if(!process.WaitForExit(5000))process.Kill(true);File.WriteAllText(Path.Combine(output,"bridge-stderr.log"),stderr.GetAwaiter().GetResult());}
    }
}
