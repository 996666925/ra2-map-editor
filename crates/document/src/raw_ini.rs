//! Byte-oriented physical INI editing. Unchanged lines are copied verbatim.
use anyhow::{Context, Result, ensure};
use ra2_map_i18n::tr;
use std::{collections::BTreeMap, ops::Range, sync::Arc};
pub use vera20k_core::util::base64::base64_encode as base64;

#[derive(Clone, Debug)]
pub struct Line {
    pub bytes: Range<usize>,
    pub section: String,
    pub key: Option<String>,
    pub value: Range<usize>,
}
#[derive(Clone)]
pub struct RawIni {
    pub bytes: Arc<[u8]>,
    pub lines: Vec<Line>,
    pub newline: Vec<u8>,
    // Keep physical runs in file order, including repeated section names.
    // The canvas queries small sections such as Tubes on every camera move.
    sections: BTreeMap<String, Vec<Range<usize>>>,
}

/// Codec used by a native RA2 packed-data reader. The editor keeps this
/// reader here rather than relying on the engine's map materializer so that
/// truncated/extended packed sections follow the same stop points while the
/// original bytes remain available for lossless export.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PackedCodec {
    Lzo,
    Lcw,
}

fn trim(bytes: &[u8]) -> &[u8] {
    bytes.trim_ascii()
}
impl RawIni {
    pub fn parse(bytes: Arc<[u8]>) -> Result<Self> {
        ensure!(
            !bytes.contains(&0),
            tr!(document.packed_maps_maps_containing_nul_exported)
        );
        let mut lines = Vec::new();
        let mut section = String::new();
        let mut start = 0;
        for part in bytes.split_inclusive(|b| *b == b'\n') {
            let end = start + part.len();
            let body = part.trim_ascii_end();
            let text = trim(body);
            if text.first() == Some(&b'[')
                && let Some(close) = text.iter().position(|b| *b == b']')
            {
                section = String::from_utf8(text[1..close].to_vec())
                    .context(tr!(document.sections_non_ascii_names_cannot_edited))?;
            }
            let mut key = None;
            let mut value = end..end;
            if !text.starts_with(b";")
                && !text.starts_with(b"[")
                && let Some(eq) = body.iter().position(|b| *b == b'=')
            {
                key = std::str::from_utf8(trim(&body[..eq]))
                    .ok()
                    .map(str::to_owned);
                let after = &body[eq + 1..];
                let leading = after.len() - after.trim_ascii_start().len();
                let no_comment = after
                    .split(|b| *b == b';')
                    .next()
                    .unwrap_or_default()
                    .trim_ascii_end();
                value = start + eq + 1 + leading..start + eq + 1 + no_comment.len().max(leading);
            }
            lines.push(Line {
                bytes: start..end,
                section: section.clone(),
                key,
                value,
            });
            start = end;
        }
        let newline = if bytes.windows(2).any(|w| w == b"\r\n") {
            b"\r\n".to_vec()
        } else {
            b"\n".to_vec()
        };
        let mut sections = BTreeMap::<String, Vec<Range<usize>>>::new();
        let mut first = 0;
        for run in lines.chunk_by(|a, b| a.section == b.section) {
            let end = first + run.len();
            sections
                .entry(run[0].section.clone())
                .or_default()
                .push(first..end);
            first = end;
        }
        Ok(Self {
            bytes,
            lines,
            newline,
            sections,
        })
    }
    pub fn value(&self, line: usize) -> &[u8] {
        &self.bytes[self.lines[line].value.clone()]
    }
    pub fn entries<'a>(&'a self, section: &'a str) -> impl Iterator<Item = (usize, &'a Line)> + 'a {
        self.sections
            .get(section)
            .into_iter()
            .flatten()
            .flat_map(|range| range.clone())
            .map(|index| (index, &self.lines[index]))
            .filter(|(_, line)| line.key.is_some())
    }
    pub fn packed(&self, section: &str) -> Result<Vec<u8>> {
        use vera20k_core::{rules::ini_parser::IniFile, util::base64::base64_decode};
        let ini = IniFile::from_bytes(&self.bytes)?;
        let Some(data) = ini.section(section) else {
            return Ok(vec![]);
        };
        base64_decode(&data.read_packed_text()).map_err(anyhow::Error::msg)
    }

    /// Visit native framed blocks from one packed section.
    ///
    /// The original readers consume four base64-pipe bytes for each frame
    /// header, stop on a short header/payload, and let the caller stop after
    /// its semantic sentinel. LCW's reader reserves an 8192-byte final block
    /// even when only a smaller part of the map remains; the visitor receives
    /// only the bytes within `max_output`.
    pub fn visit_packed_blocks<F>(
        &self,
        section: &str,
        max_output: usize,
        codec: PackedCodec,
        mut visit: F,
    ) -> Result<()>
    where
        F: FnMut(&[u8]) -> Result<bool>,
    {
        let encoded = self.packed_pipe_bytes(section);
        let mut cursor = 0;
        let mut total = 0usize;
        while cursor + 4 <= encoded.len() {
            let input_len = usize::from(u16::from_le_bytes([encoded[cursor], encoded[cursor + 1]]));
            let output_len = usize::from(u16::from_le_bytes([
                encoded[cursor + 2],
                encoded[cursor + 3],
            ]));
            cursor += 4;
            if input_len == 0 && output_len == 0 {
                if codec == PackedCodec::Lzo {
                    break;
                }
                continue;
            }
            let Some(end) = cursor.checked_add(input_len) else {
                break;
            };
            if end > encoded.len() {
                break;
            }
            let remaining = max_output.saturating_sub(total);
            let capacity = match codec {
                PackedCodec::Lzo => remaining,
                PackedCodec::Lcw => remaining.max(8192),
            };
            ensure!(
                output_len <= capacity,
                tr!(
                    document.unpacked_size_section_exceeds_editor_limit,
                    section = section
                )
            );
            let mut decoded = vec![0; output_len];
            let written = match codec {
                PackedCodec::Lzo => {
                    vera20k_core::util::lzo::lzo1x_decompress(&encoded[cursor..end], &mut decoded)
                        .map_err(anyhow::Error::msg)?
                }
                PackedCodec::Lcw => {
                    vera20k_core::util::lcw::lcw_decompress(&encoded[cursor..end], &mut decoded)
                        .map_err(anyhow::Error::msg)?
                }
            };
            cursor = end;
            let keep = written.min(remaining);
            decoded.truncate(keep);
            total += keep;
            if !visit(&decoded)? || total >= max_output {
                break;
            }
        }
        Ok(())
    }

    /// Decode a packed section with the native stop/short-read behavior.
    pub fn packed_native(
        &self,
        section: &str,
        max_output: usize,
        codec: PackedCodec,
    ) -> Result<Vec<u8>> {
        let mut output = Vec::new();
        self.visit_packed_blocks(section, max_output, codec, |block| {
            output.extend_from_slice(block);
            Ok(true)
        })?;
        Ok(output)
    }

    fn packed_pipe_bytes(&self, section: &str) -> Vec<u8> {
        let source: Vec<u8> = self
            .entries(section)
            .flat_map(|(line, _)| self.value(line).iter().copied())
            .collect();
        let mut decoded = Vec::with_capacity(source.len() * 3 / 4 + 3);
        for group in source.chunks(4) {
            if group.is_empty() {
                continue;
            }
            let mut bits = 0u32;
            let mut count = 0usize;
            for &byte in group {
                if byte == b'=' {
                    break;
                }
                let Some(value) = packed_sextet(byte) else {
                    continue;
                };
                bits |= u32::from(value) << (18 - 6 * count);
                count += 1;
            }
            decoded.push((bits >> 16) as u8);
            if count >= 3 {
                decoded.push((bits >> 8) as u8);
            }
            if count == 4 {
                decoded.push(bits as u8);
            }
        }
        decoded
    }

    /// Physical line replacements never touch duplicate neighbours. Section
    /// Pack readers concatenate every key's value, including nonnumeric keys.
    /// Replace all payload entries while retaining comments and other sections.
    pub fn patch(
        &self,
        records: &BTreeMap<usize, Option<Vec<u8>>>,
        packs: &BTreeMap<String, Vec<u8>>,
        append: &BTreeMap<String, Vec<(String, Vec<u8>)>>,
        invalidate: bool,
    ) -> Vec<u8> {
        let mut out = Vec::new();
        let mut emitted = std::collections::HashSet::new();
        let mut extras = BTreeMap::<String, Vec<u8>>::new();
        for (section, rows) in append {
            let extra = extras.entry(section.clone()).or_default();
            for (key, value) in rows {
                extra.extend_from_slice(key.as_bytes());
                extra.push(b'=');
                extra.extend_from_slice(value);
                extra.extend_from_slice(&self.newline);
            }
        }
        for (section, pack) in packs {
            if self.entries(section).next().is_none() {
                extras
                    .entry(section.clone())
                    .or_default()
                    .extend_from_slice(pack);
            }
        }
        let mut last = BTreeMap::new();
        for (index, line) in self.lines.iter().enumerate() {
            last.insert(line.section.clone(), index);
        }
        for (index, line) in self.lines.iter().enumerate() {
            if !(invalidate
                && matches!(line.section.as_str(), "Digest" | "Preview" | "PreviewPack"))
            {
                if let Some(pack) = packs.get(&line.section)
                    && line.key.is_some()
                {
                    if emitted.insert(line.section.clone()) {
                        out.extend_from_slice(pack);
                    }
                } else if let Some(change) = records.get(&index) {
                    if let Some(value) = change {
                        out.extend_from_slice(&self.bytes[line.bytes.start..line.value.start]);
                        out.extend_from_slice(value);
                        out.extend_from_slice(&self.bytes[line.value.end..line.bytes.end]);
                    }
                } else {
                    out.extend_from_slice(&self.bytes[line.bytes.clone()]);
                }
            }
            if last.get(&line.section) == Some(&index)
                && let Some(extra) = extras.remove(&line.section)
            {
                ensure_newline(&mut out, &self.newline);
                out.extend_from_slice(&extra);
            }
        }
        for (section, extra) in extras {
            if extra.is_empty() {
                continue;
            }
            ensure_newline(&mut out, &self.newline);
            out.extend_from_slice(format!("[{section}]").as_bytes());
            out.extend_from_slice(&self.newline);
            out.extend_from_slice(&extra);
        }
        out
    }
}
fn packed_sextet(byte: u8) -> Option<u8> {
    match byte {
        b'A'..=b'Z' => Some(byte - b'A'),
        b'a'..=b'z' => Some(byte - b'a' + 26),
        b'0'..=b'9' => Some(byte - b'0' + 52),
        b'+' => Some(62),
        b'/' => Some(63),
        _ => None,
    }
}

