//! The scenes of bench/rust-native, measured from outside the process the same way for every app.
//! Every version draws the same window (1024x760 logical px, white): a 48x48 marker at the client's
//! top-left, magenta from the first frame on (keyed: green/blue, flipped by each operation in the
//! same update), buttons 120x32 at x = 64, 192, 320 and y = 8, and from y = 48 rows 36 px tall whose
//! text starts at x = 0 ("Record {i}: native layout and text", an "Open" button at the right edge).
//!
//! - counter: "Count: 0" under an Increment button. First frame, memory, idle.
//! - list: 2,000 rows in a scroll area, under an Update button. First frame, memory, idle.
//! - update: the list; a click on Update changes one value that only row 1's text reads. Click ->
//!   row 1's pixels change on screen; CPU from the click until the gap after it ends (longer than
//!   the double-click time: `gap_after_click`).
//! - keyed: a keyed list of 2,000 rows; Replace (2,000 new keys), Reverse, Append (1,000 rows).
//!   Click -> the marker flips on screen; CPU from the click until the gap after it ends. Each cycle
//!   ends with an unmeasured Replace, so every measured operation starts from 2,000 rows.
//! - virtual: a virtual list of 100,000 rows. Wheel notch from rest -> the list's pixels change;
//!   CPU over a stream of notches at 60 Hz.
//!
//! Every scene: first frame = launch until the marker shows magenta and row 0's text is drawn;
//! memory 3 s later; at the end WM_CLOSE, and whether the process then ends by itself.
//! FIRST_FRAME=1 stops after the first frame (run.ts's cold starts). Clicks are posted to the window (the cursor moves over the
//! point first, as frameworks read it): the window is not activated and keeps no focus. Wheel
//! notches are real input (SendInput), which Windows sends to the window under the cursor. An
//! input during which something else moved the pointer off its point is disturbed (`Watch`): not
//! measured, not lost, counted in `disturbed` (run.ts repeats the run). Lost and disturbed inputs
//! are recorded under `diag` (`diag.rs`; DIAG=1 also the first input that arrived).
use super::diag;
use super::{cpu_pct, find_window, grab, idle_json, kill, marker, on_top, origin, r1, region_hash, save_shot, scale, snapshot, system_times, tree, wheel};
use serde_json::{json, Value};
use std::collections::HashMap;
use std::io::{BufRead, BufReader, Write};
use std::os::windows::process::CommandExt;
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::mpsc::{self, Receiver};
use std::thread::sleep;
use std::time::{Duration, Instant};
use windows_sys::Win32::Foundation::{CloseHandle, FILETIME, HWND, POINT, RECT};
use windows_sys::Win32::System::Diagnostics::ToolHelp::{CreateToolhelp32Snapshot, Process32FirstW, Process32NextW, PROCESSENTRY32W, TH32CS_SNAPPROCESS};
use windows_sys::Win32::System::Threading::{GetActiveProcessorCount, GetProcessTimes, OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION};
use windows_sys::Win32::System::WindowsProgramming::QueryProcessCycleTime;
use windows_sys::Win32::UI::HiDpi::{SetProcessDpiAwarenessContext, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{GetDoubleClickTime, GetLastInputInfo, LASTINPUTINFO};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    EnumWindows, GetAncestor, GetClientRect, GetCursorPos, GetForegroundWindow, GetWindowThreadProcessId, IsWindow, IsWindowVisible, WindowFromPoint, GA_ROOT, PostMessageW, SetCursorPos, SetWindowPos, SystemParametersInfoW, HWND_TOPMOST, SPI_GETWORKAREA, SWP_NOACTIVATE,
    SWP_NOSIZE, WM_CLOSE, WM_LBUTTONDOWN, WM_LBUTTONUP,
};

/// Client points (logical px) of the three buttons' centres.
const BUTTONS: [(f64, f64); 3] = [(124.0, 24.0), (252.0, 24.0), (380.0, 24.0)];
/// Client rectangles (x, y, width, height; logical px): row 0's text, row 1's text, the list.
const ROW0: (f64, f64, f64, f64) = (0.0, 48.0, 300.0, 36.0);
const ROW1: (f64, f64, f64, f64) = (0.0, 84.0, 600.0, 36.0);
const LIST: (f64, f64, f64, f64) = (0.0, 48.0, 600.0, 360.0);
const CREATE_NO_WINDOW: u32 = 0x0800_0000;
const MK_LBUTTON: usize = 0x0001;

