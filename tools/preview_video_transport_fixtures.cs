#!/usr/bin/env dotnet
#:property TargetFramework=net10.0
#:property PublishAot=false
using System.Buffers.Binary;
using System.Diagnostics;
using System.Globalization;
using System.Reflection;
using System.Runtime.CompilerServices;
using System.Security.Cryptography;
using System.Text;
using System.Text.Encodings.Web;
using System.Text.Json;
using System.Text.RegularExpressions;
using Record = System.Collections.Generic.Dictionary<string, object?>;

// Build bounded, independently verified A/B video-transport fixtures.
// Consumers must wait for manifest.json: ready == true. No game files are modified.
// Usage: dotnet run tools/preview_video_transport_fixtures.cs -- <new-output> [--ffmpeg PATH]
// --self-test uses only the BCL and an owned copy of this program; no ffmpeg, Cargo or GUI.
return TransportFixtures.Run(args);

static class TransportFixtures
{
    const int Width = 160, Height = 80, Fps = 15, Frames = 600;
    const int Cell = 10, Cols = 16, Rows = 8, Rate = 48000, Channels = 1;
    const int FrameBytes = Width * Height * 3;
    const string Name = "seek-switch.webm";
    static readonly int[] Selected = [0, 60, 300, 599];
    static readonly Dictionary<string, int[]> SourceColors = new()
    {
        ["A"] = [40, 170, 220], ["B"] = [220, 80, 40]
    };
    static readonly Dictionary<string, int> Frequencies = new() { ["A"] = 440, ["B"] = 660 };
    static readonly int[] Zero = [24, 40, 56], One = [224, 208, 192];
    static readonly JsonSerializerOptions JsonOptions = new()
    {
        WriteIndented = true, Encoder = JavaScriptEncoder.UnsafeRelaxedJsonEscaping
    };
    static readonly Encoding Utf8 = new UTF8Encoding(false);
    static string SourceFile([CallerFilePath] string path = "") => path;
    static string Number(int value) => value.ToString(CultureInfo.InvariantCulture);
    static string Timestamp() => DateTimeOffset.UtcNow.ToString("yyyy-MM-dd'T'HH:mm:ss.ffffffzzz", CultureInfo.InvariantCulture);
    static bool Passed(Record record) => record["passed"] is true;
    static Record Child(Record record, string key) => (Record)record[key]!;
    static string Relative(string root, string path) => Path.GetRelativePath(root, path);

    static int[] ExpectedColor(string source, int frame, int row, int col)
    {
        if (!SourceColors.ContainsKey(source) || frame < 0 || frame >= Frames)
            throw new ArgumentException("Invalid source or frame");
        if (row < 0 || row >= Rows || col < 0 || col >= Cols)
            throw new ArgumentException("Invalid oracle cell");
        if (row == 0) return SourceColors[source];
        int bitIndex = ((row - 1) * Cols + col) % 10;
        return (frame / (1 << bitIndex)) % 2 != 0 ? One : Zero;
    }

    static byte[] RenderFrame(string source, int frame)
    {
        // Construct pixels separately from the sampled decode oracle.
        if (!SourceColors.ContainsKey(source) || frame < 0 || frame >= Frames)
            throw new ArgumentException("Invalid source or frame");
        var data = new byte[FrameBytes];
        for (int row = 0; row < Rows; row++)
        for (int col = 0; col < Cols; col++)
        {
            var color = row == 0 ? SourceColors[source]
                : ((frame >> (((row - 1) * Cols + col) % 10)) & 1) != 0 ? One : Zero;
            for (int y = row * Cell; y < (row + 1) * Cell; y++)
            for (int x = col * Cell; x < (col + 1) * Cell; x++)
            for (int channel = 0; channel < 3; channel++)
                data[(y * Width + x) * 3 + channel] = (byte)color[channel];
        }
        return data;
    }

