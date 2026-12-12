#!/usr/bin/env dotnet
#:property TargetFramework=net10.0
#:property PublishAot=false
using System.Buffers.Binary;
using System.Text;
using System.Text.Json;
using System.Text.Json.Nodes;

return VehicleGlb.Run(args);

// Authored Vehicle Rules inspector fixture, not a retail-model equivalence claim.
// No external resources are loaded. Validation covers the GLB container and the
// structural references used here; it is not a full glTF extension/schema validator.
static class VehicleGlb
{
    const int Limit = 8 * 1024 * 1024;
    const uint JsonChunk = 0x4e4f534a, BinChunk = 0x004e4942;
    sealed record Model(JsonObject Root, byte[] Binary);

    public static int Run(string[] args)
    {
        try
        {
            if (args is ["--self-test"]) return SelfTest();
            if (args is ["--help"] or ["-h"])
            {
                Console.WriteLine("Usage: dotnet run tools/preview_vehicle_glb.cs -- INPUT_GLB OUTPUT_GLB\n       dotnet run tools/preview_vehicle_glb.cs -- --self-test\nPreserves source mesh/material/image data; adds authored turret, barrel and shadow nodes.");
                return 0;
            }
            if (args.Length != 2 || args.Any(a => string.IsNullOrWhiteSpace(a) || a.StartsWith("--")))
                throw new ArgumentException("Expected input and output GLB paths; use --help.");
            Build(args[0], args[1]);
            Console.WriteLine(args[1]);
            return 0;
        }
        catch (Exception error)
        {
            Console.Error.WriteLine($"FAILED: {error.Message}");
            return 1;
        }
    }

    static void Require(bool valid, string message)
    {
        if (!valid) throw new InvalidDataException(message);
    }
    static JsonObject Obj(JsonNode? node, string where) => node as JsonObject ?? throw new InvalidDataException($"Expected object: {where}");
    static JsonArray Arr(JsonNode? node, string where) => node as JsonArray ?? throw new InvalidDataException($"Expected array: {where}");
    static JsonArray OptionalArray(JsonObject root, string key) => root.ContainsKey(key) ? Arr(root[key], key) : new();
    static int Int(JsonNode? value, string where, int minimum = 0)
    {
        Require(value is JsonValue v && v.TryGetValue<int>(out int n) && n >= minimum, $"Invalid integer: {where}");
        return value!.GetValue<int>();
    }
    static int Ref(JsonNode? value, int count, string where)
    {
        int index = Int(value, where);
        Require(index < count, $"Index out of range: {where}");
        return index;
    }
    static string Text(JsonNode? value, string where)
    {
        Require(value is JsonValue v && v.TryGetValue<string>(out _), $"Expected string: {where}");
        return value!.GetValue<string>();
    }
    static int Offset(JsonObject obj, string key) => obj.ContainsKey(key) ? Int(obj[key], key) : 0;

    static Model Parse(byte[] data)
    {
        Require(data.Length is >= 28 and <= Limit, "Expected bounded GLB (28 bytes to 8 MiB).");
        Require(data.AsSpan(0, 4).SequenceEqual("glTF"u8), "Invalid GLB magic.");
        Require(BinaryPrimitives.ReadUInt32LittleEndian(data.AsSpan(4)) == 2, "Expected GLB version 2.");
        Require(BinaryPrimitives.ReadUInt32LittleEndian(data.AsSpan(8)) == data.Length, "GLB declared length mismatch.");
        int at = 12;
        byte[] Chunk(uint expected)
        {
            Require(data.Length - at >= 8, "Truncated GLB chunk header.");
            uint size = BinaryPrimitives.ReadUInt32LittleEndian(data.AsSpan(at));
            uint kind = BinaryPrimitives.ReadUInt32LittleEndian(data.AsSpan(at + 4));
            Require(kind == expected, expected == JsonChunk ? "Expected JSON first." : "Expected a single BIN chunk.");
            Require(size % 4 == 0 && size <= data.Length - at - 8, "Invalid GLB chunk length/alignment.");
            at += 8;
            byte[] content = data.AsSpan(at, (int)size).ToArray();
            at += (int)size;
            return content;
        }
        byte[] json = Chunk(JsonChunk), binary = Chunk(BinChunk);
        Require(at == data.Length, "Unexpected trailing GLB chunks/data.");
        using var document = JsonDocument.Parse(json, new JsonDocumentOptions { MaxDepth = 64 });
        void Unique(JsonElement element)
        {
            if (element.ValueKind == JsonValueKind.Object)
            {
                var keys = new HashSet<string>(StringComparer.Ordinal);
                foreach (var property in element.EnumerateObject())
                {
                    Require(keys.Add(property.Name), $"Duplicate JSON key: {property.Name}");
                    Unique(property.Value);
                }
            }
            else if (element.ValueKind == JsonValueKind.Array)
                foreach (var child in element.EnumerateArray()) Unique(child);
        }
        Unique(document.RootElement);
        var root = Obj(JsonNode.Parse(json), "root");
        Validate(root, binary);
        return new(root, binary);
    }