pub fn main() {
    unsafe { SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) };
    let args: Vec<String> = std::env::args().skip(1).collect();
    match args.first().map(String::as_str) {
        Some("idle") => machine_idle(args.get(1).and_then(|ms| ms.parse().ok()).unwrap_or(5000)),
        Some("pointer") => pointer_still(args.get(1).and_then(|ms| ms.parse().ok()).unwrap_or(3000)),
        Some(scene @ ("counter" | "list" | "update" | "keyed" | "virtual")) if args.len() >= 2 => run(scene, &args[1], &args[2..]),
        _ => {
            eprintln!("usage: bench-native-harness <counter|list|update|keyed|virtual> <exe> [args...] | idle <ms> | pointer <ms>");
            std::process::exit(2);
        }
    }
}

fn number(name: &str, default: u64) -> u64 {
    std::env::var(name).ok().and_then(|value| value.parse().ok()).unwrap_or(default)
}

fn ms(duration: Duration) -> f64 {
    duration.as_secs_f64() * 1000.0
}

/// The app under measurement: its process, the pipe it hears "frames" on and the `@` lines it writes.
struct App {
    child: Child,
    root: u32,
    stdin: Option<ChildStdin>,
    lines: Receiver<String>,
}

impl App {
    fn fail(&mut self, why: &str) -> ! {
        kill(self.root);
        println!("{}", json!({ "error": why }));
        std::process::exit(1)
    }

    /// The window is not the one on screen at the marker: the app ended (it crashed), or something
    /// covers it.
    fn not_on_top(&mut self, before: &str) -> ! {
        match self.child.try_wait() {
            Ok(Some(status)) => self.fail(&format!("the app ended during the scene ({status})")),
            _ => self.fail(&format!("window not on top before {before}")),
        }
    }

    /// Frames the app presented since it was last asked (its own count: `@frames <n>`); `None`
    /// when it keeps none or does not answer within 3 s.
    fn frames(&mut self) -> Option<u64> {
        let stdin = self.stdin.as_mut()?;
        while self.lines.try_recv().is_ok() {}
        writeln!(stdin, "frames").ok()?;
        stdin.flush().ok()?;
        let deadline = Instant::now() + Duration::from_secs(3);
        loop {
            let line = self.lines.recv_timeout(deadline.checked_duration_since(Instant::now())?).ok()?;
            if let Some(count) = line.strip_prefix("@frames ") {
                return count.trim().parse().ok();
            }
        }
    }

    /// WM_CLOSE, then up to 5 s for the process to end by itself (else it is killed): (ms, by itself).
    fn close(&mut self, hwnd: HWND) -> (f64, bool) {
        let started = Instant::now();
        unsafe { PostMessageW(hwnd, WM_CLOSE, 0, 0) };
        loop {
            if let Ok(Some(_)) = self.child.try_wait() {
                return (ms(started.elapsed()), true);
            }
            if started.elapsed() > Duration::from_secs(5) {
                kill(self.root);
                let _ = self.child.wait();
                return (ms(started.elapsed()), false);
            }
            sleep(Duration::from_millis(2));
        }
    }
}

/// CPU time (ms, GetProcessTimes: clock-tick resolution) and CPU cycles (QueryProcessCycleTime:
/// exact) of the whole process tree.
fn cpu(root: u32) -> (f64, u64) {
    let (mut time, mut cycles) = (0.0, 0u64);
    for (pid, _) in tree(root) {
        unsafe {
            let handle = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
            if handle.is_null() {
                continue;
            }
            let (mut c, mut x, mut k, mut u): (FILETIME, FILETIME, FILETIME, FILETIME) = std::mem::zeroed();
            if GetProcessTimes(handle, &mut c, &mut x, &mut k, &mut u) != 0 {
                let t = |f: FILETIME| ((f.dwHighDateTime as u64) << 32 | f.dwLowDateTime as u64) as f64 / 10_000.0;
                time += t(k) + t(u);
            }
            let mut count = 0u64;
            if QueryProcessCycleTime(handle, &mut count) != 0 {
                cycles += count;
            }
            CloseHandle(handle);
        }
    }
    (time, cycles)
}

/// Puts the app in a job that ends it (and what it started) when the meter ends, however it ends: a
/// meter that panics or is killed leaves no window open. The handle stays open for the meter's life.
fn end_with_meter(child: &Child) {
    use std::os::windows::io::AsRawHandle;
    use windows_sys::Win32::System::JobObjects::{
        AssignProcessToJobObject, CreateJobObjectW, JobObjectExtendedLimitInformation, SetInformationJobObject, JOBOBJECT_EXTENDED_LIMIT_INFORMATION,
        JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
    };
    unsafe {
        let job = CreateJobObjectW(std::ptr::null(), std::ptr::null());
        if job.is_null() {
            return;
        }
        let mut limits: JOBOBJECT_EXTENDED_LIMIT_INFORMATION = std::mem::zeroed();
        limits.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
        SetInformationJobObject(job, JobObjectExtendedLimitInformation, &limits as *const _ as *const _, std::mem::size_of_val(&limits) as u32);
        AssignProcessToJobObject(job, child.as_raw_handle() as _);
    }
}