    static Record VerifyRgb(byte[] data, string source, int limit)
    {
        int expectedBytes = Selected.Length * FrameBytes;
        if (data.Length != expectedBytes)
            throw new ArgumentException($"Decoded RGB size {data.Length} != {expectedBytes}");
        var results = new List<Record>();
        for (int index = 0; index < Selected.Length; index++)
        {
            int frame = Selected[index], maximum = -1;
            Record? worst = null;
            for (int row = 0; row < Rows; row++)
            for (int col = 0; col < Cols; col++)
            {
                int offset = index * FrameBytes + ((row * Cell + 5) * Width + col * Cell + 5) * 3;
                int[] actual = [data[offset], data[offset + 1], data[offset + 2]];
                int[] expected = ExpectedColor(source, frame, row, col);
                int error = Enumerable.Range(0, 3).Max(c => Math.Abs(actual[c] - expected[c]));
                if (error > maximum)
                {
                    maximum = error;
                    worst = new() { ["row"] = row, ["col"] = col, ["actual"] = actual, ["expected"] = expected };
                }
            }
            results.Add(new() { ["frame"] = frame, ["samples"] = Rows * Cols,
                ["max_channel_error"] = maximum, ["worst_sample"] = worst, ["passed"] = maximum <= limit });
        }
        return new() { ["passed"] = results.All(Passed),
            ["max_channel_error"] = results.Max(r => (int)r["max_channel_error"]!),
            ["channel_error_limit"] = limit, ["frames"] = results };
    }

    static string Sha256(string path)
    {
        using var stream = File.OpenRead(path);
        return Convert.ToHexString(SHA256.HashData(stream)).ToLowerInvariant();
    }

    static void SaveManifest(string root, Record manifest)
    {
        // Both paths are inside the output directory exclusively acquired by this run.
        string pending = Path.Combine(root, "manifest.json.tmp");
        File.WriteAllText(pending, JsonSerializer.Serialize(manifest, JsonOptions) + "\n", Utf8);
        File.Move(pending, Path.Combine(root, "manifest.json"), overwrite: true);
    }

    static void CreateOutputExclusively(string output)
    {
        if (Directory.Exists(output) || File.Exists(output))
            throw new IOException($"Output already exists: {output}");
        string parent = Path.GetDirectoryName(output) ?? throw new IOException("Output has no parent directory");
        Directory.CreateDirectory(parent);
        // Directory.CreateDirectory allows reuse. Moving an owned empty sibling instead
        // fails if the destination appears concurrently, even when it is empty.
        string staging = Path.Combine(parent, ".ra2-video-transport-" + Guid.NewGuid().ToString("N"));
        Directory.CreateDirectory(staging);
        try { Directory.Move(staging, output); }
        finally { if (Directory.Exists(staging)) Directory.Delete(staging); }
    }

    static async Task RunLoggedAsync(string[] command, string log, List<Record> commands, int timeout)
    {
        var record = new Record { ["argv"] = command, ["log"] = log, ["timeout_seconds"] = timeout };
        commands.Add(record);
        var timer = Stopwatch.StartNew();
        try
        {
            using var output = new FileStream(log, FileMode.CreateNew, FileAccess.Write, FileShare.Read);
            using var process = new Process();
            process.StartInfo = new ProcessStartInfo(command[0])
            {
                UseShellExecute = false, CreateNoWindow = true,
                RedirectStandardInput = true, RedirectStandardOutput = true, RedirectStandardError = true
            };
            foreach (string argument in command.Skip(1)) process.StartInfo.ArgumentList.Add(argument);
            process.Start();
            process.StandardInput.Close();
            // Preserve progress output and drain both pipes concurrently.
            using var gate = new SemaphoreSlim(1);
            async Task CopyLog(Stream input)
            {
                byte[] buffer = new byte[8192];
                int count;
                while ((count = await input.ReadAsync(buffer)) != 0)
                {
                    await gate.WaitAsync();
                    try { await output.WriteAsync(buffer.AsMemory(0, count)); }
                    finally { gate.Release(); }
                }
            }
            Task stdout = CopyLog(process.StandardOutput.BaseStream);
            Task stderr = CopyLog(process.StandardError.BaseStream);
            using var deadline = new CancellationTokenSource(TimeSpan.FromSeconds(timeout));
            try { await process.WaitForExitAsync(deadline.Token); }
            catch (OperationCanceledException) when (deadline.IsCancellationRequested)
            {
                record["timed_out"] = true;
                // Only this owned command tree is terminated; never inspect unrelated processes.
                try { process.Kill(entireProcessTree: true); }
                catch (InvalidOperationException) when (process.HasExited) { }
                await process.WaitForExitAsync();
                await Task.WhenAll(stdout, stderr);
                throw new InvalidOperationException($"Command exceeded {timeout}s; see {log}");
            }
            await Task.WhenAll(stdout, stderr);
            record["returncode"] = process.ExitCode;
            if (process.ExitCode != 0)
                throw new InvalidOperationException($"Command exited {process.ExitCode}; see {log}");
        }
        finally { record["elapsed_seconds"] = timer.Elapsed.TotalSeconds; }
    }

