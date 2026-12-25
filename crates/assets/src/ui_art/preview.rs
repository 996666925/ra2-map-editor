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

#[derive(Clone, Copy)]
enum ArtFormat {
    Shp,
    Pcx,
    Picture(image::ImageFormat),
}

#[derive(Clone)]
struct Source {
    bytes: SharedBytes,
    format: ArtFormat,
    palette: Option<Arc<Palette>>,
    asset_palette: Option<Arc<Palette>>,
}

#[derive(Default)]
struct Cache {
    clock: u64,
    entries: HashMap<(String, bool), (u64, ArtPreview)>,
}

struct Request {
    name: (String, bool),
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

/// Available before a map is saved or a game installation is loaded.
pub fn default_image() -> &'static Arc<PreviewImage> {
    static IMAGE: OnceLock<Arc<PreviewImage>> = OnceLock::new();
    IMAGE.get_or_init(|| {
        let pcx = PcxFile::from_bytes(super::DEFAULT_PCX).expect("valid built-in PCX");
        let original_size = [pcx.width as usize, pcx.height as usize];
        Arc::new(PreviewImage {
            image: egui::ColorImage::from_rgba_unmultiplied(original_size, &pcx.to_rgba(None)),
            original_size,
            frames: 1,
        })
    })
}

impl UiArtPreviews {
    pub(crate) fn load(manager: &AssetManager, choices: &[(String, String)]) -> Self {
        let mut out = Self::default();
        let mut palettes = super::palettes::Palettes::new(manager);
        let palette = palettes.sidebar();
        for (name, source) in choices {
            if name.eq_ignore_ascii_case(super::DEFAULT_ART) {
                continue;
            }
            // choices() has already resolved and bounded the active loose winner.
            // Shared MIX slices retain their backing storage without copying it.
            let bytes = manager.get_shared(name).or_else(|| {
                manager
                    .archive(source)
                    .and_then(|archive| archive.get_shared_by_id(mix_hash(name)))
            });
            if let Some(bytes) = bytes.filter(|bytes| bytes.len() <= MAX_BYTES) {
                let name = name.to_ascii_lowercase();
                let format = match name.rsplit('.').next().unwrap_or_default() {
                    "png" => ArtFormat::Picture(image::ImageFormat::Png),
                    "webp" => ArtFormat::Picture(image::ImageFormat::WebP),
                    "pcx" => ArtFormat::Pcx,
                    _ => ArtFormat::Shp,
                };
                out.sources.insert(
                    name.clone(),
                    Source {
                        bytes,
                        format,
                        palette: palette.clone(),
                        asset_palette: if !matches!(format, ArtFormat::Shp) {
                            None
                        } else {
                            palettes.asset(&name, source)
                        },
                    },
                );
            }
        }
        out
    }

    pub fn id(&self) -> u64 {
        self.id
    }

    /// Preview the colors the engine uses for map-owned UI Art.
    pub fn request(&self, name: &str, ctx: &egui::Context) -> ArtPreview {
        self.request_colors(name, ctx, false)
    }

    /// Preview the asset's own palette for recognition in the browser.
    pub fn request_asset(&self, name: &str, ctx: &egui::Context) -> ArtPreview {
        self.request_colors(name, ctx, true)
    }

