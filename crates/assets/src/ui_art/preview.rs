//! Decode only requested thumbnails, off the UI thread, with bounded caches.
use std::{
    collections::{BTreeMap, HashMap},
    sync::{
        Arc, Mutex, OnceLock,
        atomic::{AtomicU64, Ordering},
        mpsc,
    },
};
use vera20k_core::assets::{
    asset_manager::AssetManager, mix_archive::SharedBytes, mix_hash::mix_hash, pal_file::Palette,
    pcx_file::PcxFile, shp_file::ShpFile,
};

const CACHE_SIZE: usize = 128;
const MAX_EDGE: usize = 192;
const MAX_BYTES: usize = 64 * 1024 * 1024;

pub struct PreviewImage {
    pub image: egui::ColorImage,
    pub original_size: [usize; 2],
    pub frames: usize,
}

#[derive(Clone)]
pub enum ArtPreview {
    Pending,
    Ready(Arc<PreviewImage>),
    Unavailable,
}

#[derive(Clone)]
struct Source {
    bytes: SharedBytes,
    pcx: bool,
    palette: Option<Arc<Palette>>,
}

#[derive(Default)]
struct Cache {
    clock: u64,
    entries: HashMap<String, (u64, ArtPreview)>,
}

struct Request {
    name: String,
    source: Source,
    ctx: egui::Context,
}

pub struct UiArtPreviews {
    id: u64,
    sources: BTreeMap<String, Source>,
    cache: Arc<Mutex<Cache>>,
    worker: OnceLock<Option<mpsc::SyncSender<Request>>>,
}

impl Default for UiArtPreviews {
    fn default() -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(1);
        Self {
            id: NEXT.fetch_add(1, Ordering::Relaxed),
            sources: BTreeMap::new(),
            cache: Arc::new(Mutex::new(Cache::default())),
            worker: OnceLock::new(),
        }
    }
}

impl UiArtPreviews {
    pub(crate) fn load(manager: &AssetManager, choices: &[(String, String)]) -> Self {
        let mut out = Self::default();
        let palette = manager
            .get_ref("sidebar.pal")
            .and_then(|bytes| Palette::from_bytes(bytes).ok())
            .or_else(|| {
                [
                    "sidec01md.mix",
                    "sidec01.mix",
                    "sidenc01.mix",
                    "sidec02md.mix",
                    "sidec02.mix",
                    "sidenc02.mix",
                ]
                .into_iter()
                .find_map(|name| {
                    manager
                        .archive(name)
                        .and_then(|archive| archive.get_by_name("sidebar.pal"))
                        .and_then(|bytes| Palette::from_bytes(bytes).ok())
                })
            })
            .map(Arc::new);
        for (name, source) in choices {
            // choices() has already resolved and bounded the active loose winner.
            // Shared MIX slices retain their backing storage without copying it.
            let bytes = manager.get_shared(name).or_else(|| {
                manager
                    .archive(source)
                    .and_then(|archive| archive.get_shared_by_id(mix_hash(name)))
            });
            if let Some(bytes) = bytes.filter(|bytes| bytes.len() <= MAX_BYTES) {
                out.sources.insert(
                    name.to_ascii_lowercase(),
                    Source {
                        bytes,
                        pcx: name.to_ascii_lowercase().ends_with(".pcx"),
                        palette: palette.clone(),
                    },
                );
            }
        }
        out
    }

    pub fn id(&self) -> u64 {
        self.id
    }

