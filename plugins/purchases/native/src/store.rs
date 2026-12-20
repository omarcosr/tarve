//! Windows: in-app purchases through Windows.Services.Store (StoreContext). The Store answers
//! only apps with package identity (MSIX); every request of an unpackaged process fails with
//! "unsupported" and the reason. Each request runs on a thread of its own, in the MTA, but for
//! the purchase dialog, which the Store only opens from the UI thread of its owner window.

use crate::{reply, send, Failure};
use serde_json::{json, Value};
use std::sync::atomic::{AtomicIsize, Ordering};
use std::sync::{mpsc, Arc, Condvar, Mutex, OnceLock, PoisonError};
use std::time::{Duration, Instant};
use windows::Foundation::{DateTime, TypedEventHandler};
use windows::Services::Store::{
    StoreConsumableStatus, StoreContext, StoreDurationUnit, StoreLicense, StoreProduct,
    StoreProductQueryResult, StorePurchaseResult, StorePurchaseStatus, StoreSku,
};
use windows::Win32::Foundation::{
    CloseHandle, HANDLE, HINSTANCE, HMODULE, HWND, LPARAM, LRESULT, WAIT_FAILED, WAIT_TIMEOUT,
    WPARAM,
};
use windows::Win32::Storage::Packaging::Appx::GetCurrentPackageFullName;
use windows::Win32::System::LibraryLoader::{
    GetModuleHandleExW, GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS, GET_MODULE_HANDLE_EX_FLAG_PIN,
    GET_MODULE_HANDLE_EX_FLAG_UNCHANGED_REFCOUNT,
};
use windows::Win32::System::Threading::{
    CreateEventW, GetCurrentThreadId, OpenThread, SetEvent, WaitForMultipleObjects,
    THREAD_SYNCHRONIZE,
};
use windows::Win32::System::WinRT::{RoInitialize, RO_INIT_MULTITHREADED};
use windows::Win32::UI::Shell::IInitializeWithWindow;
use windows::Win32::UI::WindowsAndMessaging::{
    CallNextHookEx, GetWindowThreadProcessId, IsWindow, PostThreadMessageW, RegisterWindowMessageW,
    SetWindowsHookExW, UnhookWindowsHookEx, HHOOK, MSG, PM_REMOVE, WH_GETMESSAGE,
};
use windows_collections::IIterable;
use windows_core::{w, Interface, GUID, HRESULT, HSTRING, PCWSTR};
use windows_future::IAsyncOperation;

const APPMODEL_ERROR_NO_PACKAGE: u32 = 15700;
/// ERROR_INVALID_WINDOW_HANDLE: what the Store answers a purchase requested off its window's UI thread.
const INVALID_WINDOW_HANDLE: HRESULT = HRESULT(0x8007_0578_u32 as i32);
/// How long a purchase the Store answered Succeeded waits for its license to be listed.
const LICENSE_WAIT: Duration = Duration::from_secs(10);
/// How long a purchase waits for its window's UI thread to take it (Windows calls a window that
/// reads no message for 5 s not responding).
const UI_WAIT: Duration = Duration::from_secs(10);
/// HRESULT_FROM_WIN32(ERROR_TIMEOUT).
const TIMEOUT: HRESULT = HRESULT(0x8007_05B4_u32 as i32);

pub(crate) const UNPACKAGED: &str = "Windows.Services.Store only serves apps with package identity: package the app as MSIX (tarve package --format msix), associate it with its product in Partner Center and install it from the Store (or a Store flight). Unpackaged apps cannot make in-app purchases.";

/// One StoreContext per window its dialogs belong to (IInitializeWithWindow takes one owner per context); 0: none.
static CONTEXTS: Mutex<Vec<(isize, StoreContext)>> = Mutex::new(Vec::new());
/// How many times the user's licenses changed (OfflineLicensesChanged), for purchases waiting on theirs.
static LICENSES: (Mutex<u64>, Condvar) = (Mutex::new(0), Condvar::new());

fn packaged() -> bool {
    let mut length = 0u32;
    // SAFETY: asks for the length only.
    let status = unsafe { GetCurrentPackageFullName(&mut length, None) };
    status.0 != APPMODEL_ERROR_NO_PACKAGE
}

/// Pins the library: request threads may outlive the app, which unloads plugin libraries when it closes.
pub(crate) fn open() -> i32 {
    let mut module = HMODULE::default();
    // SAFETY: an address inside this library; the handle is not released (pinned).
    let pinned = unsafe {
        GetModuleHandleExW(
            GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS | GET_MODULE_HANDLE_EX_FLAG_PIN,
            PCWSTR(open as *const () as *const u16),
            &mut module,
        )
    };
    if pinned.is_ok() {
        0
    } else {
        -3
    }
}

pub(crate) fn request(id: u64, request: Value) {
    std::thread::spawn(move || {
        // SAFETY: joins this new thread to the MTA (WinRT calls need an apartment).
        let _ = unsafe { RoInitialize(RO_INIT_MULTITHREADED) };
        reply(id, handle(&request));
    });
}

fn failure(error: windows_core::Error) -> Failure {
    let response_code = Some(i64::from(error.code().0));
    if error.code() == INVALID_WINDOW_HANDLE {
        return Failure {
            code: "developer-error",
            message: "The Microsoft Store opens its purchase dialog only for an open window of the app, from that window's UI thread (0x80070578, ERROR_INVALID_WINDOW_HANDLE).".into(),
            response_code,
        };
    }
    let message = error.message();
    Failure {
        code: "error",
        message: if message.is_empty() {
            format!("{:?}", error.code())
        } else {
            message
        },
        response_code,
    }
}

