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
            Console.WriteLine("Validate locale domains, stable message IDs, placeholders and Rust UI calls.\nUsage: dotnet run tools/check_i18n.cs");
            return 0;
        }

        try
        {
            if (args.Length != 0)
                throw new ArgumentException("This checker takes no arguments");
            var root = Path.GetDirectoryName(Path.GetDirectoryName(SourceFile()))!;
            var crates = Path.Combine(root, "crates");
            var locales = Path.Combine(crates, "i18n", "locales");
            // rust-i18n loads catalogs recursively. Reject stray files that
            // could override a checked message outside its domain directory.
            foreach (var file in Directory.EnumerateFiles(locales, "*", SearchOption.AllDirectories))
            {
                var extension = Path.GetExtension(file);
                if (extension.ToLowerInvariant() is not (".json" or ".yaml" or ".yml" or ".toml"))
                    continue;
                var relative = Path.GetRelativePath(locales, file);
                // rust-i18n also loads YAML/TOML and treats extra.en.json as en.
                var locale = Path.GetFileNameWithoutExtension(file);
                if (extension != ".json" || relative.Split(Path.DirectorySeparatorChar).Length != 2 ||
                    locale.Length == 0 || locale.Contains('.'))
                    throw new InvalidDataException($"expected <domain>/<locale>.json, got {relative}");
            }
            var domains = Directory.GetDirectories(locales)
                .Select(path => Path.GetFileName(path)).Order(StringComparer.Ordinal).ToArray();
            if (domains.Length == 0)
                throw new InvalidDataException($"{locales}: no translation domains");
            var localesByDomain = domains.ToDictionary(domain => domain, domain => Languages(locales, domain));
            var languages = localesByDomain.Values.SelectMany(files => files)
                .Union(["zh-CN", "en"], StringComparer.Ordinal).Order(StringComparer.Ordinal).ToArray();
            var translations = languages.Where(language => language != "zh-CN").ToArray();
            var ids = new HashSet<string>(StringComparer.Ordinal);
            foreach (var domain in domains)
            {
                CompareSets($"{domain} locales", languages, localesByDomain[domain]);
                var reference = Catalog(locales, domain, "zh-CN");
                foreach (var key in reference.Keys)
                    ids.Add($"{domain}.{key}");
                foreach (var language in translations)
                {
                    var catalog = Catalog(locales, domain, language);
                    CompareSets($"{domain}/{language}.json", reference.Keys, catalog.Keys);
                    foreach (var (key, slots) in reference)
                        if (!slots.SequenceEqual(catalog[key]))
                            throw new InvalidDataException($"{domain}/{language}.json: placeholders differ: {key}");
                }
            }

            var used = CheckRust(root, ids);
            Console.WriteLine($"{languages.Length} locales, {domains.Length} domains, {ids.Count} messages, {used} referenced IDs verified");
            return 0;
        }
        catch (Exception e) when (e is JsonException or InvalidDataException or ArgumentException or IOException or InvalidOperationException)
        {
            Console.Error.WriteLine(e.Message);
            return 1;
        }
    }

    const string Name = @"[a-z][a-z0-9]*(?:_[a-z0-9]+)*";
    static readonly Regex ValidName = new(@"\A" + Name + @"\z");

    static string[] Languages(string locales, string domain)
    {
        if (!ValidName.IsMatch(domain))
            throw new InvalidDataException($"expected a snake_case domain folder, got {domain}");
        var folder = Path.Combine(locales, domain);
        return Directory.EnumerateFiles(folder, "*.json").Select(path => Path.GetFileNameWithoutExtension(path)).ToArray();
    }

    static void CompareSets(string label, IEnumerable<string> expected, IEnumerable<string> actual)
    {
        var missing = expected.Except(actual, StringComparer.Ordinal).Order(StringComparer.Ordinal).ToArray();
        var extra = actual.Except(expected, StringComparer.Ordinal).Order(StringComparer.Ordinal).ToArray();
        if (missing.Length + extra.Length != 0)
            throw new InvalidDataException($"{label}: missing [{string.Join(", ", missing)}], unexpected [{string.Join(", ", extra)}]");
    }

    static Dictionary<string, string[]> Catalog(string locales, string domain, string language)
    {
        var file = $"{domain}/{language}.json";
        var result = new Dictionary<string, string[]>(StringComparer.Ordinal);
        try
        {
            using var json = JsonDocument.Parse(File.ReadAllText(Path.Combine(locales, file)));
            if (json.RootElement.ValueKind != JsonValueKind.Object ||
                json.RootElement.EnumerateObject().Count() != 1 ||
                !json.RootElement.TryGetProperty(domain, out var messages) ||
                messages.ValueKind != JsonValueKind.Object)
                throw new InvalidDataException($"expected exactly one object named {domain}");
            foreach (var item in messages.EnumerateObject())
            {
                if (!ValidName.IsMatch(item.Name))
                    throw new InvalidDataException($"expected a snake_case message ID: {item.Name}");
                var value = item.Value.ValueKind == JsonValueKind.String ? item.Value.GetString() : null;
                if (value == null || value.All(c => char.IsWhiteSpace(c) || char.IsControl(c)))
                    throw new InvalidDataException($"empty or invalid translation: {item.Name}");
                if (!result.TryAdd(item.Name, Slots(item.Name, value)))
                    throw new InvalidDataException($"duplicate message: {item.Name}");
            }
        }
        catch (Exception e) when (e is JsonException or InvalidDataException)
        {
            throw new InvalidDataException($"{file}: {e.Message}", e);
        }
        return result;
    }

    // Mask comments and literals before checking call sites, keeping offsets
    // intact for diagnostics. The balancing group handles nested Rust comments.
    static readonly Regex Trivia = new("""
        //[^\n]* | /\*(?>/\*(?<depth>)|\*/(?<-depth>)|(?!/\*|\*/)[\s\S])*(?(depth)(?!))\*/
        | \b(?:b|c)?r(?<hash>\#*)"[\s\S]*?"\k<hash>
        | "(?:\\[\s\S]|[^"\\])*" | '(?:\\.|[^'\\\r\n])'
        """, RegexOptions.IgnorePatternWhitespace);
    static readonly Regex Chinese = new(@"[\u3400-\u9fff]");

    static string Mask(string text)
    {
        var masked = text.ToCharArray();
        foreach (var match in Trivia.EnumerateMatches(text))
        {
            var literal = text.AsSpan(match.Index, match.Length);
            masked.AsSpan(match.Index, match.Length).Fill(' ');
            // Only direct Chinese UI literals need a distinct marker.
            if (literal[0] != '/')
                masked[match.Index] = Chinese.IsMatch(literal) ? '"' : '~';
        }
        return new string(masked);
    }

    // Skip a single test item, not the rest of the source file.
    static readonly Regex TestItem = new(
        @"#\s*\[\s*(?:cfg\s*\(\s*test\s*\)|test)\s*\]\s*(?:#\[[^\]]*\]\s*)*(?:pub(?:\([^)]*\))?\s+)?(?:mod|fn)\s+\w+[^;{]*[;{]");
    const string Widget =
        @"\.(?:label|heading|button|small_button|menu_button|small|strong|weak|hyperlink|hint_text|on_hover_text|on_disabled_hover_text|selected_text|set_title|with_title|collapsing|accessible_name)\s*\(" +
        @"|\b(?:ra2_map_)?i18n::text\s*\(" +
        @"|\b(?:RichText|Button|Label|Window|CollapsingHeader)::new\s*\(" +
        @"|\.(?<second>checkbox|toggle_value|radio|selectable_label|colored_label)\s*\(" +
        @"|\.(?<third>radio_value|selectable_value)\s*\(";
    // Macro implementations forward metavariables, e.g. key!($domain.$name).
    // Check the concrete IDs at the invocation sites instead.
    static readonly Regex Calls = new(
        @"\b(?<macro>tr|deferred|key|source)\s*!\s*[\(\[{](?!\s*\$)\s*" +
        @"(?:(?<domain>" + Name + @")\s*\.\s*(?<key>" + Name + @")(?=\s*[,)\]}]))?|" +
        Widget);
    static readonly Regex DirectLiteral = new(@"\A\s*(?:format(?:_args)?\s*!\s*[\(\[{]\s*)?""");

    // The text may follow a color constructor, indexed state, or another
    // expression containing commas. Strings and comments have been masked.
    static bool HardcodedLabel(Match widget, ReadOnlySpan<char> args)
    {
        int skip = widget.Groups["third"].Success ? 2 : widget.Groups["second"].Success ? 1 : 0;
        int depth = 0;
        for (int i = 0; i < args.Length; i++)
        {
            if (skip == 0)
                return DirectLiteral.IsMatch(args[i..]);
            switch (args[i])
            {
                case '(' or '[' or '{': depth++; break;
                case ')' or ']' or '}': if (--depth < 0) return false; break;
                case ',' when depth == 0: skip--; break;
            }
        }
        return false;
    }

    static int CheckRust(string root, HashSet<string> ids)
    {
        var used = new HashSet<string>(StringComparer.Ordinal);
        var sourceDirs = Directory.EnumerateDirectories(Path.Combine(root, "crates")).Append(root)
            .Select(dir => Path.Combine(dir, "src")).Where(Directory.Exists);
        foreach (var path in sourceDirs.SelectMany(dir => Directory.EnumerateFiles(dir, "*.rs", SearchOption.AllDirectories)).Order(StringComparer.Ordinal))
        {
            var relative = Path.GetRelativePath(root, path).Replace('\\', '/');
            if (relative.Contains("/tests/") || relative.Contains("_tests/") || relative.EndsWith("tests.rs") || relative.Contains("smoke"))
                continue;
            var text = File.ReadAllText(path);
            var code = Mask(text);
            int start = 0;
            while (start < code.Length)
            {
                var test = TestItem.Match(code, start);
                int end = test.Success ? test.Index : code.Length;
                for (var call = Calls.Match(code, start, end - start); call.Success; call = call.NextMatch())
                {
                    string Location() => $"{relative}:{1 + text.AsSpan(0, call.Index).Count('\n')}";
                    if (!call.Groups["macro"].Success)
                    {
                        if (HardcodedLabel(call, code.AsSpan()[(call.Index + call.Length)..end]))
                            throw new InvalidDataException($"{Location()}: use tr! for UI text");
                        continue;
                    }
                    if (!call.Groups["key"].Success)
                        throw new InvalidDataException($"{Location()}: expected {call.Groups["macro"].Value}!(domain.key_name)");
                    var id = $"{call.Groups["domain"].Value}.{call.Groups["key"].Value}";
                    if (!ids.Contains(id))
                        throw new InvalidDataException($"{Location()}: unknown message: {id}");
                    used.Add(id);
                }
                if (!test.Success)
                    break;
                start = test.Index + test.Length;
                int depth = code[start - 1] == '{' ? 1 : 0;
                while (depth > 0 && start < code.Length)
                    depth += code[start++] switch { '{' => 1, '}' => -1, _ => 0 };
            }
        }
        return used.Count;
    }

    static bool Identifier(string name)
    {
        // XID requires both the original identifier and its NFKC expansion to be valid.
        // Checking only the expansion would incorrectly allow circled letters/symbols.
        if (name.Length == 0)
            return false;
        foreach (var candidate in new[] { name, name.Normalize(System.Text.NormalizationForm.FormKC) })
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

    static string[] Slots(string key, string message)
    {
        var slots = new List<string>();
        for (int i = 0; i < message.Length; i++)
        {
            if (message[i] != '{')
                continue;
            int end = message.IndexOf('}', i + 1);
            // rust-i18n replaces %{name}. Plain percent signs and literal
            // braces are valid, but old {name} templates would silently leak.
            if (i == 0 || message[i - 1] != '%')
            {
                if (end >= 0 && Identifier(message[(i + 1)..end]))
                    throw new InvalidDataException($"{key}: legacy placeholder {message[i..(end + 1)]}, use %{{name}}");
                continue;
            }
            if (end < 0)
                throw new InvalidDataException($"{key}: expected '}}' before end of placeholder");
            string name = message[(i + 1)..end];
            if (!Identifier(name))
                throw new InvalidDataException($"{key}: use plain named placeholders: {message}");
            slots.Add(name);
            i = end;
        }

        return slots.Order(StringComparer.Ordinal).ToArray();
    }
}
