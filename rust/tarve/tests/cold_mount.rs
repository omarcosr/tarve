//! MEASUREMENT (ignored: run by hand): the first screen's very first mount in a fresh process, every
//! cache cold, as when an app opens its first window: one mount a process. Prints
//! `COLD\t<step>\t<cycles>\t<allocations>` for the app's start (an empty column), the first screen's
//! build and its flush: this thread's cycles, allocations counted over mimalloc. With `COLD_STEP`
//! set, `OutputDebugStringA` marks the build and flush (`STEP-START`, `STEP-END`) for an instruction
//! counter stepping this thread.
//!
//! `cargo test --release -p tarve --no-default-features --features testing --test cold_mount -- --ignored --nocapture first_screen_cold`
#![cfg(all(feature = "testing", not(feature = "mimalloc")))]
#![allow(non_snake_case)]

use std::alloc::{GlobalAlloc, Layout};
use std::cell::Cell;
use std::rc::Rc;
use tarve::prelude::*;
use tarve::testing::Headless;

thread_local! {
    static ALLOCS: Cell<u64> = const { Cell::new(0) };
}

struct Counting;

// SAFETY: each call forwards to mimalloc with the caller's own arguments.
unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        let _ = ALLOCS.try_with(|allocs| allocs.set(allocs.get() + 1));
        unsafe { mimalloc::MiMalloc.alloc(layout) }
    }
    unsafe fn alloc_zeroed(&self, layout: Layout) -> *mut u8 {
        let _ = ALLOCS.try_with(|allocs| allocs.set(allocs.get() + 1));
        unsafe { mimalloc::MiMalloc.alloc_zeroed(layout) }
    }
    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        unsafe { mimalloc::MiMalloc.dealloc(ptr, layout) }
    }
    unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, size: usize) -> *mut u8 {
        let _ = ALLOCS.try_with(|allocs| allocs.set(allocs.get() + 1));
        unsafe { mimalloc::MiMalloc.realloc(ptr, layout, size) }
    }
}

#[global_allocator]
static GLOBAL: Counting = Counting;

unsafe extern "system" {
    fn GetCurrentThread() -> *mut std::ffi::c_void;
    fn QueryThreadCycleTime(thread: *mut std::ffi::c_void, cycles: *mut u64) -> i32;
    fn OutputDebugStringA(text: *const u8);
}

fn cycles() -> u64 {
    let mut cycles = 0;
    // SAFETY: the current thread's pseudo handle, and a u64 to write.
    unsafe { QueryThreadCycleTime(GetCurrentThread(), &mut cycles) };
    cycles
}

/// This thread's cycles and allocations over `f`.
fn spend<R>(f: impl FnOnce() -> R) -> (R, u64, u64) {
    let (allocs, start) = (ALLOCS.with(Cell::get), cycles());
    let result = f();
    let spent = cycles() - start;
    (result, spent, ALLOCS.with(Cell::get) - allocs)
}

/// Tells an instruction counter stepping this thread where to start or stop (`text` ends in NUL).
fn mark(on: bool, text: &[u8]) {
    if on {
        // SAFETY: a NUL-terminated string.
        unsafe { OutputDebugStringA(text.as_ptr()) };
    }
}

#[test]
#[ignore = "a measurement: see the module's doc"]
fn first_screen_cold() {
    let marks = std::env::var_os("COLD_STEP").is_some();
    let slot: Rc<Cell<Option<Signal<bool>>>> = Rc::default();
    let shared = slot.clone();
    let (mut app, start, start_allocs) = spend(|| {
        Headless::new(
            move || {
                let shown = signal(false);
                shared.set(Some(shown));
                view! { <Column>{move || shown.get().then(first_screen)}</Column> }
            },
            None,
        )
    });
    let shown = slot.get().expect("the view ran");
    mark(marks, b"STEP-START\0");
    let ((), build, build_allocs) = spend(|| shown.set(true));
    let (_, flush, flush_allocs) = spend(|| app.flush_now());
    mark(marks, b"STEP-END\0");
    // The harness's `test … ` is still on its line.
    println!();
    println!("COLD\tstart\t{start}\t{start_allocs}");
    println!("COLD\tbuild\t{build}\t{build_allocs}");
    println!("COLD\tflush\t{flush}\t{flush_allocs}");
    println!(
        "COLD\tmount\t{}\t{}",
        build + flush,
        build_allocs + flush_allocs
    );
}

