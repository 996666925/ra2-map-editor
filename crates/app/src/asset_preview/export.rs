//! Single-flight PNG export. Placement is explicit: SHP callers normally pass
//! `image.info.offset`; TMP callers can pass `[0, 0]` without changing metadata.
use crate::i18n::{deferred, tr};
use std::{
    io::{BufWriter, Write},
    path::{Path, PathBuf},
    sync::{Arc, mpsc},
};

use anyhow::{Context, Result, ensure};
use eframe::egui;
use image::{ExtendedColorType, ImageEncoder, codecs::png::PngEncoder};
use ra2_map_assets::assets::DecodedImage;

type Completion = std::result::Result<PathBuf, String>;

#[derive(Default)]
pub(super) struct Exporter {
    // Keep the error chain intact until the UI knows which language to display.
    completion: Option<mpsc::Receiver<Result<PathBuf>>>,
}

impl Exporter {
    /// Starts one export; `origin` is the source's top-left in canvas coordinates,
    /// not an additional translation of `info.offset`. All pixel work and I/O run
    /// on the worker. A completed job remains busy until `poll` consumes it.
    pub(super) fn start(
        &mut self,
        ctx: &egui::Context,
        image: Arc<DecodedImage>,
        canvas: [u32; 2],
        origin: [i32; 2],
        path: PathBuf,
    ) -> Result<()> {
        ensure!(!self.busy(), tr!(preview.png_export_pending));
        ensure!(
            path.file_name().is_some(),
            tr!(preview.png_destination_needs_file_name)
        );
        // Freeze a relative destination before handing it to another thread.
        let destination = if path.is_absolute() {
            path.clone()
        } else {
            std::env::current_dir()
                .context(tr!(preview.resolve_png_destination_directory))?
                .join(&path)
        };
        let (sender, receiver) = mpsc::channel();
        let ctx = ctx.clone();
        std::thread::Builder::new()
            .name("asset-preview-png".into())
            .spawn(move || {
                let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                    export_png(&image, canvas, origin, &destination).map(|()| path)
                }))
                .unwrap_or_else(|_| {
                    Err(anyhow::anyhow!(deferred!(
                        preview.png_export_worker_panicked
                    )))
                });
                let _ = sender.send(result);
                ctx.request_repaint();
            })
            .context(tr!(preview.start_png_export_worker))?;
        self.completion = Some(receiver);
        Ok(())
    }

    /// Capture is scheduled with this frame's immutable callback, while all
    /// polling, RGBA conversion and PNG encoding run off the UI/render thread.
    /// A source switch never changes the captured scene or destination.
    pub(super) fn start3d(
        &mut self,
        ctx: &egui::Context,
        device: wgpu::Device,
        ticket: ra2_map_render::asset_preview3d::Readback3d,
        path: PathBuf,
    ) -> Result<()> {
        ensure!(!self.busy(), tr!(preview.png_export_pending));
        ensure!(
            path.file_name().is_some(),
            tr!(preview.png_destination_needs_file_name)
        );
        let destination = if path.is_absolute() {
            path.clone()
        } else {
            std::env::current_dir()
                .context(tr!(preview.resolve_png_destination_directory))?
                .join(&path)
        };
        let (sender, receiver) = mpsc::channel();
        let ctx = ctx.clone();
        std::thread::Builder::new()
            .name("asset-preview-3d-png".into())
            .spawn(move || {
                let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(
                    || -> Result<PathBuf> {
                        let deadline =
                            std::time::Instant::now() + std::time::Duration::from_secs(30);
                        let image = loop {
                            if let Some(image) = ticket
                                .try_take_localized(&device)
                                .map_err(anyhow::Error::msg)?
                            {
                                break image;
                            }
                            ensure!(
                                std::time::Instant::now() < deadline,
                                deferred!(preview.value_3d_capture_timed_out_before_gpu)
                            );
                            std::thread::sleep(std::time::Duration::from_millis(4));
                        };
                        write_atomically(&destination, |writer| {
                            PngEncoder::new(writer)
                                .write_image(
                                    &image.rgba,
                                    image.size[0],
                                    image.size[1],
                                    ExtendedColorType::Rgba8,
                                )
                                .with_context(|| deferred!(preview.encode_captured_3d_png))
                        })?;
                        Ok(path)
                    },
                ))
                .unwrap_or_else(|_| {
                    Err(anyhow::anyhow!(deferred!(
                        preview.value_3d_png_export_worker_panicked
                    )))
                });
                let _ = sender.send(result);
                ctx.request_repaint();
            })
            .context(tr!(preview.start_3d_png_export_worker))?;
        self.completion = Some(receiver);
        Ok(())
    }

    /// Never blocks. Returns each completion exactly once, including failures.
    pub(super) fn poll(&mut self) -> Option<Completion> {
        let result = match self.completion.as_ref()?.try_recv() {
            Ok(result) => result.map_err(|error| format!("{error:#}")),
            Err(mpsc::TryRecvError::Empty) => return None,
            Err(mpsc::TryRecvError::Disconnected) => {
                Err(tr!(preview.png_export_worker_disconnected_without).into())
            }
        };
        self.completion = None;
        Some(result)
    }

    pub(super) fn busy(&self) -> bool {
        self.completion.is_some()
    }
}

