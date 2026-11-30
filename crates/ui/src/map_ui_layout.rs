//! Author and statically preview map-owned `[VeraUI]` parts.
use crate::i18n::tr;
use anyhow::Context;
use eframe::egui;
use ra2_map_document::document::MapDocument;
use std::collections::HashSet;

pub mod art_import;
mod art_picker;
mod canvas;
mod hierarchy;
mod inspector;
mod renderer;

use renderer::{PreviewArt, paint_part};
#[cfg(test)]
use renderer::{preview_group_children, preview_size};

const GEOMETRY_LIMIT: i32 = 8192;

const PART_TYPES: &[&str] = &["Button", "Text", "Image", "Bar", "List", "Row", "Column"];

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Draft {
    /// Source section spellings and whether they contain live fields. Empty
    /// headers from prior renames are reusable; unlisted definitions are not.
    source_sections: Vec<(String, bool)>,
    /// Names listed in `[VeraUI] Parts=`; order is draw order.
    pub roots: Vec<String>,
    /// All definitions reachable from roots, including row/column children.
    pub parts: Vec<Part>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Part {
    pub name: String,
    /// Original name retained so INI references survive in-progress renames.
    pub source_name: Option<String>,
    pub parent: Option<String>,
    pub fields: Vec<(String, String)>,
    /// Source bytes for untouched values, including legacy non-UTF8 fields.
    pub(crate) raw_fields: Vec<(String, Vec<u8>)>,
    pub children: Vec<String>,
}

impl Part {
    /// Create an unsaved component with no source bytes or hierarchy links.
    pub fn new(name: String, fields: Vec<(String, String)>) -> Self {
        Self {
            name,
            fields,
            ..Default::default()
        }
    }
}

/// Resolve only the UI schema case-insensitively; document edits otherwise keep
/// their existing exact-case semantics. Never create a shadow section or key.
struct LayoutIni {
    sections: Vec<String>,
}
impl LayoutIni {
    fn new(doc: &MapDocument) -> Self {
        Self {
            sections: doc.ini_section_names(),
        }
    }
    fn section<'a>(&'a self, name: &'a str) -> &'a str {
        self.sections
            .iter()
            .find(|section| section.eq_ignore_ascii_case(name))
            .map_or(name, String::as_str)
    }
    fn set(
        &self,
        doc: &mut MapDocument,
        section: &str,
        key: &str,
        value: Option<Vec<u8>>,
    ) -> anyhow::Result<()> {
        let section = self.section(section);
        let keys: HashSet<_> = doc
            .ini_entries(section)
            .into_iter()
            .filter(|(_, candidate, _)| candidate.eq_ignore_ascii_case(key))
            .map(|(_, key, _)| key)
            .collect();
        anyhow::ensure!(keys.len() <= 1, "界面字段大小写重复：{section}.{key}");
        doc.set_ini(
            section,
            keys.iter().next().map_or(key, String::as_str),
            value,
        )
    }
}

impl Draft {
    pub fn read(doc: &MapDocument) -> Self {
        let ini = LayoutIni::new(doc);
        let root_section = ini.section("VeraUI");
        let roots = doc
            .ini_fields(root_section)
            .into_keys()
            .find(|key| key.eq_ignore_ascii_case("Parts"))
            .and_then(|key| doc.ini_value(root_section, &key))
            .map_or_else(Vec::new, |value| names(&String::from_utf8_lossy(&value)));
        let mut parts = Vec::new();
        let mut seen = HashSet::new();
        let mut pending: Vec<_> = roots
            .iter()
            .rev()
            .cloned()
            .map(|name| (name, None))
            .collect();
        while let Some((name, parent)) = pending.pop() {
            if !seen.insert(name.to_ascii_lowercase()) {
                continue;
            }
            let raw_fields: Vec<_> = doc
                .ini_fields(ini.section(&format!("VeraUI.{name}")))
                .into_iter()
                .collect();
            let mut fields: Vec<_> = raw_fields
                .iter()
                .map(|(key, value)| (key.clone(), String::from_utf8_lossy(value).into_owned()))
                .collect();
            let kind = fields
                .iter()
                .find(|(key, _)| key.eq_ignore_ascii_case("Type"))
                .map_or("", |(_, value)| value.as_str());
            let children =
                if kind.eq_ignore_ascii_case("Row") || kind.eq_ignore_ascii_case("Column") {
                    let children = fields
                        .iter()
                        .find(|(key, _)| key.eq_ignore_ascii_case("Parts"))
                        .map_or_else(Vec::new, |(_, value)| names(value));
                    fields.retain(|(key, _)| !key.eq_ignore_ascii_case("Parts"));
                    children
                } else {
                    Vec::new()
                };
            pending.extend(
                children
                    .iter()
                    .rev()
                    .cloned()
                    .map(|child| (child, Some(name.clone()))),
            );
            parts.push(Part {
                source_name: Some(name.clone()),
                name,
                parent,
                fields,
                raw_fields,
                children,
            });
        }
        let source_sections = ini
            .sections
            .into_iter()
            .filter(|name| {
                name.eq_ignore_ascii_case("VeraUI")
                    || name
                        .get(..7)
                        .is_some_and(|prefix| prefix.eq_ignore_ascii_case("VeraUI."))
            })
            .map(|name| {
                let occupied = !doc.ini_entries(&name).is_empty();
                (name, occupied)
            })
            .collect();
        Self {
            roots,
            parts,
            source_sections,
        }
    }

    pub fn validate(&self) -> anyhow::Result<()> {
        let mut section_names = HashSet::new();
        let mut occupied_sections = HashSet::new();
        for (section, occupied) in &self.source_sections {
            if *occupied {
                occupied_sections.insert(section.to_ascii_lowercase());
            }
            anyhow::ensure!(
                section_names.insert(section.to_ascii_lowercase()),
                "界面节名大小写重复：{section}"
            );
        }
        let mut names_seen = HashSet::new();
        for part in &self.parts {
            anyhow::ensure!(
                !occupied_sections.contains(&format!("veraui.{}", part.name.to_ascii_lowercase()))
                    || part
                        .source_name
                        .as_deref()
                        .is_some_and(|source| source.eq_ignore_ascii_case(&part.name)),
                "部件名已被已有界面定义占用：{}",
                part.name
            );
            anyhow::ensure!(
                !part.name.trim().is_empty()
                    && part.name.len() <= 52
                    && part.name.is_ascii()
                    && !part.name.bytes().any(|byte| !byte.is_ascii_graphic()
                        || matches!(byte, b',' | b'[' | b']' | b';' | b'=')),
                "地图界面部件名无效"
            );
            anyhow::ensure!(
                names_seen.insert(part.name.to_ascii_lowercase()),
                "地图界面部件名重复：{}",
                part.name
            );
            let mut keys = HashSet::new();
            for (key, value) in &part.fields {
                if key.trim().is_empty() {
                    continue;
                }
                ra2_map_document::ini_edit::validate_target(
                    &format!("VeraUI.{}", part.name),
                    key.trim(),
                )?;
                anyhow::ensure!(
                    keys.insert(key.trim().to_ascii_lowercase()),
                    "部件 {} 的字段重复：{}",
                    part.name,
                    key
                );
                anyhow::ensure!(
                    !value
                        .bytes()
                        .any(|byte| matches!(byte, b'\r' | b'\n' | 0 | b';')),
                    "INI 字段不能包含换行、NUL 或分号"
                );
            }
        }

        let mut identities = HashSet::new();
        for part in &self.parts {
            anyhow::ensure!(
                identities.insert(part.name.to_ascii_lowercase()),
                "地图界面部件名重复：{}",
                part.name
            );
            if let Some(source) = &part.source_name {
                if !source.eq_ignore_ascii_case(&part.name) {
                    anyhow::ensure!(
                        identities.insert(source.to_ascii_lowercase()),
                        "部件新名称与原有引用冲突：{}",
                        part.name
                    );
                }
            }
        }
        let mut roots_seen = HashSet::new();
        for root in &self.roots {
            anyhow::ensure!(
                roots_seen.insert(root.to_ascii_lowercase()),
                "地图界面顶层部件重复：{root}"
            );
            let part = self.find_part(root);
            anyhow::ensure!(
                part.is_some_and(|part| part.parent.is_none()),
                "顶层部件不存在：{root}"
            );
        }
        for part in &self.parts {
            let kind = field(part, "Type").unwrap_or("");
            let group = kind.eq_ignore_ascii_case("Row") || kind.eq_ignore_ascii_case("Column");
            anyhow::ensure!(
                group || part.children.is_empty(),
                "只有行或列可以包含子部件：{}",
                part.name
            );
            let mut children_seen = HashSet::new();
            for child in &part.children {
                anyhow::ensure!(
                    children_seen.insert(child.to_ascii_lowercase()),
                    "部件 {} 的子部件重复：{}",
                    part.name,
                    child
                );
                let candidate = self.find_part(child);
                anyhow::ensure!(
                    candidate.is_some_and(|candidate| {
                        candidate
                            .parent
                            .as_deref()
                            .is_some_and(|parent| self.name_matches(parent, &part.name))
                    }),
                    "找不到子部件 {}：{}",
                    part.name,
                    child
                );
            }
            if let Some(parent) = &part.parent {
                anyhow::ensure!(
                    self.find_part(parent).is_some_and(|candidate| {
                        (field(candidate, "Type").is_some_and(|kind| {
                            kind.eq_ignore_ascii_case("Row") || kind.eq_ignore_ascii_case("Column")
                        })) && candidate
                            .children
                            .iter()
                            .any(|child| self.name_matches(child, &part.name))
                    }),
                    "部件 {} 的父组无效：{}",
                    part.name,
                    parent
                );
            } else {
                anyhow::ensure!(
                    roots_seen
                        .iter()
                        .any(|root| self.name_matches(root, &part.name)),
                    "部件未列入地图界面：{}",
                    part.name
                );
            }
        }
        self.validate_properties()?;
        Ok(())
    }

    fn name_matches(&self, reference: &str, current: &str) -> bool {
        self.parts.iter().any(|part| {
            (part.name.eq_ignore_ascii_case(reference)
                || part
                    .source_name
                    .as_deref()
                    .is_some_and(|source| source.eq_ignore_ascii_case(reference)))
                && part.name.eq_ignore_ascii_case(current)
        })
    }

    fn find_part(&self, reference: &str) -> Option<&Part> {
        self.parts.iter().find(|part| {
            part.name.eq_ignore_ascii_case(reference)
                || part
                    .source_name
                    .as_deref()
                    .is_some_and(|source| source.eq_ignore_ascii_case(reference))
        })
    }

    fn resolve_names(&self, names: &[String]) -> anyhow::Result<Vec<String>> {
        names
            .iter()
            .map(|name| {
                self.find_part(name)
                    .map(|part| part.name.clone())
                    .with_context(|| format!("找不到界面部件：{name}"))
            })
            .collect()
    }
    fn validate_properties(&self) -> anyhow::Result<()> {
        const HOLDS: &[&str] = &[
            "TopLeft",
            "Top",
            "TopRight",
            "Left",
            "Middle",
            "Right",
            "BottomLeft",
            "Bottom",
            "BottomRight",
        ];
        for part in &self.parts {
            let kind = field(part, "Type").unwrap_or("");
            anyhow::ensure!(
                PART_TYPES
                    .iter()
                    .any(|candidate| candidate.eq_ignore_ascii_case(kind)),
                "部件 {} 的 Type 无效",
                part.name
            );
            if let Some(hold) = field(part, "Hold") {
                anyhow::ensure!(
                    HOLDS
                        .iter()
                        .any(|candidate| candidate.eq_ignore_ascii_case(hold)),
                    "部件 {} 的 Hold 无效",
                    part.name
                );
            }
            for key in ["X", "Y", "Width", "Height", "Gap", "Rows", "Columns"] {
                if let Some(value) = field(part, key) {
                    let number = value
                        .parse::<i32>()
                        .with_context(|| format!("部件 {} 的 {key} 必须是整数", part.name))?;
                    if matches!(key, "Width" | "Height" | "Rows" | "Columns") {
                        anyhow::ensure!(number > 0, "部件 {} 的 {key} 必须大于 0", part.name);
                    }
                    if key == "Gap" {
                        anyhow::ensure!(number >= 0, "部件 {} 的 Gap 不能为负数", part.name);
                    }
                }
            }
            match kind.to_ascii_lowercase().as_str() {
                "button" => anyhow::ensure!(
                    ["Command", "Label", "Art"]
                        .iter()
                        .any(|key| field(part, key).is_some_and(|value| !value.is_empty())),
                    "按钮 {} 至少需要 Command、Label 或 Art",
                    part.name
                ),
                "text" => {
                    let value = field(part, "Value");
                    let label = field(part, "Label");
                    anyhow::ensure!(
                        value.is_some_and(|value| [
                            "Credits", "Power", "Drain", "Name", "Time", "Kills", "Losses"
                        ]
                        .iter()
                        .any(|known| known.eq_ignore_ascii_case(value)))
                            || label.is_some_and(|label| !label.is_empty()),
                        "文本 {} 需要有效的 Value 或 Label",
                        part.name
                    );
                }
                "image" => anyhow::ensure!(
                    field(part, "Art").is_some_and(|value| !value.is_empty()),
                    "图片 {} 需要 Art",
                    part.name
                ),
                "cameogrid" => anyhow::bail!("地图界面不能包含 CameoGrid：{}", part.name),
                "row" | "column" => {
                    for child_name in &part.children {
                        let Some(child) = self.parts.iter().find(|candidate| {
                            candidate.name.eq_ignore_ascii_case(child_name)
                                || candidate
                                    .source_name
                                    .as_deref()
                                    .is_some_and(|name| name.eq_ignore_ascii_case(child_name))
                        }) else {
                            anyhow::bail!("找不到子部件：{}", child_name);
                        };
                        let child_kind = field(child, "Type").unwrap_or("");
                        anyhow::ensure!(
                            ComponentKind::CHILDREN
                                .iter()
                                .any(|kind| child_kind.eq_ignore_ascii_case(kind.name())),
                            "组 {} 只能包含按钮、文本、图片、状态条或列表",
                            part.name
                        );
                    }
                }
                _ => {}
            }
        }
        Ok(())
    }
    /// Apply all layout edits as one map-history transaction.
    pub fn apply(&self, original: &Self, doc: &mut MapDocument) -> anyhow::Result<()> {
        self.validate()?;
        let ini = LayoutIni::new(doc);
        doc.atomic(|doc| {
            let roots = self.resolve_names(&self.roots)?.join(",");
            ini.set(
                doc,
                "VeraUI",
                "Parts",
                (!roots.is_empty()).then(|| roots.into_bytes()),
            )?;

            for old in &original.parts {
                let source_name = old.source_name.as_deref().unwrap_or(&old.name);
                let section = format!("VeraUI.{source_name}");
                let current = self.parts.iter().find(|part| {
                    part.source_name
                        .as_deref()
                        .is_some_and(|name| name.eq_ignore_ascii_case(source_name))
                        || (part.source_name.is_none() && part.name.eq_ignore_ascii_case(&old.name))
                });
                let Some(current) = current else {
                    for (_, key, _) in doc.ini_entries(ini.section(&section)) {
                        ini.set(doc, &section, &key, None)?;
                    }
                    continue;
                };
                if !current.name.eq_ignore_ascii_case(source_name) {
                    for (_, key, _) in doc.ini_entries(ini.section(&section)) {
                        ini.set(doc, &section, &key, None)?;
                    }
                    continue;
                }
                for (key, _) in &old.fields {
                    if !current
                        .fields
                        .iter()
                        .any(|(new_key, _)| new_key.eq_ignore_ascii_case(key))
                    {
                        ini.set(doc, &section, key, None)?;
                    }
                }
            }

            for part in &self.parts {
                let section = format!("VeraUI.{}", part.name);
                for (key, value) in &part.fields {
                    if key.trim().is_empty() {
                        continue;
                    }
                    let bytes = part
                        .raw_fields
                        .iter()
                        .find(|(old_key, bytes)| {
                            old_key.eq_ignore_ascii_case(key)
                                && String::from_utf8_lossy(bytes).as_ref() == value
                        })
                        .map_or_else(|| value.as_bytes().to_vec(), |(_, bytes)| bytes.clone());
                    ini.set(doc, &section, key.trim(), Some(bytes))?;
                }
                if !part.children.is_empty() {
                    ini.set(
                        doc,
                        &section,
                        "Parts",
                        Some(self.resolve_names(&part.children)?.join(",").into_bytes()),
                    )?;
                } else if field(part, "Type").is_some_and(|kind| {
                    kind.eq_ignore_ascii_case("Row") || kind.eq_ignore_ascii_case("Column")
                }) {
                    ini.set(doc, &section, "Parts", None)?;
                } else if original.parts.iter().any(|old| {
                    old.source_name.as_deref().is_some_and(|source| {
                        source
                            .eq_ignore_ascii_case(part.source_name.as_deref().unwrap_or(&part.name))
                            && !old.children.is_empty()
                    })
                }) {
                    ini.set(doc, &section, "Parts", None)?;
                }
            }
            Ok(())
        })
    }
}

fn names(value: &str) -> Vec<String> {
    value
        .split(',')
        .map(str::trim)
        .filter(|name| !name.is_empty())
        .map(str::to_owned)
        .collect()
}

#[derive(Clone, Copy)]
enum ComponentKind {
    Button,
    Text,
    Image,
    Bar,
    List,
    Row,
    Column,
}
impl ComponentKind {
    const ALL: [Self; 7] = [
        Self::Button,
        Self::Text,
        Self::Image,
        Self::Bar,
        Self::List,
        Self::Row,
        Self::Column,
    ];
    const CHILDREN: [Self; 5] = [Self::Button, Self::Text, Self::Image, Self::Bar, Self::List];
    fn name(self) -> &'static str {
        match self {
            Self::Button => "Button",
            Self::Text => "Text",
            Self::Image => "Image",
            Self::Bar => "Bar",
            Self::List => "List",
            Self::Row => "Row",
            Self::Column => "Column",
        }
    }
}
#[derive(Clone, Copy)]
enum Action {
    AddRoot(ComponentKind),
    AddChild(usize, ComponentKind),
    Move(usize, isize),
    Duplicate(usize),
    Remove(usize),
    ExpandAll(bool),
}
const SELECTED_PART_ID: &str = "map-interface-selected-part";
const COMPONENT_FILTER_ID: &str = "map-interface-component-filter";
const PREVIEW_GRID_ID: &str = "map-interface-preview-grid";
const PREVIEW_SNAP_ID: &str = "map-interface-preview-snap";
const PREVIEW_GRID_STEP_ID: &str = "map-interface-preview-grid-step";
const PREVIEW_SIZE_ID: &str = "map-interface-preview-size";
const PREVIEW_ZOOM_ID: &str = "map-interface-preview-zoom";
const PREVIEW_PAN_ID: &str = "map-interface-preview-pan";
const TREE_EXPANDED_ID: &str = "map-interface-tree-expanded";
fn selected_part(ctx: &egui::Context) -> Option<usize> {
    ctx.data(|data| data.get_temp::<usize>(egui::Id::unique(SELECTED_PART_ID)))
}
fn set_selected_part(ctx: &egui::Context, selected: Option<usize>) {
    ctx.data_mut(|data| {
        let id = egui::Id::unique(SELECTED_PART_ID);
        if let Some(selected) = selected {
            data.insert_temp(id, selected);
        } else {
            data.remove::<usize>(id);
        }
    });
}

