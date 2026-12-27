//! Portable drafts contain map coordinates, intent and region descriptions. Reference pixels
//! are local tracing aids, never embedded in the map or sent to a service.
use super::*;
use crate::flat_view::position;

#[derive(Serialize, Deserialize)]
struct File {
    version: u8,
    size: [u32; 2],
    cells: Vec<(Cell, Kind)>,
    roads: Vec<Road>,
    #[serde(default, skip_serializing_if = "GroundPalette::is_default")]
    palette: GroundPalette,
}
fn size(doc: &MapDocument) -> [u32; 2] {
    [doc.base.header.width, doc.base.header.height]
}

impl Draft {
    pub(super) fn encode(&self, doc: &MapDocument) -> Result<Vec<u8>> {
        for &(_, at) in self.paint.keys() {
            doc.check_cell(at)?;
        }
        for road in &self.roads {
            doc.check_cell(road.start)?;
            doc.check_cell(road.end)?;
        }
        Ok(serde_json::to_vec(&File {
            version: 2,
            size: size(doc),
            cells: self.paint.iter().map(|(&(_, at), &k)| (at, k)).collect(),
            roads: self.roads.clone(),
            palette: self.palette.clone(),
        })?)
    }
    pub(super) fn decode(doc: &MapDocument, bytes: &[u8]) -> Result<Self> {
        let file: File = serde_json::from_slice(bytes)?;
        ensure!(
            matches!(file.version, 1 | 2) && file.size == size(doc),
            tr!(terrain.sketch_invalid)
        );
        ensure!(file.palette.valid(), tr!(terrain.sketch_invalid));
        let mut draft = Draft {
            palette: file.palette,
            ..Default::default()
        };
        for (at, kind) in file.cells {
            doc.check_cell(at)?;
            ensure!(
                kind.layer() != Layer::Roads
                    && draft.palette.contains(kind)
                    && !matches!(kind,Kind::Height(h) if h>terrain_tools::MAX_TERRAIN_LEVEL)
                    && draft.paint.insert((kind.layer(), at), kind).is_none(),
                tr!(terrain.sketch_invalid)
            );
        }
        for road in file.roads {
            doc.check_cell(road.start)?;
            doc.check_cell(road.end)?;
            ensure!(
                road.kind.layer() == Layer::Roads
                    && road.start != road.end
                    && (!matches!(road.kind, Kind::Bridge(_))
                        || road.start[0] == road.end[0]
                        || road.start[1] == road.end[1]),
                tr!(terrain.sketch_invalid)
            );
            draft.roads.push(road);
        }
        Ok(draft)
    }
}

impl Editor {
    pub fn save_sketch(&mut self, as_new: bool) {
        self.save_sketch_with(as_new, |current| {
            let mut picker = dialog();
            if let Some(parent) = current.and_then(Path::parent) {
                picker = picker.set_directory(parent);
            }
            let name = current
                .and_then(Path::file_name)
                .and_then(|s| s.to_str())
                .unwrap_or("terrain.sketch.json");
            picker.set_file_name(name).save_file()
        });
    }
    pub(super) fn save_sketch_with(
        &mut self,
        as_new: bool,
        pick: impl FnOnce(Option<&Path>) -> Option<PathBuf>,
    ) {
        if self.gesture_active() {
            return;
        }
        let current = self.sketch.file.as_ref();
        let (path, expected) = if let Some((path, stamp)) = current.filter(|_| !as_new) {
            (path.clone(), Expected::Exact(Some(*stamp)))
        } else {
            let Some(path) = pick(current.map(|(path, _)| path.as_path())) else {
                return;
            };
            (path, Expected::Capture)
        };
        let result = (|| -> Result<()> {
            let doc = self.document().context(tr!(common.no_editable_map))?;
            let bytes = self.sketch.draft.encode(doc)?;
            let stamp = crate::editor_io::write_checked_file(&path, &bytes, expected)?;
            self.sketch.file = Some((path, stamp));
            self.sketch.saved_id = self.sketch.current_id;
            Ok(())
        })();
        self.sketch.report(result, tr!(terrain.sketch_saved));
    }
    pub fn load_sketch_bytes(&mut self, bytes: &[u8]) -> Result<()> {
        ensure!(
            !self.gesture_active() && !self.sketch.customizing(),
            "Finish the current sketch edit"
        );
        let doc = self.document().context(tr!(common.no_editable_map))?;
        let draft = Draft::decode(doc, bytes)?;
        self.sketch.replace(draft);
        self.sketch.file = None;
        self.sketch.saved_id = self.sketch.current_id;
        self.sketch.reference_tab = false;
        self.sketch.visible = [true; 4];
        Ok(())
    }
    pub fn open_sketch_file(&mut self) {
        let Some(path) = dialog().pick_file() else {
            return;
        };
        if self.sketch.dirty() {
            match rfd::MessageDialog::new()
                .set_title(tr!(terrain.sketch_dirty))
                .set_description(tr!(terrain.sketch_save_before_open))
                .set_buttons(rfd::MessageButtons::YesNoCancel)
                .set_level(rfd::MessageLevel::Warning)
                .show()
            {
                rfd::MessageDialogResult::Yes => {
                    self.save_sketch(false);
                    if self.sketch.dirty() {
                        return;
                    }
                }
                rfd::MessageDialogResult::No => {}
                _ => return,
            }
        }
        let result = self.load_sketch_path(path);
        self.sketch.report(result, tr!(terrain.sketch_loaded));
    }
    pub(super) fn load_sketch_path(&mut self, path: PathBuf) -> Result<()> {
        let bytes = std::fs::read(&path)?;
        self.load_sketch_bytes(&bytes)?;
        // Never let undo bring another file's contents into this save target.
        self.sketch.undo.clear();
        self.sketch.redo.clear();
        self.sketch.file = Some((path, Stamp::bytes(&bytes)));
        Ok(())
    }
}
fn dialog() -> rfd::FileDialog {
    rfd::FileDialog::new().add_filter("Sketch", &["json"])
}

