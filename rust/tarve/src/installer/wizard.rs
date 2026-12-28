//! The installer's window (packages/core/setup/app.tsx): a wizard in the app's colours (Welcome →
//! Folder → Options → Installing → Done), the uninstaller's confirmation and failures with a
//! retry, built from the runtime's own components. The install and uninstall steps run on a thread
//! of their own; the page shows each step as it starts.
use super::install::{
    self, Choices, InstalledApp, Relation, SetupError, directory_note, directory_problem,
    directory_writable,
};
use super::manifest::{Key, Manifest, format_size, language_name, localized_text, setup_text};
use super::system::System;
use crate::host::RendererPreference;
use crate::prelude::*;
use crate::{AppIdentity, CloseBehavior, FileDialogOptions, use_app};
use std::cell::Cell;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use tarve_style::theme::{ThemeColor, ThemeOverrides, create_theme};

const WIDTH: f64 = 640.0;
const HEIGHT: f64 = 460.0;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Page {
    Welcome,
    Options,
    Directory,
    Installing,
    Done,
    Failed,
    Uninstall,
    Uninstalling,
    Uninstalled,
    UninstallFailed,
}

/// What the wizard starts from (setup/app.tsx `runSetup` before `createApp`).
pub(crate) struct Start {
    pub manifest: &'static Manifest,
    pub system: &'static dyn System,
    pub uninstall: bool,
    /// The installed copy that started this uninstaller copy (`install::uninstall`).
    pub parent: Option<u32>,
    pub installed: Option<InstalledApp>,
    pub relation: Option<Relation>,
    pub choices: Choices,
    pub uninstall_directory: Option<PathBuf>,
    /// The bytes the app takes installed: this executable's.
    pub size: u64,
    /// The app's icon (a data URL), when it has one.
    pub icon: Option<String>,
}

/// The wizard's texts in the language chosen.
#[derive(Clone, Copy)]
struct Texts {
    manifest: &'static Manifest,
    language: Signal<String>,
}

impl Texts {
    fn get(self, key: Key) -> String {
        self.with(key, &[])
    }

    fn with(self, key: Key, params: &[(&str, String)]) -> String {
        self.language
            .with(|language| setup_text(self.manifest, language, key, params))
    }
}

thread_local! {
    /// The step and how far along, which the install's thread reports through posted work.
    static PROGRESS: Cell<Option<(Signal<Key>, Signal<f64>)>> = const { Cell::new(None) };
}

fn progress(step: Key, fraction: f64) {
    if let Some((current, done)) = PROGRESS.with(Cell::get) {
        batch(|| {
            current.set(step);
            done.set(fraction);
        });
    }
}

fn hex_color(value: Option<&str>) -> Option<&str> {
    value.filter(|value| {
        value.len() == 7
            && value.starts_with('#')
            && value[1..].chars().all(|c| c.is_ascii_hexdigit())
    })
}

/// A darker or lighter shade of `#rrggbb` for hover and active states.
fn shade(hex: &str, amount: f64) -> String {
    let channel = |index: usize| {
        let value = u8::from_str_radix(&hex[1 + index * 2..3 + index * 2], 16).unwrap_or(0) as f64;
        (value * (1.0 + amount)).round().clamp(0.0, 255.0) as u8
    };
    format!("#{:02x}{:02x}{:02x}", channel(0), channel(1), channel(2))
}

fn wizard_theme(accent: Option<&str>, dark: bool) -> &'static Theme {
    let base: &'static Theme = if dark {
        crate::style::DARK_THEME
    } else {
        crate::style::LIGHT_THEME
    };
    let Some(primary) = hex_color(accent) else {
        return base;
    };
    let (hover, active) = if dark { (0.12, 0.24) } else { (-0.1, -0.2) };
    let overrides = ThemeOverrides {
        colors: vec![
            (ThemeColor::Primary, primary.to_string().into()),
            (ThemeColor::PrimaryHover, shade(primary, hover).into()),
            (ThemeColor::PrimaryActive, shade(primary, active).into()),
            (ThemeColor::Ring, primary.to_string().into()),
        ],
        ..ThemeOverrides::default()
    };
    // A theme is known by its address: one per process, as long as the wizard runs.
    Box::leak(Box::new(create_theme(&overrides, base)))
}

const MUTED: &str = "var(--muted-foreground)";

