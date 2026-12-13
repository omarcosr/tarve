//! Markdown and code too large to parse and highlight with the update, done on a thread of its
//! own. One long-lived thread runs every job: the highlighter's resumable parser states stay on the
//! thread that made them, so a source that grows resumes where its last highlight stopped. A frame
//! that needs results moves their jobs to the front of the queue and waits (`Worker::wait_for`).
//! Idle, the thread blocks on a condition variable: no polling, no timer.
use super::RichContent;
use crate::image_loader::Notify;
use std::collections::VecDeque;
use std::sync::{Arc, Condvar, Mutex, Weak};

/// WebAssembly has no threads: everything parses with the update there.
pub(crate) const BACKGROUND: bool = cfg!(not(target_arch = "wasm32"));

pub(crate) enum Input {
    /// The source, and the rendering of the source it grew from: past the syntax cache's limit
    /// its highlights are reused, and where the new rendering first differs from it is told.
    Markdown(String, Option<Arc<RichContent>>),
    Code {
        text: String,
        language: Option<String>,
        path: Option<String>,
    },
}

pub(crate) enum Output {
    /// The rendered text and its styling, with where it first differs from the rendering it
    /// grew from: found here, its landing need not compare the two.
    Markdown(
        String,
        RichContent,
        Option<(Weak<RichContent>, super::FirstChange)>,
    ),
    Code(RichContent),
}

pub(crate) struct Job {
    pub(crate) id: String,
    /// Tells a result for the node's current source from one for a source replaced since.
    pub(crate) generation: u64,
    pub(crate) input: Input,
}

pub(crate) struct Done {
    pub(crate) id: String,
    pub(crate) generation: u64,
    /// A parser panic is caught here and raised again where the result is taken.
    pub(crate) output: std::thread::Result<Output>,
    /// The Markdown source or code text it was made for (empty after a panic).
    pub(crate) source: String,
    /// The code's language and path it was highlighted for.
    pub(crate) language: Option<String>,
    pub(crate) path: Option<String>,
    /// Lines the highlighter parsed for this job.
    #[cfg(test)]
    pub(crate) lines_parsed: u64,
}

#[derive(Default)]
struct State {
    queue: VecDeque<Job>,
    done: Vec<Done>,
    /// The node and generation of the job running on the thread.
    running: Option<(String, u64)>,
    /// The thread is to drop its resumable parser states before its next job.
    release: bool,
    closed: bool,
}

#[derive(Default)]
struct Shared {
    state: Mutex<State>,
    /// A job queued, done, or the worker closed.
    changed: Condvar,
    /// Told when a result is ready and none was waiting to be taken.
    notify: Mutex<Option<Notify>>,
}

#[derive(Default)]
pub(crate) struct Worker {
    shared: Arc<Shared>,
    started: bool,
    /// Where the cost estimate of the last Markdown source it timed (`tree::rich_async`) stopped:
    /// a source that grows from it goes on from there.
    pub(crate) markdown_scan: Option<MarkdownScan>,
}

/// A node's Markdown source scanned up to the end of its last complete line (`scanned`), with
/// the fenced bytes before it and the fence open there (its marker and length).
pub(crate) struct MarkdownScan {
    pub(crate) id: String,
    /// The length of the source scanned.
    pub(crate) len: usize,
    pub(crate) scanned: usize,
    pub(crate) fences: usize,
    pub(crate) open: Option<(u8, usize)>,
}

impl Worker {
    pub(crate) fn set_notify(&self, notify: Notify) {
        *self.shared.notify.lock().unwrap() = Some(notify.clone());
        // Results done before anyone could hear of them (the first document's).
        if !self.shared.state.lock().unwrap().done.is_empty() {
            notify();
        }
    }

    /// Queues `job` in place of a queued one of the same node, starting the thread on first use.
    pub(crate) fn push(&mut self, job: Job) {
        if !self.started {
            let shared = self.shared.clone();
            self.started = std::thread::Builder::new()
                .name("tarve-rich".into())
                .spawn(move || work(&shared))
                .is_ok();
        }
        if !self.started {
            let done = run(job);
            self.shared.state.lock().unwrap().done.push(done);
            return;
        }
        let mut state = self.shared.state.lock().unwrap();
        match state.queue.iter_mut().find(|queued| queued.id == job.id) {
            Some(queued) => *queued = job,
            None => state.queue.push_back(job),
        }
        drop(state);
        self.shared.changed.notify_all();
    }

    /// Results finished since the last call.
    pub(crate) fn take_done(&self) -> Vec<Done> {
        std::mem::take(&mut self.shared.state.lock().unwrap().done)
    }

