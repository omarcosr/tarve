//! Image work on background threads that favours what is wanted now.
//!
//! - The owner names the jobs it wants, most wanted first ([`Loader::set_wanted`]); queued jobs
//!   it no longer names are dropped, so a picture scrolled away is never decoded.
//! - [`Loader::push`] queues jobs that stay until done whatever the wanted list says.
//! - A job running or done but not yet taken is not queued again.
//! - [`Loader::wait_for`] blocks until some jobs are done, running queued ones itself meanwhile:
//!   with no worker threads (WebAssembly) that is where every job runs.
//! - [`big_turn`]: big jobs take turns; one the owner waits for goes ahead of the others.
use std::cell::RefCell;
use std::collections::{HashMap, VecDeque};
use std::hash::Hash;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex, PoisonError};

#[cfg(feature = "fxhash")]
use rustc_hash::FxHashSet as HashSet;
#[cfg(not(feature = "fxhash"))]
use std::collections::HashSet;

type Work<J, T> = Arc<dyn Fn(&J) -> Result<T, String> + Send + Sync>;
pub(crate) type Notify = Arc<dyn Fn() + Send + Sync>;

struct State<J, T> {
    queue: VecDeque<J>,
    /// Queued with `push`: kept when the wanted list changes.
    sticky: HashSet<J>,
    running: HashSet<J>,
    /// Of each job running on a worker: whether the owner waits for it (`big_turn`).
    urgency: HashMap<J, Arc<AtomicBool>>,
    done: Vec<(J, Result<T, String>)>,
    closed: bool,
    /// Worker threads alive: one ends when it finds nothing queued.
    workers: usize,
}

struct Shared<J, T> {
    state: Mutex<State<J, T>>,
    finished: Condvar,
    /// Told when a result is ready and none was waiting to be taken.
    notify: Mutex<Option<Notify>>,
}

pub(crate) struct Loader<J, T> {
    shared: Arc<Shared<J, T>>,
    work: Work<J, T>,
    name: &'static str,
    threads: usize,
}

