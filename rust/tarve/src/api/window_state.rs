//! The app's folders and what it remembers there (@tarve/core window-state.ts, app-metadata.ts):
//! the per-user config folder, the metadata `tarve run`/`tarve build` give the app, and the
//! window bounds `remember_window` keeps in `<config>/window-state.json`, the same file a
//! TypeScript build of the app reads, as JSON (`json_text`: no JSON library).
use super::functions;
use super::json_text::{Item, Reader, push_string};
use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock, PoisonError};
use tarve_native::host::{WindowOptions, WindowPosition};

/// What `tarve run`/`tarve dev` set (`TARVE_APP_METADATA`) or `tarve build` bakes in.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct RuntimeAppMetadata {
    pub name: Option<String>,
    pub app_id: Option<String>,
    /// The app's version; `check_for_update` compares against it.
    pub version: Option<String>,
    /// A path or a data URL of the app's icon.
    pub icon: Option<String>,
    /// A built executable: no terminal shows its errors, so a fatal one opens a dialog.
    pub packaged: bool,
}

/// A window's restored bounds (outer position, client size) and whether it was maximized.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Saved {
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
    pub maximized: bool,
    /// `x`/`y` are physical screen px.
    pub physical: bool,
}

impl Saved {
    pub(crate) fn from_event(state: &tarve_native::host::WindowState) -> Self {
        Self {
            x: state.x,
            y: state.y,
            width: state.width,
            height: state.height,
            maximized: state.maximized,
            physical: state.physical,
        }
    }

    fn valid(&self) -> bool {
        [self.x, self.y, self.width, self.height]
            .iter()
            .all(|n| n.is_finite() && n.abs() < 32_768.0)
            && self.width > 0.0
            && self.height > 0.0
    }
}

/// A window's state: `Some(None)` for a value that is no valid state.
fn saved(reader: &mut Reader<'_>) -> Option<Option<Saved>> {
    const FIELDS: [&str; 6] = ["x", "y", "width", "height", "maximized", "physical"];
    if reader.peek()? != b'{' {
        return reader.value().map(|_| None);
    }
    let mut fields = [None; 6];
    reader.object(|reader, key| {
        let item = reader.value()?;
        if let Some(at) = FIELDS.iter().position(|name| *name == key) {
            fields[at] = Some(item);
        }
        Some(())
    })?;
    let number = |at: usize| match fields[at] {
        Some(Item::Number(n)) if n.is_finite() && n.abs() < 32_768.0 => Some(n),
        _ => None,
    };
    let flag = |at: usize| match fields[at] {
        Some(Item::Bool(flag)) => Some(flag),
        _ => None,
    };
    let saved = || {
        let physical = if fields[5].is_none() { false } else { flag(5)? };
        Some(Saved {
            x: number(0)?,
            y: number(1)?,
            width: number(2)?,
            height: number(3)?,
            maximized: flag(4)?,
            physical,
        })
    };
    Some(saved().filter(Saved::valid))
}

/// The states a `window-state.json` holds by window key, each `None` where it is no valid state;
/// `None` when the text is no JSON object.
fn states_from_text(text: &str) -> Option<Vec<(String, Option<Saved>)>> {
    let mut reader = Reader::new(text);
    let mut states = Vec::new();
    reader.object(|reader, key| {
        states.push((key, saved(reader)?));
        Some(())
    })?;
    reader.end().map(|()| states)
}

/// The states as `window-state.json` keeps them: the JSON TypeScript's window-state.ts writes too
/// (two-space indents, whole numbers without a fraction).
fn states_text(states: &BTreeMap<String, Saved>) -> String {
    let number = |n: f64| {
        if n.fract() == 0.0 {
            format!("{}", n as i64)
        } else {
            format!("{n}")
        }
    };
    let mut text = String::from("{");
    for (at, (key, saved)) in states.iter().enumerate() {
        text += if at == 0 { "\n  " } else { ",\n  " };
        push_string(&mut text, key);
        write!(
            text,
            ": {{\n    \"x\": {},\n    \"y\": {},\n    \"width\": {},\n    \"height\": {},\n    \"maximized\": {}",
            number(saved.x),
            number(saved.y),
            number(saved.width),
            number(saved.height),
            saved.maximized
        )
        .unwrap();
        if saved.physical {
            text += ",\n    \"physical\": true";
        }
        text += "\n  }";
    }
    text += if states.is_empty() { "}" } else { "\n}" };
    text
}

