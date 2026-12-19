//! Native resource browser smoke uses the production service and view state.
use super::*;

#[path = "smoke_game_model.rs"]
mod game_model;

#[path = "smoke_objects.rs"]
mod objects;

fn smoke_rgb_hash(rgba: &[u8]) -> u64 {
    ra2_map_assets::profile::hash_parts(rgba.as_chunks::<4>().0.iter().map(|pixel| &pixel[..3]))
}

impl Browser {
    /// Weak handles observe CPU object releases without retaining their contents.
    /// Renderer caches/readbacks and egui named textures are sampled separately;
    /// none of these counters claim driver VRAM residency or cancelled requests.
    pub(crate) fn smoke_soak_observe(
        &self,
        ctx: &egui::Context,
        scenes: &mut Vec<std::sync::Weak<ra2_map_assets::preview::scene3d::Scene3d>>,
        images: &mut Vec<std::sync::Weak<DecodedImage>>,
    ) -> Result<serde_json::Value> {
        if let Some(error) = &self.error {
            anyhow::bail!("soak 预览失败：{error}");
        }
        if let Some(error) = self
            .renderer3d
            .as_ref()
            .and_then(|renderer| renderer.last_error())
        {
            anyhow::bail!("soak GPU 失败：{error}");
        }
        let old_scenes = scenes.len();
        let old_images = images.len();
        scenes.retain(|scene| scene.strong_count() > 0);
        images.retain(|image| image.strong_count() > 0);
        let released_scenes = old_scenes - scenes.len();
        let released_images = old_images - images.len();
        let mut new_scenes = 0;
        let mut new_images = 0;
        if let Some(view) = &self.view3d {
            let weak = Arc::downgrade(&view.scene);
            if !scenes.iter().any(|old| old.ptr_eq(&weak)) {
                scenes.push(weak);
                new_scenes = 1;
            }
        }
        if let Some(displayed) = &self.displayed {
            let weak = Arc::downgrade(&displayed.image);
            if !images.iter().any(|old| old.ptr_eq(&weak)) {
                images.push(weak);
                new_images = 1;
            }
        }
        if let Some(image) = self.native_context_pixels() {
            let weak = Arc::downgrade(image);
            if !images.iter().any(|old| old.ptr_eq(&weak)) {
                images.push(weak);
                new_images += 1;
            }
        }
        let renderer_stats = self
            .renderer3d
            .as_ref()
            .and_then(|renderer| renderer.resource_stats());
        // A busy renderer mutex yields None, NOT zero. Final drain must poll
        // until a real all-zero snapshot is available, including readbacks.
        let renderer_drained = smoke_renderer_cache_drained(renderer_stats.as_ref());
        let current_texture = self
            .displayed
            .as_ref()
            .map(|displayed| displayed.texture.id());
        let (textures, current_texture_only) = smoke_asset_preview_textures(ctx, current_texture);
        let quiescent = self.request_id.is_none()
            && self.pending_export3d.is_none()
            && self.export_draw3d.is_none()
            && !self.exporter.busy()
            && !self.playing;
        let restored_gi = self
            .displayed
            .as_ref()
            .is_some_and(|displayed| displayed.metadata.name.eq_ignore_ascii_case("gi.shp"));
        Ok(serde_json::json!({
            "new_scenes": new_scenes, "new_images": new_images,
            "released_scenes": released_scenes, "released_images": released_images,
            "live_scenes": scenes.len(), "live_images": images.len(),
            "request_pending": self.request_id.is_some(),
            "export_pending": self.pending_export3d.is_some(),
            "export_callback_retained": self.export_draw3d.is_some(),
            "export_worker_busy": self.exporter.busy(), "playing": self.playing,
            "native_enabled": self.native3d.enabled, "view3d_retained": self.view3d.is_some(),
            "restored_gi": restored_gi, "quiescent": quiescent,
            "renderer_resource_stats":renderer_stats,
            "renderer_stats_available":renderer_stats.is_some(),
            "renderer_cache_and_readbacks_drained":renderer_drained,
            "renderer_resource_scope":"Application-owned caches, targets and readback tickets only; no driver VRAM/allocator residency proof. None means cache lock busy or renderer unavailable, never zero.",
            "egui_asset_preview_textures":textures,
            "egui_current_asset_preview_texture_only":current_texture_only,
            "final_restored_and_drained": restored_gi && quiescent
                && !self.native3d.enabled && self.view3d.is_none() && scenes.is_empty()
                && images.len() == 1 && renderer_drained && current_texture_only,
            "release_scope": "Weak strong_count reached zero for observed Scene3d/DecodedImage; not GPU allocator residency",
        }))
    }

    /// Native smoke observes the same browser and asynchronous service as users.
    pub(crate) fn smoke_probe(&self) -> Result<Option<serde_json::Value>> {
        if let Some(error) = &self.error {
            anyhow::bail!("资源浏览器烟测失败：{error}");
        }
        let Some(displayed) = self
            .displayed
            .as_ref()
            .filter(|_| self.request_id.is_none())
        else {
            return Ok(None);
        };
        let source = self.source.as_ref().context("预览源未挂载")?;
        ensure!(!self.filtered.is_empty(), "资源浏览器目录为空");
        Ok(Some(serde_json::json!({
            "name": displayed.metadata.name, "frame": displayed.metadata.index,
            "resolved_name": displayed.metadata.resolved_name,
            "frame_count": displayed.metadata.count,
            "available_indices": displayed.metadata.available_indices,
            "frame_duration_ms": displayed.metadata.frame_duration_ms,
            "view_note": displayed.metadata.view_note,
            "offset": displayed.metadata.offset,
            "canvas": displayed.canvas, "actual_size": displayed.metadata.actual_size,
            "palette": displayed.metadata.palette, "source": displayed.metadata.source,
            "directory": source.directory, "theater": source.theater,
            "known_files": self.catalog.as_ref().map_or(0, |c| c.entries.len()),
            "rgba_bytes": displayed.image.rgba.len(),
            "canvas_viewport": self.canvas_rect.map(|rect| [rect.width(),rect.height()]),
        })))
    }

    pub(crate) fn smoke_open(&mut self, name: &str, index: usize) {
        self.open_name(name.to_owned(), index);
    }

    pub(crate) fn smoke_expected_error(&self) -> Result<Option<serde_json::Value>> {
        if self.request_id.is_some() {
            return Ok(None);
        }
        ensure!(self.displayed.is_none(), "错误请求仍显示旧资源");
        let error = self.error.as_ref().context("缺失资源请求未报告错误")?;
        ensure!(self.catalog.is_some(), "单资源错误丢失目录");
        Ok(Some(
            serde_json::json!({ "error": error, "catalog_preserved": true }),
        ))
    }

    pub(crate) fn smoke_expected_notice(&self) -> Result<Option<serde_json::Value>> {
        ensure!(self.request_id.is_none(), "未支持格式仍发起解码请求");
        ensure!(
            self.displayed.is_none() && self.selection.is_none(),
            "未支持格式保留旧图像或选择"
        );
        ensure!(
            !self.playing && self.error.is_none(),
            "格式说明与播放或解码错误混淆"
        );
        ensure!(self.catalog.is_some(), "格式说明丢失目录");
        let notice = self.notice.as_ref().context("未支持格式没有说明")?;
        Ok(Some(serde_json::json!({
            "name": self.preferences.name,
            "notice": notice,
            "no_decode_request": true,
            "no_stale_image": true,
            "catalog_preserved": true,
        })))
    }

    pub(crate) fn smoke_play(&mut self) {
        self.preferences.fps = 30.;
        self.playing = true;
        self.presented_at = Instant::now();
    }

    pub(crate) fn smoke_export(&mut self, ctx: &egui::Context, path: PathBuf) -> Result<()> {
        let displayed = self.displayed.as_ref().context("导出烟测没有图像")?;
        let origin = if displayed.metadata.kind == AssetKind::Shp {
            displayed.metadata.offset
        } else {
            [0, 0]
        };
        self.exporter
            .start(ctx, displayed.image.clone(), displayed.canvas, origin, path)
    }

    pub(crate) fn smoke_verify_export(&self, path: &std::path::Path) -> Result<bool> {
        if self.exporter.busy() {
            return Ok(false);
        }
        let displayed = self.displayed.as_ref().context("导出烟测丢失图像")?;
        let image = image::open(path)?.to_rgba8();
        ensure!(
            [image.width(), image.height()] == displayed.canvas,
            "PNG 完整画布尺寸错误"
        );
        let mut expected = vec![0; image.as_raw().len()];
        let offset = if displayed.metadata.kind == AssetKind::Shp {
            displayed.metadata.offset
        } else {
            [0, 0]
        };
        for y in 0..displayed.image.info.height {
            for x in 0..displayed.image.info.width {
                let dx = i64::from(x) + i64::from(offset[0]);
                let dy = i64::from(y) + i64::from(offset[1]);
                if dx >= 0
                    && dy >= 0
                    && dx < i64::from(image.width())
                    && dy < i64::from(image.height())
                {
                    let source = ((y * displayed.image.info.width + x) * 4) as usize;
                    let target = ((dy as u32 * image.width() + dx as u32) * 4) as usize;
                    expected[target..target + 4]
                        .copy_from_slice(&displayed.image.rgba[source..source + 4]);
                }
            }
        }
        ensure!(image.as_raw() == &expected, "导出 PNG 与预览源 RGBA 不一致");
        Ok(true)
    }
}

// All fixture pixels below are authored here, not extracted from game archives.
const SMOKE_PCX: &str = "__editor_smoke_color.pcx";
const SMOKE_PNG: &str = "__editor_smoke_color.png";
const SMOKE_APNG: &str = "__editor_smoke_frames.apng";
const SMOKE_WEBP: &str = "__editor_smoke_color.webp";
const SMOKE_TWIN: &str = "__editor_smoke_twin.png";
const SMOKE_TMP: &str = "__editor_smoke_sparse.tem";
const SMOKE_PAL: &str = "__editor_smoke_palette.pal";
const SMOKE_DELAYS: [u16; 3] = [0, 80, 160];

// A lossless RIFF/WEBP VP8L encoding of smoke_picture(0), generated with
// Pillow's lossless=True, exact=True. No PNG payload or copyrighted imagery.
// Keeping the tiny encoding here avoids enabling a production encoder dependency.
const SMOKE_WEBP_BYTES: &[u8] = &[
    0x52, 0x49, 0x46, 0x46, 0x4c, 0x00, 0x00, 0x00, 0x57, 0x45, 0x42, 0x50, 0x56, 0x50, 0x38, 0x4c,
    0x40, 0x00, 0x00, 0x00, 0x2f, 0x3f, 0xc0, 0x0f, 0x10, 0x1f, 0x20, 0x10, 0x20, 0x53, 0x4a, 0x0c,
    0x98, 0xa4, 0xa6, 0x6d, 0x03, 0x86, 0x49, 0x3a, 0xf8, 0xc3, 0xeb, 0x5f, 0x21, 0x01, 0xf1, 0xff,
    0x8c, 0x35, 0x92, 0x33, 0x04, 0x24, 0x44, 0x96, 0xf3, 0x5c, 0xf0, 0x0f, 0x71, 0x74, 0x13, 0x44,
    0x02, 0x24, 0x9e, 0xf4, 0xa4, 0x27, 0x4d, 0x0c, 0xa0, 0x45, 0xf4, 0x7f, 0x02, 0x82, 0x43, 0xdf,
    0x8e, 0x45, 0xdf, 0x00,
];

fn smoke_picture(frame: usize) -> Vec<u8> {
    let colors = [
        [255, 0, 255, 255],
        [17, 73, 129, 128],
        [51, 201, 91, 255],
        [29, 43, 211, 0],
    ];
    let mut rgba = Vec::with_capacity(64 * 64 * 4);
    for y in 0..64 {
        for x in 0..64 {
            let mut pixel = colors[usize::from(x >= 32) + 2 * usize::from(y >= 32)];
            for _ in 0..frame {
                pixel[..3].rotate_left(1);
            }
            if frame != 0 && (x / 8 + y / 8) % 2 == 0 {
                for channel in &mut pixel[..3] {
                    *channel = 255 - *channel;
                }
            }
            rgba.extend_from_slice(&pixel);
        }
    }
    rgba
}

fn smoke_mask() -> Vec<u8> {
    let colors = [
        [220, 160, 70, 100],
        [40, 210, 120, 255],
        [180, 20, 240, 64],
        [0, 90, 30, 0],
    ];
    (0..64)
        .flat_map(|y| {
            (0..64).flat_map(move |x| colors[usize::from(x >= 32) + 2 * usize::from(y >= 32)])
        })
        .collect()
}

fn smoke_palette(index: u8) -> [u8; 3] {
    [
        index % 64,
        ((u16::from(index) * 3) % 64) as u8,
        ((u16::from(index) * 5) % 64) as u8,
    ]
}

fn smoke_put(bytes: &mut [u8], offset: usize, value: u32) {
    bytes[offset..offset + 4].copy_from_slice(&value.to_le_bytes());
}

fn smoke_tmp_bytes() -> Vec<u8> {
    // Sparse 2x2 template: first valid slot is 1, then 3. Slot 1 has
    // a nonzero stored origin, negative extra origin, extra holes and raw Z.
    let mut bytes = vec![0; 32];
    for (i, value) in [2, 2, 60, 30].into_iter().enumerate() {
        smoke_put(&mut bytes, i * 4, value);
    }
    for (slot, color, depth) in [(1, 0, 19), (3, 2, 71)] {
        let mut cell = vec![0; 52 + 900];
        smoke_put(&mut cell, 0, 123);
        smoke_put(&mut cell, 4, (-87i32) as u32);
        smoke_put(&mut cell, 12, 52 + 900);
        smoke_put(&mut cell, 36, if slot == 1 { 3 } else { 2 });
        cell[52..].fill(color);
        cell.extend_from_slice(&[depth; 900]);
        if slot == 1 {
            smoke_put(&mut cell, 20, 119);
            smoke_put(&mut cell, 24, (-90i32) as u32);
            smoke_put(&mut cell, 28, 8);
            smoke_put(&mut cell, 32, 4);
            let extra = cell.len() as u32;
            smoke_put(&mut cell, 8, extra);
            cell.extend((0..32).map(|i| if i % 3 == 0 { 0 } else { 5 }));
            let extra_z = cell.len() as u32;
            smoke_put(&mut cell, 16, extra_z);
            cell.extend_from_slice(&[201; 32]);
        }
        let offset = bytes.len() as u32;
        smoke_put(&mut bytes, 16 + slot * 4, offset);
        bytes.extend(cell);
    }
    bytes
}

// Independent fixture oracle: literal cell placement and coverage, no call to
// the preview decoder under test. Palette-zero diamond pixels remain opaque.
fn smoke_tmp_expected(whole: bool, depth: bool) -> ([u32; 2], [i32; 2], Vec<u8>) {
    let (size, origin) = if whole {
        ([90, 48], [-30, 27])
    } else {
        ([64, 33], [-4, -3])
    };
    let mut rgba = vec![0; size[0] as usize * size[1] as usize * 4];
    let mut zs = vec![i32::MAX; rgba.len() / 4];
    let mut paint = |x: i32, y: i32, color: u8, z: u8, base: i32| {
        let x = (x - origin[0]) as usize;
        let y = (y - origin[1]) as usize;
        let at = y * size[0] as usize + x;
        if !whole || base + i32::from(z) <= zs[at] {
            zs[at] = base + i32::from(z);
            let rgb = if depth {
                [z; 3]
            } else {
                smoke_palette(color).map(|c| c * 4)
            };
            rgba[at * 4..at * 4 + 3].copy_from_slice(&rgb);
            rgba[at * 4 + 3] = 255;
        }
    };
    for (slot, color, z) in [(1, 0, 19), (3, 2, 71)] {
        if !whole && slot != 1 {
            continue;
        }
        let (left, top, base) = if !whole {
            (0, 0, 0)
        } else if slot == 1 {
            (0, 30, -45)
        } else {
            (-30, 45, -60)
        };
        for y in 0..30 {
            let width = if y < 15 { (y + 1) * 4 } else { (29 - y) * 4 };
            for x in (60 - width) / 2..(60 + width) / 2 {
                paint(left + x, top + y, color, z, base);
            }
        }
        if slot == 1 {
            for y in 0..4 {
                for x in 0..8 {
                    if (y * 8 + x) % 3 != 0 {
                        paint(left - 4 + x, top - 3 + y, 5, 201, base);
                    }
                }
            }
        }
    }
    (size, origin, rgba)
}

