//! Gives freed memory back to the system. glibc keeps freed blocks in its
//! heap: after a few 10,000-row results and their grids are closed, the
//! process held about 230 MB that nothing used. `malloc_trim` returns the
//! free pages.

use std::cell::RefCell;
use std::time::Duration;

use gtk::glib;

/// How long after the last release to wait, so a burst of closes trims
/// once and work in progress reuses what it just freed.
const QUIET: Duration = Duration::from_secs(3);

thread_local! {
    /// The active pending trim timer; canceled and replaced on new releases.
    static TIMER: RefCell<Option<glib::SourceId>> = const { RefCell::new(None) };
}

/// Trims the heap once the app has released nothing more for `QUIET`. Call
/// after dropping something large: a closed tab, a replaced result, a
/// popover's surface.
pub fn trim_soon() {
    TIMER.with(|slot| {
        if let Some(previous) = slot.borrow_mut().take() {
            previous.remove();
        }
        let source = glib::timeout_add_local_once(QUIET, || {
            TIMER.with(|slot| {
                slot.borrow_mut().take();
            });
            trim();
        });
        *slot.borrow_mut() = Some(source);
    });
}

#[cfg(all(target_os = "linux", target_env = "gnu"))]
#[allow(unsafe_code)]
fn trim() {
    unsafe extern "C" {
        fn malloc_trim(pad: usize) -> i32;
    }
    // SAFETY: glibc's malloc_trim takes no pointers and locks each arena
    // itself; it only releases pages that hold no live allocation.
    unsafe {
        malloc_trim(0);
    }
}

#[cfg(not(all(target_os = "linux", target_env = "gnu")))]
fn trim() {}
