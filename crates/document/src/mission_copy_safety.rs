//! Shared guards for trigger copies; opaque fields must never be guessed or rewritten.
use super::{Kind, ids, schema};
use crate::document::MapDocument;
use anyhow::{Context, Result, ensure};
use std::ops::Range;

/// Match the underlying graph copier's whole-document validation scope. Its
/// dependency discovery compares type strings, so reject ambiguous spellings
/// before allocating anything rather than silently sharing a requested copy.
pub(super) fn preflight(doc: &MapDocument) -> Result<()> {
    for id in ids(doc, Kind::Trigger) {
        for (section, event) in [("Events", true), ("Actions", false)] {
            let raw = doc
                .ini_value(section, &id)
                .with_context(|| format!("{section}/{id}: 指令缺失"))?;
            rows(&raw, event).with_context(|| format!("{section}/{id}"))?;
        }
    }
    Ok(())
}

// Byte offsets are calculated on original values; no UTF-8 conversion of payload.
pub(super) fn tokens(raw: &[u8]) -> Vec<Range<usize>> {
    let mut start = 0;
    let mut result = vec![];
    for end in raw
        .iter()
        .enumerate()
        .filter_map(|(i, b)| (*b == b',').then_some(i))
        .chain(std::iter::once(raw.len()))
    {
        let value = &raw[start..end];
        let leading = value.len() - value.trim_ascii_start().len();
        result.push(start + leading..start + leading + value.trim_ascii().len());
        start = end + 1;
    }
    result
}
pub(super) fn number<T: std::str::FromStr>(raw: &[u8], range: &Range<usize>) -> Result<T> {
    std::str::from_utf8(&raw[range.clone()])
        .ok()
        .and_then(|s| s.parse().ok())
        .context("指令整数或全局变量编号无效")
}
pub(super) struct Row {
    pub(super) opcode: i32,
    pub(super) parameter_type: i32,
    pub(super) fields: Vec<Range<usize>>,
}
pub(super) fn rows(raw: &[u8], event: bool) -> Result<Vec<Row>> {
    let fields = tokens(raw);
    ensure!(fields.iter().all(|r| !r.is_empty()), "指令列表存在空字段");
    let count: usize = number(raw, &fields[0])?;
    ensure!(count <= 40, "指令列表数量超过 40");
    let mut cursor = 1;
    let mut result = vec![];
    for _ in 0..count {
        ensure!(cursor + 2 <= fields.len(), "指令列表截断");
        let opcode = number(raw, &fields[cursor])?;
        let parameter_type: i32 = number(raw, &fields[cursor + 1])?;
        ensure!(
            &raw[fields[cursor + 1].clone()] == parameter_type.to_string().as_bytes(),
            "参数类型须使用规范整数表示，以免遗漏依赖或错误重定向"
        );
        let length = if event {
            if parameter_type == 2 { 4 } else { 3 }
        } else {
            8
        };
        ensure!(cursor + length <= fields.len(), "指令列表截断");
        result.push(Row {
            opcode,
            parameter_type,
            fields: fields[cursor..cursor + length].to_vec(),
        });
        cursor += length;
    }
    ensure!(cursor == fields.len(), "指令列表存在未知尾字段");
    Ok(result)
}

pub(super) fn audit_copies(doc: &MapDocument, copies: &[(Kind, String, String)]) -> Result<()> {
    for (kind, source, target) in copies {
        if *kind != Kind::Trigger {
            continue;
        }
        for (section, event) in [("Events", true), ("Actions", false)] {
            let before = doc.ini_value(section, source).context("源指令缺失")?;
            let after = doc.ini_value(section, target).context("副本指令缺失")?;
            let old = rows(&before, event)?;
            let new = rows(&after, event)?;
            ensure!(old.len() == new.len(), "复制改变了指令数量");
            // Only schema-declared references may differ. Compare complete byte
            // buffers after undoing those specific replacements.
            let mut restored = after.clone();
            let mut allowed = vec![];
            for (old, new) in old.iter().zip(&new) {
                if let Some(op) = schema::opcode(event, old.opcode)
                    .filter(|op| op.parameter_type == old.parameter_type)
                {
                    for p in op.parameters {
                        if matches!(
                            p.kind,
                            schema::ParameterKind::Reference(
                                Kind::Team | Kind::Tag | Kind::Trigger
                            )
                        ) {
                            let a = old.fields.get(p.index).context("源引用字段缺失")?;
                            let b = new.fields.get(p.index).context("副本引用字段缺失")?;
                            allowed.push((b.clone(), before[a.clone()].to_vec()));
                        }
                    }
                }
            }
            for (range, value) in allowed.into_iter().rev() {
                restored.splice(range, value);
            }
            ensure!(
                restored == before,
                "复制会改变未知指令或非引用字节：{section}/{source}；拒绝猜写"
            );
        }
    }
    Ok(())
}