    fn request_colors(&self, name: &str, ctx: &egui::Context, asset_colors: bool) -> ArtPreview {
        if name.eq_ignore_ascii_case(super::DEFAULT_ART) {
            return ArtPreview::Ready(default_image().clone());
        }
        let name = name.to_ascii_lowercase();
        let Some(source) = self.sources.get(&name) else {
            return ArtPreview::Unavailable;
        };
        // Truecolor pictures, PCX and identical palettes can share one decoded cache entry.
        let asset_colors = asset_colors
            && matches!(source.format, ArtFormat::Shp)
            && source.asset_palette.as_ref().is_some_and(|asset| {
                source
                    .palette
                    .as_ref()
                    .is_none_or(|runtime| !Arc::ptr_eq(asset, runtime))
            });
        let name = (name, asset_colors);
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
            source: Source {
                palette: if asset_colors {
                    source.asset_palette.clone()
                } else {
                    source.palette.clone()
                },
                ..source.clone()
            },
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
    if let ArtFormat::Picture(format) = source.format {
        let mut reader = image::ImageReader::with_format(std::io::Cursor::new(&bytes[..]), format);
        let mut limits = image::Limits::default();
        limits.max_image_width = Some(4096);
        limits.max_image_height = Some(4096);
        limits.max_alloc = Some(MAX_BYTES as u64);
        reader.limits(limits);
        let image = reader.decode().ok()?.into_rgba8();
        return thumbnail(
            [image.width() as usize, image.height() as usize],
            1,
            |x, y| image.get_pixel(x as u32, y as u32).0,
        );
    }
    if matches!(source.format, ArtFormat::Pcx) {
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
        wait_colors(previews, name, false)
    }

    fn wait_colors(previews: &UiArtPreviews, name: &str, asset_colors: bool) -> Arc<PreviewImage> {
        let ctx = egui::Context::default();
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(3);
        loop {
            match previews.request_colors(name, &ctx, asset_colors) {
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
    fn browser_palettes_recognize_cameos_and_art_declarations_without_changing_runtime_colors() {
        let fixture = crate::test_support::Fixture::new();
        for (name, rgb) in [
            ("sidebar.pal", [50, 10, 20]),
            ("cameo.pal", [10, 50, 20]),
            ("brand.pal", [10, 20, 50]),
        ] {
            let mut palette = vec![0; 768];
            palette[3..6].copy_from_slice(&rgb);
            std::fs::write(fixture.0.join(name), palette).unwrap();
        }
        for name in ["adoguico.shp", "renamed.shp", "custom.shp", "repair.shp"] {
            std::fs::copy(fixture.0.join("gi.shp"), fixture.0.join(name)).unwrap();
        }
        std::fs::write(
            fixture.0.join("artmd.ini"),
            b"[UNIT]\nCameo=renamed\n[custom]\nPalette=brand\n",
        )
        .unwrap();
        let install = fixture.install();
        let resources = install.mission_resources();
        for (name, rgb) in [
            ("adoguico.shp", [40, 200, 80]),
            ("renamed.shp", [40, 200, 80]),
            ("custom.shp", [40, 80, 200]),
            ("repair.shp", [200, 40, 80]),
        ] {
            let asset = wait_colors(&resources.ui_art, name, true);
            assert_eq!(
                asset.image.pixels()[9],
                egui::Color32::from_rgb(rgb[0], rgb[1], rgb[2]),
                "{name}"
            );
            let runtime = wait(&resources.ui_art, name);
            assert_eq!(
                runtime.image.pixels()[9],
                egui::Color32::from_rgb(200, 40, 80)
            );
            assert_eq!(asset.image.pixels()[10], egui::Color32::TRANSPARENT);
            assert!(Arc::ptr_eq(
                &asset,
                &wait_colors(&resources.ui_art, name, true)
            ));
            assert!(Arc::ptr_eq(&runtime, &wait(&resources.ui_art, name)));
        }
        // A second resource generation must not retain the previous cameo palette.
        std::fs::copy(fixture.0.join("brand.pal"), fixture.0.join("cameo.pal")).unwrap();
        let refreshed = fixture.install().mission_resources();
        assert_eq!(
            wait_colors(&refreshed.ui_art, "adoguico.shp", true)
                .image
                .pixels()[9],
            egui::Color32::from_rgb(40, 80, 200)
        );
        assert_eq!(
            wait_colors(&resources.ui_art, "adoguico.shp", true)
                .image
                .pixels()[9],
            egui::Color32::from_rgb(40, 200, 80)
        );
    }

    #[test]
    fn cameo_preview_falls_back_without_a_cameo_palette_and_pcx_shares_both_modes() {
        let fixture = crate::test_support::Fixture::new();
        std::fs::copy(fixture.0.join("gi.shp"), fixture.0.join("adoguico.shp")).unwrap();
        std::fs::copy(fixture.0.join("isotem.pal"), fixture.0.join("sidebar.pal")).unwrap();
        let pcx = vera20k_core::assets::pcx_file::encode_direct_rgb(1, 1, &[20, 40, 80]).unwrap();
        std::fs::write(fixture.0.join("badge.pcx"), pcx).unwrap();
        let resources = fixture.install().mission_resources();
        assert_eq!(
            wait_colors(&resources.ui_art, "ADOGUICO.SHP", true)
                .image
                .pixels()[9],
            egui::Color32::from_rgb(60, 80, 100)
        );
        assert_eq!(
            wait(&resources.ui_art, "adoguico.shp").image.pixels()[9],
            egui::Color32::from_rgb(12, 20, 28)
        );
        assert!(Arc::ptr_eq(
            &wait(&resources.ui_art, "badge.pcx"),
            &wait_colors(&resources.ui_art, "badge.pcx", true)
        ));
    }

    #[test]
    fn native_ui_pictures_keep_partial_alpha_and_opaque_magenta_in_both_modes() {
        use vera20k_core::assets::picture_file::{encode_frames, test_webp};
        let fixture = crate::test_support::Fixture::new();
        let pixels = vec![255, 0, 255, 255, 100, 200, 30, 128];
        let png = encode_frames(2, 1, std::slice::from_ref(&pixels)).unwrap();
        let webp = test_webp([2, 1], &[([0, 0, 2, 1], 0, pixels)]);
        std::fs::write(fixture.0.join("icon.png"), png).unwrap();
        std::fs::write(fixture.0.join("icon.webp"), webp).unwrap();
        let resources = fixture.install().mission_resources();
        for name in ["icon.png", "icon.webp"] {
            let image = wait(&resources.ui_art, name);
            assert_eq!(image.original_size, [2, 1]);
            assert_eq!(
                image.image.pixels()[0],
                egui::Color32::from_rgb(255, 0, 255)
            );
            assert_eq!(image.image.pixels()[1].a(), 128);
            assert!(Arc::ptr_eq(
                &image,
                &wait_colors(&resources.ui_art, name, true)
            ));
        }
    }

    #[test]
    fn broken_and_oversized_shapes_do_not_create_preview_or_unbounded_images() {
        let palette = Some(Arc::new(Palette::from_rgb(|_| [255; 3])));
        for bytes in [vec![], vec![0u8; 32], vec![255u8; 128]] {
            assert!(
                decode(&Source {
                    bytes: Arc::<[u8]>::from(bytes).into(),
                    format: ArtFormat::Shp,
                    palette: palette.clone(),
                    asset_palette: None,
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
                format: ArtFormat::Shp,
                palette,
                asset_palette: None,
            })
            .is_none()
        );
        assert!(matches!(
            UiArtPreviews::default().request("missing.shp", &egui::Context::default()),
            ArtPreview::Unavailable
        ));
    }
}
