using System.Diagnostics;
using System.Globalization;
using System.Runtime.CompilerServices;
using System.Runtime.InteropServices;
using System.Security.Cryptography;
using System.Text;
using System.Text.Json;
using System.Text.Json.Nodes;

// Shared by file-based tools without assuming the repository working directory.
static class V
{
    public static readonly JsonSerializerOptions JsonOptions = new()
    {
        WriteIndented = true,
        Encoder = System.Text.Encodings.Web.JavaScriptEncoder.UnsafeRelaxedJsonEscaping
    };
    public static JsonNode Read(string path) => JsonNode.Parse(File.ReadAllText(path, Encoding.UTF8)) ?? throw new InvalidDataException($"Empty JSON: {path}");
    public static JsonNode? Get(JsonNode? node, string path = "")
    {
        if (path.Length == 0)
            return node;
        foreach (var key in path.Split('.'))
        {
            if (node is JsonArray array)
            {
                int i = int.Parse(key, CultureInfo.InvariantCulture);
                node = array[i < 0 ? array.Count + i : i];
            }
            else
                node = node?[key];
        }

        return node;
    }

    // Optional lookup is explicit (Get); checks must not accept absent evidence as false.
    public static JsonNode? Field(JsonNode? node, string path)
    {
        foreach (var key in path.Split('.'))
        {
            if (node is JsonObject obj && obj.TryGetPropertyValue(key, out var value))
                node = value;
            else if (node is JsonArray array && int.TryParse(key, out int index) && (index < 0 ? index + array.Count : index)is int actual && actual >= 0 && actual < array.Count)
                node = array[actual];
            else
                throw new InvalidDataException($"Missing field: {path}");
        }

        return node;
    }

    public static JsonNode Required(JsonNode? node, string path = "") => (path.Length == 0 ? node : Field(node, path)) ?? throw new InvalidDataException($"Null or missing field: {path}");
    public static bool B(JsonNode? node, string path = "") => Required(node, path).GetValue<bool>();
    public static double N(JsonNode? node, string path = "")
    {
        var v = Get(node, path) as JsonValue ?? throw new InvalidDataException($"Missing number: {path}");
        if (v.TryGetValue<double>(out var d))
            return d;
        if (v.TryGetValue<int>(out var i))
            return i;
        if (v.TryGetValue<long>(out var l))
            return l;
        if (v.TryGetValue<uint>(out var u))
            return u;
        if (v.TryGetValue<ulong>(out var ul))
            return ul;
        if (v.TryGetValue<float>(out var f))
            return f;
        if (v.TryGetValue<decimal>(out var dec))
            return (double)dec;
        throw new InvalidDataException($"Not a number: {path}");
    }

    public static int I(JsonNode? node, string path = "")
    {
        double value = N(node, path);
        Require(double.IsFinite(value) && value == Math.Truncate(value) && value >= int.MinValue && value <= int.MaxValue, $"Not an Int32: {path}");
        return (int)value;
    }

    public static string S(JsonNode? node, string path = "") => Get(node, path)?.GetValue<string>() ?? throw new InvalidDataException($"Missing string: {path}");
    public static IEnumerable<JsonNode> A(JsonNode? node, string path = "") => (Get(node, path) as JsonArray ?? throw new InvalidDataException($"Missing array: {path}")).Select(x => x ?? throw new InvalidDataException($"Null array item: {path}"));
    public static bool Eq(JsonNode? a, JsonNode? b) => JsonNode.DeepEquals(a, b);
    public static JsonNode? Node(object? value) => value is JsonNode n ? n.DeepClone() : JsonSerializer.SerializeToNode(value);
    public static JsonObject Obj(params object? [] pairs)
    {
        var o = new JsonObject();
        for (int i = 0; i < pairs.Length; i += 2)
            o[(string)pairs[i]!] = Node(pairs[i + 1]);
        return o;
    }

