use std::collections::HashMap;
use std::ffi::CStr;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::mpsc::{Sender, channel};
use std::sync::{Arc, Mutex, OnceLock};

pub(crate) type Job = Box<dyn FnOnce() + Send>;

/// Why a job could not be queued.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum QueueError {
    /// No open queue has that id.
    Closed,
    /// Its worker thread could not be started.
    NoWorker,
}

/// A library loaded for a queue, unloaded once the queue is closed and its worker has ended.
struct Library(usize);

impl Drop for Library {
    fn drop(&mut self) {
        // SAFETY: the handle open_library returned, released once.
        unsafe { free_library(self.0) };
    }
}

struct Queue {
    library: Arc<Library>,
    worker: Option<Sender<Job>>,
}

fn queues() -> &'static Mutex<HashMap<u32, Queue>> {
    static QUEUES: OnceLock<Mutex<HashMap<u32, Queue>>> = OnceLock::new();
    QUEUES.get_or_init(Default::default)
}

/// Process-wide, so that two copies of the JavaScript side (two bundles, workers) never share one.
static NEXT_QUEUE: AtomicU32 = AtomicU32::new(1);

/// Loads the library at `path` for a new queue: its id, or None when it does not load. The
/// runtime's FFI has the same path open already, so this takes another reference to that copy.
pub(crate) fn open_queue(path: &CStr) -> Option<u32> {
    let handle = open_library(path)?;
    let library = Arc::new(Library(handle));
    let mut queues = queues().lock().unwrap_or_else(|p| p.into_inner());
    let id = loop {
        let id = NEXT_QUEUE.fetch_add(1, Ordering::Relaxed);
        if id != 0 && !queues.contains_key(&id) {
            break id;
        }
    };
    queues.insert(
        id,
        Queue {
            library,
            worker: None,
        },
    );
    drop(queues);
    Some(id)
}

/// The address of `name` in the library of `queue`, or None.
#[expect(
    clippy::significant_drop_tightening,
    reason = "the lock keeps the queue's library loaded while its symbol is looked up"
)]
pub(crate) fn queue_symbol(queue: u32, name: &CStr) -> Option<usize> {
    let queues = queues().lock().unwrap_or_else(|p| p.into_inner());
    let library = &queues.get(&queue)?.library;
    // SAFETY: a live handle and a NUL-terminated name.
    let address = unsafe { library_symbol(library.0, name) };
    (address != 0).then_some(address)
}

/// Runs `job` on the worker thread of `queue`, after the jobs queued before it (started on first use).
#[expect(
    clippy::significant_drop_tightening,
    reason = "`entry` borrows the guard: the worker is started and the job sent under the lock, \
              so jobs keep their order"
)]
pub(crate) fn run_queued(queue: u32, job: Job) -> Result<(), QueueError> {
    let mut queues = queues().lock().unwrap_or_else(|p| p.into_inner());
    let entry = queues.get_mut(&queue).ok_or(QueueError::Closed)?;
    if entry.worker.is_none() {
        let (sender, receiver) = channel::<Job>();
        // The worker keeps the library loaded until its last job has run.
        let library = Arc::clone(&entry.library);
        std::thread::Builder::new()
            .name(format!("tarve-ffi-{queue}"))
            .spawn(move || {
                let _library = library;
                for job in receiver {
                    job();
                }
            })
            .map_err(|_| QueueError::NoWorker)?;
        entry.worker = Some(sender);
    }
    let sent = entry
        .worker
        .as_ref()
        .is_some_and(|worker| worker.send(job).is_ok());
    if !sent {
        // Its worker is gone: the next call starts another.
        entry.worker = None;
        return Err(QueueError::NoWorker);
    }
    Ok(())
}

/// Closes `queue`: its worker finishes what is queued and ends, then the library is released.
pub(crate) fn close_queue(queue: u32) -> bool {
    let removed = queues()
        .lock()
        .unwrap_or_else(|p| p.into_inner())
        .remove(&queue);
    // Dropped after the lock: it may hold the last reference to the library, and unloading
    // runs its detach code (DllMain), which must not wait on other queues' opens and calls.
    removed.is_some()
}

#[cfg(target_os = "windows")]
fn open_library(path: &CStr) -> Option<usize> {
    use windows_sys::Win32::System::LibraryLoader::LoadLibraryW;
    let wide: Vec<u16> = path
        .to_str()
        .ok()?
        .encode_utf16()
        .chain(std::iter::once(0))
        .collect();
    // SAFETY: a NUL-terminated path; a missing library is null.
    let module = unsafe { LoadLibraryW(wide.as_ptr()) };
    (!module.is_null()).then_some(module as usize)
}

#[cfg(target_os = "windows")]
unsafe fn library_symbol(handle: usize, name: &CStr) -> usize {
    use windows_sys::Win32::System::LibraryLoader::GetProcAddress;
    // SAFETY: the caller's live handle; a missing symbol is None.
    unsafe { GetProcAddress(handle as _, name.as_ptr().cast()) }
        .map_or(0, |function| function as usize)
}

#[cfg(target_os = "windows")]
unsafe fn free_library(handle: usize) {
    use windows_sys::Win32::Foundation::FreeLibrary;
    // SAFETY: the caller's handle, released once.
    unsafe { FreeLibrary(handle as _) };
}

#[cfg(unix)]
unsafe extern "C" {
    fn dlopen(path: *const std::ffi::c_char, flags: std::ffi::c_int) -> *mut std::ffi::c_void;
    fn dlsym(handle: *mut std::ffi::c_void, name: *const std::ffi::c_char)
    -> *mut std::ffi::c_void;
    fn dlclose(handle: *mut std::ffi::c_void) -> std::ffi::c_int;
}

#[cfg(unix)]
fn open_library(path: &CStr) -> Option<usize> {
    const RTLD_NOW: std::ffi::c_int = 2;
    // SAFETY: a NUL-terminated path; a missing library is null.
    let handle = unsafe { dlopen(path.as_ptr(), RTLD_NOW) };
    (!handle.is_null()).then_some(handle as usize)
}

#[cfg(unix)]
unsafe fn library_symbol(handle: usize, name: &CStr) -> usize {
    // SAFETY: the caller's live handle and a NUL-terminated name.
    unsafe { dlsym(handle as _, name.as_ptr()) as usize }
}

#[cfg(unix)]
unsafe fn free_library(handle: usize) {
    // SAFETY: the caller's handle, released once.
    unsafe { dlclose(handle as _) };
}