#[derive(Clone, Copy)]
struct Wizard {
    manifest: &'static Manifest,
    system: &'static dyn System,
    t: Texts,
    page: Signal<Page>,
    directory: Signal<String>,
    desktop_shortcut: Signal<bool>,
    startup: Signal<bool>,
    launch: Signal<bool>,
    custom: &'static [Signal<bool>],
    step: Signal<Key>,
    fraction: Signal<f64>,
    error: Signal<String>,
    problem: Signal<Option<Key>>,
    note: Signal<Option<Key>>,
    flow: &'static [Page],
    installed: Option<&'static InstalledApp>,
    relation: Option<Relation>,
    uninstall_directory: Option<&'static Path>,
    parent: Option<u32>,
    icon: Option<&'static str>,
    size: u64,
}

impl Wizard {
    fn choices(self) -> Choices {
        Choices {
            directory: self.directory.get_untracked(),
            language: self.t.language.get_untracked(),
            desktop_shortcut: self.desktop_shortcut.get_untracked(),
            startup: self.startup.get_untracked(),
            launch: self.launch.get_untracked(),
            custom: self
                .manifest
                .options
                .custom
                .iter()
                .zip(self.custom)
                .map(|(option, on)| (option.id.clone(), on.get_untracked()))
                .collect(),
        }
    }

    fn updating(self) -> bool {
        self.relation == Some(Relation::Update)
    }

    fn describe(self, error: &SetupError) -> String {
        let text = self.t.with(error.key, &error.params);
        match &error.detail {
            Some(detail) if detail != error.key.name() => format!("{text}\n{detail}"),
            _ => text,
        }
    }

    fn check_directory(self) {
        let directory = self.directory.get_untracked();
        let mut problem = directory_problem(&directory);
        if problem.is_none() && !directory_writable(Path::new(directory.trim())) {
            problem = Some(Key::DirectoryNotWritable);
        }
        self.problem.set(problem);
        self.note.set(if problem.is_none() {
            directory_note(self.manifest, &directory)
        } else {
            None
        });
    }

    fn go(self, delta: isize) {
        let page = self.page.get_untracked();
        let index = self
            .flow
            .iter()
            .position(|at| *at == page)
            .map_or(-1, |index| index as isize);
        let next = usize::try_from(index + delta)
            .ok()
            .and_then(|index| self.flow.get(index))
            .copied();
        if next == Some(Page::Directory) || page == Page::Directory {
            self.check_directory();
        }
        if page == Page::Directory && delta > 0 && self.problem.get_untracked().is_some() {
            return;
        }
        match next {
            Some(next) => self.page.set(next),
            None if delta > 0 => self.start_install(),
            None => {}
        }
    }

    fn next_label(self) -> String {
        let last = self.flow.last() == Some(&self.page.get());
        let action = match self.relation {
            Some(Relation::Update) => Key::Update,
            Some(Relation::Reinstall) => Key::Reinstall,
            _ => Key::Install,
        };
        self.t.get(if last { action } else { Key::Next })
    }

    fn start_install(self) {
        batch(|| {
            self.page.set(Page::Installing);
            self.step.set(Key::StepPrepare);
            self.fraction.set(0.0);
        });
        let (manifest, system, choices) = (self.manifest, self.system, self.choices());
        let proxy = crate::proxy();
        crate::spawn(
            move || {
                let mut report =
                    |step: Key, fraction: f64| proxy.post(move || progress(step, fraction));
                install::install(manifest, &choices, system, &mut report)
                    .map(|result| (result, choices))
            },
            move |outcome| match outcome {
                Ok((result, choices)) => {
                    self.page.set(Page::Done);
                    // Opening the app is the last step: the installer closes and gets out of its way.
                    if install::launch_installed(manifest, &choices, &result, system) {
                        use_app().close();
                    }
                }
                Err(error) => {
                    self.error.set(self.describe(&error));
                    self.page.set(Page::Failed);
                }
            },
        );
    }

    fn start_uninstall(self) {
        batch(|| {
            self.page.set(Page::Uninstalling);
            self.step.set(Key::StepStop);
            self.fraction.set(0.0);
        });
        let (manifest, system, parent) = (self.manifest, self.system, self.parent);
        let directory = self
            .uninstall_directory
            .unwrap_or(Path::new(""))
            .to_path_buf();
        let proxy = crate::proxy();
        crate::spawn(
            move || {
                let mut report =
                    |step: Key, fraction: f64| proxy.post(move || progress(step, fraction));
                install::uninstall(manifest, &directory, parent, system, &mut report)
            },
            move |outcome| match outcome {
                Ok(()) => self.page.set(Page::Uninstalled),
                Err(error) => {
                    self.error.set(self.describe(&error));
                    self.page.set(Page::UninstallFailed);
                }
            },
        );
    }