// Bound the extra RGBA allocation, rather than risking process-wide OOM on a
// corrupt canvas header. This permits up to a 4096 x 4096 canvas.
const MAX_CANVAS_BYTES: usize = 64 * 1024 * 1024;

fn rgba_len([width, height]: [u32; 2]) -> Result<usize> {
    (width as u64)
        .checked_mul(height as u64)
        .and_then(|pixels| pixels.checked_mul(4))
        .and_then(|bytes| usize::try_from(bytes).ok())
        .filter(|&bytes| bytes <= isize::MAX as usize)
        .with_context(|| deferred!(preview.rgba_dimensions_overflow_address_space))
}

pub(super) fn compose(image: &DecodedImage, canvas: [u32; 2], origin: [i32; 2]) -> Result<Vec<u8>> {
    let source = [image.info.width, image.info.height];
    ensure!(
        image.rgba.len() == rgba_len(source)?,
        deferred!(preview.decoded_image_rgba_length_does_not)
    );
    ensure!(
        canvas[0] != 0 && canvas[1] != 0,
        deferred!(preview.png_canvas_dimensions_nonzero)
    );
    let len = rgba_len(canvas)?;
    ensure!(
        len <= MAX_CANVAS_BYTES,
        deferred!(preview.png_canvas_exceeds_64_mib)
    );
    let mut rgba = Vec::new();
    rgba.try_reserve_exact(len)
        .with_context(|| deferred!(preview.allocate_png_canvas))?;
    rgba.resize(len, 0);

    // i64 handles i32::MIN offsets and u32 dimensions without wrapping.
    let [ox, oy] = origin.map(i64::from);
    let x0 = ox.max(0);
    let y0 = oy.max(0);
    let x1 = (ox + i64::from(source[0])).min(i64::from(canvas[0]));
    let y1 = (oy + i64::from(source[1])).min(i64::from(canvas[1]));
    if x0 >= x1 || y0 >= y1 {
        return Ok(rgba);
    }
    let bytes = (x1 - x0) as usize * 4;
    for y in y0..y1 {
        let src = ((y - oy) as usize * source[0] as usize + (x0 - ox) as usize) * 4;
        let dst = (y as usize * canvas[0] as usize + x0 as usize) * 4;
        rgba[dst..dst + bytes].copy_from_slice(&image.rgba[src..src + bytes]);
    }
    Ok(rgba)
}

fn export_png(image: &DecodedImage, canvas: [u32; 2], origin: [i32; 2], path: &Path) -> Result<()> {
    let bytes = encode_png(image, canvas, origin)?;
    write_atomically(path, |writer| {
        writer
            .write_all(&bytes)
            .with_context(|| deferred!(preview.write_png))
    })
    .with_context(|| deferred!(preview.failed_export_png_path, path = path.display()))
}