    pub fn request(&self, name: &str, ctx: &egui::Context) -> ArtPreview {
        let name = name.to_ascii_lowercase();
        let Some(source) = self.sources.get(&name) else {
            return ArtPreview::Unavailable;
        };
        {
            let mut cache = self.cache.lock().unwrap();
            cache.clock += 1;
            let clock = cache.clock;
            if let Some((last, preview)) = cache.entries.get_mut(&name) {
                *last = clock;
                return preview.clone();
            }
            if cache.entries.len() >= CACHE_SIZE
                && let Some(oldest) = cache
                    .entries
                    .iter()
                    .min_by_key(|(_, (last, _))| last)
                    .map(|(name, _)| name.clone())
            {
                cache.entries.remove(&oldest);
            }
            cache
                .entries
                .insert(name.clone(), (clock, ArtPreview::Pending));
        }
        let worker = self.worker.get_or_init(|| {
            let (tx, rx) = mpsc::sync_channel::<Request>(32);
            let cache = self.cache.clone();
            std::thread::Builder::new()
                .name("ui-art-thumbnails".into())
                .spawn(move || {
                    while let Ok(job) = rx.recv() {
                        // Scrolling may have evicted this request before decoding it.
                        if !cache.lock().unwrap().entries.contains_key(&job.name) {
                            continue;
                        }
                        let result = decode(&job.source).map_or(ArtPreview::Unavailable, |image| {
                            ArtPreview::Ready(Arc::new(image))
                        });
                        if let Some((_, preview)) = cache.lock().unwrap().entries.get_mut(&job.name)
                        {
                            *preview = result;
                        }
                        job.ctx.request_repaint();
                    }
                })
                .ok()
                .map(|_| tx)
        });
        let Some(worker) = worker else {
            self.cache
                .lock()
                .unwrap()
                .entries
                .insert(name, (0, ArtPreview::Unavailable));
            return ArtPreview::Unavailable;
        };
        match worker.try_send(Request {
            name: name.clone(),
            source: source.clone(),
            ctx: ctx.clone(),
        }) {
            Ok(()) => ArtPreview::Pending,
            Err(mpsc::TrySendError::Full(_)) => {
                self.cache.lock().unwrap().entries.remove(&name);
                ctx.request_repaint_after(std::time::Duration::from_millis(30));
                ArtPreview::Pending
            }
            Err(mpsc::TrySendError::Disconnected(_)) => {
                self.cache
                    .lock()
                    .unwrap()
                    .entries
                    .insert(name, (0, ArtPreview::Unavailable));
                ArtPreview::Unavailable
            }
        }
    }
}

fn thumbnail(
    size: [usize; 2],
    frames: usize,
    mut pixel: impl FnMut(usize, usize) -> [u8; 4],
) -> Option<PreviewImage> {
    let [w, h] = size;
    if w == 0 || h == 0 || w > 4096 || h > 4096 {
        return None;
    }
    let scale = (MAX_EDGE as f32 / w.max(h) as f32).min(1.);
    let tw = (w as f32 * scale).round().max(1.) as usize;
    let th = (h as f32 * scale).round().max(1.) as usize;
    let mut rgba = Vec::with_capacity(tw * th * 4);
    for y in 0..th {
        for x in 0..tw {
            rgba.extend(pixel(x * w / tw, y * h / th));
        }
    }
    Some(PreviewImage {
        image: egui::ColorImage::from_rgba_unmultiplied([tw, th], &rgba),
        original_size: size,
        frames,
    })
}

