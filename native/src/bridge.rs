//! C ABI: caller-owned UTF-8 buffers, no borrowed pointers retained across calls.
use crate::{
    event::{Event, HostEvent, Records},
    protocol::{self, Command, Document},
    runtime,
};
use std::{
    collections::VecDeque,
    panic::{AssertUnwindSafe, catch_unwind},
    sync::{Arc, Condvar, Mutex, OnceLock, mpsc},
    thread::JoinHandle,
};
use winit::event_loop::EventLoopProxy;

#[cfg(target_os = "windows")]
mod wake_pipe {
    use std::{
        collections::hash_map::RandomState,
        hash::BuildHasher,
        ptr,
        sync::{
            OnceLock,
            atomic::{AtomicU64, Ordering},
        },
    };
    use windows_sys::Win32::{
        Foundation::{
            CloseHandle, ERROR_ACCESS_DENIED, ERROR_BROKEN_PIPE, ERROR_NO_DATA, ERROR_PIPE_BUSY,
            ERROR_PIPE_CONNECTED, ERROR_PIPE_LISTENING, GetLastError, HANDLE, INVALID_HANDLE_VALUE,
        },
        Storage::FileSystem::{FILE_FLAG_FIRST_PIPE_INSTANCE, PIPE_ACCESS_DUPLEX, WriteFile},
        System::Pipes::{
            ConnectNamedPipe, CreateNamedPipeW, DisconnectNamedPipe, PIPE_NOWAIT,
            PIPE_READMODE_BYTE, PIPE_REJECT_REMOTE_CLIENTS, PIPE_TYPE_BYTE,
        },
    };

    static NEXT_PIPE_ID: AtomicU64 = AtomicU64::new(1);

    /// Copies of this library loaded side by side each count from 1: a random value of their
    /// own tells their names apart.
    pub(super) fn pipe_name(kind: &str, id: u64) -> String {
        static COPY: OnceLock<u64> = OnceLock::new();
        let copy = *COPY.get_or_init(|| RandomState::new().hash_one(()));
        format!(
            r"\\.\pipe\tarve-{kind}-{}-{copy:016x}-{id}",
            std::process::id()
        )
    }

    /// A local pipe of one instance, named for `kind`, that this process created first: its
    /// handle and name, or the Windows error.
    pub(super) fn create_pipe(
        kind: &str,
        open_mode: u32,
        pipe_mode: u32,
        buffer: u32,
    ) -> Result<(HANDLE, String), u32> {
        create_pipe_from(
            kind,
            || NEXT_PIPE_ID.fetch_add(1, Ordering::Relaxed),
            open_mode,
            pipe_mode,
            buffer,
        )
    }

    /// `create_pipe` with the ids `next_id` gives: a name taken already (by another process, or
    /// by chance) moves it on to the next.
    pub(super) fn create_pipe_from(
        kind: &str,
        mut next_id: impl FnMut() -> u64,
        open_mode: u32,
        pipe_mode: u32,
        buffer: u32,
    ) -> Result<(HANDLE, String), u32> {
        let mut error = 0;
        for _ in 0..64 {
            let name = pipe_name(kind, next_id());
            let wide: Vec<u16> = name.encode_utf16().chain([0]).collect();
            // SAFETY: a NUL-terminated name; the handle is checked below.
            let handle = unsafe {
                CreateNamedPipeW(
                    wide.as_ptr(),
                    open_mode | FILE_FLAG_FIRST_PIPE_INSTANCE,
                    pipe_mode | PIPE_REJECT_REMOTE_CLIENTS,
                    1,
                    buffer,
                    buffer,
                    0,
                    ptr::null(),
                )
            };
            if handle != INVALID_HANDLE_VALUE {
                return Ok((handle, name));
            }
            error = unsafe { GetLastError() };
            if error != ERROR_ACCESS_DENIED && error != ERROR_PIPE_BUSY {
                break;
            }
        }
        Err(error)
    }

    pub struct WakePipe {
        handle: usize,
        name: String,
        connected: bool,
    }

    impl WakePipe {
        pub fn new() -> Result<Self, String> {
            let (handle, name) = create_pipe(
                "events",
                PIPE_ACCESS_DUPLEX,
                PIPE_TYPE_BYTE | PIPE_READMODE_BYTE | PIPE_NOWAIT,
                64,
            )
            .map_err(|error| format!("Could not create native event wake pipe: {error}"))?;
            Ok(Self {
                handle: handle as usize,
                name,
                connected: false,
            })
        }

        pub fn name(&self) -> &str {
            &self.name
        }

        fn handle(&self) -> windows_sys::Win32::Foundation::HANDLE {
            self.handle as windows_sys::Win32::Foundation::HANDLE
        }

        fn ensure_connected(&mut self) -> bool {
            if self.connected || self.handle == 0 {
                return self.connected;
            }
            let connected = unsafe { ConnectNamedPipe(self.handle(), ptr::null_mut()) } != 0;
            if connected {
                self.connected = true;
                return true;
            }
            match unsafe { GetLastError() } {
                ERROR_PIPE_CONNECTED => {
                    self.connected = true;
                    true
                }
                ERROR_PIPE_LISTENING => false,
                ERROR_NO_DATA | ERROR_BROKEN_PIPE => {
                    unsafe { DisconnectNamedPipe(self.handle()) };
                    false
                }
                _ => {
                    self.close();
                    false
                }
            }
        }

        pub fn signal(&mut self) {
            if !self.ensure_connected() {
                return;
            }
            let byte = [1u8];
            let mut written = 0u32;
            let ok = unsafe {
                WriteFile(
                    self.handle(),
                    byte.as_ptr(),
                    byte.len() as u32,
                    &mut written,
                    ptr::null_mut(),
                )
            } != 0;
            if !ok {
                let error = unsafe { GetLastError() };
                if error == ERROR_NO_DATA || error == ERROR_BROKEN_PIPE {
                    unsafe { DisconnectNamedPipe(self.handle()) };
                    self.connected = false;
                } else {
                    self.close();
                }
            } else if written != 1 {
                // PIPE_NOWAIT + byte mode may report success with a short write when the pipe
                // buffer is full. This byte is only a wake hint: a full buffer already contains
                // an unread wake, so dropping this redundant signal is correct and keeps the
                // transport alive until the Bun client drains it.
            }
        }

