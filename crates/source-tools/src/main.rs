//! Rust syntax analysis for the translation checker and UI command generator.
use anyhow::{Context, Result};
use clap::Parser;
use std::{fs, path::Path};

mod catalog;
mod commands;
mod i18n;
#[cfg(test)]
mod tests;

#[derive(Parser)]
enum Tool {
    /// Validate translation catalogs, placeholders and Rust UI calls.
    CheckI18n,
    /// Refresh the offline button command catalog from the pinned engine.
    UpdateUiCommands {
        /// Fail if the catalog is stale without writing changes.
        #[arg(long)]
        check: bool,
    },
}

fn parse_file(path: &Path) -> Result<syn::File> {
    let text = fs::read_to_string(path).with_context(|| path.display().to_string())?;
    syn::parse_file(&text)
        .map_err(|e| anyhow::anyhow!("{}:{}: {e}", path.display(), e.span().start().line))
}

fn main() -> Result<()> {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"))
        .ancestors()
        .nth(2)
        .unwrap();
    match Tool::parse() {
        Tool::CheckI18n => catalog::check(root),
        Tool::UpdateUiCommands { check } => commands::run(root, check),
    }
}
