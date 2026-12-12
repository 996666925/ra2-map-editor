#!/usr/bin/env dotnet
#:property TargetFramework=net10.0
#:property PublishAot=false
#:package Magick.NET-Q8-AnyCPU@15.1.2
using System.Buffers.Binary;
using System.Security.Cryptography;
using System.Text;
using System.Text.Json;
using ImageMagick;
using ImageMagick.Formats;

return PictureFixtures.Run(args);

// Synthetic codec fixtures only. The existing System.Drawing path cannot encode
// WebP. This explicitly pinned dependency is Apache-2.0 (see its package license);
// it has no ImageSharp-style Release license-key requirement. Encoded bytes/hashes
// can differ from Pillow/libwebp; dimensions, pixels and codec semantics are tested.
static class PictureFixtures
{
    const int Width = 16, Height = 12;
    static readonly string[] Names = ["vp8.webp", "vp8-alpha.webp", "vp8l.webp", "anim.webp", "hidden.png"];
    static readonly uint[] Delays = [0, 37, 123];
    static readonly JsonSerializerOptions Pretty = new() { WriteIndented = true };
    sealed record Entry(string name, int bytes, string sha256, int[] size, int frames);

    public static int Run(string[] args)
    {
        try
        {
            if (args is ["--self-test"]) return SelfTest();
            if (args is ["--help"] or ["-h"])
            {
                Console.WriteLine("Usage: dotnet run tools/preview_picture_fixtures.cs -- OUTPUT_DIRECTORY\n       dotnet run tools/preview_picture_fixtures.cs -- --self-test");
                return 0;
            }
            if (args.Length != 1 || string.IsNullOrWhiteSpace(args[0]) || args[0].StartsWith('-'))
                throw new ArgumentException("Expected one output directory; use --help.");
            Console.WriteLine(Generate(args[0]));
            return 0;
        }
        catch (Exception error)
        {
            Console.Error.WriteLine($"FAILED: {error.Message}");
            return 1;
        }
    }

    readonly record struct PixelValue(byte R, byte G, byte B, byte A);
    static PixelValue Pixel(int x, int y, int step) => new(
        (byte)((x * 13 + step * 31) % 256), (byte)((y * 19 + step * 7) % 256),
        (byte)((x * 5 + y * 11 + step * 43) % 256), (byte)((x * 17 + y * 23) % 256));

    static MagickImage Frame(int step, bool opaque = false)
    {
        byte[] bytes = new byte[Width * Height * 4];
        for (int y = 0; y < Height; y++)
            for (int x = 0; x < Width; x++)
            {
                var pixel = Pixel(x, y, step);
                int at = (y * Width + x) * 4;
                bytes[at] = pixel.R; bytes[at + 1] = pixel.G;
                bytes[at + 2] = pixel.B; bytes[at + 3] = opaque ? (byte)255 : pixel.A;
            }
        var image = new MagickImage(bytes, new MagickReadSettings { Width = Width, Height = Height, Format = MagickFormat.Rgba });
        if (opaque) image.Alpha(AlphaAction.Off);
        return image;
    }

    static byte[] Encode(MagickImage image, bool lossless = false)
    {
        image.Format = MagickFormat.WebP;
        image.Quality = 83;
        return image.ToByteArray(new WebPWriteDefines { Lossless = lossless, Method = 6, Exact = true, AlphaQuality = 100 });
    }