pub(super) struct Reference {
    pub texture: egui::TextureHandle,
    pub opacity: f32,
    pub smoothing: u8,
    pub min_area: usize,
    pub show: bool,
    pub colors: Vec<(Color32, Option<Kind>)>,
    // Sample once at the same positions and fit used by the canvas.
    samples: Vec<(Cell, usize)>,
}
fn distance(a: Color32, b: Color32) -> u32 {
    let [r, g, b] = [
        a.r().abs_diff(b.r()),
        a.g().abs_diff(b.g()),
        a.b().abs_diff(b.b()),
    ];
    [r, g, b].into_iter().map(|v| u32::from(v).pow(2)).sum()
}
impl Reference {
    pub fn load(ctx: &egui::Context, scene: &MapScene, path: &Path) -> Result<Self> {
        let mut reader = image::ImageReader::open(path)?.with_guessed_format()?;
        let mut limits = image::Limits::default();
        limits.max_image_width = Some(8192);
        limits.max_image_height = Some(8192);
        limits.max_alloc = Some(256 * 1024 * 1024);
        reader.limits(limits);
        let image = reader.decode()?;
        let max = ctx.input(|i| i.max_texture_side).min(4096) as u32;
        let pixels = if image.width().max(image.height()) > max {
            image.thumbnail(max, max)
        } else {
            image
        }
        .into_rgba8();
        let size = [pixels.width() as usize, pixels.height() as usize];
        let image = egui::ColorImage::from_rgba_unmultiplied(size, pixels.as_raw());
        let mut bounds = egui::Rect::NOTHING;
        for cell in &scene.cells {
            bounds = bounds.union(egui::Rect::from_center_size(
                position([cell.rx, cell.ry]),
                egui::vec2(60., 30.),
            ));
        }
        let mut samples = Vec::new();
        let mut freq = BTreeMap::<[u8; 3], usize>::new();
        for cell in &scene.cells {
            let at = [cell.rx, cell.ry];
            let uv = (position(at) - bounds.min) / bounds.size();
            let c = image[(
                (uv.x * size[0] as f32) as usize,
                (uv.y * size[1] as f32) as usize,
            )];
            if c.a() < 128 {
                continue;
            }
            let [r, g, b, _] = c.to_srgba_unmultiplied();
            let rgb = [r, g, b].map(|v| v / 16 * 16 + 8);
            *freq.entry(rgb).or_default() += 1;
            samples.push((at, Color32::from_rgb(r, g, b)));
        }
        let mut buckets: Vec<_> = freq.into_iter().collect();
        buckets.sort_by_key(|(_, count)| std::cmp::Reverse(*count));
        let mut colors = Vec::new();
        for ([r, g, b], _) in buckets {
            let c = Color32::from_rgb(r, g, b);
            if colors
                .iter()
                .any(|&(other, _)| distance(c, other) < 32 * 32)
            {
                continue;
            }
            let default = if b > r.saturating_add(30) && b > g {
                Some(Kind::Water)
            } else if g > r && g > b {
                Some(Kind::Land)
            } else if r > g && g > b && r - b > 50 {
                Some(Kind::Plateau)
            } else {
                None
            };
            colors.push((c, default));
            if colors.len() == 8 {
                break;
            }
        }
        ensure!(!colors.is_empty(), tr!(terrain.sketch_transparent));
        let samples = samples
            .into_iter()
            .map(|(at, c)| {
                let i = (0..colors.len())
                    .min_by_key(|&i| distance(c, colors[i].0))
                    .unwrap();
                (at, i)
            })
            .collect();
        Ok(Self {
            texture: ctx.load_texture("sketch-reference", image, egui::TextureOptions::LINEAR),
            colors,
            samples,
            show: true,
            opacity: 0.65,
            smoothing: 1,
            min_area: 4,
        })
    }
    pub fn mapped(&self) -> Vec<((Layer, Cell), Option<Kind>)> {
        let mut cells: HashMap<_, _> = self
            .samples
            .iter()
            .filter_map(|&(at, i)| Some((at, self.colors[i].1?)))
            .collect();
        // A strict majority avoids tie-breaking by iteration order. Transparent
        // pixels and ignored colors never acquire a label.
        for _ in 0..self.smoothing {
            let mut next = cells.clone();
            for (&at, &kind) in &cells {
                let nearby: Vec<_> = terrain_tools::neighbors(at)
                    .filter_map(|n| cells.get(&n).copied())
                    .collect();
                if let Some(&other) = nearby.iter().find(|&&other| {
                    other != kind && nearby.iter().filter(|&&k| k == other).count() >= 3
                }) {
                    next.insert(at, other);
                }
            }
            cells = next;
        }
        let mut result = Vec::with_capacity(cells.len());
        let mut group = Vec::new();
        for &(start, _) in &self.samples {
            let Some(kind) = cells.remove(&start) else {
                continue;
            };
            group.clear();
            group.push(start);
            let mut index = 0;
            while index < group.len() {
                for next in terrain_tools::neighbors(group[index]) {
                    if cells.get(&next) == Some(&kind) {
                        cells.remove(&next);
                        group.push(next);
                    }
                }
                index += 1;
            }
            if group.len() >= self.min_area {
                result.extend(group.iter().map(|&at| ((kind.layer(), at), Some(kind))));
            }
        }
        result
    }
}
