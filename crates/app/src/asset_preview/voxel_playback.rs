//! Shared raw HVA timeline; the visible browser owns the only clock.
use super::scene_controls::PlaybackOperation as Op;
use super::*;

impl Browser {
    // GUI already owns the displayed raw viewport, even when a diagnostic is
    // shown or the view was loaded without a file-picker selection.
    pub(super) fn publish_voxel_playback(&mut self, op: &Op) -> Result<()> {
        let view = self
            .view3d
            .as_ref()
            .context(tr!(model.no_loaded_vxl_preview))?;
        ensure!(
            view.scene.model.is_none() && view.active_game().is_none(),
            tr!(model.hva_timeline_requires_raw_voxel_geometry)
        );
        let count = view.scene.frame_count;
        let current = view.frame;
        // Validate everything before changing preferences, playback or frame.
        match op {
            Op::Configure { fps } => ensure!(
                fps.is_finite() && (1. ..=30.).contains(fps),
                tr!(model.hva_fps_finite_1_30)
            ),
            Op::Seek { frame } => {
                ensure!(
                    (*frame as usize) < count,
                    tr!(preview.frame_exceeds_actual_hva_frame_count)
                )
            }
            Op::Play => ensure!(
                self.preview_visible && count > 1,
                tr!(model.hva_playback_requires_visible_resources_page)
            ),
            _ => {}
        }
        match op {
            Op::Configure { fps } => self.preferences.fps = *fps,
            Op::Play => {
                if !self.playing {
                    self.playing = true;
                    self.presented_at = Instant::now();
                }
            }
            Op::Pause => self.playing = false,
            Op::Previous | Op::Next | Op::Seek { .. } => {
                let frame = match op {
                    Op::Previous => current.saturating_sub(1),
                    Op::Next => (current + 1).min(count.saturating_sub(1)),
                    Op::Seek { frame } => *frame as usize,
                    _ => unreachable!(),
                };
                self.playing = false;
                self.frame(frame);
            }
        }
        Ok(())
    }
}
