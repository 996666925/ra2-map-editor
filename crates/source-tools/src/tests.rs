use super::{catalog, i18n};
use std::{collections::HashSet, fs, path::Path};
use tempfile::tempdir;

const ZH: &str = r#"{"demo":{"hello":"你好 %{name} %{name} %{名前} 30% { }"}}"#;
const EN: &str = r#"{"demo":{"hello":"Hi %{名前} %{name} %{name} 30% { }"}}"#;

fn write(root: &Path, name: &str, text: &str) {
    let path = root.join(name);
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, text).unwrap();
}

fn fixture() -> tempfile::TempDir {
    let root = tempdir().unwrap();
    write(root.path(), "crates/i18n/locales/demo/zh-CN.json", ZH);
    write(root.path(), "crates/i18n/locales/demo/en.json", EN);
    write(
        root.path(),
        "crates/i18n/locales/map_tools/zh-CN.json",
        r#"{"map_tools":{"hint_2":"地图"}}"#,
    );
    write(
        root.path(),
        "crates/i18n/locales/map_tools/en.json",
        r#"{"map_tools":{"hint_2":"Map"}}"#,
    );
    root
}

fn rejects(result: anyhow::Result<()>, expected: &str) {
    let error = format!("{:#}", result.unwrap_err());
    assert!(
        error.contains(expected),
        "expected {expected:?}, got {error:?}"
    );
}