impl Browser {
    pub(crate) fn smoke_source(
        mut source: PreviewSource,
        output: &std::path::Path,
    ) -> Result<PreviewSource> {
        use ra2_map_assets::map_resources::ResourcePath;
        use vera20k_core::assets::{
            pcx_file::encode_direct_rgb,
            picture_file::{encode_frames, encode_timed_frames},
        };
        let output = output.canonicalize()?;
        let game = source.directory.canonicalize()?;
        ensure!(!output.starts_with(&game), "烟测输出不能位于游戏目录内");
        let root = output.join("browser-fixtures");
        std::fs::create_dir_all(&root)?;
        let root = root.canonicalize()?;
        ensure!(
            root.starts_with(&output) && !root.starts_with(&game),
            "烟测夹具目录不能指向游戏目录或输出目录外"
        );
        let picture = smoke_picture(0);
        let rgb: Vec<_> = picture
            .as_chunks::<4>()
            .0
            .iter()
            .flat_map(|pixel| pixel[..3].iter().copied())
            .collect();
        std::fs::write(root.join(SMOKE_PCX), encode_direct_rgb(64, 64, &rgb)?)?;
        std::fs::write(root.join(SMOKE_PNG), encode_frames(64, 64, &[picture])?)?;
        std::fs::write(
            root.join("__editor_smoke_color.mask.png"),
            encode_frames(64, 64, &[smoke_mask()])?,
        )?;
        let frames: Vec<_> = (0..3).map(smoke_picture).collect();
        std::fs::write(
            root.join(SMOKE_APNG),
            encode_timed_frames(64, 64, &frames, &SMOKE_DELAYS)?,
        )?;
        ensure!(
            SMOKE_WEBP_BYTES.starts_with(b"RIFF") && &SMOKE_WEBP_BYTES[8..12] == b"WEBP",
            "WebP 夹具签名错误"
        );
        std::fs::write(root.join(SMOKE_WEBP), SMOKE_WEBP_BYTES)?;
        std::fs::write(root.join("__editor_smoke_twin.webp"), SMOKE_WEBP_BYTES)?;
        ensure!(
            !root.join(SMOKE_TWIN).exists(),
            "PNG/WebP fallback 夹具不能存在同名 PNG"
        );
        std::fs::write(root.join(SMOKE_TMP), smoke_tmp_bytes())?;
        let palette: Vec<_> = (0..=255).flat_map(smoke_palette).collect();
        std::fs::write(root.join(SMOKE_PAL), palette)?;
        // Author fixtures before mounting/materializing the source overlay.
        let (vxl, hva) = smoke_voxel_animation();
        std::fs::write(root.join(SMOKE_VXL), vxl)?;
        std::fs::write(root.join(SMOKE_HVA), hva)?;
        std::fs::write(
            output.join("browser-fixtures.json"),
            serde_json::to_vec_pretty(&serde_json::json!({
                "origin": "procedurally authored synthetic fixtures; no game assets copied",
                "directory": root,
                "pictures": {"size": [64,64], "alpha": "opaque, half-alpha and transparent quadrants",
                    "animation_frames": 3, "frame_delays_ms": SMOKE_DELAYS, "pattern": "per-frame color rotations and 8px checker pattern"},
                "webp": "actual lossless RIFF/WEBP VP8L; direct and missing-PNG twin lookup",
                "tmp": {"grid": [2,2], "available_indices": [1,3], "extra": "negative origin and transparent holes", "depths": [19,71,201]},
                "voxel_animation": {"vxl": SMOKE_VXL, "hva": SMOKE_HVA,
                    "sections": ["hull", "fin"], "frames": 2,
                    "frame1_fin_translation": [8,0,3],
                    "origin": "hand-authored span tables and HVA matrices; no test-support feature"},
                "coverage": "synthetic decoder/UI checks only, not additional real-game format coverage"
            }))?,
        )?;
        source
            .resources
            .get_or_insert_with(Default::default)
            .high_priority
            .insert(0, ResourcePath::map(root));
        // The supplied revision describes the original sources, not this overlay.
        source.revision.clear();
        Ok(source)
    }

    pub(crate) fn smoke_mount_source(&mut self, source: PreviewSource) {
        self.preferences.map_source = true;
        self.preferences.theater = source.theater.clone();
        self.followed_map = Some(source.clone());
        self.mount(source, false);
    }

    pub(crate) fn smoke_current_source(&self) -> Result<PreviewSource> {
        self.source.clone().context("烟测没有资源源")
    }

    pub(crate) fn smoke_stage_name(stage: u8) -> &'static str {
        match stage {
            11 => "browser-pcx-key",
            12 => "browser-pcx-opaque",
            13 => "browser-png",
            14 => "browser-apng-first",
            15 => "browser-apng-skip",
            16 => "browser-apng-backward",
            17 => "browser-apng-native-playback",
            18 => "browser-webp",
            19 => "browser-webp-twin",
            20 => "browser-mask-red",
            21 => "browser-mask-green",
            22 => "browser-mask-blue",
            23 => "browser-mask-alpha",
            24 => "browser-tmp-sparse",
            25 => "browser-tmp-template",
            26 => "browser-tmp-depth",
            27 => "browser-tmp-template-depth",
            28 => "browser-final-restored",
            29 => "browser-3d-studio",
            30 => "browser-3d-orbit",
            31 => "browser-3d-orthographic",
            32 => "browser-3d-game-vpl",
            33 => "browser-3d-hidden-part",
            34 => "browser-3d-turret",
            35 => "browser-3d-second-model",
            36 => "browser-3d-third-model",
            37 => "browser-3d-real-hva-frame0",
            38 => "browser-3d-real-hva-frame1",
            39 => "browser-3d-fixednative",
            40 => "browser-3d-free-restored",
            41 => "browser-3d-hva-frame0",
            42 => "browser-3d-hva-frame1",
            43 => "browser-3d-normals",
            44 => "browser-3d-unlit",
            45 => "browser-3d-final-restored",
            46 => "glb-real-cube",
            47 => "glb-cube-input-orbit",
            48 => "glb-cube-input-pan-zoom",
            49 => "glb-cube-orthographic-fit",
            50 => "glb-synthetic-sidecars-on",
            51 => "glb-synthetic-sidecars-off",
            52 => "glb-real-drone-rest",
            53 => "glb-drone-seconds-a",
            54 => "glb-drone-seconds-b",
            55 => "glb-drone-playback",
            56 => "glb-drone-export-frozen",
            57 => "glb-drone-export-live-changed",
            58 => "glb-source-b-cube",
            59 => "glb-source-a-drone",
            60 => "glb-back-to-vxl",
            61 => "glb-final-gi",
            62 => "art-drone-raw",
            63 => "art-drone-game-rest",
            64 => "art-drone-game-frames",
            65 => "art-drone-back-to-raw",
            66 => "art-final-gi",
            67 => "objects-infantry-ready",
            68 => "objects-infantry-walk",
            69 => "objects-placed-native",
            70 => "objects-placed-controls",
            71 => "objects-final-gi",
            72 => "audio-standalone-wav",
            73 => "audio-play-pause-seek",
            74 => "audio-bag-directory",
            75 => "audio-bag-entry",
            76 => "audio-source-switch",
            77 => "audio-final-gi",
            78 => "video-logo-paused",
            79 => "video-play-pause",
            80 => "video-nonzero-seek",
            81 => "video-backward-seek",
            82 => "video-muted",
            83 => "video-ra2ts-large",
            84 => "video-ra2ts-small",
            85 => "video-core-webm-fixture",
            86 => "video-final-gi",
            87 => "vehicle-map-record",
            _ => "browser-unknown-stage",
        }
    }

    pub(crate) fn smoke_reset_options(&mut self) {
        self.pause();
        self.options = PreviewOptions::default();
        self.preferences.palette.clear();
    }

    pub(crate) fn smoke_begin_fixture(&mut self, stage: u8) -> Result<()> {
        if stage == 17 {
            ensure!(
                self.displayed
                    .as_ref()
                    .is_some_and(|d| d.metadata.index == 1),
                "APNG 播放必须从回退后的第 1 帧开始"
            );
            self.preferences.native_timing = true;
            self.preferences.fps = 1.; // Native 80ms timing, not this fallback FPS.
            self.playing = true;
            self.presented_at = Instant::now();
            return Ok(());
        }
        self.smoke_reset_options();
        let (name, index) = match stage {
            11 | 12 => {
                self.options.pcx_color_key = stage == 11;
                (SMOKE_PCX, 0)
            }
            13 => (SMOKE_PNG, 0),
            14..=16 => (
                SMOKE_APNG,
                if stage == 14 {
                    0
                } else if stage == 15 {
                    2
                } else {
                    1
                },
            ),
            18 => (SMOKE_WEBP, 0),
            19 => (SMOKE_TWIN, 0),
            20..=23 => {
                self.options.picture_view = [
                    PictureView::MaskRed,
                    PictureView::MaskGreen,
                    PictureView::MaskBlue,
                    PictureView::MaskAlpha,
                ][usize::from(stage - 20)];
                (SMOKE_PNG, 0)
            }
            24..=27 => {
                self.preferences.palette = SMOKE_PAL.into();
                self.options.tmp_template = stage == 25 || stage == 27;
                self.options.tmp_depth = stage >= 26;
                (SMOKE_TMP, 0)
            }
            _ => anyhow::bail!("未知合成夹具阶段 {stage}"),
        };
        self.smoke_open(name, index);
        Ok(())
    }

    pub(crate) fn smoke_fixture_probe(&mut self, stage: u8) -> Result<Option<serde_json::Value>> {
        let Some(mut probe) = self.smoke_probe()? else {
            return Ok(None);
        };
        if stage == 17 {
            if self
                .displayed
                .as_ref()
                .is_some_and(|d| d.metadata.index == 1)
            {
                return Ok(None);
            }
            self.pause();
        }
        let displayed = self.displayed.as_ref().context("夹具图像未就绪")?;
        let selected = self.selection.as_ref().context("夹具选择未就绪")?;
        ensure!(selected.name == displayed.metadata.name, "夹具仍显示旧图像");
        let (name, index, count, expected) = match stage {
            11 | 12 => {
                let mut pixels = smoke_picture(0);
                for p in pixels.as_chunks_mut::<4>().0.iter_mut() {
                    p[3] = if stage == 11 && p[..3] == [255, 0, 255] {
                        0
                    } else {
                        255
                    };
                }
                (SMOKE_PCX, 0, 1, pixels)
            }
            13 | 18 | 19 => (
                if stage == 13 {
                    SMOKE_PNG
                } else if stage == 18 {
                    SMOKE_WEBP
                } else {
                    SMOKE_TWIN
                },
                0,
                1,
                smoke_picture(0),
            ),
            14..=17 => {
                let index = match stage {
                    14 => 0,
                    16 => 1,
                    _ => 2,
                };
                ensure!(
                    displayed.metadata.frame_duration_ms == Some(u32::from(SMOKE_DELAYS[index])),
                    "APNG 帧时长错误"
                );
                (SMOKE_APNG, index, 3, smoke_picture(index))
            }
            20..=23 => {
                let channel = usize::from(stage - 20);
                let pixels = smoke_mask()
                    .as_chunks::<4>()
                    .0
                    .iter()
                    .flat_map(|p| [p[channel], p[channel], p[channel], 255])
                    .collect();
                ensure!(
                    displayed
                        .metadata
                        .view_note
                        .contains("__editor_smoke_color.mask.png"),
                    "遮罩来源未报告"
                );
                (SMOKE_PNG, 0, 1, pixels)
            }
            24..=27 => {
                let (size, offset, pixels) =
                    smoke_tmp_expected(stage == 25 || stage == 27, stage >= 26);
                ensure!(
                    displayed.canvas == size && displayed.metadata.offset == offset,
                    "TMP 模板边界或原点错误"
                );
                ensure!(
                    displayed.metadata.available_indices == [1, 3],
                    "TMP 稀疏槽位被重编号"
                );
                (SMOKE_TMP, 1, 4, pixels)
            }
            _ => anyhow::bail!("未知夹具阶段 {stage}"),
        };
        ensure!(
            displayed.metadata.name == name
                && displayed.metadata.index == index
                && displayed.metadata.count == count,
            "夹具名称、帧号或帧数错误"
        );
        if stage <= 23 {
            ensure!(displayed.canvas == [64, 64], "真彩夹具尺寸错误");
        }
        if stage == 18 || stage == 19 {
            let resolved = if stage == 18 {
                SMOKE_WEBP
            } else {
                "__editor_smoke_twin.webp"
            };
            ensure!(
                displayed.metadata.resolved_name == resolved,
                "未解析到真实 WebP 夹具"
            );
        }
        ensure!(
            displayed.image.rgba == expected,
            "阶段 {stage} 的源 RGBA 与独立合成夹具预期不一致"
        );
        let rect = self.canvas_rect.context("夹具没有真实窗口画布")?;
        ensure!(
            rect.width() > 32. && rect.height() > 32.,
            "夹具窗口画布被挤出可视区"
        );
        probe["coverage"] = "synthetic-fixture".into();
        probe["pixel_exact"] = true.into();
        probe["stage"] = stage.into();
        probe["native_timing"] = self.preferences.native_timing.into();
        Ok(Some(probe))
    }

    /// Sample only opaque, flat interiors; transparent RGB is checked above,
    /// while visual alpha/checkerboard appearance remains a manual screenshot check.
    pub(crate) fn smoke_fixture_window(
        &mut self,
        ctx: &egui::Context,
        image: &egui::ColorImage,
    ) -> Result<usize> {
        let displayed = self.displayed.as_ref().context("窗口验收没有夹具图像")?;
        let rect = self.canvas_rect.context("窗口验收没有画布")?;
        let size = egui::vec2(displayed.canvas[0] as f32, displayed.canvas[1] as f32);
        let (zoom, pan) = self.camera.view(rect.size(), size);
        let bounds = egui::Rect::from_center_size(rect.center() + pan, size * zoom);
        let [width, height] = image.resolution();
        let rgba = &displayed.image.rgba;
        let w = displayed.canvas[0] as usize;
        let h = displayed.canvas[1] as usize;
        let mut samples = 0;
        for y in 1..h.saturating_sub(1) {
            for x in 1..w.saturating_sub(1) {
                if !(y * w + x).is_multiple_of(29) {
                    continue;
                }
                let at = (y * w + x) * 4;
                let expected = &rgba[at..at + 4];
                if expected[3] != 255
                    || [-1isize, 0, 1].into_iter().any(|dy| {
                        [-1isize, 0, 1].into_iter().any(|dx| {
                            let other =
                                (((y as isize + dy) as usize) * w + (x as isize + dx) as usize) * 4;
                            &rgba[other..other + 4] != expected
                        })
                    })
                {
                    continue;
                }
                let point = bounds.min + egui::vec2(x as f32 + 0.5, y as f32 + 0.5) * zoom;
                if !rect.contains(point) {
                    continue;
                }
                let px = (point.x * ctx.pixels_per_point()).floor() as usize;
                let py = (point.y * ctx.pixels_per_point()).floor() as usize;
                ensure!(px < width && py < height, "画布样本不在原生窗口截图内");
                let actual = image.pixels()[py * width + px].to_array();
                ensure!(
                    (0..3).all(|c| actual[c].abs_diff(expected[c]) <= 3),
                    "原生窗口像素不匹配 ({px},{py}): {actual:?}, expected {expected:?}"
                );
                samples += 1;
                if samples == 64 {
                    return Ok(samples);
                }
            }
        }
        ensure!(samples >= 4, "真实窗口可验证的夹具像素不足: {samples}");
        Ok(samples)
    }
}

