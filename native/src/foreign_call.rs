//! Calls a C function whose signature is only known at run time, without libffi and without
//! generating code: plugin libraries' `ctx.loadLibrary` symbols on Android
//! (android/qjs/ffi.rs) and `pointerFunction` on every runtime (bridge::entry_points::tarve_ffi_call).
//!
//! Every call goes through a prototype fixed at compile time, picked by the signature:
//!
//! - AAPCS64 (arm64 on Android, Linux, macOS and Windows) and System V (x86-64 Linux, macOS and
//!   Android) assign integer/pointer arguments and floating-point arguments to two independent
//!   register files, each in declaration order. One prototype that takes every integer register
//!   and every vector register calls any signature whose arguments fit in registers: the declared
//!   integers fill the first integer slots, the declared floats the first vector slots, and the
//!   callee never reads the unused ones. Signatures that would spill onto the stack are refused
//!   by `Signature::new`, not guessed.
//! - Windows x64 gives each argument position one slot: RCX/RDX/R8/R9 or XMM0–XMM3 for the first
//!   four, by type, then an 8-byte stack slot each, which the caller allocates and frees. One
//!   prototype per integer/float pattern of the first four positions (16) and per return register
//!   (2) calls any signature of up to `MAX_ARGUMENTS` arguments; the callee never reads the
//!   trailing slots it did not declare.
//!
//! An `f32` travels in the low 32 bits of its register or slot, as all three ABIs pass it.
//! Variadic functions and structs passed by value are not supported.

/// An FFI type name, as `ctx.loadLibrary` (bun:ffi, tjs:ffi) spells it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Kind {
    Void,
    Bool,
    I8,
    U8,
    I16,
    U16,
    I32,
    U32,
    I64,
    U64,
    F32,
    F64,
    Ptr,
    Buffer,
}

impl Kind {
    /// A type name of a `__tarveHost.dlopen` declaration (android/qjs/ffi.rs).
    #[cfg(any(test, target_os = "android"))]
    pub(crate) fn parse(name: &str) -> Option<Kind> {
        Some(match name {
            "void" => Kind::Void,
            "bool" => Kind::Bool,
            "i8" | "int8_t" | "char" => Kind::I8,
            "u8" | "uint8_t" => Kind::U8,
            "i16" | "int16_t" => Kind::I16,
            "u16" | "uint16_t" => Kind::U16,
            "i32" | "int32_t" | "int" => Kind::I32,
            "u32" | "uint32_t" => Kind::U32,
            "i64" | "int64_t" => Kind::I64,
            "u64" | "uint64_t" => Kind::U64,
            "f32" | "float" => Kind::F32,
            "f64" | "double" => Kind::F64,
            "ptr" | "pointer" => Kind::Ptr,
            "buffer" => Kind::Buffer,
            _ => return None,
        })
    }

    /// The kind a `tarve_ffi_call` frame code stands for: its position in this list, which
    /// packages/core/src/plugins/pointer.ts (`KIND_CODES`) mirrors.
    pub(crate) fn from_code(code: u8) -> Option<Kind> {
        use Kind::*;
        const KINDS: [Kind; 14] = [
            Void, Bool, I8, U8, I16, U16, I32, U32, I64, U64, F32, F64, Ptr, Buffer,
        ];
        KINDS.get(code as usize).copied()
    }

    pub(crate) fn is_float(self) -> bool {
        matches!(self, Kind::F32 | Kind::F64)
    }
}

#[derive(Clone, Debug)]
pub(crate) struct Signature {
    pub(crate) args: Vec<Kind>,
    pub(crate) returns: Kind,
}

/// Why `Signature::new` refused a signature.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum SignatureError {
    /// Not a C signature at all (a void argument, a buffer return).
    Invalid(String),
    /// A C signature this platform's calling convention cannot take here (stack arguments).
    Unsupported(String),
}

impl std::fmt::Display for SignatureError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            SignatureError::Invalid(message) | SignatureError::Unsupported(message) => {
                f.write_str(message)
            }
        }
    }
}

impl Signature {
    pub(crate) fn new(args: Vec<Kind>, returns: Kind) -> Result<Self, SignatureError> {
        if args.contains(&Kind::Void) {
            return Err(SignatureError::Invalid(
                "void is not an argument type".into(),
            ));
        }
        if returns == Kind::Buffer {
            return Err(SignatureError::Invalid(
                "buffer is not a return type (return ptr)".into(),
            ));
        }
        abi::fits(&args).map_err(SignatureError::Unsupported)?;
        Ok(Signature { args, returns })
    }
}