    fn header(
        self,
        title: impl Fn() -> String + 'static,
        text: Option<Box<dyn Fn() -> String>>,
    ) -> Node {
        view! {
            <Column gap={6}>
                <Text size={22} weight={650}>{title}</Text>
                {text.map(|text| view! { <Text size={13} color={MUTED}>{text}</Text> }.into_node())}
            </Column>
        }
        .into_node()
    }

    /// The buttons at the foot of `page` (setup/app.tsx `Footer`), the page column's last child; a
    /// button keeps its id from page to page (`setup-next`, `setup-cancel`).
    fn footer(self, page: Page) -> Node {
        let t = self.t;
        let next = move || {
            self.button(
                "setup-next",
                "default",
                move || self.next_label(),
                move || self.go(1),
            )
        };
        let back = move || {
            self.button(
                "setup-back",
                "outline",
                move || t.get(Key::Back),
                move || self.go(-1),
            )
        };
        let buttons = match page {
            Page::Welcome => (self.close_button("setup-cancel", "outline", Key::Cancel), next()).into_node(),
            Page::Directory => {
                let problem = self.problem;
                let next = view! {
                    <Button id="setup-next" disabled={move || problem.get().is_some()} onClick={move |_| self.go(1)}>{move || self.next_label()}</Button>
                }
                .into_node();
                (back(), next).into_node()
            }
            Page::Options => (back(), next()).into_node(),
            Page::Installing | Page::Uninstalling => view! { <Button id="setup-cancel" variant="outline" disabled>{move || t.get(Key::Cancel)}</Button> }.into_node(),
            Page::Done | Page::Uninstalled => self.close_button("setup-finish", "default", Key::Finish),
            Page::Failed | Page::UninstallFailed => {
                let retry = move || {
                    if page == Page::Failed {
                        if let Some(last) = self.flow.last() {
                            self.page.set(*last);
                        }
                    } else {
                        self.start_uninstall();
                    }
                };
                (self.close_button("setup-close", "outline", Key::Close), self.button("setup-retry", "default", move || t.get(Key::Retry), retry)).into_node()
            }
            Page::Uninstall => (self.close_button("setup-cancel", "outline", Key::Cancel), self.button("setup-uninstall", "destructive", move || t.get(Key::Uninstall), move || self.start_uninstall())).into_node(),
        };
        view! { <Row gap={8} justify="end" style={{ padding: { top: 16 } }}>{buttons}</Row> }
            .into_node()
    }

    fn button(
        self,
        id: &'static str,
        variant: &'static str,
        label: impl Fn() -> String + 'static,
        click: impl Fn() + 'static,
    ) -> Node {
        view! { <Button id={id} variant={variant} onClick={move |_| click()}>{label}</Button> }
            .into_node()
    }

    fn close_button(self, id: &'static str, variant: &'static str, key: Key) -> Node {
        let t = self.t;
        self.button(id, variant, move || t.get(key), || use_app().close())
    }

    fn space(self) -> Node {
        let (t, size) = (self.t, self.size);
        view! { <Text size={12} color={MUTED}>{move || t.with(Key::SpaceRequired, &[("size", format_size(size))])}</Text> }.into_node()
    }

    fn toggle(
        self,
        id: String,
        label: impl Fn() -> String + 'static,
        description: impl Fn() -> Option<String> + 'static,
        checked: Signal<bool>,
    ) -> Node {
        view! {
            <Column gap={2}>
                <Checkbox id={id} label={label} checked={move || checked.get()} onCheckedChange={move |value: bool| checked.set(value)} />
                {move || description().map(|text| view! { <Text size={12} color={MUTED} style={{ padding: { left: 27 } }}>{text}</Text> }.into_node())}
            </Column>
        }
        .into_node()
    }

    fn brand(self) -> Node {
        let (manifest, t) = (self.manifest, self.t);
        let icon = match self.icon.and(crate::api::BAKED_WIZARD_ICON) {
            Some(pixels) => crate::props::create(move |props| crate::components::image::baked(props, pixels), |p| p.width(72.0).height(72.0).fit("contain")),
            None => view! { <View style={{ width: 72, height: 72, radius: 18, background: "var(--primary)" }} /> }.into_node(),
        };
        view! {
            <Column dragRegion style={{ width: 200, shrink: 0, padding: 28, gap: 16, background: "var(--muted)", justify: "end" }}>
                {icon}
                <Column gap={2}>
                    <Text size={16} weight={650}>{manifest.name.as_str()}</Text>
                    <Text size={12} color={MUTED}>{move || t.get(Key::Version)}</Text>
                    {manifest.publisher.as_deref().map(|publisher| view! { <Text size={12} color={MUTED}>{publisher}</Text> }.into_node())}
                </Column>
            </Column>
        }
        .into_node()
    }

