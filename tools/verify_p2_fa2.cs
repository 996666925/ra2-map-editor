#!/usr/bin/env dotnet
#:property TargetFramework=net10.0
#:property PublishAot=false
using System.Diagnostics;
using System.IO.Compression;
using System.Reflection;
using System.Runtime.CompilerServices;
using System.Security.Cryptography;
using System.Text;
using System.Text.Json;

return await Fa2Verification.MainAsync(args);

static class Fa2Verification
{
    const string DecoderEntry = "3rdParty/xcc/misc/shp_decode.cpp";
    const string NativeSha256 = "EFF66907779C5A1459B8567D6299434D0741FF052F47401A5EC689B285258A88";
    static readonly UTF8Encoding Utf8 = new(false);
    static string ScriptPath([CallerFilePath] string path = "") => path;
    static string Repo => Path.GetDirectoryName(Path.GetDirectoryName(ScriptPath()))!;
    const string Help = """
        Verify a trusted, locally generated map with FinalAlert2's native decoders.
        Usage: dotnet run tools/verify_p2_fa2.cs -- -FinalAlertDir DIR [options]
          -FinalAlertDir DIR   FA2 installation containing lzo2.dll and Source Code/
                              TS_RA2_Mission_Editor_SourceCode.zip (required)
          -Map FILE           Default: target/p2-smoke/edited.map
          -Compiler EXE       Default: i686-w64-mingw32-clang++.exe (32-bit MinGW)
          -Output DIR         Default: target/p2-independent/probe
          -Generic            Skip the authored-placement checks, as in the PS1
          --help, -h, -?       Show help without requiring FA2 or a compiler
          --self-test         Run isolated tests without FA2 or a native compiler
        Option names are case-insensitive; --final-alert-dir, --map, --compiler,
        --output and --generic are also accepted. Values may use = or : separators.
        -Generic:$false disables Generic. Map/Output resolve from this script's repo;
        relative FinalAlertDir/Compiler paths resolve from the caller's directory.
        Each invocation builds in Output/run-<id> and saves command, result, stdout
        and stderr logs there. A successful run also writes Output/report.json.
        Compilation timeout: 120s; probe timeout: 60s. Exit: 0 success/help, 1 failure,
        2 invalid arguments, 130 cancellation (native nonzero exit codes are retained).
        The embedded native reader is unchanged and not safe for untrusted maps.
        """;

    sealed record Options(string? FinalAlertDir = null,
        string Map = "target/p2-smoke/edited.map",
        string Compiler = "i686-w64-mingw32-clang++.exe",
        string Output = "target/p2-independent/probe", bool Generic = false,
        bool Help = false, bool SelfTest = false);
    sealed record ProcessResult(int ExitCode, bool TimedOut);
    sealed class ProcessFailure(string message, int exitCode) : Exception(message)
    {
        public int ExitCode { get; } = exitCode;
    }

    public static async Task<int> MainAsync(string[] args)
    {
        // Private child mode only echoes test data / exits; it never opens game assets.
        if (args.Length > 0 && args[0] == "--self-test-child")
            return await TestChild(args[1..]);
        using var cancelled = new CancellationTokenSource();
        ConsoleCancelEventHandler cancel = (_, e) => { e.Cancel = true; cancelled.Cancel(); };
        Console.CancelKeyPress += cancel;
        try
        {
            var options = Parse(args);
            if (options.Help) { Console.WriteLine(Help); return 0; }
            if (options.SelfTest) return await SelfTest(cancelled.Token);
            return await Verify(options, cancelled.Token);
        }
        catch (ArgumentException e) { Console.Error.WriteLine($"ERROR: {e.Message}\nUse --help for usage."); return 2; }
        catch (ProcessFailure e) { Console.Error.WriteLine($"ERROR: {e.Message}"); return e.ExitCode; }
        catch (OperationCanceledException) { Console.Error.WriteLine("Cancelled; only this invocation's child process tree was stopped."); return 130; }
        catch (Exception e) { Console.Error.WriteLine($"ERROR: {e.Message}"); return 1; }
        finally { Console.CancelKeyPress -= cancel; }
    }