/// The wait after each measured click (GAP_MS, else at least `least` ms): longer than the system's
/// double-click time, so that every click is a single click and the next one is not its second.
fn gap_after_click(least: u64) -> Duration {
    let double_click = u64::from(unsafe { GetDoubleClickTime() });
    Duration::from_millis(number("GAP_MS", least.max(double_click + 100)))
}

/// The tick of the last keyboard or mouse input to the session.
fn last_input() -> u32 {
    let mut info = LASTINPUTINFO { cbSize: std::mem::size_of::<LASTINPUTINFO>() as u32, dwTime: 0 };
    unsafe { GetLastInputInfo(&mut info) };
    info.dwTime
}

fn hash(hwnd: HWND, (x, y, w, h): (f64, f64, f64, f64)) -> u64 {
    region_hash(hwnd, x, y, w, h)
}

/// Whether a client rectangle holds text: at least 20 dark pixels on the white page.
fn inked(hwnd: HWND, (x, y, w, h): (f64, f64, f64, f64)) -> bool {
    let s = scale(hwnd);
    let (ox, oy) = origin(hwnd);
    let pixels = grab(ox + (x * s) as i32, oy + (y * s) as i32, (w * s) as i32, (h * s) as i32);
    pixels.chunks_exact(4).filter(|p| u32::from(p[0]) + u32::from(p[1]) + u32::from(p[2]) < 3 * 140).count() >= 20
}

thread_local! {
    /// Whether the window was the one under the last click's point (else the system's mouse
    /// tracking sends it a leave, and some frameworks drop the click).
    static LAST_TARGET: std::cell::Cell<bool> = const { std::cell::Cell::new(true) };
    static LAST_CLICK: std::cell::RefCell<Value> = const { std::cell::RefCell::new(Value::Null) };
}

/// The top-level window under a screen point.
fn owner_at(x: i32, y: i32) -> HWND {
    unsafe { GetAncestor(WindowFromPoint(POINT { x, y }), GA_ROOT) }
}

/// Where the pointer is (physical screen px).
fn pointer() -> (i32, i32) {
    let mut p = POINT { x: 0, y: 0 };
    unsafe { GetCursorPos(&mut p) };
    (p.x, p.y)
}

/// Samples the pointer every 2 ms for `total_ms` and prints whether it moved: nothing of the
/// meter's runs meanwhile, so a move is someone else's. First it puts the pointer where it is: with
/// a window of a process with higher rights in front (Task Manager run as administrator), Windows
/// drops this process's input (UIPI), so the meter could neither place the pointer nor turn the wheel.
fn pointer_still(total_ms: u64) {
    let input0 = last_input();
    let first = pointer();
    let movable = diag::posted(unsafe { SetCursorPos(first.0, first.1) });
    let foreground = diag::brief(unsafe { GetForegroundWindow() });
    let (mut last, mut moves) = (first, 0u32);
    let end = Instant::now() + Duration::from_millis(total_ms);
    while Instant::now() < end {
        sleep(Duration::from_millis(2));
        let now = pointer();
        if now != last {
            moves += 1;
            last = now;
        }
    }
    println!(
        "{}",
        json!({
            "ms": total_ms, "movable": movable == json!(true), "setCursorPos": movable, "foreground": foreground,
            "moved": moves > 0, "moves": moves, "from": [first.0, first.1], "to": [last.0, last.1], "userInput": last_input() != input0,
        })
    );
}

/// Watches that the pointer stays at an input's point from when the meter put it there until the
/// input's change shows (or its wait ends). Tarve hit-tests a press and a release where the pointer
/// is when it handles them, not at the message's point, so an input during which something else
/// moved the pointer may land elsewhere: it is disturbed, neither measured nor counted as lost.
struct Watch {
    at: (i32, i32),
    from: Instant,
    /// Where the pointer was first seen off the point, and when (ms after it was put there).
    off: Option<(i32, i32, f64)>,
    /// Then: the window under the pointer and the foreground window (whose they are).
    then: Value,
}

impl Watch {
    fn new(at: (i32, i32)) -> Self {
        let mut watch = Self { at, from: Instant::now(), off: None, then: Value::Null };
        watch.check();
        watch
    }