/// Project a source texel center to a physical pixel, then invert that pixel's
/// center. Under minification some texels have no screen sample: never compare
/// their color against a neighboring texel. Stay inside the entire clip cell.
fn smoke_nearest_window_pixel(
    source: [usize; 2],
    size: [usize; 2],
    bounds: egui::Rect,
    clip: egui::Rect,
    ppp: f32,
    window: [usize; 2],
) -> Option<[usize; 2]> {
    if !ppp.is_finite() || ppp <= 0. {
        return None;
    }
    let mut pixel = [0; 2];
    for axis in 0..2 {
        let (min, max, clip_min, clip_max) = if axis == 0 {
            (bounds.min.x, bounds.max.x, clip.min.x, clip.max.x)
        } else {
            (bounds.min.y, bounds.max.y, clip.min.y, clip.max.y)
        };
        if size[axis] == 0
            || source[axis] >= size[axis]
            || ![min, max, clip_min, clip_max].iter().all(|v| v.is_finite())
            || max <= min
            || clip_max <= clip_min
        {
            return None;
        }
        let min = f64::from(min);
        let span = f64::from(max) - min;
        let ppp = f64::from(ppp);
        let projected = (min + (source[axis] as f64 + 0.5) * span / size[axis] as f64) * ppp;
        let physical = projected.floor();
        if physical < 0. || physical >= window[axis] as f64 {
            return None;
        }
        // Conservative interior samples avoid scissor rounding and quad edges.
        if physical / ppp < f64::from(clip_min) || (physical + 1.) / ppp > f64::from(clip_max) {
            return None;
        }
        let selected = ((physical + 0.5) / ppp - min) * size[axis] as f64 / span;
        let texel = source[axis] as f64;
        // Exact nearest-neighbor boundary ties are implementation-sensitive.
        // Reject those coordinates, never choose a color based on the screenshot.
        if selected <= texel + 1e-6 || selected >= texel + 1. - 1e-6 {
            return None;
        }
        pixel[axis] = physical as usize;
    }
    Some(pixel)
}

pub(super) fn smoke_nearest_opaque_window(
    rgba: &[u8],
    size: [usize; 2],
    bounds: egui::Rect,
    clip: egui::Rect,
    ppp: f32,
    image: &egui::ColorImage,
) -> Result<serde_json::Value> {
    ensure!(
        size[0].checked_mul(size[1]).and_then(|n| n.checked_mul(4)) == Some(rgba.len()),
        "fixednative 源 RGBA 尺寸不匹配"
    );
    let [width, height] = image.resolution();
    let mut samples = 0usize;
    let mut opaque = 0usize;
    let mut max_rgb_error = 0u8;
    let mut examples = Vec::new();
    for y in 0..size[1] {
        for x in 0..size[0] {
            let at = (y * size[0] + x) * 4;
            let expected = &rgba[at..at + 4];
            if expected[3] != 255 {
                continue;
            }
            opaque += 1;
            let Some([px, py]) =
                smoke_nearest_window_pixel([x, y], size, bounds, clip, ppp, [width, height])
            else {
                continue;
            };
            let actual = image.pixels()[py * width + px].to_array();
            let error = (0..3)
                .map(|c| actual[c].abs_diff(expected[c]))
                .max()
                .unwrap_or(0);
            ensure!(
                error <= 3 && actual[3] == 255,
                "fixednative 窗口 nearest 像素不匹配 source=({x},{y}) window=({px},{py}): {actual:?}, expected {expected:?}"
            );
            max_rgb_error = max_rgb_error.max(error);
            samples += 1;
            if examples.len() < 64 {
                examples.push(
                    serde_json::json!({"source": [x,y], "window_physical": [px,py],
                    "expected_rgba": expected, "actual_rgba": actual}),
                );
            }
        }
    }
    ensure!(
        samples >= 4,
        "fixednative 窗口 nearest 可验证不透明源像素不足: {samples}; source opaque={opaque}, size={size:?}, bounds={bounds:?}, clip={clip:?}, ppp={ppp}"
    );
    Ok(serde_json::json!({
        "window_opaque_pixel_samples": samples, "source_opaque_pixels": opaque,
        "unsampled_opaque_pixels": opaque - samples,
        "max_rgb_error": max_rgb_error, "allowed_rgb_error": 3,
        "minimum_samples": 4, "sample_examples": examples,
        "sampling": "source texel center -> physical pixel -> inverse nearest texel identity; opaque only; all eligible texels checked; clip interior; no flat-neighborhood or stride filter",
        "pixels_per_point": ppp, "window_size": [width,height],
        "image_bounds_points": [bounds.min.x,bounds.min.y,bounds.max.x,bounds.max.y],
        "clip_points": [clip.min.x,clip.min.y,clip.max.x,clip.max.y],
        "matches_production_rgba": true,
    }))
}

const SMOKE_VXL: &str = "__editor_smoke_pose.vxl";
const SMOKE_HVA: &str = "__editor_smoke_pose.hva";

/// Independently authored binary fixture, not Fixture/test_support or game data.
/// Two non-overlapping, asymmetric limbs; HVA moves only the fin in frame 1.
fn smoke_voxel_animation() -> (Vec<u8>, Vec<u8>) {
    let identity = [1f32, 0., 0., 0., 0., 1., 0., 0., 0., 0., 1., 0.];
    let mut body = Vec::new();
    let mut tails = Vec::new();
    for (size, bounds, color) in [
        ([3u8, 2, 1], [-6f32, -3., 0., 6., 3., 3.], 43u8),
        ([1u8, 1, 2], [-2f32, 4., 2., 2., 6., 8.], 57u8),
    ] {
        let columns = usize::from(size[0]) * usize::from(size[1]);
        let stride = u32::from(size[2]) * 2 + 3;
        let start = body.len() as u32;
        for col in 0..columns {
            body.extend((col as u32 * stride).to_le_bytes());
        }
        let end = body.len() as u32;
        for col in 0..columns {
            body.extend(((col as u32 + 1) * stride - 1).to_le_bytes());
        }
        let spans = body.len() as u32;
        for col in 0..columns {
            body.extend([0, size[2]]);
            for _ in 0..size[2] {
                body.extend([color + col as u8, 7]);
            }
            body.push(size[2]);
        }
        for offset in [start, end, spans] {
            tails.extend(offset.to_le_bytes());
        }
        tails.extend(1f32.to_le_bytes());
        for value in identity {
            tails.extend(value.to_le_bytes());
        }
        for value in bounds {
            tails.extend(value.to_le_bytes());
        }
        tails.extend([size[0], size[1], size[2], 4]);
    }
    let mut vxl = b"Voxel Animation\0".to_vec();
    for word in [1u32, 2, 2, body.len() as u32] {
        vxl.extend(word.to_le_bytes());
    }
    vxl.extend([0; 770]);
    for (number, name) in ["hull", "fin"].into_iter().enumerate() {
        let mut header = [0u8; 28];
        header[..name.len()].copy_from_slice(name.as_bytes());
        header[16..20].copy_from_slice(&(number as u32).to_le_bytes());
        vxl.extend(header);
    }
    vxl.extend(body);
    vxl.extend(tails);
    let mut hva = vec![0u8; 16];
    hva.extend(2u32.to_le_bytes()); // Frames.
    hva.extend(2u32.to_le_bytes()); // Sections.
    for name in ["hull", "fin"] {
        let mut section = [0u8; 16];
        section[..name.len()].copy_from_slice(name.as_bytes());
        hva.extend(section);
    }
    for frame in 0..2 {
        for section in 0..2 {
            let mut matrix = identity;
            if frame == 1 && section == 1 {
                matrix[3] = 8.;
                matrix[11] = 3.;
            }
            for value in matrix {
                hva.extend(value.to_le_bytes());
            }
        }
    }
    (vxl, hva)
}

impl Browser {
    /// Prefer stock tanks, then a differently shaped aircraft/ship. Resolve
    /// candidates from the production Catalog, excluding both earlier models.
    pub(crate) fn smoke_begin3d(&mut self, stage: u8, output: &std::path::Path) -> Result<()> {
        ensure!((29..=44).contains(&stage), "未知三维阶段 {stage}");
        self.pause();
        if stage == 29 {
            // Remove the previous 2D export's status row BEFORE measuring the
            // Studio viewport; scheduling its capture must not change layout.
            self.export_status = None;
        }
        if matches!(stage, 29 | 35 | 36) {
            let mut previous = Vec::new();
            if stage != 29 {
                // Read completed stage evidence, not just the currently loaded
                // model: the third selection must exclude BOTH prior models.
                let report: serde_json::Value =
                    serde_json::from_slice(&std::fs::read(output.join("report.json"))?)?;
                for earlier in if stage == 36 {
                    &[29, 35][..]
                } else {
                    &[29][..]
                } {
                    let name = report[Self::smoke_stage_name(*earlier)]["name"]
                        .as_str()
                        .context("后续真实模型阶段缺少前序模型证据")?;
                    previous.push(name.to_owned());
                }
            }
            let catalog = self.catalog.as_ref().context("三维验收没有资源目录")?;
            let acceptable = |name: &str| {
                let lower = name.to_ascii_lowercase();
                lower.ends_with(".vxl")
                    && !lower.starts_with("__editor_")
                    && !lower.ends_with("tur.vxl")
                    && !lower.ends_with("barl.vxl")
                    && previous.iter().all(|old| !old.eq_ignore_ascii_case(name))
            };
            let preferred: &[&str] = match stage {
                29 => &["htnk.vxl", "mtnk.vxl"],
                35 => &["mtnk.vxl", "htnk.vxl"],
                // Aircraft first; ships retain a different shape/scale if an
                // installation lacks aircraft. Never substitute a fixture.
                _ => &[
                    "zep.vxl",
                    "disk.vxl",
                    "orca.vxl",
                    "beag.vxl",
                    "falc.vxl",
                    "shad.vxl",
                    "hind.vxl",
                    "cargoplane.vxl",
                    "dest.vxl",
                    "aegis.vxl",
                    "dred.vxl",
                ],
            };
            let name = preferred
                .iter()
                .find_map(|name| {
                    catalog.entries.iter().find(|entry| {
                        entry.kind == AssetKind::Vxl
                            && entry.name.eq_ignore_ascii_case(name)
                            && acceptable(&entry.name)
                    })
                })
                .or_else(|| {
                    // The first two retain their existing general fallback.
                    // The third requires one of the different-form candidates.
                    (stage != 36)
                        .then(|| {
                            catalog.entries.iter().find(|entry| {
                                entry.kind == AssetKind::Vxl && acceptable(&entry.name)
                            })
                        })
                        .flatten()
                })
                .context("目录没有可用于当前阶段且不同于前序模型的真实 VXL 候选")?
                .name
                .clone();
            self.smoke_reset_options();
            self.options3d = view3d::Options3d::default();
            self.smoke_open(&name, 0);
        } else if stage == 37 {
            ensure!(
                self.catalog.as_ref().is_some_and(|catalog| catalog
                    .entries
                    .iter()
                    .any(|entry| entry.kind == AssetKind::Vxl
                        && entry.name.eq_ignore_ascii_case("shad.vxl"))),
                "真实动画验收缺少安装资源 shad.vxl；不允许合成资源替代"
            );
            self.smoke_reset_options();
            self.options3d = view3d::Options3d::default();
            self.options3d.companions = false;
            self.smoke_open("shad.vxl", 0);
        } else if matches!(stage, 39 | 40) {
            let view = self
                .view3d
                .as_ref()
                .context("fixednative 切换前没有真实三维场景")?;
            ensure!(
                view.scene.name.eq_ignore_ascii_case("shad.vxl") && view.frame == 1,
                "fixednative 必须沿用真实 shad 非零帧"
            );
            ensure!(
                self.native3d.enabled == (stage == 40),
                "fixednative 切换前状态错误"
            );
            let retained_scene = view.scene.clone();
            let retained_eye = view.camera.position();
            self.switch_native3d(stage == 39);
            let view = self
                .view3d
                .as_ref()
                .context("fixednative 切换丢失 View3d")?;
            ensure!(
                Arc::ptr_eq(&retained_scene, &view.scene)
                    && view.frame == 1
                    && view.camera.position() == retained_eye,
                "fixednative 切换未保留场景、帧或自由相机"
            );
            ensure!(
                self.native3d.enabled == (stage == 39),
                "fixednative 切换没有生效"
            );
            ensure!(
                self.request_id.is_some() == (stage == 39) && self.displayed.is_none(),
                "fixednative 应开启时提交生产请求，关闭时清除固定栅格"
            );
        } else if stage == 41 {
            self.smoke_reset_options();
            self.preferences.palette = SMOKE_PAL.into();
            self.options3d = view3d::Options3d::default();
            self.options3d.companions = false;
            self.smoke_open(SMOKE_VXL, 0);
        }
        Ok(())
    }