    static void Validate(JsonObject root, byte[] binary)
    {
        Require(Text(Obj(root["asset"], "asset")["version"], "asset.version") == "2.0", "Expected glTF asset version 2.0.");
        var buffers = Arr(root["buffers"], "buffers");
        Require(buffers.Count == 1, "Expected exactly one embedded buffer.");
        var buffer = Obj(buffers[0], "buffer");
        Require(!buffer.ContainsKey("uri"), "External/data-URI buffers are not supported by this fixture tool.");
        int length = Int(buffer["byteLength"], "buffer.byteLength", 1);
        Require(length <= binary.Length && binary.Length - length <= 3, "Buffer byteLength does not match BIN padding.");
        var views = OptionalArray(root, "bufferViews");
        foreach (var value in views)
        {
            var view = Obj(value, "bufferView");
            Ref(view["buffer"], 1, "bufferView.buffer");
            Require((long)Offset(view, "byteOffset") + Int(view["byteLength"], "bufferView.byteLength", 1) <= length, "Buffer view exceeds buffer.");
            if (view.ContainsKey("byteStride"))
            {
                int stride = Int(view["byteStride"], "byteStride", 4);
                Require(stride <= 252 && stride % 4 == 0, "Invalid buffer view stride.");
            }
        }
        var accessors = OptionalArray(root, "accessors");
        foreach (var value in accessors)
        {
            var accessor = Obj(value, "accessor");
            int count = Int(accessor["count"], "accessor.count", 1);
            int component = Int(accessor["componentType"], "componentType");
            int bytes = component switch { 5120 or 5121 => 1, 5122 or 5123 => 2, 5125 or 5126 => 4, _ => 0 };
            Require(bytes != 0, "Invalid accessor component type.");
            string type = Text(accessor["type"], "accessor.type");
            int columns = type switch { "MAT2" => 2, "MAT3" => 3, "MAT4" => 4, _ => 1 };
            int rows = type switch { "SCALAR" => 1, "VEC2" or "MAT2" => 2, "VEC3" or "MAT3" => 3, "VEC4" or "MAT4" => 4, _ => 0 };
            Require(rows != 0, "Invalid accessor type.");
            int elementSize = columns == 1 ? rows * bytes : columns * ((rows * bytes + 3) & ~3);
            int offset = Offset(accessor, "byteOffset");
            Require(offset % bytes == 0, "Misaligned accessor offset.");
            if (accessor.ContainsKey("bufferView"))
            {
                var view = Obj(views[Ref(accessor["bufferView"], views.Count, "accessor.bufferView")], "view");
                int stride = view.ContainsKey("byteStride") ? Int(view["byteStride"], "stride") : elementSize;
                Require(stride >= elementSize && stride % bytes == 0 && (Offset(view, "byteOffset") + offset) % bytes == 0, "Invalid accessor stride/alignment.");
                Require((long)offset + (long)(count - 1) * stride + elementSize <= Int(view["byteLength"], "view length"), "Accessor exceeds buffer view.");
            }
            else Require(offset == 0, "Accessor without buffer view cannot have an offset.");
            if (accessor.ContainsKey("sparse"))
            {
                var sparse = Obj(accessor["sparse"], "sparse accessor");
                int sparseCount = Int(sparse["count"], "sparse.count", 1);
                Require(sparseCount <= count, "Sparse count exceeds accessor count.");
                var indices = Obj(sparse["indices"], "sparse.indices");
                int indexBytes = Int(indices["componentType"], "sparse index type") switch { 5121 => 1, 5123 => 2, 5125 => 4, _ => 0 };
                Require(indexBytes != 0, "Invalid sparse index type.");
                SparseRange(indices, indexBytes);
                SparseRange(Obj(sparse["values"], "sparse.values"), elementSize);
                void SparseRange(JsonObject item, int size)
                {
                    var view = Obj(views[Ref(item["bufferView"], views.Count, "sparse.bufferView")], "sparse view");
                    Require((long)Offset(item, "byteOffset") + (long)sparseCount * size <= Int(view["byteLength"], "sparse view length"), "Sparse accessor exceeds buffer view.");
                }
            }
        }
        var meshes = Arr(root["meshes"], "meshes");
        var materials = OptionalArray(root, "materials");
        foreach (var value in meshes)
        {
            var primitives = Arr(Obj(value, "mesh")["primitives"], "primitives");
            Require(primitives.Count > 0, "Mesh has no primitives.");
            foreach (var item in primitives)
            {
                var primitive = Obj(item, "primitive");
                var attributes = Obj(primitive["attributes"], "attributes");
                Require(attributes.Count > 0, "Primitive has no attributes.");
                foreach (var attribute in attributes) Ref(attribute.Value, accessors.Count, "attribute accessor");
                if (primitive.ContainsKey("indices")) Ref(primitive["indices"], accessors.Count, "indices accessor");
                if (primitive.ContainsKey("material")) Ref(primitive["material"], materials.Count, "material");
                foreach (var target in OptionalArray(primitive, "targets"))
                    foreach (var attribute in Obj(target, "morph target")) Ref(attribute.Value, accessors.Count, "morph accessor");
            }
        }
        foreach (var value in OptionalArray(root, "images"))
        {
            var image = Obj(value, "image");
            if (image.ContainsKey("bufferView")) Ref(image["bufferView"], views.Count, "image.bufferView");
        }
        var nodes = Arr(root["nodes"], "nodes");
        Require(nodes.Count is > 0 and <= 65536, "Expected 1..65536 nodes.");
        var parents = Enumerable.Repeat(-1, nodes.Count).ToArray();
        for (int i = 0; i < nodes.Count; i++)
        {
            var node = Obj(nodes[i], "node");
            if (node.ContainsKey("mesh")) Ref(node["mesh"], meshes.Count, "node.mesh");
            foreach (var child in OptionalArray(node, "children"))
            {
                int index = Ref(child, nodes.Count, "node child");
                Require(parents[index] == -1, "Node has multiple parents or duplicate child reference.");
                parents[index] = i;
            }
        }
        // Iterative traversal: reject cycles even in detached subtrees; no stack overflow.
        var queue = new Queue<int>(Enumerable.Range(0, nodes.Count).Where(i => parents[i] == -1));
        int visited = 0;
        while (queue.TryDequeue(out int i))
        {
            visited++;
            foreach (var child in OptionalArray(Obj(nodes[i], "node"), "children")) queue.Enqueue(Int(child, "child"));
        }
        Require(visited == nodes.Count, "Cycle in node hierarchy.");
        var scenes = OptionalArray(root, "scenes");
        foreach (var scene in scenes)
        {
            var seen = new HashSet<int>();
            foreach (var node in OptionalArray(Obj(scene, "scene"), "nodes"))
            {
                int index = Ref(node, nodes.Count, "scene node");
                Require(parents[index] == -1 && seen.Add(index), "Scene must reference distinct root nodes.");
            }
        }
        if (root.ContainsKey("scene")) Ref(root["scene"], scenes.Count, "default scene");
        var animations = Arr(root["animations"], "animations");
        Require(animations.Count > 0, "Expected a source body animation.");
        foreach (var value in animations)
        {
            var animation = Obj(value, "animation");
            var samplers = Arr(animation["samplers"], "animation.samplers");
            foreach (var sampler in samplers)
            {
                var item = Obj(sampler, "sampler");
                Ref(item["input"], accessors.Count, "animation input");
                Ref(item["output"], accessors.Count, "animation output");
            }
            var targets = new HashSet<(int, string)>();
            foreach (var channel in Arr(animation["channels"], "animation.channels"))
            {
                var item = Obj(channel, "channel");
                Ref(item["sampler"], samplers.Count, "animation sampler");
                var target = Obj(item["target"], "channel target");
                int node = Ref(target["node"], nodes.Count, "animation node");
                string path = Text(target["path"], "animation path");
                Require(path is "translation" or "rotation" or "scale" or "weights", "Unsupported animation path.");
                Require(targets.Add((node, path)), "Duplicate animation node/path target.");
            }
        }
    }