    static Options Parse(string[] args)
    {
        var o = new Options();
        var seen = new HashSet<string>(StringComparer.Ordinal);
        for (int i = 0; i < args.Length; i++)
        {
            string arg = args[i];
            if (!arg.StartsWith('-') || arg == "--") throw new ArgumentException($"Unexpected argument: {arg}");
            int separator = arg.IndexOfAny(['=', ':']);
            string name = (separator < 0 ? arg : arg[..separator]).TrimStart('-').Replace("-", "").ToLowerInvariant();
            string? value = separator < 0 ? null : arg[(separator + 1)..];
            if (name is "h" or "?") name = "help";
            if (name is not ("finalalertdir" or "map" or "compiler" or "output" or "generic" or "help" or "selftest"))
                throw new ArgumentException($"Unknown option: {arg}");
            if (!seen.Add(name)) throw new ArgumentException($"Duplicate option: {arg}");
            if (name is "help" or "selftest")
            {
                if (value != null) throw new ArgumentException($"{arg}: no value expected");
                o = name == "help" ? o with { Help = true } : o with { SelfTest = true };
            }
            else if (name == "generic")
            {
                bool enabled = true;
                if (value != null && !bool.TryParse(value.TrimStart('$'), out enabled))
                    throw new ArgumentException($"Invalid Generic switch value: {value}");
                o = o with { Generic = enabled };
            }
            else
            {
                if (value == null)
                {
                    if (++i == args.Length || args[i].StartsWith('-')) throw new ArgumentException($"Missing value for {arg}");
                    value = args[i];
                }
                if (string.IsNullOrWhiteSpace(value)) throw new ArgumentException($"Empty value for {arg}");
                o = name switch
                {
                    "finalalertdir" => o with { FinalAlertDir = value },
                    "map" => o with { Map = value },
                    "compiler" => o with { Compiler = value },
                    _ => o with { Output = value }
                };
            }
        }
        if (!o.Help && !o.SelfTest && o.FinalAlertDir == null) throw new ArgumentException("-FinalAlertDir is required");
        if (o.SelfTest && seen.Any(n => n is not ("selftest" or "help")))
            throw new ArgumentException("--self-test cannot be combined with verification options");
        return o;
    }

    static string Resolve(string value, string root) => Path.GetFullPath(value, root);
    static string ResolveCompiler(string value, string caller) =>
        Path.IsPathRooted(value) || value.Contains('/') || value.Contains('\\') ? Resolve(value, caller) : value;
    static void RequireFile(string path)
    {
        if (!File.Exists(path)) throw new FileNotFoundException($"Required input not found: {path}", path);
    }
    static void Check(bool condition, string message)
    {
        if (!condition) throw new InvalidDataException(message);
    }
    static void ValidateNativeSource() => Check(
        Convert.ToHexString(SHA256.HashData(Utf8.GetBytes(NativeSource))) == NativeSha256,
        "Embedded native source hash differs from the original fa2_pack_probe.cpp");