    /// Configure a deterministic view on each probe. Orbit is never accumulated
    /// while waiting for screenshots. No private fit_dirty/last_aspect access.
    pub(crate) fn smoke3d_probe(
        &mut self,
        ctx: &egui::Context,
        stage: u8,
    ) -> Result<Option<serde_json::Value>> {
        use ra2_map_assets::preview::scene3d::PartRole3d;
        use ra2_map_render::asset_preview3d::{Style3d, part_matrix};
        use ra2_map_scene::preview_camera::{OrbitCamera, Projection};
        if let Some(error) = &self.error {
            anyhow::bail!("三维烟测解码失败：{error}");
        }
        if self.request_id.is_some() {
            return Ok(None);
        }
        if stage == 39 {
            return self.smoke_fixednative_probe();
        }
        let renderer = self
            .renderer3d
            .as_ref()
            .context("三维烟测没有 GPU renderer")?;
        if let Some(error) = renderer.last_error() {
            anyhow::bail!("三维 GPU 烟测失败：{error}");
        }
        let Some(view) = self.view3d.as_mut() else {
            return Ok(None);
        };
        ensure!(self.displayed.is_none(), "三维验收误用旧二维图像");
        let synthetic = (41..=44).contains(&stage);
        let real_animation = matches!(stage, 37 | 38 | 40);
        ensure!(!self.native3d.enabled, "自由三维阶段仍处于 fixednative");
        ensure!(
            view.scene.name.eq_ignore_ascii_case(SMOKE_VXL) == synthetic,
            "真实/合成三维场景混淆"
        );
        let rect = self.canvas_rect.context("三维场景没有窗口画布")?;
        ensure!(
            rect.width() > 64. && rect.height() > 64.,
            "三维画布被挤出视区"
        );
        let aspect = rect.width() / rect.height();
        view.frame = 0;
        view.visible.fill(true);
        view.turret_yaw = 0.;
        view.barrel_pitch = 0.;
        view.grid = false;
        view.axes = false;
        view.remap_enabled = false;
        view.style = Style3d::Studio;
        view.light_angle = -55.;
        view.light_intensity = 1.;
        view.ambient = 0.25;
        let mut fit_bounds = view.bounds().context("三维模型没有非空几何边界")?;
        if real_animation {
            ensure!(
                view.scene.name.eq_ignore_ascii_case("shad.vxl"),
                "真实动画阶段必须使用安装资源 shad.vxl"
            );
            ensure!(
                view.scene.frame_count >= 2,
                "真实 shad 生产解码不足两帧；检查安装 shad.hva，不允许合成帧替代"
            );
            ensure!(
                view.scene.dependencies.iter().any(|dependency| dependency
                    .name
                    .eq_ignore_ascii_case("shad.hva")
                    && dependency.bytes > 0
                    && !dependency.source.is_empty()),
                "真实 shad 动画缺少实际 shad.hva 依赖及来源"
            );
            ensure!(
                view.scene.parts.iter().all(|part| part.poses.len() >= 2)
                    && view
                        .scene
                        .parts
                        .iter()
                        .any(|part| !part.indices.is_empty() && part.poses[0] != part.poses[1]),
                "真实 shad HVA 未提供至少两个不同的可绘制姿态"
            );
        }
        if synthetic {
            ensure!(
                view.scene.parts.len() == 2 && view.scene.frame_count == 2,
                "自写 VXL/HVA 应有两个部件及两帧"
            );
            ensure!(
                view.scene.parts.iter().all(|part| part.poses.len() == 2),
                "HVA 帧未应用到每个部件"
            );
            ensure!(
                view.scene
                    .parts
                    .iter()
                    .any(|part| part.poses[0] != part.poses[1]),
                "HVA 两帧姿态相同"
            );
        }
        if synthetic || real_animation {
            // Fit both frames' union, keeping EXACTLY the same camera for pose evidence.
            view.frame = 1;
            fit_bounds = fit_bounds
                .union(view.bounds().context("HVA frame1 没有几何边界")?)
                .context("HVA 联合边界无效")?;
            view.frame = usize::from(if synthetic { stage >= 42 } else { stage != 37 });
        }
        view.camera = OrbitCamera::default();
        if stage == 31 {
            view.camera.set_projection(Projection::Orthographic);
        }
        view.camera.fit(fit_bounds, aspect);
        if (30..=34).contains(&stage) {
            view.camera.orbit([0.71, -0.29]);
        }
        view.auto_fit = false;
        if (32..=34).contains(&stage) {
            ensure!(
                !view.scene.vpl.is_empty(),
                "真实 Game 阶段没有 VPL 色表，不能计作游戏色表实测"
            );
            view.style = Style3d::Game;
        }
        if stage == 33 {
            ensure!(
                view.scene
                    .parts
                    .iter()
                    .filter(|p| !p.indices.is_empty())
                    .count()
                    >= 2,
                "隐藏部件验收需要多部件真实模型"
            );
            let hide = view
                .scene
                .parts
                .iter()
                .position(|p| p.role == PartRole3d::Turret && !p.indices.is_empty())
                .or_else(|| view.scene.parts.iter().rposition(|p| !p.indices.is_empty()))
                .context("没有可隐藏部件")?;
            view.visible[hide] = false;
        }
        if stage == 34 {
            ensure!(
                view.scene
                    .parts
                    .iter()
                    .any(|p| p.role == PartRole3d::Turret && !p.indices.is_empty()),
                "真实模型没有炮塔，不能宣称炮塔旋转实测"
            );
            view.turret_yaw = 67.;
            view.barrel_pitch = 19.;
        }
        if stage == 43 {
            view.style = Style3d::Normals;
        }
        if stage == 44 {
            view.style = Style3d::Unlit;
        }
        let scene = &view.scene;
        let vertices: usize = scene.parts.iter().map(|p| p.vertices.len()).sum();
        let indices: usize = scene.parts.iter().map(|p| p.indices.len()).sum();
        ensure!(
            scene.voxel_count > 0 && vertices > 0 && indices >= 3 && scene.geometry_bytes > 0,
            "三维场景空几何不能通过验收"
        );
        let drawable = scene
            .parts
            .iter()
            .enumerate()
            .filter(|(i, p)| view.visible[*i] && !p.indices.is_empty())
            .count();
        ensure!(drawable > 0, "三维阶段没有可见几何");
        if matches!(stage, 29 | 30 | 31 | 32 | 34 | 37 | 38 | 40 | 41 | 42) {
            ensure!(drawable >= 2, "多部件阶段没有至少两个可见非空部件");
        }
        let bounds = view.bounds().context("当前姿态没有边界")?;
        let matrix = view.camera.matrix(aspect, bounds);
        ensure!(
            matrix.iter().flatten().all(|x| x.is_finite()),
            "三维投影矩阵不有限"
        );
        let projective = matrix[..3].iter().any(|col| col[3].abs() > 0.0001);
        ensure!(projective == (stage != 31), "透视/正交矩阵未实际切换");
        let parts: Vec<_> = scene.parts.iter().enumerate().map(|(i,p)| serde_json::json!({
            "name": p.name, "role": format!("{:?}",p.role), "visible": view.visible[i],
            "vertices": p.vertices.len(), "triangles": p.indices.len()/3,
            "pose_frames": p.poses.len(), "pose": part_matrix(p,view.frame,view.turret_yaw.to_radians(),view.barrel_pitch.to_radians()),
            "bounds": p.bounds,
        })).collect();
        let dependencies: Vec<_> = scene
            .dependencies
            .iter()
            .map(|d| {
                serde_json::json!({
                    "name": d.name, "source": d.source, "bytes": d.bytes,
                })
            })
            .collect();
        let fps = ctx.input(|i| 1. / i.stable_dt.max(0.000001));
        let mut probe = serde_json::json!({
            "stage": stage, "name": scene.name, "source": scene.source,
            "scene_identity": format!("{:p}", Arc::as_ptr(scene)),
            "native_enabled": self.native3d.enabled, "retained_view3d": stage == 40,
            "real_hva_pose_change_verified": real_animation,
            "provenance": if synthetic {"authored synthetic VXL/HVA; palette and dependencies listed separately"} else {"installation VXL/HVA/VPL via production PreviewService"},
            "directory": self.source.as_ref().map(|s| &s.directory),
            "parts": parts, "part_count": scene.parts.len(), "visible_drawable_parts": drawable,
            "voxel_count": scene.voxel_count, "vertices": vertices, "triangles": indices/3,
            "geometry_bytes": scene.geometry_bytes, "frame": view.frame, "frame_count": scene.frame_count,
            "style": format!("{:?}",view.style), "projection": format!("{:?}",view.camera.projection()),
            "view_projection": matrix, "projective_matrix": projective, "eye": view.camera.position(),
            "bounds": [bounds.min,bounds.max], "fit_bounds": [fit_bounds.min,fit_bounds.max],
            "bounds_size": std::array::from_fn::<_, 3, _>(|axis| bounds.max[axis] - bounds.min[axis]),
        });
        let diagnostics = serde_json::json!({
            "orbit_delta_radians": if (30..=34).contains(&stage) {[0.71,-0.29]} else {[0.,0.]},
            "turret_yaw_degrees": view.turret_yaw, "barrel_pitch_degrees": view.barrel_pitch,
            "grid": view.grid, "axes": view.axes, "remap_enabled": view.remap_enabled,
            "palette": scene.palette_name, "palette_source": scene.palette_source, "vpl_pages": scene.vpl.len(),
            "dependencies": dependencies, "warnings": scene.warnings.iter().map(ToString::to_string).collect::<Vec<_>>(),
            "canvas_rect_points": [rect.min.x,rect.min.y,rect.max.x,rect.max.y],
            "fps": fps, "fps_kind": "egui stable UI cadence estimate, not GPU throughput or animation playback",
            "gpu_fps": null, "playback_fps": self.preferences.fps, "playing": self.playing,
            "p3_complete": false, "scope": "viewport stage evidence only; broader P3 acceptance not covered"
        });
        if let serde_json::Value::Object(diagnostics) = diagnostics {
            probe
                .as_object_mut()
                .context("三维 probe 必须是 JSON object")?
                .extend(diagnostics);
        }
        Ok(Some(probe))
    }

    /// Observe the production VxlRaster reply while retaining the free 3D scene.
    fn smoke_fixednative_probe(&self) -> Result<Option<serde_json::Value>> {
        let Some(mut probe) = self.smoke_probe()? else {
            return Ok(None);
        };
        let view = self
            .view3d
            .as_ref()
            .context("fixednative 响应丢失 View3d")?;
        let displayed = self
            .displayed
            .as_ref()
            .context("fixednative 没有生产像素")?;
        ensure!(
            self.native3d.enabled
                && view.scene.name.eq_ignore_ascii_case("shad.vxl")
                && view.frame == 1
                && view.scene.frame_count >= 2,
            "fixednative 没有保留真实 shad 非零帧场景"
        );
        ensure!(
            displayed.metadata.kind == AssetKind::Vxl
                && displayed.metadata.name.eq_ignore_ascii_case("shad.vxl")
                && displayed
                    .metadata
                    .resolved_name
                    .eq_ignore_ascii_case("shad.vxl")
                && displayed.metadata.index == 1
                && displayed.metadata.count >= 2,
            "fixednative 返回的真实 VXL/frame metadata 不正确"
        );
        ensure!(
            !displayed.metadata.source.is_empty()
                && !displayed.metadata.palette.is_empty()
                && !displayed.metadata.view_note.is_empty()
                && !displayed.metadata.empty,
            "fixednative 缺少来源、调色板、投影说明或返回空白"
        );
        let pixels = displayed.image.rgba.as_chunks::<4>().0;
        let opaque = pixels.iter().filter(|pixel| pixel[3] == 255).count();
        ensure!(
            displayed.canvas.iter().all(|edge| *edge > 0)
                && displayed.metadata.actual_size == displayed.canvas
                && displayed.metadata.canvas_size == displayed.canvas
                && pixels.len() == displayed.canvas[0] as usize * displayed.canvas[1] as usize
                && opaque >= 4,
            "fixednative 生产 RGBA 尺寸不一致或没有真实不透明 VXL 像素"
        );
        probe["stage"] = 39.into();
        probe["native_enabled"] = true.into();
        probe["retained_view3d"] = true.into();
        probe["scene_identity"] = format!("{:p}", Arc::as_ptr(&view.scene)).into();
        probe["production_vxl_raster_verified"] = true.into();
        probe["opaque_pixels"] = opaque.into();
        probe["provenance"] = "installation shad.vxl/HVA via Browser.switch_native3d and production VxlRaster service".into();
        Ok(Some(probe))
    }

    pub(crate) fn smoke_fixednative_window(
        &mut self,
        ctx: &egui::Context,
        image: &egui::ColorImage,
        output: &std::path::Path,
    ) -> Result<serde_json::Value> {
        let displayed = self
            .displayed
            .as_ref()
            .context("fixednative 截图丢失生产像素")?;
        ensure!(
            displayed.metadata.kind == AssetKind::Vxl,
            "fixednative 截图不是生产 VXL"
        );
        let rect = self.canvas_rect.context("fixednative 截图没有画布")?;
        let size = [
            displayed.image.info.width as usize,
            displayed.image.info.height as usize,
        ];
        ensure!(
            size == displayed.canvas.map(|v| v as usize),
            "fixednative texture/canvas 尺寸不一致"
        );
        let canvas_size = egui::vec2(displayed.canvas[0] as f32, displayed.canvas[1] as f32);
        let (zoom, pan) = self.camera.view(rect.size(), canvas_size);
        // Match viewer::canvas: VXL uses no SHP offset, NEAREST texture, and
        // image bounds intersected with the canvas. Coordinates remain points
        // until the explicit physical screenshot conversion in the helper.
        let bounds = egui::Rect::from_center_size(rect.center() + pan, canvas_size * zoom);
        let clip = rect.intersect(bounds);
        let name = "browser-3d-fixednative-raster.png";
        // Preserve the actual production reply even when window verification fails.
        image::save_buffer(
            output.join(name),
            &displayed.image.rgba,
            displayed.canvas[0],
            displayed.canvas[1],
            image::ColorType::Rgba8,
        )?;
        let mut proof = smoke_nearest_opaque_window(
            &displayed.image.rgba,
            size,
            bounds,
            clip,
            ctx.pixels_per_point(),
            image,
        )?;
        proof["production_raster"] = name.into();
        proof["canvas"] = serde_json::json!(displayed.canvas);
        proof["zoom_points_per_source_pixel"] = zoom.into();
        proof["synthetic_fixture"] = false.into();
        std::fs::write(
            output.join("browser-3d-fixednative-sampling.json"),
            serde_json::to_vec_pretty(&proof)?,
        )?;
        Ok(proof)
    }

    /// Actual native screenshot evidence, not CPU mesh counts. No grid/axes can
    /// supply false foreground; sample ONLY the inside of the 3D canvas.
    pub(crate) fn smoke3d_window(
        &self,
        ctx: &egui::Context,
        image: &egui::ColorImage,
        stage: u8,
        output: &std::path::Path,
    ) -> Result<serde_json::Value> {
        let rect = self.canvas_rect.context("三维截图没有画布")?;
        let ppp = ctx.pixels_per_point();
        let [width, height] = image.resolution();
        let left = (rect.left() * ppp).ceil().max(0.) as usize + 2;
        let top = (rect.top() * ppp).ceil().max(0.) as usize + 2;
        let right = ((rect.right() * ppp).floor().max(0.) as usize)
            .min(width)
            .saturating_sub(2);
        let bottom = ((rect.bottom() * ppp).floor().max(0.) as usize)
            .min(height)
            .saturating_sub(2);
        ensure!(
            right > left + 32 && bottom > top + 32,
            "原生三维截图画布为空"
        );
        let mut colors = std::collections::HashMap::<[u8; 3], usize>::new();
        let mut pixels = Vec::with_capacity((right - left) * (bottom - top) * 4);
        for y in top..bottom {
            for x in left..right {
                let rgba = image.pixels()[y * width + x].to_array();
                *colors.entry([rgba[0], rgba[1], rgba[2]]).or_default() += 1;
                pixels.extend(rgba);
            }
        }
        let (background, count) = colors
            .iter()
            .max_by_key(|(_, count)| **count)
            .context("三维截图无像素")?;
        let total = (right - left) * (bottom - top);
        ensure!(*count > total / 5, "三维截图没有可信的平坦背景");
        let foreground = |p: &[u8]| (0..3).any(|c| p[c].abs_diff(background[c]) > 18);
        let nonbackground = pixels
            .as_chunks::<4>()
            .0
            .iter()
            .filter(|p| foreground(&p[..]))
            .count();
        let colorful = pixels
            .as_chunks::<4>()
            .0
            .iter()
            .filter(|p| {
                foreground(&p[..])
                    && p[..3]
                        .iter()
                        .max()
                        .unwrap()
                        .abs_diff(*p[..3].iter().min().unwrap())
                        > 12
            })
            .count();
        ensure!(
            nonbackground >= 128 && colorful >= 32,
            "三维 GPU 空帧/非彩色几何: foreground={nonbackground}, colorful={colorful}"
        );
        let hash = smoke_rgb_hash(&pixels);
        let name = Self::smoke_stage_name(stage);
        let crop = image::RgbaImage::from_raw((right - left) as u32, (bottom - top) as u32, pixels)
            .context("三维截图裁剪尺寸错误")?;
        let crop_name = format!("{name}-canvas.png");
        crop.save(output.join(&crop_name))?;
        let baselines: &[u8] = match stage {
            30 => &[29],
            31 | 32 => &[30],
            33 | 34 => &[32],
            35 => &[29],
            36 => &[29, 35],
            38 => &[37],
            42 => &[41],
            43 => &[42],
            44 => &[43],
            _ => &[],
        };
        let mut evidence = serde_json::json!({
            "canvas_screenshot": crop_name, "crop_physical": [left,top,right,bottom],
            "pixels": total, "nonbackground_pixels": nonbackground, "colorful_nonbackground_pixels": colorful,
            "background_rgb": background, "dominant_background_pixels": count,
            "rgb_fnv1a64": format!("{hash:016x}"), "observed_nonempty_gpu_screenshots": 1,
            "grid_axes_disabled": true,
        });
        let mut comparisons = Vec::new();
        for &baseline in baselines {
            let baseline_name = Self::smoke_stage_name(baseline);
            let old = image::open(output.join(format!("{baseline_name}-canvas.png")))?.to_rgba8();
            // Normalize viewport size only, never the object or its silhouette.
            let old = image::imageops::resize(&old, 256, 256, image::imageops::FilterType::Nearest);
            let new =
                image::imageops::resize(&crop, 256, 256, image::imageops::FilterType::Nearest);
            let mut changed = 0usize;
            let mut object_union = 0usize;
            for (a, b) in old.pixels().zip(new.pixels()) {
                if foreground(&a.0) || foreground(&b.0) {
                    object_union += 1;
                    if (0..3).any(|c| a[c].abs_diff(b[c]) > 24) {
                        changed += 1;
                    }
                }
            }
            let fraction = changed as f64 / object_union.max(1) as f64;
            let minimum = if stage == 34 { 0.01 } else { 0.05 };
            let mut comparison = serde_json::json!({"baseline": baseline_name,
                "size": [256,256], "changed_foreground_pixels": changed,
                "foreground_union_pixels": object_union, "changed_fraction": fraction,
                "minimum_fraction": minimum, "minimum_pixels": 64});
            if stage == 38 {
                let report: serde_json::Value =
                    serde_json::from_slice(&std::fs::read(output.join("report.json"))?)?;
                let previous = &report[baseline_name];
                let view = self.view3d.as_ref().context("真实 HVA 截图没有 View3d")?;
                let rect_points =
                    serde_json::json!([rect.min.x, rect.min.y, rect.max.x, rect.max.y]);
                let parts: Vec<_> = view
                    .scene
                    .parts
                    .iter()
                    .map(|part| ra2_map_render::asset_preview3d::part_matrix(part, 1, 0., 0.))
                    .collect();
                ensure!(
                    previous["name"]
                        .as_str()
                        .is_some_and(|name| name.eq_ignore_ascii_case("shad.vxl"))
                        && previous["frame"] == 0
                        && view.frame == 1
                        && previous["source"] == view.scene.source
                        && previous["scene_identity"] == format!("{:p}", Arc::as_ptr(&view.scene))
                        && previous["real_hva_pose_change_verified"] == true,
                    "真实 HVA 截图不是同一安装场景的 frame0/frame1"
                );
                ensure!(
                    previous["eye"] == serde_json::json!(view.camera.position())
                        && previous["canvas_rect_points"] == rect_points
                        && previous["style"] == format!("{:?}", view.style)
                        && previous["parts"]
                            .as_array()
                            .is_some_and(|old_parts| old_parts.len() == parts.len()
                                && old_parts
                                    .iter()
                                    .zip(&parts)
                                    .any(|(old, pose)| old["pose"] != serde_json::json!(pose))),
                    "真实 HVA 截图相机/画布/样式不一致或实际渲染姿态没有改变"
                );
                comparison["real_multiframe_hva"] = true.into();
                comparison["same_scene_camera_style"] = true.into();
                comparison["frames"] = serde_json::json!([0, 1]);
            }
            if stage == 36 {
                let report: serde_json::Value =
                    serde_json::from_slice(&std::fs::read(output.join("report.json"))?)?;
                let previous = &report[baseline_name];
                let previous_name = previous["name"].as_str().context("第三模型缺少前序名称")?;
                let view = self.view3d.as_ref().context("第三模型没有三维场景")?;
                ensure!(
                    !view.scene.name.eq_ignore_ascii_case(previous_name)
                        && !view
                            .scene
                            .name
                            .to_ascii_lowercase()
                            .starts_with("__editor_"),
                    "第三真实模型与前序模型重复或误用了合成夹具"
                );
                let bounds = view.bounds().context("第三模型没有包围盒")?;
                let size: [f32; 3] =
                    std::array::from_fn(|axis| bounds.max[axis] - bounds.min[axis]);
                let old_size: [f64; 3] = std::array::from_fn(|axis| {
                    previous["bounds_size"][axis].as_f64().unwrap_or(f64::NAN)
                });
                ensure!(
                    old_size.iter().all(|value| value.is_finite())
                        && (0..3).any(|axis| (f64::from(size[axis]) - old_size[axis]).abs() > 0.01),
                    "第三模型的包围盒尺度与 {previous_name} 没有区别"
                );
                comparison["model_diversity"] = serde_json::json!({
                    "name": view.scene.name, "baseline_name": previous_name,
                    "bounds_size": size, "baseline_bounds_size": old_size,
                    "distinct_installation_model": true, "different_bounds_size": true,
                });
            }
            comparisons.push(comparison.clone());
            evidence["comparison"] = comparison;
            evidence["comparisons"] = serde_json::json!(comparisons);
            // Save failed comparison diagnostics too; the app must not count this stage.
            std::fs::write(
                output.join(format!("{name}-pixels.json")),
                serde_json::to_vec_pretty(&evidence)?,
            )?;
            ensure!(
                changed >= 64 && fraction >= minimum,
                "三维阶段 {stage} GPU 画面没有显著变化: {changed} pixels, {fraction:.3}"
            );
        }
        Ok(evidence)
    }
}