    public static JsonArray Arr(IEnumerable<JsonNode?> values) => new(values.Select(Node).ToArray());
    public static void Write(string path, JsonNode value) => File.WriteAllText(path, value.ToJsonString(JsonOptions) + "\n", new UTF8Encoding(false));
    public static string Hash(byte[] bytes) => Convert.ToHexStringLower(SHA256.HashData(bytes));
    public static string HashFile(string path)
    {
        using var stream = File.OpenRead(path);
        return Convert.ToHexStringLower(SHA256.HashData(stream));
    }

    public static void Require(bool condition, string message)
    {
        if (!condition)
            throw new InvalidDataException(message);
    }

    public static bool Passed(JsonObject checks) => checks.Count > 0 && checks.All(p => B(p.Value));
    public static void Merge(JsonObject into, JsonNode? checks, string prefix = "")
    {
        foreach (var p in (JsonObject)checks!)
            into[prefix + p.Key] = Node(p.Value);
    }

    public static string Self([CallerFilePath] string file = "") => file;
    public static void NewDirectory(string path)
    {
        Require(!Directory.Exists(path) && !File.Exists(path), $"Output directory must be new: {path}");
        Directory.CreateDirectory(path);
    }

    public static int Finish(string output, JsonObject report, JsonObject checks)
    {
        report["checks"] = Node(checks);
        report["passed"] = Passed(checks);
        Write(Path.Combine(output, "report.json"), report);
        Console.WriteLine(Path.Combine(output, "report.json"));
        return Passed(checks) ? 0 : 1;
    }

    public static JsonObject ToolSources(string entry)
    {
        var paths = new HashSet<string>(StringComparer.OrdinalIgnoreCase);
        void Visit(string path)
        {
            path = Path.GetFullPath(path);
            if (!paths.Add(path))
                return;
            foreach (string line in File.ReadLines(path))
                if (line.StartsWith("#:include ", StringComparison.Ordinal))
                    Visit(Path.Combine(Path.GetDirectoryName(path)!, line[10..].Trim()));
        }

        Visit(entry);
        string root = Path.GetDirectoryName(Path.GetFullPath(entry))!;
        return Obj(paths.Order(StringComparer.Ordinal).SelectMany(path => new object? [] { Path.GetRelativePath(root, path).Replace('\\', '/'), HashFile(path) }).ToArray());
    }

    public static void Fingerprints(JsonObject report, params (string Key, string Path)[] files)
    {
        foreach (var(key, path)in files)
        {
            report[key] = HashFile(path);
            if (key == "verifier_sha256")
                report["verifier_sources"] = ToolSources(path);
        }
    }

    public static byte[] Crop(byte[] raw, int stride, int x, int y, int width, int height)
    {
        var bytes = new byte[checked(width * height * 4)];
        for (int row = 0; row < height; row++)
            Buffer.BlockCopy(raw, (y + row) * stride + x * 4, bytes, row * width * 4, width * 4);
        return bytes;
    }

    public static double[] Rgb(byte[] pixels) => new[]
    {
        2,
        1,
        0
    }.Select(c => Enumerable.Range(0, pixels.Length / 4).Average(i => (double)pixels[i * 4 + c])).ToArray();
    public static byte[] Frame(string folder, JsonNode receipt, int width, int height, bool tactical = false)
    {
        var info = Get(receipt, tactical ? "frame" : "surface");
        var raw = File.ReadAllBytes(Path.Combine(folder, "frame.bgra"));
        int stride = Get(info, "row_stride")is null ? width * 4 : I(info, "row_stride");
        Require(I(info, "width") == width && I(info, "height") == height && stride >= width * 4 && raw.Length == stride * height && (tactical || stride == width * 4), "Unexpected GPU frame extent");
        if (Get(info, "pixel_layout")is not null)
            Require(S(info, "pixel_layout") == "BGRA8", "Unexpected GPU pixel layout");
        Require(Hash(raw) == S(receipt, "frame.sha256"), "GPU frame hash mismatch");
        Png(Path.Combine(folder, "preview.png"), raw, width, height, stride);
        return stride == width * 4 ? raw : Crop(raw, stride, 0, 0, width, height);
    }

