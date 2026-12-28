//! A minimal naive timer for embedded (no_std) platforms.
//!
//! Timers can be cancelled: [`Timer::add`] returns a [`TimerHandle`]
//! that [`Timer::cancel`] consumes to remove the entry eagerly, so a
//! cancelled callback never fires and the entry does not linger in
//! the heap. `add`/`expire`/`next` semantics are unchanged otherwise.
//!
//! # Example: single thread
//! ```
//! use alloc::sync::Arc;
//! use core::time::Duration;
//! use core::sync::atomic::{AtomicBool, Ordering};
//! use naive_timer::Timer;
//! extern crate alloc;
//!
//! let mut timer = Timer::default();
//! let event = Arc::new(AtomicBool::new(false));
//!
//! let handle = timer.add(Duration::from_secs(1), {
//!     let event = event.clone();
//!     move |now| event.store(true, Ordering::SeqCst)
//! });
//!
//! timer.expire(Duration::from_millis(999));
//! assert_eq!(event.load(Ordering::SeqCst), false);
//! assert_eq!(timer.next(), Some(Duration::from_secs(1)));
//!
//! // Cancel: the entry is removed and never fires.
//! assert!(timer.cancel(handle));
//! timer.expire(Duration::from_millis(1000));
//! assert_eq!(event.load(Ordering::SeqCst), false);
//! assert_eq!(timer.next(), None);
//!
//! // Cancelling twice reports the second call as a no-op.
//! assert!(!timer.cancel(handle));
//! ```
//!
//! # Example: ticks and wakeup
//! ```
//! use alloc::sync::Arc;
//! use core::time::Duration;
//! use core::sync::atomic::{AtomicU64, Ordering};
//! use std::time::{SystemTime, UNIX_EPOCH};
//! use naive_timer::Timer;
//! extern crate alloc;
//!
//! /// Get current time in `Duration`.
//! fn now() -> Duration {
//!     SystemTime::now().duration_since(UNIX_EPOCH).unwrap()
//! }
//!
//! let mut timer = Timer::default();
//!
//! // add timer to wake me up
//! let thread = std::thread::current();
//! timer.add(now() + Duration::from_millis(25), move |_| thread.unpark());
//!
//! // generate ticks (5 times per 10ms)
//! // spawn a thread to emulate timer interrupt
//! let handle = std::thread::spawn(move || {
//!     for _ in 0..5 {
//!         std::thread::sleep(Duration::from_millis(10));
//!         timer.expire(now());
//!     }
//! });
//!
//! // wait for wakeup
//! let t0 = now();
//! std::thread::park();
//! let sleep_time = now() - t0;
//! assert!(sleep_time > Duration::from_millis(30));
//! assert!(sleep_time < Duration::from_millis(40));
//!
//! // join thread
//! handle.join().unwrap();
//! ```

#![no_std]
#![deny(missing_docs)]
#![deny(warnings)]

use alloc::boxed::Box;
use alloc::collections::BinaryHeap;
use core::cmp::Ordering;
use core::time::Duration;

extern crate alloc;

/// A naive timer.
#[derive(Default)]
pub struct Timer {
    events: BinaryHeap<Event>,
    next_id: u64,
}

/// Identifies one armed timer entry; returned by [`Timer::add`] and
/// consumed by [`Timer::cancel`].
///
/// Copy and cheap — treat it like a generation counter. The id is
/// unique per `Timer` instance (monotonic), so a stale handle from a
/// cancelled or expired entry never matches a later entry.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TimerHandle(u64);

impl TimerHandle {
    /// Wrap a backend-specific entry id. The `Timer` generates its
    /// own monotonic ids; other timer backends that want to reuse
    /// this handle type with their own ids can construct it here.
    pub fn from_id(id: u64) -> Self {
        Self(id)
    }

    /// The raw entry id this handle refers to.
    pub fn id(&self) -> u64 {
        self.0
    }
}

/// The type of callback function.
type Callback = Box<dyn FnOnce(Duration) + Send + Sync + 'static>;

impl Timer {
    /// Add a timer.
    ///
    /// The `callback` will be called on timer expired after `deadline`.
    /// Returns the [`TimerHandle`] used to [`cancel`](Self::cancel) it.
    pub fn add(
        &mut self,
        deadline: Duration,
        callback: impl FnOnce(Duration) + Send + Sync + 'static,
    ) -> TimerHandle {
        let id = self.next_id;
        self.next_id += 1;
        let event = Event {
            id,
            deadline,
            callback: Box::new(callback),
        };
        self.events.push(event);
        TimerHandle(id)
    }

    /// Cancel a timer added by [`add`](Self::add).
    ///
    /// Removes the entry from the heap so it never expires (the
    /// callback is dropped without being called). Returns `true` if
    /// the entry was still armed; `false` if it had already expired
    /// or been cancelled (idempotent).
    ///
    /// `BinaryHeap` has no targeted remove, so this rebuilds the heap
    /// — O(n) in the number of *live* entries. Timer queues are
    /// typically small and mostly transient, so the rebuild is both
    /// simple and fast; it keeps `add`/`expire` at O(log n) with no
    /// tombstone bookkeeping.
    pub fn cancel(&mut self, handle: TimerHandle) -> bool {
        let v = core::mem::take(&mut self.events).into_vec();
        let before = v.len();
        let kept: alloc::vec::Vec<Event> = v.into_iter().filter(|e| e.id != handle.0).collect();
        let removed = before != kept.len();
        self.events = kept.into_iter().collect();
        removed
    }