impl Browser {
    pub(crate) fn smoke_request3d_export(
        &mut self,
        ctx: &egui::Context,
        path: PathBuf,
    ) -> Result<[u32; 2]> {
        ensure!(
            self.pending_export3d.is_none() && !self.exporter.busy(),
            "三维导出已经在排队"
        );
        ensure!(self.view3d.is_some(), "没有可冻结的三维场景");
        // A stale file from an earlier smoke run must never satisfy this job.
        match std::fs::remove_file(&path) {
            Ok(()) => {}
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(error) => return Err(error.into()),
        }
        let rect = self.canvas_rect.context("三维导出没有画布")?;
        let ppp = ctx.pixels_per_point();
        let size = [
            (rect.width() * ppp).round().max(1.) as u32,
            (rect.height() * ppp).round().max(1.) as u32,
        ];
        let edge = f64::from(
            self.device3d
                .as_ref()
                .context("三维导出没有 device")?
                .limits()
                .max_texture_dimension_2d
                .min(4096),
        );
        let scale = (edge / f64::from(size[0]))
            .min(edge / f64::from(size[1]))
            .min((16_000_000f64 / (f64::from(size[0]) * f64::from(size[1]))).sqrt())
            .min(1.);
        let expected = size.map(|x| (f64::from(x) * scale).floor().max(1.) as u32);
        self.export_status = None;
        self.pending_export3d = Some(path);
        Ok(expected)
    }

    pub(crate) fn smoke3d_export_ready(&self, path: &std::path::Path) -> Result<bool> {
        if self.pending_export3d.is_some() || self.exporter.busy() {
            return Ok(false);
        }
        ensure!(
            path.is_file(),
            "三维 PNG 导出没有产物：{:?}",
            self.export_status
        );
        Ok(true)
    }

    pub(crate) fn smoke_verify3d_export(
        &self,
        output: &std::path::Path,
    ) -> Result<serde_json::Value> {
        let path = output.join("browser-3d-snapshot.png");
        ensure!(self.smoke3d_export_ready(&path)?, "三维导出尚未完成");
        let png = image::open(&path)?.to_rgba8();
        let report: serde_json::Value =
            serde_json::from_slice(&std::fs::read(output.join("report.json"))?)?;
        let expected = report["browser-3d-studio"]["export_snapshot_size"]
            .as_array()
            .context("三维导出缺少冻结尺寸")?;
        let expected = [
            expected[0].as_u64().context("导出宽度")? as u32,
            expected[1].as_u64().context("导出高度")? as u32,
        ];
        ensure!(
            [png.width(), png.height()] == expected,
            "三维导出 PNG 尺寸不等于冻结视口"
        );
        ensure!(png.width() > 8 && png.height() > 8, "三维 PNG 太小");
        let background = png.get_pixel(0, 0).0;
        let foreground = |pixel: &[u8; 4]| (0..3).any(|c| pixel[c].abs_diff(background[c]) > 18);
        ensure!(
            png.pixels().all(|p| p[3] == 255),
            "不透明三维背景导出产生了错误 alpha"
        );
        let nonbackground = png.pixels().filter(|p| foreground(&p.0)).count();
        let colorful = png
            .pixels()
            .filter(|p| {
                foreground(&p.0)
                    && p.0[..3]
                        .iter()
                        .max()
                        .unwrap()
                        .abs_diff(*p.0[..3].iter().min().unwrap())
                        > 12
            })
            .count();
        ensure!(
            nonbackground >= 128 && colorful >= 32,
            "三维 PNG 导出了空帧"
        );
        // Window crops omit two border pixels; mirror that before comparing.
        let png =
            image::imageops::crop_imm(&png, 2, 2, png.width() - 4, png.height() - 4).to_image();
        let png = image::imageops::resize(&png, 256, 256, image::imageops::FilterType::Nearest);
        let error_to = |name: &str| -> Result<f64> {
            let shot = image::open(output.join(format!("{name}-canvas.png")))?.to_rgba8();
            let shot =
                image::imageops::resize(&shot, 256, 256, image::imageops::FilterType::Nearest);
            let mut error = 0u64;
            let mut samples = 0u64;
            for (a, b) in png.pixels().zip(shot.pixels()) {
                if foreground(&a.0) || foreground(&b.0) {
                    error += (0..3).map(|c| u64::from(a[c].abs_diff(b[c]))).sum::<u64>();
                    samples += 3;
                }
            }
            ensure!(samples > 0, "三维快照对比没有非背景样本");
            Ok(error as f64 / samples as f64)
        };
        let frozen_error = error_to("browser-3d-studio")?;
        let current_error = error_to("browser-3d-orbit")?;
        ensure!(
            frozen_error < 12. && current_error > frozen_error + 3.,
            "三维 PNG 没有保持旧视角快照: frozen MAE={frozen_error:.2}, current MAE={current_error:.2}"
        );
        Ok(
            serde_json::json!({"path": "browser-3d-snapshot.png", "size": expected,
            "nonbackground_pixels": nonbackground,"colorful_nonbackground_pixels": colorful,
            "frozen_view": "browser-3d-studio", "current_view": "browser-3d-orbit",
            "frozen_foreground_rgb_mae": frozen_error,"current_foreground_rgb_mae": current_error,
            "snapshot_preserved_after_orbit": true, "async_production_export": true, "opaque_background_alpha_verified": true}),
        )
    }
}

#[cfg(test)]
mod nearest_window_tests {
    use super::*;

    fn rect(min: [f32; 2], max: [f32; 2]) -> egui::Rect {
        egui::Rect::from_min_max(egui::pos2(min[0], min[1]), egui::pos2(max[0], max[1]))
    }

    #[test]
    fn rgb_baseline_skips_alpha_and_preserves_channel_order() {
        for alpha in [0, 255] {
            assert_eq!(
                smoke_rgb_hash(&[1, 2, 3, alpha, 4, 5, 6, alpha]),
                0x9746_a713_f3a6_584a
            );
        }
    }

    #[test]
    fn nearest_texel_center_respects_fractional_zoom_and_dpi() {
        let bounds = rect([10.25, 20.5], [16.25, 26.5]);
        assert_eq!(
            smoke_nearest_window_pixel([1, 2], [4, 4], bounds, bounds, 2., [64, 64]),
            Some([25, 48])
        );
        let bounds = rect([3., 4.], [7., 8.]);
        assert_eq!(
            smoke_nearest_window_pixel([0, 0], [4, 4], bounds, bounds, 1., [32, 32]),
            Some([3, 4])
        );
    }

    #[test]
    fn nearest_minified_texel_must_match_inverse_pixel_center() {
        let bounds = rect([0., 0.], [3., 3.]);
        assert_eq!(
            smoke_nearest_window_pixel([0, 0], [5, 5], bounds, bounds, 1., [8, 8]),
            Some([0, 0])
        );
        // Texel 1 projects to physical pixel 0, which actually samples texel 0.
        assert_eq!(
            smoke_nearest_window_pixel([1, 1], [5, 5], bounds, bounds, 1., [8, 8]),
            None
        );
        assert_eq!(
            smoke_nearest_window_pixel([2, 2], [5, 5], bounds, bounds, 1., [8, 8]),
            Some([1, 1])
        );
    }

    #[test]
    fn nearest_sampling_rejects_clipped_pixels_and_window_edges() {
        let bounds = rect([0., 0.], [4., 4.]);
        let clip = rect([1.25, 1.25], [4., 4.]);
        assert_eq!(
            smoke_nearest_window_pixel([1, 1], [4, 4], bounds, clip, 1., [4, 4]),
            None
        );
        assert_eq!(
            smoke_nearest_window_pixel([2, 2], [4, 4], bounds, clip, 1., [4, 4]),
            Some([2, 2])
        );
        assert_eq!(
            smoke_nearest_window_pixel([3, 3], [4, 4], bounds, bounds, 1., [3, 3]),
            None
        );
        let outside = rect([-4., -4.], [0., 0.]);
        assert_eq!(
            smoke_nearest_window_pixel([0, 0], [4, 4], outside, outside, 1., [4, 4]),
            None
        );
        assert_eq!(
            smoke_nearest_window_pixel([0, 0], [4, 4], bounds, bounds, 0., [4, 4]),
            None
        );
    }

    fn detailed_source() -> Vec<u8> {
        (0..12u8)
            .flat_map(|i| [17 + i * 11, 51 + i * 7, 221 - i * 13, 255])
            .collect()
    }

    // Independent output-driven NEAREST reference: each screen pixel chooses
    // its source texel. The production validator instead starts at source centers.
    fn detailed_window(rgba: &[u8], bounds: egui::Rect, ppp: f32) -> egui::ColorImage {
        let mut screen = vec![0; 64 * 48 * 4];
        for y in 0..48 {
            for x in 0..64 {
                let point = egui::pos2((x as f32 + 0.5) / ppp, (y as f32 + 0.5) / ppp);
                if !bounds.contains(point) {
                    continue;
                }
                let sx = ((point.x - bounds.min.x) / bounds.width() * 4.).floor() as usize;
                let sy = ((point.y - bounds.min.y) / bounds.height() * 3.).floor() as usize;
                let from = (sy * 4 + sx) * 4;
                let to = (y * 64 + x) * 4;
                screen[to..to + 4].copy_from_slice(&rgba[from..from + 4]);
            }
        }
        egui::ColorImage::from_rgba_unmultiplied([64, 48], &screen)
    }

    #[test]
    fn detailed_opaque_texels_validate_without_flat_neighborhoods() {
        let rgba = detailed_source();
        let bounds = rect([5.25, 7.75], [17.25, 16.75]);
        let screenshot = detailed_window(&rgba, bounds, 1.75);
        let proof =
            smoke_nearest_opaque_window(&rgba, [4, 3], bounds, bounds, 1.75, &screenshot).unwrap();
        assert_eq!(proof["window_opaque_pixel_samples"], 12);
        assert_eq!(proof["max_rgb_error"], 0);
        let clipped = smoke_nearest_opaque_window(
            &rgba,
            [4, 3],
            bounds,
            rect([9., 7.75], [17.25, 16.75]),
            1.75,
            &screenshot,
        )
        .unwrap();
        assert!(clipped["window_opaque_pixel_samples"].as_u64().unwrap() < 12);
        assert!(clipped["window_opaque_pixel_samples"].as_u64().unwrap() >= 4);
    }

    #[test]
    fn nearest_sampling_keeps_color_tolerance_and_minimum_evidence() {
        let rgba = detailed_source();
        let bounds = rect([5.25, 7.75], [17.25, 16.75]);
        let mut wrong = rgba.clone();
        wrong[0] += 4;
        let screenshot = detailed_window(&wrong, bounds, 1.75);
        let error = smoke_nearest_opaque_window(&rgba, [4, 3], bounds, bounds, 1.75, &screenshot)
            .unwrap_err();
        assert!(error.to_string().contains("像素不匹配"));
        wrong[0] = rgba[0] + 3;
        let screenshot = detailed_window(&wrong, bounds, 1.75);
        assert_eq!(
            smoke_nearest_opaque_window(&rgba, [4, 3], bounds, bounds, 1.75, &screenshot).unwrap()
                ["max_rgb_error"],
            3
        );
        for kept in [0, 3] {
            let mut insufficient = rgba.clone();
            for pixel in insufficient.as_chunks_mut::<4>().0.iter_mut().skip(kept) {
                pixel[3] = 0;
            }
            let screenshot = detailed_window(&insufficient, bounds, 1.75);
            let error = smoke_nearest_opaque_window(
                &insufficient,
                [4, 3],
                bounds,
                bounds,
                1.75,
                &screenshot,
            )
            .unwrap_err();
            assert!(error.to_string().contains("像素不足"));
        }
    }
}