/// An integer argument as its 64-bit register value, sign- or zero-extended from its type.
pub(crate) fn integer(kind: Kind, value: i64) -> u64 {
    match kind {
        Kind::Bool => (value != 0) as u64,
        Kind::I8 => value as i8 as i64 as u64,
        Kind::U8 => value as u8 as u64,
        Kind::I16 => value as i16 as i64 as u64,
        Kind::U16 => value as u16 as u64,
        Kind::I32 => value as i32 as i64 as u64,
        Kind::U32 => value as u32 as u64,
        _ => value as u64,
    }
}

/// A floating-point argument as the bits of its vector register.
pub(crate) fn float(kind: Kind, value: f64) -> u64 {
    match kind {
        Kind::F32 => (value as f32).to_bits() as u64,
        _ => value.to_bits(),
    }
}

/// A returned register value, read as its declared type.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Returned {
    Void,
    Bool(bool),
    Number(f64),
    Signed(i64),
    Unsigned(u64),
}

pub(crate) fn returned(kind: Kind, raw: u64) -> Returned {
    match kind {
        Kind::Void => Returned::Void,
        Kind::Bool => Returned::Bool(raw as u8 != 0),
        Kind::I8 => Returned::Number(raw as i8 as f64),
        Kind::U8 => Returned::Number(raw as u8 as f64),
        Kind::I16 => Returned::Number(raw as i16 as f64),
        Kind::U16 => Returned::Number(raw as u16 as f64),
        Kind::I32 => Returned::Number(raw as i32 as f64),
        Kind::U32 => Returned::Number(raw as u32 as f64),
        Kind::F32 => Returned::Number(f32::from_bits(raw as u32) as f64),
        Kind::F64 => Returned::Number(f64::from_bits(raw)),
        Kind::I64 => Returned::Signed(raw as i64),
        Kind::U64 | Kind::Ptr | Kind::Buffer => Returned::Unsigned(raw),
    }
}

/// Calls `address` with `raw` (one register value per declared argument, from `integer`
/// and `float`) and returns the raw return register (`returned` reads it).
///
/// # Safety
/// `address` must be a C function whose prototype `signature` describes, and every
/// pointer among the arguments must be valid for what that function does with it.
pub(crate) unsafe fn call(address: usize, signature: &Signature, raw: &[u64]) -> u64 {
    assert_eq!(
        raw.len(),
        signature.args.len(),
        "one value per declared argument"
    );
    // SAFETY: the caller guarantees the prototype; Signature::new kept it within what
    // abi::call passes.
    unsafe { abi::call(address, signature, raw) }
}

#[cfg(not(target_arch = "wasm32"))]
pub(crate) use queue::{close_queue, open_queue, queue_symbol, run_queued, QueueError};

/// Async plugin calls (bridge::entry_points::tarve_ffi_call_async): one queue per plugin library
/// with async symbols, holding that library loaded and running its calls on one worker thread.
#[cfg(not(target_arch = "wasm32"))]
mod queue {
    use std::collections::HashMap;
    use std::ffi::CStr;
    use std::sync::atomic::{AtomicU32, Ordering};
    use std::sync::mpsc::{Sender, channel};
    use std::sync::{Arc, Mutex, OnceLock};

    pub(crate) type Job = Box<dyn FnOnce() + Send>;

    /// Why a job could not be queued.
    #[derive(Debug, PartialEq, Eq)]
    pub(crate) enum QueueError {
        /// No open queue has that id.
        Closed,
        /// Its worker thread could not be started.
        NoWorker,
    }

    /// A library loaded for a queue, unloaded once the queue is closed and its worker has ended.
    struct Library(usize);

    impl Drop for Library {
        fn drop(&mut self) {
            // SAFETY: the handle open_library returned, released once.
            unsafe { free_library(self.0) };
        }
    }

    struct Queue {
        library: Arc<Library>,
        worker: Option<Sender<Job>>,
    }