fn ensure_newline(out: &mut Vec<u8>, newline: &[u8]) {
    if !out.is_empty() && !out.ends_with(b"\n") {
        out.extend_from_slice(newline);
    }
}

pub fn pack_lines(bytes: &[u8], newline: &[u8]) -> Vec<u8> {
    let text = base64(bytes);
    let mut out = Vec::new();
    for (i, line) in text.as_bytes().chunks(70).enumerate() {
        out.extend_from_slice(format!("{}=", i + 1).as_bytes());
        out.extend_from_slice(line);
        out.extend_from_slice(newline);
    }
    out
}
/// Westwood Format80 chunks: literal packets plus the RLE fill opcode.
/// Frames are bounded to 8192 output bytes so all u16 lengths remain valid.
pub fn lcw_encode(bytes: &[u8]) -> Vec<u8> {
    let mut out = Vec::new();
    for block in bytes.chunks(8192) {
        let mut encoded = Vec::new();
        let mut index = 0;
        while index < block.len() {
            let run = block[index..]
                .iter()
                .take_while(|b| **b == block[index])
                .count();
            if run >= 4 {
                encoded.push(0xfe);
                encoded.extend_from_slice(&(run as u16).to_le_bytes());
                encoded.push(block[index]);
                index += run;
            } else {
                let start = index;
                index += 1;
                while index < block.len() && index - start < 63 {
                    if block[index..]
                        .iter()
                        .take(4)
                        .filter(|b| **b == block[index])
                        .count()
                        == 4
                    {
                        break;
                    }
                    index += 1;
                }
                encoded.push(0x80 | (index - start) as u8);
                encoded.extend_from_slice(&block[start..index]);
            }
        }
        encoded.push(0x80);
        out.extend_from_slice(&(encoded.len() as u16).to_le_bytes());
        out.extend_from_slice(&(block.len() as u16).to_le_bytes());
        out.extend_from_slice(&encoded);
    }
    out
}
