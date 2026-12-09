#!/usr/bin/env dotnet
#:property TargetFramework=net10.0
#:property PublishAot=false
using System.Globalization;
using System.Runtime.CompilerServices;
using System.Text.Json;
using System.Text.RegularExpressions;

return CheckI18n.Run(args);
static class CheckI18n
{
    static string SourceFile([CallerFilePath] string file = "") => file;
    public static int Run(string[] args)
    {
        if (args.Contains("--help") || args.Contains("-h"))
        {
            Console.WriteLine("Validate translation catalogs and literal UI message keys.\nUsage: dotnet run tools/check_i18n.cs");
            return 0;
        }

        try
        {
            if (args.Length != 0)
                throw new ArgumentException("This checker takes no arguments");
            var root = Path.GetDirectoryName(Path.GetDirectoryName(SourceFile()))!;
            var tokens = new Regex("//[^\\n]*|/\\*[\\s\\S]*?\\*/|(?<!\\w)(?:\\w+::)*tr!\\(\\s*(\"(?:\\\\.|[^\"\\\\])*\")", RegexOptions.CultureInvariant);
            var tests = new Regex(@"#\[cfg\(test\)\]\s*mod tests\s*\{");
            var sources = new HashSet<string>(StringComparer.Ordinal);
            foreach (var path in new[]
            {
                "app",
                "editing",
                "ui"
            }.SelectMany(name => Directory.EnumerateFiles(Path.Combine(root, "crates", name, "src"), "*.rs", SearchOption.AllDirectories)).Order(StringComparer.Ordinal))
            {
                var text = tests.Split(File.ReadAllText(path), 2)[0];
                foreach (Match match in tokens.Matches(text))
                    if (match.Groups[1].Success)
                        sources.Add(JsonSerializer.Deserialize<string>(match.Groups[1].Value)!);
            }

            foreach (var path in Directory.EnumerateFiles(Path.Combine(root, "crates", "ui", "locales"), "*.json").Order(StringComparer.Ordinal))
            {
                using var json = JsonDocument.Parse(File.ReadAllText(path));
                CheckDuplicates(json.RootElement);
                var catalog = new Dictionary<string, string>(StringComparer.Ordinal);
                foreach (var item in json.RootElement.EnumerateObject())
                {
                    if (item.Value.ValueKind != JsonValueKind.String || item.Value.GetString()!.All(c => char.IsWhiteSpace(c) || c is >= '\u001c' and <= '\u001f'))
                        throw new InvalidDataException($"{Path.GetFileName(path)}: empty or invalid translation: {item.Name}");
                    var value = item.Value.GetString()!;
                    catalog.Add(item.Name, value);
                    if (!Slots(item.Name).OrderBy(p => p.Key, StringComparer.Ordinal).SequenceEqual(Slots(value).OrderBy(p => p.Key, StringComparer.Ordinal)))
                        throw new InvalidDataException($"{Path.GetFileName(path)}: placeholders differ: {item.Name}");
                }

                var missing = sources.Except(catalog.Keys).Order(StringComparer.Ordinal).ToArray();
                if (missing.Length > 0)
                    throw new InvalidDataException($"{Path.GetFileName(path)}: missing UI messages: {JsonSerializer.Serialize(missing)}");
                Console.WriteLine($"{Path.GetFileName(path)}: {catalog.Count} messages; {sources.Count} UI keys verified");
            }

            return 0;
        }
        catch (Exception e)when (e is JsonException or InvalidDataException or ArgumentException or IOException or InvalidOperationException)
        {
            Console.Error.WriteLine(e.Message);
            return 1;
        }
    }

    static void CheckDuplicates(JsonElement element)
    {
        if (element.ValueKind == JsonValueKind.Object)
        {
            var keys = new HashSet<string>(StringComparer.Ordinal);
            foreach (var item in element.EnumerateObject())
            {
                if (!keys.Add(item.Name))
                    throw new InvalidDataException($"duplicate message: {item.Name}");
                CheckDuplicates(item.Value);
            }
        }
        else if (element.ValueKind == JsonValueKind.Array)
            foreach (var item in element.EnumerateArray())
                CheckDuplicates(item);
    }

    static bool Identifier(string name)
    {
        // XID requires both the original identifier and its NFKC expansion to be valid.
        // Checking only the expansion would incorrectly allow circled letters/symbols.
        if (name.Length == 0)
            return false;
        foreach (var candidate in new[]
        {
            name,
            name.Normalize(System.Text.NormalizationForm.FormKC)
        }

        )
        {
            bool first = true;
            foreach (var rune in candidate.EnumerateRunes())
            {
                var c = System.Text.Rune.GetUnicodeCategory(rune);
                bool start = rune.Value == '_' || c is UnicodeCategory.UppercaseLetter or UnicodeCategory.LowercaseLetter or UnicodeCategory.TitlecaseLetter or UnicodeCategory.ModifierLetter or UnicodeCategory.OtherLetter or UnicodeCategory.LetterNumber || rune.Value is 0x1885 or 0x1886 or 0x2118 or 0x212E or 0x309B or 0x309C;
                bool more = start || c is UnicodeCategory.NonSpacingMark or UnicodeCategory.SpacingCombiningMark or UnicodeCategory.DecimalDigitNumber or UnicodeCategory.ConnectorPunctuation || rune.Value is 0x00B7 or 0x0387 or 0x1369 or 0x136A or 0x136B or 0x136C or 0x136D or 0x136E or 0x136F or 0x1370 or 0x1371 or 0x19DA;
                if (first ? !start : !more)
                    return false;
                first = false;
            }
        }

        return true;
    }

    static Dictionary<string, int> Slots(string message)
    {
        var slots = new Dictionary<string, int>(StringComparer.Ordinal);
        for (int i = 0; i < message.Length; i++)
        {
            char c = message[i];
            if (c != '{' && c != '}')
                continue;
            if (i + 1 < message.Length && message[i + 1] == c)
            {
                i++;
                continue;
            }

            if (c == '}')
                throw new InvalidDataException("Single '}' encountered in format string");
            int end = message.IndexOf('}', i + 1);
            if (end < 0)
                throw new InvalidDataException("expected '}' before end of string");
            string name = message[(i + 1)..end];
            // An empty format specifier ({name:}) is accepted by Formatter().parse.
            if (name.EndsWith(':'))
                name = name[..^1];
            if (!Identifier(name))
                throw new InvalidDataException($"use plain named placeholders: {message}");
            slots[name] = slots.GetValueOrDefault(name) + 1;
            i = end;
        }

        return slots;
    }
}