    public static void Png(string path, byte[] raw, int width, int height, int stride)
    {
        using var file = File.Create(path);
        file.Write(new byte[] { 137, 80, 78, 71, 13, 10, 26, 10 });
        void Chunk(string kind, byte[] data)
        {
            var type = Encoding.ASCII.GetBytes(kind);
            Span<byte> num = stackalloc byte[4];
            System.Buffers.Binary.BinaryPrimitives.WriteInt32BigEndian(num, data.Length);
            file.Write(num);
            file.Write(type);
            file.Write(data);
            uint crc = 0xffffffff;
            foreach (byte b in type.Concat(data))
            {
                crc ^= b;
                for (int i = 0; i < 8; i++)
                    crc = (crc >> 1) ^ ((crc & 1) != 0 ? 0xedb88320u : 0);
            }

            System.Buffers.Binary.BinaryPrimitives.WriteUInt32BigEndian(num, ~crc);
            file.Write(num);
        }

        var header = new byte[13];
        System.Buffers.Binary.BinaryPrimitives.WriteInt32BigEndian(header.AsSpan(), width);
        System.Buffers.Binary.BinaryPrimitives.WriteInt32BigEndian(header.AsSpan(4), height);
        header[8] = 8;
        header[9] = 6;
        Chunk("IHDR", header);
        var scan = new byte[checked((width * 4 + 1) * height)];
        for (int y = 0; y < height; y++)
            for (int x = 0; x < width; x++)
            {
                int source = y * stride + x * 4, target = y * (width * 4 + 1) + 1 + x * 4;
                scan[target] = raw[source + 2];
                scan[target + 1] = raw[source + 1];
                scan[target + 2] = raw[source];
                scan[target + 3] = raw[source + 3];
            }

        using var buffer = new MemoryStream();
        using (var zip = new System.IO.Compression.ZLibStream(buffer, System.IO.Compression.CompressionLevel.Optimal, true))
            zip.Write(scan);
        Chunk("IDAT", buffer.ToArray());
        Chunk("IEND", Array.Empty<byte>());
    }

    public static Process Start(string exe, IEnumerable<string> args, string? cwd = null, IDictionary<string, string>? environment = null)
    {
        var info = new ProcessStartInfo(exe)
        {
            UseShellExecute = false,
            CreateNoWindow = true,
            RedirectStandardInput = true,
            RedirectStandardOutput = true,
            RedirectStandardError = true,
            WorkingDirectory = cwd ?? Environment.CurrentDirectory
        };
        foreach (var a in args)
            info.ArgumentList.Add(a);
        if (environment != null)
            foreach (var p in environment)
                info.Environment[p.Key] = p.Value;
        return Process.Start(info) ?? throw new IOException($"Could not start {exe}");
    }

    public sealed record Result(int Code, byte[] Out, byte[] Err);
    public static Result Run(string exe, IEnumerable<string> args, string? cwd = null, double timeout = 130, string? log = null)
    {
        Require(double.IsFinite(timeout) && timeout > 0 && timeout <= int.MaxValue / 1000.0, "Timeout must be finite, positive and within Int32 milliseconds");
        using var p = Start(exe, args, cwd);
        using var output = new ProcessOutput(p);
        bool timedOut = !p.WaitForExit(checked((int)(timeout * 1000)));
        try
        {
            if (timedOut)
            {
                p.Kill(true);
                Require(p.WaitForExit(10000), $"Could not stop timed-out client: {exe}");
            }
        }
        finally
        {
            output.Complete(log);
        }

        if (timedOut)
            throw new TimeoutException($"Client timeout after {timeout}s: {exe}");
        return new(p.ExitCode, output.Out, output.Err);
    }