// GLB-only extension: authored textures have an explicit, separate provenance.
impl Browser {
    pub(crate) fn smoke_glb_sources(
        base: PreviewSource,
        output: &std::path::Path,
    ) -> Result<(PathBuf, [PreviewSource; 3])> {
        use ra2_map_assets::map_resources::ResourcePath;
        let output = output.canonicalize()?;
        let game = base.directory.canonicalize()?;
        ensure!(
            !output.starts_with(&game),
            "GLB evidence must not be inside the installation"
        );
        let id = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)?
            .as_nanos();
        let directory = output.join(format!("native-glb-{id}-{}", std::process::id()));
        std::fs::create_dir(&directory)?;
        let directory = directory.canonicalize()?;
        ensure!(
            directory.starts_with(&output) && !directory.starts_with(&game),
            "Unsafe GLB output directory"
        );
        let roots = [
            directory.join("source-a"),
            directory.join("source-b"),
            directory.join("synthetic-sidecars"),
        ];
        for root in &roots {
            std::fs::create_dir(root)?;
        }
        let mut assets = Vec::new();
        for (name, original) in [
            (
                "cube.glb",
                "D:/Projects/babylonjs/babyLearn/public/cube.glb",
            ),
            ("drone.glb", game_model::REAL_DRONE),
        ] {
            let bytes = std::fs::read(original).with_context(|| {
                format!("Missing real GLB sample: {original}; synthetic substitution is forbidden")
            })?;
            ensure!(
                bytes.starts_with(b"glTF"),
                "Real sample is not GLB: {original}"
            );
            let hash = ra2_map_assets::profile::hash(&bytes);
            let mut destinations = vec![roots[0].join(name)];
            if name == "cube.glb" {
                destinations.extend([roots[1].join(name), roots[2].join(name)]);
            }
            for destination in &destinations {
                std::fs::write(destination, &bytes)?;
                ensure!(
                    std::fs::read(destination)? == bytes,
                    "Real GLB copy differs from original"
                );
            }
            assets.push(serde_json::json!({"name":name,"original":original,"bytes":bytes.len(),
                "fnv1a64":format!("{hash:016x}"),"copies":destinations,"byte_identical_copy":true,"synthetic":false}));
        }
        for (suffix, rgba) in [
            (
                "texture",
                (0..64 * 64)
                    .flat_map(|i| {
                        if (i / 64 / 8 + i % 64 / 8) % 2 == 0 {
                            [255, 255, 255, 255]
                        } else {
                            [24, 192, 40, 255]
                        }
                    })
                    .collect::<Vec<_>>(),
            ),
            ("normals", [128, 128, 255, 255].repeat(64 * 64)),
            ("mask", [0, 255, 0, 255].repeat(64 * 64)),
        ] {
            image::save_buffer(
                roots[2].join(format!("cube.{suffix}.png")),
                &rgba,
                64,
                64,
                image::ColorType::Rgba8,
            )?;
        }
        let sources = std::array::from_fn(|i| {
            let mut source = base.clone();
            source
                .resources
                .get_or_insert_with(Default::default)
                .high_priority
                .insert(0, ResourcePath::map(roots[i].clone()));
            source.revision.clear();
            source
        });
        // Production ResourceView materializes overrides into an identity cache.
        // Verify the exact physical winner, not a logical directory substring.
        let mut materialized_roots = serde_json::Map::new();
        for (i, key) in ["source-a", "source-b", "synthetic-sidecars"]
            .iter()
            .enumerate()
        {
            let source = &sources[i];
            let view = ra2_map_assets::resource_view::ResourceView::open(
                &source.directory,
                source.resources.as_ref(),
                &|| false,
            )?;
            let root = view
                .materialize(&source.theater, &|| false)?
                .canonicalize()?;
            materialized_roots.insert((*key).into(), serde_json::json!(root));
        }
        std::fs::write(
            directory.join("manifest.json"),
            serde_json::to_vec_pretty(&serde_json::json!({
                "real_glb":assets,"synthetic_sidecars":{"origin":"procedurally authored synthetic fixture, NOT real sample textures",
                    "directory":roots[2],"size":[64,64],"names":["cube.texture.png","cube.normals.png","cube.mask.png"],
                    "texture":"white/green checker","normals":"flat +Z","mask":"green unlit", "png_priority":"PNG only; no WebP fallback coverage"},
                "source_roots":roots,"materialized_roots":materialized_roots,
                "original_directories_read_only":true
            }))?,
        )?;
        Ok((directory, sources))
    }

    pub(crate) fn smoke_glb_mount(
        &mut self,
        source: PreviewSource,
        name: &str,
        sidecars: bool,
    ) -> Result<()> {
        self.smoke_mount_source(source);
        ensure!(
            self.view3d.is_none()
                && self.displayed.is_none()
                && !self.playing
                && self.pending_export3d.is_none()
                && self.export_draw3d.is_none()
                && !self.native3d.enabled,
            "GLB source switch retained stale view/playback/pending callback"
        );
        ensure!(
            !self.exporter.busy(),
            "Source-switch stage requires previous export completion"
        );
        self.options3d = view3d::Options3d::default();
        self.export_status = None;
        self.options3d.model_sidecars = sidecars;
        self.smoke_open(name, 0);
        Ok(())
    }

    /// Synthetic egui input traverses the production viewport response handler.
    /// This is not an OS-level keyboard/mouse delivery claim.
    pub(crate) fn smoke_glb_input(&self, stage: u8, step: u8, input: &mut egui::RawInput) -> bool {
        let Some(rect) = self.canvas_rect else {
            return false;
        };
        let start = rect.center();
        let end = start
            + if stage == 47 {
                egui::vec2(75., -24.)
            } else {
                egui::vec2(28., 16.)
            };
        let button = if stage == 47 {
            egui::PointerButton::Primary
        } else {
            egui::PointerButton::Secondary
        };
        let event = match step {
            0 => egui::Event::PointerMoved(start),
            1 => egui::Event::PointerButton {
                pos: start,
                button,
                pressed: true,
                modifiers: egui::Modifiers::NONE,
            },
            2 => egui::Event::PointerMoved(end),
            3 => egui::Event::PointerButton {
                pos: end,
                button,
                pressed: false,
                modifiers: egui::Modifiers::NONE,
            },
            4 if stage == 48 => egui::Event::MouseWheel {
                unit: egui::MouseWheelUnit::Point,
                delta: egui::vec2(0., 12.),
                modifiers: egui::Modifiers::NONE,
                phase: egui::TouchPhase::Move,
                source: egui::MouseWheelSource::Unknown,
            },
            _ => return false,
        };
        input.events.push(event);
        true
    }

    pub(crate) fn smoke_glb_configure(&mut self, stage: u8) -> Result<()> {
        use ra2_map_render::asset_preview3d::Style3d;
        use ra2_map_scene::preview_camera::{OrbitCamera, Projection};
        self.pause();
        let aspect = self
            .canvas_rect
            .context("GLB canvas missing")?
            .aspect_ratio();
        let view = self.view3d.as_mut().context("GLB scene missing")?;
        let model = view
            .scene
            .model
            .as_ref()
            .context("GLB request returned voxel payload")?;
        view.grid = false;
        view.axes = false;
        view.background = [0.055, 0.065, 0.08, 1.];
        view.style = Style3d::Studio;
        view.remap_enabled = false;
        if matches!(stage, 46 | 50 | 51 | 52 | 58 | 59) {
            view.camera = OrbitCamera::default();
            view.model_clip = None;
            view.model_seconds = 0.;
            view.frame = 0;
            view.visible.fill(true);
            let bounds = view.bounds().context("GLB empty bounds")?;
            view.camera.fit(bounds, aspect);
        }
        if stage == 49 {
            view.camera.set_projection(Projection::Orthographic);
            let bounds = view.bounds().context("GLB empty bounds")?;
            view.camera.fit(bounds, aspect);
        }
        if matches!(stage, 53 | 54) {
            let clip = model.clips.first().context("Real drone has no animation")?;
            let interval = clip
                .frame_times
                .windows(2)
                .enumerate()
                .find(|(_, t)| t[1] > t[0])
                .context("Drone has no positive key interval")?;
            let fraction = if stage == 53 { 0.2 } else { 0.7 };
            view.model_clip = Some(0);
            view.frame = interval.0;
            view.model_seconds = interval.1[0] + (interval.1[1] - interval.1[0]) * fraction;
        }
        if stage == 55 {
            view.model_speed = 0.1;
        }
        if stage == 57 {
            view.camera.orbit([0.9, -0.23]);
            view.model_advance(0.19);
        }
        // Exercise the production selected-clip fit, then require stage 54
        // and playback to retain that camera across different real poses.
        view.auto_fit = matches!(stage, 53..=55);
        if stage == 55 {
            self.playing = true;
            self.presented_at = Instant::now();
        }
        Ok(())
    }

    pub(crate) fn smoke_glb_probe(&self, stage: u8) -> Result<Option<serde_json::Value>> {
        if let Some(error) = &self.error {
            anyhow::bail!("GLB decode failed: {error}");
        }
        if let Some(error) = self
            .renderer3d
            .as_ref()
            .context("No GLB GPU renderer")?
            .last_error()
        {
            anyhow::bail!("GLB GPU failed: {error}");
        }
        if self.request_id.is_some() {
            return Ok(None);
        }
        if stage == 61 {
            return self.smoke_probe();
        }
        let Some(view) = self.view3d.as_ref() else {
            return Ok(None);
        };
        ensure!(
            self.displayed.is_none() && !self.native3d.enabled,
            "GLB/VXL viewport contains stale native/2D pixels"
        );
        let rect = self.canvas_rect.context("GLB canvas missing")?;
        let bounds = view.bounds().context("Empty model bounds")?;
        let camera = serde_json::json!({"eye":view.camera.position(),"target":view.camera.target,
            "yaw":view.camera.yaw,"pitch":view.camera.pitch,"distance":view.camera.distance,
            "span_y":view.camera.span_y,"projection":format!("{:?}",view.camera.projection())});
        if stage == 60 {
            ensure!(
                view.scene.model.is_none() && view.scene.name.eq_ignore_ascii_case("shad.vxl"),
                "GLB -> VXL did not revoke model payload"
            );
            return Ok(Some(
                serde_json::json!({"name":view.scene.name,"glb_payload_revoked":true,"camera":camera,
                "playing":self.playing,"request_pending":false}),
            ));
        }
        let model = view
            .scene
            .model
            .as_ref()
            .context("GLB returned non-model scene")?;
        let cube = matches!(stage, 46..=51 | 58);
        ensure!(
            model
                .name
                .eq_ignore_ascii_case(if cube { "cube.glb" } else { "drone.glb" }),
            "Wrong real GLB loaded"
        );
        ensure!(
            !model.instances.is_empty()
                && model
                    .dependencies
                    .iter()
                    .any(|d| d.name.eq_ignore_ascii_case(&model.name) && d.bytes > 0),
            "GLB lacks drawable instances/dependency provenance"
        );
        if cube {
            ensure!(
                model.model.nodes.len() == 1
                    && model.instances.len() == 1
                    && model.clips.is_empty(),
                "Real cube topology/animation changed"
            );
        } else {
            ensure!(
                model.model.nodes.len() == 5
                    && model.instances.len() == 5
                    && model
                        .model
                        .images
                        .first()
                        .is_some_and(|i| i.width == 2048 && i.height == 2048),
                "Real drone geometry/embedded image missing"
            );
            ensure!(
                model
                    .model
                    .animations
                    .first()
                    .is_some_and(|a| a.channels.len() == 4)
                    && model
                        .clips
                        .first()
                        .is_some_and(|c| c.frame_times.len() == 21),
                "Real drone four-rotor clip missing"
            );
        }
        let mut textures = Vec::new();
        for texture in [
            &model.sidecars.base_color,
            &model.sidecars.normals,
            &model.sidecars.mask,
        ]
        .into_iter()
        .flatten()
        {
            textures.push(serde_json::json!({"name":texture.name,"source":texture.source,"size":[texture.image.width,texture.image.height]}));
        }
        ensure!(
            textures.len() == if stage == 50 { 3 } else { 0 },
            "Unexpected synthetic sidecar presence/absence"
        );
        if stage == 50 {
            for (suffix, texture) in [
                ("texture", model.sidecars.base_color.as_ref()),
                ("normals", model.sidecars.normals.as_ref()),
                ("mask", model.sidecars.mask.as_ref()),
            ] {
                let texture = texture.context("Synthetic sidecar missing")?;
                ensure!(
                    texture.name == format!("cube.{suffix}.png")
                        && texture.image.width == 64
                        && texture.image.height == 64
                        && texture.image.rgba.len() == 64 * 64 * 4,
                    "Synthetic sidecar winner/dimensions changed"
                );
                for (i, pixel) in texture.image.rgba.as_chunks::<4>().0.iter().enumerate() {
                    let expected = match suffix {
                        "texture" => {
                            if (i / 64 / 8 + i % 64 / 8) % 2 == 0 {
                                [255, 255, 255, 255]
                            } else {
                                [24, 192, 40, 255]
                            }
                        }
                        "normals" => [128, 128, 255, 255],
                        _ => [0, 255, 0, 255],
                    };
                    ensure!(
                        pixel == expected.as_slice(),
                        "Synthetic sidecar decoded texel mismatch: {suffix}, {i}"
                    );
                }
            }
        }

        let expected_root = if matches!(stage, 50 | 51) {
            "synthetic-sidecars"
        } else if stage == 58 {
            "source-b"
        } else {
            "source-a"
        };
        let configured_root = &self
            .source
            .as_ref()
            .and_then(|s| s.resources.as_ref())
            .and_then(|r| r.high_priority.first())
            .context("GLB smoke overlay is not configured")?
            .path;
        ensure!(
            configured_root.is_absolute()
                && configured_root.file_name().and_then(|s| s.to_str()) == Some(expected_root),
            "GLB logical source winner does not match expected mounted overlay"
        );
        let manifest: serde_json::Value = serde_json::from_slice(&std::fs::read(
            configured_root
                .parent()
                .context("GLB logical root has no parent")?
                .join("manifest.json"),
        )?)?;
        let physical_root = std::path::Path::new(
            manifest["materialized_roots"][expected_root]
                .as_str()
                .context("GLB manifest lacks materialized source identity")?,
        );
        let provenance = smoke_verify_materialized_loose(
            &model.source,
            &configured_root.join(&model.name),
            &physical_root.join(&model.name),
        )?;
        for texture in &textures {
            let name = texture["name"].as_str().context("Missing sidecar name")?;
            smoke_verify_materialized_loose(
                texture["source"]
                    .as_str()
                    .context("Missing sidecar source")?,
                &configured_root.join(name),
                &physical_root.join(name),
            )?;
        }
        let matrices = model
            .instances
            .iter()
            .enumerate()
            .map(|(i, _)| model.instance_world_matrix(i, view.model_clip, view.model_seconds))
            .collect::<Result<Vec<_>>>()?;
        // Instance order is the default scene traversal, not body/rotor order.
        // Derive animated instances from the real clip's channel targets and
        // each instance's ancestors instead of assuming a body array index.
        let mut animated_instances = Vec::new();
        if let Some(clip) = view.model_clip.and_then(|i| model.clips.get(i)) {
            let animation = &model.model.animations[clip.animation];
            for (index, instance) in model.instances.iter().enumerate() {
                let mut node = Some(instance.node);
                for _ in 0..model.model.nodes.len() {
                    let Some(current) = node else { break };
                    if animation
                        .channels
                        .iter()
                        .any(|channel| channel.node == current)
                    {
                        animated_instances.push(index);
                        break;
                    }
                    node = model.model.parents[current];
                }
            }
        }
        let selected_clip_bounds = view.model_animation_bounds();
        let selected_fit_extent_ratio =
            selected_clip_bounds
                .zip(model.rest_bounds)
                .map(|(fit, rest)| {
                    let fit_extent = (0..3)
                        .map(|axis| fit.max[axis] - fit.min[axis])
                        .fold(0.0_f32, f32::max);
                    let rest_extent = (0..3)
                        .map(|axis| rest.max[axis] - rest.min[axis])
                        .fold(0.0_f32, f32::max);
                    fit_extent / rest_extent.max(f32::MIN_POSITIVE)
                });
        let selected_clip_auto_fit = view.auto_fit
            && selected_clip_bounds.is_some_and(|bounds| {
                let mut expected = view.camera.clone();
                expected.fit(bounds, rect.aspect_ratio());
                expected == view.camera
            });
        Ok(Some(
            serde_json::json!({"name":model.name,"source":model.source,"instances":model.instances.len(),
            "instance_nodes":model.instances.iter().map(|instance|instance.node).collect::<Vec<_>>(),
            "animated_instance_indices":animated_instances,
            "nodes":model.model.nodes.len(),"embedded_images":model.model.images.iter().map(|i|[i.width,i.height]).collect::<Vec<_>>(),
            "dependencies":model.dependencies.iter().map(|d|serde_json::json!({"name":d.name,"source":d.source,"bytes":d.bytes})).collect::<Vec<_>>(),
            "clips":model.clips.iter().map(|c|serde_json::json!({"name":c.name,"frame_times":c.frame_times,"time_range":c.time_range})).collect::<Vec<_>>(),
            "model_clip":view.model_clip,"seconds":view.model_seconds,"frame":view.frame,"speed":view.model_speed,"playing":self.playing,
            "world_matrices":matrices,"camera":camera,"view_projection":view.camera.matrix(rect.aspect_ratio(),bounds),
            "bounds":{"min":bounds.min,"max":bounds.max},"sidecars":textures,"sidecars_enabled":self.options3d.model_sidecars,
            "synthetic_sidecars":matches!(stage,50|51),"sidecar_source_texels_verified":stage==50,
            "configured_overlay":configured_root,"materialized_provenance":provenance,
            "request_pending":false,"grid_axes_disabled":!view.grid&&!view.axes,
            "source_switch_revoked_previous_view":matches!(stage,46|50|51|52|58|59),
            "animation_bound_available":model.animation_bounds.is_some(),
            "selected_clip_auto_fit":selected_clip_auto_fit,
            "selected_fit_extent_ratio":selected_fit_extent_ratio,
            "selected_clip_bounds":selected_clip_bounds.map(|bounds|serde_json::json!({"min":bounds.min,"max":bounds.max})),
            "warnings":model.warnings.iter().map(ToString::to_string).collect::<Vec<_>>()}),
        ))
    }

    /// JSON persistence may perturb an f64 rendering of a lifted f32. Compare
    /// exact source f32 bits, without accepting a changed f32 ULP.
    pub(crate) fn smoke_glb_pose_changed(a: &serde_json::Value, b: &serde_json::Value) -> bool {
        !smoke_f32_tree_eq(a, b)
    }

    pub(crate) fn smoke_glb_playback_state(&mut self, stop: bool) -> Result<f32> {
        if stop {
            self.pause();
        }
        Ok(self
            .view3d
            .as_ref()
            .context("No GLB playback scene")?
            .model_seconds)
    }
}