    fn check(&mut self) {
        if self.off.is_none() {
            let now = pointer();
            if now != self.at {
                self.off = Some((now.0, now.1, r2(ms(self.from.elapsed()))));
                let under = owner_at(now.0, now.1);
                self.then = json!({ "under": diag::brief(under), "foreground": diag::brief(unsafe { GetForegroundWindow() }) });
            }
        }
    }

    /// Sleeps, checking the pointer every millisecond.
    fn sleep(&mut self, duration: Duration) {
        let end = Instant::now() + duration;
        loop {
            self.check();
            let Some(left) = end.checked_duration_since(Instant::now()) else { break };
            sleep(left.min(Duration::from_millis(1)));
        }
    }

    fn json(&self) -> Value {
        self.off.map_or(Value::Null, |(x, y, ms)| json!({ "at": [self.at.0, self.at.1], "pointer": [x, y], "afterMs": ms, "then": self.then }))
    }
}

/// A left click at a client point (logical px), posted to the window so that it is not activated:
/// the pointer moved there (SetCursorPos: Windows sends the window a real move), the press
/// `HOVER_MS` later (default 100), then the release `PRESS_MS` later (default 40, as a quick real
/// click). No move is posted: an app handles posted messages before input, so a posted move came
/// before the real one, winit's TrackMouseEvent then saw the pointer still outside and sent a leave,
/// and the real move at the same point brought no new position (egui then had no pointer and dropped
/// the click). Returns when the release was posted (every version acts on the release, so latency
/// counts from there), and the watch on the pointer since it was moved.
fn post_click(hwnd: HWND, (cx, cy): (f64, f64)) -> (Instant, Watch) {
    let s = scale(hwnd);
    let (ox, oy) = origin(hwnd);
    let (x, y) = ((cx * s) as i32, (cy * s) as i32);
    let at = (ox + x, oy + y);
    LAST_TARGET.with(|cell| cell.set(owner_at(at.0, at.1) == hwnd));
    let point = ((y as u32 & 0xffff) << 16 | (x as u32 & 0xffff)) as isize;
    let set = diag::posted(unsafe { SetCursorPos(at.0, at.1) });
    let mut watch = Watch::new(at);
    // The pointer rests on the button before the press, as a user's does.
    watch.sleep(Duration::from_millis(number("HOVER_MS", 100)));
    let pressing = diag::state(hwnd, at);
    let down = diag::posted(unsafe { PostMessageW(hwnd, WM_LBUTTONDOWN, MK_LBUTTON, point) });
    watch.sleep(Duration::from_millis(number("PRESS_MS", 40)));
    let up = diag::posted(unsafe { PostMessageW(hwnd, WM_LBUTTONUP, 0, point) });
    let released = Instant::now();
    LAST_CLICK.with(|cell| *cell.borrow_mut() = json!({ "setCursorPos": set, "posted": { "down": down, "up": up }, "atPress": pressing }));
    (released, watch)
}

/// The click `post_click` sent last, and the state at its press.
fn last_click() -> Value {
    LAST_CLICK.with(|cell| cell.borrow().clone())
}

/// One input's record for `diag::Log`: how it was sent, the state now, whether the app's thread
/// answers, and the frames it presented since the meter last asked.
fn input_record(app: &mut App, hwnd: HWND, kind: &str, index: u64, lost: bool, sent: Value, at: (i32, i32)) -> Value {
    json!({
        "input": kind, "index": index, "lost": lost, "sent": sent,
        "after": diag::state(hwnd, at), "responsive": diag::responsive(hwnd), "framesSinceAsked": app.frames(),
    })
}

/// Screen point of a client point (logical px).
fn screen_point(hwnd: HWND, (cx, cy): (f64, f64)) -> (i32, i32) {
    let s = scale(hwnd);
    let (ox, oy) = origin(hwnd);
    (ox + (cx * s) as i32, oy + (cy * s) as i32)
}

/// Every top-level window of the process tree, whatever its size (the meter picks the largest
/// visible one).
fn app_windows(root: u32) -> Vec<Value> {
    struct Found(std::collections::HashSet<u32>, Vec<HWND>);
    unsafe extern "system" fn each(hwnd: HWND, lp: isize) -> i32 {
        let found = &mut *(lp as *mut Found);
        let mut pid = 0u32;
        GetWindowThreadProcessId(hwnd, &mut pid);
        if found.0.contains(&pid) {
            found.1.push(hwnd);
        }
        1
    }
    let mut found = Found(tree(root).into_iter().map(|p| p.0).collect(), Vec::new());
    unsafe { EnumWindows(Some(each), &mut found as *mut Found as isize) };
    found.1.into_iter().filter(|&h| unsafe { IsWindowVisible(h) } != 0).map(diag::window).collect()
}