fn extended(error: HRESULT) -> Result<(), Failure> {
    if error.is_ok() {
        Ok(())
    } else {
        Err(failure(windows_core::Error::from_hresult(error)))
    }
}

fn handle(request: &Value) -> Result<Value, Failure> {
    if !packaged() {
        return Err(Failure::new("unsupported", UNPACKAGED));
    }
    let window = request["window"]
        .as_str()
        .and_then(|window| window.parse::<isize>().ok())
        .unwrap_or(0);
    let context = context(window).map_err(failure)?;
    match request["op"].as_str().unwrap_or_default() {
        "connect" => Ok(Value::Null),
        "products" => products(&context, &request["products"]),
        "purchase" => purchase(&context, window, &request["product"], &request["options"]),
        "owned" => owned(&context).map(Value::Array),
        // The Store has nothing to acknowledge: durables and subscriptions are licensed once paid.
        "acknowledge" => Ok(Value::Null),
        "consume" => consume(&context, &request["purchase"]),
        "storeIdKey" => store_id_key(&context, request),
        op => Err(Failure::new(
            "developer-error",
            format!("Unknown request {op}"),
        )),
    }
}

/// The StoreContext whose dialogs belong to `window` (the app's window the request names; 0: none).
fn context(window: isize) -> windows_core::Result<StoreContext> {
    let mut contexts = CONTEXTS.lock().unwrap_or_else(PoisonError::into_inner);
    if let Some((_, context)) = contexts.iter().find(|(owner, _)| *owner == window) {
        return Ok(context.clone());
    }
    let context = StoreContext::GetDefault()?;
    if window != 0 {
        let initialize: IInitializeWithWindow = context.cast()?;
        // SAFETY: the app's top-level window handle (app.nativeHandle()).
        unsafe { initialize.Initialize(HWND(window as *mut _)) }?;
    }
    // The first context reports license changes; the others would repeat them.
    if contexts.is_empty() {
        context.OfflineLicensesChanged(&TypedEventHandler::new(|_, _| {
            licenses_changed();
            Ok(())
        }))?;
    }
    contexts.push((window, context.clone()));
    Ok(context)
}

fn licenses_changed() {
    *LICENSES.0.lock().unwrap_or_else(PoisonError::into_inner) += 1;
    LICENSES.1.notify_all();
    send(&json!({ "event": "changed" }));
}

