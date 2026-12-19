//! Shared raw GLB timeline commands; sampling and time advancement stay native.
use super::scene_controls::ModelOperation as Op;
use super::*;

impl view3d::View3d {
    pub(super) fn publish_model_animation(
        &mut self,
        op: &Op,
        playing: &mut bool,
        presented: &mut Instant,
    ) -> Result<()> {
        ensure!(
            self.active_game().is_none(),
            tr!(model.raw_glb_animation_does_not_control)
        );
        let model = self
            .scene
            .model
            .as_ref()
            .context(tr!(model.no_loaded_raw_glb_model))?;
        let clip = self.model_clip.and_then(|i| model.clips.get(i));
        match op {
            Op::SelectClip { clip: selected } => ensure!(
                selected.is_none_or(|i| (i as usize) < model.clips.len()),
                tr!(model.clip_index_exceeds_actual_glb_clips)
            ),
            Op::Speed { speed } => ensure!(
                speed.is_finite() && (0.1..=4.).contains(speed),
                tr!(model.glb_speed_finite_0_1_4)
            ),
            Op::Pause => {}
            _ => {
                let clip = clip.context(tr!(model.select_glb_clip_before_controlling_timeline))?;
                match op {
                    Op::SeekSeconds { seconds } => ensure!(
                        seconds.is_finite()
                            && (clip.time_range[0]..=clip.time_range[1]).contains(seconds),
                        tr!(model.seconds_exceed_actual_clip_time_range)
                    ),
                    Op::SeekFrame { frame } => ensure!(
                        (*frame as usize) < clip.frame_times.len(),
                        tr!(model.frame_exceeds_actual_glb_key_frames)
                    ),
                    Op::Play => ensure!(
                        clip.time_range[1] > clip.time_range[0] && !clip.frame_times.is_empty(),
                        tr!(model.selected_glb_clip_no_playable_time)
                    ),
                    _ => {}
                }
            }
        }
        let before = (
            self.model_clip,
            self.model_seconds,
            self.model_speed,
            self.frame,
            *playing,
            self.auto_fit,
        );
        match op {
            Op::SelectClip { clip } => {
                let selected = clip.map(|i| i as usize);
                if selected != self.model_clip {
                    self.model_clip = selected;
                    self.frame = 0;
                    self.model_seconds = selected
                        .and_then(|i| model.clips.get(i))
                        .map_or(0., |c| c.time_range[0]);
                    *playing = false;
                    self.auto_fit = true;
                }
            }
            Op::Speed { speed } => self.model_speed = *speed,
            Op::Play => {
                *playing = true;
                if self.model_animation_bounds().is_none() {
                    self.auto_fit = false;
                }
            }
            Op::Pause => *playing = false,
            Op::SeekSeconds { seconds } => {
                self.model_seconds = *seconds;
                self.frame = clip
                    .unwrap()
                    .frame_times
                    .partition_point(|t| *t <= *seconds)
                    .saturating_sub(1);
                *playing = false;
            }
            Op::SeekFrame { frame } => {
                self.model_seek_frame(*frame as usize);
                *playing = false;
            }
        }
        if before
            != (
                self.model_clip,
                self.model_seconds,
                self.model_speed,
                self.frame,
                *playing,
                self.auto_fit,
            )
        {
            *presented = Instant::now();
        }
        Ok(())
    }
}
