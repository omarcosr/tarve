use super::payload::{CopyData, WM_COPYDATA};
use super::tests::options;
use super::*;
use std::hint::black_box;
use windows_sys::Win32::UI::WindowsAndMessaging::{SendMessageW, WM_APP};

#[test]
#[ignore = "benchmark"]
#[expect(clippy::print_stdout, reason = "benchmark: its output is the result")]
fn bench_message_window() {
    let mut table = tree::Replies::default();
    table.set(1, WM_COPYDATA, None, Some(0));
    table.set(1, WM_COPYDATA, Some(tree::Key::CopyData(1)), Some(1));
    table.set(1, WM_APP, Some(tree::Key::WParam(4)), Some(3));
    let bytes = [1u8, 0, 0, 0, 2, 0, 0, 0];
    let copy = CopyData {
        data: 3,
        length: 8,
        bytes: bytes.as_ptr(),
    };
    let n = 20_000_000usize;
    for _ in 0..5 {
        let start = Instant::now();
        let mut sum = 0isize;
        for i in 0..n {
            // SAFETY: a COPYDATASTRUCT alive during the call.
            sum += unsafe {
                black_box(&table).get(
                    1,
                    WM_COPYDATA,
                    0,
                    black_box(&copy as *const CopyData as isize),
                )
            }
            .unwrap_or(0);
            sum += unsafe { black_box(&table).get(1, WM_APP, black_box(i & 7), 0) }.unwrap_or(0);
        }
        println!(
            "BENCH get: {:.2} ns per pair ({sum})",
            start.elapsed().as_nanos() as f64 / n as f64
        );
    }
    let _turn = threadsafe::test_turn();
    let callback = threadsafe::create(8190, 0, u32::MAX, 0).unwrap();
    let id = open(
        options(serde_json::json!({
            "messageOnly": true,
            "waitReplies": [WM_APP + 2],
            "replyTimeout": 5000,
        })),
        callback,
    )
    .unwrap();
    let described: serde_json::Value = serde_json::from_str(&info(id).unwrap()).unwrap();
    let hwnd = described["hwnd"].as_str().unwrap().parse::<u64>().unwrap() as usize;
    let rounds = 20_000usize;
    let stop = Arc::new(AtomicBool::new(false));
    let replier_stop = Arc::clone(&stop);
    let replier = std::thread::spawn(move || {
        let mut out = vec![0u8; 64 * 1024];
        let mut answered = 0usize;
        while !replier_stop.load(Ordering::Relaxed) {
            let written = threadsafe::poll(&mut out).unwrap();
            let mut at = 0;
            while at < written {
                let len = u32::from_le_bytes(out[at + 4..at + 8].try_into().unwrap()) as usize;
                let start = at + 8 + 4 * 8;
                let sequence = u64::from_le_bytes(out[start..start + 8].try_into().unwrap());
                if sequence != 0 {
                    reply(id, sequence, 7);
                    answered += 1;
                }
                at += threadsafe::RECORD_HEADER + len;
            }
            std::hint::spin_loop();
        }
        answered
    });
    for _ in 0..5 {
        let start = Instant::now();
        for _ in 0..rounds {
            // SAFETY: the window of this test.
            let answer = unsafe { SendMessageW(hwnd as HWND, WM_APP + 2, 0, 0) };
            assert_eq!(answer, 7);
        }
        println!(
            "BENCH waitReplies round trip: {:.2} us",
            start.elapsed().as_nanos() as f64 / rounds as f64 / 1000.0
        );
    }
    stop.store(true, Ordering::Relaxed);
    let answered = replier.join().unwrap();
    assert_eq!(answered, rounds * 5);
    assert!(close(id));
    threadsafe::close(callback);
}
