//! Shared path handling for external language toolchains.

use std::path::{Path, PathBuf};

// Normalize Windows verbatim prefixes for external tools. Keep Rust filesystem
// paths canonical and preserve non-Unicode path components.
pub(super) fn command_path(path: &Path) -> PathBuf {
    #[cfg(windows)]
    {
        use std::path::{Component, Prefix};
        let mut components = path.components();
        if let Some(Component::Prefix(prefix)) = components.next() {
            let mut result = match prefix.kind() {
                Prefix::VerbatimDisk(drive) => PathBuf::from(format!("{}:", char::from(drive))),
                Prefix::VerbatimUNC(server, share) => {
                    let mut result = PathBuf::from(r"\\");
                    result.push(server);
                    result.push(share);
                    result
                }
                _ => return path.to_owned(),
            };
            result.extend(components);
            return result;
        }
    }
    path.to_owned()
}

#[cfg(test)]
mod tests {
    #[cfg(windows)]
    use super::*;

    #[cfg(windows)]
    #[test]
    fn command_paths_support_canonical_disks_unc_and_unicode() {
        for (input, expected) in [
            (
                r"\\?\C:\扩展 project\compile.mjs",
                r"C:\扩展 project\compile.mjs",
            ),
            (
                r"\\?\UNC\server\share\project\out.wasm",
                r"\\server\share\project\out.wasm",
            ),
            (r"C:\ordinary path\out.wasm", r"C:\ordinary path\out.wasm"),
        ] {
            assert_eq!(command_path(Path::new(input)), Path::new(expected));
        }
    }
}