        pub fn close(&mut self) {
            if self.handle == 0 {
                return;
            }
            if self.connected {
                unsafe { DisconnectNamedPipe(self.handle()) };
            }
            unsafe { CloseHandle(self.handle()) };
            self.handle = 0;
            self.connected = false;
        }
    }

    impl Drop for WakePipe {
        fn drop(&mut self) {
            self.close();
        }
    }
}

#[cfg(unix)]
mod wake_pipe {
    use std::{
        fs,
        io::{self, Write},
        os::unix::{
            fs::PermissionsExt,
            net::{UnixListener, UnixStream},
        },
        path::PathBuf,
        sync::atomic::{AtomicU64, Ordering},
    };

    static NEXT_SOCKET_ID: AtomicU64 = AtomicU64::new(1);

    pub struct WakePipe {
        listener: Option<UnixListener>,
        stream: Option<UnixStream>,
        path: PathBuf,
        name: String,
    }

    impl WakePipe {
        pub fn new() -> Result<Self, String> {
            let directory = std::env::temp_dir();
            for _ in 0..64 {
                let id = NEXT_SOCKET_ID.fetch_add(1, Ordering::Relaxed);
                let path = directory.join(format!("tarve-events-{}-{id}.sock", std::process::id()));
                match UnixListener::bind(&path) {
                    Ok(listener) => {
                        listener
                            .set_nonblocking(true)
                            .map_err(|error| error.to_string())?;
                        fs::set_permissions(&path, fs::Permissions::from_mode(0o600))
                            .map_err(|error| error.to_string())?;
                        let name = path
                            .to_str()
                            .ok_or("Native event socket path is not valid UTF-8")?
                            .to_owned();
                        return Ok(Self {
                            listener: Some(listener),
                            stream: None,
                            path,
                            name,
                        });
                    }
                    Err(error) if error.kind() == io::ErrorKind::AddrInUse => continue,
                    Err(error) => {
                        return Err(format!("Could not create native event socket: {error}"));
                    }
                }
            }
            Err("Could not allocate a unique native event socket path".into())
        }

        pub fn name(&self) -> &str {
            &self.name
        }

        fn ensure_connected(&mut self) -> bool {
            if self.stream.is_some() {
                return true;
            }
            let Some(listener) = self.listener.as_ref() else {
                return false;
            };
            loop {
                match listener.accept() {
                    Ok((stream, _)) => {
                        if stream.set_nonblocking(true).is_err() {
                            return false;
                        }
                        self.stream = Some(stream);
                        return true;
                    }
                    Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
                    Err(error) if error.kind() == io::ErrorKind::WouldBlock => return false,
                    Err(_) => return false,
                }
            }
        }

        pub fn signal(&mut self) {
            if !self.ensure_connected() {
                return;
            }
            let result = self.stream.as_mut().expect("connected stream").write(&[1]);
            match result {
                Ok(_) => {}
                Err(error) if error.kind() == io::ErrorKind::WouldBlock => {
                    // The socket already contains an unread wake hint.
                }
                Err(_) => {
                    self.stream = None;
                }
            }
        }

        pub fn close(&mut self) {
            self.stream = None;
            self.listener = None;
            let _ = fs::remove_file(&self.path);
        }
    }

    impl Drop for WakePipe {
        fn drop(&mut self) {
            self.close();
        }
    }
}

#[cfg(all(not(target_os = "windows"), not(unix)))]
mod wake_pipe {
    pub struct WakePipe;
    impl WakePipe {
        pub fn new() -> Result<Self, String> {
            Err("Native event wake transport is not supported on this platform".into())
        }
        pub fn name(&self) -> &str {
            ""
        }
        pub fn signal(&mut self) {}
        pub fn close(&mut self) {}
    }
}

pub(crate) use wake_pipe::WakePipe;

/// When JS took the first event queued since the last input JS answers (`arm_input_take`), for
/// that input's timing in `app.stats()` (runtime/input_latency.rs).
static INPUT_TAKE: Mutex<Option<Option<std::time::Instant>>> = Mutex::new(None);

pub(crate) fn arm_input_take() {
    *INPUT_TAKE.lock().unwrap_or_else(|p| p.into_inner()) = Some(None);
}

pub(crate) fn input_taken() -> Option<std::time::Instant> {
    INPUT_TAKE
        .lock()
        .unwrap_or_else(|p| p.into_inner())
        .flatten()
}

fn note_event_taken() {
    if let Some(slot @ None) = INPUT_TAKE
        .lock()
        .unwrap_or_else(|p| p.into_inner())
        .as_mut()
    {
        *slot = Some(std::time::Instant::now());
    }
}

/// What precedes each event `tarve_poll_events` copies out: its length, then whether it emptied
/// the queue.
const BATCH_HEADER: usize = 8;

/// The events of a batch `tarve_poll_events` copied out, in order.
#[cfg(any(target_os = "android", test))]
pub(crate) fn batch_events(mut batch: &[u8]) -> impl Iterator<Item = &[u8]> {
    std::iter::from_fn(move || {
        let (length, rest) = batch.split_first_chunk::<4>()?;
        let length = u32::from_le_bytes(*length) as usize;
        let event = rest.get(BATCH_HEADER - 4..BATCH_HEADER - 4 + length)?;
        batch = rest
            .get(BATCH_HEADER - 4 + length.next_multiple_of(8)..)
            .unwrap_or_default();
        Some(event)
    })
}