    fn queues() -> &'static Mutex<HashMap<u32, Queue>> {
        static QUEUES: OnceLock<Mutex<HashMap<u32, Queue>>> = OnceLock::new();
        QUEUES.get_or_init(Default::default)
    }

    /// Process-wide, so that two copies of the JavaScript side (two bundles, workers) never share one.
    static NEXT_QUEUE: AtomicU32 = AtomicU32::new(1);

    /// Loads the library at `path` for a new queue: its id, or None when it does not load. The
    /// runtime's FFI has the same path open already, so this takes another reference to that copy.
    pub(crate) fn open_queue(path: &CStr) -> Option<u32> {
        let handle = open_library(path)?;
        let library = Arc::new(Library(handle));
        let mut queues = queues().lock().unwrap_or_else(|p| p.into_inner());
        let id = loop {
            let id = NEXT_QUEUE.fetch_add(1, Ordering::Relaxed);
            if id != 0 && !queues.contains_key(&id) {
                break id;
            }
        };
        queues.insert(
            id,
            Queue {
                library,
                worker: None,
            },
        );
        Some(id)
    }

    /// The address of `name` in the library of `queue`, or None.
    pub(crate) fn queue_symbol(queue: u32, name: &CStr) -> Option<usize> {
        let queues = queues().lock().unwrap_or_else(|p| p.into_inner());
        let library = &queues.get(&queue)?.library;
        // SAFETY: a live handle and a NUL-terminated name.
        let address = unsafe { library_symbol(library.0, name) };
        (address != 0).then_some(address)
    }

    /// Runs `job` on the worker thread of `queue`, after the jobs queued before it (started on first use).
    pub(crate) fn run_queued(queue: u32, job: Job) -> Result<(), QueueError> {
        let mut queues = queues().lock().unwrap_or_else(|p| p.into_inner());
        let entry = queues.get_mut(&queue).ok_or(QueueError::Closed)?;
        if entry.worker.is_none() {
            let (sender, receiver) = channel::<Job>();
            // The worker keeps the library loaded until its last job has run.
            let library = Arc::clone(&entry.library);
            std::thread::Builder::new()
                .name(format!("tarve-ffi-{queue}"))
                .spawn(move || {
                    let _library = library;
                    for job in receiver {
                        job();
                    }
                })
                .map_err(|_| QueueError::NoWorker)?;
            entry.worker = Some(sender);
        }
        let sent = entry.worker.as_ref().is_some_and(|worker| worker.send(job).is_ok());
        if !sent {
            // Its worker is gone: the next call starts another.
            entry.worker = None;
            return Err(QueueError::NoWorker);
        }
        Ok(())
    }

    /// Closes `queue`: its worker finishes what is queued and ends, then the library is released.
    pub(crate) fn close_queue(queue: u32) -> bool {
        let removed = queues()
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .remove(&queue);
        // Dropped after the lock: it may hold the last reference to the library, and unloading
        // runs its detach code (DllMain), which must not wait on other queues' opens and calls.
        removed.is_some()
    }

    #[cfg(target_os = "windows")]
    fn open_library(path: &CStr) -> Option<usize> {
        use windows_sys::Win32::System::LibraryLoader::LoadLibraryW;
        let wide: Vec<u16> = path
            .to_str()
            .ok()?
            .encode_utf16()
            .chain(std::iter::once(0))
            .collect();
        // SAFETY: a NUL-terminated path; a missing library is null.
        let module = unsafe { LoadLibraryW(wide.as_ptr()) };
        (!module.is_null()).then_some(module as usize)
    }

    #[cfg(target_os = "windows")]
    unsafe fn library_symbol(handle: usize, name: &CStr) -> usize {
        use windows_sys::Win32::System::LibraryLoader::GetProcAddress;
        // SAFETY: the caller's live handle; a missing symbol is None.
        unsafe { GetProcAddress(handle as _, name.as_ptr().cast()) }
            .map_or(0, |function| function as usize)
    }

    #[cfg(target_os = "windows")]
    unsafe fn free_library(handle: usize) {
        use windows_sys::Win32::Foundation::FreeLibrary;
        // SAFETY: the caller's handle, released once.
        unsafe { FreeLibrary(handle as _) };
    }

    #[cfg(unix)]
    unsafe extern "C" {
        fn dlopen(path: *const std::ffi::c_char, flags: std::ffi::c_int) -> *mut std::ffi::c_void;
        fn dlsym(handle: *mut std::ffi::c_void, name: *const std::ffi::c_char) -> *mut std::ffi::c_void;
        fn dlclose(handle: *mut std::ffi::c_void) -> std::ffi::c_int;
    }

    #[cfg(unix)]
    fn open_library(path: &CStr) -> Option<usize> {
        const RTLD_NOW: std::ffi::c_int = 2;
        // SAFETY: a NUL-terminated path; a missing library is null.
        let handle = unsafe { dlopen(path.as_ptr(), RTLD_NOW) };
        (!handle.is_null()).then_some(handle as usize)
    }

    #[cfg(unix)]
    unsafe fn library_symbol(handle: usize, name: &CStr) -> usize {
        // SAFETY: the caller's live handle and a NUL-terminated name.
        unsafe { dlsym(handle as _, name.as_ptr()) as usize }
    }

    #[cfg(unix)]
    unsafe fn free_library(handle: usize) {
        // SAFETY: the caller's handle, released once.
        unsafe { dlclose(handle as _) };
    }
}

