//! Author and statically preview map-owned `[VeraUI]` parts.
use crate::i18n::tr;
use anyhow::Context;
use eframe::egui;
use ra2_map_document::document::MapDocument;
use std::collections::HashSet;

pub mod art_import;
mod art_picker;
mod art_preview;
mod canvas;
mod canvas_tools;
mod commands;
mod editing;
mod geometry;
mod hierarchy;
mod inspector;
mod measure;
mod palette;
mod panel;
mod placeholder;
mod renderer;
pub mod view;

pub use palette::insertion_tools;
use ra2_map_assets::ui_art::DEFAULT_ART;
use renderer::{PreviewArt, PreviewRenderer};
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
        anyhow::ensure!(
            keys.len() <= 1,
            tr!(
                layout.duplicate_interface_field_differing_case,
                section = section,
                key = key
            )
        );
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
                tr!(
                    layout.duplicate_interface_section_differing_case,
                    section = section
                )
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
                tr!(
                    layout.existing_interface_definition_uses_name_name,
                    name = part.name
                )
            );
            anyhow::ensure!(
                !part.name.trim().is_empty()
                    && part.name.len() <= 52
                    && part.name.is_ascii()
                    && !part.name.bytes().any(|byte| !byte.is_ascii_graphic()
                        || matches!(byte, b',' | b'[' | b']' | b';' | b'=')),
                tr!(layout.invalid_map_interface_component_name)
            );
            anyhow::ensure!(
                names_seen.insert(part.name.to_ascii_lowercase()),
                tr!(
                    layout.duplicate_map_interface_component_name_name,
                    name = part.name
                )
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
                    tr!(
                        layout.duplicate_field_key_component_name,
                        name = part.name,
                        key = key
                    )
                );
                anyhow::ensure!(
                    !value
                        .bytes()
                        .any(|byte| matches!(byte, b'\r' | b'\n' | 0 | b';')),
                    tr!(layout.ini_fields_cannot_contain_line_breaks)
                );
            }
        }

        let mut identities = HashSet::new();
        for part in &self.parts {
            anyhow::ensure!(
                identities.insert(part.name.to_ascii_lowercase()),
                tr!(
                    layout.duplicate_map_interface_component_name_name,
                    name = part.name
                )
            );
            if let Some(source) = &part.source_name
                && !source.eq_ignore_ascii_case(&part.name)
            {
                anyhow::ensure!(
                    identities.insert(source.to_ascii_lowercase()),
                    tr!(
                        layout.new_component_name_conflicts_existing,
                        name = part.name
                    )
                );
            }
        }
        let mut roots_seen = HashSet::new();
        for root in &self.roots {
            anyhow::ensure!(
                roots_seen.insert(root.to_ascii_lowercase()),
                tr!(
                    layout.duplicate_top_level_map_interface_component,
                    root = root
                )
            );
            let part = self.find_part(root);
            anyhow::ensure!(
                part.is_some_and(|part| part.parent.is_none()),
                tr!(layout.top_level_component_not_found_root, root = root)
            );
        }
        for part in &self.parts {
            let kind = field(part, "Type").unwrap_or("");
            let group = kind.eq_ignore_ascii_case("Row") || kind.eq_ignore_ascii_case("Column");
            anyhow::ensure!(
                group || part.children.is_empty(),
                tr!(layout.rows_columns_children_name, name = part.name)
            );
            let mut children_seen = HashSet::new();
            for child in &part.children {
                anyhow::ensure!(
                    children_seen.insert(child.to_ascii_lowercase()),
                    tr!(
                        layout.duplicate_child_child_component_name,
                        name = part.name,
                        child = child
                    )
                );
                let candidate = self.find_part(child);
                anyhow::ensure!(
                    candidate.is_some_and(|candidate| {
                        candidate
                            .parent
                            .as_deref()
                            .is_some_and(|parent| self.name_matches(parent, &part.name))
                    }),
                    tr!(
                        layout.component_name_no_child_named_child,
                        name = part.name,
                        child = child
                    )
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
                    tr!(
                        layout.invalid_parent_group_parent_component_name,
                        name = part.name,
                        parent = parent
                    )
                );
            } else {
                anyhow::ensure!(
                    roots_seen
                        .iter()
                        .any(|root| self.name_matches(root, &part.name)),
                    tr!(
                        layout.component_missing_map_interface_name,
                        name = part.name
                    )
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
                    .with_context(|| tr!(layout.interface_component_not_found_name, name = name))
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
                tr!(layout.invalid_type_component_name, name = part.name)
            );
            if let Some(hold) = field(part, "Hold") {
                anyhow::ensure!(
                    HOLDS
                        .iter()
                        .any(|candidate| candidate.eq_ignore_ascii_case(hold)),
                    tr!(layout.invalid_hold_component_name, name = part.name)
                );
            }
            for key in ["X", "Y", "Width", "Height", "Gap", "Rows", "Columns"] {
                if let Some(value) = field(part, key) {
                    let number = value.parse::<i32>().with_context(|| {
                        tr!(
                            layout.key_integer_component_name,
                            name = part.name,
                            key = key
                        )
                    })?;
                    if matches!(key, "Width" | "Height" | "Rows" | "Columns") {
                        anyhow::ensure!(
                            number > 0,
                            tr!(
                                layout.key_greater_than_0_component_name,
                                name = part.name,
                                key = key
                            )
                        );
                    }
                    if key == "Gap" {
                        anyhow::ensure!(
                            number >= 0,
                            tr!(layout.gap_cannot_negative_component_name, name = part.name)
                        );
                    }
                }
            }
            match kind.to_ascii_lowercase().as_str() {
                "button" => anyhow::ensure!(
                    ["Command", "Label", "Art"]
                        .iter()
                        .any(|key| field(part, key).is_some_and(|value| !value.is_empty())),
                    tr!(
                        layout.button_name_requires_command_label_art,
                        name = part.name
                    )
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
                        tr!(
                            layout.text_component_name_requires_valid_value,
                            name = part.name
                        )
                    );
                }
                "image" => anyhow::ensure!(
                    field(part, "Art").is_some_and(|value| !value.is_empty()),
                    tr!(layout.image_name_requires_art, name = part.name)
                ),
                "cameogrid" => {
                    anyhow::bail!(tr!(
                        layout.map_interfaces_cannot_contain_cameo_grid,
                        name = part.name
                    ))
                }
                "row" | "column" => {
                    for child_name in &part.children {
                        let Some(child) = self.parts.iter().find(|candidate| {
                            candidate.name.eq_ignore_ascii_case(child_name)
                                || candidate
                                    .source_name
                                    .as_deref()
                                    .is_some_and(|name| name.eq_ignore_ascii_case(child_name))
                        }) else {
                            anyhow::bail!(tr!(
                                layout.child_component_not_found_child,
                                child = child_name
                            ));
                        };
                        let child_kind = field(child, "Type").unwrap_or("");
                        anyhow::ensure!(
                            ComponentKind::CHILDREN
                                .iter()
                                .any(|kind| child_kind.eq_ignore_ascii_case(kind.name())),
                            tr!(
                                layout.group_name_contain_buttons_text_images,
                                name = part.name
                            )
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
                }) || original.parts.iter().any(|old| {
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

#[derive(Clone, Copy, PartialEq, Eq)]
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
    fn parse(name: &str) -> Option<Self> {
        Self::ALL
            .into_iter()
            .find(|kind| kind.name().eq_ignore_ascii_case(name))
    }
    fn label(self) -> &'static str {
        match self {
            Self::Button => tr!(layout.button),
            Self::Text => tr!(layout.text),
            Self::Image => tr!(layout.image),
            Self::Bar => tr!(layout.bar),
            Self::List => tr!(layout.list),
            Self::Row => tr!(layout.row_container),
            Self::Column => tr!(layout.column),
        }
    }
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
    Select(usize),
    Edit(editing::Command),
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
    editing::clear(ctx);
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
    if let Some(index) = selected_part(ctx)
        && index >= draft.parts.len()
    {
        set_selected_part(
            ctx,
            (!draft.parts.is_empty()).then(|| index.min(draft.parts.len() - 1)),
        );
    }
}

pub fn restore_selection(ctx: &egui::Context, previous: &Draft, current: &Draft) {
    let selected = editing::indices(ctx, previous);
    let mut restored: Vec<_> = selected
        .iter()
        .filter_map(|index| {
            let part = &previous.parts[*index];
            find_part_index(current, &part.name).or_else(|| {
                part.source_name
                    .as_deref()
                    .and_then(|name| find_part_index(current, name))
            })
        })
        .collect();
    // Undoing creation can remove every selected identity. Keep the inspector
    // usable by selecting the nearest surviving row, as single selection did.
    if restored.is_empty()
        && !current.parts.is_empty()
        && let Some(index) = selected.last()
    {
        restored.push((*index).min(current.parts.len() - 1));
    }
    editing::select(ctx, current, &restored);
}

pub fn show_components(ui: &mut egui::Ui, draft: &mut Draft) -> bool {
    show_components_with_resources(ui, draft, None)
}

pub fn show_components_with_resources(
    ui: &mut egui::Ui,
    draft: &mut Draft,
    resources: Option<&ra2_map_assets::mission_resources::MissionResources>,
) -> bool {
    hierarchy::show(ui, draft, resources)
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
        ComponentKind::Image => fields.push(("Art".into(), DEFAULT_ART.into())),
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
            data.remove::<egui::Vec2>(egui::Id::unique("map-interface-requested-pan"));
            data.remove::<egui::Vec2>(egui::Id::unique("map-interface-last-actual-pan"));
            data.remove::<bool>(egui::Id::unique(canvas::PREVIEW_ONLY_ID));
            data.remove::<bool>(egui::Id::unique(art_preview::GAME_COLORS));
            data.remove::<view::Configuration>(egui::Id::unique(view::DESIGN_VIEW));
            data.remove::<bool>(egui::Id::unique(canvas::FOCUS_SELECTION));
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
mod tests;