/// Check both identity and contents: two byte-identical overlays are still
/// different winners. Canonicalization handles Windows extended paths/symlinks.
fn smoke_verify_materialized_loose(
    actual_source: &str,
    logical_file: &std::path::Path,
    materialized_file: &std::path::Path,
) -> Result<serde_json::Value> {
    let actual = std::path::Path::new(
        actual_source
            .strip_prefix("loose:")
            .context("Expected a loose materialized winner")?,
    )
    .canonicalize()?;
    let expected = materialized_file.canonicalize()?;
    ensure!(
        actual == expected,
        "GLB materialized winner mismatch: {} != {}",
        actual.display(),
        expected.display()
    );
    let logical = logical_file.canonicalize()?;
    ensure!(
        std::fs::metadata(&actual)?.len() <= 4 * 1024 * 1024
            && std::fs::metadata(&logical)?.len() <= 4 * 1024 * 1024,
        "GLB smoke provenance comparison exceeds fixture limit"
    );
    let bytes = std::fs::read(&actual)?;
    ensure!(
        bytes == std::fs::read(&logical)?,
        "Materialized GLB/sidecar differs from logical fixture"
    );
    Ok(
        serde_json::json!({"logical_file":logical,"physical_file":actual,
        "canonical_winner_verified":true,"byte_identical":true,"bytes":bytes.len()}),
    )
}

/// Foreground comparison is deliberately luminance-independent: a real gray
/// drone is valid, but an empty/flat viewport is not. Never reuse the VXL-only
/// "colorful palette" assertion for a physically shaded GLB.
fn smoke_glb_foreground(image: &image::RgbaImage) -> Result<([u8; 3], usize, usize)> {
    let mut colors = std::collections::HashMap::<[u8; 3], usize>::new();
    for p in image.pixels() {
        *colors.entry([p[0], p[1], p[2]]).or_default() += 1;
    }
    let (background, count) = colors
        .iter()
        .max_by_key(|(_, n)| **n)
        .context("Empty GLB screenshot")?;
    ensure!(
        *count > image.width() as usize * image.height() as usize / 5,
        "GLB window lacks a credible flat background"
    );
    let mut tones = std::collections::HashSet::new();
    let mut foreground = 0;
    for p in image.pixels() {
        if (0..3).any(|c| p[c].abs_diff(background[c]) > 18) {
            foreground += 1;
            tones.insert([p[0], p[1], p[2]]);
        }
    }
    ensure!(
        foreground >= 128 && tones.len() >= 2,
        "GLB empty/flat geometry: foreground={foreground}, tones={}",
        tones.len()
    );
    Ok((*background, foreground, tones.len()))
}

pub(super) fn smoke_glb_image_difference(
    a: &image::RgbaImage,
    b: &image::RgbaImage,
) -> Result<(usize, f64)> {
    let a = image::imageops::resize(a, 256, 256, image::imageops::FilterType::Nearest);
    let b = image::imageops::resize(b, 256, 256, image::imageops::FilterType::Nearest);
    let (background, _, _) = smoke_glb_foreground(&a)?;
    let mut changed = 0;
    let mut error = 0u64;
    let mut samples = 0u64;
    for (a, b) in a.pixels().zip(b.pixels()) {
        if (0..3).any(|c| a[c].abs_diff(background[c]) > 18 || b[c].abs_diff(background[c]) > 18) {
            let delta = (0..3).map(|c| u64::from(a[c].abs_diff(b[c]))).sum::<u64>();
            if (0..3).any(|c| a[c].abs_diff(b[c]) > 3) {
                changed += 1;
            }
            error += delta;
            samples += 3;
        }
    }
    ensure!(samples > 0, "GLB comparison has no foreground samples");
    Ok((changed, error as f64 / samples as f64))
}

/// Use the same endpoint rounding and screen clamp as egui-wgpu's callback.
/// Return its full physical viewport plus an interior crop excluding UI edges.
fn smoke_glb_capture_geometry(
    rect: egui::Rect,
    pixels_per_point: f32,
    screen_size_px: [u32; 2],
) -> Result<([i32; 4], [usize; 4])> {
    ensure!(
        rect.is_finite()
            && pixels_per_point.is_finite()
            && pixels_per_point > 0.
            && screen_size_px.iter().all(|size| *size <= i32::MAX as u32),
        "Invalid GLB callback geometry"
    );
    let viewport = egui::PaintCallbackInfo {
        viewport: rect,
        clip_rect: rect,
        pixels_per_point,
        screen_size_px,
    }
    .viewport_in_pixels();
    // Check signed dimensions before subtracting the inset or casting: an
    // empty screen-clamped viewport must fail closed, not become usize::MAX.
    ensure!(
        viewport.width_px > 36 && viewport.height_px > 36,
        "GLB physical canvas is empty/clipped"
    );
    let bounds = [
        viewport.left_px,
        viewport.top_px,
        viewport.width_px,
        viewport.height_px,
    ];
    let crop = [
        (viewport.left_px + 2) as usize,
        (viewport.top_px + 2) as usize,
        (viewport.left_px + viewport.width_px - 2) as usize,
        (viewport.top_px + viewport.height_px - 2) as usize,
    ];
    Ok((bounds, crop))
}

/// Map an opaque offscreen export into the exact rounded callback viewport
/// before applying the same two-pixel inset as the native window capture.
/// Frame3d rounds width/height; egui rounds both endpoints. They can differ by
/// one pixel, so reproduce the quad's clamp-to-edge bilinear sampling at pixel
/// centers (not image::resize's wider minification kernel). Never align images
/// by searching for a favorable offset: mapping comes only from UI geometry.
pub(super) fn smoke_glb_composite_snapshot(
    source: &image::RgbaImage,
    viewport: [u32; 2],
) -> Result<image::RgbaImage> {
    let [width, height] = viewport;
    ensure!(
        width > 4
            && height > 4
            && u64::from(width) * u64::from(height) <= 16_000_000
            && source.width() > 0
            && source.height() > 0,
        "Invalid GLB snapshot callback dimensions"
    );
    Ok(image::RgbaImage::from_fn(width - 4, height - 4, |x, y| {
        if source.dimensions() == (width, height) {
            return *source.get_pixel(x + 2, y + 2);
        }
        let sx = ((x as f64 + 2.5) * f64::from(source.width()) / f64::from(width) - 0.5)
            .clamp(0., f64::from(source.width() - 1));
        let sy = ((y as f64 + 2.5) * f64::from(source.height()) / f64::from(height) - 0.5)
            .clamp(0., f64::from(source.height() - 1));
        let (x0, y0) = (sx.floor() as u32, sy.floor() as u32);
        let (x1, y1) = (
            (x0 + 1).min(source.width() - 1),
            (y0 + 1).min(source.height() - 1),
        );
        let (tx, ty) = (sx.fract(), sy.fract());
        image::Rgba(std::array::from_fn(|c| {
            let top =
                f64::from(source[(x0, y0)][c]) * (1. - tx) + f64::from(source[(x1, y0)][c]) * tx;
            let bottom =
                f64::from(source[(x0, y1)][c]) * (1. - tx) + f64::from(source[(x1, y1)][c]) * tx;
            (top * (1. - ty) + bottom * ty).round() as u8
        }))
    }))
}

impl Browser {
    pub(crate) fn smoke_glb_window(
        &self,
        ctx: &egui::Context,
        image: &egui::ColorImage,
        stage: u8,
        output: &std::path::Path,
    ) -> Result<serde_json::Value> {
        let view = self
            .view3d
            .as_ref()
            .context("GLB screenshot has no scene")?;
        ensure!(
            !view.grid && !view.axes,
            "GLB foreground proof must not count grid/axes as geometry"
        );
        let rect = self.canvas_rect.context("GLB screenshot has no canvas")?;
        let ppp = ctx.pixels_per_point();
        let [width, height] = image.resolution();
        let (viewport, [left, top, right, bottom]) =
            smoke_glb_capture_geometry(rect, ppp, [width.try_into()?, height.try_into()?])?;
        let mut pixels = Vec::with_capacity((right - left) * (bottom - top) * 4);
        for y in top..bottom {
            for x in left..right {
                pixels.extend(image.pixels()[y * width + x].to_array());
            }
        }
        let crop = image::RgbaImage::from_raw((right - left) as u32, (bottom - top) as u32, pixels)
            .context("GLB crop dimensions invalid")?;
        let name = Self::smoke_stage_name(stage);
        crop.save(output.join(format!("{name}-canvas.png")))?;
        let (background, foreground, tones) = smoke_glb_foreground(&crop)?;
        let hash = ra2_map_assets::profile::hash(crop.as_raw());
        let mut evidence = serde_json::json!({"observed_nonempty_gpu_screenshots":1,"crop_physical":[left,top,right,bottom],
            "viewport_physical":viewport,
            "pixels":crop.width() as u64*crop.height() as u64,"nonbackground_pixels":foreground,
            "foreground_tones":tones,"background_rgb":background,"rgba_fnv1a64":format!("{hash:016x}"),
            "grid_axes_disabled":true,"canvas_screenshot":format!("{name}-canvas.png")});
        let baseline = match stage {
            47 => Some(46),
            48 => Some(47),
            49 => Some(48),
            51 => Some(50),
            54 => Some(53),
            55 => Some(54),
            57 => Some(56),
            _ => None,
        };
        if let Some(baseline) = baseline {
            let old = image::open(
                output.join(format!("{}-canvas.png", Self::smoke_stage_name(baseline))),
            )?
            .to_rgba8();
            let (changed, mae) = smoke_glb_image_difference(&old, &crop)?;
            let minimum = if matches!(stage, 54 | 55) { 8 } else { 32 };
            ensure!(
                changed >= minimum && mae > 0.08,
                "GLB window change not evidenced: stage={stage}, changed={changed}, MAE={mae}"
            );
            evidence["comparison"] = serde_json::json!({"baseline_stage":baseline,"changed_foreground_pixels":changed,
                "foreground_rgb_mae":mae,"minimum_changed_pixels":minimum,"changed_rgb_tolerance":3,
                "normalized_comparison_size":[256,256],"pixel_change_verified":true});
        }
        Ok(evidence)
    }

    /// Do not mutate the live camera until the UI consumed pending_export3d
    /// and froze its immutable Frame3d. Completion itself may still be pending.
    pub(crate) fn smoke_glb_export_submitted(&self, path: &std::path::Path) -> bool {
        self.pending_export3d.is_none()
            && (self.export_draw3d.is_some() || self.exporter.busy() || path.is_file())
    }

    pub(crate) fn smoke_glb_verify_export(
        &self,
        output: &std::path::Path,
    ) -> Result<serde_json::Value> {
        let path = output.join("drone-snapshot.png");
        ensure!(
            self.smoke3d_export_ready(&path)?,
            "GLB async export not complete"
        );
        let report: serde_json::Value =
            serde_json::from_slice(&std::fs::read(output.join("report.json"))?)?;
        let expected = report[Self::smoke_stage_name(56)]["export_snapshot_size"]
            .as_array()
            .context("GLB frozen size missing")?;
        let expected = [
            expected[0].as_u64().context("Invalid frozen width")? as u32,
            expected[1].as_u64().context("Invalid frozen height")? as u32,
        ];
        let png = image::open(&path)?.to_rgba8();
        ensure!(
            [png.width(), png.height()] == expected && png.width() > 8 && png.height() > 8,
            "GLB export dimensions do not match frozen request"
        );
        ensure!(
            png.pixels().all(|p| p[3] == 255),
            "GLB opaque export has incorrect alpha"
        );
        let (_, foreground, tones) = smoke_glb_foreground(&png)?;
        let viewport = report[Self::smoke_stage_name(56)]["gpu_window"]["viewport_physical"]
            .as_array()
            .filter(|values| values.len() == 4)
            .context("GLB frozen callback viewport missing")?;
        let viewport_size = [
            u32::try_from(viewport[2].as_u64().context("Invalid viewport width")?)?,
            u32::try_from(viewport[3].as_u64().context("Invalid viewport height")?)?,
        ];
        let png = smoke_glb_composite_snapshot(&png, viewport_size)?;
        let frozen =
            image::open(output.join(format!("{}-canvas.png", Self::smoke_stage_name(56))))?
                .to_rgba8();
        let current =
            image::open(output.join(format!("{}-canvas.png", Self::smoke_stage_name(57))))?
                .to_rgba8();
        ensure!(
            frozen.dimensions() == png.dimensions(),
            "GLB snapshot comparison does not share the callback pixel coordinates"
        );
        let (_, frozen_error) = smoke_glb_image_difference(&frozen, &png)?;
        let (_, live_error) = smoke_glb_image_difference(&current, &png)?;
        ensure!(
            frozen_error < 12. && live_error > frozen_error + 3.,
            "GLB snapshot was not frozen: frozen MAE={frozen_error}, live MAE={live_error}"
        );
        Ok(
            serde_json::json!({"path":"drone-snapshot.png","size":expected,"file_bytes":std::fs::metadata(&path)?.len(),
            "nonbackground_pixels":foreground,"foreground_tones":tones,"frozen_foreground_rgb_mae":frozen_error,
            "live_foreground_rgb_mae":live_error,"snapshot_preserved_after_camera_pose_change":true,
            "async_production_export":true,"opaque_background_alpha_verified":true,
            "comparison_mapping":"egui rounded callback viewport, bilinear composite, two-pixel inset"}),
        )
    }
}

