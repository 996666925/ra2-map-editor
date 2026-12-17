//! Semantic commands share the component tree helpers used by the graphical editor.
use super::*;
use anyhow::{Result, ensure};

impl Part {
    /// Shared picker/import assignment. The Agent additionally checks published resources.
    pub fn set_art_reference(&mut self, resource: Option<&str>) -> Result<()> {
        ensure!(
            matches!(
                field(self, "Type")
                    .unwrap_or("")
                    .to_ascii_lowercase()
                    .as_str(),
                "image" | "button"
            ),
            "Art requires an Image or Button component"
        );
        if let Some(name) = resource {
            ensure!(
                !name.is_empty() && name.len() <= 256 && !name.chars().any(char::is_control),
                "Invalid UI art resource name"
            );
            *field_mut_or_insert(self, "Art", "") = name.into();
        } else {
            self.fields
                .retain(|(key, _)| !key.eq_ignore_ascii_case("Art"));
        }
        Ok(())
    }
}

impl Draft {
    pub fn set_art_reference(&mut self, name: &str, resource: Option<&str>) -> Result<()> {
        let index = self.component_index(name)?;
        self.parts[index].set_art_reference(resource)
    }
    /// Semantic geometry form used by typed clients; generic fields remain for opaque extensions.
    pub fn patch_geometry(
        &mut self,
        name: &str,
        fields: &[(String, Option<String>)],
    ) -> Result<()> {
        ensure!(!fields.is_empty(), "Provide at least one layout value");
        let part = &self.parts[self.component_index(name)?];
        for (key, value) in fields {
            let value = value
                .as_deref()
                .context("Layout values cannot inherit; use field patch to restore defaults")?;
            ensure!(
                ["Hold", "X", "Y", "Width", "Height"].contains(&key.as_str()),
                "Unknown layout field"
            );
            ensure!(
                part.parent.is_none() || matches!(key.as_str(), "Width" | "Height"),
                "Flow owns child position; layout only accepts child dimensions"
            );
            if key == "Hold" {
                ensure!(
                    [
                        "TopLeft",
                        "Top",
                        "TopRight",
                        "Left",
                        "Middle",
                        "Right",
                        "BottomLeft",
                        "Bottom",
                        "BottomRight"
                    ]
                    .contains(&value),
                    "Unknown Hold anchor"
                );
            } else {
                let n = value
                    .parse::<i32>()
                    .context("Layout values must be integers")?;
                let min = if matches!(key.as_str(), "Width" | "Height") {
                    1
                } else {
                    -GEOMETRY_LIMIT
                };
                ensure!(
                    (min..=GEOMETRY_LIMIT).contains(&n),
                    "Layout value exceeds geometry bounds"
                );
            }
        }
        self.patch_component(name, fields)
    }
    pub fn insert_template(&mut self, template: usize, name: &str) -> Result<()> {
        ensure!(template < 3, "Unknown map UI template");
        ensure!(self.parts.len() <= 508, "Map UI component limit reached");
        ensure!(
            find_part_index(self, name).is_none(),
            "Map UI component name already exists"
        );
        let index = canvas::add_template(self, template);
        let generated = self.parts[index].name.clone();
        self.rename_component(&generated, name)
    }
    /// Screen-space movement uses the same Hold polarity as arrow-key nudges.
    pub fn nudge_component(&mut self, name: &str, dx: f32, dy: f32) -> Result<()> {
        ensure!(dx.is_finite() && dy.is_finite(), "Move must be finite");
        self.drag_component(name, [dx.round() as i32, dy.round() as i32], None)
    }
    pub fn component_index(&self, name: &str) -> Result<usize> {
        find_part_index(self, name).with_context(|| format!("Unknown map UI component: {name}"))
    }
    pub fn create_component(&mut self, name: &str, kind: &str, parent: Option<&str>) -> Result<()> {
        ensure!(self.parts.len() < 512, "Map UI component limit reached");
        ensure!(
            find_part_index(self, name).is_none(),
            "Map UI component name already exists"
        );
        let kind = ComponentKind::ALL
            .into_iter()
            .find(|k| k.name() == kind)
            .context("Unknown component kind")?;
        let parent = parent.map(|p| self.component_index(p)).transpose()?;
        if let Some(p) = parent {
            ensure!(
                field(&self.parts[p], "Type").is_some_and(
                    |k| k.eq_ignore_ascii_case("Row") || k.eq_ignore_ascii_case("Column")
                ),
                "Parent must be a Row or Column"
            );
            ensure!(
                ComponentKind::CHILDREN
                    .iter()
                    .any(|k| k.name() == kind.name()),
                "Nested containers are not supported"
            );
        }
        let index = add_part(self, parent, kind);
        let generated = self.parts[index].name.clone();
        self.rename_component(&generated, name)
    }
    pub fn rename_component(&mut self, name: &str, new_name: &str) -> Result<()> {
        let index = self.component_index(name)?;
        ensure!(
            find_part_index(self, new_name).is_none_or(|other| other == index),
            "Map UI component name already exists"
        );
        let old = self.parts[index].name.clone();
        self.parts[index].name = new_name.into();
        // New parts have no source_name. Keep all references valid during a batch,
        // while loaded parts still retain their original physical section identity.
        for root in &mut self.roots {
            if root.eq_ignore_ascii_case(&old) {
                *root = new_name.into();
            }
        }
        for part in &mut self.parts {
            if part
                .parent
                .as_ref()
                .is_some_and(|p| p.eq_ignore_ascii_case(&old))
            {
                part.parent = Some(new_name.into());
            }
            for child in &mut part.children {
                if child.eq_ignore_ascii_case(&old) {
                    *child = new_name.into();
                }
            }
        }
        Ok(())
    }
    pub fn clone_component(&mut self, name: &str, new_name: &str) -> Result<()> {
        ensure!(self.parts.len() < 512, "Map UI component limit reached");
        ensure!(
            find_part_index(self, new_name).is_none(),
            "Map UI component name already exists"
        );
        let mut candidate = self.clone();
        let index = candidate.component_index(name)?;
        let index = duplicate_part(&mut candidate, index)
            .context("Cannot duplicate malformed component subtree")?;
        ensure!(
            candidate.parts.len() <= 512,
            "Map UI component limit reached"
        );
        let generated = candidate.parts[index].name.clone();
        candidate.rename_component(&generated, new_name)?;
        *self = candidate;
        Ok(())
    }
    pub fn delete_component(&mut self, name: &str, subtree: bool) -> Result<()> {
        let index = self.component_index(name)?;
        ensure!(
            subtree || self.parts[index].children.is_empty(),
            "Component has children; explicitly choose subtree=true"
        );
        remove_part(self, index);
        reorder_parts(self);
        Ok(())
    }
    pub fn move_component(
        &mut self,
        name: &str,
        parent: Option<&str>,
        before: Option<&str>,
    ) -> Result<()> {
        let index = self.component_index(name)?;
        let parent = parent.map(|p| self.component_index(p)).transpose()?;
        ensure!(
            inspector::can_move_to_parent(self, index, parent),
            "Component cannot move into that parent"
        );
        use hierarchy::DropTarget;
        let target = if let Some(before) = before {
            let sibling = self.component_index(before)?;
            let sibling_parent = self.parts[sibling]
                .parent
                .as_deref()
                .map(|p| self.component_index(p))
                .transpose()?;
            ensure!(
                sibling_parent == parent,
                "before must be a sibling in the destination parent"
            );
            DropTarget::Before(sibling)
        } else {
            parent.map_or(DropTarget::Root, DropTarget::Inside)
        };
        hierarchy::apply_drop(self, name, target);
        Ok(())
    }
    pub fn patch_component(
        &mut self,
        name: &str,
        fields: &[(String, Option<String>)],
    ) -> Result<()> {
        let index = self.component_index(name)?;
        let mut keys = HashSet::new();
        for (key, _value) in fields {
            ensure!(
                !key.eq_ignore_ascii_case("Parts"),
                "Use tree commands to edit child order"
            );
            ensure!(
                keys.insert(key.to_ascii_lowercase()),
                "Repeated component field"
            );
        }
        let part = &mut self.parts[index];
        for (key, value) in fields {
            if let Some(value) = value {
                *field_mut_or_insert(part, key, "") = value.clone();
            } else {
                part.fields.retain(|(k, _)| !k.eq_ignore_ascii_case(key));
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn typed_layout_rejects_flow_position_and_out_of_bounds_without_writing_defaults() {
        let mut draft = Draft::default();
        draft.create_component("Group", "Row", None).unwrap();
        draft
            .create_component("Child", "Bar", Some("Group"))
            .unwrap();
        let before = draft.clone();
        assert!(
            draft
                .patch_geometry("Child", &[("X".into(), Some("10".into()))])
                .is_err()
        );
        assert!(
            draft
                .patch_geometry("Child", &[("Width".into(), Some("0".into()))])
                .is_err()
        );
        assert!(
            draft
                .patch_geometry("Group", &[("Anchor".into(), Some("TopRight".into()))])
                .is_err()
        );
        assert_eq!(draft, before);
        draft
            .patch_geometry("Child", &[("Width".into(), Some("20".into()))])
            .unwrap();
        let part = &draft.parts[draft.component_index("Child").unwrap()];
        assert_eq!(field(part, "Width"), Some("20"));
        assert!(field(part, "X").is_none());
        assert!(field(part, "Hold").is_none());
    }
    #[test]
    fn commands_use_gui_templates_and_screen_space_hold_polarity() {
        let mut draft = Draft::default();
        draft.insert_template(2, "Status").unwrap();
        draft.validate().unwrap();
        let index = draft.component_index("Status").unwrap();
        assert_eq!(draft.parts[index].children.len(), 2);
        draft.nudge_component("Status", 10., -3.).unwrap();
        let p = &draft.parts[draft.component_index("Status").unwrap()];
        assert_eq!(field(p, "X"), Some("14"));
        assert_eq!(field(p, "Y"), Some("21"));
        let child = p.children[0].clone();
        assert!(draft.nudge_component(&child, 1., 0.).is_err());
        draft.insert_template(1, "Actions").unwrap();
        draft.nudge_component("Actions", 10., -3.).unwrap();
        let p = &draft.parts[draft.component_index("Actions").unwrap()];
        assert_eq!(field(p, "X"), Some("34"));
        assert_eq!(field(p, "Y"), Some("27"));
        draft.validate().unwrap();
    }

    #[test]
    fn late_invalid_field_does_not_keep_earlier_patch_values() {
        let mut draft = Draft::default();
        draft.create_component("Panel", "Bar", None).unwrap();
        let before = draft.clone();

        assert!(
            draft
                .patch_component(
                    "Panel",
                    &[
                        ("X".into(), Some("12".into())),
                        ("Parts".into(), Some("Child".into())),
                    ],
                )
                .is_err()
        );
        assert_eq!(draft, before);
    }

    #[test]
    fn oversized_component_clone_does_not_change_the_draft() {
        let mut draft = Draft::default();
        draft.create_component("Group", "Row", None).unwrap();
        for index in 0..256 {
            draft
                .create_component(&format!("Child{index}"), "Text", Some("Group"))
                .unwrap();
        }
        let before = draft.clone();

        assert!(draft.clone_component("Group", "Copy").is_err());
        assert_eq!(draft, before);
    }
}
