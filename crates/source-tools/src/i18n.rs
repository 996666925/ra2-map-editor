use crate::{catalog::valid_name, parse_file};
use anyhow::Result;
use proc_macro2::{Ident, TokenStream, TokenTree};
use std::{collections::HashSet, fs, path::Path};
use syn::{
    Attribute, Expr, Lit, Macro, Token,
    ext::IdentExt,
    parse::{ParseStream, Parser, discouraged::Speculative},
    punctuated::Punctuated,
    visit::{self, Visit},
};
use walkdir::WalkDir;

pub fn check(root: &Path, ids: &HashSet<String>) -> Result<usize> {
    let mut dirs = vec![root.join("src")];
    for entry in fs::read_dir(root.join("crates"))? {
        dirs.push(entry?.path().join("src"));
    }
    let mut files = Vec::new();
    for dir in dirs.into_iter().filter(|dir| dir.is_dir()) {
        for entry in WalkDir::new(dir) {
            let entry = entry?;
            let relative = entry
                .path()
                .strip_prefix(root)?
                .to_string_lossy()
                .replace('\\', "/");
            if relative.ends_with(".rs")
                && !relative.contains("/tests/")
                && !relative.contains("_tests/")
                && !relative.ends_with("tests.rs")
                && !relative.contains("smoke")
            {
                files.push(relative);
            }
        }
    }
    files.sort();
    let mut used = HashSet::new();
    for path in files {
        let file = parse_file(&root.join(&path))?;
        if test_only(&file.attrs) {
            continue;
        }
        let mut scan = Scan {
            path: &path,
            ids,
            used: &mut used,
            error: None,
        };
        scan.visit_file(&file);
        if let Some(error) = scan.error {
            anyhow::bail!("{error}");
        }
    }
    Ok(used.len())
}

struct Scan<'a> {
    path: &'a str,
    ids: &'a HashSet<String>,
    used: &'a mut HashSet<String>,
    error: Option<String>,
}

fn test_only(attrs: &[Attribute]) -> bool {
    attrs.iter().any(|a| {
        a.path().is_ident("test")
            || (a.path().is_ident("cfg") && a.parse_args::<Ident>().is_ok_and(|i| i == "test"))
    })
}

type Args = Punctuated<Expr, Token![,]>;

fn chinese(expr: &Expr) -> bool {
    let contains = |c: char| ('\u{3400}'..='\u{9fff}').contains(&c);
    match expr {
        Expr::Lit(lit) => match &lit.lit {
            Lit::Str(s) => s.value().contains(contains),
            Lit::Char(c) => contains(c.value()),
            _ => false,
        },
        Expr::Paren(p) => chinese(&p.expr),
        Expr::Reference(r) => chinese(&r.expr),
        Expr::MethodCall(call) => chinese(&call.receiver),
        Expr::Macro(m)
            if m.mac
                .path
                .segments
                .last()
                .is_some_and(|s| s.ident == "format" || s.ident == "format_args") =>
        {
            m.mac
                .parse_body_with(Args::parse_terminated)
                .is_ok_and(|args| args.first().is_some_and(chinese))
        }
        _ => false,
    }
}