/// Polls `done` until it holds (the time since `from`) or `timeout` passes (`None`).
fn wait_for(from: Instant, timeout: Duration, mut done: impl FnMut() -> bool) -> Option<Duration> {
    loop {
        if done() {
            return Some(from.elapsed());
        }
        if from.elapsed() > timeout {
            return None;
        }
    }
}

/// Waits until a region stops changing for `still` (at most `timeout`).
fn settle(hwnd: HWND, region: (f64, f64, f64, f64), still: Duration, timeout: Duration) {
    let started = Instant::now();
    let mut last = hash(hwnd, region);
    let mut since = Instant::now();
    while since.elapsed() < still && started.elapsed() < timeout {
        sleep(Duration::from_millis(8));
        let now = hash(hwnd, region);
        if now != last {
            last = now;
            since = Instant::now();
        }
    }
}

/// Nearest-rank median, 95th percentile and max of latencies (ms), with the misses.
fn latency(mut values: Vec<f64>, misses: u32) -> Value {
    values.sort_by(f64::total_cmp);
    let pick = |q: f64| values.get(((values.len() as f64 - 1.0) * q).round() as usize).copied().map(r2);
    json!({ "p50": pick(0.5), "p95": pick(0.95), "max": pick(1.0), "n": values.len(), "misses": misses })
}

/// Median and mean of per-operation CPU cycles (millions).
fn cycles(mut values: Vec<f64>) -> Value {
    let mean = if values.is_empty() { None } else { Some(r2(values.iter().sum::<f64>() / values.len() as f64)) };
    values.sort_by(f64::total_cmp);
    json!({ "p50": values.get(values.len().saturating_sub(1) / 2).copied().map(r2), "mean": mean })
}

fn r2(value: f64) -> f64 {
    (value * 100.0).round() / 100.0
}

/// On top, in the work area's top-left corner, not activated (as bench/frameworks/harness does).
fn place(hwnd: HWND) {
    unsafe {
        let mut area: RECT = std::mem::zeroed();
        SystemParametersInfoW(SPI_GETWORKAREA, 0, &mut area as *mut RECT as *mut _, 0);
        SetWindowPos(hwnd, HWND_TOPMOST, area.left, area.top, 0, 0, SWP_NOSIZE | SWP_NOACTIVATE);
    }
}

