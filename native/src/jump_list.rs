//! The app's jump list (`jumpList`, Windows): tasks, custom categories and the shell's recent
//! and frequent categories on the taskbar button's and Start menu entry's right-click menu.
//!
//! Each item is a shell link to the app's own command line (`launch`) plus its `args`, so
//! choosing one starts the app with them (a second instance; the app forwards them to the first
//! itself if it wants one). The list belongs to the process's AppUserModelID (the runtime sets
//! it before the window opens), is written by `ICustomDestinationList` on a thread of its own
//! (one list after another, in the order they were set; any window may set it), and stays after
//! the app exits; an empty list deletes it (as the Windows installer does on
//! uninstall). Items the user removed from a custom category since the last list are left out
//! (adding one fails the list) and reported in the answer's `removed`.
//!
//! Elsewhere the answer is `supported: false`: Linux has no jump list a running app can set;
//! `tarve package` writes jump-list tasks (package.json `tarve.jumpList`) into the desktop
//! entry's Actions instead.
use crate::event::{Event, JumpListAnswer, RemovedJumpListItem};
use crate::protocol::jump_list::{JumpList, JumpListItem};

/// `arg` quoted for `CommandLineToArgvW`: backslashes doubled before a quote (escaped) and at the
/// end, others kept.
#[cfg_attr(not(target_os = "windows"), allow(dead_code))]
pub(crate) fn quote_arg(arg: &str) -> String {
    let mut out = String::with_capacity(arg.len() + 2);
    out.push('"');
    let mut backslashes = 0;
    for c in arg.chars() {
        if c == '\\' {
            backslashes += 1;
            continue;
        }
        let escaped = if c == '"' {
            backslashes * 2 + 1
        } else {
            backslashes
        };
        out.extend(std::iter::repeat_n('\\', escaped));
        backslashes = 0;
        out.push(c);
    }
    out.extend(std::iter::repeat_n('\\', backslashes * 2));
    out.push('"');
    out
}

/// A link's arguments: the ones every item passes first, then the item's own.
#[cfg_attr(not(target_os = "windows"), allow(dead_code))]
pub(crate) fn arguments(leading: &[String], args: &[String]) -> String {
    leading
        .iter()
        .chain(args)
        .map(|arg| quote_arg(arg))
        .collect::<Vec<_>>()
        .join(" ")
}

/// The category items the user removed: those whose title and arguments match a removed link.
#[cfg_attr(not(target_os = "windows"), allow(dead_code))]
pub(crate) fn removed_items<'a>(
    list: &'a JumpList,
    removed: &[(String, String)],
) -> Vec<&'a JumpListItem> {
    let leading = list.launch.get(1..).unwrap_or_default();
    list.categories
        .iter()
        .flat_map(|category| &category.items)
        .filter(|item| {
            let args = arguments(leading, &item.args);
            removed
                .iter()
                .any(|(title, arguments)| *title == item.title && *arguments == args)
        })
        .collect()
}

/// The `jumpList` answer; `categories_hidden`: the categories were left out because the user
/// turned off recently opened items.
pub(crate) fn answer(
    list: &JumpList,
    supported: bool,
    removed: &[&JumpListItem],
    categories_hidden: bool,
    error: Option<String>,
) -> Event {
    Event::JumpList(JumpListAnswer {
        categories_hidden,
        error,
        removed: removed
            .iter()
            .map(|item| RemovedJumpListItem {
                args: item.args.clone(),
                title: item.title.clone(),
            })
            .collect(),
        request_id: list.request_id.clone(),
        supported,
    })
}

type Job = Box<dyn FnOnce() + Send>;

/// Runs `job` on the jump lists' thread once the jobs before it are done: lists set without
/// waiting for each other's answers are written one after another, in order, so the last stays.
#[cfg_attr(not(target_os = "windows"), allow(dead_code))]
fn in_order(job: Job) {
    use std::sync::OnceLock;
    use std::sync::mpsc::{Sender, channel};
    static JOBS: OnceLock<Sender<Job>> = OnceLock::new();
    let jobs = JOBS.get_or_init(|| {
        let (sender, jobs) = channel::<Job>();
        let _ = std::thread::Builder::new()
            .name("tarve-jump-list".into())
            .spawn(move || jobs.into_iter().for_each(|job| job()));
        sender
    });
    // No thread could be started: the job runs here.
    if let Err(unsent) = jobs.send(job) {
        (unsent.0)();
    }
}

