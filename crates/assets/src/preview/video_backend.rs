//! Mounted, bounded movie admission. Register this as a child of `backend` and
//! reexport `VideoResource` through preview. The worker owns the returned session.
use super::*;
use crate::preview::video::{VideoAudioMode, VideoFormat, VideoInfo, VideoLimits, VideoSession};
use ra2_map_i18n::{LocalizedString, deferred, tr};
use std::cell::Cell;
use vera20k_core::assets::webm_file::replacement_name;

/// An opened movie and the provenance of the bytes actually selected.
///
/// `info.reserved_working_bytes` describes the session, including its input Arc.
/// The backend separately charges its VFS snapshot to the shared cache and
/// subtracts that snapshot from the default video working budget before opening.
/// Owners must release the previous resource before opening another, or budget
/// overlapping sessions themselves. Returned batches also belong to the caller.
pub struct VideoResource {
    /// Validated, trimmed request, including `.bik` when a replacement is used.
    pub name: String,
    /// Actual virtual filename, whose mounted winner supplies `source`.
    pub resolved_name: String,
    pub source: String,
    pub info: VideoInfo,
    /// Frame zero was CPU-probed. Rewind is pending, so the first worker step
    /// flushes codec/audio state and publishes a fresh generation from zero.
    pub session: VideoSession,
    /// A rejected WebM replacement's diagnostic when the BIK succeeds.
    pub fallback_note: Option<LocalizedString>,
}

// Each step already bounds packets and PCM work. Cap total probe work as well,
// including a one-picture WebM whose first slot drains the entire audio tail.
// With default limits this permits at most 128 decoder calls and 64 MiB PCM work.
const FIRST_FRAME_PROBE_STEPS: usize = 8;

impl Backend {
    pub fn open_video(
        &mut self,
        name: &str,
        cancelled: &dyn Fn() -> bool,
    ) -> Result<VideoResource> {
        // Latch a transient cancellation observed anywhere inside core admission
        // or probing. An error from that attempt must never become BIK fallback.
        let cancellation_seen = Cell::new(false);
        let is_cancelled = || {
            let stopped = cancellation_seen.get() || cancelled();
            cancellation_seen.set(stopped);
            stopped
        };
        check(&is_cancelled)?;
        let name = name.trim();
        validate_name(name)?;
        let extension = name
            .rsplit_once('.')
            .context(tr!(media.video_extension_required))?
            .1;
        let format = match extension.to_ascii_lowercase().as_str() {
            "bik" => VideoFormat::Bink,
            "webm" => VideoFormat::Webm,
            _ => anyhow::bail!(tr!(
                media.unsupported_video_extension_extension,
                extension = extension
            )),
        };
        self.pictures.clear();
        self.picture_key.clear();

        let mut fallback_note = None;
        // Match the pinned movie_media native replacement policy. Explicit WebM
        // requests have no BIK fallback. WASM core disables automatic replacement.
        if format == VideoFormat::Bink && cfg!(not(target_arch = "wasm32")) {
            let replacement = replacement_name(name);
            validate_name(&replacement)?;
            match self.open_video_candidate(name, &replacement, VideoFormat::Webm, &is_cancelled) {
                Ok(Some(resource)) => return Ok(resource),
                Ok(None) => {}
                Err(error) => {
                    check(&is_cancelled)?;
                    // Format the full error chain while its deferred context
                    // is still available, without retaining the failed decoder.
                    fallback_note = Some(LocalizedString::new(|| {
                        tr!(
                            media.cannot_preview_web_m_replacement_replacement,
                            replacement = replacement,
                            name = name,
                            error = format!("{error:#}")
                        )
                    }));
                }
            }
        }
        check(&is_cancelled)?;
        let result = self
            .open_video_candidate(name, name, format, &is_cancelled)
            .and_then(|resource| {
                resource.with_context(|| tr!(media.missing_video_resource_name, name = name))
            });
        let mut resource = match result {
            Ok(resource) => resource,
            Err(error) => {
                check(&is_cancelled)?;
                return match fallback_note {
                    Some(note) => Err(error.context(note)),
                    None => Err(error),
                };
            }
        };
        resource.fallback_note = fallback_note;
        Ok(resource)
    }