/// Two register files (AAPCS64, System V): arguments must fit in registers.
#[cfg(any(
    target_arch = "aarch64",
    all(target_arch = "x86_64", not(target_os = "windows"))
))]
mod abi {
    use super::{Kind, Signature};

    /// Integer/pointer argument registers: x0–x7 (AAPCS64), rdi, rsi, rdx, rcx, r8, r9 (System V).
    #[cfg(target_arch = "aarch64")]
    pub(crate) const INTEGER_REGISTERS: usize = 8;
    #[cfg(target_arch = "x86_64")]
    pub(crate) const INTEGER_REGISTERS: usize = 6;
    /// Floating-point argument registers: v0–v7 (AAPCS64), xmm0–xmm7 (System V).
    pub(crate) const FLOAT_REGISTERS: usize = 8;

    pub(super) fn fits(args: &[Kind]) -> Result<(), String> {
        let floats = args.iter().filter(|kind| kind.is_float()).count();
        let integers = args.len() - floats;
        if integers > INTEGER_REGISTERS || floats > FLOAT_REGISTERS {
            return Err(format!(
                "{integers} integer/pointer and {floats} floating-point arguments: this platform passes at most {INTEGER_REGISTERS} and {FLOAT_REGISTERS} in registers, and stack arguments are not supported"
            ));
        }
        Ok(())
    }

    type IntegerReturn = unsafe extern "C" fn(
        u64,
        u64,
        u64,
        u64,
        u64,
        u64,
        u64,
        u64,
        f64,
        f64,
        f64,
        f64,
        f64,
        f64,
        f64,
        f64,
    ) -> u64;
    type FloatReturn = unsafe extern "C" fn(
        u64,
        u64,
        u64,
        u64,
        u64,
        u64,
        u64,
        u64,
        f64,
        f64,
        f64,
        f64,
        f64,
        f64,
        f64,
        f64,
    ) -> f64;

    pub(super) unsafe fn call(address: usize, signature: &Signature, raw: &[u64]) -> u64 {
        let mut ints = [0_u64; 8];
        let mut floats = [0_f64; 8];
        let (mut i, mut f) = (0, 0);
        for (kind, &value) in signature.args.iter().zip(raw) {
            if kind.is_float() {
                floats[f] = f64::from_bits(value);
                f += 1;
            } else {
                ints[i] = value;
                i += 1;
            }
        }
        let [a0, a1, a2, a3, a4, a5, a6, a7] = ints;
        let [f0, f1, f2, f3, f4, f5, f6, f7] = floats;
        // SAFETY: the caller guarantees the prototype; `fits` kept every declared argument in
        // a register, and the extra ones are never read by the callee.
        unsafe {
            if signature.returns.is_float() {
                let function = std::mem::transmute::<usize, FloatReturn>(address);
                function(
                    a0, a1, a2, a3, a4, a5, a6, a7, f0, f1, f2, f3, f4, f5, f6, f7,
                )
                .to_bits()
            } else {
                let function = std::mem::transmute::<usize, IntegerReturn>(address);
                function(
                    a0, a1, a2, a3, a4, a5, a6, a7, f0, f1, f2, f3, f4, f5, f6, f7,
                )
            }
        }
    }
}

/// Windows x64: one slot per argument position, the first four in registers by type.
#[cfg(all(target_arch = "x86_64", target_os = "windows"))]
mod abi {
    use super::{Kind, Signature};

    /// Arguments a pointer function may declare (4 in registers, the rest on the stack).
    pub(crate) const MAX_ARGUMENTS: usize = 16;

    pub(super) fn fits(args: &[Kind]) -> Result<(), String> {
        if args.len() > MAX_ARGUMENTS {
            return Err(format!(
                "{} arguments: at most {MAX_ARGUMENTS} are supported",
                args.len()
            ));
        }
        Ok(())
    }

    type Slots = [u64; MAX_ARGUMENTS];