    static void RunLogged(string[] command, string log, List<Record> commands, int timeout) =>
        RunLoggedAsync(command, log, commands, timeout).GetAwaiter().GetResult();

    static string[] EncodeCommand(string ffmpeg, string raw, string video, string source) =>
        [ffmpeg, "-hide_banner", "-nostdin", "-n", "-filter_threads", "1",
         "-f", "rawvideo", "-pixel_format", "rgb24", "-video_size", $"{Width}x{Height}",
         "-framerate", Number(Fps), "-i", raw, "-f", "lavfi", "-i",
         $"sine=frequency={Number(Frequencies[source])}:sample_rate={Rate}:duration={Frames / Fps}",
         "-map", "0:v:0", "-map", "1:a:0", "-c:v", "libaom-av1", "-threads", "2",
         "-cpu-used", "8", "-crf", "15", "-b:v", "0", "-pix_fmt", "yuv420p",
         "-g", "60", "-c:a", "libopus", "-ar", Number(Rate), "-ac", Number(Channels),
         "-b:a", "64k", "-frames:v", Number(Frames), "-t", Number(Frames / Fps), video];

    static Record CheckVideoLog(string log)
    {
        string text = File.ReadAllText(log, Utf8);
        var matches = Regex.Matches(text, @"Parsed_showinfo[^\n]*?\bn:\s*(\d+)[^\n]*?\bs:(\d+)x(\d+)[^\n]*?\biskey:(\d+)");
        int Parse(Match m, int group) => int.Parse(m.Groups[group].Value, CultureInfo.InvariantCulture);
        int[] indices = matches.Select(m => Parse(m, 1)).ToArray();
        var dimensions = matches.Select(m => (W: Parse(m, 2), H: Parse(m, 3)))
            .Distinct().OrderBy(d => d.W).ThenBy(d => d.H).ToArray();
        int[] keys = matches.Where(m => m.Groups[4].Value == "1").Select(m => Parse(m, 1)).ToArray();
        bool fps = Regex.IsMatch(text, @"config in[^\n]*frame_rate:\s*15/1\b");
        bool av1 = Regex.IsMatch(text, @"Video:\s*av1\b");
        bool yuv = Regex.IsMatch(text, @"Video:\s*av1[^\n]*\byuv420p\b");
        return new() { ["decoded_frames"] = indices.Length,
            ["dimensions"] = dimensions.Select(d => new[] { d.W, d.H }).ToArray(),
            ["keyframes"] = keys, ["non_keyframes"] = indices.Length - keys.Length,
            ["fps_15_1_observed"] = fps, ["av1_observed"] = av1, ["yuv420p_observed"] = yuv,
            ["passed"] = indices.SequenceEqual(Enumerable.Range(0, Frames)) &&
                dimensions.SequenceEqual(new[] { (W: Width, H: Height) }) &&
                keys.Length > 0 && keys.Length < Frames && fps && yuv };
    }

    static Record CheckAudio(string path, string log, string source)
    {
        long size = new FileInfo(path).Length;
        int expectedSamples = Frames * Rate / Fps;
        if (size % 4 != 0 || size > (expectedSamples + Rate) * 4L)
            throw new ArgumentException($"Unexpected decoded audio byte count: {size}");
        byte[] window = new byte[Rate * 4];
        using (var stream = File.OpenRead(path))
        {
            stream.Seek(Rate * 4, SeekOrigin.Begin);
            try { stream.ReadExactly(window); }
            catch (EndOfStreamException error)
            { throw new ArgumentException("Audio inspection window is missing or non-finite", error); }
        }
        // Read f32le explicitly, independent of the machine byte order.
        double sum = 0;
        float previous = 0;
        int crossings = 0;
        for (int i = 0; i < Rate; i++)
        {
            float sample = BinaryPrimitives.ReadSingleLittleEndian(window.AsSpan(i * 4, 4));
            if (!float.IsFinite(sample))
                throw new ArgumentException("Audio inspection window is missing or non-finite");
            if (i > 0 && previous <= 0 && sample > 0) crossings++;
            sum += (double)sample * sample;
            previous = sample;
        }
        double rms = Math.Sqrt(sum / Rate);
        bool observed = Regex.IsMatch(File.ReadAllText(log, Utf8), @"Audio:\s*opus[^\n]*48000 Hz, mono");
        long sampleCount = size / 4;
        return new() { ["decoded_samples"] = sampleCount, ["expected_samples"] = expectedSamples,
            ["duration_seconds"] = (double)sampleCount / Rate, ["opus_48000_mono_observed"] = observed,
            ["window_seconds"] = new[] { 1, 2 }, ["positive_zero_crossings_hz"] = crossings,
            ["expected_frequency_hz"] = Frequencies[source], ["rms"] = rms,
            ["passed"] = observed && sampleCount == expectedSamples && rms > 0.01 &&
                Math.Abs(crossings - Frequencies[source]) <= 2 };
    }

