//! Save and crash-recovery lifecycle for an editor document.
//!
//! The editor owns the document and worker. This coordinator owns the timing,
//! de-duplication, and identity checks that make asynchronous receipts safe.
use crate::document::MapDocument;
use std::time::{Duration, Instant};

const RECOVERY_DEBOUNCE: Duration = Duration::from_secs(3);

pub(super) struct Lifecycle {
    recovering: bool,
    last_edit: Instant,
    last_recovery: Option<(u64, u64)>,
}

impl Default for Lifecycle {
    fn default() -> Self {
        Self {
            recovering: false,
            last_edit: Instant::now(),
            last_recovery: None,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum RecoveryDisposition {
    Keep,
    Discard,
}

impl Lifecycle {
    pub(super) fn attached(&mut self) {
        self.last_recovery = None;
    }

    pub(super) fn restored(&mut self) {
        self.last_recovery = None;
        self.edited();
    }

    pub(super) fn edited(&mut self) {
        self.last_edit = Instant::now();
    }

    #[cfg(test)]
    pub(super) fn set_last_edit(&mut self, time: Instant) {
        self.last_edit = time;
    }

    pub(super) fn saved(
        &mut self,
        document: Option<&mut MapDocument>,
        receipt_document: u64,
        receipt_state: u64,
    ) -> bool {
        let Some(document) = document else {
            return false;
        };
        if document.id != receipt_document {
            return false;
        }
        document.saved_state = Some(receipt_state);
        self.last_recovery = None;
        true
    }

    pub(super) fn recovery_due(
        &self,
        document: u64,
        state: u64,
        dirty: bool,
        stroking: bool,
        io_disconnected: bool,
        now: Instant,
    ) -> bool {
        dirty
            && !stroking
            && !io_disconnected
            && !self.recovering
            && now.saturating_duration_since(self.last_edit) > RECOVERY_DEBOUNCE
            && self.last_recovery != Some((document, state))
    }

    pub(super) fn begin_recovery(&mut self) {
        self.recovering = true;
    }

    pub(super) fn recovered(
        &mut self,
        receipt_document: u64,
        current: Option<(u64, bool)>,
        receipt_state: u64,
    ) -> RecoveryDisposition {
        self.recovering = false;
        if current.is_some_and(|(document, dirty)| document == receipt_document && dirty) {
            self.last_recovery = Some((receipt_document, receipt_state));
            RecoveryDisposition::Keep
        } else {
            RecoveryDisposition::Discard
        }
    }

    pub(super) fn recovery_failed(&mut self) {
        self.recovering = false;
        self.edited();
    }

    pub(super) fn became_clean(&mut self) -> bool {
        self.last_recovery.take().is_some()
    }

    pub(super) fn worker_disconnected(&mut self) {
        self.recovering = false;
    }

    pub(super) fn recovering(&self) -> bool {
        self.recovering
    }

    #[cfg(any(test, feature = "test-support"))]
    pub(super) fn recovered_current(&self, document: &MapDocument) -> bool {
        self.last_recovery == Some((document.id, document.state_id))
    }

    #[cfg(test)]
    pub(super) fn has_recovery(&self) -> bool {
        self.last_recovery.is_some()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ra2_map_document::test_support::document;

    #[test]
    fn recovery_waits_for_quiet_dirty_state_and_is_deduplicated() {
        let mut lifecycle = Lifecycle::default();
        let edited = Instant::now() - Duration::from_secs(4);
        lifecycle.set_last_edit(edited);

        assert!(!lifecycle.recovery_due(3, 8, false, false, false, Instant::now()));
        assert!(!lifecycle.recovery_due(3, 8, true, true, false, Instant::now()));
        assert!(!lifecycle.recovery_due(3, 8, true, false, true, Instant::now()));
        assert!(lifecycle.recovery_due(3, 8, true, false, false, Instant::now()));

        lifecycle.begin_recovery();
        assert!(!lifecycle.recovery_due(3, 8, true, false, false, Instant::now()));
        assert_eq!(
            lifecycle.recovered(3, Some((3, true)), 8),
            RecoveryDisposition::Keep
        );
        assert!(!lifecycle.recovery_due(3, 8, true, false, false, Instant::now()));
        assert!(lifecycle.recovery_due(3, 9, true, false, false, Instant::now()));
    }

    #[test]
    fn stale_or_clean_recovery_receipts_are_discarded_and_cleaning_resets_dedupe() {
        let mut lifecycle = Lifecycle::default();
        assert_eq!(
            lifecycle.recovered(3, Some((4, true)), 8),
            RecoveryDisposition::Discard
        );
        assert_eq!(
            lifecycle.recovered(3, Some((3, false)), 8),
            RecoveryDisposition::Discard
        );

        lifecycle.set_last_edit(Instant::now() - Duration::from_secs(4));
        assert_eq!(
            lifecycle.recovered(3, Some((3, true)), 8),
            RecoveryDisposition::Keep
        );
        assert!(lifecycle.became_clean());
        assert!(!lifecycle.became_clean());
        assert!(lifecycle.recovery_due(3, 8, true, false, false, Instant::now()));
    }

    #[test]
    fn delayed_save_receipt_only_marks_the_matching_document_saved() {
        let mut lifecycle = Lifecycle::default();
        let mut document = document();
        let initial_saved_state = document.saved_state;

        assert!(!lifecycle.saved(Some(&mut document), u64::MAX, 7));
        assert_eq!(document.saved_state, initial_saved_state);
        let document_id = document.id;
        assert!(lifecycle.saved(Some(&mut document), document_id, 7));
        assert_eq!(document.saved_state, Some(7));
        assert!(!lifecycle.saved(None, document_id, 8));
    }

    #[test]
    fn failure_and_disconnect_release_recovery_busy_state() {
        let mut lifecycle = Lifecycle::default();
        lifecycle.begin_recovery();
        lifecycle.recovery_failed();
        assert!(!lifecycle.recovering());

        lifecycle.begin_recovery();
        lifecycle.worker_disconnected();
        assert!(!lifecycle.recovering());
    }
}