    public static string Capture(string client, string source, string output, string name, string checkpoint)
    {
        var folder = Path.Combine(output, name);
        var r = Run(client, new[] { "--shell-capture", checkpoint, "--width", "800", "--height", "600", "--cursor-x", "400", "--cursor-y", "300", "--shell-capture-timeout-seconds", "120", "--output", folder }, source, 130, Path.Combine(output, name + ".log"));
        Console.WriteLine($"{name}: exit {r.Code}");
        Require(r.Code == 0, $"{name}: client exit {r.Code}");
        return folder;
    }

    public static JsonNode Marker(JsonNode opening, string text) => A(opening, "observations").First(row => A(row, "messages").Any(m => S(m, "text") == text));
    public static bool Keyboard(JsonNode opening) => B(opening, "unlocked_arrow_probe.press_admitted") && B(opening, "unlocked_arrow_probe.release_cleared");
    public static bool Mouse(JsonNode opening) => B(opening, "unlocked_mouse_probe.capture_released") && B(opening, "unlocked_mouse_probe.released_buttons_admit_right_pan");
    public static bool Unlocked(JsonNode opening) => B(opening, "saw_lock") && B(opening, "saw_unlock") && !B(opening, "current.input_locked") && N(opening, "current.cursor_depth") == 0;
    public static bool WallClock(JsonNode opening) => S(opening, "clock_domain") == "ordinary wall-clock frame pacing and audio service" && !A(opening, "exact_steps").Any();
    public static void CopyTree(string source, string target)
    {
        NewDirectory(target);
        foreach (var f in Directory.GetFiles(source))
            File.Copy(f, Path.Combine(target, Path.GetFileName(f)));
        foreach (var d in Directory.GetDirectories(source))
            CopyTree(d, Path.Combine(target, Path.GetFileName(d)));
    }

    [DllImport("kernel32.dll", CharSet = CharSet.Unicode, SetLastError = true)]
    static extern bool CreateHardLink(string target, string source, IntPtr unused);
    public static void Prepare(string game, string output, bool lan = false)
    {
        var install = Path.Combine(output, "install");
        var settings = Path.Combine(output, "settings");
        NewDirectory(install);
        NewDirectory(settings);
        var extensions = lan ? new[]
        {
            ".ini",
            ".csf",
            ".map",
            ".mmx",
            ".mpr",
            ".pkt",
            ".pal"
        }

        : new[]
        {
            ".ini",
            ".csf",
            ".pal",
            ".fnt"
        };
        foreach (var f in Directory.GetFiles(game))
        {
            var dest = Path.Combine(install, Path.GetFileName(f));
            var ext = Path.GetExtension(f).ToLowerInvariant();
            if (ext == ".mix")
            {
                if (!CreateHardLink(dest, f, IntPtr.Zero))
                    throw new System.ComponentModel.Win32Exception(Marshal.GetLastWin32Error());
            }
            else if (extensions.Contains(ext))
                File.Copy(f, dest);
        }

        File.WriteAllText(Path.Combine(output, "config.toml"), "[paths]\nra2_dir = " + JsonSerializer.Serialize(install) + "\nsettings_dir = " + JsonSerializer.Serialize(settings) + "\n", new UTF8Encoding(false));
        File.WriteAllText(Path.Combine(settings, "VERA.INI"), "[Intro]\nPlay=no\n[VERA]\nSkipStartupLogo=yes\nFullScreen=no\nLockCursor=no\n", new UTF8Encoding(false));
    }

    public static int Guard(Func<int> body)
    {
        try
        {
            return body();
        }
        catch (Exception e)
        {
            Console.Error.WriteLine($"{e.GetType().Name}: {e.Message}");
            return 1;
        }
    }
}

sealed class Cli
{
    readonly Dictionary<string, string?> values = new(StringComparer.Ordinal);
    public bool Help { get; }