pub fn modal_open(ctx: &egui::Context) -> bool {
    ctx.memory(|memory| memory.top_modal_layer().is_some())
}

pub fn reconcile_selection(ctx: &egui::Context, draft: &Draft) {
    if let Some(index) = selected_part(ctx) {
        set_selected_part(
            ctx,
            (!draft.parts.is_empty()).then(|| index.min(draft.parts.len() - 1)),
        );
    }
}

pub fn restore_selection(ctx: &egui::Context, previous: &Draft, current: &Draft) {
    if let Some(part) = selected_part(ctx).and_then(|index| previous.parts.get(index))
        && let Some(index) = find_part_index(current, &part.name).or_else(|| {
            part.source_name
                .as_deref()
                .and_then(|name| find_part_index(current, name))
        })
    {
        set_selected_part(ctx, Some(index));
    } else {
        reconcile_selection(ctx, current);
    }
}

pub fn show_components(ui: &mut egui::Ui, draft: &mut Draft) -> bool {
    hierarchy::show(ui, draft)
}

fn find_part_index(draft: &Draft, name: &str) -> Option<usize> {
    draft.parts.iter().position(|part| {
        part.name.eq_ignore_ascii_case(name)
            || part
                .source_name
                .as_deref()
                .is_some_and(|source| source.eq_ignore_ascii_case(name))
    })
}