fn run(scene: &str, exe: &str, args: &[String]) {
    let first_only = std::env::var("FIRST_FRAME").as_deref() == Ok("1");
    // The app answers "frames" on stdin (all but Dioxus): idle frames, and frames after a lost input.
    let answers_frames = !first_only && std::env::var("FRAMES").as_deref() != Ok("0");
    let counts_frames = answers_frames && matches!(scene, "counter" | "list");
    let shot = std::env::var("SHOT").ok();
    let t0 = Instant::now();
    let mut child = match Command::new(exe)
        .args(args)
        .env("SCENE", scene)
        .stdin(if answers_frames { Stdio::piped() } else { Stdio::null() })
        .stdout(Stdio::piped())
        // STDERR=path keeps the app's stderr.
        .stderr(std::env::var("STDERR").ok().and_then(|path| std::fs::File::create(path).ok()).map_or(Stdio::null(), Stdio::from))
        .creation_flags(CREATE_NO_WINDOW)
        .spawn()
    {
        Ok(child) => child,
        Err(error) => {
            println!("{}", json!({ "error": format!("spawn {exe}: {error}") }));
            std::process::exit(1);
        }
    };
    let root = child.id();
    end_with_meter(&child);
    let stdin = child.stdin.take();
    let stdout = child.stdout.take().expect("piped stdout");
    let (sender, lines) = mpsc::channel();
    // Drains the app's stdout (a full pipe would block it) and keeps its `@` lines.
    std::thread::spawn(move || {
        for line in BufReader::new(stdout).lines().map_while(Result::ok) {
            if line.starts_with('@') && sender.send(line).is_err() {
                break;
            }
        }
    });
    let mut app = App { child, root, stdin, lines };

    let mut first_window = None;
    let mut window: Option<HWND> = None;
    let hwnd = loop {
        if t0.elapsed() > Duration::from_secs(60) {
            app.fail("no first frame within 60 s");
        }
        if window.is_some_and(|hwnd| unsafe { IsWindow(hwnd) } == 0) {
            window = None;
        }
        if window.is_none() {
            window = find_window(root);
            if let (Some(hwnd), None) = (window, first_window) {
                first_window = Some(t0.elapsed());
                place(hwnd);
            }
        }
        if let Some(hwnd) = window {
            if marker(hwnd) == 'm' && inked(hwnd, ROW0) {
                break hwnd;
            }
        }
        sleep(Duration::from_millis(1));
    };
    let first_frame = t0.elapsed();
    let mut rc: RECT = unsafe { std::mem::zeroed() };
    unsafe { GetClientRect(hwnd, &mut rc) };
    let s = scale(hwnd);
    let (cw, ch) = (f64::from(rc.right) / s, f64::from(rc.bottom) / s);
    let mut out = json!({
        "scene": scene,
        "firstFrameOnly": first_only,
        "firstWindowMs": first_window.map(|d| r2(ms(d))),
        "firstFrameMs": r2(ms(first_frame)),
        "client": [cw.round(), ch.round()],
        "scale": s,
    });
    if first_only {
        let (close_ms, closed) = app.close(hwnd);
        out["closeMs"] = json!(r2(close_ms));
        out["closedByItself"] = json!(closed);
        println!("{out}");
        return;
    }
    sleep(Duration::from_secs(3));
    let save = |name: &str| {
        if let Some(prefix) = &shot {
            save_shot(hwnd, &format!("{prefix}-{name}.bmp"));
        }
    };
    save("start");
    out["memory"] = idle_json(&snapshot(root));
    let mut cursor = POINT { x: 0, y: 0 };
    unsafe { GetCursorPos(&mut cursor) };
    let (sys0, app0) = (system_times(), cpu(root).0);
    let scene_input = last_input();
    let mut inputs = diag::Log::new();
    if answers_frames && !counts_frames {
        app.frames();
    }
    match scene {
        "counter" | "list" => {
            if counts_frames {
                app.frames();
                sleep(Duration::from_millis(200));
            }
            let idle_s = number("IDLE_S", 10);
            let input0 = last_input();
            let a = snapshot(root);
            let c0 = cpu(root).1;
            sleep(Duration::from_secs(idle_s));
            let b = snapshot(root);
            let c1 = cpu(root).1;
            let frames = if counts_frames { app.frames() } else { None };
            out["idle"] = json!({
                "seconds": idle_s, "cpuPct": r2(cpu_pct(&a, &b)), "mcycles": r2(c1.saturating_sub(c0) as f64 / 1e6), "frames": frames,
                // Someone used the mouse or keyboard meanwhile (the harness sends none here).
                "userInput": last_input() != input0,
            });
        }
        "update" => {
            let (clicks, gap) = (number("CLICKS", 60), gap_after_click(150));
            let (mut times, mut spent, mut misses, mut cpu_ms, mut covered, mut disturbed) = (vec![], vec![], 0, 0.0, 0u32, 0u32);
            for index in 0..clicks {
                if !on_top(hwnd) {
                    app.not_on_top("clicking");
                }
                let before = hash(hwnd, ROW1);
                if inputs.detailed {
                    app.frames();
                }
                let (m0, c0) = cpu(root);
                let (started, mut watch) = post_click(hwnd, BUTTONS[0]);
                covered += u32::from(!LAST_TARGET.with(std::cell::Cell::get));
                let took = wait_for(started, Duration::from_secs(3), || {
                    watch.check();
                    hash(hwnd, ROW1) != before
                });
                let off = watch.off.is_some();
                match (off, took) {
                    (true, _) => disturbed += 1,
                    (false, Some(took)) => times.push(ms(took)),
                    (false, None) => misses += 1,
                }
                inputs.record(took.is_none() || off, || {
                    input_record(&mut app, hwnd, "click", index, took.is_none(), json!({ "click": last_click(), "pointerOff": watch.json() }), watch.at)
                });
                sleep(gap);
                let (m1, c1) = cpu(root);
                spent.push(c1.saturating_sub(c0) as f64 / 1e6);
                cpu_ms += m1 - m0;
            }
            save("updated");
            out["disturbed"] = json!(disturbed);
            out["update"] = json!({ "coveredClicks": covered, "disturbed": disturbed, "ms": latency(times, misses), "mcycles": cycles(spent), "cpuMs": r2(cpu_ms / clicks.max(1) as f64), "gapMs": ms(gap) });
        }
        "keyed" => {
            let (rounds, gap) = (number("KEYED_CYCLES", 15), gap_after_click(250));
            let operations = [("replace", 0, true), ("reverse", 1, true), ("append", 2, true), ("reset", 0, false)];
            let mut results: HashMap<&str, (Vec<f64>, Vec<f64>, u32)> = HashMap::new();
            let (mut extra, mut covered, mut disturbed) = (0, 0u32, 0u32);
            for round in 0..rounds {
                for (index, (name, button, measured)) in operations.into_iter().enumerate() {
                    let was = marker(hwnd);
                    if was == '?' {
                        app.not_on_top("clicking");
                    }
                    let want = if was == 'g' { 'b' } else { 'g' };
                    if inputs.detailed {
                        app.frames();
                    }
                    let c0 = cpu(root).1;
                    let (started, mut watch) = post_click(hwnd, BUTTONS[button]);
                    covered += u32::from(!LAST_TARGET.with(std::cell::Cell::get));
                    let took = wait_for(started, Duration::from_secs(5), || {
                        watch.check();
                        marker(hwnd) == want
                    });
                    let off = watch.off.is_some();
                    disturbed += u32::from(off);
                    let index = round * 4 + index as u64;
                    inputs.record(took.is_none() || off, || {
                        input_record(&mut app, hwnd, name, index, took.is_none(), json!({ "click": last_click(), "pointerOff": watch.json() }), watch.at)
                    });
                    sleep(gap);
                    let c1 = cpu(root).1;
                    // A marker flipped back means a second operation ran (input from someone else).
                    if took.is_some() && marker(hwnd) != want {
                        extra += 1;
                    }
                    if measured && !off {
                        let entry = results.entry(name).or_default();
                        match took {
                            Some(took) => entry.0.push(ms(took)),
                            None => entry.2 += 1,
                        }
                        entry.1.push(c1.saturating_sub(c0) as f64 / 1e6);
                    }
                    if round == 0 {
                        save(name);
                    }
                }
            }
            out["disturbed"] = json!(disturbed);
            let mut keyed = json!({ "gapMs": ms(gap), "extraFlips": extra, "coveredClicks": covered, "disturbed": disturbed });
            for (name, (times, spent, misses)) in results {
                keyed[name] = json!({ "ms": latency(times, misses), "mcycles": cycles(spent) });
            }
            out["keyed"] = keyed;
        }
        "virtual" => {
            let (lx, ly) = (cw / 2.0, 48.0 + (ch - 48.0) / 2.0);
            let (mut times, mut misses, mut disturbed) = (vec![], 0, 0u32);
            let at = screen_point(hwnd, (lx, ly));
            // One unmeasured notch: the first one also moves the pointer in (hover).
            wheel(hwnd, lx, ly, -120);
            settle(hwnd, LIST, Duration::from_millis(150), Duration::from_secs(2));
            for index in 0..number("NOTCHES_FROM_REST", 20) {
                if !on_top(hwnd) {
                    app.not_on_top("scrolling");
                }
                let before = hash(hwnd, LIST);
                let sent = json!({ "atSend": diag::state(hwnd, at) });
                if inputs.detailed {
                    app.frames();
                }
                let started = Instant::now();
                wheel(hwnd, lx, ly, -120);
                let mut watch = Watch::new(at);
                let took = wait_for(started, Duration::from_secs(1), || {
                    watch.check();
                    hash(hwnd, LIST) != before
                });
                let off = watch.off.is_some();
                match (off, took) {
                    (true, _) => disturbed += 1,
                    (false, Some(took)) => times.push(ms(took)),
                    (false, None) => misses += 1,
                }
                inputs.record(took.is_none() || off, || {
                    let sent = json!({ "atSend": sent, "pointerOff": watch.json() });
                    input_record(&mut app, hwnd, "wheel", index, took.is_none(), sent, at)
                });
                settle(hwnd, LIST, Duration::from_millis(150), Duration::from_secs(2));
            }
            let notches = number("NOTCHES", 120);
            let before = hash(hwnd, LIST);
            let a = snapshot(root);
            let c0 = cpu(root).1;
            let started = Instant::now();
            let mut watch: Option<Watch> = None;
            for i in 0..notches {
                wheel(hwnd, lx, ly, -120);
                let watch = watch.get_or_insert_with(|| Watch::new(at));
                if let Some(left) = (started + Duration::from_secs_f64((i + 1) as f64 / 60.0)).checked_duration_since(Instant::now()) {
                    watch.sleep(left);
                }
            }
            let mut watch = watch.unwrap_or_else(|| Watch::new(at));
            // Until the rows at the new offset are drawn (a list can scroll its viewport before
            // it builds the rows that show there) and nothing moves any more.
            let drawn = wait_for(Instant::now(), Duration::from_secs(10), || {
                watch.check();
                inked(hwnd, LIST)
            })
            .is_some();
            settle(hwnd, LIST, Duration::from_millis(150), Duration::from_secs(3));
            watch.check();
            inputs.record(watch.off.is_some(), || json!({ "input": "stream", "pointerOff": watch.json(), "after": diag::state(hwnd, at) }));
            let b = snapshot(root);
            let c1 = cpu(root).1;
            save("scrolled");
            out["disturbed"] = json!(disturbed + u32::from(watch.off.is_some()));
            out["scroll"] = json!({
                "startMs": latency(times, misses),
                "disturbed": disturbed,
                "streamDisturbed": watch.json(),
                "streamCpuPct": r2(cpu_pct(&a, &b)),
                "streamMcycles": r2(c1.saturating_sub(c0) as f64 / 1e6),
                "streamMs": r2(ms(started.elapsed())),
                "notches": notches,
                "moved": hash(hwnd, LIST) != before,
                "drawn": drawn,
            });
        }
        _ => unreachable!(),
    }
    out["diag"] = json!({ "hwnd": diag::hex(hwnd), "windows": app_windows(root), "wheelRouting": diag::wheel_routing(), "inputs": inputs.entries });
    let (sys1, app1) = (system_times(), cpu(root).0);
    // Clicks are posted messages, which are no input: any input meanwhile was someone else's.
    if matches!(scene, "update" | "keyed") {
        out["userInput"] = json!(last_input() != scene_input);
    }
    let total = (sys1.1 - sys0.1).max(1) as f64;
    let busy = (sys1.1 - sys0.1).saturating_sub(sys1.0 - sys0.0) as f64;
    // Everything else on the machine while this app was measured, in % of all its cores.
    out["otherBusyPct"] = json!(r2((100.0 * (busy - (app1 - app0) * 10_000.0) / total).max(0.0)));
    let end = snapshot(root);
    out["peakPrivateMb"] = r1(end.peak_private);
    out["peakWsMb"] = r1(end.peak_ws);
    out["after"] = idle_json(&end);
    unsafe { SetCursorPos(cursor.x, cursor.y) };
    let (close_ms, closed) = app.close(hwnd);
    out["closeMs"] = json!(r2(close_ms));
    out["closedByItself"] = json!(closed);
    println!("{out}");
}