    static string ExtractDecoder(string zipPath)
    {
        using var zip = ZipFile.OpenRead(zipPath);
        var entry = zip.GetEntry(DecoderEntry) ?? throw new InvalidDataException($"FA2 archive has no {DecoderEntry}");
        using var reader = new StreamReader(entry.Open());
        return ExtractDecoderText(reader.ReadToEnd());
    }
    static string ExtractDecoderText(string source)
    {
        int start = source.IndexOf("int decode80c(", StringComparison.Ordinal);
        int end = start < 0 ? -1 : source.IndexOf("int decode80(", start, StringComparison.Ordinal);
        int licenseEnd = source.IndexOf("*/", StringComparison.Ordinal);
        Check(start >= 0 && end > start, "Cannot locate FinalAlert2 decode80c");
        Check(licenseEnd >= 0 && licenseEnd + 2 <= start, "Cannot locate FinalAlert2 copyright/license block");
        // Match the PS1 slices exactly; never translate or reimplement the decoder.
        return source[..(licenseEnd + 2)] + "\n" + source[start..end];
    }
    static string[] CompileArgs(string directory) =>
        ["-O2", "-fms-extensions", "-static", "-I", directory,
         Path.Combine(directory, "fa2_pack_probe.cpp"), "-o", Path.Combine(directory, "fa2-pack-probe.exe")];
    static string[] ProbeArgs(string map, bool generic) => generic ? [map, "--generic"] : [map];

    static async Task<int> Verify(Options o, CancellationToken ct)
    {
        if (!OperatingSystem.IsWindows()) throw new PlatformNotSupportedException("The FA2 native probe requires Windows and a 32-bit MinGW compiler.");
        string caller = Environment.CurrentDirectory;
        string finalAlert = Resolve(o.FinalAlertDir!, caller), map = Resolve(o.Map, Repo);
        string output = Resolve(o.Output, Repo), compiler = ResolveCompiler(o.Compiler, caller);
        string zip = Path.Combine(finalAlert, "Source Code", "TS_RA2_Mission_Editor_SourceCode.zip");
        string dll = Path.Combine(finalAlert, "lzo2.dll");
        // Unique build directories prevent stale executables and cross-run build races.
        Directory.CreateDirectory(output);
        using var outputLock = new FileStream(Path.Combine(output, ".verify-p2-fa2.lock"),
            FileMode.OpenOrCreate, FileAccess.ReadWrite, FileShare.None);
        string report = Path.Combine(output, "report.json");
        // Do not allow a user-selected input to be overwritten as a report.
        Check(!new[] { map, zip, dll, compiler, ScriptPath() }.Any(p =>
            string.Equals(p, report, StringComparison.OrdinalIgnoreCase)), "Output/report.json conflicts with an input");
        if (File.Exists(report)) File.Delete(report); // A failed rerun must not leave a stale passing report.
        RequireFile(map); RequireFile(zip); RequireFile(dll);
        ValidateNativeSource();
        string decoder = ExtractDecoder(zip);
        string build = Path.Combine(output, "run-" + Guid.NewGuid().ToString("N"));
        Directory.CreateDirectory(build);
        Console.Error.WriteLine($"FA2 probe artifacts: {build}");
        File.WriteAllText(Path.Combine(build, "fa2_pack_probe.cpp"), NativeSource, Utf8);
        File.WriteAllText(Path.Combine(build, "fa2_decode80.inc"), decoder, Utf8);
        File.Copy(dll, Path.Combine(build, "lzo2.dll"));
        var compiled = await RunProcess(compiler, CompileArgs(build), build, "compile", TimeSpan.FromSeconds(120), ct);
        EnsureSuccess(compiled, "Probe compilation failed", build);
        string exe = Path.Combine(build, "fa2-pack-probe.exe");
        RequireFile(exe);
        var probed = await RunProcess(exe, ProbeArgs(map, o.Generic), build, "probe", TimeSpan.FromSeconds(60), ct);
        EnsureSuccess(probed, "FinalAlert2 bundled decoders rejected the edited map", build);
        string stdout = Path.Combine(build, "probe.stdout.log");
        using (var json = JsonDocument.Parse(File.ReadAllBytes(stdout)))
            Check(json.RootElement.GetProperty("passed").GetBoolean(), "Native probe did not report passed=true");
        File.Copy(stdout, Path.Combine(build, "report.json"));
        // Same volume move publishes a complete report, not a partially copied JSON file.
        string pending = Path.Combine(output, "report-" + Guid.NewGuid().ToString("N") + ".tmp");
        File.Copy(stdout, pending);
        File.Move(pending, report, true);
        Console.Write(File.ReadAllText(stdout));
        return 0;
    }
    static void EnsureSuccess(ProcessResult result, string message, string directory)
    {
        if (result.TimedOut) throw new ProcessFailure($"{message}: timed out. Logs: {directory}", 1);
        if (result.ExitCode != 0) throw new ProcessFailure($"{message}: exit {result.ExitCode}. Logs: {directory}", result.ExitCode);
    }