pub struct Events {
    queue: Mutex<Queue>,
    wake: Condvar,
    /// What wakes a host that polls (none for a Rust app's handler).
    wake_pipe: Option<Mutex<WakePipe>>,
    /// The host takes the bytes events carry by handle (the document's `byteHandles`).
    byte_handles: bool,
    /// The host reads the frequent events as records (`binaryEvents`).
    records: bool,
    /// A Rust app's handler (`crate::host`): it takes each event as it is, nothing is queued.
    handler: Option<Handler>,
    /// How a host that polls is given an event (`Events::queue_json`, which only `Events::new`
    /// names): a pointer, so that an app with a handler links no event JSON.
    enqueue: Enqueue,
}
type Enqueue = fn(&Events, Event, Option<&Arc<str>>, Option<f64>) -> u64;
struct Queue {
    /// Each event with when it was queued: the wait until JS takes it is a stat (`eventWait`).
    events: VecDeque<(std::time::Instant, Vec<u8>)>,
    /// The frequent events as records, for a host that reads them (`binaryEvents`).
    records: Option<Records>,
    /// How many events were ever queued and taken: the n-th queued (from 1) is taken once
    /// `taken >= n`.
    queued: u64,
    taken: u64,
    /// Threads in [`Events::wait_taken`]: a take wakes them only while there are any.
    awaiting_take: usize,
}
impl Queue {
    fn pop(&mut self) -> Option<(std::time::Instant, Vec<u8>)> {
        let event = self.events.pop_front()?;
        self.taken += 1;
        Some(event)
    }
}