fn decode(source: &Source) -> Option<PreviewImage> {
    let bytes = &source.bytes;
    if source.pcx {
        let pcx = PcxFile::from_bytes_bounded(bytes, MAX_BYTES).ok()?;
        if pcx.width > 4096 || pcx.height > 4096 {
            return None;
        }
        let mut rgba = pcx.to_rgba(None);
        for color in rgba.as_chunks_mut::<4>().0 {
            if color[..3] == [255, 0, 255] {
                color[3] = 0;
            }
        }
        return thumbnail([pcx.width as usize, pcx.height as usize], 1, |x, y| {
            let index = (y * pcx.width as usize + x) * 4;
            rgba[index..index + 4].try_into().unwrap()
        });
    }
    let palette = source.palette.as_ref()?;
    let size = ShpFile::canvas_size_from_bytes(bytes)
        .ok()?
        .map(usize::from);
    let [fx, fy, fw, fh] = ShpFile::frame_bounds_from_bytes(bytes, 0).ok()?;
    if size.iter().any(|n| *n == 0 || *n > 4096)
        || [fx, fy, fw, fh].iter().any(|n| *n < 0)
        || fw > 4096
        || fh > 4096
    {
        return None;
    }
    let pixels = ShpFile::decode_frame(bytes, 0).ok()?;
    let frames = ShpFile::frame_count_from_bytes(bytes).ok()? as usize;
    thumbnail(size, frames, |x, y| {
        let (x, y) = (x as i32 - fx, y as i32 - fy);
        if x < 0 || y < 0 || x >= fw || y >= fh {
            return [0; 4];
        }
        let index = pixels[(y * fw + x) as usize];
        let color = palette.color(index);
        [color.r, color.g, color.b, if index == 0 { 0 } else { 255 }]
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn wait(previews: &UiArtPreviews, name: &str) -> Arc<PreviewImage> {
        let ctx = egui::Context::default();
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(3);
        loop {
            match previews.request(name, &ctx) {
                ArtPreview::Ready(image) => return image,
                ArtPreview::Unavailable => panic!("missing thumbnail: {name}"),
                ArtPreview::Pending => {
                    assert!(
                        std::time::Instant::now() < deadline,
                        "thumbnail worker timed out"
                    );
                    std::thread::sleep(std::time::Duration::from_millis(1));
                }
            }
        }
    }

    #[test]
    fn shp_preview_keeps_canvas_offset_palette_and_zero_index_transparency() {
        let fixture = crate::test_support::Fixture::new();
        std::fs::copy(fixture.0.join("unittem.pal"), fixture.0.join("sidebar.pal")).unwrap();
        let install = fixture.install();
        let resources = install.mission_resources();
        let image = wait(&resources.ui_art, "GI.SHP");
        assert_eq!(image.original_size, [4, 4]);
        assert_eq!(image.frames, 1);
        assert_eq!(image.image.resolution(), [4, 4]);
        assert_eq!(
            image.image.pixels()[9],
            egui::Color32::from_rgb(60, 80, 100)
        );
        assert_eq!(image.image.pixels()[10], egui::Color32::TRANSPARENT);
        assert_eq!(image.image.pixels()[0], egui::Color32::TRANSPARENT);
        assert_eq!(
            image
                .image
                .pixels()
                .iter()
                .filter(|color| color.a() != 0)
                .count(),
            1
        );
        assert!(Arc::ptr_eq(&image, &wait(&resources.ui_art, "gi.shp")));
    }

    #[test]
    fn pcx_preview_uses_own_colors_magenta_transparency_and_bounded_dimensions() {
        let fixture = crate::test_support::Fixture::new();
        let rgb: Vec<u8> = (0..1024 * 512)
            .flat_map(|i| {
                if i % 1024 < 512 {
                    [255, 0, 255]
                } else {
                    [40, 160, 210]
                }
            })
            .collect();
        let pcx = vera20k_core::assets::pcx_file::encode_direct_rgb(1024, 512, &rgb).unwrap();
        std::fs::write(fixture.0.join("wide.pcx"), pcx).unwrap();
        let install = fixture.install();
        let resources = install.mission_resources();
        let image = wait(&resources.ui_art, "wide.pcx");
        assert_eq!(image.original_size, [1024, 512]);
        assert_eq!(image.image.resolution(), [192, 96]);
        assert_eq!(image.image.pixels()[0], egui::Color32::TRANSPARENT);
        assert_eq!(
            image.image.pixels()[191],
            egui::Color32::from_rgb(40, 160, 210)
        );
    }

    #[test]
    fn refreshed_library_replaces_same_name_bytes_and_palette_without_stale_previews() {
        let fixture = crate::test_support::Fixture::new();
        std::fs::copy(fixture.0.join("unittem.pal"), fixture.0.join("sidebar.pal")).unwrap();
        let old_install = fixture.install();
        let old = old_install.mission_resources();
        assert_eq!(
            wait(&old.ui_art, "gi.shp").image.pixels()[9],
            egui::Color32::from_rgb(60, 80, 100)
        );
        let mut palette = vec![0u8; 768];
        palette[3..6].copy_from_slice(&[50, 10, 20]);
        std::fs::write(fixture.0.join("sidebar.pal"), palette).unwrap();
        let new_install = fixture.install();
        let new = new_install.mission_resources();
        assert_ne!(old.ui_art.id(), new.ui_art.id());
        assert_eq!(
            wait(&new.ui_art, "gi.shp").image.pixels()[9],
            egui::Color32::from_rgb(200, 40, 80)
        );
        assert_eq!(
            wait(&old.ui_art, "gi.shp").image.pixels()[9],
            egui::Color32::from_rgb(60, 80, 100)
        );
    }

    #[test]
    fn broken_and_oversized_shapes_do_not_create_preview_or_unbounded_images() {
        let palette = Some(Arc::new(Palette::from_rgb(|_| [255; 3])));
        for bytes in [vec![], vec![0u8; 32], vec![255u8; 128]] {
            assert!(
                decode(&Source {
                    bytes: Arc::<[u8]>::from(bytes).into(),
                    pcx: false,
                    palette: palette.clone()
                })
                .is_none()
            );
        }
        let fixture = crate::test_support::Fixture::new();
        let mut bytes = std::fs::read(fixture.0.join("gi.shp")).unwrap();
        bytes[2..4].copy_from_slice(&u16::MAX.to_le_bytes());
        assert!(
            decode(&Source {
                bytes: Arc::<[u8]>::from(bytes).into(),
                pcx: false,
                palette
            })
            .is_none()
        );
        assert!(matches!(
            UiArtPreviews::default().request("missing.shp", &egui::Context::default()),
            ArtPreview::Unavailable
        ));
    }
}
