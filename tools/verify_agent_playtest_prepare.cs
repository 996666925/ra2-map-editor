#!/usr/bin/env dotnet
#:property TargetFramework=net10.0
#:property PublishAot=false
#:include lib/Verification.cs
using System.Diagnostics;
using System.Text;
using System.Text.Json.Nodes;
using static V;
return Guard(()=>PreparationAcceptance.Run(args));
static class PreparationAcceptance
{
    public static int Run(string[] args)
    {
        var cli=new Cli(args,"Check frozen playtest preparation through official MCP.","","bridge output client-id engine","empty");if(cli.Help)return 0;
        var output=cli.Path("output","target/agent-smoke-playtest-prepare");Directory.CreateDirectory(output);var evidence=new JsonArray();var checks=new JsonObject();
        var engine=cli.Path("engine","H:/Projects/ra2/vera20k/target/release/vera20k.exe");var identity=cli.Text("client-id","playtest-prepare-runtime");
        using var client=new Client(cli.Path("bridge","target/debug/ra2-map-mcp.exe"),identity,evidence);
        using var other=new Client(cli.Path("bridge","target/debug/ra2-map-mcp.exe"),identity+"-other",evidence);
        JsonNode Tool(string tool,JsonObject input,bool error=false)=>client.Tool(tool,input,error);
        JsonNode State()=>Tool("editor_get_state",new JsonObject());
        JsonNode Settings()=>Tool("editor_playtest_state",new JsonObject());
        string Context()=>S(Tool("editor_get_state",Obj("capture_context",true,"scope",Obj("kind","document"))),"context.context_ref");
        JsonNode Edit(string id,JsonObject patch)=>Tool("editor_playtest_edit",Obj("context_id",S(Settings(),"playtest_context_id"),"request_id",id,"patch",patch));
        JsonObject PrepareArgs(string id)=>Obj("context_ref",Context(),"settings_context_id",S(Settings(),"playtest_context_id"),"request_id",id);
        JsonNode Job(string id)=>Tool("editor_job",Obj("op","get","reference",id));
        JsonNode Wait(string id,string wanted){var timer=Stopwatch.StartNew();while(true){var value=Job(id);if(S(value,"status")==wanted&&!B(value,"worker_occupied"))return value;Require(S(value,"status")=="preparing"||S(value,"status")==wanted,value.ToJsonString());Require(timer.Elapsed<TimeSpan.FromSeconds(140),"Preparation did not settle");Thread.Sleep(100);}}
        JsonNode Report(string id){var text=new StringBuilder();int offset=0;string? digest=null;while(true){var page=Tool("editor_playtest_report",Obj("job_id",id,"offset",offset));Require(I(page,"page.offset")==offset,"Report skipped characters");digest??=S(page,"page.report_sha256");Require(digest==S(page,"page.report_sha256"),"Report changed across pages");text.Append(S(page,"page.text"));if(Get(page,"page.next_offset")==null){Require(text.ToString().EnumerateRunes().Count()==I(page,"page.total_chars")&&Hash(Encoding.UTF8.GetBytes(text.ToString()))==digest,"Full report hash differs");return JsonNode.Parse(text.ToString())!;}offset=I(page,"page.next_offset");}}
        try {
            var timer=Stopwatch.StartNew();while(A(Tool("editor_list_sessions",new JsonObject()),"sessions").Count()!=1){Require(timer.Elapsed<TimeSpan.FromSeconds(30),"Expected one isolated editor");Thread.Sleep(100);}timer.Restart();JsonNode initial;while(true){initial=State();if(!B(initial,"busy.loading")&&!B(initial,"busy.assets")&&!B(initial,"busy.refresh"))break;Require(timer.Elapsed<TimeSpan.FromSeconds(120),"Editor not ready");Thread.Sleep(100);}
            var original=Settings();
            if(cli.Has("empty")){
                Require(Field(initial,"document")==null,"Expected no map");
                Tool("editor_playtest_prepare",Obj("context_ref","no-map","settings_context_id",S(original,"playtest_context_id"),"request_id","no-map"),true);
                Require(Eq(State()["document"],initial["document"])&&Eq(Settings()["state"],original["state"]),"No-map refusal changed editor");
                checks["empty_entry_refuses_without_changes"]=true;
            }else{
                string originalExe=S(Tool("editor_playtest_state",Obj("path","executable")),"path.text");Require(!B(original,"state.executable.truncated"),"Use short initial executable path");
                void Author(string id,string value)=>Tool("map_settings_edit",Obj("context_id",Context(),"request_id",id,"mode","apply","operations",new JsonArray(Obj("op","author","author",value))));
                Author("prepare-author-one","Prepared unsaved author");Edit("prepare-settings",Obj("executable",engine,"seed",-7878,"mission",false,"observer",false,"ai",0));
                var baseline=State();var settingsBefore=Settings();var prepareArgs=PrepareArgs("prepare-one");var accepted=Tool("editor_playtest_prepare",prepareArgs.DeepClone().AsObject());string id=S(accepted,"job_id");
                Require(S(accepted,"status")=="preparing","Prepare did not return immediately");var ready=Wait(id,"ready");
                Require(Eq(State()["document"],baseline["document"])&&Eq(Settings()["state"],settingsBefore["state"]),"Preparation changed document/settings");
                Author("prepare-author-two","Later unsaved author");Edit("prepare-next-settings",Obj("seed",-8989));var later=State();var laterSettings=Settings();
                var report=Report(id);Write(Path.Combine(output,"prepared.json"),report);string folder=S(report,"folder");
                Require(S(report,"source")=="current_unsaved_document"&&S(report,"document_id")==S(baseline,"document.document_id")&&S(report,"document_revision")==S(baseline,"document.revision")&&I(report,"options.seed")==-7878,"Preparation captured wrong map/settings");
                Require(!B(report,"process_started")&&!File.Exists(Path.Combine(folder,"stdout.log"))&&!File.Exists(Path.Combine(folder,"stderr.log")),"Preparation started a game");
                Require(S(report,"engine_sha256")==HashFile(engine)&&S(report,"snapshot_sha256")==HashFile(Path.Combine(folder,"spawnmap.ini")),"Engine/map hash differs");
                var map=File.ReadAllText(Path.Combine(folder,"spawnmap.ini"));Require(map.Contains("Prepared unsaved author")&&!map.Contains("Later unsaved author"),"Later edit changed frozen map");
                foreach(var file in A(report,"files")){var path=Path.Combine(folder,S(file,"path"));Require(HashFile(path)==S(file,"sha256")&&new FileInfo(path).Length==I(file,"bytes"),"Actual control-file hash/length differs");}
                checks["actual_frozen_unsaved_map_options_engine_and_control_files"]=true;
                Require(Eq(Tool("editor_playtest_prepare",prepareArgs.DeepClone().AsObject()),accepted),"Exact prepare retry differs");Require(Eq(State()["document"],later["document"])&&Eq(Settings()["state"],laterSettings["state"]),"Retry changed later choices");
                other.Tool("editor_job",Obj("op","get","reference",id),true);other.Tool("editor_playtest_report",Obj("job_id",id),true);
                Tool("editor_playtest_prepare",Obj("context_ref",Context(),"settings_context_id",S(settingsBefore,"playtest_context_id"),"request_id","prepare-stale"),true);
                checks["full_report_pages_retry_foreign_and_stale_contexts"]=true;
                Edit("prepare-missing-settings",Obj("executable",Path.Combine(output,"missing.exe")));var missing=Tool("editor_playtest_prepare",PrepareArgs("prepare-missing"));Wait(S(missing,"job_id"),"failed");Require(Directory.GetDirectories(Path.GetDirectoryName(folder)!).Length==1,"Failed preparation leaked a directory");
                Edit("prepare-return-engine",Obj("executable",engine));var cancelPlan=Tool("editor_playtest_prepare",PrepareArgs("prepare-cancel"));string cancelId=S(cancelPlan,"job_id");Tool("editor_job",Obj("op","cancel","reference",cancelId,"request_id","prepare-cancel-job"));Wait(cancelId,"cancelled");Require(Directory.Exists(folder)&&Directory.GetDirectories(Path.GetDirectoryName(folder)!).Length==1,"Cancel deleted another preparation or leaked files");
                var releaseArgs=Obj("op","release","reference",id,"request_id","prepare-release");var released=Tool("editor_job",releaseArgs.DeepClone().AsObject());Require(S(released,"status")=="released"&&!Directory.Exists(folder),"Release did not clean private directory");Require(Eq(Tool("editor_job",releaseArgs.DeepClone().AsObject()),released),"Release retry differs");Tool("editor_playtest_report",Obj("job_id",id),true);
                checks["failed_cancelled_and_released_preparations_clean_only_owned_files"]=true;
                var restore=original["state"]!["options"]!.DeepClone().AsObject();restore.Remove("ai_bot");restore["executable"]=originalExe;if(Field(original,"state.options.display")==null)restore["display"]=Obj("op","automatic");else restore["display"]=Obj("op","named","id",S(original,"state.options.display.value"));Edit("prepare-restore-settings",restore);
                for(int i=0;i<2;i++){var state=State();Tool("history_step",Obj("context_ref",Context(),"direction","undo","expected_token",S(state,"document.undo_token")));}
                var final=State();Require(S(final,"document.document_id")==S(initial,"document.document_id")&&!B(final,"document.dirty")&&Field(final,"document.undo_token")==Field(initial,"document.undo_token"),"Document did not restore");Require(Eq(Settings()["state"],original["state"]),"Settings did not restore");
                checks["full_settings_and_document_restored"]=true;
            }
            Write(Path.Combine(output,"evidence.json"),Obj("pass",true,"checks",checks,"calls",evidence,"sources",ToolSources(Self())));Console.WriteLine("PASS: frozen preparation, actual files, contexts, retry, cancel, release and restoration");return 0;
        }finally{Write(Path.Combine(output,"calls.json"),Obj("checks",checks,"calls",evidence,"sources",ToolSources(Self())));}
    }
    sealed class Client:IDisposable
    {
        readonly Process process;readonly Task<string> stderr;readonly JsonArray evidence;int sequence;
        public Client(string bridge,string id,JsonArray evidence){this.evidence=evidence;process=new Process{StartInfo=new ProcessStartInfo(bridge){RedirectStandardInput=true,RedirectStandardOutput=true,RedirectStandardError=true,UseShellExecute=false,CreateNoWindow=true,StandardOutputEncoding=Encoding.UTF8}};process.StartInfo.ArgumentList.Add("--client-id");process.StartInfo.ArgumentList.Add(id);Require(process.Start(),"Bridge failed");stderr=process.StandardError.ReadToEndAsync();Rpc("initialize",Obj("protocolVersion","2025-11-25","capabilities",new JsonObject(),"clientInfo",Obj("name","preparation-acceptance","version","1")));Send(Obj("method","notifications/initialized"));}
        void Send(JsonObject value){value["jsonrpc"]="2.0";process.StandardInput.WriteLine(value.ToJsonString());process.StandardInput.Flush();}
        JsonNode Rpc(string method,JsonObject parameters){int id=++sequence;Send(Obj("id",id,"method",method,"params",parameters));while(true){var line=process.StandardOutput.ReadLineAsync().WaitAsync(TimeSpan.FromSeconds(150)).GetAwaiter().GetResult();Require(line!=null,"Bridge exited");var response=JsonNode.Parse(line!)!;if(response["id"]==null)continue;Require(I(response,"id")==id&&response["error"]==null,response.ToJsonString());return response["result"]!.DeepClone();}}
        public JsonNode Tool(string name,JsonObject input,bool error=false){var response=Rpc("tools/call",Obj("name",name,"arguments",input));var result=response["structuredContent"]?.DeepClone()??JsonNode.Parse(S(A(response,"content").First(content=>S(content,"type")=="text"),"text"))!;Require(Encoding.UTF8.GetByteCount(result.ToJsonString())<7168,"Response exceeded budget");evidence.Add(Obj("tool",name,"input",input,"result",result));Require((response["isError"]?.GetValue<bool>()==true)==error,response.ToJsonString());Console.WriteLine(name+": error="+error);return result;}
        public void Dispose(){process.StandardInput.Close();if(!process.WaitForExit(5000))process.Kill(true);var error=stderr.GetAwaiter().GetResult();if(error.Length>0)Console.Error.WriteLine(error);process.Dispose();}
    }
}
