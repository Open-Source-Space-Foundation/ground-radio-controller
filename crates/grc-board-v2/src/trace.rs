//! A `tracing` subscriber that forwards events over `defmt-rtt`.
//!
//! The portable crates emit events with typed fields (`frame_len`, `freq_hz`).
//! This subscriber renders each event as one `defmt` line, `name field=value`,
//! so `probe-rs attach` shows them next to the plain `defmt` logs. It keeps no
//! spans: the stick has one executor and the portable crates use events only.

use core::alloc::{GlobalAlloc, Layout};
use core::cell::UnsafeCell;
use core::fmt::{self, Write};
use core::sync::atomic::{AtomicUsize, Ordering};
use tracing_core::field::{Field, Visit};
use tracing_core::span::{Attributes, Id, Record};
use tracing_core::{Event, Level, Metadata, Subscriber, dispatcher};

/// Longest rendered event. Longer events are cut, not dropped.
const LINE_LEN: usize = 128;

struct Line {
    bytes: [u8; LINE_LEN],
    len: usize,
}

impl Line {
    const fn new() -> Self {
        Self {
            bytes: [0; LINE_LEN],
            len: 0,
        }
    }

    fn as_str(&self) -> &str {
        // `write_str` only copies whole characters, so this cannot fail; an
        // empty line is the safe answer if it ever does.
        self.bytes
            .get(..self.len)
            .and_then(|b| core::str::from_utf8(b).ok())
            .unwrap_or("")
    }
}

impl Write for Line {
    fn write_str(&mut self, s: &str) -> fmt::Result {
        // Copy the longest prefix of whole characters that fits.
        let room = LINE_LEN.saturating_sub(self.len);
        let mut take = s.len().min(room);
        while !s.is_char_boundary(take) {
            take = take.saturating_sub(1);
        }
        let (Some(dst), Some(src)) = (
            self.bytes.get_mut(self.len..self.len.saturating_add(take)),
            s.as_bytes().get(..take),
        ) else {
            return Err(fmt::Error);
        };
        dst.copy_from_slice(src);
        self.len = self.len.saturating_add(take);
        if take < s.len() {
            Err(fmt::Error)
        } else {
            Ok(())
        }
    }
}

impl Visit for Line {
    fn record_debug(&mut self, field: &Field, value: &dyn fmt::Debug) {
        // A full line cuts the event; there is nothing more to do with the error.
        if field.name() == "message" {
            let _full = write!(self, " {value:?}");
        } else {
            let _full = write!(self, " {}={value:?}", field.name());
        }
    }
}

/// The subscriber. It is stateless, so a `static` is enough.
struct RttSubscriber;

impl Subscriber for RttSubscriber {
    fn enabled(&self, metadata: &Metadata<'_>) -> bool {
        *metadata.level() <= Level::DEBUG
    }

    fn new_span(&self, _span: &Attributes<'_>) -> Id {
        Id::from_u64(1)
    }

    fn record(&self, _span: &Id, _values: &Record<'_>) {}

    fn record_follows_from(&self, _span: &Id, _follows: &Id) {}

    fn event(&self, event: &Event<'_>) {
        let mut line = Line::new();
        let metadata = event.metadata();
        // A full line cuts the event; the cut line is still worth logging.
        let _full = write!(line, "{}", metadata.target());
        event.record(&mut line);
        let text = line.as_str();
        match *metadata.level() {
            Level::ERROR => defmt::error!("{=str}", text),
            Level::WARN => defmt::warn!("{=str}", text),
            Level::INFO => defmt::info!("{=str}", text),
            _ => defmt::debug!("{=str}", text),
        }
    }

    fn enter(&self, _span: &Id) {}

    fn exit(&self, _span: &Id) {}
}

/// A bump allocator over a fixed arena that never frees.
///
/// `tracing-core` 0.1 boxes its subscriber in an `Arc`, so it needs a global
/// allocator even without `std`. `init` makes the one allocation it needs at
/// boot. Nothing else in the firmware allocates. Any later request that does
/// not fit fails (returns null), which panics and resets the stick.
struct BootArena {
    next: AtomicUsize,
    bytes: UnsafeCell<[u8; ARENA_LEN]>,
}

/// Room for the subscriber's `Arc` and the callsite registry's first entries.
const ARENA_LEN: usize = 512;

// SAFETY: every access to `bytes` goes through `alloc`, which hands out
// disjoint ranges claimed with an atomic compare-and-swap on `next`.
unsafe impl Sync for BootArena {}

// SAFETY: `alloc` returns a pointer to a range inside `bytes` that is aligned
// as asked and not handed out before; `dealloc` does nothing, so no range is
// ever reused.
unsafe impl GlobalAlloc for BootArena {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        let base = self.bytes.get().cast::<u8>() as usize;
        let mut current = self.next.load(Ordering::Relaxed);
        loop {
            let start = match base
                .checked_add(current)
                .and_then(|p| p.checked_next_multiple_of(layout.align()))
            {
                Some(start) => start,
                None => return core::ptr::null_mut(),
            };
            let offset = start.wrapping_sub(base);
            let end = match offset.checked_add(layout.size()) {
                Some(end) if end <= ARENA_LEN => end,
                _ => return core::ptr::null_mut(),
            };
            match self.next.compare_exchange_weak(
                current,
                end,
                Ordering::Relaxed,
                Ordering::Relaxed,
            ) {
                // SAFETY: `offset + size <= ARENA_LEN`, so the pointer stays inside `bytes`.
                Ok(_) => return unsafe { self.bytes.get().cast::<u8>().add(offset) },
                Err(seen) => current = seen,
            }
        }
    }

    unsafe fn dealloc(&self, _ptr: *mut u8, _layout: Layout) {}
}

#[global_allocator]
static ARENA: BootArena = BootArena {
    next: AtomicUsize::new(0),
    bytes: UnsafeCell::new([0; ARENA_LEN]),
};

/// Installs the subscriber for the whole program. Call it once, first.
pub(crate) fn init() {
    let dispatch = dispatcher::Dispatch::new(RttSubscriber);
    if dispatcher::set_global_default(dispatch).is_err() {
        defmt::error!("tracing: a subscriber was already installed");
    }
}
