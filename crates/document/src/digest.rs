//! FinalAlert-compatible footer for published maps, not editable snapshots.
use crate::raw_ini::{RawIni, base64};
use anyhow::Result;
use sha1::{Digest, Sha1};
use std::{collections::BTreeMap, sync::Arc};

/// Replace stale digests with SHA-1 of the final physical bytes before the
/// footer, as FinalAlert does. This is a legacy format checksum, not security.
///
/// Retail ReadMPFileHeader (0x006994F0) searches backwards for `[Digest]` and
/// returns at 0x00699679 if absent, before reading Basic/Name at 0x00699838.
/// A perfectly readable map without this footer therefore lists as No Name.
/// Call after all edits, including preview generation; keep recovery and
/// document snapshots lossless rather than adding this derived field there.
pub fn embed(bytes: &[u8]) -> Result<Vec<u8>> {
    let raw = RawIni::parse(Arc::from(bytes))?;
    let removed: BTreeMap<_, _> = raw
        .lines
        .iter()
        .enumerate()
        .filter(|(_, line)| line.section == "Digest")
        .map(|(index, _)| (index, None))
        .collect();
    let mut out = raw.patch(&removed, &BTreeMap::new(), &BTreeMap::new(), false);
    if !out.is_empty() && !out.ends_with(b"\n") {
        out.extend_from_slice(&raw.newline);
    }
    let hash = base64(&Sha1::digest(&out));
    out.extend_from_slice(b"[Digest]");
    out.extend_from_slice(&raw.newline);
    out.extend_from_slice(b"1=");
    out.extend_from_slice(hash.as_bytes());
    out.extend_from_slice(&raw.newline);
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn footer_matches_independent_sha1_vector() {
        let bytes = embed(b"[Basic]\r\nName=Test\r\n").unwrap();
        assert_eq!(
            bytes,
            b"[Basic]\r\nName=Test\r\n[Digest]\r\n1=Fz2nZZqXEj+G9dVlGVJMCJ9xNNc=\r\n"
        );
        assert_eq!(embed(&bytes).unwrap(), bytes);
    }

    #[test]
    fn replaces_all_old_digests_without_touching_names_encoding_or_preview() {
        let source = b"; legacy \xd6\xd0\n[Basic]\nName=Original\nName=Shadow\n[Digest]\n1=stale\n[Preview]\nSize=0,0,1,1\n[PreviewPack]\n1=keep\n[Digest]\n1=also-stale";
        let kept = b"; legacy \xd6\xd0\n[Basic]\nName=Original\nName=Shadow\n[Preview]\nSize=0,0,1,1\n[PreviewPack]\n1=keep\n";
        let bytes = embed(source).unwrap();
        assert!(bytes.starts_with(kept));
        let raw = RawIni::parse(bytes.clone().into()).unwrap();
        assert_eq!(raw.entries("Digest").count(), 1);
        assert_eq!(bytes.windows(8).filter(|w| *w == b"[Digest]").count(), 1);
        assert_eq!(embed(&bytes).unwrap(), bytes);
        let index = raw.entries("Digest").next().unwrap().0;
        assert_eq!(raw.value(index), base64(&Sha1::digest(kept)).as_bytes());
    }

    #[test]
    fn edit_recomputes_digest_and_keeps_lf_line_endings() {
        let original = embed(b"[Basic]\nName=Before").unwrap();
        let edited = embed(b"[Basic]\nName=After").unwrap();
        assert_ne!(original, edited);
        assert!(edited.starts_with(b"[Basic]\nName=After\n[Digest]\n1="));
        assert!(!edited.contains(&b'\r'));
    }
}