thread_local! {
    /// The thread a window's event loop runs on (`runtime::prepare`).
    static WINDOW_THREAD: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// The calling thread runs the windows' event loop from now on.
pub(crate) fn mark_window_thread() {
    WINDOW_THREAD.set(true);
}

/// A Rust app's event handler, called on the windows' thread.
pub(crate) struct Handler {
    call: Box<dyn Fn(HostEvent) + Send + Sync>,
    /// The windows' event loop once it runs: what another thread raises goes through it, so the
    /// handler hears it on the windows' thread too.
    proxy: Mutex<Option<EventLoopProxy<Command>>>,
}

impl Handler {
    pub(crate) fn new(call: impl Fn(HostEvent) + Send + Sync + 'static) -> Self {
        Self {
            call: Box::new(call),
            proxy: Mutex::new(None),
        }
    }

    fn deliver(&self, event: HostEvent) {
        if !WINDOW_THREAD.get() {
            let proxy = self.proxy.lock().unwrap_or_else(|p| p.into_inner()).clone();
            if let Some(proxy) = proxy {
                // A closed loop gives the event back: with no window thread left, it is told here.
                match post(&proxy, Command::Deliver(Box::new(event))) {
                    Some(Command::Deliver(event)) => return (self.call)(*event),
                    _ => return,
                }
            }
        }
        (self.call)(event);
    }
}

impl Events {
    pub(crate) fn new(records: bool) -> Result<Self, String> {
        Ok(Self {
            queue: Mutex::new(Queue {
                events: VecDeque::new(),
                records: records.then(Records::default),
                queued: 0,
                taken: 0,
                awaiting_take: 0,
            }),
            wake: Condvar::new(),
            wake_pipe: Some(Mutex::new(WakePipe::new()?)),
            byte_handles: false,
            records,
            handler: None,
            enqueue: Self::queue_json,
        })
    }

    /// Events for a Rust app: each goes to `handler`, as it is.
    pub(crate) fn with_handler(handler: Handler) -> Self {
        Self {
            queue: Mutex::new(Queue {
                events: VecDeque::new(),
                records: None,
                queued: 0,
                taken: 0,
                awaiting_take: 0,
            }),
            wake: Condvar::new(),
            wake_pipe: None,
            byte_handles: false,
            records: false,
            handler: Some(handler),
            // The handler takes every event (`push_from`).
            enqueue: |_, _, _, _| 0,
        }
    }

    /// The windows' event loop runs: a handler hears other threads' events through it.
    fn set_event_loop(&self, proxy: &EventLoopProxy<Command>) {
        if let Some(handler) = &self.handler {
            *handler.proxy.lock().unwrap_or_else(|p| p.into_inner()) = Some(proxy.clone());
        }
    }

    /// An event another thread raised, on the windows' thread now (`Handler::deliver`).
    pub(crate) fn deliver_here(&self, event: HostEvent) {
        if let Some(handler) = &self.handler {
            (handler.call)(event);
        }
    }

    /// Queues an event of the main window.
    pub fn push(&self, event: impl Into<Event>) {
        self.push_from(event.into(), None, None);
    }

    /// Queues `event` from `window` (`None`: the main one), held for the app's answer when
    /// `held_at` (when its input came): its number, for [`Events::wait_taken`]. A Rust app's
    /// handler takes it at once.
    pub(crate) fn push_from(
        &self,
        event: Event,
        window: Option<&Arc<str>>,
        held_at: Option<f64>,
    ) -> u64 {
        if let Some(handler) = &self.handler {
            handler.deliver(HostEvent {
                event,
                window: window.cloned(),
                held: held_at.is_some(),
            });
            return 0;
        }
        (self.enqueue)(self, event, window, held_at)
    }

    /// `push_from` for a host that polls: the event's JSON (or record) queued.
    fn queue_json(&self, event: Event, window: Option<&Arc<str>>, held_at: Option<f64>) -> u64 {
        let envelope = crate::event::Envelope {
            window: window.map(|window| &**window),
            held_at,
        };
        // A record is written under the lock: it names the strings the records queued before it
        // defined. JSON is written before it.
        let json = match &event {
            Event::Frequent(frequent) if self.records && held_at.is_none() => Err(frequent),
            _ => Ok(event.json_bytes(envelope, self.byte_handles)),
        };
        let (should_wake, number) = {
            let mut queue = self.queue.lock().unwrap_or_else(|p| p.into_inner());
            let bytes = json.unwrap_or_else(|frequent| {
                queue
                    .records
                    .get_or_insert_with(Records::default)
                    .write(frequent, envelope.window)
            });
            let was_empty = queue.events.is_empty();
            queue.events.push_back((std::time::Instant::now(), bytes));
            queue.queued += 1;
            (was_empty, queue.queued)
        };
        // Every waiter (tarve_wait_event, tarve_wait_event_ready) sees the push; none waits on a timer.
        self.wake.notify_all();
        #[cfg(target_os = "android")]
        crate::android::notify_host();
        if should_wake && let Some(wake_pipe) = &self.wake_pipe {
            wake_pipe.lock().unwrap_or_else(|p| p.into_inner()).signal();
        }
        number
    }

    /// Blocks until the host took the event numbered `number` ([`Events::push_from`]), at
    /// most `bound`: true when it did. Woken by the take itself.
    #[expect(
        clippy::significant_drop_tightening,
        reason = "false positive: the guard is handed to the condvar wait"
    )]
    pub(crate) fn wait_taken(&self, number: u64, bound: std::time::Duration) -> bool {
        let mut queue = self.queue.lock().unwrap_or_else(|p| p.into_inner());
        queue.awaiting_take += 1;
        let (mut queue, _) = self
            .wake
            .wait_timeout_while(queue, bound, |queue| queue.taken < number)
            .unwrap_or_else(|p| p.into_inner());
        queue.awaiting_take -= 1;
        queue.taken >= number
    }

    /// After a take: wakes the threads waiting to hear of it ([`Events::wait_taken`]).
    fn taken(&self, awaited: bool) {
        if awaited {
            self.wake.notify_all();
        }
    }

    /// Blocks until an event is queued or `timeout` passes, without taking it: true when one is.
    /// Woken by [`Events::push`] itself, so it never waits out a sleep between checks.
    fn wait_ready(&self, timeout: std::time::Duration) -> bool {
        let (queue, _) = self
            .wake
            .wait_timeout_while(
                self.queue.lock().unwrap_or_else(|p| p.into_inner()),
                timeout,
                |queue| queue.events.is_empty(),
            )
            .unwrap_or_else(|p| p.into_inner());
        !queue.events.is_empty()
    }

    /// Copies the first queued event to `ptr` (tarve_poll_event): its length, what it needs when
    /// it does not fit (it stays queued), or 0 when none is queued.
    ///
    /// # Safety
    /// `ptr` is null or writable for `capacity` bytes.
    unsafe fn take_one(&self, ptr: *mut u8, capacity: u32) -> Result<i32, String> {
        if ptr.is_null() || capacity == 0 {
            return Err("Invalid output buffer".into());
        }
        let mut queue = self.queue.lock().map_err(|e| e.to_string())?;
        let Some((_, data)) = queue.events.front() else {
            drop(queue);
            // Idle: the pages of what the window freed for this thread go back now.
            crate::collect_if_released();
            return Ok(0);
        };
        if data.len() > capacity as usize {
            return Ok(-(data.len() as i32));
        }
        let (queued, data) = queue.pop().unwrap();
        let awaited = queue.awaiting_take > 0;
        drop(queue);
        self.taken(awaited);
        note_event_taken();
        crate::stats::record_event_wait(queued);
        // SAFETY: caller owns a writable buffer of capacity bytes; length checked above.
        unsafe {
            std::ptr::copy_nonoverlapping(data.as_ptr(), ptr, data.len());
        }
        Ok(data.len() as i32)
    }

    /// Copies the queued events that fit to `ptr`, in order (tarve_poll_events): each as its
    /// length (u32 LE), a u32 LE that is 1 on the last when it emptied the queue (else 0), the
    /// event and zeros to a multiple of 8. The bytes written, what the first event needs when it
    /// does not fit (all stay queued), or 0 when none is queued.
    ///
    /// # Safety
    /// `ptr` is null or writable for `capacity` bytes.
    unsafe fn take_batch(&self, ptr: *mut u8, capacity: u32) -> Result<i32, String> {
        if ptr.is_null() || capacity == 0 {
            return Err("Invalid output buffer".into());
        }
        let capacity = capacity as usize;
        let mut queue = self.queue.lock().map_err(|e| e.to_string())?;
        let mut written = 0;
        while let Some((_, data)) = queue.events.front() {
            let size = BATCH_HEADER + data.len().next_multiple_of(8);
            if size > capacity - written {
                if written == 0 {
                    return Ok(-(size as i32));
                }
                break;
            }
            let (queued, data) = queue.pop().unwrap();
            crate::stats::record_event_wait(queued);
            let mut header = [0; BATCH_HEADER];
            header[..4].copy_from_slice(&(data.len() as u32).to_le_bytes());
            header[4] = u8::from(queue.events.is_empty());
            // SAFETY: `size` bytes from `written` lie within the caller's `capacity` (checked above).
            unsafe {
                let at = ptr.add(written);
                std::ptr::copy_nonoverlapping(header.as_ptr(), at, BATCH_HEADER);
                let at = at.add(BATCH_HEADER);
                std::ptr::copy_nonoverlapping(data.as_ptr(), at, data.len());
                std::ptr::write_bytes(at.add(data.len()), 0, size - BATCH_HEADER - data.len());
            }
            written += size;
        }
        let emptied = queue.events.is_empty();
        let awaited = written > 0 && queue.awaiting_take > 0;
        drop(queue);
        self.taken(awaited);
        // Idle: the pages of what the window freed for this thread go back now. A batch that
        // emptied the queue is the bridge's last call until native wakes it again.
        if emptied {
            crate::collect_if_released();
        }
        if written == 0 {
            return Ok(0);
        }
        note_event_taken();
        Ok(written as i32)
    }

    /// A queue for the tests of what pushes events.
    #[cfg(test)]
    pub(crate) fn for_tests() -> Arc<Events> {
        Arc::new(Events::new(false).expect("wake pipe"))
    }

    /// Takes the queued events as JSON, waiting up to `timeout` for the first one.
    #[cfg(test)]
    pub(crate) fn take_json(&self, timeout: std::time::Duration) -> Vec<serde_json::Value> {
        self.wait_ready(timeout);
        let mut queue = self.queue.lock().unwrap_or_else(|p| p.into_inner());
        let taken: Vec<serde_json::Value> = std::iter::from_fn(|| queue.pop())
            .map(|(_, bytes)| serde_json::from_slice(&bytes).expect("a JSON event"))
            .collect();
        let awaited = !taken.is_empty() && queue.awaiting_take > 0;
        drop(queue);
        self.taken(awaited);
        taken
    }

    /// The queued events as JSON, left queued, waiting up to `timeout` for the first one.
    #[cfg(all(test, target_os = "linux"))]
    pub(crate) fn queued_json(&self, timeout: std::time::Duration) -> Vec<serde_json::Value> {
        self.wait_ready(timeout);
        let queue = self.queue.lock().unwrap_or_else(|p| p.into_inner());
        queue
            .events
            .iter()
            .map(|(_, bytes)| serde_json::from_slice(bytes).expect("a JSON event"))
            .collect()
    }

    fn wake_pipe_name(&self) -> Result<String, String> {
        let wake_pipe = self
            .wake_pipe
            .as_ref()
            .ok_or("A Rust app has no event pipe")?;
        Ok(wake_pipe
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .name()
            .to_owned())
    }

    fn close_wake_pipe(&self) {
        if let Some(wake_pipe) = &self.wake_pipe {
            wake_pipe.lock().unwrap_or_else(|p| p.into_inner()).close();
        }
    }
}
struct Host {
    proxy: EventLoopProxy<Command>,
    events: Arc<Events>,
    thread: Option<JoinHandle<()>>,
}
static HOST: OnceLock<Mutex<Option<Host>>> = OnceLock::new();
static LAST_ERROR: Mutex<String> = Mutex::new(String::new());
pub const ABI_VERSION: u32 = 16;
fn host() -> &'static Mutex<Option<Host>> {
    HOST.get_or_init(|| Mutex::new(None))
}
pub(crate) fn guard(f: impl FnOnce() -> Result<i32, String>) -> i32 {
    match catch_unwind(AssertUnwindSafe(f)) {
        Ok(Ok(code)) => code,
        result => {
            let msg = match result {
                Ok(Err(msg)) => msg,
                _ => "Rust panic at FFI boundary".into(),
            };
            *LAST_ERROR.lock().unwrap_or_else(|p| p.into_inner()) = msg;
            -1
        }
    }
}
const MAX_JSON_INPUT_BYTES: u32 = 128 * 1024 * 1024;
#[cfg(any(target_os = "windows", test))]
unsafe fn read_json<T: serde::de::DeserializeOwned>(ptr: *const u8, len: u32) -> Result<T, String> {
    let bytes = unsafe { input_bytes(ptr, len)? };
    serde_json::from_slice(bytes).map_err(|e| e.to_string())
}