fn license_changes() -> u64 {
    *LICENSES.0.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Waits until the licenses changed since `seen`, or `deadline`; whether they did.
fn license_changed_since(seen: u64, deadline: Instant) -> bool {
    let changes = LICENSES.0.lock().unwrap_or_else(PoisonError::into_inner);
    let timeout = deadline.saturating_duration_since(Instant::now());
    let (changes, _) = LICENSES
        .1
        .wait_timeout_while(changes, timeout, |changes| *changes == seen)
        .unwrap_or_else(PoisonError::into_inner);
    *changes != seen
}

fn this_module() -> windows_core::Result<HMODULE> {
    let mut module = HMODULE::default();
    // SAFETY: an address inside this library; the reference count is left as it is.
    unsafe {
        GetModuleHandleExW(
            GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS | GET_MODULE_HANDLE_EX_FLAG_UNCHANGED_REFCOUNT,
            PCWSTR(this_module as *const () as *const u16),
            &mut module,
        )
    }?;
    Ok(module)
}

/// The thread message `run_hook` runs work for; its lParam is the work's token in `WAITING`.
fn run_message() -> u32 {
    static MESSAGE: OnceLock<u32> = OnceLock::new();
    // SAFETY: a NUL-terminated name.
    *MESSAGE.get_or_init(|| unsafe { RegisterWindowMessageW(w!("TarvePluginPurchasesRun")) })
}

type Job = Box<dyn FnOnce() + Send>;

/// Work posted to a UI thread and not taken yet, by token.
static WAITING: Mutex<Vec<(isize, Job)>> = Mutex::new(Vec::new());
static TOKENS: AtomicIsize = AtomicIsize::new(1);

fn wait_for_ui(job: Job) -> isize {
    let token = TOKENS.fetch_add(1, Ordering::Relaxed);
    WAITING
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .push((token, job));
    token
}

fn take(token: isize) -> Option<Job> {
    let mut waiting = WAITING.lock().unwrap_or_else(PoisonError::into_inner);
    let index = waiting.iter().position(|(waiting, _)| *waiting == token)?;
    Some(waiting.swap_remove(index).1)
}

unsafe extern "system" fn run_hook(code: i32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    if code >= 0 && wparam.0 == PM_REMOVE.0 as usize {
        // SAFETY: WH_GETMESSAGE hands the message the thread takes from its queue.
        let message = unsafe { &*(lparam.0 as *const MSG) };
        // Any thread can post this message, and a call that stopped waiting leaves its own behind:
        // only the token of work still waiting runs anything.
        if message.message == run_message() {
            if let Some(job) = take(message.lParam.0) {
                job();
            }
        }
    }
    // SAFETY: passes the hook's arguments on.
    unsafe { CallNextHookEx(None, code, wparam, lparam) }
}

/// A kernel object's handle, closed with its last owner.
struct Kernel(HANDLE);

// SAFETY: kernel object handles are used and closed from any thread.
unsafe impl Send for Kernel {}
// SAFETY: as above.
unsafe impl Sync for Kernel {}

impl Drop for Kernel {
    fn drop(&mut self) {
        // SAFETY: a handle this owns.
        let _ = unsafe { CloseHandle(self.0) };
    }
}

struct Hook(HHOOK);

impl Drop for Hook {
    fn drop(&mut self) {
        // SAFETY: a hook this set.
        let _ = unsafe { UnhookWindowsHookEx(self.0) };
    }
}

/// Runs `work` on the thread that owns `window` (its UI thread) and answers its result. The work
/// is posted to that thread and a hook there, set for this call only, runs it as the thread's
/// message loop takes it: outside any message another thread sent, where COM refuses calls out
/// of the UI thread's apartment (0x8001010D). Waits `wait` at most for the thread to take it.
pub(crate) fn on_window_thread<T: Send + 'static>(
    window: HWND,
    wait: Duration,
    work: impl FnOnce() -> T + Send + 'static,
) -> windows_core::Result<T> {
    let closed = |reason: &str| windows_core::Error::new(INVALID_WINDOW_HANDLE, reason);
    // SAFETY: any handle; 0 when it is no window.
    let thread = unsafe { GetWindowThreadProcessId(window, None) };
    if thread == 0 {
        return Err(closed("no such window"));
    }
    // SAFETY: no arguments.
    if thread == unsafe { GetCurrentThreadId() } {
        return Ok(work());
    }
    // SAFETY: a thread of this process, opened to learn when it ends.
    let ended = Kernel(unsafe { OpenThread(THREAD_SYNCHRONIZE, false, thread) }?);
    // SAFETY: an unnamed manual-reset event, not set.
    let done = Arc::new(Kernel(unsafe {
        CreateEventW(None, true, false, PCWSTR::null())
    }?));
    let (sender, receiver) = mpsc::channel();
    let (owner, signal) = (window.0 as isize, Arc::clone(&done));
    let token = wait_for_ui(Box::new(move || {
        // SAFETY: any handle.
        let open = unsafe { IsWindow(Some(HWND(owner as *mut _))) }.as_bool();
        let _ = sender.send(if open {
            Ok(work())
        } else {
            Err(closed("the window closed before it took the request"))
        });
        // SAFETY: the event this work shares with its call.
        let _ = unsafe { SetEvent(signal.0) };
    }));
    let waited = (|| {
        // SAFETY: run_hook is in this library, which stays loaded (open pins it).
        let _hook = Hook(unsafe {
            SetWindowsHookExW(
                WH_GETMESSAGE,
                Some(run_hook),
                Some(HINSTANCE(this_module()?.0)),
                thread,
            )
        }?);
        // SAFETY: a thread with a message queue (it owns a window).
        unsafe { PostThreadMessageW(thread, run_message(), WPARAM(0), LPARAM(token)) }?;
        // SAFETY: handles this call owns.
        match unsafe { WaitForMultipleObjects(&[done.0, ended.0], false, wait.as_millis() as u32) }
        {
            WAIT_FAILED => Err(windows_core::Error::from_thread()),
            waited => Ok(waited),
        }
    })();
    // From here on the work runs only if the thread took it already.
    drop(take(token));
    match (receiver.try_recv(), waited?) {
        (Ok(result), _) => result,
        (Err(_), WAIT_TIMEOUT) => Err(windows_core::Error::new(
            TIMEOUT,
            format!(
                "The window's UI thread did not take the purchase request within {} s",
                wait.as_secs()
            ),
        )),
        (Err(_), _) => Err(closed(
            "the window's thread ended before it took the request",
        )),
    }
}

fn kinds() -> IIterable<HSTRING> {
    IIterable::from(vec![
        HSTRING::from("Consumable"),
        HSTRING::from("UnmanagedConsumable"),
        HSTRING::from("Durable"),
    ])
}

fn query(
    result: StoreProductQueryResult,
) -> windows_core::Result<Result<Vec<StoreProduct>, Failure>> {
    if let Err(error) = extended(result.ExtendedError()?) {
        return Ok(Err(error));
    }
    Ok(Ok(result
        .Products()?
        .First()?
        .map(|pair| pair.Value())
        .collect::<windows_core::Result<Vec<_>>>()?))
}

fn associated(context: &StoreContext) -> Result<Vec<StoreProduct>, Failure> {
    query(
        context
            .GetAssociatedStoreProductsAsync(&kinds())
            .and_then(|operation| operation.join())
            .map_err(failure)?,
    )
    .map_err(failure)?
}

fn consumable(kind: &str) -> bool {
    kind == "Consumable" || kind == "UnmanagedConsumable"
}

/// An ISO 8601 duration: 1 Month → "P1M".
pub(crate) fn iso_period(count: u32, unit: StoreDurationUnit) -> String {
    match unit {
        StoreDurationUnit::Minute => format!("PT{count}M"),
        StoreDurationUnit::Hour => format!("PT{count}H"),
        StoreDurationUnit::Day => format!("P{count}D"),
        StoreDurationUnit::Week => format!("P{count}W"),
        StoreDurationUnit::Month => format!("P{count}M"),
        _ => format!("P{count}Y"),
    }
}

fn subscription_offer(sku: &StoreSku) -> windows_core::Result<Value> {
    let info = sku.SubscriptionInfo()?;
    let price = sku.Price()?;
    let mut phases = Vec::new();
    if info.HasTrialPeriod()? {
        // The Store gives no formatted free price.
        phases.push(json!({ "price": "", "priceMicros": 0, "period": iso_period(info.TrialPeriod()?, info.TrialPeriodUnit()?), "cycles": 1 }));
    }
    phases.push(json!({
        "price": price.FormattedPrice()?.to_string(),
        "currency": price.CurrencyCode()?.to_string(),
        "period": iso_period(info.BillingPeriod()?, info.BillingPeriodUnit()?),
    }));
    Ok(json!({ "token": sku.StoreId()?.to_string(), "tags": [], "phases": phases }))
}