#[cfg(test)]
fn branch_matches(draft: &Draft, index: usize, filter: &str, depth: usize) -> bool {
    if filter.is_empty() {
        return true;
    }
    if depth > 16 {
        return false;
    }
    let Some(part) = draft.parts.get(index) else {
        return false;
    };
    let needle = filter.to_ascii_lowercase();
    if part.name.to_ascii_lowercase().contains(&needle)
        || field(part, "Type")
            .unwrap_or("")
            .to_ascii_lowercase()
            .contains(&needle)
    {
        return true;
    }
    part.children
        .iter()
        .filter_map(|child| find_part_index(draft, child))
        .any(|child| branch_matches(draft, child, filter, depth + 1))
}

fn sibling_order_mut(draft: &mut Draft, index: usize) -> Option<&mut Vec<String>> {
    let parent = draft.parts.get(index)?.parent.clone();
    if let Some(parent) = parent {
        draft
            .parts
            .iter_mut()
            .find(|part| {
                part.name.eq_ignore_ascii_case(&parent)
                    || part
                        .source_name
                        .as_deref()
                        .is_some_and(|source| source.eq_ignore_ascii_case(&parent))
            })
            .map(|part| &mut part.children)
    } else {
        Some(&mut draft.roots)
    }
}
fn sibling_index(order: &[String], part: &Part) -> Option<usize> {
    order.iter().position(|name| {
        name.eq_ignore_ascii_case(&part.name)
            || part
                .source_name
                .as_deref()
                .is_some_and(|source| name.eq_ignore_ascii_case(source))
    })
}
fn sibling_at(draft: &Draft, index: usize, offset: isize) -> Option<usize> {
    let part = draft.parts.get(index)?;
    let order = if let Some(parent) = part.parent.as_deref() {
        draft
            .parts
            .iter()
            .find(|p| {
                p.name.eq_ignore_ascii_case(parent)
                    || p.source_name
                        .as_deref()
                        .is_some_and(|s| s.eq_ignore_ascii_case(parent))
            })?
            .children
            .as_slice()
    } else {
        draft.roots.as_slice()
    };
    let sibling = order.get(sibling_index(order, part)?.checked_add_signed(offset)?)?;
    draft.parts.iter().position(|p| {
        p.name.eq_ignore_ascii_case(sibling)
            || p.source_name
                .as_deref()
                .is_some_and(|s| s.eq_ignore_ascii_case(sibling))
    })
}
fn previous_sibling(draft: &Draft, index: usize) -> Option<usize> {
    sibling_at(draft, index, -1)
}
fn next_sibling(draft: &Draft, index: usize) -> Option<usize> {
    sibling_at(draft, index, 1)
}
fn move_sibling(draft: &mut Draft, index: usize, offset: isize) -> Option<usize> {
    let part = draft.parts.get(index)?;
    let name = part.name.clone();
    let source = part.source_name.clone();
    let order = sibling_order_mut(draft, index)?;
    let position = order.iter().position(|item| {
        item.eq_ignore_ascii_case(&name)
            || source
                .as_deref()
                .is_some_and(|source| item.eq_ignore_ascii_case(source))
    })?;
    let destination = position.checked_add_signed(offset)?;
    if destination >= order.len() {
        return None;
    }
    order.swap(position, destination);
    reorder_parts(draft);
    draft
        .parts
        .iter()
        .position(|part| part.name.eq_ignore_ascii_case(&name))
}
fn add_part(draft: &mut Draft, parent: Option<usize>, kind: ComponentKind) -> usize {
    let name = next_name(draft);
    let parent_name = parent.and_then(|index| draft.parts.get(index)).map(|part| {
        part.source_name
            .clone()
            .unwrap_or_else(|| part.name.clone())
    });
    let mut fields = vec![("Type".into(), kind.name().into())];
    match kind {
        ComponentKind::Button => fields.push(("Label".into(), "新按钮".into())),
        ComponentKind::Text => fields.push(("Label".into(), "新文本".into())),
        _ => {}
    }
    draft.parts.push(Part {
        parent: parent_name.clone(),
        ..Part::new(name.clone(), fields)
    });
    if let Some(parent_name) = parent_name {
        if let Some(parent) = draft.parts.iter_mut().find(|part| {
            part.name.eq_ignore_ascii_case(&parent_name)
                || part
                    .source_name
                    .as_deref()
                    .is_some_and(|source| source.eq_ignore_ascii_case(&parent_name))
        }) {
            parent.children.push(name.clone());
        }
    } else {
        draft.roots.push(name.clone());
    }
    reorder_parts(draft);
    draft
        .parts
        .iter()
        .position(|part| part.name.eq_ignore_ascii_case(&name))
        .unwrap_or(0)
}
fn reorder_parts(draft: &mut Draft) {
    let mut ordered = Vec::with_capacity(draft.parts.len());
    let mut seen = HashSet::new();
    let mut pending: Vec<_> = draft.roots.iter().rev().cloned().collect();
    while let Some(name) = pending.pop() {
        let Some(index) = find_part_index(draft, &name) else {
            continue;
        };
        let part = &draft.parts[index];
        if !seen.insert(part.name.to_ascii_lowercase()) {
            continue;
        }
        pending.extend(part.children.iter().rev().cloned());
        ordered.push(part.clone());
    }
    for part in &draft.parts {
        if seen.insert(part.name.to_ascii_lowercase()) {
            ordered.push(part.clone());
        }
    }
    draft.parts = ordered;
}