/// The caller's buffer, checked for size; valid for this call only.
pub(crate) unsafe fn input_bytes<'a>(ptr: *const u8, len: u32) -> Result<&'a [u8], String> {
    if ptr.is_null() || len == 0 || len > MAX_JSON_INPUT_BYTES {
        return Err("Invalid input buffer".into());
    }
    // SAFETY: C caller promises a readable buffer of len bytes for this call only.
    Ok(unsafe { std::slice::from_raw_parts(ptr, len as usize) })
}

#[cfg(test)]
mod json_input_tests;
#[unsafe(no_mangle)]
pub extern "C" fn tarve_abi_version() -> u32 {
    ABI_VERSION
}

pub(crate) fn validate_protocol_version(version: u32) -> Result<(), String> {
    if version == protocol::VERSION {
        Ok(())
    } else {
        Err("Protocol version mismatch".into())
    }
}

pub(crate) fn validate_external_target(target: &str) -> Result<(), String> {
    let target = target.trim();
    if target.is_empty() || target.len() > 32_768 || target.contains('\0') {
        return Err("External target must be a non-empty URI up to 32768 bytes".into());
    }
    let Some(colon) = target.find(':') else {
        return Err("External target must be an absolute URI with a scheme".into());
    };
    let scheme = &target[..colon];
    if scheme.is_empty()
        || !scheme.as_bytes()[0].is_ascii_alphabetic()
        || !scheme
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'+' | b'-' | b'.'))
    {
        return Err("External target has an invalid URI scheme".into());
    }
    Ok(())
}

#[cfg(target_os = "windows")]
pub(crate) fn open_external(target: &str) -> Result<(), String> {
    use std::ptr;
    use windows_sys::Win32::UI::{Shell::ShellExecuteW, WindowsAndMessaging::SW_SHOWNORMAL};

    validate_external_target(target)?;
    let operation: Vec<u16> = "open".encode_utf16().chain([0]).collect();
    let target: Vec<u16> = target.trim().encode_utf16().chain([0]).collect();
    let result = unsafe {
        ShellExecuteW(
            ptr::null_mut(),
            operation.as_ptr(),
            target.as_ptr(),
            ptr::null(),
            ptr::null(),
            SW_SHOWNORMAL,
        )
    };
    if result as isize <= 32 {
        return Err(format!(
            "Could not open external URI (ShellExecuteW code {})",
            result as isize
        ));
    }
    Ok(())
}