    fn welcome_text(self) -> String {
        let t = self.t;
        let Some(installed) = self.installed else {
            return t.get(Key::WelcomeText);
        };
        let version = installed.version.clone();
        match (self.relation, version) {
            (Some(Relation::Update), None) => t.get(Key::UpdateUnknownText),
            (Some(Relation::Update), Some(version)) => {
                t.with(Key::UpdateText, &[("installed", version)])
            }
            (relation, version) => t.with(
                if relation == Some(Relation::Reinstall) {
                    Key::ReinstallText
                } else {
                    Key::DowngradeText
                },
                &[("installed", version.unwrap_or_default())],
            ),
        }
    }

    fn welcome(self) -> Node {
        let (manifest, t) = (self.manifest, self.t);
        let installed = self.installed.map(|installed| {
            let folder = installed.directory.to_string_lossy().into_owned();
            view! {
                <Column gap={2} style={{ padding: 12, radius: 8, background: "var(--muted)", borderWidth: 1, borderColor: "var(--border)" }}>
                    <Text size={12} color={MUTED}>{move || t.get(Key::InstalledIn)}</Text>
                    <Text size={12} style={{ userSelect: "text", wordBreak: "break-all" }}>{folder}</Text>
                </Column>
            }
            .into_node()
        });
        // Over an install the notice and its folder take the description's room: the window does not grow.
        let description = manifest
            .description
            .as_deref()
            .filter(|_| self.installed.is_none())
            .map(|description| view! { <Text size={13}>{description}</Text> }.into_node());
        let language = (manifest.options.language && manifest.languages.len() > 1).then(|| {
            let options: Vec<SelectOption> = manifest.languages.iter().map(|code| SelectOption::new(code.clone(), language_name(code))).collect();
            let chosen = t.language;
            view! {
                <Row gap={10} align="center">
                    <Text size={13} color={MUTED}>{move || t.get(Key::Language)}</Text>
                    <Select id="setup-language" value={move || chosen.get()} style={{ width: 220 }} options={options} onValueChange={move |value: String| chosen.set(value)} />
                </Row>
            }
            .into_node()
        });
        view! {
            <Column flex={1} gap={20}>
                {self.header(move || t.get(Key::WelcomeTitle), Some(Box::new(move || self.welcome_text())))}
                {installed}
                {description}
                <View flex={1} />
                {language}
                {self.space()}
                {self.footer(Page::Welcome)}
            </Column>
        }
        .into_node()
    }

    fn directory_page(self) -> Node {
        let t = self.t;
        let directory = self.directory;
        let browse = move || {
            let Ok(request) = use_app().open_folder_dialog(FileDialogOptions {
                title: Some(t.get(Key::DirectoryTitle)),
                ..FileDialogOptions::default()
            }) else {
                return;
            };
            request.then(move |picked| {
                if let Ok(Some(picked)) = picked {
                    directory.set(picked);
                    self.check_directory();
                }
            });
        };
        let (problem, note) = (self.problem, self.note);
        view! {
            <Column flex={1} gap={20}>
                {self.header(move || t.get(Key::DirectoryTitle), Some(Box::new(move || t.get(Key::DirectoryText))))}
                <Row gap={8} align="center">
                    <Input id="setup-directory" value={move || directory.get()} style={{ flex: 1, shrink: 1, width: "auto", minWidth: 0 }}
                        onChange={move |value: String| { directory.set(value); self.check_directory(); }} />
                    {self.button("setup-browse", "outline", move || t.get(Key::Browse), browse)}
                </Row>
                {move || problem.get().map(|key| view! { <Text size={12} color="var(--destructive-text)">{t.get(key)}</Text> }.into_node())}
                {move || note.get().map(|key| view! { <Text size={12} color={MUTED}>{t.get(key)}</Text> }.into_node())}
                <View flex={1} />
                {self.space()}
                {self.footer(Page::Directory)}
            </Column>
        }
        .into_node()
    }