pub fn show_properties(
    ui: &mut egui::Ui,
    draft: &mut Draft,
    resources: Option<&ra2_map_assets::mission_resources::MissionResources>,
) -> bool {
    inspector::show(ui, draft, resources)
}

fn next_name(draft: &Draft) -> String {
    let mut suffix = 1;
    loop {
        let candidate = format!("Part{suffix}");
        if !draft.source_sections.iter().any(|(section, occupied)| {
            *occupied && section.eq_ignore_ascii_case(&format!("VeraUI.{candidate}"))
        }) && !draft.parts.iter().any(|part| {
            part.name.eq_ignore_ascii_case(&candidate)
                || part
                    .source_name
                    .as_deref()
                    .is_some_and(|source| source.eq_ignore_ascii_case(&candidate))
        }) {
            return candidate;
        }
        suffix += 1;
    }
}

fn duplicate_part(draft: &mut Draft, index: usize) -> Option<usize> {
    let source = draft.parts.get(index)?.clone();
    let mut pending = vec![(index, 0)];
    let mut seen = HashSet::new();
    while let Some((at, depth)) = pending.pop() {
        if depth > 16 || !seen.insert(at) {
            return None;
        }
        for child in &draft.parts[at].children {
            pending.push((find_part_index(draft, child)?, depth + 1));
        }
    }
    fn clone_branch(
        draft: &mut Draft,
        original_name: &str,
        parent: Option<String>,
    ) -> Option<String> {
        let original = draft
            .parts
            .iter()
            .find(|part| {
                part.name.eq_ignore_ascii_case(original_name)
                    || part
                        .source_name
                        .as_deref()
                        .is_some_and(|source| source.eq_ignore_ascii_case(original_name))
            })?
            .clone();
        let name = next_name(draft);
        let children = original.children.clone();
        draft.parts.push(Part {
            name: name.clone(),
            source_name: None,
            parent,
            fields: original.fields,
            raw_fields: original.raw_fields,
            children: Vec::new(),
        });
        let child_names = children
            .into_iter()
            .filter_map(|child| clone_branch(draft, &child, Some(name.clone())))
            .collect::<Vec<_>>();
        if let Some(clone) = draft.parts.iter_mut().find(|part| part.name == name) {
            clone.children = child_names;
        }
        Some(name)
    }

    let parent = source.parent.clone();
    let new_root = clone_branch(draft, &source.name, parent.clone())?;
    if let Some(parent_name) = parent {
        if let Some(parent) = draft.parts.iter_mut().find(|part| {
            part.name.eq_ignore_ascii_case(&parent_name)
                || part
                    .source_name
                    .as_deref()
                    .is_some_and(|source| source.eq_ignore_ascii_case(&parent_name))
        }) {
            let position = sibling_index(&parent.children, &source).map(|position| position + 1);
            if let Some(position) = position {
                parent.children.insert(position, new_root.clone());
            } else {
                parent.children.push(new_root.clone());
            }
        }
    } else {
        let position = sibling_index(&draft.roots, &source).map(|position| position + 1);
        if let Some(position) = position {
            draft.roots.insert(position, new_root.clone());
        } else {
            draft.roots.push(new_root.clone());
        }
    }
    reorder_parts(draft);
    draft.parts.iter().position(|part| part.name == new_root)
}

fn remove_part(draft: &mut Draft, index: usize) {
    if index >= draft.parts.len() {
        return;
    }
    // Imported invalid hierarchies must remain removable. Traverse each source
    // node at most once, then remove links without relying on shifting indices.
    let mut pending = vec![index];
    let mut seen = HashSet::new();
    let mut removed = HashSet::new();
    while let Some(at) = pending.pop() {
        if !seen.insert(at) {
            continue;
        }
        let part = &draft.parts[at];
        removed.insert(part.name.to_ascii_lowercase());
        if let Some(source) = &part.source_name {
            removed.insert(source.to_ascii_lowercase());
        }
        for child in &part.children {
            if let Some(child) = find_part_index(draft, child) {
                pending.push(child);
            }
        }
    }
    draft
        .parts
        .retain(|part| !removed.contains(&part.name.to_ascii_lowercase()));
    for part in &mut draft.parts {
        part.children
            .retain(|child| !removed.contains(&child.to_ascii_lowercase()));
    }
    draft
        .roots
        .retain(|root| !removed.contains(&root.to_ascii_lowercase()));
}
fn field_mut_or_insert<'a>(part: &'a mut Part, key: &str, default: &str) -> &'a mut String {
    let index = part
        .fields
        .iter()
        .position(|(name, _)| name.eq_ignore_ascii_case(key));
    let index = index.unwrap_or_else(|| {
        part.fields.push((key.to_owned(), default.to_owned()));
        part.fields.len() - 1
    });
    &mut part.fields[index].1
}

fn field<'a>(part: &'a Part, key: &str) -> Option<&'a str> {
    part.fields
        .iter()
        .find(|(name, _)| name.eq_ignore_ascii_case(key))
        .map(|(_, value)| value.as_str())
}

pub fn show_preview(
    ui: &mut egui::Ui,
    draft: &mut Draft,
    resources: Option<&ra2_map_assets::mission_resources::MissionResources>,
) -> bool {
    canvas::show(ui, draft, resources);
    renderer::preview_gesture_active(ui.ctx())
}

pub fn begin_session(ctx: &egui::Context, document_id: u64) {
    let id = egui::Id::unique("map-interface-document");
    if ctx.data(|data| data.get_temp::<u64>(id)) != Some(document_id) {
        set_selected_part(ctx, None);
        ctx.data_mut(|data| {
            data.insert_temp(id, document_id);
            data.remove::<String>(egui::Id::unique(COMPONENT_FILTER_ID));
            data.remove::<f32>(egui::Id::unique(PREVIEW_ZOOM_ID));
            data.remove::<egui::Vec2>(egui::Id::unique(PREVIEW_PAN_ID));
            data.remove::<bool>(egui::Id::unique("map-interface-preview-only"));
        });
    }
}

fn preview_zoom_pan(
    center: egui::Pos2,
    pointer: egui::Pos2,
    pan: egui::Vec2,
    old_zoom: f32,
    new_zoom: f32,
) -> egui::Vec2 {
    let ratio = new_zoom / old_zoom.max(f32::EPSILON);
    pointer - center - (pointer - center - pan) * ratio
}

fn clamp_preview_pan(
    pan: egui::Vec2,
    bounds: egui::Rect,
    width: f32,
    height: f32,
    fit_scale: f32,
    zoom: f32,
) -> egui::Vec2 {
    let overflow_x = ((width * fit_scale * zoom - bounds.width()) * 0.5).max(0.0);
    let overflow_y = ((height * fit_scale * zoom - bounds.height()) * 0.5).max(0.0);
    egui::vec2(
        pan.x.clamp(-overflow_x, overflow_x),
        pan.y.clamp(-overflow_y, overflow_y),
    )
}

