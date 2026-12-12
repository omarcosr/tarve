//! What `tarve_poll_event` copies out: JSON for a host that did not ask for records (Go, the C
//! ABI), and for the JS bridge (`binaryEvents`) the frequent events as records, the rest JSON,
//! in batches (`tarve_poll_events`).
use super::{Events, batch_events};
use crate::event::{Event, Frequent, Records};

const CLOSED: &[u8] = br#"{"type":"closed"}"#;

/// What `take_batch` returns for `capacity` bytes, and the batch it wrote.
fn take_batch(queue: &Events, capacity: usize) -> (i32, Vec<u8>) {
    let mut out = vec![0xaa; capacity];
    // SAFETY: `out` is writable for `capacity` bytes.
    let result = unsafe { queue.take_batch(out.as_mut_ptr(), capacity as u32) }.unwrap();
    out.truncate(result.max(0) as usize);
    (result, out)
}

/// An event in a batch: its length (u32 LE), 1 when it emptied the queue (u32 LE), the event,
/// zeros to a multiple of 8.
fn entry(event: &[u8], emptied: bool) -> Vec<u8> {
    let mut entry = u32::try_from(event.len()).unwrap().to_le_bytes().to_vec();
    entry.extend(u32::from(emptied).to_le_bytes());
    entry.extend(event);
    entry.resize(8 + event.len().next_multiple_of(8), 0);
    entry
}

#[test]
fn a_batch_takes_the_queued_events_that_fit_in_order_and_leaves_the_rest() {
    let queue = Events::new(true).expect("wake pipe");
    let moved = Frequent::PointerMove {
        id: "canvas".into(),
        x: 1.5,
        y: 2.0,
    };
    let mut records = Records::default();
    let (first, again) = (records.write(&moved, None), records.write(&moved, None));
    queue.push(moved.clone());
    queue.push(serde_json::json!({"type":"closed"}));
    queue.push(moved);
    let (first_entry, closed_entry) = (entry(&first, false), entry(CLOSED, false));
    let again_entry = entry(&again, true);
    // Room for two, and some of the third.
    let room = first_entry.len() + closed_entry.len() + again_entry.len() - 1;
    let (written, batch) = take_batch(&queue, room);
    assert_eq!(batch, [first_entry, closed_entry].concat());
    assert_eq!(written as usize, batch.len());
    assert_eq!(
        batch_events(&batch).collect::<Vec<_>>(),
        [&first[..], CLOSED]
    );
    // The third asks for its room and stays queued until it gets it; taking it empties the queue.
    assert_eq!(take_batch(&queue, 8).0, -(again_entry.len() as i32));
    assert_eq!(take_batch(&queue, again_entry.len()).1, again_entry);
    assert_eq!(take_batch(&queue, 64), (0, vec![]));
}

/// The golden records (tests/fixtures/events/golden.binary.events) and the app's closed, as one
/// batch: what bridge/events.test.ts reads.
#[test]
fn the_golden_batch_is_what_native_copies_out() {
    let fixtures =
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../tests/fixtures/events");
    let queue = Events::new(true).expect("wake pipe");
    let golden = std::fs::read(fixtures.join("golden.binary.events")).unwrap();
    let mut records = &golden[..];
    let mut expected = vec![];
    while let Some((length, rest)) = records.split_first_chunk::<4>() {
        let (record, rest) = rest.split_at(u32::from_le_bytes(*length) as usize);
        queue
            .queue
            .lock()
            .unwrap()
            .events
            .push_back((std::time::Instant::now(), record.to_vec()));
        expected.push(record);
        records = rest;
    }
    queue.push(serde_json::json!({"type":"closed"}));
    expected.push(CLOSED);
    let (_, batch) = take_batch(&queue, 64 * 1024);
    assert_eq!(batch_events(&batch).collect::<Vec<_>>(), expected);
    let path = fixtures.join("golden.batch.events");
    if std::env::var("TARVE_EVENT_FIXTURES").is_ok_and(|value| value == "write") {
        std::fs::write(&path, &batch).unwrap();
    }
    assert!(
        std::fs::read(&path).is_ok_and(|committed| committed == batch),
        "{} is not what native writes: set TARVE_EVENT_FIXTURES=write and run this test",
        path.display()
    );
}

fn queued(records: bool, events: Vec<Event>) -> Vec<Vec<u8>> {
    let queue = Events::new(records).expect("wake pipe");
    for event in events {
        queue.push(event);
    }
    let queued = queue.queue.lock().unwrap();
    queued
        .events
        .iter()
        .map(|(_, bytes)| bytes.clone())
        .collect()
}

#[test]
fn only_a_host_that_asked_gets_records_and_closed_stays_json() {
    let moved = Frequent::PointerMove {
        id: "canvas".into(),
        x: 1.5,
        y: 2.0,
    };
    let events = || {
        vec![
            Event::from(moved.clone()),
            serde_json::json!({"type":"closed"}).into(),
        ]
    };
    assert_eq!(
        queued(false, events()),
        [
            br#"{"id":"canvas","type":"pointerMove","x":1.5,"y":2.0}"#.to_vec(),
            br#"{"type":"closed"}"#.to_vec(),
        ]
    );
    assert_eq!(
        queued(true, events()),
        [
            Records::default().write(&moved, None),
            br#"{"type":"closed"}"#.to_vec(),
        ]
    );
}