/// The app's id (`app_identity.id`) once the app named it.
static IDENTITY: Mutex<Option<String>> = Mutex::new(None);
/// Tarve's files that could not move to the identity's folder, where they stay this launch.
static STAYED: Mutex<Vec<(&'static str, PathBuf)>> = Mutex::new(Vec::new());
/// The saved states, read once.
static STATES: Mutex<Option<BTreeMap<String, Saved>>> = Mutex::new(None);

/// What build.rs read from the metadata `tarve build` bakes in or `tarve run`/`tarve dev` set.
pub(crate) struct BakedMetadata {
    name: Option<&'static str>,
    app_id: Option<&'static str>,
    version: Option<&'static str>,
    icon: Option<&'static str>,
    packaged: bool,
}

// `BAKED_METADATA` and `BAKED_ICON`: what `tarve build` baked in; `BAKED_ICON_PIXELS` and
// `BAKED_ICON_RESOURCE`: how the app shows its metadata's icon (build.rs `app_metadata`).
include!(concat!(env!("OUT_DIR"), "/app_metadata.rs"));

/// The app's metadata: what `tarve build` baked in, else what `tarve run`/`tarve dev` set in
/// `TARVE_APP_METADATA` when they built it (a built executable ignores the variable, as a
/// TypeScript one does). Its `icon` is the metadata's own; `metadata_icon` gives the baked one.
pub(crate) fn metadata() -> &'static RuntimeAppMetadata {
    static METADATA: OnceLock<RuntimeAppMetadata> = OnceLock::new();
    METADATA.get_or_init(|| {
        let text = |text: Option<&str>| text.map(str::to_string);
        RuntimeAppMetadata {
            name: text(BAKED_METADATA.name),
            app_id: text(BAKED_METADATA.app_id),
            version: text(BAKED_METADATA.version),
            icon: text(BAKED_METADATA.icon),
            packaged: BAKED_METADATA.packaged,
        }
    })
}

/// The app's icon by its metadata: the one `tarve build` baked in, else the metadata's path or data URL.
pub(crate) fn metadata_icon() -> Option<super::options::AppIcon> {
    match BAKED_ICON {
        Some(icon) => Some(super::options::AppIcon::Baked(icon)),
        None => metadata()
            .icon
            .clone()
            .map(super::options::AppIcon::Metadata),
    }
}

/// The app's name: its identity, else the metadata's `appId` or name, else the executable's.
fn app_name() -> String {
    if let Some(identity) = IDENTITY
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .clone()
    {
        return identity;
    }
    let metadata = metadata();
    metadata
        .app_id
        .clone()
        .or_else(|| metadata.name.clone())
        .unwrap_or_else(|| {
            std::env::current_exe()
                .ok()
                .and_then(|path| {
                    path.file_stem()
                        .map(|stem| stem.to_string_lossy().into_owned())
                })
                .unwrap_or_else(|| "app".into())
        })
}

/// The app's folder name under the system's config, data and cache folders.
pub(crate) fn app_directory_name() -> String {
    directory_name(&app_name())
}

/// The app's name as a folder name.
fn directory_name(app: &str) -> String {
    app.chars()
        .map(|c| {
            if matches!(c, '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*')
                || (c as u32) < 0x20
            {
                '_'
            } else {
                c
            }
        })
        .collect()
}

fn config_base() -> PathBuf {
    let home = std::env::home_dir().unwrap_or_default();
    if cfg!(windows) {
        return std::env::var_os("APPDATA")
            .filter(|dir| !dir.is_empty())
            .map(PathBuf::from)
            .unwrap_or_else(|| home.join("AppData").join("Roaming"));
    }
    if cfg!(target_os = "macos") {
        return home.join("Library").join("Application Support");
    }
    match std::env::var_os("XDG_CONFIG_HOME").map(PathBuf::from) {
        Some(xdg) if xdg.is_absolute() => xdg,
        _ => home.join(".config"),
    }
}

/// Where Tarve keeps `name` (`window-state.json`, `secure-store`): in the app's config folder,
/// or where it stays until it can move there.
pub(crate) fn tarve_file(name: &'static str) -> PathBuf {
    if let Some((_, path)) = STAYED
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .iter()
        .find(|(file, _)| *file == name)
    {
        return path.clone();
    }
    app_config_directory(None).join(name)
}