fn snap_to_grid(value: f32, step: f32) -> f32 {
    if step.is_finite() && step > 0.0 {
        (value / step).round() * step
    } else {
        value.round()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ra2_map_document::{document::MapDocument, source::SourceMap};

    #[test]
    fn preview_groups_use_child_sizes_gaps_and_wrap_width() {
        let draft = Draft {
            source_sections: Vec::new(),
            roots: vec!["Row".into()],
            parts: vec![
                Part {
                    name: "Row".into(),
                    source_name: None,
                    parent: None,
                    fields: vec![
                        ("Type".into(), "Row".into()),
                        ("Width".into(), "90".into()),
                        ("Gap".into(), "4".into()),
                    ],
                    children: vec!["A".into(), "B".into(), "C".into()],
                    raw_fields: Vec::new(),
                },
                Part {
                    name: "A".into(),
                    source_name: None,
                    parent: Some("Row".into()),
                    fields: vec![
                        ("Type".into(), "Text".into()),
                        ("Width".into(), "40".into()),
                        ("Height".into(), "12".into()),
                    ],
                    children: Vec::new(),
                    raw_fields: Vec::new(),
                },
                Part {
                    name: "B".into(),
                    source_name: None,
                    parent: Some("Row".into()),
                    fields: vec![
                        ("Type".into(), "Button".into()),
                        ("Width".into(), "40".into()),
                        ("Height".into(), "12".into()),
                    ],
                    children: Vec::new(),
                    raw_fields: Vec::new(),
                },
                Part {
                    name: "C".into(),
                    source_name: None,
                    parent: Some("Row".into()),
                    fields: vec![
                        ("Type".into(), "Text".into()),
                        ("Width".into(), "50".into()),
                        ("Height".into(), "12".into()),
                    ],
                    children: Vec::new(),
                    raw_fields: Vec::new(),
                },
            ],
        };
        let (children, extent) = preview_group_children(&draft, 0, 0);
        assert_eq!(extent, egui::vec2(84.0, 28.0));
        assert_eq!(preview_size(&draft, 0, 0), egui::vec2(90.0, 28.0));
        assert_eq!(
            children[0].1,
            egui::Rect::from_min_size(egui::pos2(0.0, 0.0), egui::vec2(40.0, 12.0))
        );
        assert_eq!(
            children[1].1,
            egui::Rect::from_min_size(egui::pos2(44.0, 0.0), egui::vec2(40.0, 12.0))
        );
        assert_eq!(
            children[2].1,
            egui::Rect::from_min_size(egui::pos2(0.0, 16.0), egui::vec2(50.0, 12.0))
        );
    }

    #[test]
    fn hierarchy_filter_keeps_matching_nested_components_visible() {
        let draft = Draft {
            source_sections: Vec::new(),
            roots: vec!["Status".into()],
            parts: vec![
                Part {
                    name: "Status".into(),
                    source_name: None,
                    parent: None,
                    fields: vec![("Type".into(), "Column".into())],
                    children: vec!["Economy".into(), "Score".into()],
                    raw_fields: Vec::new(),
                },
                Part {
                    name: "Economy".into(),
                    source_name: None,
                    parent: Some("Status".into()),
                    fields: vec![("Type".into(), "Row".into())],
                    children: vec!["Credits".into()],
                    raw_fields: Vec::new(),
                },
                Part {
                    name: "Credits".into(),
                    source_name: None,
                    parent: Some("Economy".into()),
                    fields: vec![("Type".into(), "Text".into())],
                    children: Vec::new(),
                    raw_fields: Vec::new(),
                },
                Part {
                    name: "Score".into(),
                    source_name: None,
                    parent: Some("Status".into()),
                    fields: vec![("Type".into(), "Text".into())],
                    children: Vec::new(),
                    raw_fields: Vec::new(),
                },
            ],
        };

        assert!(branch_matches(&draft, 0, "credits", 0));
        assert!(branch_matches(&draft, 1, "CREDITS", 0));
        assert!(!branch_matches(&draft, 3, "credits", 0));
        assert!(branch_matches(&draft, 0, "", 0));
    }

    #[test]
    fn duplicating_a_component_clones_its_subtree_and_inserts_after_the_source() {
        let mut draft = Draft {
            source_sections: Vec::new(),
            roots: vec!["Panel".into(), "Other".into()],
            parts: vec![
                Part {
                    name: "Panel".into(),
                    source_name: None,
                    parent: None,
                    fields: vec![("Type".into(), "Column".into())],
                    children: vec!["Play".into()],
                    raw_fields: Vec::new(),
                },
                Part {
                    name: "Play".into(),
                    source_name: None,
                    parent: Some("Panel".into()),
                    fields: vec![
                        ("Type".into(), "Button".into()),
                        ("Label".into(), "Play".into()),
                    ],
                    children: Vec::new(),
                    raw_fields: Vec::new(),
                },
                Part {
                    name: "Other".into(),
                    source_name: None,
                    parent: None,
                    fields: vec![
                        ("Type".into(), "Text".into()),
                        ("Label".into(), "Other".into()),
                    ],
                    children: Vec::new(),
                    raw_fields: Vec::new(),
                },
            ],
        };

        let copy = duplicate_part(&mut draft, 0).expect("duplicate root");
        assert_eq!(draft.roots, ["Panel", "Part1", "Other"]);
        assert_eq!(draft.parts[copy].name, "Part1");
        assert_eq!(draft.parts[copy].children, ["Part2"]);
        let cloned_child = find_part_index(&draft, "Part2").unwrap();
        assert_eq!(draft.parts[cloned_child].parent.as_deref(), Some("Part1"));
        assert_eq!(field(&draft.parts[cloned_child], "Label"), Some("Play"));
        assert!(draft.validate().is_ok());
    }

    #[test]
    fn preview_zoom_keeps_pointer_anchor_and_clamps_pan_to_screen_edges() {
        let center = egui::pos2(500.0, 400.0);
        let pointer = egui::pos2(300.0, 250.0);
        let pan = preview_zoom_pan(center, pointer, egui::Vec2::ZERO, 1.0, 2.0);
        let content_point = center + pan + (pointer - center) * 2.0;
        assert_eq!(content_point, pointer);

        let bounds = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(100.0, 100.0));
        assert_eq!(
            clamp_preview_pan(egui::vec2(999.0, -999.0), bounds, 100.0, 100.0, 1.0, 2.0),
            egui::vec2(50.0, -50.0)
        );
        assert_eq!(
            clamp_preview_pan(egui::vec2(20.0, -20.0), bounds, 100.0, 100.0, 1.0, 1.0),
            egui::Vec2::ZERO
        );
    }

    #[test]
    fn preview_grid_snapping_and_anchor_aware_resize_are_predictable() {
        assert_eq!(snap_to_grid(11.0, 8.0), 8.0);
        assert_eq!(snap_to_grid(12.1, 8.0), 16.0);
        assert_eq!(snap_to_grid(-12.1, 8.0), -16.0);
        assert_eq!(snap_to_grid(12.1, 0.0), 12.0);
    }

    fn document() -> MapDocument {
        let bytes = ra2_map_document::new_map::NewMapOptions {
            width: 40,
            height: 25,
            ..Default::default()
        }
        .bytes()
        .unwrap();
        let source = SourceMap::parse("ui.map".into(), "test".into(), bytes)
            .unwrap()
            .0;
        MapDocument::new(source.edit_base.unwrap())
    }

    #[test]
    fn preview_canvas_zoom_pan_and_fit_controls_work_in_compact_layout() {
        use egui_kittest::kittest::Queryable as _;

        let mut harness = egui_kittest::Harness::<Draft>::builder()
            .with_context_setup(|ctx| {
                crate::ui_theme::install(ctx);
                ctx.add_font_provider(std::sync::Arc::new(
                    egui_system_font_provider::SystemFontProvider::new(),
                ));
            })
            .with_accessibility_check(false)
            .with_size([420.0, 500.0])
            .build_ui_state(
                |ui, draft| {
                    show_preview(ui, draft, None);
                },
                Draft::default(),
            );
        harness.run();

        let canvas_center = egui::pos2(210.0, 300.0);
        harness.hover_at(canvas_center);
        harness.run();
        harness.event(egui::Event::MouseWheel {
            unit: egui::MouseWheelUnit::Point,
            delta: egui::vec2(0.0, 120.0),
            phase: egui::TouchPhase::Move,
            source: egui::MouseWheelSource::Wheel,
            modifiers: egui::Modifiers::NONE,
        });
        harness.run();
        let zoom = harness
            .ctx
            .data(|data| data.get_temp::<f32>(egui::Id::unique(PREVIEW_ZOOM_ID)))
            .unwrap();
        assert!(zoom > 1.0);

        harness.ctx.data_mut(|data| {
            data.insert_temp(egui::Id::unique(PREVIEW_ZOOM_ID), 2.0_f32);
            data.insert_temp(egui::Id::unique(PREVIEW_PAN_ID), egui::Vec2::ZERO);
        });
        harness.run();
        harness.hover_at(canvas_center);
        harness.run();
        harness.event(egui::Event::PointerButton {
            pos: canvas_center,
            button: egui::PointerButton::Middle,
            pressed: true,
            modifiers: egui::Modifiers::NONE,
        });
        harness.run();
        let pan_to = canvas_center + egui::vec2(48.0, 32.0);
        harness.hover_at(pan_to);
        harness.run();
        harness.event(egui::Event::PointerButton {
            pos: pan_to,
            button: egui::PointerButton::Middle,
            pressed: false,
            modifiers: egui::Modifiers::NONE,
        });
        harness.run();
        let pan = harness
            .ctx
            .data(|data| data.get_temp::<egui::Vec2>(egui::Id::unique(PREVIEW_PAN_ID)))
            .unwrap();
        assert_eq!(pan, egui::vec2(48.0, 32.0));

        harness.get_by_label("适合窗口").click();
        harness.run();
        assert_eq!(
            harness
                .ctx
                .data(|data| data.get_temp::<f32>(egui::Id::unique(PREVIEW_ZOOM_ID))),
            Some(1.0)
        );
        assert_eq!(
            harness
                .ctx
                .data(|data| data.get_temp::<egui::Vec2>(egui::Id::unique(PREVIEW_PAN_ID))),
            Some(egui::Vec2::ZERO)
        );
    }

    #[test]
    fn preview_arrow_keys_nudge_selected_component_in_logical_pixels() {
        let draft = Draft {
            source_sections: Vec::new(),
            roots: vec!["Score".into()],
            parts: vec![Part {
                name: "Score".into(),
                source_name: None,
                parent: None,
                fields: vec![
                    ("Type".into(), "Text".into()),
                    ("Label".into(), "Kills".into()),
                ],
                children: Vec::new(),
                raw_fields: Vec::new(),
            }],
        };
        let mut harness = egui_kittest::Harness::<Draft>::builder()
            .with_context_setup(|ctx| {
                crate::ui_theme::install(ctx);
                ctx.add_font_provider(std::sync::Arc::new(
                    egui_system_font_provider::SystemFontProvider::new(),
                ));
            })
            .with_accessibility_check(false)
            .with_size([1000.0, 760.0])
            .build_ui_state(
                |ui, draft| {
                    show_preview(ui, draft, None);
                },
                draft,
            );
        harness.run();
        set_selected_part(&harness.ctx, Some(0));
        harness.hover_at(egui::pos2(500.0, 400.0));
        harness.run();
        harness.key_press(egui::Key::ArrowRight);
        harness.run();
        assert_eq!(field(&harness.state().parts[0], "X"), Some("1"));
        harness.key_press_modifiers(egui::Modifiers::SHIFT, egui::Key::ArrowDown);
        harness.run();
        assert_eq!(field(&harness.state().parts[0], "Y"), Some("8"));
    }

    #[test]
    fn map_parts_roundtrip_through_one_undoable_ini_edit() {
        let mut doc = document();
        let empty = Draft::read(&doc);
        let draft = Draft {
            source_sections: Vec::new(),
            roots: vec!["Shop".into()],
            parts: vec![
                Part {
                    name: "Shop".into(),
                    source_name: None,
                    parent: None,
                    fields: vec![
                        ("Type".into(), "Row".into()),
                        ("Hold".into(), "Bottom".into()),
                    ],
                    children: vec!["Buy".into(), "Sell".into()],
                    raw_fields: Vec::new(),
                },
                Part {
                    name: "Buy".into(),
                    source_name: None,
                    parent: Some("Shop".into()),
                    fields: vec![
                        ("Type".into(), "Button".into()),
                        ("Label".into(), "Buy".into()),
                    ],
                    children: Vec::new(),
                    raw_fields: Vec::new(),
                },
                Part {
                    name: "Sell".into(),
                    source_name: None,
                    parent: Some("Shop".into()),
                    fields: vec![
                        ("Type".into(), "Button".into()),
                        ("Label".into(), "Sell".into()),
                    ],
                    children: Vec::new(),
                    raw_fields: Vec::new(),
                },
            ],
        };
        draft.apply(&empty, &mut doc).unwrap();
        doc.commit("地图界面布局");
        assert_eq!(doc.ini_text("VeraUI", "Parts"), "Shop");
        assert_eq!(doc.ini_text("VeraUI.Shop", "Parts"), "Buy,Sell");
        let restored = Draft::read(&doc);
        assert_eq!(restored.roots, draft.roots);
        assert_eq!(restored.parts.len(), 3);
        assert_eq!(restored.parts[0].children, ["Buy", "Sell"]);
        for (restored, expected) in restored.parts.iter().zip(&draft.parts) {
            assert_eq!(restored.name, expected.name);
            assert_eq!(restored.parent, expected.parent);
            assert_eq!(
                restored
                    .fields
                    .iter()
                    .cloned()
                    .collect::<std::collections::BTreeMap<_, _>>(),
                expected
                    .fields
                    .iter()
                    .cloned()
                    .collect::<std::collections::BTreeMap<_, _>>()
            );
        }

        assert!(doc.undo());
        assert!(doc.ini_text("VeraUI", "Parts").is_empty());
    }

    #[test]
    fn renaming_nested_parts_keeps_ini_references_stable_until_apply() {
        let mut doc = document();
        let empty = Draft::read(&doc);
        let initial = Draft {
            source_sections: Vec::new(),
            roots: vec!["Shop".into()],
            parts: vec![
                Part {
                    name: "Shop".into(),
                    source_name: None,
                    parent: None,
                    fields: vec![("Type".into(), "Row".into())],
                    children: vec!["Buy".into(), "Sell".into()],
                    raw_fields: Vec::new(),
                },
                Part {
                    name: "Buy".into(),
                    source_name: None,
                    parent: Some("Shop".into()),
                    fields: vec![
                        ("Type".into(), "Button".into()),
                        ("Label".into(), "Buy".into()),
                    ],
                    children: Vec::new(),
                    raw_fields: Vec::new(),
                },
                Part {
                    name: "Sell".into(),
                    source_name: None,
                    parent: Some("Shop".into()),
                    fields: vec![
                        ("Type".into(), "Button".into()),
                        ("Label".into(), "Sell".into()),
                    ],
                    children: Vec::new(),
                    raw_fields: Vec::new(),
                },
            ],
        };
        initial.apply(&empty, &mut doc).unwrap();
        doc.commit("initial layout");
        let original = Draft::read(&doc);
        let mut edited = original.clone();
        edited.parts[0].name = "Store".into();
        edited.parts[1].name.clear(); // An intermediate text-edit state must not lose references.
        assert!(edited.validate().is_err());
        edited.parts[1].name = "Purchase".into();
        edited.parts[0].children.push("Bonus".into());
        edited.parts.insert(
            3,
            Part {
                name: "Bonus".into(),
                source_name: None,
                parent: Some("Shop".into()),
                fields: vec![
                    ("Type".into(), "Text".into()),
                    ("Label".into(), "Bonus".into()),
                ],
                children: Vec::new(),
                raw_fields: Vec::new(),
            },
        );
        edited.apply(&original, &mut doc).unwrap();
        doc.commit("rename and add child");

        assert_eq!(doc.ini_text("VeraUI", "Parts"), "Store");
        assert_eq!(doc.ini_text("VeraUI.Store", "Parts"), "Purchase,Sell,Bonus");
        assert_eq!(doc.ini_text("VeraUI.Purchase", "Label"), "Buy");
        assert!(doc.ini_entries("VeraUI.Shop").is_empty());
        assert!(doc.ini_entries("VeraUI.Buy").is_empty());
        let reopened = Draft::read(&doc);
        assert_eq!(reopened.roots, ["Store"]);
        assert_eq!(reopened.parts[0].children, ["Purchase", "Sell", "Bonus"]);
        assert!(reopened.validate().is_ok());
    }

    #[test]
    fn changing_a_group_to_text_removes_the_child_list_and_orphaned_parts() {
        let mut doc = document();
        let initial = Draft {
            source_sections: Vec::new(),
            roots: vec!["Group".into()],
            parts: vec![
                Part {
                    name: "Group".into(),
                    source_name: None,
                    parent: None,
                    fields: vec![("Type".into(), "Row".into())],
                    children: vec!["Child".into()],
                    raw_fields: Vec::new(),
                },
                Part {
                    name: "Child".into(),
                    source_name: None,
                    parent: Some("Group".into()),
                    fields: vec![
                        ("Type".into(), "Button".into()),
                        ("Label".into(), "Child".into()),
                    ],
                    children: Vec::new(),
                    raw_fields: Vec::new(),
                },
            ],
        };
        initial.apply(&Draft::read(&doc), &mut doc).unwrap();
        doc.commit("group layout");
        let original = Draft::read(&doc);
        let mut edited = original.clone();
        edited.parts[0]
            .fields
            .retain(|(key, _)| !key.eq_ignore_ascii_case("Type"));
        edited.parts[0].fields.push(("Type".into(), "Text".into()));
        edited.parts[0]
            .fields
            .push(("Label".into(), "Score".into()));
        edited.parts[0].children.clear();
        edited.parts.remove(1);
        edited.apply(&original, &mut doc).unwrap();

        assert_eq!(doc.ini_text("VeraUI.Group", "Type"), "Text");
        assert!(doc.ini_text("VeraUI.Group", "Parts").is_empty());
        assert!(doc.ini_entries("VeraUI.Child").is_empty());
        assert!(Draft::read(&doc).validate().is_ok());
    }

    #[test]
    fn moving_group_children_updates_the_serialized_order_and_removal_cleans_sections() {
        let mut draft = Draft {
            source_sections: Vec::new(),
            roots: vec!["Row".into()],
            parts: vec![
                Part {
                    name: "Row".into(),
                    source_name: None,
                    parent: None,
                    fields: vec![("Type".into(), "Row".into())],
                    children: vec!["A".into(), "B".into()],
                    raw_fields: Vec::new(),
                },
                Part {
                    name: "A".into(),
                    source_name: None,
                    parent: Some("Row".into()),
                    fields: vec![("Type".into(), "Text".into()), ("Label".into(), "A".into())],
                    children: Vec::new(),
                    raw_fields: Vec::new(),
                },
                Part {
                    name: "B".into(),
                    source_name: None,
                    parent: Some("Row".into()),
                    fields: vec![("Type".into(), "Text".into()), ("Label".into(), "B".into())],
                    children: Vec::new(),
                    raw_fields: Vec::new(),
                },
            ],
        };
        assert_eq!(move_sibling(&mut draft, 2, -1), Some(1));
        assert_eq!(draft.parts[0].children, ["B", "A"]);
        assert_eq!(draft.parts[1].name, "B");
        remove_part(&mut draft, 1);
        assert_eq!(draft.parts[0].children, ["A"]);
        assert!(draft.parts.iter().all(|part| part.name != "B"));
        assert!(draft.validate().is_ok());
    }

    #[test]
    fn moving_roots_keeps_nested_components_in_tree_order() {
        let mut draft = Draft {
            source_sections: Vec::new(),
            roots: vec!["Group".into(), "Other".into()],
            parts: vec![
                Part {
                    name: "Group".into(),
                    source_name: None,
                    parent: None,
                    fields: vec![("Type".into(), "Row".into())],
                    children: vec!["First".into(), "Second".into()],
                    raw_fields: Vec::new(),
                },
                Part {
                    name: "First".into(),
                    source_name: None,
                    parent: Some("Group".into()),
                    fields: vec![
                        ("Type".into(), "Text".into()),
                        ("Label".into(), "First".into()),
                    ],
                    children: Vec::new(),
                    raw_fields: Vec::new(),
                },
                Part {
                    name: "Second".into(),
                    source_name: None,
                    parent: Some("Group".into()),
                    fields: vec![
                        ("Type".into(), "Text".into()),
                        ("Label".into(), "Second".into()),
                    ],
                    children: Vec::new(),
                    raw_fields: Vec::new(),
                },
                Part {
                    name: "Other".into(),
                    source_name: None,
                    parent: None,
                    fields: vec![
                        ("Type".into(), "Text".into()),
                        ("Label".into(), "Other".into()),
                    ],
                    children: Vec::new(),
                    raw_fields: Vec::new(),
                },
            ],
        };
        assert_eq!(move_sibling(&mut draft, 3, -1), Some(0));
        assert_eq!(draft.roots, ["Other", "Group"]);
        assert_eq!(
            draft
                .parts
                .iter()
                .map(|part| part.name.as_str())
                .collect::<Vec<_>>(),
            ["Other", "Group", "First", "Second"]
        );
        assert_eq!(move_sibling(&mut draft, 3, -1), Some(2));
        assert_eq!(draft.parts[1].children, ["Second", "First"]);
        assert_eq!(
            draft
                .parts
                .iter()
                .map(|part| part.name.as_str())
                .collect::<Vec<_>>(),
            ["Other", "Group", "Second", "First"]
        );
        assert!(draft.validate().is_ok());
    }

    #[test]
    fn removing_part_removes_its_properties_and_invalid_or_duplicate_parts_are_rejected() {
        let mut doc = document();
        let original = Draft {
            source_sections: Vec::new(),
            roots: vec!["Score".into()],
            parts: vec![Part {
                name: "Score".into(),
                source_name: None,
                parent: None,
                fields: vec![
                    ("Type".into(), "Text".into()),
                    ("Label".into(), "Kills".into()),
                ],
                children: Vec::new(),
                raw_fields: Vec::new(),
            }],
        };
        original.apply(&Draft::default(), &mut doc).unwrap();
        doc.commit("setup");
        Draft::default().apply(&original, &mut doc).unwrap();
        doc.commit("remove");
        assert!(doc.ini_text("VeraUI", "Parts").is_empty());
        assert!(doc.ini_entries("VeraUI.Score").is_empty());

        let invalid = Draft {
            source_sections: Vec::new(),
            roots: vec!["same".into(), "SAME".into()],
            parts: vec![
                Part {
                    name: "same".into(),
                    source_name: None,
                    parent: None,
                    fields: vec![],
                    children: Vec::new(),
                    raw_fields: Vec::new(),
                },
                Part {
                    name: "SAME".into(),
                    source_name: None,
                    parent: None,
                    fields: vec![],
                    children: Vec::new(),
                    raw_fields: Vec::new(),
                },
            ],
        };
        assert!(invalid.validate().is_err());
    }

    #[test]
    fn ui_edits_renames_and_duplicates_preserve_untouched_legacy_value_bytes() {
        let mut doc = document();
        for (section, key, value) in [
            ("VeraUI", "Parts", b"Caption".as_slice()),
            ("VeraUI.Caption", "Type", b"Text".as_slice()),
            ("VeraUI.Caption", "Label", b"ASCII label".as_slice()),
            (
                "VeraUI.Caption",
                "FutureField",
                b"\xD6\xD0\xCE\xC4".as_slice(),
            ),
        ] {
            doc.set_ini(section, key, Some(value.to_vec())).unwrap();
        }
        doc.commit("fixture");
        let before = doc.snapshot().bytes().unwrap();
        let original = Draft::read(&doc);
        let mut edited = original.clone();
        *field_mut_or_insert(&mut edited.parts[0], "X", "0") = "24".into();
        edited.apply(&original, &mut doc).unwrap();
        assert_eq!(
            doc.ini_value("VeraUI.Caption", "FutureField").unwrap(),
            b"\xD6\xD0\xCE\xC4"
        );
        doc.commit("move");
        let original = Draft::read(&doc);
        let mut edited = original.clone();
        edited.parts[0].name = "Renamed".into();
        edited.apply(&original, &mut doc).unwrap();
        doc.commit("rename");
        assert_eq!(
            doc.ini_value("VeraUI.Renamed", "FutureField").unwrap(),
            b"\xD6\xD0\xCE\xC4"
        );
        let original = Draft::read(&doc);
        let mut edited = original.clone();
        let copy = duplicate_part(&mut edited, 0).unwrap();
        let name = edited.parts[copy].name.clone();
        edited.apply(&original, &mut doc).unwrap();
        doc.commit("duplicate");
        assert_eq!(
            doc.ini_value(&format!("VeraUI.{name}"), "FutureField")
                .unwrap(),
            b"\xD6\xD0\xCE\xC4"
        );
        assert!(doc.undo() && doc.undo() && doc.undo());
        assert_eq!(doc.snapshot().bytes().unwrap(), before);
    }

    #[test]
    fn malformed_imported_branches_cannot_be_partially_duplicated_and_remain_removable() {
        let mut doc = document();
        for (section, key, value) in [
            ("VeraUI", "Parts", "Group,Keep"),
            ("VeraUI.Group", "Type", "Row"),
            ("VeraUI.Group", "Parts", "Child,Child"),
            ("VeraUI.Child", "Type", "Text"),
            ("VeraUI.Child", "Label", "child"),
            ("VeraUI.Keep", "Type", "Text"),
            ("VeraUI.Keep", "Label", "keep"),
        ] {
            doc.set_ini(section, key, Some(value.as_bytes().to_vec()))
                .unwrap();
        }
        let mut draft = Draft::read(&doc);
        let before = draft.clone();
        assert!(draft.validate().is_err());
        assert_eq!(duplicate_part(&mut draft, 0), None);
        assert_eq!(
            draft, before,
            "a rejected duplicate must not leave orphan clones"
        );
        remove_part(&mut draft, 0);
        assert_eq!(draft.roots, ["Keep"]);
        assert_eq!(draft.parts.len(), 1);
        assert!(draft.validate().is_ok());
    }
    #[test]
    fn mixed_case_layout_names_edit_rename_and_delete_without_shadow_sections() {
        let mut doc = document();
        for (section, key, value) in [
            ("veraui", "parts", "Group"),
            ("vErAuI.gRoUp", "type", "Row"),
            ("vErAuI.gRoUp", "pArTs", "Caption"),
            ("VERAUI.CAPTION", "tYpE", "Text"),
            ("VERAUI.CAPTION", "lAbEl", "Original"),
            ("VERAUI.CAPTION", "x", "12"),
        ] {
            doc.set_ini(section, key, Some(value.as_bytes().to_vec()))
                .unwrap();
        }
        doc.commit("fixture");
        let before = doc.snapshot().bytes().unwrap();
        let source = SourceMap::parse("mixed.map".into(), "test".into(), before.clone())
            .unwrap()
            .0;
        doc = MapDocument::new(source.edit_base.unwrap());
        let original = Draft::read(&doc);
        assert_eq!(original.roots, ["Group"]);
        assert_eq!(original.parts.len(), 2);
        original.validate().unwrap();
        let mut edited = original.clone();
        *field_mut_or_insert(&mut edited.parts[1], "X", "0") = "24".into();
        edited.apply(&original, &mut doc).unwrap();
        doc.commit("move");
        assert_eq!(doc.ini_text("VERAUI.CAPTION", "x"), "24");
        assert!(doc.ini_entries("VeraUI").is_empty());
        assert!(doc.ini_entries("VeraUI.Caption").is_empty());
        let original = Draft::read(&doc);
        let mut edited = original.clone();
        edited.parts[1].name = "Renamed".into();
        edited.apply(&original, &mut doc).unwrap();
        doc.commit("rename");
        assert!(doc.ini_entries("VERAUI.CAPTION").is_empty());
        assert_eq!(doc.ini_text("vErAuI.gRoUp", "pArTs"), "Renamed");
        assert_eq!(Draft::read(&doc).parts[1].name, "Renamed");
        let original = Draft::read(&doc);
        let mut edited = original.clone();
        remove_part(&mut edited, 0);
        edited.apply(&original, &mut doc).unwrap();
        doc.commit("delete");
        assert!(doc.ini_entries("veraui").is_empty());
        assert!(doc.ini_entries("vErAuI.gRoUp").is_empty());
        assert!(doc.ini_entries("VeraUI.Renamed").is_empty());
        assert!(doc.undo() && doc.undo() && doc.undo());
        assert_eq!(doc.snapshot().bytes().unwrap(), before);
    }

    #[test]
    fn new_and_renamed_components_never_overwrite_unlisted_definitions() {
        let mut doc = document();
        for (key, value) in [("Type", "Text"), ("Label", "Reserved"), ("Future", "keep")] {
            doc.set_ini("VERAUI.PART1", key, Some(value.as_bytes().to_vec()))
                .unwrap();
        }
        doc.commit("unlisted definition");
        let before = doc.snapshot().bytes().unwrap();
        let original = Draft::read(&doc);
        let mut edited = original.clone();
        let index = add_part(&mut edited, None, ComponentKind::Text);
        assert_eq!(edited.parts[index].name, "Part2");
        edited.apply(&original, &mut doc).unwrap();
        doc.commit("add");
        assert_eq!(doc.ini_text("VERAUI.PART1", "Label"), "Reserved");
        assert_eq!(doc.ini_text("VERAUI.PART1", "Future"), "keep");
        let original = Draft::read(&doc);
        let mut renamed = original.clone();
        renamed.parts[0].name = "Part1".into();
        assert!(renamed.apply(&original, &mut doc).is_err());
        assert!(doc.undo());
        assert_eq!(doc.snapshot().bytes().unwrap(), before);
    }
    #[test]
    fn deep_imported_groups_are_read_reordered_and_removed_without_recursive_traversal() {
        let _language = crate::i18n::enter(crate::i18n::Language::Chinese);
        const DEPTH: usize = 1024;
        let mut bytes = document().snapshot().bytes().unwrap();
        bytes.extend_from_slice(
            b"\n[VeraUI]\nParts=Node0,Keep\n[VeraUI.Keep]\nType=Text\nLabel=Keep\n",
        );
        for index in 0..DEPTH {
            bytes.extend_from_slice(
                format!("[VeraUI.Node{index}]\nType=Row\nParts=Node{}\n", index + 1).as_bytes(),
            );
        }
        bytes.extend_from_slice(format!("[VeraUI.Node{DEPTH}]\nType=Text\nLabel=End\n").as_bytes());
        let doc = SourceMap::parse("deep.map".into(), "test".into(), bytes)
            .unwrap()
            .0;
        let doc = MapDocument::new(doc.edit_base.unwrap());
        let mut draft = Draft::read(&doc);
        assert_eq!(draft.parts.len(), DEPTH + 2);
        assert!(draft.validate().is_err());
        let before = draft.clone();
        reorder_parts(&mut draft);
        assert_eq!(draft, before);
        assert!(duplicate_part(&mut draft, 0).is_none());
        assert_eq!(draft, before);
        // The tree must remain usable even for an imported hierarchy the runtime
        // does not support. Search traverses deep branches iteratively as well.
        let mut harness = egui_kittest::Harness::builder()
            .with_context_setup(|ctx| {
                crate::ui_theme::install(ctx);
                ctx.add_font_provider(std::sync::Arc::new(
                    egui_system_font_provider::SystemFontProvider::new(),
                ));
            })
            .with_max_steps(16)
            .with_size([320., 700.])
            .with_accessibility_check(false)
            .build_ui_state(
                |ui, draft| {
                    show_components(ui, draft);
                },
                draft,
            );
        harness.run();
        use egui_kittest::kittest::Queryable as _;
        harness
            .get_by_label("搜索组件")
            .type_text(&format!("Node{DEPTH}"));
        harness.run();
        assert_eq!(harness.state(), &before);
        let draft = harness.state_mut();
        remove_part(draft, 0);
        assert_eq!(draft.roots, ["Keep"]);
        assert_eq!(draft.parts.len(), 1);
        draft.validate().unwrap();
    }

    #[test]
    fn ambiguous_ui_case_variants_fail_without_mutating_the_document() {
        for root_variant in [false, true] {
            let mut doc = document();
            for (section, key, value) in [
                ("VeraUI", "Parts", "Caption"),
                ("VeraUI.Caption", "Type", "Text"),
                ("VeraUI.Caption", "Label", "text"),
            ] {
                doc.set_ini(section, key, Some(value.as_bytes().to_vec()))
                    .unwrap();
            }
            let (section, key) = if root_variant {
                ("veraui", "Parts")
            } else {
                ("VeraUI", "parts")
            };
            doc.set_ini(section, key, Some(b"Caption".to_vec()))
                .unwrap();
            doc.commit("ambiguous fixture");
            let before = doc.snapshot().bytes().unwrap();
            let original = Draft::read(&doc);
            let mut edited = original.clone();
            *field_mut_or_insert(&mut edited.parts[0], "X", "0") = "24".into();
            assert!(edited.apply(&original, &mut doc).is_err());
            assert_eq!(doc.snapshot().bytes().unwrap(), before);
            assert_eq!(doc.pending_targets().count(), 0);
        }
    }
    #[test]
    fn renaming_back_reuses_empty_source_headers_without_touching_other_definitions() {
        let mut doc = document();
        for (section, key, value) in [
            ("VeraUI", "Parts", "Caption"),
            ("VeraUI.Caption", "Type", "Text"),
            ("VeraUI.Caption", "Label", "text"),
        ] {
            doc.set_ini(section, key, Some(value.as_bytes().to_vec()))
                .unwrap();
        }
        let source = SourceMap::parse(
            "rename.map".into(),
            "test".into(),
            doc.snapshot().bytes().unwrap(),
        )
        .unwrap()
        .0;
        let mut doc = MapDocument::new(source.edit_base.unwrap());
        let before = doc.snapshot().bytes().unwrap();
        for name in ["Renamed", "Caption"] {
            let original = Draft::read(&doc);
            let mut draft = original.clone();
            draft.parts[0].name = name.into();
            draft.apply(&original, &mut doc).unwrap();
            doc.commit("rename");
            assert_eq!(Draft::read(&doc).parts[0].name, name);
        }
        assert_eq!(doc.ini_text("VeraUI.Caption", "Label"), "text");
        assert!(doc.ini_entries("VeraUI.Renamed").is_empty());
        assert!(doc.undo() && doc.undo());
        assert_eq!(doc.snapshot().bytes().unwrap(), before);
    }
    #[test]
    fn root_parts_skips_empty_duplicate_values_and_refuses_ambiguous_writes() {
        let mut bytes = document().snapshot().bytes().unwrap();
        bytes.extend_from_slice(
            b"\n[VeraUI]\nParts=\nParts=Caption\n[VeraUI.Caption]\nType=Text\nLabel=keep\n",
        );
        let source = SourceMap::parse("duplicate.map".into(), "test".into(), bytes.clone())
            .unwrap()
            .0;
        let mut doc = MapDocument::new(source.edit_base.unwrap());
        let original = Draft::read(&doc);
        assert_eq!(original.roots, ["Caption"]);
        let mut draft = original.clone();
        *field_mut_or_insert(&mut draft.parts[0], "X", "0") = "24".into();
        assert!(draft.apply(&original, &mut doc).is_err());
        assert_eq!(doc.snapshot().bytes().unwrap(), bytes);
        assert_eq!(doc.pending_targets().count(), 0);
    }
}
