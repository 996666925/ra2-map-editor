//! Isolation boundary for potentially unbounded native resource preparation.
//!
//! Only launch the trusted editor worker (or the regression fixture). The child
//! waits for its first request before doing any resource work. The parent also
//! creates it suspended and assigns its Windows Job before resuming user code. There is deliberately no
//! unisolated fallback. This is memory/time/process isolation, NOT a sandbox or
//! a bound on bytes read/mapped from disk. Do not invoke this blocking API on the
//! UI thread; the latest-only preview worker owns it and drops stale sessions.
use anyhow::{Result, ensure};
use ra2_map_i18n::tr;
#[cfg(not(windows))]
use std::path::Path;
use std::time::Duration;

/// Trusted worker profiles; callers cannot supply arbitrary worker arguments.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum PreviewWorkerKind {
    BuildingActivity,
    Picture,
}
impl PreviewWorkerKind {
    pub const fn cli_flag(self) -> &'static str {
        match self {
            Self::BuildingActivity => ra2_map_assets::building_activity_worker::CLI_FLAG,
            Self::Picture => "--__picture-worker",
        }
    }
    pub const fn request_limit(self) -> usize {
        match self {
            Self::BuildingActivity => ra2_map_assets::building_activity_worker::MAX_REQUEST_BYTES,
            Self::Picture => (64 << 20) + (64 << 10),
        }
    }
    pub const fn response_limit(self) -> usize {
        match self {
            Self::BuildingActivity => ra2_map_assets::building_activity_worker::MAX_RESPONSE_BYTES,
            Self::Picture => (64 << 20) + (64 << 10),
        }
    }
    #[cfg(any(windows, test))]
    fn validate_response_limit(self, limit: usize) -> Result<()> {
        ensure!(
            limit > 0 && limit <= self.response_limit(),
            tr!(files.invalid_preview_response_limit)
        );
        Ok(())
    }
}

/// Per-worker committed-memory and per-request wall-clock limits.
#[derive(Clone, Copy, Debug)]
pub struct PreviewProcessLimits {
    pub memory_bytes: usize,
    pub request_timeout: Duration,
}
impl Default for PreviewProcessLimits {
    fn default() -> Self {
        Self {
            memory_bytes: 512 * 1024 * 1024,
            request_timeout: Duration::from_secs(30),
        }
    }
}
impl PreviewProcessLimits {
    fn validate(self) -> Result<Self> {
        ensure!(
            (64 * 1024 * 1024..=2 * 1024 * 1024 * 1024).contains(&self.memory_bytes),
            tr!(files.preview_process_memory_limit_between_64)
        );
        ensure!(
            !self.request_timeout.is_zero() && self.request_timeout <= Duration::from_secs(120),
            tr!(files.preview_process_timeout_positive_most_120)
        );
        Ok(self)
    }
}

#[cfg(windows)]
mod windows;
#[cfg(windows)]
pub use windows::PreviewProcess;

#[cfg(not(windows))]
pub struct PreviewProcess;
#[cfg(not(windows))]
impl PreviewProcess {
    pub fn start(editor: &Path, limits: PreviewProcessLimits) -> Result<Self> {
        Self::start_for_worker(editor, PreviewWorkerKind::BuildingActivity, limits)
    }
    pub fn start_for_worker(
        _editor: &Path,
        kind: PreviewWorkerKind,
        limits: PreviewProcessLimits,
    ) -> Result<Self> {
        limits.validate()?;
        match kind {
            PreviewWorkerKind::BuildingActivity => {
                anyhow::bail!(tr!(files.isolated_building_activity_preview_not))
            }
            PreviewWorkerKind::Picture => {
                anyhow::bail!(tr!(files.isolated_picture_preview_not_available))
            }
        }
    }
    pub fn exchange(
        &mut self,
        _payload: Vec<u8>,
        _cancelled: &dyn Fn() -> bool,
    ) -> Result<Vec<u8>> {
        anyhow::bail!(tr!(files.isolated_building_activity_preview_not))
    }
    pub fn exchange_limited(
        &mut self,
        _payload: Vec<u8>,
        _response_limit: usize,
        _cancelled: &dyn Fn() -> bool,
    ) -> Result<Vec<u8>> {
        anyhow::bail!(tr!(files.isolated_preview_not_available_platform))
    }
    pub fn process_id(&self) -> Option<u32> {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn worker_profiles_have_fixed_flags_and_caps() {
        use ra2_map_assets::building_activity_worker;

        let building = PreviewWorkerKind::BuildingActivity;
        assert_eq!(building.cli_flag(), "--__building-activity-worker");
        assert_eq!(building.cli_flag(), building_activity_worker::CLI_FLAG);
        assert_eq!(
            building.request_limit(),
            building_activity_worker::MAX_REQUEST_BYTES
        );
        assert_eq!(
            building.response_limit(),
            building_activity_worker::MAX_RESPONSE_BYTES
        );

        let picture = PreviewWorkerKind::Picture;
        assert_eq!(picture.cli_flag(), "--__picture-worker");
        assert_eq!(picture.request_limit(), (64 << 20) + (64 << 10));
        assert_eq!(picture.response_limit(), (64 << 20) + (64 << 10));
    }

    #[test]
    fn response_limits_must_be_positive_and_within_the_worker_cap() {
        for kind in [
            PreviewWorkerKind::BuildingActivity,
            PreviewWorkerKind::Picture,
        ] {
            let cap = kind.response_limit();
            assert!(kind.validate_response_limit(1).is_ok());
            assert!(kind.validate_response_limit(cap).is_ok());
            for invalid in [0, cap + 1, usize::MAX] {
                assert!(kind.validate_response_limit(invalid).is_err());
            }
        }
    }

    #[test]
    fn process_limits_reject_zero_and_unbounded_configuration() {
        let default = PreviewProcessLimits::default();
        assert!(default.validate().is_ok());
        for memory_bytes in [0, 63 * 1024 * 1024, 2 * 1024 * 1024 * 1024 + 1] {
            assert!(
                PreviewProcessLimits {
                    memory_bytes,
                    ..default
                }
                .validate()
                .is_err()
            );
        }
        for request_timeout in [Duration::ZERO, Duration::from_secs(121)] {
            assert!(
                PreviewProcessLimits {
                    request_timeout,
                    ..default
                }
                .validate()
                .is_err()
            );
        }
    }
}