    static async Task<ProcessResult> RunProcess(string executable, IReadOnlyList<string> args,
        string directory, string name, TimeSpan timeout, CancellationToken ct)
    {
        string prefix = Path.Combine(directory, name);
        var start = new ProcessStartInfo(executable)
        {
            WorkingDirectory = directory, UseShellExecute = false, CreateNoWindow = true,
            RedirectStandardOutput = true, RedirectStandardError = true
        };
        foreach (string arg in args) start.ArgumentList.Add(arg);
        File.WriteAllText(prefix + ".command.json", JsonSerializer.Serialize(new
        { executable, arguments = args, working_directory = directory, timeout_seconds = timeout.TotalSeconds }), Utf8);
        using var stdout = File.Create(prefix + ".stdout.log");
        using var stderr = File.Create(prefix + ".stderr.log");
        using var process = new Process { StartInfo = start };
        bool started = false, timedOut = false;
        int? code = null;
        string? error = null;
        var watch = Stopwatch.StartNew();
        try
        {
            ct.ThrowIfCancellationRequested();
            started = process.Start();
            Check(started, $"Could not start {executable}");
            // Drain both pipes concurrently and retain raw bytes, including on nonzero exit.
            Task drain = Task.WhenAll(process.StandardOutput.BaseStream.CopyToAsync(stdout),
                process.StandardError.BaseStream.CopyToAsync(stderr));
            using var deadline = CancellationTokenSource.CreateLinkedTokenSource(ct);
            deadline.CancelAfter(timeout);
            try { await process.WaitForExitAsync(deadline.Token); }
            catch (OperationCanceledException)
            {
                timedOut = !ct.IsCancellationRequested;
                // Never search for, attach to or terminate an existing editor/game process.
                StopOwnedProcess(process);
                await process.WaitForExitAsync().WaitAsync(TimeSpan.FromSeconds(10));
            }
            finally
            {
                try { await drain.WaitAsync(TimeSpan.FromSeconds(10)); }
                catch
                {
                    process.StandardOutput.Dispose(); process.StandardError.Dispose();
                    try { await drain.WaitAsync(TimeSpan.FromSeconds(2)); } catch { /* Preserve the original drain/timeout error. */ }
                    throw;
                }
            }
            code = process.ExitCode;
            ct.ThrowIfCancellationRequested();
            return new ProcessResult(code.Value, timedOut);
        }
        catch (Exception e)
        {
            error = e.Message;
            if (started) StopOwnedProcess(process);
            throw;
        }
        finally
        {
            await stdout.FlushAsync(); await stderr.FlushAsync();
            File.WriteAllText(prefix + ".result.json", JsonSerializer.Serialize(new
            { exit_code = code, timed_out = timedOut, cancelled = ct.IsCancellationRequested,
              elapsed_seconds = watch.Elapsed.TotalSeconds, error }), Utf8);
        }
    }

    static void StopOwnedProcess(Process process)
    {
        // A child may exit between HasExited and Kill; that race is not a new failure.
        try { if (!process.HasExited) process.Kill(entireProcessTree: true); }
        catch (InvalidOperationException) when (process.HasExited) { }
        catch (System.ComponentModel.Win32Exception) when (process.HasExited) { }
    }