    public Cli(string[] args, string description, string required, string optional = "", string flags = "")
    {
        var req = required.Split(' ', StringSplitOptions.RemoveEmptyEntries);
        var opt = optional.Split(' ', StringSplitOptions.RemoveEmptyEntries);
        var flag = flags.Split(' ', StringSplitOptions.RemoveEmptyEntries);
        if (args.Contains("--help") || args.Contains("-h"))
        {
            Console.WriteLine(description + "\nOptions: " + string.Join(" ", req.Select(x => "--" + x + " <value>")) + " " + string.Join(" ", opt.Select(x => "[--" + x + " <value>]")) + " " + string.Join(" ", flag.Select(x => "[--" + x + "]")));
            Help = true;
            return;
        }

        for (int i = 0; i < args.Length; i++)
        {
            var arg = args[i];
            V.Require(arg.StartsWith("--"), $"Unexpected argument: {arg}");
            var bits = arg[2..].Split('=', 2);
            string k = bits[0];
            V.Require(req.Contains(k) || opt.Contains(k) || flag.Contains(k), $"Unknown option: --{k}");
            if (flag.Contains(k))
            {
                V.Require(bits.Length == 1, $"--{k} takes no value");
                values[k] = null;
            }
            else
            {
                var value = bits.Length == 2 ? bits[1] : ++i < args.Length ? args[i] : throw new ArgumentException($"Missing value for --{k}");
                V.Require(!value.StartsWith("--", StringComparison.Ordinal) && value != "-h", $"Missing value for --{k}");
                values[k] = value;
            }
        }

        foreach (var k in req)
            V.Require(values.ContainsKey(k), $"Missing --{k}");
    }

    public bool Has(string name) => values.ContainsKey(name);
    public string Text(string name, string? fallback = null) => values.TryGetValue(name, out var value) && value != null ? value : fallback ?? throw new ArgumentException($"Missing --{name}");
    public string Path(string name, string? fallback = null) => System.IO.Path.GetFullPath(Text(name, fallback));
    public double Number(string name, double fallback) => double.Parse(Text(name, fallback.ToString(CultureInfo.InvariantCulture)), CultureInfo.InvariantCulture);
    public int Integer(string name, int fallback) => int.Parse(Text(name, fallback.ToString(CultureInfo.InvariantCulture)), CultureInfo.InvariantCulture);
}

// Drain both pipes concurrently, and bound EOF waits if a descendant inherited a pipe.
// Capture lifetime is independent of the direct child's HasExited state.
sealed class ProcessOutput : IDisposable
{
    readonly Process process;
    readonly MemoryStream stdout = new(), stderr = new();
    readonly CancellationTokenSource cancel = new();
    readonly Task copy;
    bool completed;
    public byte[] Out => stdout.ToArray();
    public byte[] Err => stderr.ToArray();

    public ProcessOutput(Process process)
    {
        this.process = process;
        copy = Task.WhenAll(process.StandardOutput.BaseStream.CopyToAsync(stdout, cancel.Token), process.StandardError.BaseStream.CopyToAsync(stderr, cancel.Token));
    }

    public void Complete(string? log, int timeoutMilliseconds = 10000)
    {
        if (completed)
            return;
        try
        {
            if (!copy.Wait(timeoutMilliseconds))
            {
                cancel.Cancel();
                process.StandardOutput.Dispose();
                process.StandardError.Dispose();
                try
                {
                    copy.Wait(1000);
                }
                catch (AggregateException)
                {
                }

                throw new TimeoutException("Timed out waiting for child output pipes to close");
            }
        }
        finally
        {
            completed = true;
            if (log != null)
                File.WriteAllBytes(log, Out.Concat(Err).ToArray());
        }
    }

    public void Dispose()
    {
        cancel.Cancel();
        if (copy.IsCompleted)
        {
            stdout.Dispose();
            stderr.Dispose();
        }
        else
        {
            _ = copy.ContinueWith(task =>
            {
                _ = task.Exception;
                stdout.Dispose();
                stderr.Dispose();
            }, TaskScheduler.Default);
        }

        cancel.Dispose();
    }
}