fn product_json(product: &StoreProduct) -> windows_core::Result<Value> {
    let kind = product.ProductKind()?.to_string();
    let subscriptions = product
        .Skus()?
        .into_iter()
        .filter(|sku| sku.IsSubscription().unwrap_or(false))
        .map(|sku| subscription_offer(&sku))
        .collect::<windows_core::Result<Vec<_>>>()?;
    let token = product.InAppOfferToken()?.to_string();
    let store_id = product.StoreId()?.to_string();
    let price = product.Price()?;
    let mut value = json!({
        "id": if token.is_empty() { store_id.clone() } else { token },
        "type": if consumable(&kind) { "consumable" } else if subscriptions.is_empty() { "non-consumable" } else { "subscription" },
        "title": product.Title()?.to_string(),
        "description": product.Description()?.to_string(),
        "price": price.FormattedPrice()?.to_string(),
        "currency": price.CurrencyCode()?.to_string(),
        "storeId": store_id,
    });
    if !subscriptions.is_empty() {
        value["offers"] = Value::Array(subscriptions);
    }
    Ok(value)
}

/// Whether `product` is the one the app calls `id`: its in-app offer token, else its Store ID.
fn matches(product: &StoreProduct, id: &str) -> bool {
    product
        .InAppOfferToken()
        .map(|token| token == id)
        .unwrap_or(false)
        || product.StoreId().map(|store| store == id).unwrap_or(false)
}

fn products(context: &StoreContext, requests: &Value) -> Result<Value, Failure> {
    let available = associated(context)?;
    let mut found = Vec::new();
    for request in requests.as_array().map(Vec::as_slice).unwrap_or_default() {
        let id = request["id"].as_str().unwrap_or_default();
        if let Some(product) = available.iter().find(|product| matches(product, id)) {
            let mut value = product_json(product).map_err(failure)?;
            value["id"] = json!(id);
            found.push(value);
        }
    }
    Ok(Value::Array(found))
}

fn find_product(context: &StoreContext, store_id: &str) -> Result<StoreProduct, Failure> {
    for product in associated(context)? {
        if product.StoreId().map_err(failure)? == store_id {
            return Ok(product);
        }
    }
    Err(Failure::new(
        "item-unavailable",
        format!("The Microsoft Store does not sell {store_id} to this app"),
    ))
}

fn purchase(
    context: &StoreContext,
    window: isize,
    product: &Value,
    options: &Value,
) -> Result<Value, Failure> {
    let id = product["id"].as_str().unwrap_or_default().to_owned();
    let store_id = product["storeId"].as_str().unwrap_or(&id).to_owned();
    if window == 0 {
        return Err(Failure::new(
            "developer-error",
            "The Microsoft Store's purchase dialog needs an open window of the app.",
        ));
    }
    let offer = options["offer"].as_str().map(str::to_owned);
    let sku = match &offer {
        Some(offer) => {
            let mut skus = find_product(context, &store_id)?
                .Skus()
                .map_err(failure)?
                .into_iter();
            Some(
                skus.find(|sku| sku.StoreId().is_ok_and(|sku| sku == offer.as_str()))
                    .ok_or_else(|| {
                        Failure::new("item-unavailable", format!("{id} has no offer {offer}"))
                    })?,
            )
        }
        None => None,
    };
    let requested = {
        let (context, store_id) = (context.clone(), HSTRING::from(store_id.as_str()));
        on_window_thread(
            HWND(window as *mut _),
            UI_WAIT,
            move || -> windows_core::Result<IAsyncOperation<StorePurchaseResult>> {
                match sku {
                    Some(sku) => sku.RequestPurchaseAsync(),
                    None => context.RequestPurchaseAsync(&store_id),
                }
            },
        )
    };
    let result = requested
        .and_then(|operation| operation?.join())
        .map_err(failure)?;
    let status = result.Status().map_err(failure)?;
    let failed = |code: &'static str, message: &str| {
        let error = result
            .ExtendedError()
            .map(|error| i64::from(error.0))
            .unwrap_or(0);
        json!({ "status": "failed", "productId": id, "code": code, "message": message, "responseCode": error })
    };
    Ok(match status {
        StorePurchaseStatus::Succeeded => {
            let listed = || -> Result<Vec<Value>, Failure> {
                Ok(owned(context)?
                    .into_iter()
                    .filter(|purchase| purchase["verification"]["storeId"] == json!(store_id))
                    .map(|mut purchase| {
                        purchase["productId"] = json!(id);
                        purchase
                    })
                    .collect())
            };
            let answered = || unlisted(context, &id, &store_id, offer.as_deref());
            json!({ "status": "purchased", "purchases": succeeded(listed, answered, Instant::now() + LICENSE_WAIT)? })
        }
        StorePurchaseStatus::AlreadyPurchased => {
            failed("already-owned", &format!("{id} is already owned"))
        }
        StorePurchaseStatus::NotPurchased => json!({ "status": "cancelled", "productId": id }),
        StorePurchaseStatus::NetworkError => {
            failed("network", "The Microsoft Store could not be reached")
        }
        _ => failed(
            "service-unavailable",
            "The Microsoft Store answered with a server error",
        ),
    })
}