    fn open_video_candidate(
        &mut self,
        requested: &str,
        resolved: &str,
        format: VideoFormat,
        cancelled: &dyn Fn() -> bool,
    ) -> Result<Option<VideoResource>> {
        check(cancelled)?;
        let key = resolved.to_ascii_lowercase();
        if self.retained.len() != 1 || !self.retained.contains_key(&key) {
            // Remount releases the previous manager and its immutable snapshots
            // before the next payload is read. Failed replacement sessions and
            // their Arc inputs have already dropped before the BIK attempt.
            self.manager = open_manager(&self.source, &self._view, &self.root)?;
            self.retained.clear();
        }
        check(cancelled)?;
        let limits = VideoLimits::default();
        let maximum = video_read_limit(limits, self.limits.max_cached_bytes);
        ensure!(
            maximum > 0,
            deferred!(media.video_input_shared_cache_budget_zero)
        );
        let Some(asset) = self
            .manager
            .resolve_ref_bounded(resolved, maximum)
            .with_context(|| deferred!(media.bounded_video_read_resolved, resolved = resolved))?
        else {
            return Ok(None);
        };
        self.retained.insert(key, asset.bytes.len());
        check(cancelled)?;
        let source = asset.source_archive.to_owned();
        let session_limits = video_session_limits(limits, asset.bytes.len())?;
        // Never use get/resolve_ref here. The mounted winner's size is admitted
        // before this copy and before any container/codec allocation.
        let bytes = Arc::<[u8]>::from(asset.bytes);
        check(cancelled)?;
        let mut session = VideoSession::open(bytes, format, session_limits, cancelled)
            .with_context(|| {
                deferred!(
                    media.open_video_resolved_source,
                    source = source,
                    resolved = resolved
                )
            })?;
        probe_first_frame(&mut session, cancelled).with_context(|| {
            deferred!(
                media.first_picture_resolved_source,
                source = source,
                resolved = resolved
            )
        })?;
        check(cancelled)?;
        session.rewind();
        let info = session.info().clone();
        Ok(Some(VideoResource {
            name: requested.into(),
            resolved_name: resolved.into(),
            source,
            info,
            session,
            fallback_note: None,
        }))
    }
}

fn video_read_limit(limits: VideoLimits, shared_cache: usize) -> usize {
    // Loose reads temporarily own a growable Vec and the immutable snapshot.
    // Allow up to two input lengths for Vec capacity plus the snapshot. Later
    // the snapshot and session Arc coexist. Mapped MIX uses the same bound.
    limits
        .max_input_bytes
        .min(shared_cache)
        .min(limits.max_working_bytes / 3)
}

fn video_session_limits(mut limits: VideoLimits, retained: usize) -> Result<VideoLimits> {
    limits.max_working_bytes = limits
        .max_working_bytes
        .checked_sub(retained)
        .with_context(|| deferred!(media.video_retained_snapshot_exceeds_working))?;
    Ok(limits)
}

fn probe_first_frame(session: &mut VideoSession, cancelled: &dyn Fn() -> bool) -> Result<()> {
    for _ in 0..FIRST_FRAME_PROBE_STEPS {
        check(cancelled)?;
        let step = session.step(0, VideoAudioMode::Discard, cancelled)?;
        if step.reached_target {
            ensure!(
                step.frame.is_some(),
                deferred!(media.video_first_picture_probe_produced_no)
            );
            return Ok(());
        }
        ensure!(
            step.packets_decoded > 0,
            deferred!(media.video_first_picture_probe_made_no)
        );
    }
    anyhow::bail!(deferred!(
        media.video_first_picture_probe_exceeds_preview,
        steps = FIRST_FRAME_PROBE_STEPS
    ))
}

#[cfg(test)]
#[path = "video_backend_tests.rs"]
mod tests;