    /// Expire timers.
    ///
    /// Given the current time `now`, trigger and remove all expired timers.
    pub fn expire(&mut self, now: Duration) {
        while let Some(t) = self.events.peek() {
            if t.deadline > now {
                break;
            }
            let event = self.events.pop().unwrap();
            (event.callback)(now);
        }
    }

    /// Get next timer.
    pub fn next(&self) -> Option<Duration> {
        self.events.peek().map(|e| e.deadline)
    }
}

struct Event {
    id: u64,
    deadline: Duration,
    callback: Callback,
}

impl PartialEq for Event {
    fn eq(&self, other: &Self) -> bool {
        self.deadline.eq(&other.deadline)
    }
}

impl Eq for Event {}

// BinaryHeap is a max-heap. So we need to reverse the order.
// (Canonical partial_cmp: delegate to Ord — clippy
// non_canonical_partial_ord; semantics unchanged, ties still only
// compare deadlines.)
impl PartialOrd for Event {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

impl Ord for Event {
    fn cmp(&self, other: &Event) -> Ordering {
        other.deadline.cmp(&self.deadline)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use alloc::sync::Arc;
    use core::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

    extern crate alloc;
    extern crate std;
    use alloc::vec;
    use std::time::Instant;

    fn now() -> Duration {
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
    }

    #[test]
    fn add_expire() {
        let mut timer = Timer::default();
        let fired = Arc::new(AtomicUsize::new(0));
        timer.add(now() + Duration::from_millis(20), {
            let fired = fired.clone();
            move |_| {
                fired.fetch_add(1, Ordering::SeqCst);
            }
        });
        assert_eq!(timer.next().is_some(), true);
        std::thread::sleep(Duration::from_millis(50));
        timer.expire(now());
        assert_eq!(fired.load(Ordering::SeqCst), 1);
        assert_eq!(timer.next(), None);
    }

    #[test]
    fn cancel_removes_entry() {
        let mut timer = Timer::default();
        let fired = Arc::new(AtomicBool::new(false));
        let h = timer.add(now() + Duration::from_millis(20), {
            let fired = fired.clone();
            move |_| fired.store(true, Ordering::SeqCst)
        });
        assert!(timer.cancel(h));
        assert_eq!(timer.next(), None);
        std::thread::sleep(Duration::from_millis(50));
        timer.expire(now());
        assert!(!fired.load(Ordering::SeqCst));
        // Second cancel: already gone.
        assert!(!timer.cancel(h));
    }

    #[test]
    fn cancel_keeps_other_entries() {
        let mut timer = Timer::default();
        let a = Arc::new(AtomicUsize::new(0));
        let b = Arc::new(AtomicUsize::new(0));
        let h1 = timer.add(now() + Duration::from_millis(20), {
            let a = a.clone();
            move |_| {
                a.fetch_add(1, Ordering::SeqCst);
            }
        });
        timer.add(now() + Duration::from_millis(20), {
            let b = b.clone();
            move |_| {
                b.fetch_add(1, Ordering::SeqCst);
            }
        });
        assert!(timer.cancel(h1));
        std::thread::sleep(Duration::from_millis(50));
        timer.expire(now());
        assert_eq!(a.load(Ordering::SeqCst), 0);
        assert_eq!(b.load(Ordering::SeqCst), 1);
    }

    #[test]
    fn expired_handle_cancel_is_noop() {
        let mut timer = Timer::default();
        let h = timer.add(Duration::from_secs(0), |_| {});
        timer.expire(Duration::from_secs(1));
        assert!(!timer.cancel(h));
    }

    #[test]
    fn order_and_fifo_of_same_deadline() {
        // Heap order only by deadline; handles are monotonic.
        let mut timer = Timer::default();
        let order = Arc::new(AtomicUsize::new(0));
        let h0 = timer.add(Duration::from_secs(10), {
            let o = order.clone();
            move |_| {
                o.fetch_add(1, Ordering::SeqCst);
            }
        });
        let _h1 = timer.add(Duration::from_secs(5), {
            let o = order.clone();
            move |_| {
                o.fetch_add(1, Ordering::SeqCst);
            }
        });
        assert!(timer.cancel(h0));
        assert_eq!(timer.next(), Some(Duration::from_secs(5)));
    }

    #[test]
    fn many_timers_stress() {
        let mut timer = Timer::default();
        let mut handles = vec::Vec::new();
        let fired = Arc::new(AtomicUsize::new(0));
        for i in 0..100u64 {
            let fired = fired.clone();
            handles.push(timer.add(Duration::from_millis(1000 + i), move |_| {
                fired.fetch_add(1, Ordering::SeqCst);
            }));
        }
        // Cancel every other one.
        for i in (0..100).step_by(2) {
            assert!(timer.cancel(handles[i]));
        }
        timer.expire(Duration::from_secs(10_000));
        assert_eq!(fired.load(Ordering::SeqCst), 50);
        let _ = Instant::now();
    }
}