#[cfg(not(target_os = "windows"))]
pub(crate) fn open_external(target: &str) -> Result<(), String> {
    validate_external_target(target)?;
    #[cfg(target_os = "linux")]
    {
        let target = target.trim();
        match std::process::Command::new("xdg-open").arg(target).spawn() {
            Ok(_) => return Ok(()),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(error) => {
                return Err(format!(
                    "Could not open external URI with xdg-open: {error}"
                ));
            }
        }
        std::process::Command::new("gio")
            .args(["open", target])
            .spawn()
            .map_err(|error| format!("Could not open external URI with gio: {error}"))?;
        Ok(())
    }
    #[cfg(target_os = "android")]
    return crate::android::open_external(target.trim());
    #[cfg(not(any(target_os = "linux", target_os = "android")))]
    Err("Opening external URIs is not supported on this platform".into())
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn tarve_open_external(ptr: *const u8, len: u32) -> i32 {
    guard(|| {
        if ptr.is_null() || len == 0 || len > 32_768 {
            return Err("Invalid external URI buffer".into());
        }
        let bytes = unsafe { std::slice::from_raw_parts(ptr, len as usize) };
        let target = std::str::from_utf8(bytes).map_err(|_| "External URI must be UTF-8")?;
        open_external(target)?;
        Ok(0)
    })
}

/// Who sent a document or command, as the constant `validate_document_from` and
/// `validate_command_from` take: JSON and wire frames (`WIRE`) are checked in full, a Rust app's
/// typed values (`RUST`, `crate::host`) for the same, as cheaply as their types allow
/// (`protocol::validate_structure`). A constant, so that a Rust app links none of the wire's checks.
pub(crate) const WIRE: bool = true;
pub(crate) const RUST: bool = false;

/// What `tarve_start` and `openWindow` check before a document reaches the event loop.
fn validate_document(document: &Document) -> Result<(), String> {
    validate_document_from::<WIRE>(document)
}

pub(crate) fn validate_document_from<const FROM_WIRE: bool>(
    document: &Document,
) -> Result<(), String> {
    if FROM_WIRE {
        validate_protocol_version(document.version)?;
        protocol::validate(&document.root)?;
    } else {
        protocol::validate_structure(&document.root)?;
    }
    validate_window(document)
}

/// The checks of a document's window, whoever sent it.
fn validate_window(document: &Document) -> Result<(), String> {
    let w = &document.window;
    if ![w.width, w.height, w.min_width, w.min_height]
        .iter()
        .all(|n| n.is_finite() && *n > 0.0 && *n < 32_768.0)
    {
        return Err("Invalid window dimensions".into());
    }
    crate::runtime::validate_window_limits(
        [w.min_width, w.min_height],
        [w.max_width, w.max_height],
        w.aspect_ratio,
    )?;
    if let Some(zoom) = w.zoom {
        crate::runtime::validate_zoom(zoom)?;
    }
    if w.modal && w.owner.is_none() {
        return Err("A modal window needs an owner".into());
    }
    if document.user_agent.as_deref().is_some_and(|agent| {
        agent
            .chars()
            .any(|c| c != '\t' && (c < ' ' || c == '\u{7f}'))
    }) {
        return Err("userAgent must not hold control characters".into());
    }
    if let Some(protocol::WindowPopup {
        anchor:
            protocol::PopupAnchor::Rect {
                x,
                y,
                width,
                height,
                ..
            },
    }) = &w.popup
        && ![x, y, width, height]
            .iter()
            .all(|n| n.is_finite() && n.abs() < 1e7)
    {
        return Err("Invalid popup anchor".into());
    }
    if let Some(widget) = w.desktop_widget
        && ![widget.columns, widget.rows]
            .iter()
            .all(|cells| (1..=16).contains(cells))
    {
        return Err("Invalid desktop widget size".into());
    }
    if let Some(protocol::WindowPosition::Coordinates { x, y, .. }) = &w.position
        && (!x.is_finite()
            || !y.is_finite()
            || *x < i32::MIN as f64
            || *x > i32::MAX as f64
            || *y < i32::MIN as f64
            || *y > i32::MAX as f64)
    {
        return Err("Invalid window position".into());
    }
    Ok(())
}

/// Validates a command's payload; a window's command is validated as it is.
#[cfg(test)]
fn validate_command(command: &Command, routed: bool) -> Result<(), String> {
    validate_command_from::<WIRE>(command, routed)
}

fn validate_command_from<const FROM_WIRE: bool>(
    command: &Command,
    routed: bool,
) -> Result<(), String> {
    match command {
        Command::Update { root } if FROM_WIRE => protocol::validate(root),
        Command::Update { root } => protocol::validate_structure(root),
        Command::Patch { nodes } if FROM_WIRE => protocol::validate_patch(nodes),
        Command::Patch { nodes } => protocol::validate_patch_structure(nodes),
        Command::SetNodes { nodes } => {
            if nodes.iter().any(|node| node.id.is_empty()) {
                return Err("A node update needs ids".into());
            }
            Ok(())
        }
        Command::Mutate { mutations } if FROM_WIRE => protocol::validate_mutations(mutations),
        Command::Mutate { mutations } => protocol::validate_mutations_structure(mutations),
        Command::FileDialog(r) => protocol::validate_file_dialog(&r.mode, &r.options),
        Command::WindowLimits {
            max_width,
            max_height,
            aspect_ratio,
        } => crate::runtime::validate_window_limits(
            [0.0, 0.0],
            [*max_width, *max_height],
            *aspect_ratio,
        ),
        Command::WindowZoom { zoom } => crate::runtime::validate_zoom(*zoom),
        Command::MessageBox(r) => protocol::taskbar::validate_message_box(r),
        Command::Notify(r) => protocol::notifications::validate_notify(r),
        Command::JumpList(r) => protocol::jump_list::validate_jump_list(r),
        Command::ThumbnailButtons { buttons } => {
            protocol::jump_list::validate_thumbnail_buttons(buttons)
        }
        Command::ToWindow { .. } | Command::OpenWindow { .. } if routed => {
            Err("A window command cannot open or address another window".into())
        }
        Command::ToWindow { window, command } => {
            if window.is_empty() {
                return Err("Window id must not be empty".into());
            }
            validate_command_from::<FROM_WIRE>(command, true)
        }
        Command::OpenWindow { window, document } => {
            if window.is_empty() {
                return Err("Window id must not be empty".into());
            }
            validate_document_from::<FROM_WIRE>(document)
        }
        _ => Ok(()),
    }
}

pub(crate) mod entry_points;
mod pin;
#[cfg(feature = "seam-bench")]
mod seam_entry;
use pin::pin_library;

#[unsafe(no_mangle)]
pub unsafe extern "C" fn tarve_start(ptr: *const u8, len: u32) -> i32 {
    pin_library();
    // JSON may carry an image anywhere: its values are made without their constructors.
    crate::image_codecs::install_host();
    // And any command: the app may ask for every service.
    crate::runtime::services::install_all();
    starting();
    guard(|| {
        let bytes = unsafe { input_bytes(ptr, len)? };
        let document: Document = if protocol::wire::is_frame(bytes) {
            protocol::wire::decode_document(bytes)?
        } else {
            serde_json::from_slice(bytes).map_err(|e| e.to_string())?
        };
        validate_document(&document)?;
        let (byte_handles, binary_events) = (document.byte_handles, document.binary_events);
        start(document, || {
            Ok(Events {
                byte_handles,
                ..Events::new(binary_events)?
            })
        })?;
        Ok(0)
    })
}

/// What starting an app begins before its document is read: the startup clock, the system's
/// look and the text system.
pub(crate) fn starting() {
    crate::stats::mark_started();
    crate::system_appearance::document_started();
    crate::text::prewarm();
}

/// Opens the app's first window from `document` (validated) on the windows' thread, with the
/// events `events` makes going to the app.
pub(crate) fn start(
    document: Document,
    events: impl FnOnce() -> Result<Events, String>,
) -> Result<(), String> {
    if document.window.owner.is_some() || document.window.popup.is_some() {
        return Err(
            "The first window has no owner and is no popup: open those with openWindow".into(),
        );
    }
    let mut state = host().lock().map_err(|e| e.to_string())?;
    if state.is_some() {
        return Err("Only one native app can be started per process".into());
    }
    #[cfg(target_os = "windows")]
    crate::d3d11::set_msaa(document.msaa);
    #[cfg(target_os = "windows")]
    crate::d3d11::set_text_rendering(document.text_rendering.as_deref());
    #[cfg(feature = "net")]
    crate::net::set_user_agent(document.user_agent.as_deref());
    crate::renderer::prewarm(document.renderer);
    let events = Arc::new(events()?);
    for event in entry_points::take_pending_plugin_events() {
        events.push(event);
    }
    let out = events.clone();
    // macOS: AppKit runs only on the process main thread, which runs the window
    // (`main_loop`); the app (JS, Go or Rust) keeps its own threads.
    #[cfg(target_os = "macos")]
    let (thread, proxy) = main_loop::start(document, out)?;
    #[cfg(not(target_os = "macos"))]
    let (thread, proxy) = {
        let (tx, rx) = mpsc::sync_channel(1);
        let window = move || {
            window_ended(
                &out,
                catch_unwind(AssertUnwindSafe(|| runtime::run(document, out.clone(), tx))),
            );
        };
        // Android: the activity's looper belongs to the android_main thread, so the
        // event loop runs there; the app (JS or Go) keeps its own thread.
        #[cfg(target_os = "android")]
        let thread: Option<JoinHandle<()>> = {
            crate::main_thread::run_on_main(window)?;
            None
        };
        #[cfg(not(target_os = "android"))]
        let thread = Some(
            std::thread::Builder::new()
                .name("tarve-window".into())
                .spawn(window)
                .map_err(|e| e.to_string())?,
        );
        let proxy = rx
            .recv()
            .map_err(|_| "Could not initialize native event loop".to_string())??;
        (thread, proxy)
    };
    events.set_event_loop(&proxy);
    *state = Some(Host {
        proxy,
        events,
        thread,
    });
    // Android: the links and files the activity was opened with (and every later one)
    // become `open` events from here on, its pauses and resumes `lifecycle` events. After
    // the lock: delivering one takes it.
    drop(state);
    #[cfg(target_os = "android")]
    {
        crate::android::open_intent::attach();
        crate::android::lifecycle::started();
    }
    Ok(())
}

/// After the window's event loop, however it ended (a panic included): the app hears it closed.
fn window_ended(out: &Events, result: std::thread::Result<Result<(), String>>) {
    match result {
        Ok(Err(e)) => out.push(protocol::fatal_error(e)),
        Err(_) => out.push(protocol::fatal_error("Native window thread panicked")),
        _ => {}
    }
    #[cfg(not(target_os = "android"))]
    runtime::release_clipboard();
    #[cfg(target_os = "macos")]
    main_loop::window_closed();
    out.push(crate::event::Event::Closed);
}

#[cfg(target_os = "macos")]
pub(crate) mod main_loop;

/// Returns the UTF-8 local IPC path used only to wake the Bun event loop.
/// Windows uses a named pipe; Unix platforms use a Unix domain socket.
/// Events themselves remain in the native FIFO and are consumed by tarve_poll_events().
/// A negative value is the required capacity and leaves the name unchanged for retry.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn tarve_event_pipe_name(ptr: *mut u8, capacity: u32) -> i32 {
    guard(|| {
        if ptr.is_null() || capacity == 0 {
            return Err("Invalid output buffer".into());
        }
        let name = host()
            .lock()
            .map_err(|e| e.to_string())?
            .as_ref()
            .ok_or("App not started")?
            .events
            .wake_pipe_name()?;
        let bytes = name.as_bytes();
        if bytes.len() > capacity as usize {
            return Ok(-(bytes.len() as i32));
        }
        unsafe { std::ptr::copy_nonoverlapping(bytes.as_ptr(), ptr, bytes.len()) };
        Ok(bytes.len() as i32)
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn tarve_send(ptr: *const u8, len: u32) -> i32 {
    guard(|| {
        let bytes = unsafe { input_bytes(ptr, len)? };
        // A wire frame (`protocol::wire`), or JSON (it starts with `{`): the fallback for
        // debugging and for hosts that write JSON. A signal flush's `setNodes` is read on the
        // window's thread, which applies and frees it.
        let command = match protocol::wire::command_op(bytes) {
            Some(protocol::wire::op::SET_NODES) => {
                protocol::wire::check_frame(bytes)?;
                Command::PackedSets {
                    frame: bytes.to_vec(),
                    read: protocol::wire::decode_sets,
                }
            }
            Some(_) => protocol::wire::decode_command(bytes)?,
            None => Command::from_json(bytes).map_err(|e| e.to_string())?,
        };
        dispatch(command)
    })
}

/// Sends the `setNodes` frame the QuickJS host wrote off the JS heap (`crate::qjs_sets`), as
/// `tarve_send` sends one it receives.
#[cfg(all(target_os = "android", feature = "android-js"))]
pub(crate) fn send_sets_frame(frame: Vec<u8>) -> i32 {
    guard(|| {
        if frame.len() > MAX_JSON_INPUT_BYTES as usize {
            return Err("Invalid input buffer".into());
        }
        dispatch(Command::PackedSets {
            frame,
            read: protocol::wire::decode_sets,
        })
    })
}

#[expect(
    clippy::significant_drop_tightening,
    reason = "`proxy` borrows the guard: the command is sent under the host lock"
)]
fn dispatch(command: Command) -> Result<i32, String> {
    // Answered on this thread: it comes once the app finished, when the event loop is gone.
    if let Command::Relaunch { cwd } = command {
        crate::relaunch::spawn(cwd)?;
        return Ok(0);
    }
    validate_command_from::<WIRE>(&command, false)?;
    let state = host().lock().map_err(|e| e.to_string())?;
    let proxy = &state.as_ref().ok_or("App not started")?.proxy;
    send_to(proxy, command);
    Ok(0)
}

/// Hands `command` to the windows' event loop. The only failure is a closed event loop: the
/// window closed while the command was on its way. The "closed" event is already out, so the
/// command is dropped, like a message posted to a destroyed window.
pub(crate) fn send_to(proxy: &EventLoopProxy<Command>, command: Command) {
    let _ = post(proxy, command);
}

/// Hands `command` to the windows' event loop from any thread: the command back when the loop is
/// closed. On Android it keeps the loop polling in the background for a while
/// (`background_poll`), where wake-ups are dropped.
fn post(proxy: &EventLoopProxy<Command>, command: Command) -> Option<Command> {
    let unsent = proxy.send_event(command).err().map(|closed| closed.0);
    #[cfg(any(target_os = "android", test))]
    crate::runtime::background_poll::command_sent();
    unsent
}

/// A Rust app's command (`crate::host`), refused what a JSON frame is refused: what goes to the
/// windows' event loop, `None` for one answered here.
pub(crate) fn from_rust(command: Command) -> Result<Option<Command>, String> {
    if let Command::Relaunch { cwd } = command {
        crate::relaunch::spawn(cwd)?;
        return Ok(None);
    }
    check_rust(&command)?;
    Ok(Some(command))
}

/// What `from_rust` refuses of a command, with its message, without sending it.
pub(crate) fn check_rust(command: &Command) -> Result<(), String> {
    validate_command_from::<RUST>(command, false)
}

/// The running app's event loop, where its commands go.
pub(crate) fn event_loop() -> Result<EventLoopProxy<Command>, String> {
    Ok(host()
        .lock()
        .map_err(|e| e.to_string())?
        .as_ref()
        .ok_or("App not started")?
        .proxy
        .clone())
}

/// Legacy blocking dequeue retained for ABI consumers outside the current Bun bridge.
/// Negative return is the required capacity; the event remains queued for retry.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn tarve_wait_event(ptr: *mut u8, capacity: u32) -> i32 {
    guard(|| {
        if ptr.is_null() || capacity == 0 {
            return Err("Invalid output buffer".into());
        }
        let events = host()
            .lock()
            .map_err(|e| e.to_string())?
            .as_ref()
            .ok_or("App not started")?
            .events
            .clone();
        let mut queue = events.queue.lock().map_err(|e| e.to_string())?;
        while queue.events.is_empty() {
            queue = events.wake.wait(queue).map_err(|e| e.to_string())?;
        }
        let data = &queue.events.front().unwrap().1;
        if data.len() > capacity as usize {
            return Ok(-(data.len() as i32));
        }
        let (queued, data) = queue.pop().unwrap();
        let awaited = queue.awaiting_take > 0;
        drop(queue);
        events.taken(awaited);
        note_event_taken();
        crate::stats::record_event_wait(queued);
        // SAFETY: caller owns a writable buffer of capacity bytes; length checked above.
        unsafe {
            std::ptr::copy_nonoverlapping(data.as_ptr(), ptr, data.len());
        }
        Ok(data.len() as i32)
    })
}