    /// What a register position holds: an integer register (u64) or a vector register (f64).
    trait Register: Copy {
        fn from_bits(bits: u64) -> Self;
        fn into_bits(self) -> u64;
    }
    impl Register for u64 {
        fn from_bits(bits: u64) -> Self {
            bits
        }
        fn into_bits(self) -> u64 {
            self
        }
    }
    impl Register for f64 {
        fn from_bits(bits: u64) -> Self {
            f64::from_bits(bits)
        }
        fn into_bits(self) -> u64 {
            self.to_bits()
        }
    }

    type Prototype<A, B, C, D, R> = unsafe extern "C" fn(
        A,
        B,
        C,
        D,
        u64,
        u64,
        u64,
        u64,
        u64,
        u64,
        u64,
        u64,
        u64,
        u64,
        u64,
        u64,
    ) -> R;

    unsafe fn invoke<A: Register, B: Register, C: Register, D: Register, R: Register>(
        address: usize,
        slots: &Slots,
    ) -> u64 {
        // SAFETY: a function pointer is an address; the caller guarantees the prototype, whose
        // first four positions A–D and return register R the dispatch below picked.
        let function =
            unsafe { std::mem::transmute_copy::<usize, Prototype<A, B, C, D, R>>(&address) };
        let [
            a,
            b,
            c,
            d,
            s4,
            s5,
            s6,
            s7,
            s8,
            s9,
            s10,
            s11,
            s12,
            s13,
            s14,
            s15,
        ] = *slots;
        // SAFETY: as above; trailing stack slots the callee did not declare are never read, and
        // the caller frees them (Windows x64 is caller-cleanup).
        unsafe {
            function(
                A::from_bits(a),
                B::from_bits(b),
                C::from_bits(c),
                D::from_bits(d),
                s4,
                s5,
                s6,
                s7,
                s8,
                s9,
                s10,
                s11,
                s12,
                s13,
                s14,
                s15,
            )
        }
        .into_bits()
    }

    unsafe fn fourth<A: Register, B: Register, C: Register, R: Register>(
        address: usize,
        floats: [bool; 4],
        slots: &Slots,
    ) -> u64 {
        // SAFETY: forwarded from `call`.
        unsafe {
            if floats[3] {
                invoke::<A, B, C, f64, R>(address, slots)
            } else {
                invoke::<A, B, C, u64, R>(address, slots)
            }
        }
    }

    unsafe fn third<A: Register, B: Register, R: Register>(
        address: usize,
        floats: [bool; 4],
        slots: &Slots,
    ) -> u64 {
        // SAFETY: forwarded from `call`.
        unsafe {
            if floats[2] {
                fourth::<A, B, f64, R>(address, floats, slots)
            } else {
                fourth::<A, B, u64, R>(address, floats, slots)
            }
        }
    }

    unsafe fn second<A: Register, R: Register>(
        address: usize,
        floats: [bool; 4],
        slots: &Slots,
    ) -> u64 {
        // SAFETY: forwarded from `call`.
        unsafe {
            if floats[1] {
                third::<A, f64, R>(address, floats, slots)
            } else {
                third::<A, u64, R>(address, floats, slots)
            }
        }
    }

    unsafe fn first<R: Register>(address: usize, floats: [bool; 4], slots: &Slots) -> u64 {
        // SAFETY: forwarded from `call`.
        unsafe {
            if floats[0] {
                second::<f64, R>(address, floats, slots)
            } else {
                second::<u64, R>(address, floats, slots)
            }
        }
    }

    pub(super) unsafe fn call(address: usize, signature: &Signature, raw: &[u64]) -> u64 {
        let mut slots = [0_u64; MAX_ARGUMENTS];
        slots[..raw.len()].copy_from_slice(raw);
        let mut floats = [false; 4];
        for (float, kind) in floats.iter_mut().zip(&signature.args) {
            *float = kind.is_float();
        }
        // SAFETY: the caller guarantees the prototype; `fits` kept it within MAX_ARGUMENTS.
        unsafe {
            if signature.returns.is_float() {
                first::<f64>(address, floats, &slots)
            } else {
                first::<u64>(address, floats, &slots)
            }
        }
    }
}

/// Any other architecture: no calling convention implemented, every signature refused.
#[cfg(not(any(target_arch = "aarch64", target_arch = "x86_64")))]
mod abi {
    use super::{Kind, Signature};

    pub(super) fn fits(_: &[Kind]) -> Result<(), String> {
        Err("calling a function by its signature is not supported on this architecture".into())
    }

    pub(super) unsafe fn call(_: usize, _: &Signature, _: &[u64]) -> u64 {
        unreachable!("Signature::new refuses every signature on this architecture")
    }
}

#[cfg(test)]
mod tests;