/// The purchases a flow the Store answered Succeeded made: as the Store lists them, waiting while
/// it does not yet for its licenses to change, until `deadline`; then as the flow made it. Never none.
fn succeeded(
    mut listed: impl FnMut() -> Result<Vec<Value>, Failure>,
    unlisted: impl FnOnce() -> Result<Value, Failure>,
    deadline: Instant,
) -> Result<Vec<Value>, Failure> {
    loop {
        let seen = license_changes();
        let found = listed()?;
        if !found.is_empty() {
            return Ok(found);
        }
        if !license_changed_since(seen, deadline) {
            return Ok(vec![unlisted()?]);
        }
    }
}

/// A paid purchase of add-on `store_id` the Store does not list yet, with the token its license
/// will have: the offer's SKU, else the add-on's (one SKU), or the add-on for a Store-managed consumable.
fn unlisted(
    context: &StoreContext,
    id: &str,
    store_id: &str,
    offer: Option<&str>,
) -> Result<Value, Failure> {
    let product = find_product(context, store_id)?;
    let read = || -> windows_core::Result<Value> {
        let kind = product.ProductKind()?.to_string();
        if kind == "Consumable" {
            return Ok(consumable_json(id, store_id, 1, GUID::new()?));
        }
        let skus = product.Skus()?;
        let sku = match offer {
            Some(offer) => offer.to_owned(),
            None => skus.GetAt(0)?.StoreId()?.to_string(),
        };
        let subscription = skus
            .into_iter()
            .any(|sku| sku.IsSubscription().unwrap_or(false));
        Ok(purchase_json(id, store_id, &kind, &sku, subscription))
    };
    read().map_err(failure)
}

/// Milliseconds since the Unix epoch.
pub(crate) fn unix_ms(time: DateTime) -> i64 {
    (time.UniversalTime - 116_444_736_000_000_000) / 10_000
}

/// A licensed add-on (durable, subscription, developer-managed consumable) as a StorePurchase: its token is the SKU's Store ID.
pub(crate) fn purchase_json(
    id: &str,
    store_id: &str,
    kind: &str,
    sku: &str,
    subscription: bool,
) -> Value {
    json!({
        "productId": id, "kind": if subscription { "subscription" } else { kind_type(kind) }, "state": "purchased",
        "token": sku, "quantity": 1, "finished": !consumable(kind),
        "verification": { "store": "microsoft-store", "storeId": store_id, "skuStoreId": sku },
    })
}

/// A Store-managed consumable's unfulfilled balance as a StorePurchase, with the fulfillment's tracking id.
pub(crate) fn consumable_json(id: &str, store_id: &str, quantity: u32, tracking: GUID) -> Value {
    json!({
        "productId": id, "kind": "consumable", "state": "purchased", "token": store_id, "quantity": quantity, "finished": false,
        "verification": { "store": "microsoft-store", "storeId": store_id, "trackingId": format!("{tracking:?}") },
    })
}

/// The tracking id a fulfillment reports: the purchase's own, so a retried fulfillment is the same one.
pub(crate) fn tracking_id(purchase: &Value) -> windows_core::Result<GUID> {
    match purchase["verification"]["trackingId"]
        .as_str()
        .and_then(|text| GUID::try_from(text).ok())
    {
        Some(tracking) => Ok(tracking),
        None => GUID::new(),
    }
}

fn license_json(
    id: String,
    store_id: String,
    kind: &str,
    license: &StoreLicense,
    subscription: bool,
) -> windows_core::Result<Value> {
    let mut value = purchase_json(
        &id,
        &store_id,
        kind,
        &license.SkuStoreId()?.to_string(),
        subscription,
    );
    if subscription {
        value["expiresAt"] = json!(unix_ms(license.ExpirationDate()?));
    }
    Ok(value)
}

fn kind_type(kind: &str) -> &'static str {
    if consumable(kind) {
        "consumable"
    } else {
        "non-consumable"
    }
}

/// The user's add-ons: active durables and subscriptions, and consumables not yet fulfilled.
fn owned(context: &StoreContext) -> Result<Vec<Value>, Failure> {
    let collection = query(
        context
            .GetUserCollectionAsync(&kinds())
            .and_then(|operation| operation.join())
            .map_err(failure)?,
    )
    .map_err(failure)??;
    let licenses = context
        .GetAppLicenseAsync()
        .and_then(|operation| operation.join())
        .and_then(|license| license.AddOnLicenses())
        .map_err(failure)?;
    let mut purchases = Vec::new();
    for product in collection {
        let read = || -> windows_core::Result<Option<Value>> {
            let kind = product.ProductKind()?.to_string();
            let store_id = product.StoreId()?.to_string();
            let token = product.InAppOfferToken()?.to_string();
            let id = if token.is_empty() {
                store_id.clone()
            } else {
                token
            };
            if kind == "Consumable" {
                // Store-managed: the balance the user bought and the app has not fulfilled.
                let balance = context
                    .GetConsumableBalanceRemainingAsync(&HSTRING::from(store_id.as_str()))?
                    .join()?;
                if balance.Status()? != StoreConsumableStatus::Succeeded
                    || balance.BalanceRemaining()? == 0
                {
                    return Ok(None);
                }
                return Ok(Some(consumable_json(
                    &id,
                    &store_id,
                    balance.BalanceRemaining()?,
                    GUID::new()?,
                )));
            }
            let subscription = product
                .Skus()?
                .into_iter()
                .any(|sku| sku.IsSubscription().unwrap_or(false));
            for pair in licenses.First()? {
                let license = pair.Value()?;
                if license.IsActive()?
                    && license
                        .SkuStoreId()?
                        .to_string()
                        .starts_with(store_id.as_str())
                {
                    return Ok(Some(license_json(
                        id,
                        store_id,
                        &kind,
                        &license,
                        subscription,
                    )?));
                }
            }
            Ok(None)
        };
        if let Some(purchase) = read().map_err(failure)? {
            purchases.push(purchase);
        }
    }
    Ok(purchases)
}