#[cfg(test)]
mod glb_smoke_tests {
    use super::*;
    fn gray_model() -> image::RgbaImage {
        image::RgbaImage::from_fn(64, 64, |x, y| {
            if (16..48).contains(&x) && (16..48).contains(&y) {
                let c = if x < 32 { 100 } else { 180 };
                image::Rgba([c, c, c, 255])
            } else {
                image::Rgba([14, 17, 20, 255])
            }
        })
    }
    #[test]
    fn glb_pose_comparison_uses_exact_f32_across_json_persistence() {
        let before = serde_json::json!([f32::from_bits(0x3eaaaaab), 1.0f32]);
        let persisted =
            serde_json::from_slice(&serde_json::to_vec_pretty(&before).unwrap()).unwrap();
        assert!(!Browser::smoke_glb_pose_changed(&before, &persisted));
        let changed = serde_json::json!([f32::from_bits(0x3eaaaaac), 1.0f32]);
        assert!(Browser::smoke_glb_pose_changed(&before, &changed));
    }
    #[test]
    fn gray_glb_requires_nonempty_multitone_foreground() {
        assert!(smoke_glb_foreground(&gray_model()).is_ok());
        assert!(
            smoke_glb_foreground(&image::RgbaImage::from_pixel(
                64,
                64,
                image::Rgba([14, 17, 20, 255])
            ))
            .is_err()
        );
        let flat = image::RgbaImage::from_fn(64, 64, |x, y| {
            if (16..48).contains(&x) && (16..48).contains(&y) {
                image::Rgba([100, 100, 100, 255])
            } else {
                image::Rgba([14, 17, 20, 255])
            }
        });
        assert!(smoke_glb_foreground(&flat).is_err());
    }
    #[test]
    fn glb_snapshot_fractional_dpi_uses_callback_pixels_not_ceil_crop() {
        // 10.2 * 1.5 = 15.3: the callback starts at 15, not ceil(15.3).
        let rect = egui::Rect::from_min_size(egui::pos2(10.2, 10.2), egui::vec2(64., 64.));
        let ppp = 1.5;
        let (viewport, crop) = smoke_glb_capture_geometry(rect, ppp, [128, 128]).unwrap();
        assert_eq!(viewport, [15, 15, 96, 96]);
        assert_eq!(crop, [17, 17, 109, 109]);
        let (up, _) =
            smoke_glb_capture_geometry(rect.translate(egui::vec2(0.4, 0.4)), ppp, [128, 128])
                .unwrap();
        assert_eq!(up, [16, 16, 96, 96]);
        let export =
            image::imageops::resize(&gray_model(), 96, 96, image::imageops::FilterType::Nearest);
        let mut window = image::RgbaImage::new(128, 128);
        image::imageops::replace(
            &mut window,
            &export,
            i64::from(viewport[0]),
            i64::from(viewport[1]),
        );
        let actual = image::imageops::crop_imm(
            &window,
            crop[0] as u32,
            crop[1] as u32,
            (crop[2] - crop[0]) as u32,
            (crop[3] - crop[1]) as u32,
        )
        .to_image();
        let expected = smoke_glb_composite_snapshot(&export, [96, 96]).unwrap();
        assert_eq!(actual, expected);
        let old_crop = image::imageops::crop_imm(&window, 18, 18, 91, 91).to_image();
        assert!(smoke_glb_image_difference(&old_crop, &expected).unwrap().1 > 0.);
    }

    #[test]
    fn glb_capture_rejects_empty_clipped_and_invalid_viewports_before_unsigned_crop() {
        for rect in [
            egui::Rect::ZERO,
            egui::Rect::from_min_size(egui::pos2(-200., -200.), egui::vec2(100., 100.)),
            egui::Rect::from_min_size(egui::pos2(200., 200.), egui::vec2(100., 100.)),
            egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(36., 100.)),
        ] {
            assert!(smoke_glb_capture_geometry(rect, 1., [128, 128]).is_err());
        }
        let rect = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(64., 64.));
        for scale in [0., -1., f32::NAN, f32::INFINITY] {
            assert!(smoke_glb_capture_geometry(rect, scale, [128, 128]).is_err());
        }
        assert!(smoke_glb_capture_geometry(rect, 1., [u32::MAX, 128]).is_err());
    }

    #[test]
    fn glb_snapshot_composite_preserves_high_frequency_bilinear_sampling() {
        let source = image::RgbaImage::from_fn(8, 8, |x, y| {
            image::Rgba([
                if x % 2 == 0 { 0 } else { 255 },
                if y % 2 == 0 { 0 } else { 255 },
                0,
                255,
            ])
        });
        for viewport in [[7, 8], [9, 8], [8, 7], [8, 9]] {
            let actual = smoke_glb_composite_snapshot(&source, viewport).unwrap();
            let stripe = |pixel: u32, size: u32| {
                let source = (f64::from(pixel) + 2.5) * 8. / f64::from(size) - 0.5;
                let fraction = source.fract();
                (255.
                    * if (source.floor() as u32).is_multiple_of(2) {
                        fraction
                    } else {
                        1. - fraction
                    })
                .round() as u8
            };
            for (x, y, pixel) in actual.enumerate_pixels() {
                assert!(pixel[0].abs_diff(stripe(x, viewport[0])) <= 1);
                assert!(pixel[1].abs_diff(stripe(y, viewport[1])) <= 1);
                assert_eq!([pixel[2], pixel[3]], [0, 255]);
            }
        }
    }

    #[test]
    fn glb_snapshot_composite_samples_linear_pixel_centers_and_rejects_invalid_sizes() {
        // A linear color plane supplies an independent bilinear oracle;
        // exercise minification, magnification and unequal X/Y scaling.
        let source = image::RgbaImage::from_fn(16, 12, |x, y| {
            image::Rgba([(x * 10) as u8, (y * 10) as u8, 80, 255])
        });
        for viewport in [[15, 11], [17, 13], [31, 7], [16, 12]] {
            let actual = smoke_glb_composite_snapshot(&source, viewport).unwrap();
            assert_eq!(actual.dimensions(), (viewport[0] - 4, viewport[1] - 4));
            for (x, y, p) in actual.enumerate_pixels() {
                let red =
                    (((x as f64 + 2.5) * 16. / f64::from(viewport[0]) - 0.5) * 10.).round() as u8;
                let green =
                    (((y as f64 + 2.5) * 12. / f64::from(viewport[1]) - 0.5) * 10.).round() as u8;
                assert!(p[0].abs_diff(red) <= 1 && p[1].abs_diff(green) <= 1);
                assert_eq!([p[2], p[3]], [80, 255]);
            }
        }
        for size in [[0, 10], [10, 4], [u32::MAX, u32::MAX]] {
            assert!(smoke_glb_composite_snapshot(&source, size).is_err());
        }
        assert!(smoke_glb_composite_snapshot(&image::RgbaImage::new(0, 0), [8, 8]).is_err());
    }

    #[test]
    fn glb_difference_does_not_count_identical_or_rgb_tolerance_as_motion() {
        let old = gray_model();
        let (changed, error) = smoke_glb_image_difference(&old, &old).unwrap();
        assert_eq!(changed, 0);
        assert_eq!(error, 0.);
        let mut near = old.clone();
        for p in near.pixels_mut() {
            if p[0] > 30 {
                for c in 0..3 {
                    p[c] += 3;
                }
            }
        }
        assert_eq!(smoke_glb_image_difference(&old, &near).unwrap().0, 0);
        let mut moved = old.clone();
        for y in 20..40 {
            for x in 20..30 {
                moved.put_pixel(x, y, image::Rgba([200, 180, 150, 255]));
            }
        }
        let (changed, error) = smoke_glb_image_difference(&old, &moved).unwrap();
        assert!(changed >= 32 && error > 0.08);
    }
}

// These fields originate as f32. serde_json's default decimal parser may move
// the promoted f64 one ULP, while the original f32 remains bit-identical. This
// is a typed representation comparison, never an epsilon/tolerance comparison.
fn smoke_f32_tree_eq(a: &serde_json::Value, b: &serde_json::Value) -> bool {
    match (a, b) {
        (serde_json::Value::Null, serde_json::Value::Null) => true,
        (serde_json::Value::Array(a), serde_json::Value::Array(b)) => {
            a.len() == b.len() && a.iter().zip(b).all(|(a, b)| smoke_f32_tree_eq(a, b))
        }
        (serde_json::Value::Number(a), serde_json::Value::Number(b)) => {
            match (a.as_f64(), b.as_f64()) {
                (Some(a), Some(b)) => {
                    a.is_finite()
                        && b.is_finite()
                        && (a as f32).is_finite()
                        && (b as f32).is_finite()
                        && (a as f32).to_bits() == (b as f32).to_bits()
                }
                _ => false,
            }
        }
        _ => false,
    }
}

impl Browser {
    pub(crate) fn smoke_restored_view_f32_eq(
        current: &serde_json::Value,
        previous: &serde_json::Value,
    ) -> bool {
        for key in ["bounds", "fit_bounds", "eye"] {
            let (Some(a), Some(b)) = (current.get(key), previous.get(key)) else {
                return false;
            };
            if !smoke_f32_tree_eq(a, b) {
                return false;
            }
        }
        let (Some(a), Some(b)) = (current["parts"].as_array(), previous["parts"].as_array()) else {
            return false;
        };
        if a.len() != b.len() {
            return false;
        }
        a.iter().zip(b).all(|(a, b)| {
            let (Some(mut a), Some(mut b)) = (a.as_object().cloned(), b.as_object().cloned())
            else {
                return false;
            };
            for key in ["pose", "bounds"] {
                let (Some(a), Some(b)) = (a.remove(key), b.remove(key)) else {
                    return false;
                };
                if !smoke_f32_tree_eq(&a, &b) {
                    return false;
                }
            }
            // Names, roles, visibility, counts and every unrecognized metadata
            // field retain strict JSON equality, without numeric coercion.
            a == b
        })
    }
}

#[cfg(test)]
mod restored_f32_contract_tests {
    use super::*;
    fn contract() -> serde_json::Value {
        let f = f32::from_bits(0x3eaaaaab);
        serde_json::json!({"parts":[{"name":"hull","role":"Body","visible":true,"vertices":8,
            "triangles":12,"pose_frames":2,"pose":[[f,0.,0.,0.],[0.,f,0.,0.],[0.,0.,f,0.],[f,0.,0.,1.]],"bounds":[([f;3]),([f;3])]}],
            "bounds":[([f;3]),([f;3])],"fit_bounds":[([f;3]),([f;3])],"eye":([f;3])})
    }
    #[test]
    fn restored_f32_contract_survives_default_json_roundtrip() {
        let before = contract();
        let after = serde_json::from_slice(&serde_json::to_vec_pretty(&before).unwrap()).unwrap();
        assert!(Browser::smoke_restored_view_f32_eq(&before, &after));
    }
    #[test]
    fn restored_f32_contract_rejects_one_f32_ulp_in_each_float_field() {
        let before = contract();
        for path in [
            "/parts/0/pose/0/0",
            "/parts/0/bounds/0/0",
            "/bounds/0/0",
            "/fit_bounds/0/0",
            "/eye/0",
        ] {
            let mut after = before.clone();
            let leaf = after.pointer_mut(path).unwrap();
            let original = leaf.as_f64().unwrap() as f32;
            *leaf = serde_json::json!(f32::from_bits(original.to_bits() + 1));
            let after = serde_json::from_slice(&serde_json::to_vec(&after).unwrap()).unwrap();
            assert!(
                !Browser::smoke_restored_view_f32_eq(&before, &after),
                "accepted changed f32 at {path}"
            );
        }
    }
    #[test]
    fn restored_f32_contract_keeps_nonfloat_metadata_strict() {
        let before = contract();
        for (path, replacement) in [
            ("/parts/0/visible", serde_json::json!(false)),
            ("/parts/0/vertices", serde_json::json!(9)),
            ("/parts/0/name", serde_json::json!("other")),
        ] {
            let mut after = before.clone();
            *after.pointer_mut(path).unwrap() = replacement;
            assert!(!Browser::smoke_restored_view_f32_eq(&before, &after));
        }
        let mut missing = before.clone();
        missing.as_object_mut().unwrap().remove("eye");
        assert!(!Browser::smoke_restored_view_f32_eq(&before, &missing));
    }
}

fn smoke_renderer_cache_drained(
    stats: Option<&ra2_map_render::asset_preview3d::ResourceStats3d>,
) -> bool {
    stats.is_some_and(|stats| {
        stats.scenes == 0
            && stats.targets == 0
            && stats.geometry_bytes == 0
            && stats.target_bytes == 0
            && stats.readbacks == 0
            && !stats.clear_pending
    })
}

fn smoke_asset_preview_textures(
    ctx: &egui::Context,
    current: Option<egui::TextureId>,
) -> (serde_json::Value, bool) {
    let manager = ctx.tex_manager();
    let manager = manager.read();
    let mut entries = Vec::new();
    let mut ids = Vec::new();
    for (id, meta) in manager.allocated().filter(|(_, meta)| {
        matches!(
            meta.name.as_str(),
            "asset-preview" | "asset-preview-native-context"
        )
    }) {
        ids.push(*id);
        entries.push(serde_json::json!({"id":format!("{id:?}"),"name":meta.name,
            "size":meta.resolution,"bytes":meta.bytes_used(),"retain_count":meta.retain_count}));
    }
    let only_current = ids.len() == 1 && current == Some(ids[0]);
    let bytes: usize = entries
        .iter()
        .filter_map(|entry| entry["bytes"].as_u64())
        .map(|n| n as usize)
        .sum();
    (
        serde_json::json!({"count":ids.len(),"bytes":bytes,"entries":entries,
        "scope":"egui TextureManager allocated metadata named asset-preview or asset-preview-native-context; excludes font/other UI textures and is not GPU residency",
        "final_expected_count":1,"current_texture_matches_single_allocation":only_current}),
        only_current,
    )
}

#[cfg(test)]
mod soak_resource_tests {
    use super::*;
    use ra2_map_render::asset_preview3d::ResourceStats3d;
    #[test]
    fn soak_renderer_drain_requires_available_all_zero_snapshot() {
        assert!(!smoke_renderer_cache_drained(None));
        let zero = ResourceStats3d::default();
        assert!(smoke_renderer_cache_drained(Some(&zero)));
        for nonzero in [
            ResourceStats3d { scenes: 1, ..zero },
            ResourceStats3d { targets: 1, ..zero },
            ResourceStats3d {
                geometry_bytes: 1,
                ..zero
            },
            ResourceStats3d {
                target_bytes: 1,
                ..zero
            },
            ResourceStats3d {
                readbacks: 1,
                ..zero
            },
            ResourceStats3d {
                clear_pending: true,
                ..zero
            },
        ] {
            assert!(
                !smoke_renderer_cache_drained(Some(&nonzero)),
                "accepted {nonzero:?}"
            );
        }
    }
    #[test]
    fn soak_named_texture_drain_requires_only_current_asset_preview() {
        let ctx = egui::Context::default();
        let color = || egui::ColorImage::from_rgba_unmultiplied([1, 1], &[1, 2, 3, 255]);
        let other = ctx.load_texture("unrelated-ui", color(), egui::TextureOptions::NEAREST);
        let old = ctx.load_texture("asset-preview", color(), egui::TextureOptions::NEAREST);
        let current = ctx.load_texture("asset-preview", color(), egui::TextureOptions::NEAREST);
        let (stats, drained) = smoke_asset_preview_textures(&ctx, Some(current.id()));
        assert_eq!(stats["count"], 2);
        assert!(!drained);
        drop(old);
        let (stats, drained) = smoke_asset_preview_textures(&ctx, Some(current.id()));
        assert_eq!(stats["count"], 1);
        assert!(drained);
        assert!(!smoke_asset_preview_textures(&ctx, Some(other.id())).1);
        drop(current);
        assert!(!smoke_asset_preview_textures(&ctx, None).1);
    }
}

#[cfg(test)]
mod materialized_provenance_tests {
    use super::*;
    #[test]
    fn materialized_winner_requires_both_exact_path_and_fixture_bytes() {
        let dir = tempfile::tempdir().unwrap();
        let logical = dir.path().join("logical.glb");
        let expected = dir.path().join("expected.glb");
        let other = dir.path().join("other.glb");
        for file in [&logical, &expected, &other] {
            std::fs::write(file, b"glTF fixture").unwrap();
        }
        let source = format!("loose:{}", expected.display());
        assert!(smoke_verify_materialized_loose(&source, &logical, &expected).is_ok());
        let wrong = format!("loose:{}", other.display());
        assert!(smoke_verify_materialized_loose(&wrong, &logical, &expected).is_err());
        std::fs::write(&expected, b"different bytes").unwrap();
        assert!(smoke_verify_materialized_loose(&source, &logical, &expected).is_err());
        assert!(smoke_verify_materialized_loose("mix:fixture", &logical, &expected).is_err());
    }
}