impl<J, T> Loader<J, T>
where
    J: Clone + Eq + Hash + Send + 'static,
    T: Send + 'static,
{
    /// Workers start on demand, up to `threads`, and end once nothing is queued.
    pub(crate) fn new(
        name: &'static str,
        threads: usize,
        work: impl Fn(&J) -> Result<T, String> + Send + Sync + 'static,
    ) -> Self {
        Self {
            shared: Arc::new(Shared {
                state: Mutex::new(State {
                    queue: VecDeque::new(),
                    sticky: HashSet::default(),
                    running: HashSet::default(),
                    urgency: HashMap::new(),
                    done: Vec::new(),
                    closed: false,
                    workers: 0,
                }),
                finished: Condvar::new(),
                notify: Mutex::new(None),
            }),
            work: Arc::new(work),
            name,
            threads,
        }
    }

    pub(crate) fn set_notify(&self, notify: Notify) {
        *self.shared.notify.lock().unwrap() = Some(notify);
    }

    /// Whether jobs run on worker threads; without (WebAssembly) they run only in `wait_for`.
    pub(crate) fn background(&self) -> bool {
        self.threads > 0
    }

    /// Replaces the wanted jobs, most wanted first.
    pub(crate) fn set_wanted(&mut self, jobs: Vec<J>) {
        self.want(jobs, true);
    }

    /// Adds wanted jobs after those queued, which stay.
    pub(crate) fn want_also(&mut self, jobs: Vec<J>) {
        self.want(jobs, false);
    }

    #[expect(
        clippy::significant_drop_tightening,
        reason = "false positive: the fields borrow the guard until the block's value"
    )]
    fn want(&mut self, jobs: Vec<J>, replace: bool) {
        let pending = {
            let mut state = self.shared.state.lock().unwrap();
            let State {
                queue,
                sticky,
                running,
                done,
                ..
            } = &mut *state;
            if replace {
                queue.retain(|job| sticky.contains(job));
            }
            for job in jobs {
                if !running.contains(&job)
                    && !done.iter().any(|(finished, _)| *finished == job)
                    && !queue.contains(&job)
                {
                    queue.push_back(job);
                }
            }
            queue.len()
        };
        self.start(pending);
    }

    /// Queues jobs that stay queued until they are done.
    pub(crate) fn push(&mut self, jobs: Vec<J>) {
        if jobs.is_empty() {
            return;
        }
        let pending = {
            let mut state = self.shared.state.lock().unwrap();
            for job in jobs {
                state.sticky.insert(job.clone());
                state.queue.push_back(job);
            }
            state.queue.len()
        };
        self.start(pending);
    }

    #[expect(
        clippy::significant_drop_tightening,
        reason = "workers are spawned and counted under the lock the workers count down under"
    )]
    fn start(&mut self, pending: usize) {
        if pending == 0 {
            return;
        }
        let mut state = self.shared.state.lock().unwrap();
        while state.workers < self.threads.min(pending) {
            let shared = self.shared.clone();
            let work = self.work.clone();
            let spawned = std::thread::Builder::new()
                .name(self.name.into())
                .spawn(move || worker(&shared, &*work));
            if spawned.is_err() {
                break;
            }
            state.workers += 1;
        }
    }

    /// Results finished since the last call.
    pub(crate) fn take_done(&self) -> Vec<(J, Result<T, String>)> {
        std::mem::take(&mut self.shared.state.lock().unwrap().done)
    }

    /// Waits until each of `jobs` is done or no longer queued nor running, running queued ones
    /// on this thread meanwhile; returns every result finished by then.
    pub(crate) fn wait_for(&self, jobs: &[J]) -> Vec<(J, Result<T, String>)> {
        let mut state = self.shared.state.lock().unwrap();
        loop {
            if let Some(index) = state.queue.iter().position(|job| jobs.contains(job)) {
                let job = state.queue.remove(index).unwrap();
                state.sticky.remove(&job);
                state.running.insert(job.clone());
                drop(state);
                let result = urgent(|| run(&*self.work, &job));
                state = self.shared.state.lock().unwrap();
                state.running.remove(&job);
                state.done.push((job, result));
                continue;
            }
            if !jobs.iter().any(|job| state.running.contains(job)) {
                return std::mem::take(&mut state.done);
            }
            // Those running on workers go ahead of other big jobs from now on.
            for job in jobs {
                if let Some(urgency) = state.urgency.get(job) {
                    hurry(urgency);
                }
            }
            state = self.shared.finished.wait(state).unwrap();
        }
    }

    /// Waits for every job queued or running now.
    #[cfg(test)]
    pub(crate) fn wait_all(&self) -> Vec<(J, Result<T, String>)> {
        let jobs: Vec<J> = {
            let state = self.shared.state.lock().unwrap();
            state.queue.iter().chain(&state.running).cloned().collect()
        };
        self.wait_for(&jobs)
    }

    /// Waits until every worker thread has ended.
    #[cfg(test)]
    #[expect(
        clippy::significant_drop_tightening,
        reason = "false positive: the guard is handed to the condvar wait on every turn"
    )]
    pub(crate) fn wait_no_workers(&self) {
        let mut state = self.shared.state.lock().unwrap();
        while state.workers > 0 {
            state = self.shared.finished.wait(state).unwrap();
        }
    }

    #[cfg(test)]
    pub(crate) fn queued(&self) -> Vec<J> {
        self.shared
            .state
            .lock()
            .unwrap()
            .queue
            .iter()
            .cloned()
            .collect()
    }
}

impl<J, T> Drop for Loader<J, T> {
    fn drop(&mut self) {
        if let Ok(mut state) = self.shared.state.lock() {
            state.closed = true;
            state.queue.clear();
        }
    }
}

fn run<J, T>(work: &(dyn Fn(&J) -> Result<T, String> + Send + Sync), job: &J) -> Result<T, String> {
    catch(|| work(job))
}

/// A panicking decoder fails its job only, and the thread survives it.
pub(crate) fn catch<T>(work: impl FnOnce() -> Result<T, String>) -> Result<T, String> {
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(work))
        .unwrap_or_else(|_| Err("the image decoder panicked".into()))
}

static BIG_TURNS: Mutex<Turns> = Mutex::new(Turns {
    other: false,
    waited: false,
});
static BIG_TURNS_FREE: Condvar = Condvar::new();

thread_local! {
    /// Of the job this thread runs: whether its owner waits for it. None: not a job (it waits).
    static URGENCY: RefCell<Option<Arc<AtomicBool>>> = const { RefCell::new(None) };
}

/// The big jobs running: one nobody waits for, and one the owner waits for.
struct Turns {
    other: bool,
    waited: bool,
}

/// A big job's turn (`big_turn`), given back when dropped.
pub(crate) struct BigTurn {
    waited: bool,
}

impl BigTurn {
    /// The turn of jobs nobody waits for (not the owner's).
    #[cfg(test)]
    pub(crate) fn held(&self) -> bool {
        !self.waited
    }
}

