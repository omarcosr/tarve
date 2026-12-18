//! crate::files' icons on Linux: the file's MIME type from shared-mime-info's globs
//! (`<data dir>/mime/globs2`), its icon names (`mime/icons` and `mime/generic-icons`, else the
//! type with `/` as `-` and `<media>-x-generic`, as GLib names them), and the icon theme
//! specification's lookup of those names in the user's theme, the themes it inherits, hicolor and
//! the pixmaps folder, drawn at the size asked for (PNG decoded, SVG rendered by resvg).
use super::{Icon, IconTarget};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};

/// What shared-mime-info names a file whose name no glob matches.
const UNKNOWN: &str = "application/octet-stream";
/// GTK's default `gtk-icon-theme-name`, for a session that sets none.
const DEFAULT_THEME: &str = "Adwaita";
/// Icon files the lookup takes (XPM, the third the specification lists, is not decoded here).
const EXTENSIONS: [&str; 2] = ["png", "svg"];

/// Where the specifications look: the data directories, most important first (`$XDG_DATA_HOME`
/// then `$XDG_DATA_DIRS`), and the icon base directories (`~/.icons`, `<data dir>/icons`,
/// `/usr/share/pixmaps`).
pub(super) struct Roots {
    pub data: Vec<PathBuf>,
    pub icons: Vec<PathBuf>,
}

impl Roots {
    pub(super) fn new(home: &Path, data_home: Option<PathBuf>, data_dirs: Option<&str>) -> Self {
        let mut data = vec![data_home.unwrap_or_else(|| home.join(".local/share"))];
        data.extend(
            data_dirs
                .filter(|dirs| !dirs.is_empty())
                .unwrap_or("/usr/local/share/:/usr/share/")
                .split(':')
                .filter(|dir| dir.starts_with('/'))
                .map(PathBuf::from),
        );
        let mut icons = vec![home.join(".icons")];
        icons.extend(data.iter().map(|dir| dir.join("icons")));
        icons.push(PathBuf::from("/usr/share/pixmaps"));
        Self { data, icons }
    }

    fn current() -> Self {
        let home = std::env::var_os("HOME")
            .map(PathBuf::from)
            .unwrap_or_default();
        let data_home = std::env::var_os("XDG_DATA_HOME")
            .map(PathBuf::from)
            .filter(|dir| dir.has_root());
        let dirs = std::env::var("XDG_DATA_DIRS").ok();
        Self::new(&home, data_home, dirs.as_deref())
    }
}

struct Glob {
    weight: u32,
    mime: String,
    /// Lowercase unless `case_sensitive`.
    pattern: String,
    case_sensitive: bool,
}

/// The parts of the shared MIME database the icon needs.
pub(super) struct MimeDatabase {
    globs: Vec<Glob>,
    icons: HashMap<String, String>,
    generic: HashMap<String, String>,
}

impl MimeDatabase {
    pub(super) fn load(data_dirs: &[PathBuf]) -> Self {
        let read = |dir: &PathBuf, name: &str| std::fs::read_to_string(dir.join("mime").join(name));
        let mut globs = Vec::new();
        let (mut icons, mut generic) = (HashMap::new(), HashMap::new());
        for dir in data_dirs {
            for line in read(dir, "globs2").unwrap_or_default().lines() {
                if line.starts_with('#') {
                    continue;
                }
                let mut fields = line.split(':');
                let (Some(weight), Some(mime), Some(pattern)) =
                    (fields.next(), fields.next(), fields.next())
                else {
                    continue;
                };
                let Ok(weight) = weight.parse() else {
                    continue;
                };
                let case_sensitive = fields
                    .next()
                    .is_some_and(|flags| flags.split(',').any(|flag| flag == "cs"));
                globs.push(Glob {
                    weight,
                    mime: mime.to_owned(),
                    pattern: if case_sensitive {
                        pattern.to_owned()
                    } else {
                        pattern.to_lowercase()
                    },
                    case_sensitive,
                });
            }
            for (name, map) in [("icons", &mut icons), ("generic-icons", &mut generic)] {
                for line in read(dir, name).unwrap_or_default().lines() {
                    if let Some((mime, icon)) = line.split_once(':') {
                        map.entry(mime.to_owned())
                            .or_insert_with(|| icon.to_owned());
                    }
                }
            }
        }
        Self {
            globs,
            icons,
            generic,
        }
    }