    static string ResolveOutput(string output)
    {
        if (output == "~") output = Environment.GetFolderPath(Environment.SpecialFolder.UserProfile);
        else if (output.StartsWith("~/", StringComparison.Ordinal) || output.StartsWith("~\\", StringComparison.Ordinal))
            output = Path.Combine(Environment.GetFolderPath(Environment.SpecialFolder.UserProfile), output[2..]);
        return Path.TrimEndingDirectorySeparator(Path.GetFullPath(output));
    }

    static Record Build(string output, string ffmpeg, int limit = 12)
    {
        output = ResolveOutput(output);
        CreateOutputExclusively(output);
        var sources = new Record();
        var commands = new List<Record>();
        var manifest = new Record
        {
            ["schema_version"] = 1, ["ready"] = false, ["passed"] = false, ["status"] = "preparing",
            ["created_utc"] = Timestamp(), ["output_directory"] = output,
            ["script_sha256"] = Sha256(SourceFile()), ["ffmpeg"] = ffmpeg,
            ["video"] = new Record { ["filename"] = Name, ["width"] = Width, ["height"] = Height,
                ["frames"] = Frames, ["fps"] = new Record { ["numerator"] = Fps, ["denominator"] = 1 },
                ["duration_seconds"] = (double)Frames / Fps, ["codec"] = "AV1", ["encoder"] = "libaom-av1",
                ["cpu_used"] = 8, ["crf"] = 15, ["pixel_format"] = "yuv420p", ["gop"] = 60 },
            ["audio"] = new Record { ["codec"] = "Opus", ["sample_rate"] = Rate, ["channels"] = Channels,
                ["source_frequencies_hz"] = Frequencies },
            ["oracle"] = new Record { ["grid"] = new[] { Cols, Rows }, ["cell_pixels"] = new[] { Cell, Cell },
                ["sample_pixel"] = "x=col*10+5, y=row*10+5", ["source_palettes"] = SourceColors,
                ["bit_zero_rgb"] = Zero, ["bit_one_rgb"] = One,
                ["formula"] = "row==0: source palette; otherwise bit_index=((row-1)*16+col)%10; RGB=bit_one if ((frame>>bit_index)&1) else bit_zero",
                ["verified_frames"] = Selected, ["max_channel_error"] = limit },
            ["scope"] = "Prepared synthetic transport fixtures and independent ffmpeg decode checks; not native editor acceptance",
            ["temporary_raw_policy"] = "TemporaryDirectory owns raw encoder inputs; removed on success or failure. Encoded files, decoded verification data and logs remain.",
            ["sources"] = sources, ["commands"] = commands
        };
        SaveManifest(output, manifest);
        try
        {
            RunLogged([ffmpeg, "-version"], Path.Combine(output, "ffmpeg-version.log"), commands, 10);
            foreach (string source in SourceColors.Keys)
            {
                string directory = Path.Combine(output, "source-" + source.ToLowerInvariant());
                Directory.CreateDirectory(directory);
                string video = Path.Combine(directory, Name);
                var record = new Record { ["video"] = Relative(output, video), ["source_rgb"] = SourceColors[source],
                    ["frequency_hz"] = Frequencies[source], ["passed"] = false };
                sources[source] = record;
                SaveManifest(output, manifest);
                using (var temporary = new TemporaryDirectory())
                {
                    string raw = Path.Combine(temporary.Root, "input.rgb");
                    using (var stream = new FileStream(raw, FileMode.CreateNew, FileAccess.Write))
                        for (int frame = 0; frame < Frames; frame++) stream.Write(RenderFrame(source, frame));
                    RunLogged(EncodeCommand(ffmpeg, raw, video, source), Path.Combine(directory, "encode.log"), commands, 180);
                }
                record["bytes"] = new FileInfo(video).Length;
                record["sha256"] = Sha256(video);
                string selected = Path.Combine(directory, "verified-frames.rgb");
                string selection = string.Join("+", Selected.Select(frame => $"eq(n,{Number(frame)})"));
                string videoLog = Path.Combine(directory, "decode-video.log");
                RunLogged([ffmpeg, "-hide_banner", "-nostdin", "-n", "-threads", "2", "-i", video,
                    "-map", "0:v:0", "-an", "-filter_threads", "1", "-vf", $"showinfo,select='{selection}'",
                    "-fps_mode", "passthrough", "-pix_fmt", "rgb24", "-f", "rawvideo", selected], videoLog, commands, 60);
                record["video_check"] = CheckVideoLog(videoLog);
                long size = new FileInfo(selected).Length;
                if (size != Selected.Length * FrameBytes)
                    throw new ArgumentException($"Unexpected extracted video size: {size}");
                record["pixel_check"] = VerifyRgb(File.ReadAllBytes(selected), source, limit);
                string audio = Path.Combine(directory, "verified-audio.f32le");
                string audioLog = Path.Combine(directory, "decode-audio.log");
                RunLogged([ffmpeg, "-hide_banner", "-nostdin", "-n", "-threads", "2", "-i", video,
                    "-map", "0:a:0", "-vn", "-c:a", "pcm_f32le", "-f", "f32le", audio], audioLog, commands, 60);
                record["audio_check"] = CheckAudio(audio, audioLog, source);
                record["passed"] = new[] { "video_check", "pixel_check", "audio_check" }.All(key => Passed(Child(record, key)));
                SaveManifest(output, manifest);
            }
            if (!sources.Values.Cast<Record>().All(Passed))
                throw new InvalidOperationException("Independent fixture verification failed; inspect manifest.json and source logs");
            manifest["ready"] = true;
            manifest["passed"] = true;
            manifest["status"] = "ready";
        }
        catch (Exception error)
        {
            manifest["ready"] = false;
            manifest["passed"] = false;
            manifest["status"] = "failed";
            manifest["error"] = $"{error.GetType().Name}: {error.Message}";
            throw;
        }
        finally
        {
            manifest["finished_utc"] = Timestamp();
            manifest["artifacts"] = Directory.EnumerateFiles(output, "*", SearchOption.AllDirectories)
                .Where(path => Path.GetFileName(path) is not ("manifest.json" or "manifest.json.tmp"))
                .OrderBy(path => path, StringComparer.Ordinal)
                .Select(path => new Record { ["path"] = Relative(output, path), ["bytes"] = new FileInfo(path).Length,
                    ["sha256"] = Sha256(path) }).ToArray();
            SaveManifest(output, manifest);
        }
        return manifest;
    }