/// A first screen: 145 elements, each from a call site of its own, mounted once (as
/// tests/mount_cost.rs has it).
fn first_screen() -> Node {
    view! {
        <Column gap={4}>
                <Row gap={8}><Text>"Label 0"</Text><Button size="sm">"Edit 0"</Button></Row>
                <Column style={{ padding: 8 }}><Text style={{ fontSize: 13 }}>"Title 1"</Text><Text>"Description of item 1"</Text></Column>
                <View style={{ height: 1, background: "#e5e5e5" }} />
                <Row><Checkbox checked={false} label="Option 3" /><Switch checked={true} label="Toggle 3" /></Row>
                <div style={{ padding: 4 }}><p>"Paragraph 4"</p><span>"note 4"</span></div>
                <Column><h2>"Heading 5"</h2><li>"Point 5"</li></Column>
                <Input value="value 6" />
                <Button variant="outline">"Action 7"</Button>
                <Row gap={8}><Text>"Label 8"</Text><Button size="sm">"Edit 8"</Button></Row>
                <Column style={{ padding: 8 }}><Text style={{ fontSize: 13 }}>"Title 9"</Text><Text>"Description of item 9"</Text></Column>
                <View style={{ height: 1, background: "#e5e5e5" }} />
                <Row><Checkbox checked={false} label="Option 11" /><Switch checked={true} label="Toggle 11" /></Row>
                <div style={{ padding: 4 }}><p>"Paragraph 12"</p><span>"note 12"</span></div>
                <Column><h2>"Heading 13"</h2><li>"Point 13"</li></Column>
                <Input value="value 14" />
                <Button variant="outline">"Action 15"</Button>
                <Row gap={8}><Text>"Label 16"</Text><Button size="sm">"Edit 16"</Button></Row>
                <Column style={{ padding: 8 }}><Text style={{ fontSize: 13 }}>"Title 17"</Text><Text>"Description of item 17"</Text></Column>
                <View style={{ height: 1, background: "#e5e5e5" }} />
                <Row><Checkbox checked={false} label="Option 19" /><Switch checked={true} label="Toggle 19" /></Row>
                <div style={{ padding: 4 }}><p>"Paragraph 20"</p><span>"note 20"</span></div>
                <Column><h2>"Heading 21"</h2><li>"Point 21"</li></Column>
                <Input value="value 22" />
                <Button variant="outline">"Action 23"</Button>
                <Row gap={8}><Text>"Label 24"</Text><Button size="sm">"Edit 24"</Button></Row>
                <Column style={{ padding: 8 }}><Text style={{ fontSize: 13 }}>"Title 25"</Text><Text>"Description of item 25"</Text></Column>
                <View style={{ height: 1, background: "#e5e5e5" }} />
                <Row><Checkbox checked={false} label="Option 27" /><Switch checked={true} label="Toggle 27" /></Row>
                <div style={{ padding: 4 }}><p>"Paragraph 28"</p><span>"note 28"</span></div>
                <Column><h2>"Heading 29"</h2><li>"Point 29"</li></Column>
                <Input value="value 30" />
                <Button variant="outline">"Action 31"</Button>
                <Row gap={8}><Text>"Label 32"</Text><Button size="sm">"Edit 32"</Button></Row>
                <Column style={{ padding: 8 }}><Text style={{ fontSize: 13 }}>"Title 33"</Text><Text>"Description of item 33"</Text></Column>
                <View style={{ height: 1, background: "#e5e5e5" }} />
                <Row><Checkbox checked={false} label="Option 35" /><Switch checked={true} label="Toggle 35" /></Row>
                <div style={{ padding: 4 }}><p>"Paragraph 36"</p><span>"note 36"</span></div>
                <Column><h2>"Heading 37"</h2><li>"Point 37"</li></Column>
                <Input value="value 38" />
                <Button variant="outline">"Action 39"</Button>
                <Row gap={8}><Text>"Label 40"</Text><Button size="sm">"Edit 40"</Button></Row>
                <Column style={{ padding: 8 }}><Text style={{ fontSize: 13 }}>"Title 41"</Text><Text>"Description of item 41"</Text></Column>
                <View style={{ height: 1, background: "#e5e5e5" }} />
                <Row><Checkbox checked={false} label="Option 43" /><Switch checked={true} label="Toggle 43" /></Row>
                <div style={{ padding: 4 }}><p>"Paragraph 44"</p><span>"note 44"</span></div>
                <Column><h2>"Heading 45"</h2><li>"Point 45"</li></Column>
                <Input value="value 46" />
                <Button variant="outline">"Action 47"</Button>
                <Row gap={8}><Text>"Label 48"</Text><Button size="sm">"Edit 48"</Button></Row>
                <Column style={{ padding: 8 }}><Text style={{ fontSize: 13 }}>"Title 49"</Text><Text>"Description of item 49"</Text></Column>
                <View style={{ height: 1, background: "#e5e5e5" }} />
                <Row><Checkbox checked={false} label="Option 51" /><Switch checked={true} label="Toggle 51" /></Row>
                <div style={{ padding: 4 }}><p>"Paragraph 52"</p><span>"note 52"</span></div>
                <Column><h2>"Heading 53"</h2><li>"Point 53"</li></Column>
                <Input value="value 54" />
                <Button variant="outline">"Action 55"</Button>
                <Row gap={8}><Text>"Label 56"</Text><Button size="sm">"Edit 56"</Button></Row>
                <Column style={{ padding: 8 }}><Text style={{ fontSize: 13 }}>"Title 57"</Text><Text>"Description of item 57"</Text></Column>
                <View style={{ height: 1, background: "#e5e5e5" }} />
                <Row><Checkbox checked={false} label="Option 59" /><Switch checked={true} label="Toggle 59" /></Row>
                <div style={{ padding: 4 }}><p>"Paragraph 60"</p><span>"note 60"</span></div>
                <Column><h2>"Heading 61"</h2><li>"Point 61"</li></Column>
                <Input value="value 62" />
                <Button variant="outline">"Action 63"</Button>
        </Column>
    }
    .into_node()
}