    /// The type of a file named `name`: the matching glob of the highest weight, then the
    /// longest pattern, then a case-sensitive one (`main.C` is C++, `IMAGE.GIF` still a GIF);
    /// an earlier data directory wins a tie.
    pub(super) fn type_of_name(&self, name: &str) -> Option<&str> {
        let lower = name.to_lowercase();
        let rank = |glob: &Glob| (glob.weight, glob.pattern.len(), glob.case_sensitive);
        let mut best: Option<&Glob> = None;
        for glob in &self.globs {
            let name = if glob.case_sensitive { name } else { &lower };
            if matches(glob.pattern.as_bytes(), name.as_bytes())
                && best.is_none_or(|best| rank(glob) > rank(best))
            {
                best = Some(glob);
            }
        }
        best.map(|glob| glob.mime.as_str())
    }

    /// The type of the file at `path`: a folder is `inode/directory`, a file goes by its name.
    pub(super) fn type_of_path(&self, path: &Path) -> String {
        if path.is_dir() {
            return "inode/directory".into();
        }
        path.file_name()
            .and_then(|name| self.type_of_name(&name.to_string_lossy()))
            .unwrap_or(UNKNOWN)
            .to_owned()
    }

    /// The icon names of `mime`, most specific first.
    pub(super) fn icon_names(&self, mime: &str) -> Vec<String> {
        let specific = self
            .icons
            .get(mime)
            .cloned()
            .unwrap_or_else(|| mime.replace('/', "-"));
        let generic = self.generic.get(mime).cloned().unwrap_or_else(|| {
            if mime == "inode/directory" {
                "folder".into()
            } else {
                format!("{}-x-generic", mime.split('/').next().unwrap_or(mime))
            }
        });
        if generic == specific {
            vec![specific]
        } else {
            vec![specific, generic]
        }
    }
}

