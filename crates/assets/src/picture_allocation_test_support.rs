//! Opt-in, current-thread allocation measurements for Picture regression tests.
//!
//! Include this module exactly once in a test binary. It declares that binary's
//! global allocator, but forwards every allocation to `System` unchanged. Other
//! threads and code outside `measure` are not counted. Do not include it alongside
//! another `#[global_allocator]`.
//!
//! The counters describe allocator *requests*, not heap usable sizes, committed
//! pages, RSS, native allocations, or a proof that the codec budget is sufficient.
//! A realloc request contributes old-live + new-size to the peak even if `System`
//! grows in place or rejects the request. Only successful operations change live.
//!
//! There is no pointer registry. Keep allocations whose ownership is measured on
//! this thread, and create them inside the measured closure. In particular, build
//! fixture bytes outside the closure, borrow them inside it, and return the new
//! decoder/frame to measure its retained storage. Dropping or reallocating an
//! allocation born outside the scope contributes a signed delta, not an ownership
//! measurement. `unbalanced_deallocation` detects negative running live, but cannot
//! detect every such scope mismatch or cross-thread ownership transfer.
//!
//! No logging, formatting, heap allocation, or panicking arithmetic is performed
//! in allocator callbacks. All TLS access uses `try_with`; unavailable TLS simply
//! disables accounting. Measurements must not be nested. The previous switch and
//! counters are restored on both normal return and panic unwinding (not abort).

#![cfg(test)]

use std::alloc::{GlobalAlloc, Layout, System};
use std::cell::Cell;

/// Request-based statistics relative to the start of one `measure` call.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct Stats {
    /// Highest nonnegative live delta plus an incoming allocation's requested
    /// size, before releasing any old realloc block. Failed requests count too.
    pub peak_bytes: usize,
    /// Successful allocation sizes minus deallocation sizes, including the
    /// new-size - old-size delta of successful reallocations. This is signed so
    /// freeing storage born before the scope cannot silently wrap or saturate.
    pub live_bytes: isize,
    /// Number of alloc, alloc_zeroed and realloc requests, including failures.
    /// Deallocation requests are not included.
    pub allocations: usize,
    /// At some point more bytes were released than allocated in this scope.
    /// Such a measurement is not a self-contained retained-storage estimate.
    pub unbalanced_deallocation: bool,
    /// A counter could not be represented; never use such statistics as a bound.
    pub overflowed: bool,
}

impl Stats {
    fn request(&mut self, size: usize) {
        match self.allocations.checked_add(1) {
            Some(count) => self.allocations = count,
            None => {
                self.allocations = usize::MAX;
                self.overflowed = true;
            }
        }
        // A single valid GlobalAlloc size fits isize, but old + new may not.
        // Widen only the temporary peak calculation; live remains an isize delta.
        let candidate = self.live_bytes as i128 + size as i128;
        if candidate > 0 {
            let candidate = match usize::try_from(candidate) {
                Ok(candidate) => candidate,
                Err(_) => {
                    self.overflowed = true;
                    usize::MAX
                }
            };
            self.peak_bytes = self.peak_bytes.max(candidate);
        }
    }

    fn commit(&mut self, delta: isize) {
        match self.live_bytes.checked_add(delta) {
            Some(live) => self.live_bytes = live,
            None => {
                self.overflowed = true;
                self.live_bytes = self.live_bytes.saturating_add(delta);
            }
        }
        self.unbalanced_deallocation |= self.live_bytes < 0;
    }
}

#[derive(Clone, Copy)]
struct TrackingState {
    enabled: bool,
    stats: Stats,
}

impl TrackingState {
    const DISABLED: Self = Self {
        enabled: false,
        stats: Stats {
            peak_bytes: 0,
            live_bytes: 0,
            allocations: 0,
            unbalanced_deallocation: false,
            overflowed: false,
        },
    };
}

thread_local! {
    // Const initialization and a Copy, non-Drop payload avoid initialization
    // allocations and destructor work from inside allocator callbacks.
    static TRACKING: Cell<TrackingState> = const { Cell::new(TrackingState::DISABLED) };
}

fn with_active_tracking(update: impl FnOnce(&mut Stats)) {
    let _ = TRACKING.try_with(|tracking| {
        let mut state = tracking.get();
        if state.enabled {
            update(&mut state.stats);
            tracking.set(state);
        }
    });
}

struct MeasuredSystem;

#[global_allocator]
static TEST_ALLOCATOR: MeasuredSystem = MeasuredSystem;