impl Scan<'_> {
    fn location(&self, name: &Ident) -> String {
        format!("{}:{}", self.path, name.span().start().line)
    }

    fn widget(&mut self, name: &Ident, label: Option<&Expr>) {
        if self.error.is_none() && label.is_some_and(chinese) {
            self.error = Some(format!("{}: use tr! for UI text", self.location(name)));
        }
    }

    fn message(&mut self, name: &Ident, mac: &Macro) {
        let id = mac.parse_body_with(|input: ParseStream| {
            if input.peek(Token![$]) {
                input.parse::<TokenStream>()?;
                return Ok(None); // Forwarded by macro_rules!, checked at the call site.
            }
            let domain = Ident::parse_any(input)?;
            input.parse::<Token![.]>()?;
            let key = Ident::parse_any(input)?;
            if !input.is_empty() {
                input.parse::<Token![,]>()?;
                input.parse::<TokenStream>()?;
            }
            Ok(Some((domain, key)))
        });
        let location = self.location(name);
        match id {
            Ok(Some((domain, key)))
                if valid_name(&domain.to_string()) && valid_name(&key.to_string()) =>
            {
                let id = format!("{domain}.{key}");
                if self.ids.contains(&id) {
                    self.used.insert(id);
                } else {
                    self.error = Some(format!("{location}: unknown message: {id}"));
                }
            }
            Ok(None) => (),
            _ => self.error = Some(format!("{location}: expected {name}!(domain.key_name)")),
        }
    }

    // Macro bodies can mix Rust expressions with custom syntax (e.g. json!).
    // Let syn consume each expression and descend into opaque token groups.
    fn macro_body(&mut self, input: ParseStream) -> syn::Result<()> {
        while !input.is_empty() && self.error.is_none() {
            let fork = input.fork();
            if let Ok(expr) = fork.parse::<Expr>() {
                input.advance_to(&fork);
                self.visit_expr(&expr);
            } else if let TokenTree::Group(group) = input.parse()? {
                (|nested: ParseStream| self.macro_body(nested)).parse2(group.stream())?;
            }
        }
        Ok(())
    }
}

impl<'ast> Visit<'ast> for Scan<'_> {
    fn visit_item_fn(&mut self, item: &'ast syn::ItemFn) {
        if !test_only(&item.attrs) {
            visit::visit_item_fn(self, item);
        }
    }

    fn visit_item_mod(&mut self, item: &'ast syn::ItemMod) {
        if !test_only(&item.attrs) {
            visit::visit_item_mod(self, item);
        }
    }

    fn visit_expr_method_call(&mut self, call: &'ast syn::ExprMethodCall) {
        let index = match call.method.to_string().as_str() {
            "label"
            | "heading"
            | "button"
            | "small_button"
            | "menu_button"
            | "small"
            | "strong"
            | "weak"
            | "hyperlink"
            | "hint_text"
            | "on_hover_text"
            | "on_disabled_hover_text"
            | "selected_text"
            | "set_title"
            | "with_title"
            | "collapsing"
            | "accessible_name" => Some(0),
            "checkbox" | "toggle_value" | "radio" | "selectable_label" | "colored_label" => Some(1),
            "radio_value" | "selectable_value" => Some(2),
            _ => None,
        };
        if let Some(i) = index {
            self.widget(&call.method, call.args.get(i));
        }
        visit::visit_expr_method_call(self, call);
    }

    fn visit_expr_call(&mut self, call: &'ast syn::ExprCall) {
        if let Expr::Path(func) = &*call.func {
            let mut segments = func.path.segments.iter().rev();
            if let (Some(method), Some(owner)) = (segments.next(), segments.next()) {
                match (
                    owner.ident.to_string().as_str(),
                    method.ident.to_string().as_str(),
                ) {
                    ("i18n" | "ra2_map_i18n", "text")
                    | ("RichText" | "Button" | "Label" | "Window" | "CollapsingHeader", "new") => {
                        self.widget(&owner.ident, call.args.first())
                    }
                    _ => (),
                }
            }
        }
        visit::visit_expr_call(self, call);
    }

    fn visit_macro(&mut self, mac: &'ast Macro) {
        if self.error.is_some() {
            return;
        }
        let name = &mac.path.segments.last().unwrap().ident;
        if matches!(
            name.to_string().as_str(),
            "tr" | "deferred" | "key" | "source"
        ) {
            self.message(name, mac);
        }
        if let Err(e) = mac.parse_body_with(|input: ParseStream| self.macro_body(input))
            && self.error.is_none()
        {
            self.error = Some(format!("{}: {e}", self.location(name)));
        }
    }
}