/// fnmatch of shared-mime-info's globs: `*`, `?` and `[…]` (with ranges and a leading `!`).
fn matches(pattern: &[u8], name: &[u8]) -> bool {
    match pattern.split_first() {
        None => name.is_empty(),
        Some((b'*', rest)) => (0..=name.len()).any(|skip| matches(rest, &name[skip..])),
        Some((b'?', rest)) => !name.is_empty() && matches(rest, &name[1..]),
        Some((b'[', rest)) => {
            let Some(close) = rest.iter().skip(1).position(|byte| *byte == b']') else {
                return name.first() == Some(&b'[') && matches(rest, &name[1..]);
            };
            let (class, rest) = (&rest[..close + 1], &rest[close + 2..]);
            let Some((&byte, name)) = name.split_first() else {
                return false;
            };
            let (negated, class) = match class.split_first() {
                Some((b'!', class)) => (true, class),
                _ => (false, class),
            };
            let mut found = false;
            let mut at = 0;
            while at < class.len() {
                if at + 2 < class.len() && class[at + 1] == b'-' {
                    found |= (class[at]..=class[at + 2]).contains(&byte);
                    at += 3;
                } else {
                    found |= class[at] == byte;
                    at += 1;
                }
            }
            found != negated && matches(rest, name)
        }
        Some((&byte, rest)) => name.first() == Some(&byte) && matches(rest, &name[1..]),
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Kind {
    Fixed,
    Scalable,
    Threshold,
}

#[derive(Debug)]
struct SubDir {
    path: String,
    size: u32,
    scale: u32,
    kind: Kind,
    min: u32,
    max: u32,
    threshold: u32,
}

impl SubDir {
    fn matches(&self, size: u32) -> bool {
        self.scale == 1
            && match self.kind {
                Kind::Fixed => self.size == size,
                Kind::Scalable => (self.min..=self.max).contains(&size),
                Kind::Threshold => (self.size.saturating_sub(self.threshold)
                    ..=self.size + self.threshold)
                    .contains(&size),
            }
    }

    fn distance(&self, size: u32) -> u32 {
        let (low, high) = match self.kind {
            Kind::Fixed => (self.size, self.size),
            Kind::Scalable => (self.min, self.max),
            Kind::Threshold => (
                self.size.saturating_sub(self.threshold),
                self.size + self.threshold,
            ),
        };
        let (low, high) = (low * self.scale, high * self.scale);
        if size < low {
            low - size
        } else {
            size.saturating_sub(high)
        }
    }
}

struct Theme {
    name: String,
    dirs: Vec<SubDir>,
    inherits: Vec<String>,
}

/// An `index.theme`'s groups as `group -> key -> value`.
fn ini(text: &str) -> HashMap<String, HashMap<String, String>> {
    let mut groups: HashMap<String, HashMap<String, String>> = HashMap::new();
    let mut group = String::new();
    for line in text.lines().map(str::trim) {
        if let Some(name) = line
            .strip_prefix('[')
            .and_then(|line| line.strip_suffix(']'))
        {
            group = name.to_owned();
        } else if let Some((key, value)) = line.split_once('=')
            && !line.starts_with('#')
        {
            groups
                .entry(group.clone())
                .or_default()
                .insert(key.trim().to_owned(), value.trim().to_owned());
        }
    }
    groups
}

fn load_theme(bases: &[PathBuf], name: &str) -> Option<Theme> {
    let text = bases
        .iter()
        .find_map(|base| std::fs::read_to_string(base.join(name).join("index.theme")).ok())?;
    let groups = ini(&text);
    let main = groups.get("Icon Theme")?;
    let list = |key: &str| -> Vec<String> {
        main.get(key)
            .map(|value| {
                value
                    .split(',')
                    .map(str::trim)
                    .filter(|item| !item.is_empty())
                    .map(str::to_owned)
                    .collect()
            })
            .unwrap_or_default()
    };
    let mut dirs = Vec::new();
    for path in list("Directories")
        .into_iter()
        .chain(list("ScaledDirectories"))
    {
        let Some(group) = groups.get(&path) else {
            continue;
        };
        let number = |key: &str| group.get(key).and_then(|value| value.parse::<u32>().ok());
        let Some(size) = number("Size") else {
            continue;
        };
        let kind = match group.get("Type").map(String::as_str) {
            Some("Fixed") => Kind::Fixed,
            Some("Scalable") => Kind::Scalable,
            _ => Kind::Threshold,
        };
        dirs.push(SubDir {
            size,
            scale: number("Scale").unwrap_or(1),
            kind,
            min: number("MinSize").unwrap_or(size),
            max: number("MaxSize").unwrap_or(size),
            threshold: number("Threshold").unwrap_or(2),
            path,
        });
    }
    Some(Theme {
        name: name.to_owned(),
        dirs,
        inherits: list("Inherits"),
    })
}

/// `theme`, the themes it inherits (depth first, each once) and hicolor last.
fn chain(bases: &[PathBuf], theme: &str) -> Vec<Theme> {
    fn add(bases: &[PathBuf], name: &str, out: &mut Vec<Theme>) {
        if name == "hicolor" || out.iter().any(|theme| theme.name == name) {
            return;
        }
        let Some(theme) = load_theme(bases, name) else {
            return;
        };
        let inherits = theme.inherits.clone();
        out.push(theme);
        for parent in inherits {
            add(bases, &parent, out);
        }
    }
    let mut out = Vec::new();
    add(bases, theme, &mut out);
    out.extend(load_theme(bases, "hicolor"));
    out
}

/// The first `<base>/<folder>/<name>.<extension>` that is a file.
fn first_file(bases: &[PathBuf], folder: &Path, name: &str) -> Option<PathBuf> {
    bases.iter().find_map(|base| {
        EXTENSIONS
            .iter()
            .map(|extension| base.join(folder).join(format!("{name}.{extension}")))
            .find(|file| file.is_file())
    })
}

/// The specification's LookupIcon: a directory made for `size`, else the closest one.
fn lookup_icon(bases: &[PathBuf], theme: &Theme, name: &str, size: u32) -> Option<PathBuf> {
    let folder = |dir: &SubDir| Path::new(&theme.name).join(&dir.path);
    for dir in theme.dirs.iter().filter(|dir| dir.matches(size)) {
        if let Some(file) = first_file(bases, &folder(dir), name) {
            return Some(file);
        }
    }
    let mut closest: Option<(u32, PathBuf)> = None;
    for dir in &theme.dirs {
        let distance = dir.distance(size);
        if closest.as_ref().is_some_and(|(best, _)| *best <= distance) {
            continue;
        }
        if let Some(file) = first_file(bases, &folder(dir), name) {
            closest = Some((distance, file));
        }
    }
    closest.map(|(_, file)| file)
}

/// The specification's FindBestIcon: each theme of the chain tries every name, then the
/// unthemed icons straight in the base directories.
fn find(bases: &[PathBuf], chain: &[Theme], names: &[String], size: u32) -> Option<PathBuf> {
    for theme in chain {
        for name in names {
            if let Some(file) = lookup_icon(bases, theme, name, size) {
                return Some(file);
            }
        }
    }
    names
        .iter()
        .find_map(|name| first_file(bases, Path::new(""), name))
}

/// An icon file drawn `size` px square. An SVG reads nothing beyond itself (its `<image>`s only
/// from `data:` URLs): a theme's file may name any path, `/dev/zero` or a FIFO among them.
fn render(file: &Path, size: u32) -> Result<Icon, String> {
    let bytes = std::fs::read(file).map_err(|error| format!("{}: {error}", file.display()))?;
    if file.extension().is_some_and(|extension| extension == "svg") {
        use resvg::{tiny_skia, usvg};
        let options = crate::svg::options(&crate::svg::Resources::Untrusted);
        let tree = usvg::Tree::from_data(&bytes, &options)
            .map_err(|error| format!("{}: {error}", file.display()))?;
        let intrinsic = tree.size();
        let scale = size as f32 / intrinsic.width().max(intrinsic.height());
        let mut pixmap = tiny_skia::Pixmap::new(size, size).ok_or("no icon of size 0")?;
        let (left, top) = (
            (size as f32 - intrinsic.width() * scale) / 2.0,
            (size as f32 - intrinsic.height() * scale) / 2.0,
        );
        resvg::render(
            &tree,
            tiny_skia::Transform::from_row(scale, 0.0, 0.0, scale, left, top),
            &mut pixmap.as_mut(),
        );
        return Ok(Icon {
            size,
            rgba: pixmap.take(),
        });
    }
    let image = image::load_from_memory_with_format(&bytes, image::ImageFormat::Png)
        .map_err(|error| format!("{}: {error}", file.display()))?
        .into_rgba8();
    let (width, height) = image.dimensions();
    let mut rgba = image.into_raw();
    super::premultiply(&mut rgba);
    super::fit(width, height, rgba, size)
}

/// Icon lookups in one set of roots, remembered: the MIME database read once, each theme's chain
/// (its `index.theme` and its parents') parsed once, and each theme, type and size's file found
/// once (a file found then gone is looked up again). A theme setting that changes names another
/// chain.
pub(super) struct Lookup {
    roots: Roots,
    mime: MimeDatabase,
    chains: Mutex<HashMap<String, Arc<Vec<Theme>>>>,
    found: Mutex<HashMap<(String, String, u32), Option<PathBuf>>>,
}

impl Lookup {
    pub(super) fn new(roots: Roots) -> Self {
        let mime = MimeDatabase::load(&roots.data);
        Self {
            roots,
            mime,
            chains: Mutex::default(),
            found: Mutex::default(),
        }
    }

    fn chain(&self, theme: &str) -> Arc<Vec<Theme>> {
        if let Some(chain) = lock(&self.chains).get(theme) {
            return chain.clone();
        }
        let chain = Arc::new(chain(&self.roots.icons, theme));
        lock(&self.chains).insert(theme.to_owned(), chain.clone());
        chain
    }

    /// The icon of `target` in `theme`.
    pub(super) fn icon(&self, target: &IconTarget, size: u32, theme: &str) -> Result<Icon, String> {
        let kind = match target {
            IconTarget::Path(path) => self.mime.type_of_path(Path::new(path)),
            IconTarget::Extension(extension) => self
                .mime
                .type_of_name(&format!("file.{extension}"))
                .unwrap_or(UNKNOWN)
                .to_owned(),
        };
        let key = (theme.to_owned(), kind, size);
        let cached = lock(&self.found).get(&key).cloned();
        let file = match &cached {
            Some(file) => file.clone(),
            None => {
                let names = self.mime.icon_names(&key.1);
                let file = find(&self.roots.icons, &self.chain(theme), &names, size);
                lock(&self.found).insert(key.clone(), file.clone());
                file
            }
        };
        let file =
            file.ok_or_else(|| format!("the {theme} icon theme has no icon for {}", key.1))?;
        match render(&file, size) {
            Err(_) if cached.is_some() => {
                lock(&self.found).remove(&key);
                self.icon(target, size, theme)
            }
            drawn => drawn,
        }
    }
}

fn lock<T>(mutex: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(|p| p.into_inner())
}

/// The icon of `target` in the session's icon theme.
pub(super) fn icon(target: &IconTarget, size: u32) -> Result<Icon, String> {
    static LOOKUP: OnceLock<Lookup> = OnceLock::new();
    LOOKUP
        .get_or_init(|| Lookup::new(Roots::current()))
        .icon(target, size, &theme_name())
}

/// The session's icon theme: the desktop portal's setting (GNOME's `icon-theme`, KDE's
/// `[Icons] Theme`), else KDE's or GTK's settings file, else GTK's default.
fn theme_name() -> String {
    let config = std::env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .filter(|dir| dir.has_root())
        .or_else(|| std::env::var_os("HOME").map(|home| PathBuf::from(home).join(".config")));
    portal_theme()
        .or_else(|| {
            let config = config?;
            let setting = |file: &str, group: &str, key: &str| {
                let text = std::fs::read_to_string(config.join(file)).ok()?;
                ini(&text).get(group)?.get(key).cloned()
            };
            setting("kdeglobals", "Icons", "Theme")
                .or_else(|| setting("gtk-3.0/settings.ini", "Settings", "gtk-icon-theme-name"))
        })
        .filter(|name| !name.is_empty())
        .unwrap_or_else(|| DEFAULT_THEME.into())
}

const PORTAL: &str = "org.freedesktop.portal.Desktop";
/// The settings that name the icon theme, by namespace and key.
const THEME_SETTINGS: [(&str, &str); 2] = [
    ("org.gnome.desktop.interface", "icon-theme"),
    ("org.kde.kdeglobals.Icons", "Theme"),
];

/// The desktop portal's settings on one connection kept for the process, with the signals that
/// say the theme setting may have changed: its `SettingChanged`, and a portal that starts,
/// restarts or leaves.
struct Portal {
    proxy: zbus::Proxy<'static>,
    /// What a thread reading the signals as they come has seen: zbus stops reading the
    /// connection (answers too) while a stream holds 64 unread ones.
    signals: Arc<(Mutex<Signals>, std::sync::Condvar)>,
    /// The portal's answer once asked (None inside: it has no setting, or none answered).
    setting: Mutex<Option<Option<String>>>,
}

#[derive(Default)]
struct Signals {
    seen: u64,
    /// One since the last read says the theme setting may differ.
    changed: bool,
}

impl Portal {
    fn connect() -> Option<Self> {
        use futures_lite::StreamExt;
        if !crate::dbus::session_bus_configured() {
            return None;
        }
        let (proxy, changes, owners) = async_io::block_on(async {
            let connection = crate::dbus::session().await.ok()?;
            let proxy = zbus::Proxy::new_owned(
                connection,
                PORTAL,
                "/org/freedesktop/portal/desktop",
                "org.freedesktop.portal.Settings",
            )
            .await
            .ok()?;
            // Before the first read: no change slips in between.
            let changes = proxy.receive_signal("SettingChanged").await.ok()?;
            let owners = proxy.receive_owner_changed().await.ok()?;
            Some((proxy, changes, owners))
        })?;
        let signals = Arc::new((Mutex::new(Signals::default()), std::sync::Condvar::new()));
        let seen = signals.clone();
        std::thread::Builder::new()
            .name("tarve-icon-theme".into())
            .spawn(move || {
                let changes = changes.map(|message| {
                    message
                        .body()
                        .deserialize::<(String, String, zbus::zvariant::OwnedValue)>()
                        .is_ok_and(|(namespace, key, _)| {
                            THEME_SETTINGS.contains(&(namespace.as_str(), key.as_str()))
                        })
                });
                let mut all = changes.or(owners.map(|_| true));
                while let Some(changed) = async_io::block_on(all.next()) {
                    {
                        let mut signals = lock(&seen.0);
                        signals.seen += 1;
                        signals.changed |= changed;
                    }
                    seen.1.notify_all();
                }
            })
            .ok()?;
        Some(Self {
            proxy,
            signals,
            setting: Mutex::default(),
        })
    }

    /// Whether a signal since the last call says the theme setting may differ.
    fn changed(&self) -> bool {
        std::mem::take(&mut lock(&self.signals.0).changed)
    }

    /// The theme the running portal names (one that is not running is not started for it).
    fn read(&self) -> Option<String> {
        use zbus::zvariant::OwnedValue;
        type All = HashMap<String, HashMap<String, OwnedValue>>;
        let namespaces: Vec<&str> = THEME_SETTINGS
            .iter()
            .map(|(namespace, _)| *namespace)
            .collect();
        let all: All = async_io::block_on(self.proxy.call_with_flags(
            "ReadAll",
            zbus::proxy::MethodFlags::NoAutoStart.into(),
            &(namespaces,),
        ))
        .ok()??;
        THEME_SETTINGS.iter().find_map(|(namespace, key)| {
            all.get(*namespace)?
                .get(*key)
                .and_then(|value| String::try_from(value.try_clone().ok()?).ok())
                .filter(|name| !name.is_empty())
        })
    }

    /// The theme setting: read once, and again after a signal says it may have changed.
    fn theme(&self) -> Option<String> {
        let mut setting = lock(&self.setting);
        if self.changed() {
            *setting = None;
        }
        setting.get_or_insert_with(|| self.read()).clone()
    }
}

fn portal_theme() -> Option<String> {
    static CONNECTED: OnceLock<Option<Portal>> = OnceLock::new();
    CONNECTED.get_or_init(Portal::connect).as_ref()?.theme()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn globs_match_as_fnmatch_does() {
        assert!(matches(b"*.txt", b"notes.txt"));
        assert!(!matches(b"*.txt", b"notes.txt~"));
        assert!(matches(b"[Mm]akefile", b"Makefile"));
        assert!(matches(b"*.[ch]", b"main.c"));
        assert!(!matches(b"*.[!ch]", b"main.c"));
        assert!(matches(b"*.[a-c]", b"x.b"));
        assert!(matches(b"README*", b"README.md"));
        assert!(matches(b"?.o", b"a.o"));
        assert!(!matches(b"?.o", b"ab.o"));
    }

    /// A data directory with a MIME database and two themes: Tarve inherits Base, which has the
    /// generic icon; hicolor has the folder.
    fn fixture() -> (PathBuf, Roots) {
        let root = std::env::temp_dir().join(format!(
            "tarve-icon-theme-{}-{:?}",
            std::process::id(),
            std::thread::current().id()
        ));
        let _ = std::fs::remove_dir_all(&root);
        let data = root.join("share");
        let write = |path: &str, text: &[u8]| {
            let path = data.join(path);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, text).unwrap();
        };
        write(
            "mime/globs2",
            b"# comment\n50:text/plain:*.txt\n50:text/x-csrc:*.c\n50:application/x-compressed-tar:*.tar.gz\n10:application/gzip:*.gz\n50:text/x-c++src:*.C:cs\n",
        );
        write("mime/generic-icons", b"text/x-csrc:text-x-script\n");
        write("mime/icons", b"application/gzip:package-x-generic\n");
        write(
            "icons/Tarve/index.theme",
            b"[Icon Theme]\nName=Tarve\nInherits=Base\nDirectories=16x16/mimetypes,scalable/mimetypes\n\n[16x16/mimetypes]\nSize=16\nType=Fixed\n\n[scalable/mimetypes]\nSize=64\nMinSize=8\nMaxSize=512\nType=Scalable\n",
        );
        write(
            "icons/Base/index.theme",
            b"[Icon Theme]\nName=Base\nDirectories=48x48/mimetypes\n\n[48x48/mimetypes]\nSize=48\nType=Fixed\n",
        );
        write(
            "icons/hicolor/index.theme",
            b"[Icon Theme]\nName=Hicolor\nDirectories=32x32/places\n\n[32x32/places]\nSize=32\nType=Threshold\n",
        );
        let png = |size: u32, color: [u8; 4]| {
            let mut bytes = Vec::new();
            image::RgbaImage::from_pixel(size, size, image::Rgba(color))
                .write_to(
                    &mut std::io::Cursor::new(&mut bytes),
                    image::ImageFormat::Png,
                )
                .unwrap();
            bytes
        };
        write(
            "icons/Tarve/16x16/mimetypes/text-plain.png",
            &png(16, [255, 0, 0, 255]),
        );
        write(
            "icons/Tarve/scalable/mimetypes/text-plain.svg",
            br##"<svg xmlns="http://www.w3.org/2000/svg" width="64" height="64"><rect width="64" height="64" fill="#00ff00"/></svg>"##,
        );
        write(
            "icons/Base/48x48/mimetypes/text-x-script.png",
            &png(48, [0, 0, 255, 128]),
        );
        write(
            "icons/hicolor/32x32/places/folder.png",
            &png(32, [9, 9, 9, 255]),
        );
        let roots = Roots::new(&root.join("home"), Some(data), Some("/nowhere"));
        (root, roots)
    }

    fn pixel(icon: &Icon, x: u32, y: u32) -> [u8; 4] {
        let at = ((y * icon.size + x) * 4) as usize;
        icon.rgba[at..at + 4].try_into().unwrap()
    }

    #[test]
    fn types_go_by_the_heaviest_longest_glob() {
        let (root, roots) = fixture();
        let mime = MimeDatabase::load(&roots.data);
        assert_eq!(mime.type_of_name("NOTES.TXT"), Some("text/plain"));
        assert_eq!(
            mime.type_of_name("a.tar.gz"),
            Some("application/x-compressed-tar")
        );
        assert_eq!(mime.type_of_name("a.gz"), Some("application/gzip"));
        assert_eq!(mime.type_of_name("a.C"), Some("text/x-c++src"));
        assert_eq!(mime.type_of_name("a.c"), Some("text/x-csrc"));
        assert_eq!(mime.type_of_name("a.unknown"), None);
        assert_eq!(mime.type_of_path(&roots.data[0]), "inode/directory");
        assert_eq!(
            mime.icon_names("text/plain"),
            ["text-plain", "text-x-generic"]
        );
        assert_eq!(
            mime.icon_names("text/x-csrc"),
            ["text-x-csrc", "text-x-script"]
        );
        assert_eq!(
            mime.icon_names("application/gzip"),
            ["package-x-generic", "application-x-generic"]
        );
        assert_eq!(
            mime.icon_names("inode/directory"),
            ["inode-directory", "folder"]
        );
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn icons_come_from_the_theme_its_parents_and_hicolor_at_the_size_asked() {
        let (root, roots) = fixture();
        let data = roots.data[0].clone();
        let lookup = Lookup::new(roots);
        let icon = |target: IconTarget, size: u32| lookup.icon(&target, size, "Tarve");
        // 16 px: the fixed 16 px PNG, red.
        let small = icon(IconTarget::Extension("txt".into()), 16).unwrap();
        assert_eq!((small.size, pixel(&small, 8, 8)), (16, [255, 0, 0, 255]));
        // 40 px: the scalable SVG, green, drawn at 40 px.
        let large = icon(IconTarget::Extension("txt".into()), 40).unwrap();
        assert_eq!((large.size, pixel(&large, 20, 20)), (40, [0, 255, 0, 255]));
        // A type Tarve has no icon for: its generic icon from Base, scaled to 24 px and
        // premultiplied.
        let script = icon(IconTarget::Extension("c".into()), 24).unwrap();
        assert_eq!(
            (script.size, pixel(&script, 12, 12)),
            (24, [0, 0, 128, 128])
        );
        // A folder: hicolor's.
        let folder = icon(IconTarget::Path(data.display().to_string()), 32).unwrap();
        assert_eq!(pixel(&folder, 1, 1), [9, 9, 9, 255]);
        let missing = icon(IconTarget::Extension("unknown".into()), 32).unwrap_err();
        assert_eq!(
            missing,
            "the Tarve icon theme has no icon for application/octet-stream"
        );
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn a_theme_is_read_once_and_an_icon_found_once() {
        let (root, roots) = fixture();
        let data = roots.data[0].clone();
        let lookup = Lookup::new(roots);
        let red = lookup
            .icon(&IconTarget::Extension("txt".into()), 16, "Tarve")
            .unwrap();
        assert_eq!(pixel(&red, 8, 8), [255, 0, 0, 255]);
        // The themes' index files are gone: the chain read before still finds the generic icon.
        for theme in ["Tarve", "Base", "hicolor"] {
            std::fs::remove_file(data.join("icons").join(theme).join("index.theme")).unwrap();
        }
        let script = lookup
            .icon(&IconTarget::Extension("c".into()), 48, "Tarve")
            .unwrap();
        assert_eq!(pixel(&script, 24, 24), [0, 0, 128, 128]);
        // A file found before and gone since: looked up again, now with nothing to find.
        std::fs::remove_file(data.join("icons/Tarve/16x16/mimetypes/text-plain.png")).unwrap();
        assert_eq!(
            lookup
                .icon(&IconTarget::Extension("txt".into()), 16, "Tarve")
                .map(|icon| pixel(&icon, 8, 8)),
            Ok([0, 255, 0, 255]),
            "the scalable one, from the chain kept"
        );
        std::fs::remove_dir_all(root).unwrap();
    }

    /// A desktop portal's settings naming an icon theme, counting its reads.
    struct FakeSettings(Arc<Mutex<(String, u32)>>);

    #[zbus::interface(name = "org.freedesktop.portal.Settings")]
    impl FakeSettings {
        fn read_all(
            &self,
            namespaces: Vec<String>,
        ) -> HashMap<String, HashMap<String, zbus::zvariant::OwnedValue>> {
            assert!(
                namespaces
                    .iter()
                    .any(|name| name == "org.gnome.desktop.interface")
            );
            let name = {
                let mut state = self.0.lock().unwrap();
                state.1 += 1;
                state.0.clone()
            };
            let theme = zbus::zvariant::Value::from(name).try_into().unwrap();
            HashMap::from([(
                "org.gnome.desktop.interface".to_owned(),
                HashMap::from([("icon-theme".to_owned(), theme)]),
            )])
        }
        #[zbus(signal)]
        async fn setting_changed(
            emitter: &zbus::object_server::SignalEmitter<'_>,
            namespace: &str,
            key: &str,
            value: zbus::zvariant::Value<'_>,
        ) -> zbus::Result<()>;
    }

    /// A real session bus (scripts/test-linux-session-bus.sh) with a fake portal: the setting is
    /// read once, kept through other settings' changes (more than zbus queues unread), and read
    /// again when the icon theme changes or the portal restarts.
    #[test]
    #[ignore = "needs a private session bus: scripts/test-linux-session-bus.sh"]
    fn the_theme_setting_is_read_once_until_the_portal_says_it_changed() {
        crate::dbus::assert_private_bus();
        const AT: &str = "/org/freedesktop/portal/desktop";
        let state = Arc::new(Mutex::new(("Tarve".to_owned(), 0u32)));
        let service = async_io::block_on(async {
            zbus::connection::Builder::session()?
                .name(PORTAL)?
                .serve_at(AT, FakeSettings(state.clone()))?
                .build()
                .await
        })
        .expect("a fake portal on the session bus");
        let portal = Portal::connect().expect("the portal on the bus");
        // Until the portal's signal thread has seen what `until` asks for (a bound only to fail).
        let wait = |until: &dyn Fn(&Signals) -> bool| {
            let (signals, seen) = &*portal.signals;
            let (signals, timeout) = seen
                .wait_timeout_while(lock(signals), crate::dbus::REPLY_TIMEOUT, |signals| {
                    !until(signals)
                })
                .unwrap();
            drop(signals);
            assert!(!timeout.timed_out(), "the signals never arrived");
        };
        let emit = |key: &str, value: &str| {
            async_io::block_on(async {
                let emitter = zbus::object_server::SignalEmitter::new(&service, AT)?;
                FakeSettings::setting_changed(
                    &emitter,
                    "org.gnome.desktop.interface",
                    key,
                    value.into(),
                )
                .await
            })
            .unwrap();
        };
        let reads = || state.lock().unwrap().1;
        assert_eq!(portal.theme().as_deref(), Some("Tarve"));
        assert_eq!(portal.theme().as_deref(), Some("Tarve"));
        assert_eq!(reads(), 1);
        // More changes of other settings than zbus queues unread, with no icon asked for.
        for _ in 0..100 {
            emit("gtk-theme", "Adwaita-dark");
        }
        wait(&|signals| signals.seen == 100);
        assert_eq!(portal.theme().as_deref(), Some("Tarve"));
        assert_eq!(reads(), 1, "another setting changed");
        state.lock().unwrap().0 = "Papirus".into();
        emit("icon-theme", "Papirus");
        wait(&|signals| signals.changed);
        assert_eq!(portal.theme().as_deref(), Some("Papirus"));
        assert_eq!(reads(), 2);
        state.lock().unwrap().0 = "Breeze".into();
        async_io::block_on(async {
            service.release_name(PORTAL).await?;
            service.request_name(PORTAL).await
        })
        .unwrap();
        wait(&|signals| signals.changed);
        assert_eq!(portal.theme().as_deref(), Some("Breeze"));
        assert_eq!(reads(), 3, "the portal restarted");
        async_io::block_on(service.close()).unwrap();
    }

    /// An SVG icon's `<image>` reads no file: only what it holds is drawn.
    #[test]
    fn an_svg_icon_reads_no_other_file() {
        let root = std::env::temp_dir().join(format!("tarve-icon-svg-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        let mut png = Vec::new();
        image::RgbaImage::from_pixel(8, 8, image::Rgba([255, 0, 0, 255]))
            .write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png)
            .unwrap();
        std::fs::write(root.join("red.png"), &png).unwrap();
        let svg = root.join("icon.svg");
        std::fs::write(
            &svg,
            format!(
                r#"<svg xmlns="http://www.w3.org/2000/svg" xmlns:xlink="http://www.w3.org/1999/xlink" width="8" height="8"><image width="8" height="8" xlink:href="{}"/></svg>"#,
                root.join("red.png").display()
            ),
        )
        .unwrap();
        let icon = render(&svg, 8).unwrap();
        assert_eq!(pixel(&icon, 4, 4), [0, 0, 0, 0]);
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn data_directories_default_as_the_specification_says() {
        let roots = Roots::new(Path::new("/home/ana"), None, None);
        assert_eq!(
            roots.data,
            [
                Path::new("/home/ana").join(".local/share"),
                PathBuf::from("/usr/local/share/"),
                PathBuf::from("/usr/share/")
            ]
        );
        assert_eq!(
            roots.icons.first(),
            Some(&Path::new("/home/ana").join(".icons"))
        );
        assert_eq!(
            roots.icons.last(),
            Some(&PathBuf::from("/usr/share/pixmaps"))
        );
    }
}