    static byte[] Encode(JsonObject root, byte[] binary)
    {
        byte[] json = Encoding.UTF8.GetBytes(root.ToJsonString());
        int jsonLength = (json.Length + 3) & ~3, binLength = (binary.Length + 3) & ~3;
        byte[] data = new byte[checked(28 + jsonLength + binLength)];
        "glTF"u8.CopyTo(data);
        void U32(int at, uint n) => BinaryPrimitives.WriteUInt32LittleEndian(data.AsSpan(at), n);
        U32(4, 2); U32(8, (uint)data.Length); U32(12, (uint)jsonLength); U32(16, JsonChunk);
        data.AsSpan(20, jsonLength).Fill(0x20); json.CopyTo(data, 20);
        U32(20 + jsonLength, (uint)binLength); U32(24 + jsonLength, BinChunk);
        binary.CopyTo(data, 28 + jsonLength);
        return data;
    }

    static byte[] Transform(byte[] input, string source)
    {
        var model = Parse(input);
        var root = model.Root;
        var nodes = Arr(root["nodes"], "nodes");
        int Named(string name)
        {
            var matches = Enumerable.Range(0, nodes.Count).Where(i => Obj(nodes[i], "node")["name"] is JsonValue v && v.TryGetValue<string>(out var text) && text == name).ToArray();
            Require(matches.Length == 1, $"Expected exactly one node named {name}.");
            return matches[0];
        }
        int body = Named("body"), main = Named("MainBody");
        Require(!nodes.Any(n => OptionalArray(Obj(n, "node"), "children").Any(c => Int(c, "child") == body)), "body must be a root node.");
        var bodyNode = Obj(nodes[body], "body");
        Require(!bodyNode.ContainsKey("matrix"), "body must use TRS, not a matrix, for translation animation.");
        int mesh = Ref(Obj(nodes[main], "MainBody")["mesh"], Arr(root["meshes"], "meshes").Count, "MainBody.mesh");
        var animations = Arr(root["animations"], "animations");
        var bodyClip = Obj(animations[0], "body animation");
        Require(!Arr(bodyClip["channels"], "channels").Any(c => Obj(Obj(c, "channel")["target"], "target") is var t
            && Int(t["node"], "node") == body && Text(t["path"], "path") == "translation"), "Source body animation already targets body translation.");
        bodyNode["translation"] = new JsonArray(0, 0, 0);
        int turret = nodes.Count;
        nodes.Add(new JsonObject { ["name"] = "turret0", ["mesh"] = mesh, ["translation"] = new JsonArray(0, 1.3, 0), ["scale"] = new JsonArray(.16, .16, .16) });
        nodes.Add(new JsonObject { ["name"] = "barrel0", ["mesh"] = mesh, ["translation"] = new JsonArray(0, 1.4, 1.5), ["scale"] = new JsonArray(.05, .05, .24) });
        int shadow = nodes.Count;
        nodes.Add(bodyNode.DeepClone());
        var pending = new Queue<(int Source, int Clone)>();
        pending.Enqueue((body, shadow));
        while (pending.TryDequeue(out var pair))
        {
            var children = OptionalArray(Obj(nodes[pair.Source], "node"), "children");
            if (children.Count == 0) continue;
            var copies = new JsonArray();
            foreach (var child in children)
            {
                int index = Int(child, "child"), copy = nodes.Count;
                nodes.Add(nodes[index]!.DeepClone());
                copies.Add(copy);
                pending.Enqueue((index, copy));
            }
            Obj(nodes[pair.Clone], "clone")["children"] = copies;
        }
        Obj(nodes[shadow], "shadow")["name"] = "shadow";
        root["scenes"] = new JsonArray(new JsonObject { ["nodes"] = new JsonArray(body) });
        root["scene"] = 0;
        bodyClip["name"] = "body";
        using var bin = new MemoryStream();
        bin.Write(model.Binary); // Includes every original byte, including BIN padding.
        var views = root["bufferViews"] as JsonArray ?? new JsonArray(); root["bufferViews"] = views;
        var accessors = root["accessors"] as JsonArray ?? new JsonArray(); root["accessors"] = accessors;
        int Floats(float[] values, string type, int count)
        {
            while (bin.Length % 4 != 0) bin.WriteByte(0);
            int offset = checked((int)bin.Length);
            Span<byte> bytes = stackalloc byte[4];
            foreach (float value in values)
            {
                BinaryPrimitives.WriteSingleLittleEndian(bytes, value); bin.Write(bytes);
            }
            int view = views.Count;
            views.Add(new JsonObject { ["buffer"] = 0, ["byteOffset"] = offset, ["byteLength"] = values.Length * 4 });
            int accessor = accessors.Count;
            accessors.Add(new JsonObject { ["bufferView"] = view, ["componentType"] = 5126, ["count"] = count, ["type"] = type });
            return accessor;
        }
        int times = Floats([0, 1], "SCALAR", 2);
        Obj(accessors[times], "time accessor")["min"] = new JsonArray(0);
        Obj(accessors[times], "time accessor")["max"] = new JsonArray(1);
        int bodyMotion = Floats([0, 0, 0, 0, 2, 0], "VEC3", 2);
        var samplers = Arr(bodyClip["samplers"], "samplers");
        int samplerIndex = samplers.Count;
        samplers.Add(new JsonObject { ["input"] = times, ["output"] = bodyMotion, ["interpolation"] = "LINEAR" });
        Arr(bodyClip["channels"], "channels").Add(new JsonObject { ["sampler"] = samplerIndex, ["target"] = new JsonObject { ["node"] = body, ["path"] = "translation" } });
        int motion = Floats([0, 1.3f, 0, 2, 1.3f, 0], "VEC3", 2);
        animations.Add(new JsonObject { ["name"] = "turret0",
            ["samplers"] = new JsonArray(new JsonObject { ["input"] = times, ["output"] = motion, ["interpolation"] = "LINEAR" }),
            ["channels"] = new JsonArray(new JsonObject { ["sampler"] = 0, ["target"] = new JsonObject { ["node"] = turret, ["path"] = "translation" } }) });
        Obj(Arr(root["buffers"], "buffers")[0], "buffer")["byteLength"] = bin.Length;
        Obj(root["asset"], "asset")["extras"] = new JsonObject { ["scope"] = "authored Vehicle Rules inspector fixture", ["source"] = source };
        byte[] binary = bin.ToArray();
        Require(binary.AsSpan(0, model.Binary.Length).SequenceEqual(model.Binary), "Original BIN prefix changed.");
        byte[] output = Encode(root, binary);
        _ = Parse(output); // Check the newly appended references/hierarchy before any write.
        return output;
    }

