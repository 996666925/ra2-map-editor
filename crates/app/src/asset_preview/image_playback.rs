//! Raw image playback preferences and lifecycle shared by the GUI.
use super::*;

impl Browser {
    pub(super) fn publish_image_timing(&mut self, fps: f32, native_timing: bool) -> Result<()> {
        ensure!(
            fps.is_finite() && (1. ..=30.).contains(&fps),
            tr!(preview.image_fps_finite_1_30)
        );
        self.preferences.fps = fps;
        self.preferences.native_timing = native_timing;
        Ok(())
    }
    pub(super) fn publish_image_playing(&mut self, playing: bool) {
        if self.playing != playing {
            self.playing = playing;
            self.presented_at = Instant::now();
        }
    }
}