    fn options_page(self) -> Node {
        let (manifest, t) = (self.manifest, self.t);
        let options = &manifest.options;
        let language = t.language;
        let built_in = move |toggle: &'static super::manifest::Toggle, fallback: Key| {
            let label = move || {
                language
                    .with(|language| localized_text(toggle.label.as_ref(), language))
                    .unwrap_or_else(|| t.get(fallback))
            };
            let description = move || {
                language.with(|language| localized_text(toggle.description.as_ref(), language))
            };
            (label, description)
        };
        let mut toggles = Vec::new();
        if options.desktop_shortcut.enabled {
            let (label, description) = built_in(&options.desktop_shortcut, Key::DesktopShortcut);
            toggles.push(self.toggle(
                "setup-desktop-shortcut".into(),
                label,
                description,
                self.desktop_shortcut,
            ));
        }
        if options.startup.enabled {
            let (label, description) = built_in(&options.startup, Key::Startup);
            toggles.push(self.toggle("setup-startup".into(), label, description, self.startup));
        }
        for (option, checked) in options.custom.iter().zip(self.custom) {
            let label = move || {
                language
                    .with(|language| localized_text(Some(&option.label), language))
                    .unwrap_or_else(|| option.id.clone())
            };
            let description = move || {
                language.with(|language| localized_text(option.description.as_ref(), language))
            };
            toggles.push(self.toggle(
                format!("setup-option-{}", option.id),
                label,
                description,
                *checked,
            ));
        }
        if options.launch.enabled {
            let (label, description) = built_in(&options.launch, Key::Launch);
            toggles.push(self.toggle("setup-launch".into(), label, description, self.launch));
        }
        view! {
            <Column flex={1} gap={20}>
                {self.header(move || t.get(Key::OptionsTitle), Some(Box::new(move || t.get(Key::OptionsText))))}
                <Column gap={14}>{toggles}</Column>
                <View flex={1} />
                {self.footer(Page::Options)}
            </Column>
        }
        .into_node()
    }

    fn working(self, page: Page) -> Node {
        let t = self.t;
        let title = if page == Page::Uninstalling {
            Key::UninstallingTitle
        } else if self.updating() {
            Key::UpdatingTitle
        } else {
            Key::InstallingTitle
        };
        let (step, fraction) = (self.step, self.fraction);
        view! {
            <Column flex={1} gap={20}>
                {self.header(move || t.get(title), Some(Box::new(move || t.get(Key::InstallingText))))}
                <View flex={1} />
                <Column gap={10}>
                    <Text size={13}>{move || t.get(step.get())}</Text>
                    <Progress id="setup-progress" value={move || (fraction.get() * 100.0).round()} label={move || t.get(step.get())} />
                </Column>
                <View flex={1} />
                {self.footer(page)}
            </Column>
        }
        .into_node()
    }

    fn done(self) -> Node {
        let t = self.t;
        let title = if self.updating() {
            Key::UpdatedTitle
        } else {
            Key::DoneTitle
        };
        let directory = self.directory;
        view! {
            <Column flex={1} gap={20}>
                {self.header(move || t.get(title), Some(Box::new(move || t.with(Key::DoneText, &[("folder", directory.get())]))))}
                <View flex={1} />
                {self.footer(Page::Done)}
            </Column>
        }
        .into_node()
    }

    fn failed(self, page: Page) -> Node {
        let t = self.t;
        let (title, text) = match page {
            Page::Failed => (
                Key::FailedTitle,
                Some(if self.updating() {
                    Key::UpdateFailedText
                } else {
                    Key::FailedText
                }),
            ),
            _ => (Key::UninstallFailedTitle, None),
        };
        let error = self.error;
        view! {
            <Column flex={1} gap={20}>
                {self.header(move || t.get(title), text.map(|text| -> Box<dyn Fn() -> String> { Box::new(move || t.get(text)) }))}
                <View style={{ padding: 12, radius: 8, background: "var(--muted)", borderWidth: 1, borderColor: "var(--border)" }}>
                    <Text size={12} color="var(--destructive-text)" style={{ userSelect: "text" }}>{move || error.get()}</Text>
                </View>
                <View flex={1} />
                {self.footer(page)}
            </Column>
        }
        .into_node()
    }

    fn uninstall_page(self) -> Node {
        let t = self.t;
        let folder = self
            .uninstall_directory
            .map(|directory| directory.to_string_lossy().into_owned())
            .unwrap_or_default();
        view! {
            <Column flex={1} gap={20}>
                {self.header(move || t.get(Key::UninstallTitle), Some(Box::new(move || t.get(Key::UninstallText))))}
                <Text size={12} color={MUTED}>{folder}</Text>
                <View flex={1} />
                {self.footer(Page::Uninstall)}
            </Column>
        }
        .into_node()
    }

    fn uninstalled(self) -> Node {
        let t = self.t;
        view! {
            <Column flex={1} gap={20}>
                {self.header(move || t.get(Key::UninstalledTitle), Some(Box::new(move || t.get(Key::UninstalledText))))}
                <View flex={1} />
                {self.footer(Page::Uninstalled)}
            </Column>
        }
        .into_node()
    }

    fn body(self, page: Page) -> Node {
        match page {
            Page::Welcome => self.welcome(),
            Page::Directory => self.directory_page(),
            Page::Options => self.options_page(),
            Page::Installing | Page::Uninstalling => self.working(page),
            Page::Done => self.done(),
            Page::Failed | Page::UninstallFailed => self.failed(page),
            Page::Uninstall => self.uninstall_page(),
            Page::Uninstalled => self.uninstalled(),
        }
    }
}

