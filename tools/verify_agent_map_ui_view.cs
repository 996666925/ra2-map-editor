#!/usr/bin/env dotnet
#:property TargetFramework=net10.0
#:property PublishAot=false
#:include lib/Verification.cs
using System.Diagnostics;
using System.Security.Cryptography;
using System.Text;
using System.Text.Json.Nodes;
using static V;

return Guard(() => MapUiViewAcceptance.Run(args));

// Actual official rmcp bridge; use a saved disposable map and isolated user directory.
static class MapUiViewAcceptance
{
    public static int Run(string[] args)
    {
        var cli=new Cli(args,"Verify shared map UI artboard controls through real rmcp.","","bridge output client-id", "image");
        if(cli.Help)return 0;
        var output=cli.Path("output","target/agent-smoke-map-ui-view");Directory.CreateDirectory(output);
        var client=cli.Text("client-id","map-ui-view-runtime");
        using var process=new Process {StartInfo=new ProcessStartInfo(cli.Path("bridge","target/debug/ra2-map-mcp.exe")){RedirectStandardInput=true,RedirectStandardOutput=true,RedirectStandardError=true,UseShellExecute=false,CreateNoWindow=true,StandardOutputEncoding=Encoding.UTF8}};
        process.StartInfo.ArgumentList.Add("--client-id");process.StartInfo.ArgumentList.Add(client);Require(process.Start(),"Bridge did not start");
        var stderr=process.StandardError.ReadToEndAsync();int sequence=0;var evidence=new JsonArray();
        void Send(JsonObject message){message["jsonrpc"]="2.0";process.StandardInput.WriteLine(message.ToJsonString());process.StandardInput.Flush();}
        JsonNode Rpc(string method,JsonObject parameters){int id=++sequence;Send(Obj("id",id,"method",method,"params",parameters));while(true){var line=process.StandardOutput.ReadLineAsync().WaitAsync(TimeSpan.FromSeconds(90)).GetAwaiter().GetResult();Require(line!=null,"Bridge exited");var response=JsonNode.Parse(line!)!;if(response["id"]==null)continue;Require(response["id"]!.GetValue<int>()==id&&response["error"]==null,response.ToJsonString());return response["result"]!.DeepClone();}}
        JsonNode Tool(string name,JsonObject arguments,bool error=false){var response=Rpc("tools/call",Obj("name",name,"arguments",arguments));var failed=response["isError"]?.GetValue<bool>()==true;Require(failed==error,response.ToJsonString());if(name=="editor_map_ui_view_image"&&!failed){var data=response["content"]!.AsArray().Single(c=>S(c,"type")=="image")!["data"]!.GetValue<string>();var bytes=Convert.FromBase64String(data);File.WriteAllBytes(Path.Combine(output,"canvas.png"),bytes);}
            var result=response["structuredContent"]?.DeepClone()??JsonNode.Parse(response["content"]!.AsArray().First(c=>S(c,"type")=="text")!["text"]!.GetValue<string>())!;evidence.Add(Obj("tool",name,"input",arguments.DeepClone(),"result",result.DeepClone()));Console.WriteLine($"{name}: error={failed} status={Get(result,"status")}");return result;}
        JsonNode State()=>Tool("editor_get_state",new JsonObject());
        JsonNode Ready(){var clock=Stopwatch.StartNew();while(true){var value=State();if(S(value,"status")=="ready"&&!B(value,"busy.assets")&&!B(value,"busy.refresh"))return value;Require(clock.Elapsed<TimeSpan.FromSeconds(120),"Map did not finish refreshing");Thread.Sleep(100);}}
        void DocumentUnchanged(JsonNode initial)=>Require(Eq(State()["document"],initial["document"]),"File/resource operation changed document history");
        try {
            Rpc("initialize",Obj("protocolVersion","2025-11-25","capabilities",new JsonObject(),"clientInfo",Obj("name","map-ui-view-acceptance","version","1")));Send(Obj("method","notifications/initialized"));
            var discovery=Stopwatch.StartNew();while(true){var sessions=Tool("editor_list_sessions",new JsonObject());if(A(sessions,"sessions").Count()==1)break;Require(discovery.Elapsed<TimeSpan.FromSeconds(30),"Expected one isolated editor");Thread.Sleep(100);}
            var initial=Ready();
            JsonNode Read()=>Tool("editor_map_ui_view_state",new JsonObject());
            JsonObject Args(JsonNode state,string id,JsonObject op)=>Obj("context_id",S(state,"view_context_id"),"request_id",id,"operation",op);
            JsonNode Edit(string id,JsonObject op)=>Tool("editor_map_ui_view_edit",Args(Read(),id,op));
            var first=Read();Require(!B(first,"state.workspace_open")&&!B(first,"state.draft_blocked"),"Use clean map with closed layout workspace");var original=first["state"]!.DeepClone();
            var config=Obj("screen",new JsonArray(1234,987),"zoom",2.5,"pan_points",new JsonArray(42,-77),"preview_only",true,"grid",false,"snap",false,"grid_step",16);
            if(cli.Has("image")) {
                Tool("editor_map_ui_view_image",Obj("view_context_id",S(first,"view_context_id"),"max_dimension",1024),true);
                Require(Eq(Read()["state"],original),"Hidden image request changed view");
                var fitted=original["configuration"]!.DeepClone();fitted["screen"]=new JsonArray(800,600);fitted["zoom"]=1;fitted["pan_points"]=new JsonArray(0,0);fitted["preview_only"]=true;fitted["grid"]=false;
                Edit("ui-image-configure",Obj("op","configure","configuration",fitted));Edit("ui-image-show",Obj("op","show"));Thread.Sleep(300);
                var before=Read();Tool("editor_map_ui_view_image",Obj("view_context_id","not-a-context","max_dimension",1024),true);Require(Eq(Read()["state"],before["state"]),"Stale image request changed view");
                var picture=Tool("editor_map_ui_view_image",Obj("view_context_id",S(before,"view_context_id"),"max_dimension",1024));
                Require(S(picture,"content_scope")=="visible_canvas"&&S(picture,"effect")=="read_only"&&I(picture,"art_pending")==0&&I(picture,"art_unavailable")==0,"Screenshot scope or Art diagnosis differs");
                Require(Eq(Read()["state"],before["state"]),"Screenshot changed controls");DocumentUnchanged(initial);
                var png=File.ReadAllBytes(Path.Combine(output,"canvas.png"));var pixels=DecodePng(png,out var width,out var height);Require(width==I(picture,"image.width")&&height==I(picture,"image.height")&&width<=1024&&height<=1024,"Actual image dimensions differ");
                int sourceWidth=I(picture,"source_size.0"),sourceHeight=I(picture,"source_size.1"),largest=Math.Max(sourceWidth,sourceHeight);
                Require(width==(largest>1024?Math.Max(1,sourceWidth*1024/largest):sourceWidth)&&height==(largest>1024?Math.Max(1,sourceHeight*1024/largest):sourceHeight)&&B(picture,"scaled")== (largest>1024),"DPI-aware native crop/downscale dimensions differ");
                Require(I(picture,"crop_pixels.2")-I(picture,"crop_pixels.0")==sourceWidth&&I(picture,"crop_pixels.3")-I(picture,"crop_pixels.1")==sourceHeight,"Crop and source pixels differ");
                int black=0,background=0;for(int i=0;i<width*height;i++){Require(pixels[i*4+3]==255,"Real GUI screenshot should be opaque");if(pixels[i*4]==0&&pixels[i*4+1]==0&&pixels[i*4+2]==0)black++;if(pixels[i*4]==31&&pixels[i*4+1]==38&&pixels[i*4+2]==46)background++;}
                Require(black>20&&background>width*height/2,"Actual canvas Bar or background pixels absent");
                Edit("ui-image-hide",Obj("op","hide"));Edit("ui-image-restore-config",Obj("op","configure","configuration",original["configuration"]!.DeepClone()));Edit("ui-image-restore-select",Obj("op","select","name",original["selected"]?.DeepClone()));
                Require(Eq(Read()["state"],original),"Screenshot full view restoration differs");DocumentUnchanged(initial);
                Write(Path.Combine(output,"pixels.json"),Obj("width",width,"height",height,"black_bar_pixels",black,"canvas_background_pixels",background,"png_sha256",Convert.ToHexString(SHA256.HashData(png))));
                Console.WriteLine("PASS: actual egui canvas standard MCP PNG, independent RGBA decode/crop/Bar/background verification, hidden/stale refusal and complete restoration");return 0;
            }
            var configure=Args(first,"ui-view-configure",Obj("op","configure","configuration",config.DeepClone()));var configured=Tool("editor_map_ui_view_edit",configure.DeepClone().AsObject());Require(Eq(configured["state"]!["configuration"],config)&&!B(configured,"state.workspace_open"),"Hidden configuration differs");DocumentUnchanged(initial);
            var stale=Args(first,"ui-view-stale",Obj("op","fit"));Tool("editor_map_ui_view_edit",stale,true);Require(Eq(Read()["state"],configured["state"]),"Stale request changed view");DocumentUnchanged(initial);
            var badConfig=config.DeepClone();badConfig["screen"]=new JsonArray(1,987);Tool("editor_map_ui_view_edit",Args(Read(),"ui-view-invalid",Obj("op","configure","configuration",badConfig)),true);Require(Eq(Read()["state"],configured["state"]),"Invalid config changed view");
            Tool("editor_map_ui_view_edit",Args(Read(),"ui-view-missing",Obj("op","select","name","MissingComponent")),true);Require(Eq(Read()["state"],configured["state"]),"Missing selection changed view");
            var selected=Edit("ui-view-select",Obj("op","select","name","actual"));Require(S(selected,"state.selected")=="Actual","Selection not canonical");
            var shown=Edit("ui-view-show",Obj("op","show"));Require(B(shown,"state.workspace_open"),"Show did not enter real workspace");Thread.Sleep(300);var actual=Read();Require(Eq(actual["state"]!["configuration"],config)&&S(actual,"state.selected")=="Actual","GUI frame reset requested controls");DocumentUnchanged(initial);
            var fit=Edit("ui-view-fit",Obj("op","fit"));Require(Get(fit,"state.configuration.zoom")!.GetValue<double>()==1&&Eq(Get(fit,"state.configuration.pan_points"),new JsonArray(0,0)),"Fit did not reset controls");
            var beforeRetry=Read();Require(Eq(Tool("editor_map_ui_view_edit",configure.DeepClone().AsObject()),configured),"Exact retry receipt differs");Require(Eq(Read()["state"],beforeRetry["state"]),"Old configure retry overwrote later fit");DocumentUnchanged(initial);
            Edit("ui-view-hide",Obj("op","hide"));Require(!B(Read(),"state.workspace_open"),"Hide left real workspace open");
            Edit("ui-view-restore-config",Obj("op","configure","configuration",original["configuration"]!.DeepClone()));Edit("ui-view-restore-select",Obj("op","select","name",original["selected"]?.DeepClone()));
            Require(Eq(Read()["state"],original),"Full original preview state differs");DocumentUnchanged(initial);
            Console.WriteLine("PASS: shared hidden controls, actual GUI show/select/fit/hide, three strict zero-effect refusals, exact retry preserves later controls and document/history restoration");return 0;
        } finally {Write(Path.Combine(output,"results.json"),Obj("client_id",client,"calls",evidence,"sources",ToolSources(Self())));process.StandardInput.Close();if(!process.WaitForExit(5000))process.Kill(true);File.WriteAllText(Path.Combine(output,"bridge-stderr.log"),stderr.GetAwaiter().GetResult());}
    }
    static byte[] DecodePng(byte[] png,out int width,out int height)
    {
        int Int(int at)=>System.Buffers.Binary.BinaryPrimitives.ReadInt32BigEndian(png.AsSpan(at,4));
        Require(png.AsSpan(0,8).SequenceEqual(new byte[]{137,80,78,71,13,10,26,10}),"PNG signature");width=Int(16);height=Int(20);Require(png[24]==8&&png[25]==6&&png[28]==0,"Expected noninterlaced RGBA8 PNG");using var packed=new MemoryStream();for(int at=8;at<png.Length;){int count=Int(at);var type=Encoding.ASCII.GetString(png,at+4,4);if(type=="IDAT")packed.Write(png,at+8,count);at+=12+count;}packed.Position=0;using var zip=new System.IO.Compression.ZLibStream(packed,System.IO.Compression.CompressionMode.Decompress);using var unpacked=new MemoryStream();zip.CopyTo(unpacked);var scan=unpacked.ToArray();int stride=width*4;Require(scan.Length==(stride+1)*height,"PNG inflated length");var raw=new byte[stride*height];
        int Paeth(int a,int b,int c){int p=a+b-c,pa=Math.Abs(p-a),pb=Math.Abs(p-b),pc=Math.Abs(p-c);return pa<=pb&&pa<=pc?a:pb<=pc?b:c;}
        for(int y=0;y<height;y++)for(int x=0;x<stride;x++){int a=x>=4?raw[y*stride+x-4]:0,b=y>0?raw[(y-1)*stride+x]:0,c=y>0&&x>=4?raw[(y-1)*stride+x-4]:0;int add=scan[y*(stride+1)] switch{0=>0,1=>a,2=>b,3=>(a+b)/2,4=>Paeth(a,b,c),_=>throw new Exception("PNG filter")};raw[y*stride+x]=unchecked((byte)(scan[y*(stride+1)+1+x]+add));}return raw;
    }

}