/// How busy the machine is over `ms`: % of all cores (GetSystemTimes) and the busiest processes.
fn machine_idle(ms_total: u64) {
    fn processes() -> HashMap<u32, (String, f64)> {
        let mut all = HashMap::new();
        unsafe {
            let snap = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0);
            let mut entry: PROCESSENTRY32W = std::mem::zeroed();
            entry.dwSize = std::mem::size_of::<PROCESSENTRY32W>() as u32;
            if Process32FirstW(snap, &mut entry) != 0 {
                loop {
                    let len = entry.szExeFile.iter().position(|&c| c == 0).unwrap_or(entry.szExeFile.len());
                    let name = String::from_utf16_lossy(&entry.szExeFile[..len]);
                    let handle = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, entry.th32ProcessID);
                    if !handle.is_null() {
                        let (mut c, mut x, mut k, mut u): (FILETIME, FILETIME, FILETIME, FILETIME) = std::mem::zeroed();
                        if GetProcessTimes(handle, &mut c, &mut x, &mut k, &mut u) != 0 {
                            let t = |f: FILETIME| ((f.dwHighDateTime as u64) << 32 | f.dwLowDateTime as u64) as f64 / 10_000.0;
                            all.insert(entry.th32ProcessID, (name, t(k) + t(u)));
                        }
                        CloseHandle(handle);
                    }
                    if Process32NextW(snap, &mut entry) == 0 {
                        break;
                    }
                }
            }
            CloseHandle(snap);
        }
        all
    }
    let cpus = f64::from(unsafe { GetActiveProcessorCount(0xffff) }).max(1.0);
    let (s0, p0, started) = (system_times(), processes(), Instant::now());
    sleep(Duration::from_millis(ms_total));
    let (s1, p1, wall) = (system_times(), processes(), ms(started.elapsed()));
    let busy = 100.0 * (1.0 - (s1.0 - s0.0) as f64 / (s1.1 - s0.1).max(1) as f64);
    let mut top: Vec<(String, u32, f64)> = p1
        .iter()
        .filter_map(|(pid, (name, after))| p0.get(pid).map(|(_, before)| (name.clone(), *pid, 100.0 * (after - before) / (wall * cpus))))
        .filter(|(_, _, pct)| *pct >= 0.05)
        .collect();
    top.sort_by(|a, b| b.2.total_cmp(&a.2));
    top.truncate(8);
    let top: Vec<Value> = top.into_iter().map(|(name, pid, pct)| json!({ "name": name, "pid": pid, "pct": r2(pct) })).collect();
    println!("{}", json!({ "machineBusyPct": r2(busy), "cpus": cpus, "ms": ms_total, "top": top }));
}
