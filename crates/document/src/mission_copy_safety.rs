//! Shared guards for trigger copies; opaque fields must never be guessed or rewritten.
use super::{Kind, ids, schema};
use crate::document::MapDocument;
use anyhow::{Context, Result, ensure};
use ra2_map_i18n::tr;
use std::ops::Range;

/// Match the underlying graph copier's whole-document validation scope. Its
/// dependency discovery compares type strings, so reject ambiguous spellings
/// before allocating anything rather than silently sharing a requested copy.
pub(super) fn preflight(doc: &MapDocument) -> Result<()> {
    for id in ids(doc, Kind::Trigger) {
        for (section, event) in [("Events", true), ("Actions", false)] {
            let raw = doc.ini_value(section, &id).with_context(|| {
                tr!(
                    mission.section_id_missing_instruction,
                    section = section,
                    id = id
                )
            })?;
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
        .context(tr!(mission.invalid_instruction_integer_global_variable))
}
pub(super) struct Row {
    pub(super) opcode: i32,
    pub(super) parameter_type: i32,
    pub(super) fields: Vec<Range<usize>>,
}
pub(super) fn rows(raw: &[u8], event: bool) -> Result<Vec<Row>> {
    let fields = tokens(raw);
    ensure!(
        fields.iter().all(|r| !r.is_empty()),
        tr!(mission.instruction_list_contains_empty_fields)
    );
    let count: usize = number(raw, &fields[0])?;
    ensure!(
        count <= 40,
        tr!(mission.instruction_list_exceeds_40_entries)
    );
    let mut cursor = 1;
    let mut result = vec![];
    for _ in 0..count {
        ensure!(
            cursor + 2 <= fields.len(),
            tr!(mission.instruction_list_truncated)
        );
        let opcode = number(raw, &fields[cursor])?;
        let parameter_type: i32 = number(raw, &fields[cursor + 1])?;
        ensure!(
            &raw[fields[cursor + 1].clone()] == parameter_type.to_string().as_bytes(),
            tr!(mission.use_standard_integer_notation_parameter_type)
        );
        let length = if event {
            if parameter_type == 2 { 4 } else { 3 }
        } else {
            8
        };
        ensure!(
            cursor + length <= fields.len(),
            tr!(mission.instruction_list_truncated)
        );
        result.push(Row {
            opcode,
            parameter_type,
            fields: fields[cursor..cursor + length].to_vec(),
        });
        cursor += length;
    }
    ensure!(
        cursor == fields.len(),
        tr!(mission.instruction_list_contains_unknown_trailing)
    );
    Ok(result)
}

pub(super) fn audit_copies(doc: &MapDocument, copies: &[(Kind, String, String)]) -> Result<()> {
    for (kind, source, target) in copies {
        if *kind != Kind::Trigger {
            continue;
        }
        for (section, event) in [("Events", true), ("Actions", false)] {
            let before = doc
                .ini_value(section, source)
                .context(tr!(mission.missing_source_instruction))?;
            let after = doc
                .ini_value(section, target)
                .context(tr!(mission.missing_instruction_copy))?;
            let old = rows(&before, event)?;
            let new = rows(&after, event)?;
            ensure!(
                old.len() == new.len(),
                tr!(mission.copying_changed_number_instructions)
            );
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
                            let a = old
                                .fields
                                .get(p.index)
                                .context(tr!(mission.missing_source_reference_field))?;
                            let b = new
                                .fields
                                .get(p.index)
                                .context(tr!(mission.missing_reference_field_copy))?;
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
                tr!(
                    mission.copying_section_source_change_unknown,
                    section = section,
                    source = source
                )
            );
        }
    }
    Ok(())
}