fn leak<T>(value: T) -> &'static T {
    Box::leak(Box::new(value))
}

/// The wizard's view; `failed` follows whether it shows a failure (the exit code).
fn wizard(start: Start, failed: Arc<AtomicBool>) -> impl View {
    let Start {
        manifest,
        system,
        uninstall,
        parent,
        installed,
        relation,
        choices,
        uninstall_directory,
        size,
        icon,
    } = start;
    let options = &manifest.options;
    let custom: Vec<Signal<bool>> = options
        .custom
        .iter()
        .map(|option| {
            signal(
                choices
                    .custom
                    .iter()
                    .find(|(id, _)| *id == option.id)
                    .map_or(option.default, |(_, on)| *on),
            )
        })
        .collect();
    let installed = installed.map(leak);
    // An update goes where the app is: moving it would leave the old copy behind.
    let mut flow = vec![Page::Welcome];
    if options.directory && installed.is_none() {
        flow.push(Page::Directory);
    }
    if options.desktop_shortcut.enabled
        || options.startup.enabled
        || options.launch.enabled
        || !options.custom.is_empty()
    {
        flow.push(Page::Options);
    }
    let wizard = Wizard {
        manifest,
        system,
        t: Texts {
            manifest,
            language: signal(choices.language.clone()),
        },
        page: signal(if uninstall {
            Page::Uninstall
        } else {
            Page::Welcome
        }),
        directory: signal(choices.directory.clone()),
        desktop_shortcut: signal(choices.desktop_shortcut),
        startup: signal(choices.startup),
        launch: signal(choices.launch),
        custom: Box::leak(custom.into_boxed_slice()),
        step: signal(Key::StepPrepare),
        fraction: signal(0.0),
        error: signal(String::new()),
        problem: signal(None),
        note: signal(None),
        flow: Box::leak(flow.into_boxed_slice()),
        installed,
        relation,
        uninstall_directory: uninstall_directory.map(|directory| leak(directory).as_path()),
        parent,
        icon: icon.map(|icon| leak(icon).as_str()),
        size,
    };
    PROGRESS.with(|cell| cell.set(Some((wizard.step, wizard.fraction))));
    let page = wizard.page;
    effect(move || {
        failed.store(
            matches!(page.get(), Page::Failed | Page::UninstallFailed),
            Ordering::Relaxed,
        )
    });
    let t = wizard.t;
    let theme = ThemeChoice::System {
        light: wizard_theme(manifest.accent.as_deref(), false),
        dark: wizard_theme(manifest.accent.as_deref(), true),
    };
    view! {
        <Window title={move || t.get(Key::Title)} width={WIDTH} height={HEIGHT} minWidth={WIDTH} minHeight={HEIGHT} resizable={false} theme={theme}
            onCloseRequest={move |request: &CloseRequest| if matches!(page.get_untracked(), Page::Installing | Page::Uninstalling) { request.prevent_default() }}>
            <Row flex={1} align="stretch">
                {wizard.brand()}
                <Column flex={1} style={{ minWidth: 0, shrink: 1 }}>
                    // Tarve's own title bar: frameless window, only minimize and close, drawn over the wizard's surface.
                    <TitleBar showMaximize={false} height={36} style={{ background: "var(--background)", borderWidth: 0, padding: { left: 28 } }}>
                        <Text size={12} color={MUTED}>{move || t.get(Key::Title)}</Text>
                    </TitleBar>
                    <Column flex={1} style={{ minWidth: 0, padding: { top: 4, right: 28, bottom: 28, left: 28 } }}>{move || wizard.body(page.get())}</Column>
                </Column>
            </Row>
        </Window>
    }
}

