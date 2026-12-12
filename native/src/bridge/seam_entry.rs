//! What bench:seam (scripts/bench-seam-entry.ts) times the event crossing over: a queue it fills
//! without an app, polled through what `tarve_poll_event` and `tarve_poll_events` run, after
//! the same kind of lookup as theirs. Only in a library built with `--features seam-bench`.
use super::{Events, guard, input_bytes};
use std::sync::{Arc, Mutex};

static EVENTS: Mutex<Option<Arc<Events>>> = Mutex::new(None);

fn events() -> Result<Arc<Events>, String> {
    let mut slot = EVENTS.lock().map_err(|e| e.to_string())?;
    let events = match slot.as_ref() {
        Some(events) => events.clone(),
        None => slot.insert(Arc::new(Events::new(true)?)).clone(),
    };
    drop(slot);
    Ok(events)
}

/// Queues each record of `ptr` (a u32 LE length and that many bytes), as `Events::push` queues
/// an event's bytes: how many it queued.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn tarve_seam_queue(ptr: *const u8, len: u32) -> i32 {
    guard(|| {
        // SAFETY: C caller promises a readable buffer of len bytes for this call.
        let mut bytes = unsafe { input_bytes(ptr, len)? };
        let events = events()?;
        let mut queue = events.queue.lock().map_err(|e| e.to_string())?;
        let mut count = 0;
        while let Some((length, rest)) = bytes.split_first_chunk::<4>() {
            let length = u32::from_le_bytes(*length) as usize;
            let record = rest.get(..length).ok_or("A record runs past the end")?;
            queue
                .events
                .push_back((std::time::Instant::now(), record.to_vec()));
            bytes = &rest[length..];
            count += 1;
        }
        drop(queue);
        if !bytes.is_empty() {
            return Err("A record length runs past the end".into());
        }
        Ok(count)
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn tarve_seam_poll_event(ptr: *mut u8, capacity: u32) -> i32 {
    // SAFETY: the caller's buffer, as `take_one` asks.
    guard(|| unsafe { events()?.take_one(ptr, capacity) })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn tarve_seam_poll_events(ptr: *mut u8, capacity: u32) -> i32 {
    // SAFETY: the caller's buffer, as `take_batch` asks.
    guard(|| unsafe { events()?.take_batch(ptr, capacity) })
}