/// Blocks the calling thread until an event is queued or `timeout_ms` passes, without taking it
/// (tarve_poll_event does): 1 when one is queued, 0 on timeout, -1 with tarve_last_error set.
/// A synchronous request (requestSync in packages/core/src/bridge/index.ts) waits here once its
/// answer is late, woken by the push itself instead of sleeping between polls.
#[unsafe(no_mangle)]
pub extern "C" fn tarve_wait_event_ready(timeout_ms: u32) -> i32 {
    guard(|| {
        let events = host()
            .lock()
            .map_err(|e| e.to_string())?
            .as_ref()
            .ok_or("App not started")?
            .events
            .clone();
        Ok(i32::from(events.wait_ready(
            std::time::Duration::from_millis(timeout_ms.into()),
        )))
    })
}

fn host_events() -> Result<Arc<Events>, String> {
    Ok(host()
        .lock()
        .map_err(|e| e.to_string())?
        .as_ref()
        .ok_or("App not started")?
        .events
        .clone())
}

/// Non-blocking dequeue of one event, for hosts other than the JS bridge.
/// Positive = bytes copied; < -1 = required capacity (event retained); 0 = no queued event.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn tarve_poll_event(ptr: *mut u8, capacity: u32) -> i32 {
    // SAFETY: the caller's buffer, as `take_one` asks.
    guard(|| unsafe { host_events()?.take_one(ptr, capacity) })
}