fn consume(context: &StoreContext, purchase: &Value) -> Result<Value, Failure> {
    let store_id = purchase["verification"]["storeId"]
        .as_str()
        .unwrap_or_default();
    let quantity = purchase["quantity"].as_u64().unwrap_or(1) as u32;
    let tracking = tracking_id(purchase).map_err(failure)?;
    let result = context
        .ReportConsumableFulfillmentAsync(&HSTRING::from(store_id), quantity, tracking)
        .and_then(|operation| operation.join())
        .map_err(failure)?;
    match result.Status().map_err(failure)? {
        StoreConsumableStatus::Succeeded => Ok(Value::Null),
        StoreConsumableStatus::InsufficentQuantity => Err(Failure::new(
            "not-owned",
            format!("{store_id} has less than {quantity} left to fulfill"),
        )),
        StoreConsumableStatus::NetworkError => Err(Failure::new(
            "network",
            "The Microsoft Store could not be reached",
        )),
        _ => {
            extended(result.ExtendedError().map_err(failure)?)?;
            Err(Failure::new(
                "service-unavailable",
                "The Microsoft Store answered with a server error",
            ))
        }
    }
}

fn store_id_key(context: &StoreContext, request: &Value) -> Result<Value, Failure> {
    let ticket = HSTRING::from(request["serviceTicket"].as_str().unwrap_or_default());
    let user = HSTRING::from(request["publisherUserId"].as_str().unwrap_or_default());
    let operation = match request["kind"].as_str() {
        Some("collections") => context.GetCustomerCollectionsIdAsync(&ticket, &user),
        Some("purchase") => context.GetCustomerPurchaseIdAsync(&ticket, &user),
        _ => {
            return Err(Failure::new(
                "developer-error",
                "storeIdKey kind is \"collections\" or \"purchase\"",
            ))
        }
    };
    let key = operation
        .and_then(|operation| operation.join())
        .map_err(failure)?;
    Ok(Value::String(key.to_string()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn periods_and_times() {
        assert_eq!(iso_period(1, StoreDurationUnit::Month), "P1M");
        assert_eq!(iso_period(7, StoreDurationUnit::Day), "P7D");
        assert_eq!(iso_period(1, StoreDurationUnit::Year), "P1Y");
        assert_eq!(iso_period(30, StoreDurationUnit::Minute), "PT30M");
        assert_eq!(
            unix_ms(DateTime {
                UniversalTime: 116_444_736_000_000_000
            }),
            0
        );
        assert_eq!(
            unix_ms(DateTime {
                UniversalTime: 116_444_736_000_000_000 + 10_000
            }),
            1
        );
    }

    #[test]
    fn an_unpackaged_process_is_unsupported() {
        // cargo test runs unpackaged.
        assert!(!packaged());
        let answer = handle(&json!({ "id": 1, "op": "connect" })).unwrap_err();
        assert_eq!(answer.code, "unsupported");
        assert_eq!(answer.message, UNPACKAGED);
    }

    use std::sync::atomic::{AtomicBool, AtomicUsize};
    use windows::Win32::Foundation::E_NOTIMPL;
    use windows::Win32::System::Com::{
        CoCreateInstance, CoInitializeEx, CoUninitialize, IDispatch, IDispatch_Impl,
        IGlobalInterfaceTable, ITypeInfo, CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED,
        COINIT_MULTITHREADED, DISPATCH_FLAGS, DISPPARAMS, EXCEPINFO,
    };
    use windows::Win32::System::Variant::VARIANT;
    use windows::Win32::UI::WindowsAndMessaging::{
        CreateWindowExW, DestroyWindow, DispatchMessageW, GetMessageW, PeekMessageW, WaitMessage,
        HWND_MESSAGE, PM_NOREMOVE, WINDOW_EX_STYLE, WINDOW_STYLE, WM_QUIT,
    };
    use windows_core::implement;

    /// CLSID_StdGlobalInterfaceTable.
    const GLOBAL_INTERFACE_TABLE: GUID = GUID::from_u128(0x0000_0323_0000_0000_c000_0000_0000_0046);

    /// A COM object of the multithreaded apartment: a window's thread calls it through a proxy, as
    /// the Store's purchase request calls out of the UI thread's apartment.
    #[implement(IDispatch, Agile = false)]
    struct Elsewhere;

    impl IDispatch_Impl for Elsewhere_Impl {
        fn GetTypeInfoCount(&self) -> windows_core::Result<u32> {
            Ok(1)
        }
        fn GetTypeInfo(&self, _: u32, _: u32) -> windows_core::Result<ITypeInfo> {
            Err(E_NOTIMPL.into())
        }
        fn GetIDsOfNames(
            &self,
            _: *const GUID,
            _: *const PCWSTR,
            _: u32,
            _: u32,
            _: *mut i32,
        ) -> windows_core::Result<()> {
            Err(E_NOTIMPL.into())
        }
        fn Invoke(
            &self,
            _: i32,
            _: *const GUID,
            _: u32,
            _: DISPATCH_FLAGS,
            _: *const DISPPARAMS,
            _: *mut VARIANT,
            _: *mut EXCEPINFO,
            _: *mut u32,
        ) -> windows_core::Result<()> {
            Err(E_NOTIMPL.into())
        }
    }

    /// What a test window's thread does before it reads its messages.
    enum Before {
        Nothing,
        Run(Box<dyn FnOnce() + Send>),
        /// Waits until the test releases it.
        Held(mpsc::Receiver<()>),
        /// Once a request waits in its queue: closes the window, then reads.
        CloseOnRequest,
        /// Once a request waits in its queue: closes the window and ends.
        EndOnRequest,
    }

    /// A window on a thread of its own that pumps messages, as an app's UI thread does.
    struct TestWindow {
        window: isize,
        thread: u32,
        release: Option<mpsc::Sender<()>>,
        pump: Option<std::thread::JoinHandle<()>>,
    }

    impl TestWindow {
        fn open() -> TestWindow {
            TestWindow::with(Before::Nothing, None)
        }

        fn held() -> TestWindow {
            let (release, held) = mpsc::channel();
            TestWindow::with(Before::Held(held), Some(release))
        }

        fn with(before: Before, release: Option<mpsc::Sender<()>>) -> TestWindow {
            let (sender, receiver) = mpsc::channel();
            let pump = std::thread::spawn(move || {
                // SAFETY: a single-threaded apartment, as winit's UI thread is (OleInitialize), and a
                // message-only window of a system class, both closed on this thread.
                unsafe {
                    CoInitializeEx(None, COINIT_APARTMENTTHREADED)
                        .ok()
                        .expect("a single-threaded apartment");
                    let window = CreateWindowExW(
                        WINDOW_EX_STYLE(0),
                        w!("STATIC"),
                        w!(""),
                        WINDOW_STYLE(0),
                        0,
                        0,
                        0,
                        0,
                        Some(HWND_MESSAGE),
                        None,
                        None,
                        None,
                    )
                    .expect("a message-only window");
                    let before = match before {
                        Before::Run(setup) => {
                            setup();
                            Before::Nothing
                        }
                        before => before,
                    };
                    sender
                        .send((window.0 as isize, GetCurrentThreadId()))
                        .expect("the test waits");
                    let mut message = MSG::default();
                    match before {
                        Before::Nothing | Before::Run(_) => {}
                        Before::Held(held) => {
                            let _ = held.recv();
                        }
                        Before::CloseOnRequest | Before::EndOnRequest => {
                            while !PeekMessageW(
                                &mut message,
                                None,
                                run_message(),
                                run_message(),
                                PM_NOREMOVE,
                            )
                            .as_bool()
                            {
                                WaitMessage().expect("a message arrives");
                            }
                            DestroyWindow(window).expect("the window closes");
                            if matches!(before, Before::EndOnRequest) {
                                CoUninitialize();
                                return;
                            }
                        }
                    }
                    while GetMessageW(&mut message, None, 0, 0).as_bool() {
                        DispatchMessageW(&message);
                    }
                    let _ = DestroyWindow(window);
                    CoUninitialize();
                }
            });
            let (window, thread) = receiver.recv().expect("the window opened");
            TestWindow {
                window,
                thread,
                release,
                pump: Some(pump),
            }
        }

        fn handle(&self) -> HWND {
            HWND(self.window as *mut _)
        }

        fn release(&mut self) {
            self.release = None;
        }
    }

    impl Drop for TestWindow {
        fn drop(&mut self) {
            self.release();
            // SAFETY: the pump thread's queue, if it still runs.
            let _ = unsafe { PostThreadMessageW(self.thread, WM_QUIT, WPARAM(0), LPARAM(0)) };
            let _ = self.pump.take().map(std::thread::JoinHandle::join);
        }
    }

    #[test]
    fn a_run_message_runs_only_the_work_its_token_names() {
        let runs = Arc::new(AtomicUsize::new(0));
        let counted = Arc::clone(&runs);
        let token = wait_for_ui(Box::new(move || {
            counted.fetch_add(1, Ordering::SeqCst);
        }));
        let stale = wait_for_ui(Box::new(|| {
            panic!("a call that stopped waiting took its work back")
        }));
        drop(take(stale));
        let read = |lparam: isize| {
            let mut message = MSG {
                message: run_message(),
                lParam: LPARAM(lparam),
                ..MSG::default()
            };
            // SAFETY: a message as WH_GETMESSAGE hands it.
            unsafe {
                run_hook(
                    0,
                    WPARAM(PM_REMOVE.0 as usize),
                    LPARAM(&mut message as *mut MSG as isize),
                )
            };
        };
        // Any thread can post the message, with any lParam.
        for lparam in [0, -1, isize::MIN, stale, &runs as *const _ as isize] {
            read(lparam);
        }
        assert_eq!(runs.load(Ordering::SeqCst), 0);
        read(token);
        read(token);
        assert_eq!(runs.load(Ordering::SeqCst), 1);
    }

    #[test]
    fn a_ui_thread_that_does_not_take_the_request_in_time_never_runs_it() {
        let mut window = TestWindow::held();
        let ran = Arc::new(AtomicBool::new(false));
        let (answer, answered) = mpsc::channel();
        let (handle, flag) = (window.window, Arc::clone(&ran));
        std::thread::spawn(move || {
            let _ = answer.send(
                on_window_thread(HWND(handle as *mut _), Duration::ZERO, move || {
                    flag.store(true, Ordering::SeqCst)
                })
                .map_err(|error| error.code()),
            );
        });
        // Without its bound the call would wait for the held thread forever.
        assert_eq!(
            answered
                .recv_timeout(Duration::from_secs(5))
                .expect("the call answers"),
            Err(TIMEOUT)
        );
        window.release();
        // The thread reads its queue in order: once it ran this, it read the request that timed out.
        assert_eq!(
            on_window_thread(window.handle(), UI_WAIT, || ()).map_err(|error| error.code()),
            Ok(())
        );
        assert!(!ran.load(Ordering::SeqCst));
    }

    #[test]
    fn a_window_that_closes_or_a_ui_thread_that_ends_before_taking_the_request_is_a_developer_error(
    ) {
        for before in [Before::CloseOnRequest, Before::EndOnRequest] {
            let window = TestWindow::with(before, None);
            let answer = on_window_thread(window.handle(), UI_WAIT, || ()).unwrap_err();
            assert_eq!(answer.code(), INVALID_WINDOW_HANDLE, "{answer:?}");
            assert_eq!(failure(answer).code, "developer-error");
        }
    }

    #[test]
    fn the_purchase_dialog_is_requested_on_the_windows_ui_thread() {
        let window = TestWindow::open();
        // SAFETY: no arguments.
        let ran_on = || unsafe { GetCurrentThreadId() };
        assert_eq!(
            on_window_thread(window.handle(), UI_WAIT, ran_on).unwrap(),
            window.thread
        );
        assert_eq!(
            on_window_thread(window.handle(), UI_WAIT, ran_on).unwrap(),
            window.thread
        );
        assert_ne!(window.thread, ran_on());
    }

    #[test]
    fn the_purchase_dialog_is_requested_where_the_ui_thread_can_call_out_of_its_apartment() {
        // COM refuses calls out of an apartment made while it handles a message another thread
        // sent (0x8001010D, RPC_E_CANTCALLOUT_ININPUTSYNCCALL).
        // SAFETY: this test's thread joins the MTA, the object's apartment, and stays in it.
        unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) }
            .ok()
            .unwrap();
        // SAFETY: the system's global interface table, an in-process free-threaded object.
        let table = || unsafe {
            CoCreateInstance::<_, IGlobalInterfaceTable>(
                &GLOBAL_INTERFACE_TABLE,
                None,
                CLSCTX_INPROC_SERVER,
            )
        };
        let object: IDispatch = Elsewhere.into();
        // SAFETY: an IDispatch registered as one.
        let cookie = unsafe {
            table()
                .unwrap()
                .RegisterInterfaceInGlobal(&object, &IDispatch::IID)
        }
        .unwrap();
        thread_local! {
            static PROXY: std::cell::RefCell<Option<IDispatch>> = const { std::cell::RefCell::new(None) };
        }
        // The window's thread holds a proxy to the object, as the UI thread holds the Store's objects.
        let window = TestWindow::with(
            Before::Run(Box::new(move || {
                let mut proxy: Option<IDispatch> = None;
                // SAFETY: the cookie names an IDispatch; Option<IDispatch> has the layout of its pointer.
                unsafe {
                    table().unwrap().GetInterfaceFromGlobal(
                        cookie,
                        &IDispatch::IID,
                        &mut proxy as *mut Option<IDispatch> as *mut *mut std::ffi::c_void,
                    )
                }
                .expect("a proxy");
                PROXY.with(|slot| *slot.borrow_mut() = proxy);
            })),
            None,
        );
        let called = on_window_thread(window.handle(), UI_WAIT, || {
            let proxy = PROXY
                .with(|slot| slot.take())
                .expect("the window thread's proxy");
            // SAFETY: a call through the proxy into the MTA.
            unsafe { proxy.GetTypeInfoCount() }
        })
        .and_then(|count| count);
        assert_eq!(
            called.as_ref().map_err(windows_core::Error::code),
            Ok(&1),
            "{called:?}"
        );
    }

    #[test]
    fn a_purchase_without_a_usable_window_says_so() {
        let error = on_window_thread(HWND(std::ptr::dangling_mut()), UI_WAIT, || ()).unwrap_err();
        assert_eq!(error.code(), INVALID_WINDOW_HANDLE);
        let answer = failure(error);
        assert_eq!(
            (answer.code, answer.response_code),
            ("developer-error", Some(i64::from(INVALID_WINDOW_HANDLE.0)))
        );
        assert!(answer.message.contains("0x80070578"), "{}", answer.message);
    }

    #[test]
    fn each_window_owns_its_own_store_context() {
        let (first, second) = (TestWindow::open(), TestWindow::open());
        let a = context(first.window).unwrap();
        assert_eq!(context(first.window).unwrap().as_raw(), a.as_raw());
        assert_ne!(context(second.window).unwrap().as_raw(), a.as_raw());
    }

    #[test]
    fn a_succeeded_purchase_waits_for_its_license_and_is_never_reported_empty() {
        let license = json!({ "token": "9N/0010" });
        let mut reads = 0;
        let listed = || {
            reads += 1;
            if reads == 1 {
                // The license arrives while the first read finds none.
                licenses_changed();
                return Ok(vec![]);
            }
            Ok(vec![license.clone()])
        };
        let far = Instant::now() + Duration::from_secs(3600);
        assert_eq!(
            succeeded(listed, || panic!("the license was listed"), far).unwrap(),
            vec![license.clone()]
        );
        let answered = purchase_json("remove_ads", "9N", "Durable", "9N/0010", false);
        assert_eq!(
            succeeded(|| Ok(vec![]), || Ok(answered.clone()), Instant::now()).unwrap(),
            vec![answered]
        );
    }

    #[test]
    fn a_retried_fulfillment_keeps_the_purchases_tracking_id() {
        let tracking = GUID::new().unwrap();
        let purchase = consumable_json("coins", "9P", 3, tracking);
        assert_eq!(tracking_id(&purchase).unwrap(), tracking);
        assert_eq!(tracking_id(&purchase).unwrap(), tracking);
        assert_ne!(tracking_id(&json!({})).unwrap(), GUID::zeroed());
    }
}
