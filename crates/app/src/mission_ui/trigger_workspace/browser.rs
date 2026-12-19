//! Revision-scoped list metadata: scrolling and filtering never decode every
//! trigger instruction again. This is presentation state, not map state.
use super::*;

pub(super) struct Entry {
    pub id: String,
    pub label: String,
    pub owner: String,
    pub search: String,
    pub issues: usize,
}

#[derive(Default)]
pub(super) struct Catalog {
    key: Option<(u64, u64, crate::i18n::Language)>,
    report: Option<Arc<AuditReport>>,
    entries: Arc<Vec<Entry>>,
}

impl Catalog {
    pub fn get(&mut self, doc: &MapDocument, report: &Arc<AuditReport>) -> Arc<Vec<Entry>> {
        let key = (
            doc.id,
            doc.edit_revision(),
            crate::i18n::selected_language(),
        );
        if self.key == Some(key)
            && self
                .report
                .as_ref()
                .is_some_and(|old| Arc::ptr_eq(old, report))
        {
            return self.entries.clone();
        }
        let mut counts = BTreeMap::<String, usize>::new();
        for diagnostic in &report.diagnostics {
            if diagnostic.issue.kind == Kind::Trigger
                && diagnostic.severity != mission::Severity::Capability
            {
                *counts
                    .entry(diagnostic.issue.id.trim().to_ascii_lowercase())
                    .or_default() += 1;
            }
        }
        self.entries = Arc::new(
            mission::ids(doc, Kind::Trigger)
                .into_iter()
                .map(|id| {
                    let header = mission::csv(&doc.ini_text("Triggers", &id));
                    let issues = counts
                        .get(&id.trim().to_ascii_lowercase())
                        .copied()
                        .unwrap_or(0);
                    let name = header.get(2).filter(|s| !s.is_empty()).unwrap_or(&id);
                    let status = if header.get(3).is_some_and(|s| s != "0") {
                        tr!(triggers.disabled)
                    } else {
                        tr!(triggers.enabled)
                    };
                    let warning = if issues > 0 {
                        format!(" · {issues} !")
                    } else {
                        String::new()
                    };
                    let owner = header.first().cloned().unwrap_or_else(|| "?".into());
                    Entry {
                        label: format!("{name}\n{id} · {owner} · {status}{warning}"),
                        search: search_text(doc, &id),
                        id,
                        owner,
                        issues,
                    }
                })
                .collect(),
        );
        self.key = Some(key);
        self.report = Some(report.clone());
        self.entries.clone()
    }
}

pub(super) fn search_text(doc: &MapDocument, id: &str) -> String {
    let mut text = format!("{id} {}", doc.ini_text("Triggers", id));
    for (section, event) in [("Events", true), ("Actions", false)] {
        if let Ok(rows) = mission::decode_list(&doc.ini_text(section, id), event) {
            for row in rows {
                for token in &row {
                    text.push(' ');
                    text.push_str(token);
                }
                if let Some(spec) = row
                    .first()
                    .and_then(|id| id.parse().ok())
                    .and_then(|id| mission::schema::opcode(event, id))
                {
                    text.push(' ');
                    text.push_str(spec.name);
                    text.push(' ');
                    text.push_str(crate::i18n::text(spec.name));
                }
            }
        }
    }
    text.to_lowercase()
}