    sealed class TemporaryDirectory : IDisposable
    {
        public string Root { get; } = Directory.CreateTempSubdirectory("ra2-video-transport-").FullName;
        public void Dispose() => Directory.Delete(Root, recursive: true);
    }

    static void Assert(bool condition, string message = "Assertion failed")
    {
        if (!condition) throw new InvalidOperationException(message);
    }
    static void AssertThrows<T>(Action action) where T : Exception
    {
        try { action(); }
        catch (T) { return; }
        throw new InvalidOperationException($"Expected {typeof(T).Name}");
    }
    static byte[] SelectedRgb(string source) => Selected.SelectMany(frame => RenderFrame(source, frame)).ToArray();
    static string[] SelfCommand(string argument)
    {
        string process = Environment.ProcessPath ?? throw new InvalidOperationException("Cannot locate self-test process");
        return string.Equals(Path.GetFileNameWithoutExtension(process), "dotnet", StringComparison.OrdinalIgnoreCase)
            ? [process, Assembly.GetExecutingAssembly().Location, argument] : [process, argument];
    }

    static int SelfTest()
    {
        (string Name, Action Run)[] tests =
        [
            ("test_oracle_known_values", () =>
            {
                Assert(ExpectedColor("A", 599, 0, 15).SequenceEqual(new[] { 40, 170, 220 }));
                Assert(ExpectedColor("B", 0, 0, 0).SequenceEqual(new[] { 220, 80, 40 }));
                for (int bit = 0; bit < 10; bit++)
                    Assert(ExpectedColor("A", 60, 1, bit).SequenceEqual(bit is 2 or 3 or 4 or 5 ? One : Zero));
                Assert(ExpectedColor("B", 300, 2, 0).SequenceEqual(Zero));
                Assert(ExpectedColor("B", 599, 1, 9).SequenceEqual(One));
                AssertThrows<ArgumentException>(() => ExpectedColor("C", 0, 0, 0));
                AssertThrows<ArgumentException>(() => ExpectedColor("A", Frames, 0, 0));
                AssertThrows<ArgumentException>(() => ExpectedColor("A", 0, Rows, 0));
            }),
            ("test_raw_size_and_centers", () =>
            {
                byte[] data = SelectedRgb("A");
                Assert(Passed(VerifyRgb(data, "A", 0)));
                Assert(data.Length == 4 * FrameBytes);
                Assert(Passed(VerifyRgb(SelectedRgb("B"), "B", 0)));
                // Exercise both independent log parsers with synthetic data, never ffmpeg.
                using var temporary = new TemporaryDirectory();
                string log = Path.Combine(temporary.Root, "decode.log");
                string header = "Video: av1, yuv420p\nconfig in time_base: 1/1000, frame_rate: 15/1\n";
                string frames = string.Concat(Enumerable.Range(0, Frames).Select(n =>
                    $"[Parsed_showinfo_0] n: {n} s:160x80 iskey:{(n % 60 == 0 ? 1 : 0)}\n"));
                File.WriteAllText(log, header + frames, Utf8);
                Assert(Passed(CheckVideoLog(log)));
                File.WriteAllText(log, header + frames + "[Parsed_showinfo_0] n: 600 s:160x80 iskey:0\n", Utf8);
                Assert(!Passed(CheckVideoLog(log)));
                string audio = Path.Combine(temporary.Root, "audio.f32le");
                using (var stream = new FileStream(audio, FileMode.CreateNew, FileAccess.Write))
                {
                    stream.SetLength(Frames * Rate / Fps * 4L);
                    stream.Position = Rate * 4;
                    byte[] sample = new byte[4];
                    for (int i = 0; i < Rate; i++)
                    {
                        BinaryPrimitives.WriteSingleLittleEndian(sample, (float)(0.1 * Math.Sin(2 * Math.PI * 440 * i / Rate)));
                        stream.Write(sample);
                    }
                }
                File.WriteAllText(log, "Audio: opus, 48000 Hz, mono\n", Utf8);
                Assert(Passed(CheckAudio(audio, log, "A")));
                Assert(!Passed(CheckAudio(audio, log, "B")));
            }),
            ("test_wrong_source_and_wrong_frame_fail", () =>
            {
                Assert(!Passed(VerifyRgb(SelectedRgb("A"), "B", 12)));
                Assert(!Passed(VerifyRgb(Enumerable.Range(0, 4).SelectMany(_ => RenderFrame("A", 0)).ToArray(), "A", 12)));
            }),
            ("test_error_boundary_and_truncation", () =>
            {
                byte[] data = SelectedRgb("A");
                data[(5 * Width + 5) * 3] += 12;
                Assert(Passed(VerifyRgb(data, "A", 12)));
                data[(5 * Width + 5) * 3]++;
                Assert(!Passed(VerifyRgb(data, "A", 12)));
                AssertThrows<ArgumentException>(() => VerifyRgb(data[..^1], "A", 12));
            }),
            ("test_existing_directory_untouched", () =>
            {
                using var temporary = new TemporaryDirectory();
                string sentinel = Path.Combine(temporary.Root, "manifest.json");
                File.WriteAllText(sentinel, "keep", Utf8);
                AssertThrows<IOException>(() => Build(temporary.Root, "not-invoked"));
                Assert(File.ReadAllText(sentinel, Utf8) == "keep");
                Assert(Directory.GetFileSystemEntries(temporary.Root).SequenceEqual(new[] { sentinel }));
                string empty = Path.Combine(temporary.Root, "empty");
                Directory.CreateDirectory(empty);
                AssertThrows<IOException>(() => Build(empty, "not-invoked"));
                Assert(!Directory.EnumerateFileSystemEntries(empty).Any());
                string fresh = Path.Combine(temporary.Root, "fresh");
                CreateOutputExclusively(fresh);
                Assert(Directory.Exists(fresh));
                AssertThrows<IOException>(() => CreateOutputExclusively(fresh));
                var state = new Record { ["ready"] = false, ["passed"] = false, ["status"] = "preparing" };
                SaveManifest(fresh, state);
                state["status"] = "failed";
                SaveManifest(fresh, state);
                using var json = JsonDocument.Parse(File.ReadAllText(Path.Combine(fresh, "manifest.json"), Utf8));
                Assert(json.RootElement.GetProperty("status").GetString() == "failed");
                Assert(!File.Exists(Path.Combine(fresh, "manifest.json.tmp")));
            }),
            ("test_encoder_configuration", () =>
            {
                string[] command = EncodeCommand("ffmpeg", "raw", Name, "B");
                foreach (var (option, value) in new[] { ("-g", "60"), ("-cpu-used", "8"), ("-crf", "15"),
                    ("-pix_fmt", "yuv420p"), ("-c:v", "libaom-av1"), ("-c:a", "libopus") })
                    Assert(command[Array.IndexOf(command, option) + 1] == value);
                Assert(command.Contains("-n"));
                Assert(string.Join(" ", command).Contains("frequency=660", StringComparison.Ordinal));
            }),
            ("test_failed_command_keeps_log", () =>
            {
                using var temporary = new TemporaryDirectory();
                string log = Path.Combine(temporary.Root, "failed.log");
                var commands = new List<Record>();
                AssertThrows<InvalidOperationException>(() => RunLogged(SelfCommand("--self-test-failing-command"), log, commands, 10));
                Assert(File.ReadAllText(log, Utf8).Contains("failure evidence", StringComparison.Ordinal));
                Assert(File.ReadAllText(log, Utf8).Contains("stderr evidence", StringComparison.Ordinal));
                Assert((int)commands[0]["returncode"]! == 7);
                Assert(commands[0].ContainsKey("elapsed_seconds"));
                string timeoutLog = Path.Combine(temporary.Root, "timeout.log");
                AssertThrows<InvalidOperationException>(() => RunLogged(SelfCommand("--self-test-waiting-command"), timeoutLog, commands, 1));
                Assert(commands[1]["timed_out"] is true);
                Assert(File.Exists(timeoutLog));
            })
        ];
        int failed = 0;
        var timer = Stopwatch.StartNew();
        foreach (var test in tests)
        {
            try { test.Run(); Console.Error.WriteLine($"{test.Name} ... ok"); }
            catch (Exception error) { failed++; Console.Error.WriteLine($"{test.Name} ... FAIL\n{error}"); }
        }
        Console.Error.WriteLine($"Ran {tests.Length} tests in {timer.Elapsed.TotalSeconds:F3}s\n" +
            (failed == 0 ? "OK" : $"FAILED (failures={failed})"));
        return failed == 0 ? 0 : 1;
    }

