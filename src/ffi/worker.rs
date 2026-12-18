#![allow(unsafe_code)]
//! Worker threads for network jobs. A job moves into its own thread; its
//! result moves back to the window through `PostMessageW`, owned by the
//! message. Nothing is shared with the UI thread while the job runs.

use alloc::boxed::Box;
use alloc::sync::Arc;
use core::ffi::c_void;
use core::ptr;
#[cfg(feature = "people")]
use core::sync::atomic::AtomicU64;
use core::sync::atomic::{AtomicUsize, Ordering};

use windows_sys::Win32::Foundation::{CloseHandle, HWND};
use windows_sys::Win32::System::Threading::CreateThread;
use windows_sys::Win32::UI::WindowsAndMessaging::PostMessageW;

type Task = Box<dyn FnOnce() + Send>;

#[derive(Clone)]
/// Tracks the active account generation for asynchronous workers.
pub(super) struct AccountGate(Arc<GateState>);

struct GateState {
    tag: AtomicUsize,
    #[cfg(feature = "people")]
    search: AtomicUsize,
    #[cfg(feature = "people")]
    presence: AtomicU64,
}

impl AccountGate {
    pub(super) fn new(tag: usize) -> Self {
        Self(Arc::new(GateState {
            tag: AtomicUsize::new(tag),
            #[cfg(feature = "people")]
            search: AtomicUsize::new(0),
            #[cfg(feature = "people")]
            presence: AtomicU64::new(0),
        }))
    }

    pub(super) fn advance(&self, tag: usize) {
        self.0.tag.store(tag, Ordering::Release);
        #[cfg(feature = "people")]
        let _ = self
            .0
            .presence
            .fetch_update(Ordering::AcqRel, Ordering::Acquire, |state| {
                Some((state & !3).wrapping_add(4))
            });
    }

    #[cfg(all(feature = "people", any(feature = "tester-token", test)))]
    pub(super) fn invalidate(&self, tag: usize) {
        self.0.tag.store(tag, Ordering::Release);
    }

    pub(super) fn is_current(&self, tag: usize) -> bool {
        self.0.tag.load(Ordering::Acquire) == tag
    }

    #[cfg(feature = "people")]
    pub(super) fn advance_search(&self) {
        self.0.search.fetch_add(1, Ordering::AcqRel);
    }

    #[cfg(feature = "people")]
    pub(super) fn search_tag(&self) -> usize {
        self.0.search.load(Ordering::Acquire)
    }

    #[cfg(feature = "people")]
    pub(super) fn search_is_current(&self, tag: usize) -> bool {
        self.search_tag() == tag
    }

    #[cfg(feature = "people")]
    pub(super) fn presence(&self, tag: usize) -> Result<Option<PresencePermit<'_>>, ()> {
        if !self.is_current(tag) {
            return Err(());
        }
        let ready = self.0.presence.load(Ordering::Acquire);
        if ready & 1 != 0 {
            return Ok(None);
        }
        if ready & 2 != 0 {
            return Err(());
        }
        match self.0.presence.compare_exchange(
            ready,
            ready | 2,
            Ordering::AcqRel,
            Ordering::Acquire,
        ) {
            Ok(_) => Ok(Some(PresencePermit { gate: self, ready })),
            Err(state) if state == ready | 1 => Ok(None),
            Err(_) => Err(()),
        }
    }
}

#[cfg(feature = "people")]
pub(super) struct PresencePermit<'a> {
    gate: &'a AccountGate,
    ready: u64,
}

#[cfg(feature = "people")]
impl PresencePermit<'_> {
    pub(super) fn fail(&self) {
        let _ = self.gate.0.presence.compare_exchange(
            self.ready | 2,
            self.ready | 1,
            Ordering::AcqRel,
            Ordering::Acquire,
        );
    }
}

#[cfg(feature = "people")]
impl Drop for PresencePermit<'_> {
    fn drop(&mut self) {
        let _ = self.gate.0.presence.compare_exchange(
            self.ready | 2,
            self.ready,
            Ordering::AcqRel,
            Ordering::Acquire,
        );
    }
}
/// Runs `job` on a new thread and posts its result to `window` with
/// `message` and `tag` in `wparam` (see [`post_tagged`]): the view's account
/// generation, so a result started for an earlier account is dropped.
/// Returns `false` if the thread could not start; the job is then dropped
/// here.
pub(super) fn start<T: Send + 'static>(
    window: HWND,
    message: u32,
    tag: usize,
    job: impl FnOnce() -> T + Send + 'static,
) -> bool {
    let window = window as usize;
    detach(move || {
        post_tagged(window as HWND, message, tag, Box::new(job()));
    })
}

/// Runs `job` on a new detached thread. Returns `false` if the thread could
/// not start; the job is then dropped here.
pub(super) fn detach(job: impl FnOnce() + Send + 'static) -> bool {
    let task: Task = Box::new(job);
    let task = Box::into_raw(Box::new(task));
    // SAFETY: The thread takes ownership of `task`; on failure ownership
    // stays here and the box is reclaimed below.
    let thread =
        unsafe { CreateThread(ptr::null(), 0, Some(run), task.cast(), 0, ptr::null_mut()) };
    if thread.is_null() {
        // SAFETY: The thread did not start, so `task` is still owned here.
        drop(unsafe { Box::from_raw(task) });
        return false;
    }
    // SAFETY: The worker runs detached; its handle is not needed.
    unsafe { CloseHandle(thread) };
    true
}

unsafe extern "system" fn run(parameter: *mut c_void) -> u32 {
    // SAFETY: `start` passed a pointer from Box::into_raw and gave up
    // ownership when the thread started.
    let task = unsafe { Box::from_raw(parameter.cast::<Task>()) };
    task();
    0
}

/// Takes ownership of a value posted by [`post_tagged`].
///
/// # Safety
///
/// `lparam` must come from a message posted by `post_tagged` with a
/// `Box<T>` of this `T`, and each message must be taken once.
pub(super) unsafe fn take<T>(lparam: isize) -> T {
    // SAFETY: Guaranteed by the caller: the pointer came from Box::into_raw.
    *unsafe { Box::from_raw(lparam as *mut T) }
}

/// Posts `value` with `message` and the account generation `tag` in
/// `wparam`, handing its ownership to the window's handler, which takes it
/// exactly once (or the module's `discard` while the view is unavailable).
/// When the window is gone the post fails and the value is dropped here, so
/// a late result is freed and never reaches destroyed UI state (R06).
/// Returns whether it was posted.
pub(super) fn post_tagged<T: Send>(window: HWND, message: u32, tag: usize, value: Box<T>) -> bool {
    let pointer = Box::into_raw(value);
    // SAFETY: Posting to a window of another thread is allowed; on success
    // the receiver owns `pointer`.
    if unsafe { PostMessageW(window, message, tag, pointer as isize) } != 0 {
        return true;
    }
    // SAFETY: The post failed, so ownership was not transferred; the
    // pointer came from Box::into_raw above.
    drop(unsafe { Box::from_raw(pointer) });
    false
}