/// Non-blocking dequeue of every queued event that fits, in order, for the JS bridge
/// (packages/core/src/bridge/events.ts): each as its length (u32 LE), a u32 LE that is 1 on the
/// last when the batch emptied the queue (the bridge then waits for the wake pipe instead of
/// calling again), then the event and zeros to a multiple of 8, so each starts 8-byte aligned.
/// Positive = bytes written; < -1 = what the first event needs (none taken); 0 = no queued event.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn tarve_poll_events(ptr: *mut u8, capacity: u32) -> i32 {
    // SAFETY: the caller's buffer, as `take_batch` asks.
    guard(|| unsafe { host_events()?.take_batch(ptr, capacity) })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn tarve_last_error(ptr: *mut u8, capacity: u32) -> i32 {
    let error = LAST_ERROR.lock().unwrap_or_else(|p| p.into_inner());
    if ptr.is_null() || capacity == 0 {
        return 0;
    }
    let size = error.len().min(capacity as usize);
    unsafe {
        std::ptr::copy_nonoverlapping(error.as_ptr(), ptr, size);
    }
    drop(error);
    size as i32
}
#[unsafe(no_mangle)]
pub extern "C" fn tarve_join() -> i32 {
    guard(|| join().map(|()| 0))
}

/// Waits for the windows' thread to end (a thread of its own: not on macOS or Android) and drops
/// every byte handle.
#[expect(
    clippy::significant_drop_tightening,
    reason = "false positive: `host` borrows the guard until the block's value"
)]
pub(crate) fn join() -> Result<(), String> {
    let (thread, events) = {
        let mut state = host().lock().map_err(|e| e.to_string())?;
        let host = state.as_mut().ok_or("App not started")?;
        (host.thread.take(), host.events.clone())
    };
    if let Some(thread) = thread {
        thread
            .join()
            .map_err(|_| "Window thread failed".to_string())?;
    }
    events.close_wake_pipe();
    crate::byte_handles::clear();
    Ok(())
}

#[cfg(all(test, target_os = "windows"))]
mod tests;

#[cfg(test)]
mod event_queue_tests;

#[cfg(all(test, any(target_os = "windows", unix)))]
pub(crate) mod idle_tests;

#[cfg(all(test, unix))]
mod unix_tests;