    static string? FindExecutable(string name)
    {
        bool qualified = Path.IsPathRooted(name) || name.Contains(Path.DirectorySeparatorChar) || name.Contains(Path.AltDirectorySeparatorChar);
        IEnumerable<string> directories = qualified ? new[] { "" }
            : new[] { Environment.CurrentDirectory }.Concat((Environment.GetEnvironmentVariable("PATH") ?? "").Split(Path.PathSeparator));
        string[] extensions = OperatingSystem.IsWindows()
            ? (Environment.GetEnvironmentVariable("PATHEXT") ?? ".COM;.EXE;.BAT;.CMD").Split(';', StringSplitOptions.RemoveEmptyEntries)
            : [""];
        bool hasExtension = extensions.Any(ext => name.EndsWith(ext, StringComparison.OrdinalIgnoreCase));
        foreach (string directory in directories)
        foreach (string extension in hasExtension ? new[] { "" } : extensions)
        {
            string candidate = Path.GetFullPath(Path.Combine(directory.Trim('"'), name + extension));
            if (File.Exists(candidate)) return candidate;
        }
        return null;
    }

    const string Usage = "Usage: dotnet run tools/preview_video_transport_fixtures.cs -- [output] [--ffmpeg PATH] [--max-error N] [--self-test]";
    static void Help()
    {
        Console.WriteLine(Usage + "\n\nBuild bounded, verified A/B video-transport fixtures; never reuse an output directory.\n" +
            "Consumers must wait for manifest.json: ready == true. No game files are modified.\n\n" +
            "positional arguments:\n  output           New output directory (must not exist)\n\n" +
            "options:\n  -h, --help       Show this help message and exit\n" +
            "  --ffmpeg PATH    ffmpeg executable; defaults to searching PATH\n" +
            "  --max-error N    RGB channel tolerance (0..12; default 12)\n" +
            "  --self-test      Run helper unit tests only (no ffmpeg, Cargo or GUI)");
    }