impl Drop for BigTurn {
    fn drop(&mut self) {
        let mut turns = BIG_TURNS.lock().unwrap_or_else(PoisonError::into_inner);
        if self.waited {
            turns.waited = false;
        } else {
            turns.other = false;
        }
        drop(turns);
        BIG_TURNS_FREE.notify_all();
    }
}

/// Waits for the other big jobs running to end, so threads side by side hold one big buffer at a
/// time. A job the owner waits for (a frame needs it; run by the owner, or on a worker once the
/// owner waits for it) does not wait for one nobody waits for, only for another the owner waits
/// for: two big buffers at most.
pub(crate) fn big_turn() -> BigTurn {
    let urgency = URGENCY.with(|urgency| urgency.borrow().clone());
    let mut turns = BIG_TURNS.lock().unwrap_or_else(PoisonError::into_inner);
    loop {
        let waited = urgency
            .as_ref()
            .is_some_and(|urgency| urgency.load(Ordering::SeqCst));
        if waited && !turns.waited {
            turns.waited = true;
            return BigTurn { waited };
        }
        if !waited && !turns.other && !turns.waited {
            turns.other = true;
            return BigTurn { waited };
        }
        turns = BIG_TURNS_FREE
            .wait(turns)
            .unwrap_or_else(PoisonError::into_inner);
    }
}

/// Runs `work` as a job the owner waits for.
pub(crate) fn urgent<T>(work: impl FnOnce() -> T) -> T {
    with_urgency(Arc::new(AtomicBool::new(true)), work)
}

fn with_urgency<T>(urgency: Arc<AtomicBool>, work: impl FnOnce() -> T) -> T {
    let outer = URGENCY.with(|current| current.replace(Some(urgency)));
    let result = work();
    URGENCY.with(|current| *current.borrow_mut() = outer);
    result
}

/// Marks a running job as waited for, waking it if it waits for the turn.
fn hurry(urgency: &AtomicBool) {
    if urgency.swap(true, Ordering::SeqCst) {
        return;
    }
    // Under the turn's lock: a job between checking its urgency and waiting does not miss it.
    drop(BIG_TURNS.lock().unwrap_or_else(PoisonError::into_inner));
    BIG_TURNS_FREE.notify_all();
}

