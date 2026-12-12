use super::*;

/// Editable values shown for one selected object.
///
/// This owns the draft lifecycle and comparison with the backing record; the
/// editor only decides when a dirty draft should be applied.
pub(crate) struct Draft {
    pub(crate) extra: BTreeMap<usize, String>,
    pub(crate) owner: String,
    pub(crate) startup_owner: Option<u8>,
    pub(crate) startup_garrison: Option<String>,
    pub(crate) derelict: bool,
    pub(crate) type_id: String,
    pub(crate) waypoint: u32,
    pub(crate) health: u16,
    pub(crate) facing: u8,
}

impl Default for Draft {
    fn default() -> Self {
        Self {
            extra: BTreeMap::new(),
            owner: String::new(),
            startup_owner: None,
            startup_garrison: None,
            derelict: false,
            type_id: String::new(),
            waypoint: 0,
            health: 256,
            facing: 0,
        }
    }
}

impl Draft {
    pub(super) fn load(&mut self, doc: Option<&MapDocument>, record: Option<&Record>) {
        self.extra.clear();
        self.startup_owner = None;
        self.startup_garrison = None;
        self.derelict = false;
        let Some(record) = record else { return };

        self.startup_owner = doc.and_then(|doc| startup_owner::get(doc, record));
        self.startup_garrison = doc.and_then(|doc| startup_garrison::infantry(doc, record));
        self.derelict = record.derelict;
        let fields = record.fields();
        self.owner = fields.first().cloned().unwrap_or_default();
        self.type_id = record.type_id();
        self.waypoint = record.key.parse().unwrap_or(0);
        self.health = fields
            .get(2)
            .and_then(|value| value.parse().ok())
            .unwrap_or(256);
        self.facing = fields
            .get(if record.section == "Infantry" { 7 } else { 5 })
            .and_then(|value| value.parse().ok())
            .unwrap_or(0);
        for field in object_properties::fields(&record.section) {
            if let Some(value) = fields.get(field.index) {
                self.extra.insert(field.index, value.clone());
            }
        }
    }

    pub(super) fn is_dirty(&self, doc: Option<&MapDocument>, record: Option<&Record>) -> bool {
        let Some(record) = record else { return false };
        if record.section == "Waypoints" {
            return record.key.parse::<u32>().unwrap_or(0) != self.waypoint;
        }
        let fields = record.fields();
        self.type_id != record.type_id()
            || self.derelict != record.derelict
            || doc.is_some_and(|doc| {
                startup_owner::get(doc, record) != self.startup_owner
                    || startup_garrison::infantry(doc, record) != self.startup_garrison
            })
            || (!matches!(record.section.as_str(), "Terrain" | "Smudge")
                && (fields.first() != Some(&self.owner)
                    || fields
                        .get(2)
                        .and_then(|value| value.parse().ok())
                        .unwrap_or(256)
                        != self.health
                    || fields
                        .get(if record.section == "Infantry" { 7 } else { 5 })
                        .and_then(|value| value.parse().ok())
                        .unwrap_or(0)
                        != self.facing
                    || self
                        .extra
                        .iter()
                        .any(|(index, value)| fields.get(*index) != Some(value))))
    }
}