    static string ResolvedPath(string path)
    {
        path = Path.GetFullPath(path);
        string current = Path.GetPathRoot(path)!;
        foreach (string part in path[current.Length..].Split(Path.DirectorySeparatorChar, StringSplitOptions.RemoveEmptyEntries))
        {
            current = Path.Combine(current, part);
            FileSystemInfo info = Directory.Exists(current) ? new DirectoryInfo(current) : new FileInfo(current);
            if (info.LinkTarget != null) current = info.ResolveLinkTarget(true)!.FullName;
        }
        return Path.TrimEndingDirectorySeparator(current);
    }

    static void Build(string source, string output)
    {
        var comparison = OperatingSystem.IsWindows() ? StringComparison.OrdinalIgnoreCase : StringComparison.Ordinal;
        Require(!string.Equals(ResolvedPath(source), ResolvedPath(output), comparison), "Output must not replace source.");
        byte[] input;
        using (var stream = File.OpenRead(source))
        {
            Require(stream.Length is >= 28 and <= Limit, "Expected bounded GLB (28 bytes to 8 MiB).");
            input = new byte[(int)stream.Length]; stream.ReadExactly(input);
            Require(stream.ReadByte() == -1, "Source changed during read.");
        }
        byte[] result = Transform(input, source);
        string fullOutput = Path.GetFullPath(output), directory = Path.GetDirectoryName(fullOutput)!;
        Directory.CreateDirectory(directory);
        string temp = Path.Combine(directory, ".vehicle-glb-" + Guid.NewGuid().ToString("N") + ".tmp");
        try
        {
            File.WriteAllBytes(temp, result);
            // Atomic replacement also avoids modifying a source via an output hard link.
            File.Move(temp, fullOutput, overwrite: true);
        }
        finally { if (File.Exists(temp)) File.Delete(temp); }
    }