fn worker<J: Clone + Eq + Hash, T>(
    shared: &Shared<J, T>,
    work: &(dyn Fn(&J) -> Result<T, String> + Send + Sync),
) {
    loop {
        let job = {
            let mut state = shared.state.lock().unwrap();
            match state.queue.pop_front().filter(|_| !state.closed) {
                Some(job) => {
                    state.sticky.remove(&job);
                    state.running.insert(job.clone());
                    let urgency = Arc::new(AtomicBool::new(false));
                    state.urgency.insert(job.clone(), urgency.clone());
                    (job, urgency)
                }
                None => {
                    state.workers -= 1;
                    drop(state);
                    shared.finished.notify_all();
                    return;
                }
            }
        };
        let (job, urgency) = job;
        let result = with_urgency(urgency, || run(work, &job));
        let first = {
            let mut state = shared.state.lock().unwrap();
            state.running.remove(&job);
            state.urgency.remove(&job);
            state.done.push((job, result));
            state.done.len() == 1
        };
        shared.finished.notify_all();
        if first && let Some(notify) = shared.notify.lock().unwrap().clone() {
            notify();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::Loader;
    use std::sync::mpsc;
    use std::time::Duration;

    #[test]
    fn jobs_no_longer_wanted_are_dropped_and_the_rest_run_in_order() {
        let (gate, opened) = mpsc::channel::<()>();
        let opened = std::sync::Mutex::new(opened);
        let mut loader = Loader::new("test", 1, move |job: &u32| {
            if *job == 0 {
                opened.lock().unwrap().recv().unwrap();
            }
            Ok(*job)
        });
        loader.set_wanted(vec![0]);
        while !loader.queued().is_empty() {
            std::thread::sleep(Duration::from_millis(1));
        }
        // The worker is stuck on 0: scrolling on leaves only 9 and 4 wanted.
        loader.set_wanted(vec![0, 1, 2, 3, 4, 5]);
        loader.set_wanted(vec![9, 4]);
        assert_eq!(
            loader.queued(),
            vec![9, 4],
            "0 runs and is not queued again"
        );
        gate.send(()).unwrap();
        let mut done: Vec<u32> = loader
            .wait_for(&[0, 9, 4])
            .into_iter()
            .map(|(job, _)| job)
            .collect();
        done.sort_unstable();
        assert_eq!(done, vec![0, 4, 9], "1, 2, 3 and 5 never ran");
    }

    #[test]
    fn big_jobs_the_owner_waits_for_take_turns_beside_one_nobody_waits_for() {
        use std::sync::atomic::{AtomicUsize, Ordering};
        static NOW: AtomicUsize = AtomicUsize::new(0);
        static MOST: AtomicUsize = AtomicUsize::new(0);
        let mut loader = Loader::new("test", 4, |job: &u32| {
            let _turn = super::big_turn();
            MOST.fetch_max(NOW.fetch_add(1, Ordering::SeqCst) + 1, Ordering::SeqCst);
            std::thread::sleep(Duration::from_millis(30));
            NOW.fetch_sub(1, Ordering::SeqCst);
            Ok(*job)
        });
        // Four on screen and one below it, as a first frame of a grid of big pictures.
        loader.set_wanted(vec![0, 1, 2, 3, 4]);
        let mut done: Vec<u32> = loader
            .wait_for(&[0, 1, 2, 3])
            .into_iter()
            .map(|(job, _)| job)
            .collect();
        done.extend(loader.wait_for(&[4]).into_iter().map(|(job, _)| job));
        done.sort_unstable();
        assert_eq!(done, vec![0, 1, 2, 3, 4]);
        let most = MOST.load(Ordering::SeqCst);
        assert!(most <= 2, "{most} big jobs at once");
    }

    #[test]
    fn a_big_job_the_owner_waits_for_goes_ahead_of_one_nobody_waits_for() {
        let (release, gate) = mpsc::channel::<()>();
        let gate = std::sync::Mutex::new(gate);
        let (holding, held) = mpsc::channel::<()>();
        let holding = std::sync::Mutex::new(holding);
        let mut loader = Loader::new("test", 2, move |job: &u32| {
            let turn = super::big_turn();
            if *job == 0 {
                holding.lock().unwrap().send(()).unwrap();
                gate.lock().unwrap().recv().unwrap();
            }
            Ok(turn.held())
        });
        loader.set_wanted(vec![0]);
        held.recv_timeout(Duration::from_secs(10)).unwrap();
        // Ends the test instead of hanging if a waited job waits for 0's turn after all.
        let watchdog = release.clone();
        std::thread::spawn(move || {
            std::thread::sleep(Duration::from_secs(10));
            let _ = watchdog.send(());
        });
        assert!(!super::urgent(super::big_turn).held(), "the owner's own");
        loader.want_also(vec![1]);
        assert_eq!(loader.wait_for(&[1]), vec![(1, Ok(false))], "on a worker");
        let _ = release.send(());
        assert_eq!(loader.wait_for(&[0]), vec![(0, Ok(true))]);
    }

    #[test]
    fn worker_threads_end_once_nothing_is_queued_and_start_again_for_new_jobs() {
        let mut loader = Loader::new("test", 2, |job: &u32| Ok(*job));
        loader.set_wanted(vec![1, 2, 3]);
        loader.wait_no_workers();
        let mut done: Vec<u32> = loader.take_done().into_iter().map(|(job, _)| job).collect();
        done.sort_unstable();
        assert_eq!(done, vec![1, 2, 3], "every job ran before its thread ended");
        loader.set_wanted(vec![4]);
        loader.wait_no_workers();
        assert_eq!(loader.take_done(), vec![(4, Ok(4))]);
    }

    #[test]
    fn waiting_runs_queued_jobs_without_any_worker() {
        let mut loader = Loader::new("test", 0, |job: &u32| {
            if *job == 2 {
                Err("broken".into())
            } else {
                Ok(job * 10)
            }
        });
        loader.set_wanted(vec![1, 2, 3]);
        let mut done = loader.wait_for(&[1, 2]);
        done.sort_by_key(|(job, _)| *job);
        assert_eq!(done, vec![(1, Ok(10)), (2, Err("broken".into()))]);
        assert_eq!(
            loader.queued(),
            vec![3],
            "a job nobody waits for stays queued"
        );
    }

    #[test]
    fn pushed_jobs_survive_a_new_wanted_list_and_panics_fail_one_job() {
        let mut loader = Loader::new("test", 0, |job: &u32| {
            assert!(*job != 7, "broken decoder");
            Ok(*job)
        });
        loader.push(vec![7]);
        loader.set_wanted(vec![8]);
        assert_eq!(loader.queued(), vec![7, 8]);
        let mut done = loader.wait_for(&[7, 8]);
        done.sort_by_key(|(job, _)| *job);
        assert_eq!(
            done,
            vec![(7, Err("the image decoder panicked".into())), (8, Ok(8))]
        );
    }
}