    static byte[] Animation()
    {
        // Assemble full-canvas, no-blend frames explicitly so 0/37/123 ms are
        // preserved exactly rather than quantized to an encoder's time base.
        using var body = new MemoryStream();
        void Chunk(string kind, byte[] data)
        {
            body.Write(Encoding.ASCII.GetBytes(kind));
            Span<byte> size = stackalloc byte[4];
            BinaryPrimitives.WriteUInt32LittleEndian(size, (uint)data.Length);
            body.Write(size); body.Write(data);
            if ((data.Length & 1) != 0) body.WriteByte(0);
        }
        static void U24(byte[] data, int at, uint value)
        {
            data[at] = (byte)value; data[at + 1] = (byte)(value >> 8); data[at + 2] = (byte)(value >> 16);
        }
        byte[] extended = new byte[10];
        extended[0] = 0x12; // Alpha + animation.
        U24(extended, 4, Width - 1); U24(extended, 7, Height - 1);
        Chunk("VP8X", extended);
        Chunk("ANIM", new byte[6]); // Transparent background, infinite loop.
        for (int step = 0; step < Delays.Length; step++)
        {
            using var image = Frame(step);
            byte[] header = new byte[16];
            U24(header, 6, Width - 1); U24(header, 9, Height - 1); U24(header, 12, Delays[step]);
            header[15] = 2; // Replace the whole canvas, do not alpha-blend over prior frames.
            using var frame = new MemoryStream();
            frame.Write(header);
            foreach (var chunk in Chunks(Encode(image)).Where(c => c.Kind is "ALPH" or "VP8 "))
            {
                frame.Write(Encoding.ASCII.GetBytes(chunk.Kind));
                byte[] size = new byte[4]; BinaryPrimitives.WriteUInt32LittleEndian(size, (uint)chunk.Data.Length);
                frame.Write(size); frame.Write(chunk.Data);
                if ((chunk.Data.Length & 1) != 0) frame.WriteByte(0);
            }
            Chunk("ANMF", frame.ToArray());
        }
        using var riff = new MemoryStream();
        riff.Write("RIFF"u8);
        byte[] length = new byte[4]; BinaryPrimitives.WriteUInt32LittleEndian(length, (uint)body.Length + 4);
        riff.Write(length); riff.Write("WEBP"u8); body.Position = 0; body.CopyTo(riff);
        return riff.ToArray();
    }
    static string Generate(string output)
    {
        if (string.IsNullOrWhiteSpace(output)) throw new ArgumentException("Output directory is empty.");
        output = Path.TrimEndingDirectorySeparator(Path.GetFullPath(output));
        if (File.Exists(output) || Directory.Exists(output))
            throw new IOException("Output already exists; choose a new directory to preserve evidence.");
        using var rgba = Frame(0);
        using var rgb = Frame(0, opaque: true);
        var files = new Dictionary<string, byte[]>(StringComparer.Ordinal)
        {
            ["vp8.webp"] = Encode(rgb),
            ["vp8-alpha.webp"] = Encode(rgba),
            ["vp8l.webp"] = Encode(rgba, lossless: true),
            ["main.png"] = rgba.ToByteArray(MagickFormat.Png)
        };
        files["anim.webp"] = Animation();
        files["hidden.png"] = files["vp8-alpha.webp"];
        var records = new List<Entry>();
        foreach (string name in Names)
        {
            byte[] data = files[name];
            using var decoded = new MagickImageCollection(data); // Sniff bytes, not the disguised extension.
            records.Add(new(name, data.Length, Convert.ToHexStringLower(SHA256.HashData(data)),
                [checked((int)decoded[0].Width), checked((int)decoded[0].Height)], decoded.Count));
        }
        string json = JsonSerializer.Serialize(records, Pretty);
        // Encode first, then publish the complete fixture set using a same-parent
        // directory move. Directory.Move never merges/replaces an existing target,
        // including a target created concurrently after the initial check.
        string parent = Path.GetDirectoryName(output) ?? throw new ArgumentException("Output needs a parent directory.");
        Directory.CreateDirectory(parent);
        string staging = Path.Combine(parent, ".picture-fixtures-" + Guid.NewGuid().ToString("N"));
        Directory.CreateDirectory(staging);
        try
        {
            foreach (var (name, bytes) in files) File.WriteAllBytes(Path.Combine(staging, name), bytes);
            File.WriteAllText(Path.Combine(staging, "manifest.json"), json, new UTF8Encoding(false));
            Directory.Move(staging, output);
        }
        finally { if (Directory.Exists(staging)) Directory.Delete(staging, recursive: true); }
        return json;
    }

    // A small independent RIFF reader checks actual bitstream families and raw
    // ANMF delays, rather than relying only on the encoder's metadata round-trip.
    sealed record Chunk(string Kind, byte[] Data);
    static List<Chunk> Chunks(byte[] bytes, bool riff = true)
    {
        int offset = 0;
        if (riff)
        {
            Check(bytes.Length >= 12 && Encoding.ASCII.GetString(bytes, 0, 4) == "RIFF"
                && Encoding.ASCII.GetString(bytes, 8, 4) == "WEBP", "WebP signature");
            Check(BinaryPrimitives.ReadUInt32LittleEndian(bytes.AsSpan(4)) == bytes.Length - 8, "RIFF length");
            offset = 12;
        }
        var result = new List<Chunk>();
        while (offset < bytes.Length)
        {
            Check(bytes.Length - offset >= 8, "RIFF chunk header");
            uint size = BinaryPrimitives.ReadUInt32LittleEndian(bytes.AsSpan(offset + 4));
            Check(size <= bytes.Length - offset - 8, "RIFF chunk range");
            result.Add(new(Encoding.ASCII.GetString(bytes, offset, 4), bytes.AsSpan(offset + 8, (int)size).ToArray()));
            offset = checked(offset + 8 + (int)size + ((int)size & 1));
        }
        Check(offset == bytes.Length, "RIFF padding");
        return result;
    }

    static void Check(bool value, string message)
    {
        if (!value) throw new InvalidDataException($"Self-test: {message}");
    }