/// Names the app's folders after `id` (`None`: after its package). Tarve's window state and secure
/// store kept under the package's name move to the new folder while it lacks them and they are
/// Tarve's; anything else stays.
pub(crate) fn use_app_identity(id: Option<&str>) {
    let identity = id.filter(|id| !id.is_empty()).map(str::to_string);
    *IDENTITY.lock().unwrap_or_else(PoisonError::into_inner) = identity.clone();
    STAYED
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .clear();
    *STATES.lock().unwrap_or_else(PoisonError::into_inner) = None;
    let metadata = metadata();
    let (Some(identity), Some(named)) = (
        identity,
        metadata.app_id.clone().or_else(|| metadata.name.clone()),
    ) else {
        return;
    };
    let before = app_config_directory(Some(&named));
    let after = app_config_directory(Some(&identity));
    if before == after {
        return;
    }
    type Valid = fn(&Path) -> bool;
    let moving: [(&'static str, Valid); 2] = [
        ("window-state.json", |path| {
            std::fs::read_to_string(path)
                .ok()
                .and_then(|text| states_from_text(&text))
                .is_some_and(|states| states.iter().all(|(_, state)| state.is_some()))
        }),
        ("secure-store", |path| {
            path.is_dir()
                && std::fs::read_dir(path).is_ok_and(|entries| {
                    entries
                        .flatten()
                        .all(|entry| entry.file_name().to_string_lossy().ends_with(".sealed"))
                })
        }),
    ];
    for (name, is_tarves) in moving {
        let from = before.join(name);
        if !from.exists() || after.join(name).exists() || !is_tarves(&from) {
            continue;
        }
        let moved =
            std::fs::create_dir_all(&after).and_then(|()| std::fs::rename(&from, after.join(name)));
        if let Err(error) = moved {
            eprintln!(
                "tarve: {} stays there until it can move to {}: {error}",
                from.display(),
                after.display()
            );
            STAYED
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .push((name, from));
        }
    }
}

fn with_states<R>(f: impl FnOnce(&mut BTreeMap<String, Saved>) -> R) -> R {
    let mut states = STATES.lock().unwrap_or_else(PoisonError::into_inner);
    let states = states.get_or_insert_with(|| {
        let text = std::fs::read_to_string(tarve_file("window-state.json")).ok();
        let read = text
            .and_then(|text| states_from_text(&text))
            .unwrap_or_default();
        read.into_iter()
            .filter_map(|(key, saved)| Some((key, saved?)))
            .collect()
    });
    f(states)
}

/// The window's options with the state saved under `key` applied (its size kept within the
/// minimum, its position, maximized), and asked to report its state.
pub(crate) fn apply(key: &str, window: &mut WindowOptions) {
    window.report_window_state = true;
    if window.desktop_widget.is_some() {
        return;
    }
    let Some(saved) = with_states(|states| states.get(key).copied()) else {
        return;
    };
    window.width = saved.width.max(window.min_width);
    window.height = saved.height.max(window.min_height);
    window.position = Some(WindowPosition::Coordinates {
        x: saved.x,
        y: saved.y,
        physical: saved.physical,
    });
    if saved.maximized {
        window.maximized = true;
    }
}

/// Saves `saved` under `key` (as the window closes or the app ends: no timer).
pub(crate) fn save(key: &str, saved: Saved) {
    if !saved.valid() {
        return;
    }
    let text = with_states(|states| {
        states.insert(key.to_string(), saved);
        states_text(states)
    });
    let path = tarve_file("window-state.json");
    let written = (|| {
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        let temporary = PathBuf::from(format!("{}.{}.tmp", path.display(), std::process::id()));
        std::fs::write(&temporary, text)?;
        std::fs::rename(&temporary, &path)
    })();
    if let Err(error) = written {
        eprintln!("tarve: could not save the window state: {error}");
    }
}

functions! { FUNCTIONS;
    /// Where the app keeps per-user settings, Tarve's own among them: %APPDATA%,
    /// ~/Library/Application Support or $XDG_CONFIG_HOME (if absolute, else ~/.config), in a folder
    /// named by `app` (default the app's `app_identity.id`, else its metadata's id or name, else
    /// the executable's).
    pub fn app_config_directory(app: Option<&str>) -> PathBuf {
        let name = app.map_or_else(app_name, str::to_string);
        config_base().join(directory_name(&name))
    }

    /// What `tarve run`/`tarve dev` (`TARVE_APP_METADATA`) or `tarve build` give the app; an icon
    /// `tarve build` baked in is a data URL.
    pub fn runtime_app_metadata() -> RuntimeAppMetadata {
        let mut metadata = metadata().clone();
        if let Some(icon) = BAKED_ICON {
            let kind = if icon.starts_with(&[0, 0, 1, 0]) { "image/x-icon" } else { "image/png" };
            metadata.icon = Some(format!("data:{kind};base64,{}", super::options::base64_encode(icon)));
        }
        metadata
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn saved_states_are_read_as_typescript_writes_them() {
        let text = "{\n  \"main\": {\n    \"x\": 10,\n    \"y\": -20,\n    \"width\": 800,\n    \"height\": 600.5,\n    \"maximized\": false\n  },\n  \"zero\": {\"x\":0,\"y\":0,\"width\":0,\"height\":1,\"maximized\":true},\n  \"far\": {\"x\":40000,\"y\":0,\"width\":1,\"height\":1,\"maximized\":true},\n  \"null\": {\"x\":1,\"y\":1,\"width\":1,\"height\":1,\"maximized\":true,\"physical\":null},\n  \"odd\": [1, {\"a\": \"}\"}],\n  \"more\": {\"x\":1e1,\"y\":-0.5,\"width\":3,\"height\":4,\"maximized\":true,\"physical\":true,\"later\":{\"n\":[null,true,\"\\\"\"]}}\n}\n";
        let states = states_from_text(text).unwrap();
        let keys: Vec<&str> = states.iter().map(|(key, _)| key.as_str()).collect();
        assert_eq!(keys, ["main", "zero", "far", "null", "odd", "more"]);
        assert_eq!(
            states[0].1,
            Some(Saved {
                x: 10.0,
                y: -20.0,
                width: 800.0,
                height: 600.5,
                maximized: false,
                physical: false
            })
        );
        assert_eq!(states[1].1, None, "no width");
        assert_eq!(states[2].1, None, "off every screen");
        assert_eq!(states[3].1, None, "physical is a boolean or absent");
        assert_eq!(states[4].1, None, "no object");
        assert_eq!(
            states[5].1,
            Some(Saved {
                x: 10.0,
                y: -0.5,
                width: 3.0,
                height: 4.0,
                maximized: true,
                physical: true
            }),
            "what it does not know is skipped"
        );
        for broken in [
            "",
            "[]",
            "{\"a\":{}",
            "{\"a\":1} x",
            "{\"a\":tru}",
            "{\"\\ud800\":1}",
            "{'a':1}",
        ] {
            assert!(states_from_text(broken).is_none(), "{broken}");
        }
        assert_eq!(directory_name("a/b:c"), "a_b_c");
    }

    /// What is written reads back, and is the JSON TypeScript and earlier versions (serde_json) read.
    #[test]
    fn saved_states_are_written_as_json() {
        let states = BTreeMap::from([
            (
                "main".to_string(),
                Saved {
                    x: 10.0,
                    y: -20.0,
                    width: 800.0,
                    height: 600.5,
                    maximized: false,
                    physical: false,
                },
            ),
            (
                "\"Ação\" 🚀 \\ \n\u{1}".to_string(),
                Saved {
                    x: -0.25,
                    y: 3.0,
                    width: 1.5,
                    height: 2.0,
                    maximized: true,
                    physical: true,
                },
            ),
        ]);
        let text = states_text(&states);
        let read: BTreeMap<String, Saved> = states_from_text(&text)
            .unwrap()
            .into_iter()
            .map(|(key, saved)| (key, saved.unwrap()))
            .collect();
        assert_eq!(read, states);
        let json: serde_json::Value = serde_json::from_str(&text).unwrap();
        assert_eq!(
            json["main"],
            serde_json::json!({ "x": 10, "y": -20, "width": 800, "height": 600.5, "maximized": false })
        );
        assert_eq!(
            json["\"Ação\" 🚀 \\ \n\u{1}"],
            serde_json::json!({ "x": -0.25, "y": 3, "width": 1.5, "height": 2, "maximized": true, "physical": true })
        );
        let earlier = serde_json::to_string_pretty(&json).unwrap();
        assert_eq!(
            states_from_text(&earlier)
                .unwrap()
                .into_iter()
                .map(|(key, saved)| (key, saved.unwrap()))
                .collect::<BTreeMap<_, _>>(),
            states
        );
        assert_eq!(states_text(&BTreeMap::new()), "{}");
    }
}
