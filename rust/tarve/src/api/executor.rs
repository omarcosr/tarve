//! The app thread's own executor: the futures `spawn_local` takes run on the app thread, each
//! under the owner current when it was spawned (dropped with it), and are polled only when woken:
//! a waker queues its task and wakes the app thread through its channel (from any thread). No
//! timer, no polling, no runtime: an app that spawns nothing pays nothing.
use crate::app::Message;
use crate::reactive::{self, Id, Owner};
use std::cell::RefCell;
use std::future::Future;
use std::pin::Pin;
use std::sync::mpsc::Sender;
use std::sync::{Arc, Mutex, PoisonError};
use std::task::{Context, Poll, Wake, Waker};

type Task = Pin<Box<dyn Future<Output = ()>>>;

struct Slot {
    generation: u32,
    task: Option<Task>,
    owner: Option<Id>,
}

#[derive(Default)]
struct Tasks {
    slots: Vec<Slot>,
    free: Vec<u32>,
    ready: Option<Arc<Ready>>,
}

/// The tasks woken since the app thread last ran them, and the channel that wakes it.
struct Ready {
    queue: Mutex<Vec<(u32, u32)>>,
    sender: Sender<Message>,
}

struct TaskWaker {
    index: u32,
    generation: u32,
    ready: Arc<Ready>,
}

impl Wake for TaskWaker {
    fn wake(self: Arc<Self>) {
        self.wake_by_ref();
    }

    fn wake_by_ref(self: &Arc<Self>) {
        self.ready.wake(self.index, self.generation);
    }
}

impl Ready {
    fn wake(&self, index: u32, generation: u32) {
        let first = {
            let mut queue = self.queue.lock().unwrap_or_else(PoisonError::into_inner);
            let first = queue.is_empty();
            queue.push((index, generation));
            first
        };
        if first {
            // The app thread gone, nothing runs any more.
            let _ = self.sender.send(Message::Run(Box::new(run_ready)));
        }
    }
}

thread_local! {
    static TASKS: RefCell<Tasks> = RefCell::new(Tasks::default());
}

pub(crate) fn install(sender: Sender<Message>) {
    TASKS.with(|tasks| {
        tasks.borrow_mut().ready = Some(Arc::new(Ready {
            queue: Mutex::new(Vec::new()),
            sender,
        }))
    });
}

/// The app ended: its tasks are dropped (outside the table's borrow: they may drop more).
pub(crate) fn uninstall() {
    let tasks = TASKS.with(|tasks| std::mem::take(&mut *tasks.borrow_mut()));
    drop(tasks);
}

/// Runs `future` on the app thread, from the next turn of its loop on, under the current owner:
/// disposed, it drops the future. On the app thread only.
pub fn spawn_local(future: impl Future<Output = ()> + 'static) {
    let owner = reactive::current_owner();
    let (index, generation, ready) = TASKS.with(|tasks| {
        let mut tasks = tasks.borrow_mut();
        let Some(ready) = tasks.ready.clone() else {
            panic!("tarve: spawn_local works on the app thread, while the app runs");
        };
        let task: Task = Box::pin(future);
        let index = match tasks.free.pop() {
            Some(index) => {
                let slot = &mut tasks.slots[index as usize];
                slot.task = Some(task);
                slot.owner = owner;
                index
            }
            None => {
                tasks.slots.push(Slot {
                    generation: 0,
                    task: Some(task),
                    owner,
                });
                (tasks.slots.len() - 1) as u32
            }
        };
        (index, tasks.slots[index as usize].generation, ready)
    });
    if owner.is_some() {
        reactive::on_cleanup(move || cancel(index, generation));
    }
    ready.wake(index, generation);
}

/// Drops task `index` of `generation` if it is still there.
fn cancel(index: u32, generation: u32) {
    let task = TASKS.with(|tasks| {
        let mut tasks = tasks.borrow_mut();
        let slot = tasks
            .slots
            .get_mut(index as usize)
            .filter(|slot| slot.generation == generation)?;
        slot.generation = slot.generation.wrapping_add(1);
        let task = slot.task.take();
        tasks.free.push(index);
        task
    });
    drop(task);
}

/// Polls the tasks woken since the last run (each once, however often it was woken).
fn run_ready() {
    let Some(ready) = TASKS.with(|tasks| tasks.borrow().ready.clone()) else {
        return;
    };
    let mut woken =
        std::mem::take(&mut *ready.queue.lock().unwrap_or_else(PoisonError::into_inner));
    woken.sort_unstable();
    woken.dedup();
    let mut panic = None;
    for (index, generation) in woken {
        if let Err(error) = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            poll(&ready, index, generation)
        })) {
            cancel(index, generation);
            panic.get_or_insert(error);
        }
    }
    if let Some(error) = panic {
        std::panic::resume_unwind(error);
    }
}

fn poll(ready: &Arc<Ready>, index: u32, generation: u32) {
    let taken = TASKS.with(|tasks| {
        let mut tasks = tasks.borrow_mut();
        let slot = tasks
            .slots
            .get_mut(index as usize)
            .filter(|slot| slot.generation == generation)?;
        Some((slot.task.take()?, slot.owner))
    });
    let Some((mut task, owner)) = taken else {
        return;
    };
    let owner = owner.map(|id| Owner { id });
    if owner.is_some_and(|owner| !owner.is_alive()) {
        drop(task);
        cancel(index, generation);
        return;
    }
    let waker = Waker::from(Arc::new(TaskWaker {
        index,
        generation,
        ready: ready.clone(),
    }));
    let mut context = Context::from_waker(&waker);
    let done = match owner {
        Some(owner) => owner.run(|| task.as_mut().poll(&mut context)),
        None => task.as_mut().poll(&mut context),
    };
    if let Poll::Ready(()) = done {
        drop(task);
        cancel(index, generation);
        return;
    }
    // Cancelled while it ran (its owner disposed by it): its slot went to another, or none.
    let back = TASKS.with(|tasks| {
        let mut tasks = tasks.borrow_mut();
        match tasks
            .slots
            .get_mut(index as usize)
            .filter(|slot| slot.generation == generation)
        {
            Some(slot) => {
                slot.task = Some(task);
                None
            }
            None => Some(task),
        }
    });
    drop(back);
}

/// Tasks alive now (tests).
#[cfg(test)]
pub(crate) fn live() -> usize {
    TASKS.with(|tasks| {
        tasks
            .borrow()
            .slots
            .iter()
            .filter(|slot| slot.task.is_some())
            .count()
    })
}