    static int SelfTest()
    {
        string temp = Path.Combine(Path.GetTempPath(), "preview-picture-self-test-" + Guid.NewGuid().ToString("N"));
        Directory.CreateDirectory(temp);
        try
        {
            string output = Path.Combine(temp, "fixtures");
            string json = Generate(output);
            Check(File.ReadAllText(Path.Combine(output, "manifest.json")) == json, "manifest text");
            var entries = JsonSerializer.Deserialize<Entry[]>(json)!;
            Check(entries.Select(e => e.name).SequenceEqual(Names), "manifest order");
            foreach (var entry in entries)
            {
                byte[] data = File.ReadAllBytes(Path.Combine(output, entry.name));
                Check(data.Length == entry.bytes && Convert.ToHexStringLower(SHA256.HashData(data)) == entry.sha256, "manifest hash/size");
                Check(entry.size.SequenceEqual(new[] { Width, Height }) && entry.frames == (entry.name == "anim.webp" ? 3 : 1), "manifest dimensions/frames");
            }
            byte[] Read(string name) => File.ReadAllBytes(Path.Combine(output, name));
            Check(Read("hidden.png").SequenceEqual(Read("vp8-alpha.webp")), "disguised WebP bytes");
            Check(Chunks(Read("vp8.webp")).Select(c => c.Kind).SequenceEqual(new[] { "VP8 " }), "opaque VP8");
            var alphaKinds = Chunks(Read("vp8-alpha.webp")).Select(c => c.Kind).ToArray();
            Check(alphaKinds.Contains("ALPH") && alphaKinds.Contains("VP8 "), "VP8 alpha chunks");
            Check(Chunks(Read("vp8l.webp")).Any(c => c.Kind == "VP8L"), "lossless VP8L");
            var chunks = Chunks(Read("anim.webp"));
            var header = chunks.Single(c => c.Kind == "ANIM").Data;
            Check(header.Length == 6 && BinaryPrimitives.ReadUInt16LittleEndian(header.AsSpan(4)) == 0, "infinite loop");
            var frames = chunks.Where(c => c.Kind == "ANMF").ToArray();
            Check(frames.Length == 3, "three encoded frames");
            for (int step = 0; step < frames.Length; step++)
            {
                byte[] data = frames[step].Data;
                Check(data.Length >= 16, "ANMF header");
                uint delay = (uint)(data[12] | data[13] << 8 | data[14] << 16);
                Check(delay == Delays[step], $"raw frame {step} delay");
                Check(Chunks(data[16..], riff: false).Any(c => c.Kind == "VP8 "), "lossy animated frame");
            }
            foreach (string name in new[] { "main.png", "vp8l.webp", "vp8-alpha.webp", "vp8.webp", "anim.webp" })
            {
                using var image = new MagickImageCollection(Read(name));
                Check(image[0].Width == Width && image[0].Height == Height, $"{name} dimensions");
                for (int step = 0; step < image.Count; step++)
                {
                    byte[] pixels = image[step].ToByteArray(MagickFormat.Rgba);
                    for (int y = 0; y < Height; y++)
                        for (int x = 0; x < Width; x++)
                        {
                            PixelValue expected = Pixel(x, y, step);
                            int at = (y * Width + x) * 4;
                            var actual = new PixelValue(pixels[at], pixels[at + 1], pixels[at + 2], pixels[at + 3]);
                            Check(actual.A == (name == "vp8.webp" ? 255 : expected.A), $"{name} alpha at {step}/{x}/{y}");
                            if (name is "main.png" or "vp8l.webp") Check(actual == expected, $"{name} exact RGBA at {x}/{y}");
                        }
                }
            }
            // A fresh sibling gets identical bytes, but existing evidence is never reused.
            Check(Generate(Path.Combine(temp, "second")) == json, "deterministic fresh generation");
            var before = Directory.GetFiles(output).ToDictionary(path => Path.GetFileName(path)!, File.ReadAllBytes);
            File.WriteAllText(Path.Combine(output, "sentinel.txt"), "evidence must survive");
            try { Generate(output); throw new Exception("Expected existing-directory rejection"); }
            catch (IOException) { }
            Check(File.ReadAllText(Path.Combine(output, "sentinel.txt")) == "evidence must survive", "existing directory sentinel unchanged");
            foreach (var (name, bytes) in before)
                Check(File.ReadAllBytes(Path.Combine(output, name!)).SequenceEqual(bytes), "existing fixture unchanged");
            string empty = Path.Combine(temp, "empty"); Directory.CreateDirectory(empty);
            try { Generate(empty); throw new Exception("Expected empty-directory rejection"); }
            catch (IOException) { }
            Check(!Directory.EnumerateFileSystemEntries(empty).Any(), "existing empty directory unchanged");
            string sentinel = Path.Combine(temp, "not-a-directory");
            File.WriteAllText(sentinel, "unchanged");
            try { Generate(sentinel); throw new Exception("Expected file-path rejection"); }
            catch (IOException) { }
            Check(File.ReadAllText(sentinel) == "unchanged", "invalid output preserved");
            Check(!Directory.EnumerateDirectories(temp, ".picture-fixtures-*").Any(), "no staging directories remain");
            var stderr = Console.Error;
            try
            {
                Console.SetError(new StringWriter());
                foreach (string[] bad in new[] { Array.Empty<string>(), new[] { "" }, new[] { "  " }, new[] { "--unknown" }, new[] { output, "extra" } })
                    Check(Run(bad) == 1, "invalid CLI exit code");
            }
            finally { Console.SetError(stderr); }
            Console.WriteLine("PASS: picture fixtures (codecs, RGBA/alpha, 0/37/123 ms animation, loop, disguise, manifest, atomic publication, existing-directory rejection/sentinel, invalid input)");
            return 0;
        }
        finally { Directory.Delete(temp, recursive: true); }
    }
}