    public static int Run(string[] args)
    {
        // Private owned-subprocess modes keep the failed-command regression dependency-free.
        if (args is ["--self-test-failing-command"])
        {
            Console.WriteLine("failure evidence");
            Console.Error.WriteLine("stderr evidence");
            return 7;
        }
        if (args is ["--self-test-waiting-command"])
        {
            Thread.Sleep(Timeout.Infinite);
            return 0;
        }
        string? output = null, ffmpegOption = null;
        int limit = 12;
        bool selfTest = false, positionalOnly = false;
        try
        {
            for (int index = 0; index < args.Length; index++)
            {
                string arg = args[index];
                if (!positionalOnly && arg == "--") { positionalOnly = true; continue; }
                if (!positionalOnly && (arg == "-h" || arg == "--help")) { Help(); return 0; }
                if (!positionalOnly && arg.StartsWith("--", StringComparison.Ordinal))
                {
                    int equals = arg.IndexOf('=');
                    string option = equals < 0 ? arg : arg[..equals];
                    string[] candidates = new[] { "--ffmpeg", "--max-error", "--self-test", "--help" }
                        .Where(name => name.StartsWith(option, StringComparison.Ordinal)).ToArray();
                    if (candidates.Length != 1) throw new ArgumentException($"unrecognized or ambiguous argument: {option}");
                    option = candidates[0];
                    if (option is "--self-test" or "--help")
                    {
                        if (equals >= 0) throw new ArgumentException($"{option} does not take a value");
                        if (option == "--help") { Help(); return 0; }
                        selfTest = true;
                        continue;
                    }
                    string value;
                    if (equals >= 0) value = arg[(equals + 1)..];
                    else if (++index < args.Length) value = args[index];
                    else throw new ArgumentException($"{option} expected one argument");
                    if (option == "--ffmpeg") ffmpegOption = value;
                    else if (!int.TryParse(value, NumberStyles.Integer, CultureInfo.InvariantCulture, out limit))
                        throw new ArgumentException($"--max-error invalid int value: '{value}'");
                }
                else
                {
                    if (!positionalOnly && arg.StartsWith('-') && !int.TryParse(arg, out _))
                        throw new ArgumentException($"unrecognized argument: {arg}");
                    if (output != null) throw new ArgumentException($"unrecognized argument: {arg}");
                    output = arg;
                }
            }
            if (selfTest) return SelfTest();
            if (output == null) throw new ArgumentException("output is required unless --self-test is used");
            if (limit < 0 || limit > 12) throw new ArgumentException("--max-error must be between 0 and 12");
            string? ffmpeg = FindExecutable(string.IsNullOrEmpty(ffmpegOption) ? "ffmpeg" : ffmpegOption);
            if (ffmpeg == null) throw new ArgumentException("ffmpeg was not found; supply --ffmpeg PATH");
            Record manifest;
            try { manifest = Build(output, ffmpeg, limit); }
            catch (Exception error) { Console.Error.WriteLine($"FAILED: {error.Message}"); return 1; }
            var summarySources = new Record();
            foreach (var (key, value) in Child(manifest, "sources"))
            {
                var item = (Record)value!;
                summarySources[key] = new Record { ["sha256"] = item["sha256"], ["bytes"] = item["bytes"],
                    ["max_channel_error"] = Child(item, "pixel_check")["max_channel_error"],
                    ["decoded_frames"] = Child(item, "video_check")["decoded_frames"],
                    ["audio_hz"] = Child(item, "audio_check")["positive_zero_crossings_hz"] };
            }
            Console.WriteLine(JsonSerializer.Serialize(new Record { ["ready"] = manifest["ready"],
                ["manifest"] = Path.Combine(ResolveOutput(output), "manifest.json"), ["sources"] = summarySources }, JsonOptions));
            return 0;
        }
        catch (ArgumentException error)
        {
            Console.Error.WriteLine(Usage + "\nerror: " + error.Message);
            return 2;
        }
    }
}