/// Replaces the app's jump list; `answered` receives the `jumpList` answer (on another thread).
pub(crate) fn set(list: JumpList, answered: impl FnOnce(Event) + Send + 'static) {
    #[cfg(target_os = "windows")]
    in_order(Box::new(move || {
        let answer = match windows_impl::commit(&list) {
            Ok((removed, hidden)) => {
                answer(&list, true, &removed_items(&list, &removed), hidden, None)
            }
            Err(message) => answer(
                &list,
                true,
                &[],
                false,
                Some(format!("jump list: {message}")),
            ),
        };
        answered(answer);
    }));
    #[cfg(not(target_os = "windows"))]
    answered(answer(&list, false, &[], false, None));
}

#[cfg(target_os = "windows")]
mod windows_impl {
    use super::arguments;
    use crate::protocol::jump_list::{JumpList, JumpListItem, KnownCategory};
    use windows::Win32::Foundation::{E_ACCESSDENIED, E_OUTOFMEMORY};
    use windows::Win32::Storage::EnhancedStorage::{
        PKEY_AppUserModel_IsDestListSeparator, PKEY_Title,
    };
    use windows::Win32::System::Com::StructuredStorage::PROPVARIANT;
    use windows::Win32::System::Com::{
        CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED, CoCreateInstance, CoInitializeEx,
        CoTaskMemAlloc, CoTaskMemFree, CoUninitialize,
    };
    use windows::Win32::System::Variant::VT_LPWSTR;
    use windows::Win32::UI::Shell::Common::{IObjectArray, IObjectCollection};
    use windows::Win32::UI::Shell::PropertiesSystem::IPropertyStore;
    use windows::Win32::UI::Shell::{
        DestinationList, EnumerableObjectCollection, FOLDERID_Recent, ICustomDestinationList,
        IShellLinkW, KDC_FREQUENT, KDC_RECENT, KF_FLAG_CREATE, SHGetKnownFolderPath, ShellLink,
    };
    use windows::core::{HSTRING, Interface, PCWSTR, PWSTR};