    static int SelfTest()
    {
        int rejected = 0;
        void Reject(Action action, string label)
        {
            try { action(); }
            catch (Exception e) when (e is InvalidDataException or JsonException or ArgumentException) { rejected++; return; }
            throw new Exception($"Self-test accepted invalid input: {label}");
        }
        void Check(bool valid, string label) => Require(valid, "Self-test: " + label);
        var root = Obj(JsonNode.Parse("""
        {"asset":{"version":"2.0"},"buffers":[{"byteLength":77}],
         "bufferViews":[{"buffer":0,"byteOffset":0,"byteLength":36},{"buffer":0,"byteOffset":36,"byteLength":8},{"buffer":0,"byteOffset":44,"byteLength":32}],
         "accessors":[{"bufferView":0,"componentType":5126,"count":3,"type":"VEC3"},{"bufferView":1,"componentType":5126,"count":2,"type":"SCALAR"},{"bufferView":2,"componentType":5126,"count":2,"type":"VEC4"}],
         "meshes":[{"name":"original mesh","primitives":[{"attributes":{"POSITION":0},"material":0}]}],
         "materials":[{"name":"original material","extras":{"keep":true}}],"images":[{"uri":"preserved.png"}],
         "nodes":[{"name":"body","children":[1,2]},{"name":"MainBody","mesh":0},{"name":"wing","children":[3]},{"name":"wing-tip","mesh":0}],
         "scenes":[{"nodes":[0]}],"scene":0,
         "animations":[{"name":"original","samplers":[{"input":1,"output":2}],"channels":[{"sampler":0,"target":{"node":2,"path":"rotation"}}]}]}
        """), "test root");
        byte[] binary = new byte[80];
        float[] originalFloats = [0, 0, 0, 1, 0, 0, 0, 1, 0, 0, 1, 0, 0, 0, 1, 0, 0, 1, 0];
        for (int i = 0; i < originalFloats.Length; i++)
            BinaryPrimitives.WriteSingleLittleEndian(binary.AsSpan(i * 4), originalFloats[i]);
        binary[76] = 0x71; binary[77] = 0x23; binary[78] = 0x45; binary[79] = 0x67;
        byte[] source = Encode(root, binary), sourceCopy = source.ToArray();
        var result = Parse(Transform(source, "fixture.glb"));
        Check(source.SequenceEqual(sourceCopy), "input bytes unchanged");
        Check(result.Binary.AsSpan(0, binary.Length).SequenceEqual(binary), "entire original BIN including padding preserved");
        foreach (string key in new[] { "meshes", "materials", "images" }) Check(JsonNode.DeepEquals(root[key], result.Root[key]), key + " unchanged");
        var nodes = Arr(result.Root["nodes"], "nodes");
        Check(nodes.Count == 10, "deep shadow clone plus turret/barrel");
        Check(Text(Obj(nodes[4], "turret")["name"], "name") == "turret0" && Text(Obj(nodes[5], "barrel")["name"], "name") == "barrel0", "attachment names");
        Check(Text(Obj(nodes[6], "shadow")["name"], "name") == "shadow", "shadow root");
        Check(Arr(Obj(nodes[6], "shadow")["children"], "children").Select(n => Int(n, "child")).SequenceEqual(new[] { 7, 8 }), "shadow owns cloned children");
        Check(Int(Arr(Obj(nodes[8], "wing")["children"], "children")[0], "tip") == 9, "nested clone");
        Check(JsonNode.DeepEquals(result.Root["scenes"], JsonNode.Parse("[{\"nodes\":[0]}]")), "raw scene only body");
        var clips = Arr(result.Root["animations"], "animations");
        Check(clips.Count == 2 && Text(Obj(clips[0], "clip")["name"], "name") == "body", "body/turret clips");
        Check(Arr(Obj(clips[0], "clip")["channels"], "channels").Count == 2, "original channel retained");
        float[] appended = Enumerable.Range(0, 14).Select(i => BinaryPrimitives.ReadSingleLittleEndian(result.Binary.AsSpan(binary.Length + i * 4))).ToArray();
        Check(appended.SequenceEqual(new float[] { 0, 1, 0, 0, 0, 0, 2, 0, 0, 1.3f, 0, 2, 1.3f, 0 }), "animation float payloads");
        for (int i = 0; i < 28; i++) { int count = i; Reject(() => Parse(source[..count]), "truncated header"); }
        void BadBytes(Action<byte[]> edit, string label) { byte[] copy = source.ToArray(); edit(copy); Reject(() => Parse(copy), label); }
        BadBytes(b => b[0] = 0, "magic"); BadBytes(b => b[4] = 1, "version"); BadBytes(b => b[8] ^= 1, "total length");
        BadBytes(b => b[16] = 0, "chunk order"); BadBytes(b => b[12] ^= 1, "unaligned JSON");
        BadBytes(b => BinaryPrimitives.WriteUInt32LittleEndian(b.AsSpan(12), uint.MaxValue - 3), "oversized chunk");
        BadBytes(b => b[20] = 0xff, "invalid UTF8");
        BadBytes(b => { int at = 20 + (int)BinaryPrimitives.ReadUInt32LittleEndian(b.AsSpan(12)); b[at + 4] = 0; }, "BIN kind");
        Reject(() => Parse(new byte[Limit + 1]), "oversized input");
        string duplicateJson = root.ToJsonString().Replace("\"asset\":", "\"asset\":{},\"asset\":", StringComparison.Ordinal);
        byte[] duplicateUtf8 = Encoding.UTF8.GetBytes(duplicateJson);
        int duplicateLength = (duplicateUtf8.Length + 3) & ~3;
        byte[] duplicateData = new byte[28 + duplicateLength + binary.Length];
        source.AsSpan(0, 12).CopyTo(duplicateData);
        BinaryPrimitives.WriteUInt32LittleEndian(duplicateData.AsSpan(8), (uint)duplicateData.Length);
        BinaryPrimitives.WriteUInt32LittleEndian(duplicateData.AsSpan(12), (uint)duplicateLength);
        BinaryPrimitives.WriteUInt32LittleEndian(duplicateData.AsSpan(16), JsonChunk);
        duplicateData.AsSpan(20, duplicateLength).Fill(0x20);
        duplicateUtf8.CopyTo(duplicateData, 20);
        BinaryPrimitives.WriteUInt32LittleEndian(duplicateData.AsSpan(20 + duplicateLength), (uint)binary.Length);
        BinaryPrimitives.WriteUInt32LittleEndian(duplicateData.AsSpan(24 + duplicateLength), BinChunk);
        binary.CopyTo(duplicateData, 28 + duplicateLength);
        Reject(() => Parse(duplicateData), "duplicate JSON key");
        void BadRoot(Action<JsonObject> edit, string label)
        {
            var copy = (JsonObject)root.DeepClone(); edit(copy);
            Reject(() => Transform(Encode(copy, binary), "bad.glb"), label);
        }
        BadRoot(r => r["nodes"] = null, "missing nodes");
        BadRoot(r => Obj(r["nodes"]![0], "body")["name"] = "missing", "missing body");
        BadRoot(r => Obj(r["nodes"]![2], "wing")["name"] = "MainBody", "ambiguous MainBody");
        BadRoot(r => Obj(r["nodes"]![1], "mesh")["mesh"] = 100, "mesh index");
        BadRoot(r => Obj(r["nodes"]![1], "mesh")["mesh"] = -1, "negative index");
        BadRoot(r => Obj(r["nodes"]![1], "mesh")["mesh"] = 0.5, "fractional index");
        BadRoot(r => Obj(r["nodes"]![0], "body")["children"] = new JsonArray(99), "child range");
        BadRoot(r => Obj(r["nodes"]![0], "body")["children"] = new JsonArray(1, 1), "duplicate child");
        BadRoot(r => Obj(r["nodes"]![2], "wing")["children"] = new JsonArray(1), "shared child");
        BadRoot(r => Obj(r["nodes"]![3], "tip")["children"] = new JsonArray(0), "cycle");
        BadRoot(r => Obj(r["nodes"]![0], "body")["matrix"] = new JsonArray(), "matrix body");
        BadRoot(r => r["animations"] = new JsonArray(), "missing animation");
        BadRoot(r => r["animations"]![0]!["channels"]![0]!["sampler"] = 3, "sampler index");
        BadRoot(r => r["animations"]![0]!["channels"]![0]!["target"]!["node"] = 99, "animation target");
        BadRoot(r => { r["animations"]![0]!["channels"]![0]!["target"]!["node"] = 0; r["animations"]![0]!["channels"]![0]!["target"]!["path"] = "translation"; }, "existing body translation");
        BadRoot(r => r["buffers"]![0]!["byteLength"] = 10000, "BIN range");
        BadRoot(r => r["buffers"]![0]!["uri"] = "external.bin", "external buffer");
        BadRoot(r => r["bufferViews"]![0]!["byteOffset"] = 50, "view range");
        BadRoot(r => r["accessors"]![0]!["count"] = int.MaxValue, "accessor overflow/range");
        BadRoot(r => r["scenes"]![0]!["nodes"] = new JsonArray(1), "non-root scene node");
        string temp = Path.Combine(Path.GetTempPath(), "preview-vehicle-self-test-" + Guid.NewGuid().ToString("N"));
        Directory.CreateDirectory(temp);
        try
        {
            string input = Path.Combine(temp, "input.glb"), output = Path.Combine(temp, "nested", "output.glb");
            File.WriteAllBytes(input, source); Build(input, output);
            Check(File.ReadAllBytes(input).SequenceEqual(source), "source file unchanged");
            _ = Parse(File.ReadAllBytes(output));
            Reject(() => Build(input, Path.Combine(temp, ".", "input.glb")), "same path");
            File.WriteAllBytes(input, [0, 1, 2]);
            byte[] before = File.ReadAllBytes(output);
            Reject(() => Build(input, output), "invalid input preserves existing output");
            Check(File.ReadAllBytes(output).SequenceEqual(before), "existing output unchanged");
            var stderr = Console.Error;
            try
            {
                Console.SetError(new StringWriter());
                foreach (string[] bad in new[] { Array.Empty<string>(), new[] { input }, new[] { "", output }, new[] { input, output, "extra" } })
                    Check(Run(bad) == 1, "CLI failure exit");
            }
            finally { Console.SetError(stderr); }
        }
        finally { Directory.Delete(temp, recursive: true); }
        Console.WriteLine($"PASS: vehicle GLB (BIN/mesh preservation, deep shadow, animations, file safety; {rejected} invalid-input cases rejected)");
        return 0;
    }
}