// SAFETY: This allocator preserves every System pointer/layout contract and
// forwards allocation, zeroing, deallocation and reallocation unchanged. Its
// separate bookkeeping never reads or writes allocation contents, never allocates
// and cannot unwind. Null failures retain System's original semantics.
unsafe impl GlobalAlloc for MeasuredSystem {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        with_active_tracking(|stats| stats.request(layout.size()));
        // SAFETY: The caller supplies the valid, nonzero layout required by
        // GlobalAlloc::alloc; it is passed to System without modification.
        let pointer = unsafe { System.alloc(layout) };
        if !pointer.is_null() {
            with_active_tracking(|stats| stats.commit(layout.size() as isize));
        }
        pointer
    }

    unsafe fn alloc_zeroed(&self, layout: Layout) -> *mut u8 {
        with_active_tracking(|stats| stats.request(layout.size()));
        // SAFETY: The caller's valid, nonzero layout is forwarded unchanged;
        // System supplies the required zero initialization.
        let pointer = unsafe { System.alloc_zeroed(layout) };
        if !pointer.is_null() {
            with_active_tracking(|stats| stats.commit(layout.size() as isize));
        }
        pointer
    }

    unsafe fn dealloc(&self, pointer: *mut u8, layout: Layout) {
        // SAFETY: The caller supplies a live pointer from this allocator and
        // the allocation's original layout. Both are forwarded to System.
        unsafe { System.dealloc(pointer, layout) };
        with_active_tracking(|stats| stats.commit(-(layout.size() as isize)));
    }

    unsafe fn realloc(&self, pointer: *mut u8, layout: Layout, new_size: usize) -> *mut u8 {
        // The old block is still included in live at this point. Charge the
        // incoming request BEFORE System can release it or reuse it in place.
        with_active_tracking(|stats| stats.request(new_size));
        // SAFETY: The caller provides System's live pointer, its original layout
        // and a valid nonzero new size under GlobalAlloc::realloc's contract.
        let replacement = unsafe { System.realloc(pointer, layout, new_size) };
        if !replacement.is_null() {
            with_active_tracking(|stats| {
                stats.commit(new_size as isize - layout.size() as isize);
            });
        }
        replacement
    }
}

struct MeasurementGuard {
    previous: TrackingState,
}

impl Drop for MeasurementGuard {
    fn drop(&mut self) {
        let _ = TRACKING.try_with(|tracking| tracking.set(self.previous));
    }
}

/// Run `operation` once and return its result plus this thread's request counts.
///
/// The result is moved out, not dropped, before live bytes are sampled. Keep it
/// alive when comparing the result to a retained-memory plan. A closure that
/// drops everything it creates should end at zero live bytes.
///
/// Panics if called inside an active measurement or after this TLS is unavailable.
/// A panic in `operation` propagates after restoring the previous tracking state.
/// This helper itself makes no heap requests on the normal path.
pub(crate) fn measure<T>(operation: impl FnOnce() -> T) -> (T, Stats) {
    let previous = TRACKING
        .try_with(|tracking| {
            let previous = tracking.get();
            if previous.enabled {
                return None;
            }
            tracking.set(TrackingState {
                enabled: true,
                stats: TrackingState::DISABLED.stats,
            });
            Some(previous)
        })
        .expect("allocation measurement TLS is unavailable")
        .expect("allocation measurements must not be nested");
    let guard = MeasurementGuard { previous };
    let result = operation();
    let stats = TRACKING
        .try_with(|tracking| tracking.get().stats)
        .expect("allocation measurement TLS became unavailable");
    drop(guard);
    (result, stats)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::hint::black_box;

    #[test]
    fn empty_measurement_has_no_overhead() {
        let (result, stats) = measure(|| 17);
        assert_eq!(result, 17);
        assert_eq!(stats, Stats::default());
    }

    #[test]
    fn returned_storage_is_live_and_dropped_storage_is_not() {
        let (bytes, stats) = measure(|| black_box(vec![0u8; 73]));
        assert_eq!(stats.live_bytes, bytes.capacity() as isize);
        assert_eq!(stats.peak_bytes, bytes.capacity());
        assert!(!stats.unbalanced_deallocation && !stats.overflowed);
        drop(bytes);

        let ((), stats) = measure(|| drop(black_box(vec![0u8; 91])));
        assert_eq!(stats.live_bytes, 0);
        assert_eq!(stats.peak_bytes, 91);
    }

    #[test]
    fn realloc_peak_includes_old_and_new_requests() {
        let ((bytes, old_capacity), stats) = measure(|| {
            let mut bytes = black_box(vec![0u8; 17]);
            let old_capacity = bytes.capacity();
            bytes.reserve_exact(103);
            (black_box(bytes), old_capacity)
        });
        assert_eq!(stats.live_bytes, bytes.capacity() as isize);
        assert!(stats.peak_bytes >= old_capacity + bytes.capacity());
        assert!(!stats.unbalanced_deallocation && !stats.overflowed);
    }

    #[test]
    fn panic_restores_the_switch() {
        let panic = std::panic::catch_unwind(|| {
            measure(|| {
                let _bytes = black_box(vec![0u8; 47]);
                panic!("intentional measurement unwind");
            });
        });
        assert!(panic.is_err());
        let (_, stats) = measure(|| ());
        assert_eq!(stats, Stats::default());
    }

    #[test]
    fn freeing_preexisting_storage_is_reported_as_unbalanced() {
        let bytes = black_box(vec![0u8; 29]);
        let ((), stats) = measure(|| drop(bytes));
        assert_eq!(stats.live_bytes, -29);
        assert!(stats.unbalanced_deallocation);
    }
}