pub(super) fn encode_png(
    image: &DecodedImage,
    canvas: [u32; 2],
    origin: [i32; 2],
) -> Result<Vec<u8>> {
    let rgba = compose(image, canvas, origin)?;
    let mut bytes = Vec::new();
    PngEncoder::new(&mut bytes)
        .write_image(&rgba, canvas[0], canvas[1], ExtendedColorType::Rgba8)
        .with_context(|| deferred!(preview.encode_png))?;
    Ok(bytes)
}

fn write_atomically(path: &Path, encode: impl FnOnce(&mut dyn Write) -> Result<()>) -> Result<()> {
    // A bare relative filename has an empty parent, not `.`.
    let parent = path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    let mut temporary = tempfile::Builder::new()
        .prefix(".asset-preview-")
        .suffix(".tmp")
        .tempfile_in(parent)
        .with_context(|| deferred!(preview.create_png_temporary_file))?;
    {
        let mut writer = BufWriter::new(temporary.as_file_mut());
        encode(&mut writer)?;
        writer
            .flush()
            .with_context(|| deferred!(preview.flush_png_temporary_file))?;
    }
    temporary
        .as_file()
        .sync_all()
        .with_context(|| deferred!(preview.sync_png_temporary_file))?;
    // Never remove/truncate the target first. On failure PersistError owns the
    // temporary file and drops it for cleanup, leaving the old target intact.
    temporary.persist(path).map_err(|error| {
        anyhow::anyhow!(deferred!(
            preview.failed_replace_png_destination_path_error,
            path = path.display(),
            error = error.error
        ))
    })?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use ra2_map_assets::assets::AssetInfo;
    use std::{
        fs,
        time::{Duration, Instant},
    };

    fn sample() -> Arc<DecodedImage> {
        Arc::new(DecodedImage {
            model_remap_gain: None,
            indices: vec![],
            info: AssetInfo {
                name: "synthetic.shp".into(),
                source: "test".into(),
                palette: "test".into(),
                palette_source: "test".into(),
                index: 0,
                count: 1,
                offset: [77, -88],
                width: 2,
                height: 2,
            },
            rgba: vec![255, 0, 0, 255, 0, 255, 0, 128, 0, 0, 255, 0, 1, 2, 3, 64],
        })
    }

    fn pixel(bytes: &[u8], width: usize, x: usize, y: usize) -> &[u8] {
        &bytes[(y * width + x) * 4..(y * width + x + 1) * 4]
    }

    #[test]
    fn canvas_is_transparent_and_preserves_straight_alpha_and_hidden_rgb() {
        let image = sample();
        let rgba = compose(&image, [4, 4], [1, 1]).unwrap();
        assert_eq!(rgba.len(), 4 * 4 * 4);
        for y in 0..4 {
            for x in 0..4 {
                let expected = if (1..3).contains(&x) && (1..3).contains(&y) {
                    pixel(&image.rgba, 2, x - 1, y - 1)
                } else {
                    &[0, 0, 0, 0]
                };
                assert_eq!(pixel(&rgba, 4, x, y), expected);
            }
        }
    }

    #[test]
    fn crops_all_edges_and_corners() {
        let image = sample();
        for oy in -3..=3 {
            for ox in -3..=3 {
                let rgba = compose(&image, [3, 3], [ox, oy]).unwrap();
                for y in 0..3 {
                    for x in 0..3 {
                        let sx = x as i32 - ox;
                        let sy = y as i32 - oy;
                        let expected = if (0..2).contains(&sx) && (0..2).contains(&sy) {
                            pixel(&image.rgba, 2, sx as usize, sy as usize)
                        } else {
                            &[0, 0, 0, 0]
                        };
                        assert_eq!(
                            pixel(&rgba, 3, x, y),
                            expected,
                            "origin {ox},{oy}, pixel {x},{y}"
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn explicit_origin_overrides_offset_without_mutating_metadata() {
        let image = sample();
        assert_eq!(compose(&image, [2, 2], [0, 0]).unwrap(), image.rgba);
        assert_eq!(image.info.offset, [77, -88]);
        assert!(
            compose(&image, [2, 2], image.info.offset)
                .unwrap()
                .iter()
                .all(|&b| b == 0)
        );
    }

    #[test]
    fn empty_source_exports_a_transparent_nonempty_canvas() {
        let mut image = (*sample()).clone();
        image.rgba.clear();
        for size in [[0, 0], [0, 2], [2, 0]] {
            [image.info.width, image.info.height] = size;
            assert_eq!(compose(&image, [2, 3], [0, 0]).unwrap(), vec![0; 24]);
        }
    }
    #[test]
    fn extreme_origins_are_clipped_without_overflow() {
        for origin in [
            [i32::MIN, i32::MIN],
            [i32::MAX, i32::MAX],
            [i32::MIN, 0],
            [0, i32::MAX],
        ] {
            assert_eq!(compose(&sample(), [2, 2], origin).unwrap(), vec![0; 16]);
        }
    }

    #[test]
    fn rejects_invalid_dimensions_lengths_and_excessive_canvas() {
        for canvas in [[0, 1], [1, 0], [u32::MAX, u32::MAX], [4097, 4096]] {
            assert!(compose(&sample(), canvas, [0, 0]).is_err());
        }
        let mut image = (*sample()).clone();
        image.rgba.pop();
        assert!(compose(&image, [2, 2], [0, 0]).is_err());
        image.rgba.push(0);
        image.rgba.push(0);
        assert!(compose(&image, [2, 2], [0, 0]).is_err());
        image.info.width = 0;
        assert!(compose(&image, [2, 2], [0, 0]).is_err());
    }

    #[test]
    fn png_round_trip_overwrites_and_keeps_full_canvas() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("preview.any-extension");
        fs::write(&path, b"old contents").unwrap();
        export_png(&sample(), [3, 4], [-1, 1], &path).unwrap();
        let decoded = image::load_from_memory(&fs::read(&path).unwrap())
            .unwrap()
            .into_rgba8();
        assert_eq!(decoded.dimensions(), (3, 4));
        assert_eq!(
            decoded.as_raw(),
            &compose(&sample(), [3, 4], [-1, 1]).unwrap()
        );
        assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 1);
    }

    #[test]
    fn partial_encoding_failure_preserves_existing_target_and_cleans_temporary() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("preview.png");
        fs::write(&path, b"precious original").unwrap();
        let result = write_atomically(&path, |writer| {
            writer.write_all(b"partial PNG")?;
            writer.flush()?;
            assert_eq!(fs::read(&path)?, b"precious original");
            anyhow::bail!("injected encoder failure");
        });
        assert!(
            result
                .unwrap_err()
                .to_string()
                .contains("injected encoder failure")
        );
        assert_eq!(fs::read(&path).unwrap(), b"precious original");
        assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 1);
    }

    #[test]
    fn failed_replacement_preserves_destination_and_cleans_temporary() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("preview.png");
        fs::create_dir(&path).unwrap();
        fs::write(path.join("keep"), b"original").unwrap();
        assert!(export_png(&sample(), [2, 2], [0, 0], &path).is_err());
        assert_eq!(fs::read(path.join("keep")).unwrap(), b"original");
        assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 1);
    }

    #[cfg(windows)]
    #[test]
    fn locked_windows_target_is_not_truncated_on_replacement_failure() {
        use std::os::windows::fs::OpenOptionsExt;
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("preview.png");
        fs::write(&path, b"original").unwrap();
        let lock = fs::OpenOptions::new()
            .read(true)
            .share_mode(0)
            .open(&path)
            .unwrap();
        assert!(export_png(&sample(), [2, 2], [0, 0], &path).is_err());
        drop(lock);
        assert_eq!(fs::read(&path).unwrap(), b"original");
        assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 1);
    }

    #[test]
    fn invalid_image_does_not_touch_existing_target() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("preview.png");
        fs::write(&path, b"original").unwrap();
        let mut image = (*sample()).clone();
        image.rgba.clear();
        assert!(export_png(&image, [2, 2], [0, 0], &path).is_err());
        assert_eq!(fs::read(&path).unwrap(), b"original");
        assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 1);
    }

    #[test]
    fn invalid_destination_does_not_make_exporter_busy() {
        let mut exporter = Exporter::default();
        assert!(
            exporter
                .start(
                    &egui::Context::default(),
                    sample(),
                    [2, 2],
                    [0, 0],
                    PathBuf::new()
                )
                .is_err()
        );
        assert!(!exporter.busy());
        assert!(exporter.poll().is_none());
    }

    #[test]
    fn queued_completion_stays_busy_until_consumed() {
        let (sender, receiver) = mpsc::channel();
        let mut exporter = Exporter {
            completion: Some(receiver),
        };
        assert!(exporter.poll().is_none());
        assert!(exporter.busy());
        let path = PathBuf::from("preview.png");
        sender.send(Ok(path.clone())).unwrap();
        assert!(exporter.busy());
        assert_eq!(exporter.poll().unwrap().unwrap(), path);
        assert!(!exporter.busy());
        assert!(exporter.poll().is_none());
    }
    fn wait(exporter: &mut Exporter) -> Completion {
        let deadline = Instant::now() + Duration::from_secs(10);
        loop {
            if let Some(result) = exporter.poll() {
                return result;
            }
            assert!(Instant::now() < deadline, "export worker timed out");
            std::thread::sleep(Duration::from_millis(2));
        }
    }

    #[test]
    fn background_single_flight_success_failure_and_retry() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("preview.png");
        let ctx = egui::Context::default();
        let mut exporter = Exporter::default();
        assert!(!exporter.busy());
        assert!(exporter.poll().is_none());
        exporter
            .start(&ctx, sample(), [2, 2], [0, 0], path.clone())
            .unwrap();
        assert!(exporter.busy());
        assert!(
            exporter
                .start(&ctx, sample(), [2, 2], [0, 0], path.clone())
                .is_err()
        );
        assert_eq!(wait(&mut exporter).unwrap(), path);
        assert!(!exporter.busy());
        assert!(exporter.poll().is_none());
        exporter
            .start(&ctx, sample(), [0, 0], [0, 0], path.clone())
            .unwrap();
        assert!(wait(&mut exporter).is_err());
        assert!(!exporter.busy());
        exporter
            .start(&ctx, sample(), [2, 2], [0, 0], path.clone())
            .unwrap();
        assert_eq!(wait(&mut exporter).unwrap(), path);
    }

    #[test]
    fn disconnected_worker_reports_once_and_clears_busy() {
        let (sender, receiver) = mpsc::channel();
        drop(sender);
        let mut exporter = Exporter {
            completion: Some(receiver),
        };
        assert!(exporter.poll().unwrap().is_err());
        assert!(!exporter.busy());
        assert!(exporter.poll().is_none());
    }

    #[test]
    fn background_failure_uses_poll_language_for_the_entire_error_chain() {
        use crate::i18n::{Language, enter};

        let _chinese = enter(Language::Chinese);
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("missing/地图-%{path}.png");
        let mut exporter = Exporter::default();
        exporter
            .start(
                &egui::Context::default(),
                sample(),
                [2, 2],
                [0, 0],
                path.clone(),
            )
            .unwrap();
        let _english = enter(Language::English);
        let error = wait(&mut exporter).unwrap_err();
        let destination = tr!(preview.failed_export_png_path, path = path.display());
        let reason = tr!(preview.create_png_temporary_file);
        assert!(
            error.starts_with(&format!("{destination}: {reason}: ")),
            "{error}"
        );
        assert!(error.contains("地图-%{path}.png"));
        assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 0);
    }
}