#[test]
fn catalog_structure_and_values() {
    let root = fixture();
    catalog::check(root.path()).unwrap();
    for (json, error) in [
        (r#"{"other":{}}"#, "exactly one object named demo"),
        (r#"{"other":{},"demo":{}}"#, "exactly one object named demo"),
        (r#"{"demo":{},"demo":{}}"#, "exactly one object named demo"),
        (r#"{"hello":"Hi"}"#, "exactly one object named demo"),
        (r#"{"demo":{}}"#, "missing [hello]"),
        (
            r#"{"demo":{"hello":"Hi","extra":"text"}}"#,
            "unexpected [extra]",
        ),
        (r#"{"demo":{"hello":"a","hello":"b"}}"#, "duplicate message"),
        (r#"{"demo":{"hello":"  "}}"#, "empty or invalid"),
        (r#"{"demo":{"hello":"\u001c"}}"#, "empty or invalid"),
        (r#"{"demo":{"hello":42}}"#, "empty or invalid"),
        (r#"{"demo":{"hello":{"child":"text"}}}"#, "empty or invalid"),
        (r#"{"demo":{"helloWorld":"bad"}}"#, "snake_case message ID"),
    ] {
        write(root.path(), "crates/i18n/locales/demo/en.json", json);
        rejects(catalog::check(root.path()), error);
    }
}

#[test]
fn unicode_placeholders_names_and_multiplicity() {
    let root = fixture();
    for (from, to, error) in [
        (" %{name} 30%", " 30%", "placeholders differ"),
        ("名前", "other", "placeholders differ"),
        ("%{name}", "{name}", "legacy placeholder"),
        ("%{name}", "{{name}}", "legacy placeholder"),
        ("%{name}", "%{name:03}", "plain named placeholders"),
        ("%{name}", "%{name:}", "plain named placeholders"),
        ("%{name}", "%{name!r}", "plain named placeholders"),
        ("%{name}", "%{Ⓐ}", "plain named placeholders"),
    ] {
        write(
            root.path(),
            "crates/i18n/locales/demo/en.json",
            &EN.replace(from, to),
        );
        rejects(catalog::check(root.path()), error);
    }
    write(
        root.path(),
        "crates/i18n/locales/demo/zh-CN.json",
        r#"{"demo":{"hello":"literal { and %{name"}}"#,
    );
    rejects(catalog::check(root.path()), "expected '}'");
}

#[test]
fn rejects_shadow_catalogs_and_missing_locales() {
    let root = fixture();
    let locales = root.path().join("crates/i18n/locales");
    for name in [
        "en.json",
        "demo/en.yml",
        "demo/en.yaml",
        "demo/en.toml",
        "demo/extra.en.json",
    ] {
        write(&locales, name, EN);
        rejects(
            catalog::check(root.path()),
            "expected <domain>/<locale>.json",
        );
        fs::remove_file(locales.join(name)).unwrap();
    }
    fs::create_dir(locales.join("bad-name")).unwrap();
    rejects(catalog::check(root.path()), "snake_case domain");
    fs::remove_dir(locales.join("bad-name")).unwrap();
    fs::remove_file(locales.join("map_tools/en.json")).unwrap();
    rejects(catalog::check(root.path()), "missing [en]");
    fs::copy(
        locales.join("map_tools/zh-CN.json"),
        locales.join("map_tools/en.json"),
    )
    .unwrap();
    write(&locales, "demo/ja.json", EN);
    rejects(catalog::check(root.path()), "missing [ja]");
}

#[test]
fn scans_production_calls_and_nested_macro_arguments() {
    let root = fixture();
    write(
        root.path(),
        "crates/scene/src/lib.rs",
        r###"
        // tr!("ignored")
        /* outer /* nested */ tr!(ignored.comment); */
        #[cfg(test)] mod tests { fn f() { ui.button("测试"); tr!(ignored.fixture); } }
        #[test] fn fixture() { tr!("ignored"); }
        macro_rules! pass { ($domain:ident.$name:ident) => { $crate::key!($domain.$name) }; }
        fn example() {
            let s = "tr!(ignored.example) ui.label(\"示例\")";
            let raw = r##"ui.label("示例") tr!("ignored") #"##;
            let quote = '"';
            ui.label("SHP");
            ui.label(user_text);
            ui.selectable_value(&mut mode, "地图".to_owned(), "SHP");
            ui.on_hover_text(i18n::text(schema.hint));
            ui.label(ra2_map_i18n::text(schema.label));
            json!({"text": format!("{}", ra2_map_i18n::tr!(demo.hello, name = user, 名前 = name))});
            ui.label(crate::i18n::deferred!(map_tools.hint_2,));
            key!(map_tools.hint_2);
            source!(map_tools.hint_2);
        }
    "###,
    );
    write(
        root.path(),
        "crates/scene/src/tests/cases.rs",
        "tr!(ignored.fixture);",
    );
    write(
        root.path(),
        "crates/scene/src/fixtures.rs",
        "#![cfg(test)]\nfn sample() { tr!(ignored.fixture); }",
    );
    let ids = HashSet::from(["demo.hello".into(), "map_tools.hint_2".into()]);
    assert_eq!(i18n::check(root.path(), &ids).unwrap(), 2);
    catalog::check(root.path()).unwrap();
}

#[test]
fn malformed_or_unknown_messages_report_call_site() {
    let root = fixture();
    for name in ["tr", "deferred", "key", "source"] {
        write(
            root.path(),
            "src/main.rs",
            &format!(
                "#[cfg(test)] mod tests {{}}\nfn main() {{ ra2_map_i18n::{name}!(demo.hint_2); }}"
            ),
        );
        rejects(
            catalog::check(root.path()),
            "src/main.rs:2: unknown message: demo.hint_2",
        );
    }
    for call in [
        r#"tr!("提示")"#,
        "tr!(map_tools.Hint)",
        "tr!(demo.hello.extra)",
    ] {
        write(
            root.path(),
            "src/main.rs",
            &format!("fn main() {{ {call}; }}"),
        );
        rejects(catalog::check(root.path()), "expected tr!(domain.key_name)");
    }
    for call in [
        r#"ui.selectable_value(&mut mode, tr!(demo.missing), "SHP")"#,
        "viewport.with_title(tr!(demo.missing))",
        "tr!(demo.hello, name = deferred!(demo.missing))",
    ] {
        write(
            root.path(),
            "src/main.rs",
            &format!("fn main() {{ {call}; }}"),
        );
        rejects(
            catalog::check(root.path()),
            "src/main.rs:1: unknown message",
        );
    }
    write(
        root.path(),
        "src/main.rs",
        "fn main() { viewport.with_title(tr!(map_tools.hint_2)); }",
    );
    catalog::check(root.path()).unwrap();
}

#[test]
fn detects_untranslated_widget_arguments() {
    let root = fixture();
    for call in [
        r#"ui.button("SHP").on_hover_text(format!("高度 {height}"))"#,
        r#"ui.checkbox(&mut self.visible, "显示预览")"#,
        r#"ui.selectable_value(&mut mode, Mode::Terrain, "地形")"#,
        r#"ui.checkbox(&mut flags[0], "选项")"#,
        r#"ui.colored_label(ui.visuals().error_fg_color, "失败")"#,
        r#"ui.colored_label(Color32::from_rgb(0, 10, 20), format_args!("失败 {n}"))"#,
        r#"ui.selectable_value(&mut mode, "map".to_owned(), "地图")"#,
        r##"ui.label(r#"高度"#)"##,
        r#"ui.on_hover_text(i18n::text("提示"))"#,
        r#"viewport.with_title("地图编辑器")"#,
        r#"ui.colored_label(color::<A, B>(), "颜色")"#,
        r#"egui::RichText::new("\u{5730}\u{56fe}")"#,
        r#"ui.label("地图".to_owned())"#,
        r#"wrapper!(ui.label("嵌套"))"#,
    ] {
        write(
            root.path(),
            "src/main.rs",
            &format!("fn main() {{\n{call};\n}}"),
        );
        rejects(catalog::check(root.path()), "src/main.rs:2: use tr!");
    }
}
