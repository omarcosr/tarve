//! The process main thread as a job loop, where the platform runs the event loop only there:
//! Android (android_main owns the activity's looper) and macOS (AppKit). The app, JS or Go, keeps
//! a thread of its own; `tarve_start` hands the window to this loop (`run_on_main`).
use std::sync::{Mutex, mpsc};

enum Job {
    Run(Box<dyn FnOnce() + Send>),
    Finish(i32),
}

static JOBS: Mutex<Option<mpsc::Sender<Job>>> = Mutex::new(None);

#[cfg(target_os = "android")]
const NOT_CLAIMED: &str = "Tarve on Android starts from android_main (NativeActivity)";
#[cfg(target_os = "macos")]
pub(crate) const NOT_CLAIMED: &str = "On macOS the window runs on the process main thread, which runs no Tarve loop: start the app with `tarve run <app>` or `tarve dev <app>` (a host of its own calls tarve_main_claim and tarve_main_loop on the main thread)";
#[cfg(target_os = "android")]
const ENDED: &str = "The Android activity has finished";
#[cfg(target_os = "macos")]
const ENDED: &str = "The main thread's loop has ended";

/// The main thread's end of the loop: `claim` gives it, `run` serves it.
pub(crate) struct Loop(mpsc::Receiver<Job>);

/// Makes the loop the caller runs the one `run_on_main` hands jobs to; one per process.
pub(crate) fn claim() -> Result<Loop, String> {
    let (tx, rx) = mpsc::channel();
    let mut jobs = JOBS.lock().unwrap_or_else(|p| p.into_inner());
    if jobs.is_some() {
        return Err("The main thread's loop is claimed already".into());
    }
    *jobs = Some(tx);
    drop(jobs);
    Ok(Loop(rx))
}

impl Loop {
    /// Runs the jobs handed over, in order, until `finish`: the code it was given.
    pub(crate) fn run(self) -> i32 {
        while let Ok(job) = self.0.recv() {
            match job {
                Job::Run(job) => job(),
                Job::Finish(code) => return code,
            }
        }
        0
    }
}

/// Runs `job` on the main thread, after the jobs before it.
pub(crate) fn run_on_main(job: impl FnOnce() + Send + 'static) -> Result<(), String> {
    JOBS.lock()
        .unwrap_or_else(|p| p.into_inner())
        .as_ref()
        .ok_or(NOT_CLAIMED)?
        .send(Job::Run(Box::new(job)))
        .map_err(|_| ENDED.into())
}

/// Ends the loop with `code` once the jobs handed over before it ran.
pub(crate) fn finish(code: i32) {
    if let Some(jobs) = JOBS.lock().unwrap_or_else(|p| p.into_inner()).as_ref() {
        let _ = jobs.send(Job::Finish(code));
    }
}