    static (string Executable, string[] Arguments) SelfCommand(params string[] args)
    {
        string host = Environment.ProcessPath ?? throw new InvalidOperationException("No process path");
        string[] prefix = Path.GetFileNameWithoutExtension(host).Equals("dotnet", StringComparison.OrdinalIgnoreCase)
            ? [Assembly.GetExecutingAssembly().Location, "--self-test-child"] : ["--self-test-child"];
        return (host, [.. prefix, .. args]);
    }
    static async Task<int> TestChild(string[] args)
    {
        if (args.Length == 0) return 2;
        if (args[0] == "sleep") { await Task.Delay(TimeSpan.FromSeconds(30)); return 0; }
        if (args[0] == "echo")
        {
            Console.Write(JsonSerializer.Serialize(new { cwd = Environment.CurrentDirectory, arguments = args[1..] }));
            Console.Error.Write("self-test stderr"); return 0;
        }
        if (args[0] == "fail")
        {
            await Task.WhenAll(Console.Out.WriteAsync(new string('O', 131072)),
                Console.Error.WriteAsync(new string('E', 131072)));
            return 23;
        }
        return 2;
    }

    static async Task<int> SelfTest(CancellationToken ct)
    {
        string root = Path.Combine(Repo, "target", "verify-p2-fa2-self-test", Guid.NewGuid().ToString("N"), "with spaces 中文");
        Directory.CreateDirectory(root);
        int checks = 0;
        void Test(bool condition, string name) { Check(condition, "Self-test failed: " + name); checks++; Console.WriteLine("PASS " + name); }
        void Reject(Action action, string name)
        {
            bool rejected = false;
            try { action(); } catch (ArgumentException) { rejected = true; } catch (InvalidDataException) { rejected = true; }
            Test(rejected, name);
        }
        Test(Parse(["--help"]).Help && Parse(["-?"]).Help && Parse(["--self-test"]).SelfTest, "standalone help/self-test");
        var defaults = Parse(["-FinalAlertDir", "FA2"]);
        Test(defaults.Map == "target/p2-smoke/edited.map" && defaults.Output == "target/p2-independent/probe"
            && defaults.Compiler == "i686-w64-mingw32-clang++.exe" && !defaults.Generic, "PS1 defaults");
        var legacy = Parse(["-fInAlAlErTdIr", "FA 2", "-Map", "my map", "-Compiler", "my compiler", "-Output", "my output", "-Generic"]);
        var kebab = Parse(["--final-alert-dir=FA 2", "--map=my map", "--compiler=my compiler", "--output=my output", "--generic"]);
        Test(legacy == kebab, "legacy / kebab / equals / case compatibility");
        Test(!Parse(["-FinalAlertDir:FA2", "-Generic:$false"]).Generic && Parse(["-FinalAlertDir", "FA2", "-Generic:$true"]).Generic, "PowerShell colon and switch values");
        foreach (var bad in new[] { Array.Empty<string>(), new[] { "--map" }, new[] { "--final-alert-dir", "" },
            new[] { "--final-alert-dir", "--map", "x" }, new[] { "--unknown" }, new[] { "x" },
            new[] { "--help=1" }, new[] { "--help", "-h" }, new[] { "--self-test", "--generic" },
            new[] { "-FinalAlertDir", "FA2", "--generic=maybe" }, new[] { "-Map", "a", "--map", "b" } })
            Reject(() => Parse(bad), "reject arguments: " + string.Join(" ", bad));
        Test(Resolve(defaults.Map, Repo) == Path.Combine(Repo, "target", "p2-smoke", "edited.map"), "repo-relative map");
        Test(ResolveCompiler("compiler.exe", root) == "compiler.exe" &&
            ResolveCompiler("bin/compiler.exe", root) == Path.Combine(root, "bin", "compiler.exe"), "PATH compiler / caller-relative compiler");
        ValidateNativeSource(); Test(true, "embedded native source SHA256");
        string adjacent = Path.Combine(Repo, "tools", "fa2_pack_probe.cpp");
        if (File.Exists(adjacent)) Test(File.ReadAllBytes(adjacent).SequenceEqual(Utf8.GetBytes(NativeSource)), "embedded source byte-for-byte matches existing C++");
        string source = "/* upstream copyright\r\nlicense */\r\nignored\r\nint decode80c(const void* s) { return 123; }\r\n\r\nint decode80(void*) {}";
        string expected = "/* upstream copyright\r\nlicense */\nint decode80c(const void* s) { return 123; }\r\n\r\n";
        Test(ExtractDecoderText(source) == expected, "verbatim license and decoder slice (CRLF preserved)");
        Reject(() => ExtractDecoderText("int decode80c(){} int decode80(){}"), "reject missing license");
        Reject(() => ExtractDecoderText("/* license */ int decode80(){}"), "reject missing decode80c");
        Reject(() => ExtractDecoderText("/* license */ int decode80c(){}"), "reject missing end marker");
        string zipPath = Path.Combine(root, "fixture.zip");
        using (var zip = ZipFile.Open(zipPath, ZipArchiveMode.Create))
        using (var writer = new StreamWriter(zip.CreateEntry(DecoderEntry).Open(), Utf8)) writer.Write(source);
        Test(ExtractDecoder(zipPath) == expected, "FA2 archive extraction");
        string emptyZip = Path.Combine(root, "empty.zip");
        using (ZipFile.Open(emptyZip, ZipArchiveMode.Create)) { }
        Reject(() => ExtractDecoder(emptyZip), "reject absent archive entry");
        string emitted = Path.Combine(root, "fa2_pack_probe.cpp");
        File.WriteAllText(emitted, NativeSource, Utf8);
        Test(File.ReadAllBytes(emitted).SequenceEqual(Utf8.GetBytes(NativeSource)), "native source emitted without BOM or edits");
        Test(CompileArgs(root).SequenceEqual(new[] { "-O2", "-fms-extensions", "-static", "-I", root, emitted, "-o", Path.Combine(root, "fa2-pack-probe.exe") })
            && ProbeArgs("a map", false).SequenceEqual(["a map"]) && ProbeArgs("a map", true).SequenceEqual(["a map", "--generic"]), "unchanged compiler / probe arguments");
        if (OperatingSystem.IsWindows())
        {
            string output = Path.Combine(root, "preflight");
            Directory.CreateDirectory(output);
            string report = Path.Combine(output, "report.json");
            File.WriteAllText(report, "previous success");
            bool inputRejected = false;
            try { await Verify(defaults with { FinalAlertDir = root, Map = Path.Combine(root, "missing.map"), Output = output }, ct); }
            catch (FileNotFoundException) { inputRejected = true; }
            Test(inputRejected && !File.Exists(report), "missing input clears stale passing report");
            File.WriteAllText(report, "protected input");
            bool conflictRejected = false;
            try { await Verify(defaults with { FinalAlertDir = root, Map = report, Output = output }, ct); }
            catch (InvalidDataException) { conflictRejected = true; }
            Test(conflictRejected && File.ReadAllText(report) == "protected input", "input/report collision cannot overwrite input");
        }
        string cwd = Environment.CurrentDirectory;
        string[] tricky = ["space value", "quote\"value", "trailing slash \\", "", "中文", "&|<>^%!"];
        var echo = SelfCommand(["echo", .. tricky]);
        var echoed = await RunProcess(echo.Executable, echo.Arguments, root, "echo", TimeSpan.FromSeconds(20), ct);
        using (var json = JsonDocument.Parse(File.ReadAllText(Path.Combine(root, "echo.stdout.log"))))
            Test(echoed.ExitCode == 0 && !echoed.TimedOut && json.RootElement.GetProperty("cwd").GetString() == root
                && json.RootElement.GetProperty("arguments").EnumerateArray().Select(v => v.GetString()).SequenceEqual(tricky), "real child ArgumentList round-trip / working directory");
        Test(Environment.CurrentDirectory == cwd && File.ReadAllText(Path.Combine(root, "echo.stderr.log")) == "self-test stderr", "parent cwd unchanged / stderr retained");
        var fail = SelfCommand("fail");
        var failed = await RunProcess(fail.Executable, fail.Arguments, root, "fail", TimeSpan.FromSeconds(20), ct);
        Test(failed.ExitCode == 23 && !failed.TimedOut && new FileInfo(Path.Combine(root, "fail.stdout.log")).Length == 131072
            && new FileInfo(Path.Combine(root, "fail.stderr.log")).Length == 131072, "nonzero child / simultaneous large stdout and stderr");
        bool keptExit = false;
        try { EnsureSuccess(failed, "expected failure", root); } catch (ProcessFailure e) { keptExit = e.ExitCode == 23; }
        Test(keptExit, "native exit code propagated");
        var sleep = SelfCommand("sleep");
        var slept = await RunProcess(sleep.Executable, sleep.Arguments, root, "timeout", TimeSpan.FromMilliseconds(300), ct);
        Test(slept.TimedOut && slept.ExitCode != 0, "owned child timeout / termination");
        using (var stop = CancellationTokenSource.CreateLinkedTokenSource(ct))
        {
            stop.CancelAfter(300);
            bool wasCancelled = false;
            try { await RunProcess(sleep.Executable, sleep.Arguments, root, "cancel", TimeSpan.FromSeconds(20), stop.Token); }
            catch (OperationCanceledException) when (!ct.IsCancellationRequested) { wasCancelled = true; }
            Test(wasCancelled, "owned child cancellation");
        }
        bool missing = false;
        try { await RunProcess(Path.Combine(root, "no-such-executable.exe"), [], root, "missing", TimeSpan.FromSeconds(1), ct); }
        catch (System.ComponentModel.Win32Exception) { missing = true; }
        using (var json = JsonDocument.Parse(File.ReadAllText(Path.Combine(root, "missing.result.json"))))
            Test(missing && json.RootElement.GetProperty("exit_code").ValueKind == JsonValueKind.Null
                && json.RootElement.GetProperty("error").ValueKind == JsonValueKind.String, "launch failure logs retained");
        Console.WriteLine($"Self-test passed: {checks} checks. Artifacts: {root}");
        return 0;
    }