    /// Moves `jobs` (node, generation) to the front of the queue, in their order, and waits until
    /// each is done: behind the job running at most.
    pub(crate) fn wait_for(&self, jobs: &[(String, u64)]) {
        let wanted = |id: &str, generation: u64| wanted(jobs, id, generation);
        let mut state = self.shared.state.lock().unwrap();
        let (first, rest): (VecDeque<Job>, VecDeque<Job>) = std::mem::take(&mut state.queue)
            .into_iter()
            .partition(|job| wanted(&job.id, job.generation));
        state.queue = first;
        state.queue.extend(rest);
        while state
            .queue
            .iter()
            .map(|job| (job.id.as_str(), job.generation))
            .chain(
                state
                    .running
                    .as_ref()
                    .map(|(id, generation)| (id.as_str(), *generation)),
            )
            .any(|(id, generation)| wanted(id, generation))
        {
            state = self.shared.changed.wait(state).unwrap();
        }
        drop(state);
    }

    /// Drops the queued job of `id`, if any.
    pub(crate) fn cancel(&self, id: &str) {
        self.shared
            .state
            .lock()
            .unwrap()
            .queue
            .retain(|job| job.id != id);
    }

    /// Has the thread drop its resumable parser states (before its next job, if one runs).
    pub(crate) fn release_memory(&self) {
        if !self.started {
            return;
        }
        self.shared.state.lock().unwrap().release = true;
        self.shared.changed.notify_all();
    }

    /// The nodes of the results waiting to be taken.
    #[cfg(test)]
    pub(crate) fn done_ids(&self) -> Vec<String> {
        let state = self.shared.state.lock().unwrap();
        state.done.iter().map(|done| done.id.clone()).collect()
    }

    /// Waits until nothing is queued or running.
    #[cfg(test)]
    pub(crate) fn wait_idle(&self) {
        let mut state = self.shared.state.lock().unwrap();
        while state.running.is_some() || !state.queue.is_empty() {
            state = self.shared.changed.wait(state).unwrap();
        }
        drop(state);
    }
}

impl Drop for Worker {
    fn drop(&mut self) {
        if let Ok(mut state) = self.shared.state.lock() {
            state.closed = true;
            state.queue.clear();
        }
        self.shared.changed.notify_all();
    }
}

fn wanted(jobs: &[(String, u64)], id: &str, generation: u64) -> bool {
    jobs.iter()
        .any(|(job, job_generation)| job == id && *job_generation == generation)
}

fn work(shared: &Shared) {
    let mut state = shared.state.lock().unwrap();
    loop {
        if state.closed {
            return;
        }
        if std::mem::take(&mut state.release) {
            crate::syntax::release_resumable();
        }
        let Some(job) = state.queue.pop_front() else {
            state = shared.changed.wait(state).unwrap();
            continue;
        };
        state.running = Some((job.id.clone(), job.generation));
        drop(state);
        let done = run(job);
        state = shared.state.lock().unwrap();
        state.running = None;
        let first = state.done.is_empty();
        state.done.push(done);
        shared.changed.notify_all();
        if first {
            drop(state);
            let notify = shared.notify.lock().unwrap().clone();
            if let Some(notify) = notify {
                notify();
            }
            state = shared.state.lock().unwrap();
        }
    }
}

/// Markdown containing this makes the parser panic in tests.
#[cfg(test)]
pub(crate) const PANIC_PROBE: &str = "<!-- tarve test: the parser panics -->";
/// Test-only gates: Markdown containing `probe(gate)` makes the parser wait, once it started
/// (`wait_stalled`), until `release(gate)`.
#[cfg(test)]
pub(crate) mod stall {
    use std::sync::{Condvar, Mutex};

    /// Gates the parser stopped at, and gates released.
    static GATES: Mutex<(Vec<u32>, Vec<u32>)> = Mutex::new((Vec::new(), Vec::new()));
    static CHANGED: Condvar = Condvar::new();
    const PREFIX: &str = "<!-- tarve test: stall ";

    pub(crate) fn probe(gate: u32) -> String {
        format!("{PREFIX}{gate} -->\n")
    }

    pub(crate) fn wait_stalled(gate: u32) {
        let mut gates = GATES.lock().unwrap();
        while !gates.0.contains(&gate) {
            gates = CHANGED.wait(gates).unwrap();
        }
        drop(gates);
    }

    pub(crate) fn release(gate: u32) {
        GATES.lock().unwrap().1.push(gate);
        CHANGED.notify_all();
    }

    pub(super) fn check(source: &str) {
        let Some(gate) = source.split(PREFIX).nth(1).and_then(|rest| {
            rest.split(' ')
                .next()
                .and_then(|gate| gate.parse::<u32>().ok())
        }) else {
            return;
        };
        let mut gates = GATES.lock().unwrap();
        gates.0.push(gate);
        CHANGED.notify_all();
        while !gates.1.contains(&gate) {
            gates = CHANGED.wait(gates).unwrap();
        }
        drop(gates);
    }
}

