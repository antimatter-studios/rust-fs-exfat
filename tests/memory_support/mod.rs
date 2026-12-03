//! The heap bytes one closure holds at its peak, counted for this thread only,
//! so tests on other threads and the machine's state cannot change the number.

#![allow(dead_code)]

use std::alloc::{GlobalAlloc, Layout, System};
use std::cell::Cell;

struct Counting;

#[global_allocator]
static COUNTING: Counting = Counting;

thread_local! {
    static LIVE: Cell<isize> = const { Cell::new(0) };
    static PEAK: Cell<isize> = const { Cell::new(0) };
    /// The byte-aligned size to refuse, and how many of it to allow first.
    static REFUSE: Cell<Option<(usize, usize)>> = const { Cell::new(None) };
}

fn count(change: isize) {
    let _ = LIVE.try_with(|live| {
        live.set(live.get() + change);
        let _ = PEAK.try_with(|peak| peak.set(peak.get().max(live.get())));
    });
}

fn refused(layout: Layout) -> bool {
    REFUSE
        .try_with(|refuse| match refuse.get() {
            Some((size, before)) if layout.size() == size && layout.align() == 1 => {
                refuse.set(before.checked_sub(1).map(|left| (size, left)));
                before == 0
            }
            _ => false,
        })
        .unwrap_or(false)
}

unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        if refused(layout) {
            return std::ptr::null_mut();
        }
        count(layout.size() as isize);
        unsafe { System.alloc(layout) }
    }

    unsafe fn alloc_zeroed(&self, layout: Layout) -> *mut u8 {
        count(layout.size() as isize);
        unsafe { System.alloc_zeroed(layout) }
    }

    unsafe fn dealloc(&self, pointer: *mut u8, layout: Layout) {
        count(-(layout.size() as isize));
        unsafe { System.dealloc(pointer, layout) }
    }

    unsafe fn realloc(&self, pointer: *mut u8, layout: Layout, size: usize) -> *mut u8 {
        count(size as isize - layout.size() as isize);
        unsafe { System.realloc(pointer, layout, size) }
    }
}

/// Runs `work` and returns its value with the most heap bytes this thread
/// held beyond what it already held at the start.
pub fn peak_heap<Value>(work: impl FnOnce() -> Value) -> (Value, usize) {
    let before = LIVE.get();
    PEAK.set(before);
    let value = work();
    (value, (PEAK.get() - before) as usize)
}

/// Runs `work` with one of this thread's byte buffers of exactly `size` bytes
/// refused, after `before` of them, and says whether one was.
pub fn refuse_allocation<Value>(
    size: usize,
    before: usize,
    work: impl FnOnce() -> Value,
) -> (Value, bool) {
    REFUSE.set(Some((size, before)));
    let value = work();
    (value, REFUSE.take().is_none())
}