    // Exact UTF-8/LF contents of tools/fa2_pack_probe.cpp, including its final newline.
    // Deliberately embedded, not ported: all native decode and placement logic stays intact.
    const string NativeSource = """
// Local compatibility harness: uses FinalAlert2's unmodified XCC decode80c
// (extracted into the build directory) and its bundled lzo2.dll.
#include <windows.h>
#include <cassert>
#include <cstdio>
#include <cstdlib>
#include <cstring>
#include <fstream>
#include <iterator>
#include <sstream>
#include <string>
#include <vector>
using byte = unsigned char;
#include "fa2_decode80.inc"
using LzoDecode = int (__cdecl *)(const byte*, size_t, byte*, size_t*, void*);
static std::vector<byte> packed(const std::string& text, const std::string& section) {
    std::string payload, active, line;
    std::istringstream input(text);
    while (std::getline(input, line)) {
        auto comment=line.find(';'); if(comment!=std::string::npos)line.resize(comment);
        auto first=line.find_first_not_of(" \t\r");if(first==std::string::npos)continue;
        if(line[first]=='['){auto end=line.find(']',first);active=line.substr(first+1,end-first-1);continue;}
        if(active!=section)continue;
        auto eq=line.find('=');if(eq!=std::string::npos)payload+=line.substr(eq+1);
    }
    std::vector<byte> out;unsigned bits=0;int count=0;
    const std::string alphabet="ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    for(char c:payload){if(c=='=')break;if(c==' '||c=='\r'||c=='\t')continue;auto index=alphabet.find(c);if(index==std::string::npos)throw "bad base64";bits=(bits<<6)|index;count+=6;if(count>=8){count-=8;out.push_back(byte(bits>>count));}}
    return out;
}
static unsigned word(const byte* p){return p[0]|(unsigned(p[1])<<8);}
static std::vector<byte> unpack(const std::vector<byte>& src, LzoDecode lzo, bool is_lzo) {
    std::vector<byte> output;size_t offset=0;
    while(offset<src.size()){
        if(offset+4>src.size())throw "truncated chunk header";
        auto size_in=word(&src[offset]);auto size_out=word(&src[offset+2]);offset+=4;
        if(offset+size_in>src.size()||!size_in||size_out>8192)throw "invalid chunk size";
        // Spare space makes the original unchecked LCW implementation safe for
        // these trusted, locally generated smoke artifacts (never arbitrary input).
        std::vector<byte> dst(4*1024*1024);size_t actual=size_out;
        if(is_lzo){if(lzo(&src[offset],size_in,dst.data(),&actual,nullptr)!=0)throw "FA2 lzo2.dll rejected pack";}
        else actual=decode80c(&src[offset],dst.data(),size_in);
        if(actual!=size_out)throw "decoded length mismatch";
        output.insert(output.end(),dst.begin(),dst.begin()+actual);offset+=size_in;
        if(output.size()>4*1024*1024)throw "oversized map pack";
    }
    return output;
}
int main(int argc,char** argv) {
    try{
        if(argc!=2 && !(argc==3 && std::string(argv[2])=="--generic"))throw "usage: fa2-pack-probe <edited.map> [--generic]";
        const bool placements=argc==2;
        std::ifstream input(argv[1],std::ios::binary);if(!input)throw "map open failed";
        std::string text((std::istreambuf_iterator<char>(input)),{});
        HMODULE dll=LoadLibraryA("lzo2.dll");if(!dll)throw "FA2 lzo2.dll not found";
        auto lzo=reinterpret_cast<LzoDecode>(GetProcAddress(dll,"lzo1x_decompress_safe"));if(!lzo)throw "lzo export not found";
        auto terrain=unpack(packed(text,"IsoMapPack5"),lzo,true);
        auto overlay=unpack(packed(text,"OverlayPack"),lzo,false);
        auto frames=unpack(packed(text,"OverlayDataPack"),lzo,false);
        if(overlay.size()!=512*512||frames.size()!=512*512)throw "overlay dimensions";
        unsigned records=0;bool authored[3]={};
        for(size_t i=0;i+11<=terrain.size();i+=11){auto x=word(&terrain[i]);auto y=word(&terrain[i+2]);if(!x&&!y)break;records++;if(y==85&&x>=86&&x<=88)authored[x-86]=true;}
        if(placements){
        if(!authored[0]||!authored[1]||!authored[2])throw "painted terrain missing";
        if(overlay[85*512+91]!=102||frames[85*512+91]!=11)throw "ore not at expected cell";
        if(overlay[87*512+91]!=27)throw "gems not at expected cell";
        if(text.find("Neutral,GAPOWR,256,86,88,")==std::string::npos)throw "building missing";
        if(text.find("Neutral,E1,256,89,88,")==std::string::npos)throw "infantry missing";
        if(text.find("0=85086")==std::string::npos)throw "waypoint missing";
        }
        if(!records)throw "empty terrain pack";
        std::printf("{\"passed\":true,\"decoder\":\"FinalAlert2 XCC decode80c + bundled lzo2.dll\",\"terrain_records\":%u,\"terrain_bytes\":%zu,\"overlay_bytes\":%zu,\"frame_bytes\":%zu,\"placements\":%s,\"waypoint\":%s}\n",records,terrain.size(),overlay.size(),frames.size(),placements?"true":"false",placements?"true":"false");
        FreeLibrary(dll);return 0;
    }catch(const char* error){std::fprintf(stderr,"%s\n",error);return 1;}
}
""" + "\n";
}