fn run(job: Job) -> Done {
    #[cfg(test)]
    let before = crate::syntax::lines_parsed();
    let mut source = String::new();
    let (language, path) = match &job.input {
        Input::Code { language, path, .. } => (language.clone(), path.clone()),
        Input::Markdown(..) => (None, None),
    };
    let output = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| match job.input {
        Input::Markdown(markdown, previous) => {
            #[cfg(test)]
            assert!(!markdown.contains(PANIC_PROBE), "the parser panics");
            #[cfg(test)]
            stall::check(&markdown);
            let reused = previous
                .as_deref()
                .filter(|previous| previous.markdown_fences_exceed_cache());
            let (text, rich) = super::markdown_with_previous(&markdown, reused);
            let change = previous
                .map(|previous| (Arc::downgrade(&previous), rich.first_change_from(&previous)));
            source = markdown;
            Output::Markdown(text, rich, change)
        }
        Input::Code {
            text,
            language,
            path,
        } => {
            let rich = super::code(&text, language.as_deref(), path.as_deref());
            source = text;
            Output::Code(rich)
        }
    }));
    Done {
        id: job.id,
        generation: job.generation,
        output,
        source,
        language,
        path,
        #[cfg(test)]
        lines_parsed: crate::syntax::lines_parsed() - before,
    }
}

#[cfg(all(test, feature = "syntax", feature = "markdown"))]
mod tests {
    use super::*;

    fn finish(worker: &mut Worker, generation: u64, input: Input) -> Done {
        worker.push(Job {
            id: "rich".into(),
            generation,
            input,
        });
        worker.wait_idle();
        let mut done = worker.take_done();
        assert_eq!(done.len(), 1);
        done.pop().unwrap()
    }

    #[test]
    fn a_waited_job_goes_ahead_of_those_queued_before_it() {
        let markdown = |source: String| Input::Markdown(source, None);
        let mut worker = Worker::default();
        let job = |id: &str, input| Job {
            id: id.into(),
            generation: 1,
            input,
        };
        worker.push(job("running", markdown(stall::probe(1))));
        stall::wait_stalled(1);
        worker.push(job("earlier", markdown("# Earlier".into())));
        worker.push(job("waited", markdown("# Waited".into())));
        std::thread::scope(|scope| {
            scope.spawn(|| worker.wait_for(&[("waited".into(), 1)]));
            // Moved ahead before the running job ends.
            let started = std::time::Instant::now();
            while worker.shared.state.lock().unwrap().queue[0].id != "waited" {
                if started.elapsed() > std::time::Duration::from_secs(5) {
                    stall::release(1);
                    panic!("the waited job stayed behind the one queued before it");
                }
                std::thread::yield_now();
            }
            stall::release(1);
        });
        worker.wait_idle();
        assert_eq!(worker.done_ids(), ["running", "waited", "earlier"]);
    }

    #[test]
    fn released_memory_makes_the_next_highlight_start_from_scratch() {
        let line = |i: usize| format!("fn worker_release_probe_{i}(x: u32) -> u32 {{ x + {i} }}\n");
        let mut text: String = (0..400).map(line).collect();
        let code = |text: &str| Input::Code {
            text: text.into(),
            language: Some("rust".into()),
            path: None,
        };
        let mut worker = Worker::default();
        finish(&mut worker, 1, code(&text));
        worker.release_memory();
        text.push_str(&line(400));
        assert_eq!(finish(&mut worker, 2, code(&text)).lines_parsed, 401);
    }

    #[test]
    fn growing_code_resumes_its_highlight_instead_of_parsing_from_scratch() {
        let line = |i: usize| format!("fn worker_resume_probe_{i}(x: u32) -> u32 {{ x + {i} }}\n");
        let mut text: String = (0..400).map(line).collect();
        let code = |text: &str| Input::Code {
            text: text.into(),
            language: Some("rust".into()),
            path: None,
        };
        let mut worker = Worker::default();
        let first = finish(&mut worker, 1, code(&text));
        assert_eq!(first.lines_parsed, 400);
        text.push_str(&line(400));
        let grown = finish(&mut worker, 2, code(&text));
        assert!(
            grown.lines_parsed < first.lines_parsed,
            "parsed {} of 401 lines again",
            grown.lines_parsed
        );
        let Ok(Output::Code(rich)) = grown.output else {
            panic!("a code job gives code");
        };
        assert_eq!(rich, super::super::code(&text, Some("rust"), None));
    }

    #[test]
    fn a_streamed_markdown_fence_resumes_its_highlight() {
        let mut source = String::from("# Streaming\n\nAn answer with code:\n\n```rust\n");
        for i in 0..300 {
            source.push_str(&format!("let markdown_resume_probe_{i} = {i};\n"));
        }
        let mut worker = Worker::default();
        let first = finish(&mut worker, 1, Input::Markdown(source.clone(), None));
        assert_eq!(first.lines_parsed, 300);
        source.push_str("let markdown_resume_probe_300 = 300;\n");
        let grown = finish(&mut worker, 2, Input::Markdown(source.clone(), None));
        assert!(
            grown.lines_parsed < first.lines_parsed,
            "parsed {} of 301 fence lines again",
            grown.lines_parsed
        );
        let Ok(Output::Markdown(text, rich, _)) = grown.output else {
            panic!("a Markdown job gives Markdown");
        };
        assert_eq!((text, rich), super::super::markdown(&source));
    }
}