/// Runs the wizard until its window closes; the exit code.
pub(crate) fn run(start: Start) -> i32 {
    let title = setup_text(start.manifest, &start.choices.language, Key::Title, &[]);
    let identity = AppIdentity {
        id: format!("{}.Setup", start.manifest.app_id),
        name: title,
        icon: start.icon.clone(),
    };
    let failed = Arc::new(AtomicBool::new(false));
    let shows = failed.clone();
    let options = AppOptions {
        renderer: Some(RendererPreference::Cpu),
        low_power: true,
        close_behavior: CloseBehavior::Exit,
        app_identity: Some(identity),
        ..AppOptions::default()
    };
    match crate::App::new(move || wizard(start, shows))
        .options(options)
        .try_run()
    {
        Ok(()) => i32::from(failed.load(Ordering::Relaxed)),
        Err(error) => {
            eprintln!("tarve: {error}");
            1
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::installer::install::tests::Fake;
    use crate::installer::install::{default_choices, installed_app, relation};
    use crate::installer::manifest::tests::sample;
    use crate::testing::Headless;
    use serde_json::Value;

    /// The child indices of the node `id` names in a document.
    fn path_to(node: &Value, id: &str) -> Option<Vec<usize>> {
        if node.get("id").and_then(Value::as_str) == Some(id) {
            return Some(Vec::new());
        }
        let children = node.get("children").and_then(Value::as_array)?;
        children.iter().enumerate().find_map(|(index, child)| {
            path_to(child, id).map(|mut path| {
                path.insert(0, index);
                path
            })
        })
    }

    fn texts(node: &Value, out: &mut Vec<String>) {
        if let Some(text) = node.get("text").and_then(Value::as_str) {
            out.push(text.to_string());
        }
        for child in node
            .get("children")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
        {
            texts(child, out);
        }
    }

    fn shown(app: &mut Headless) -> String {
        let mut out = Vec::new();
        texts(&app.document()["root"], &mut out);
        out.join(" | ")
    }

    fn click(app: &mut Headless, id: &str) {
        let document = app.document();
        let path =
            path_to(&document["root"], id).unwrap_or_else(|| panic!("no {id} in {}", shown(app)));
        app.fire(&path, "onClick", &[])
            .unwrap_or_else(|error| panic!("{id}: {error}"));
    }

    fn start(system: &'static Fake, manifest: &'static Manifest, uninstall: bool) -> Start {
        let installed = installed_app(manifest, system);
        let choices = default_choices(manifest, system, "en", installed.as_ref()).unwrap();
        let relation = relation(installed.as_ref(), &manifest.version);
        Start {
            manifest,
            system,
            uninstall,
            parent: None,
            installed,
            relation,
            choices,
            uninstall_directory: None,
            size: 4096,
            icon: None,
        }
    }

    /// The wizard holds its machine for the whole process, so the machine is leaked and its folder
    /// goes with this guard when the test ends.
    struct Machine(&'static Fake);

    impl Drop for Machine {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0.root);
        }
    }

    fn machine(name: &str) -> (&'static Fake, Machine) {
        let system: &'static Fake = leak(Fake::new(name));
        (system, Machine(system))
    }

    #[test]
    fn the_pages_follow_as_the_typescript_wizard_goes() {
        let (system, _machine) = machine("wizard-pages");
        let manifest: &'static Manifest = leak(sample());
        let mut app = Headless::new(
            move || wizard(start(system, manifest, false), Arc::default()),
            None,
        );
        assert_eq!(app.document()["window"]["title"], "Acme Notes Setup");
        let welcome = shown(&mut app);
        assert!(
            welcome.contains("Hello Acme Notes")
                && welcome.contains("This wizard installs Acme Notes 1.2.3")
                && welcome.contains("Space required: 4 KB"),
            "{welcome}"
        );
        click(&mut app, "setup-next");
        assert!(
            shown(&mut app).contains("Install folder"),
            "{}",
            shown(&mut app)
        );
        // A relative folder is refused: the Next button turns off and says why.
        let document = app.document();
        let input = path_to(&document["root"], "setup-directory").unwrap();
        app.fire(&input, "onChange", &[Value::from("Apps")])
            .unwrap();
        assert!(
            shown(&mut app).contains("Enter a full folder path"),
            "{}",
            shown(&mut app)
        );
        let folder = system
            .root
            .join(r"Apps\Notes")
            .to_string_lossy()
            .into_owned();
        app.fire(&input, "onChange", &[Value::from(folder)])
            .unwrap();
        assert!(!shown(&mut app).contains("Enter a full folder path"));
        click(&mut app, "setup-next");
        let options = shown(&mut app);
        assert!(
            options.contains("Options")
                && options.contains("Create a desktop shortcut")
                && options.contains("Sync")
                && options.contains("Open Acme Notes when done"),
            "{options}"
        );
        assert!(shown(&mut app).contains("Install"));
        click(&mut app, "setup-back");
        assert!(shown(&mut app).contains("Install folder"));
    }

    #[test]
    fn the_language_picker_retranslates_the_page() {
        let (system, _machine) = machine("wizard-language");
        let manifest: &'static Manifest = leak(sample());
        let mut app = Headless::new(
            move || wizard(start(system, manifest, false), Arc::default()),
            None,
        );
        let document = app.document();
        // The arrow chooses the next language without opening the list.
        let select = path_to(&document["root"], "setup-language-trigger").unwrap();
        app.fire(&select, "onKeyDown", &[Value::from("ArrowDown")])
            .unwrap();
        let page = shown(&mut app);
        assert!(
            page.contains("Bem-vindo ao Acme Notes") && page.contains("Espaço necessário: 4 KB"),
            "{page}"
        );
        assert_eq!(
            app.document()["window"]["title"],
            "Instalação do Acme Notes"
        );
    }

    #[test]
    fn over_an_install_the_welcome_says_what_it_does_to_it() {
        let (system, _machine) = machine("wizard-update");
        let older: &'static Manifest = leak(Manifest {
            version: "1.0.0".into(),
            ..sample()
        });
        let choices = Choices {
            launch: false,
            ..default_choices(older, system, "en", None).unwrap()
        };
        install::install(older, &choices, system, &mut |_, _| {}).unwrap();
        let newer: &'static Manifest = leak(sample());
        let mut app = Headless::new(
            move || wizard(start(system, newer, false), Arc::default()),
            None,
        );
        let page = shown(&mut app);
        assert!(
            page.contains(
                "Acme Notes 1.0.0 is already installed. This wizard updates it to version 1.2.3"
            ) && page.contains("Installed in"),
            "{page}"
        );
        assert!(
            !page.split(" | ").any(|text| text == "Notes"),
            "the description gives way to the install's folder: {page}"
        );
        click(&mut app, "setup-next");
        assert!(
            shown(&mut app).contains("Update"),
            "no folder page over an install: {}",
            shown(&mut app)
        );
        let oldest: &'static Manifest = leak(Manifest {
            version: "0.9.0".into(),
            ..sample()
        });
        let mut downgrade = Headless::new(
            move || wizard(start(system, oldest, false), Arc::default()),
            None,
        );
        assert!(shown(&mut downgrade).contains("A newer version of Acme Notes (1.0.0) is installed. This wizard replaces it with version 0.9.0"));
    }

    #[test]
    fn the_uninstaller_asks_first() {
        let (system, _machine) = machine("wizard-uninstall");
        let manifest: &'static Manifest = leak(sample());
        let mut app = Headless::new(
            move || {
                wizard(
                    Start {
                        uninstall_directory: Some(r"C:\Apps\Acme Notes".into()),
                        ..start(system, manifest, true)
                    },
                    Arc::default(),
                )
            },
            None,
        );
        let page = shown(&mut app);
        assert!(
            page.contains("Remove Acme Notes?")
                && page.contains(r"C:\Apps\Acme Notes")
                && page.contains("Remove"),
            "{page}"
        );
    }

    /// Runs posted work until the page shows `text` (the install's thread reports through it).
    fn wait_for(app: &mut Headless, text: &str) {
        let until = std::time::Instant::now() + std::time::Duration::from_secs(10);
        while !shown(app).contains(text) {
            assert!(
                std::time::Instant::now() < until,
                "no {text:?} in {}",
                shown(app)
            );
            std::thread::sleep(std::time::Duration::from_millis(5));
            app.advance(std::time::Duration::ZERO);
        }
    }

    /// Every page the buttons lead to, with ids that go from page to page (`setup-next`,
    /// `setup-cancel`), through an install and its removal.
    #[test]
    fn the_wizard_installs_and_removes_through_its_pages() {
        let (system, _machine) = machine("wizard-run");
        let manifest: &'static Manifest = leak(sample());
        let mut app = Headless::new(
            move || {
                let begin = start(system, manifest, false);
                wizard(
                    Start {
                        choices: Choices {
                            launch: false,
                            ..begin.choices.clone()
                        },
                        ..begin
                    },
                    Arc::default(),
                )
            },
            None,
        );
        click(&mut app, "setup-next");
        click(&mut app, "setup-next");
        click(&mut app, "setup-next");
        wait_for(&mut app, "Acme Notes is installed");
        assert!(shown(&mut app).contains("Finish"));
        let directory = installed_app(manifest, system)
            .expect("installed")
            .directory;
        let mut remove = Headless::new(
            move || {
                wizard(
                    Start {
                        uninstall_directory: Some(directory),
                        ..start(system, manifest, true)
                    },
                    Arc::default(),
                )
            },
            None,
        );
        click(&mut remove, "setup-uninstall");
        wait_for(&mut remove, "Acme Notes was removed");
        assert_eq!(installed_app(manifest, system), None);
    }

    #[test]
    fn shades_and_accents_as_typescript() {
        assert_eq!(shade("#3366ff", -0.1), "#2e5ce6");
        assert_eq!(shade("#3366ff", 0.24), "#3f7eff");
        assert_eq!(hex_color(Some("#ABCDEF")), Some("#ABCDEF"));
        assert_eq!(hex_color(Some("red")), None);
    }
}