    /// Writes `list`; returns the title and arguments of each link the user removed, and whether
    /// the categories were left out.
    pub(super) fn commit(list: &JumpList) -> Result<(Vec<(String, String)>, bool), String> {
        unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) }
            .ok()
            .map_err(|error| error.to_string())?;
        let result = write(list).map_err(|error| error.message());
        unsafe { CoUninitialize() };
        result
    }

    fn write(list: &JumpList) -> windows::core::Result<(Vec<(String, String)>, bool)> {
        let destinations: ICustomDestinationList =
            unsafe { CoCreateInstance(&DestinationList, None, CLSCTX_INPROC_SERVER) }?;
        if list.is_empty() {
            // The process's AppUserModelID.
            unsafe { destinations.DeleteList(PCWSTR::null()) }?;
            return Ok((Vec::new(), false));
        }
        // The list is stored under the user's Recent folder; in a profile where Explorer never
        // created it, CommitList fails with ERROR_PATH_NOT_FOUND.
        let recent = unsafe { SHGetKnownFolderPath(&FOLDERID_Recent, KF_FLAG_CREATE, None) }?;
        unsafe { CoTaskMemFree(Some(recent.0 as _)) };
        let mut slots = 0;
        let removed_links: IObjectArray = unsafe { destinations.BeginList(&mut slots) }?;
        let removed = removed(&removed_links)?;
        let mut hidden = false;
        let filled = (|| {
            let removed_items = super::removed_items(list, &removed);
            // E_ACCESSDENIED: the user turned off "Show recently opened items in Start, Jump
            // Lists and File Explorer", which hides every category; the tasks still show.
            let hide = |result: windows::core::Result<()>, hidden: &mut bool| match result {
                Err(error) if error.code() == E_ACCESSDENIED => {
                    *hidden = true;
                    Ok(())
                }
                other => other,
            };
            for category in &list.categories {
                let items = category.items.iter().filter(|item| {
                    !removed_items
                        .iter()
                        .any(|removed| std::ptr::eq(*removed, *item))
                });
                if hidden {
                    break;
                }
                if let Some(links) = collection(list, items)? {
                    hide(
                        unsafe {
                            destinations.AppendCategory(&HSTRING::from(&category.title), &links)
                        },
                        &mut hidden,
                    )?;
                }
            }
            for known in &list.known {
                if hidden {
                    break;
                }
                let category = match known {
                    KnownCategory::Recent => KDC_RECENT,
                    KnownCategory::Frequent => KDC_FREQUENT,
                };
                hide(
                    unsafe { destinations.AppendKnownCategory(category) },
                    &mut hidden,
                )?;
            }
            if let Some(tasks) = collection(list, list.tasks.iter())? {
                unsafe { destinations.AddUserTasks(&tasks) }?;
            }
            unsafe { destinations.CommitList() }
        })();
        if filled.is_err() {
            let _ = unsafe { destinations.AbortList() };
        }
        filled.map(|()| (removed, hidden))
    }

    /// The links of `items`; `None` without any.
    fn collection<'a>(
        list: &JumpList,
        items: impl Iterator<Item = &'a JumpListItem>,
    ) -> windows::core::Result<Option<IObjectArray>> {
        let collection: IObjectCollection =
            unsafe { CoCreateInstance(&EnumerableObjectCollection, None, CLSCTX_INPROC_SERVER) }?;
        let mut any = false;
        for item in items {
            unsafe { collection.AddObject(&link(list, item)?) }?;
            any = true;
        }
        Ok(any.then_some(collection.cast()?))
    }

    fn link(list: &JumpList, item: &JumpListItem) -> windows::core::Result<IShellLinkW> {
        let link: IShellLinkW =
            unsafe { CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER) }?;
        let store: IPropertyStore = link.cast()?;
        unsafe {
            if item.separator {
                store.SetValue(
                    &PKEY_AppUserModel_IsDestListSeparator,
                    &PROPVARIANT::from(true),
                )?;
            } else {
                let program = list.launch.first().map_or("", String::as_str);
                let leading = list.launch.get(1..).unwrap_or_default();
                link.SetPath(&HSTRING::from(program))?;
                link.SetArguments(&HSTRING::from(arguments(leading, &item.args)))?;
                if !item.description.is_empty() {
                    link.SetDescription(&HSTRING::from(&item.description))?;
                }
                if let Some(icon) = &item.icon {
                    link.SetIconLocation(&HSTRING::from(icon), item.icon_index)?;
                }
                store.SetValue(&PKEY_Title, &text(&item.title)?)?;
            }
            store.Commit()?;
        }
        Ok(link)
    }

    /// A `VT_LPWSTR` value (the shell reads a link's title as one).
    fn text(value: &str) -> windows::core::Result<PROPVARIANT> {
        let wide: Vec<u16> = value.encode_utf16().chain(Some(0)).collect();
        unsafe {
            let memory = CoTaskMemAlloc(wide.len() * 2).cast::<u16>();
            if memory.is_null() {
                return Err(E_OUTOFMEMORY.into());
            }
            std::ptr::copy_nonoverlapping(wide.as_ptr(), memory, wide.len());
            let mut variant = PROPVARIANT::default();
            let inner = &mut *variant.Anonymous.Anonymous;
            inner.vt = VT_LPWSTR;
            inner.Anonymous.pwszVal = PWSTR(memory);
            Ok(variant)
        }
    }

    /// Title and arguments of each link in `links`.
    fn removed(links: &IObjectArray) -> windows::core::Result<Vec<(String, String)>> {
        let mut out = Vec::new();
        for index in 0..unsafe { links.GetCount() }? {
            let Ok(link) = (unsafe { links.GetAt::<IShellLinkW>(index) }) else {
                continue;
            };
            let mut buffer = vec![0u16; 32_768];
            unsafe { link.GetArguments(&mut buffer) }?;
            let length = buffer.iter().position(|unit| *unit == 0).unwrap_or(0);
            let args = String::from_utf16_lossy(&buffer[..length]);
            let title = unsafe { link.cast::<IPropertyStore>()?.GetValue(&PKEY_Title) }?;
            // Read as `text` wrote it (VT_LPWSTR), not through PropVariantToBSTR: propsys.dll
            // would then load with every app.
            let title = unsafe {
                let inner = &title.Anonymous.Anonymous;
                if inner.vt == VT_LPWSTR && !inner.Anonymous.pwszVal.is_null() {
                    inner.Anonymous.pwszVal.to_string().unwrap_or_default()
                } else {
                    String::new()
                }
            };
            out.push((title, args));
        }
        Ok(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::protocol::jump_list::JumpListCategory;
    use serde_json::json;

    #[test]
    fn arguments_round_trip_through_command_line_to_argv() {
        // CommandLineToArgvW: 2n backslashes + quote → n backslashes, ends the quoted part;
        // 2n+1 backslashes + quote → n backslashes and a literal quote; others are literal.
        assert_eq!(quote_arg("plain"), r#""plain""#);
        assert_eq!(quote_arg("two words"), r#""two words""#);
        assert_eq!(quote_arg(r#"say "hi""#), r#""say \"hi\"""#);
        assert_eq!(quote_arg(r"C:\dir\"), r#""C:\dir\\""#);
        assert_eq!(quote_arg(r#"a\"b"#), r#""a\\\"b""#);
        assert_eq!(quote_arg(""), r#""""#);
        assert_eq!(
            arguments(&["app.tsx".into()], &["--open".into(), "x y".into()]),
            r#""app.tsx" "--open" "x y""#
        );
        assert_eq!(arguments(&[], &[]), "");
    }

    fn list() -> JumpList {
        let item = |title: &str, args: &[&str]| JumpListItem {
            title: title.into(),
            args: args.iter().map(|arg| arg.to_string()).collect(),
            ..Default::default()
        };
        JumpList {
            request_id: "r".into(),
            launch: vec!["C:\\bun.exe".into(), "C:\\app.tsx".into()],
            tasks: vec![item("New", &["--new"])],
            categories: vec![JumpListCategory {
                title: "Projects".into(),
                items: vec![item("Alpha", &["alpha"]), item("Beta", &["beta"])],
            }],
            known: Vec::new(),
        }
    }

    #[test]
    fn removed_links_name_the_category_items_left_out() {
        let list = list();
        let removed = [
            ("Beta".to_string(), r#""C:\app.tsx" "beta""#.to_string()),
            // An item's title with other arguments: a link of an earlier list, not this one's.
            ("Alpha".to_string(), r#""C:\app.tsx" "other""#.to_string()),
        ];
        let items = removed_items(&list, &removed);
        assert_eq!(items.len(), 1);
        assert_eq!(items[0].title, "Beta");
        let answer = answer(&list, true, &items, false, None);
        assert_eq!(
            answer,
            json!({"type":"jumpList", "requestId":"r", "supported":true, "removed":[{"title":"Beta", "args":["beta"]}]})
        );
    }

    #[test]
    fn unsupported_hidden_and_failed_answers() {
        let list = list();
        assert_eq!(
            answer(&list, false, &[], false, None),
            json!({"type":"jumpList", "requestId":"r", "supported":false})
        );
        assert_eq!(
            answer(&list, true, &[], true, None),
            json!({"type":"jumpList", "requestId":"r", "supported":true, "categoriesHidden":true})
        );
        assert_eq!(
            answer(&list, true, &[], false, Some("jump list: denied".into()))["error"],
            "jump list: denied"
        );
    }

    #[test]
    fn lists_set_without_waiting_are_written_one_after_another_in_order() {
        use std::sync::atomic::{AtomicBool, Ordering};
        use std::sync::{Arc, mpsc};
        use std::time::Duration;
        let (sender, written) = mpsc::channel();
        let writing = Arc::new(AtomicBool::new(false));
        let write = |name: &'static str, gate: Option<mpsc::Receiver<()>>| -> Job {
            let (sender, writing) = (sender.clone(), writing.clone());
            Box::new(move || {
                let alongside = writing.swap(true, Ordering::SeqCst);
                if let Some(gate) = gate {
                    let _ = gate.recv_timeout(Duration::from_secs(20));
                }
                writing.store(false, Ordering::SeqCst);
                let _ = sender.send((name, alongside));
            })
        };
        // The older list is still being written when the newer one is set.
        let (release, gate) = mpsc::channel();
        in_order(write("older", Some(gate)));
        in_order(write("newer", None));
        release.send(()).unwrap();
        let next = || written.recv_timeout(Duration::from_secs(20)).unwrap();
        assert_eq!(next(), ("older", false));
        assert_eq!(
            next(),
            ("newer", false),
            "after the older one, not beside it"
        );
    }

    #[cfg(not(target_os = "windows"))]
    #[test]
    fn other_platforms_answer_unsupported_at_once() {
        let (sender, receiver) = std::sync::mpsc::channel();
        set(list(), move |answer| sender.send(answer).unwrap());
        assert_eq!(receiver.try_recv().unwrap()["supported"], false);
    }
}
