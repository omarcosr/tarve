//! Apps without a window (feature `testing`): built, compiled and committed as `run` does, against
//! a host that records what they send and keeps the tree native would hold. Tests read that tree
//! as a document, fire handlers, and see what each step sent.
use crate::app::backend::Headless as Recorder;
use crate::app::{AppOptions, Core, Message};
use crate::dom;
use crate::view::View;
use rustc_hash::{FxHashMap, FxHashSet};
use serde_json::{Map, Value};
use std::sync::mpsc::{self, Receiver};
use std::time::Duration;
use tarve_native::host::{
    CanvasDrawing, Command, Node as NativeNode, RendererPreference, TreeMutation, VERSION,
    WindowActivation, WindowBackdrop, WindowChrome, WindowLevel, WindowPosition,
    WindowPositionPreset,
};
#[cfg(test)]
use tarve_native::host::{Event, HostEvent};

/// A window's position as TSX writes it: a preset's name (`center` without one) or its point.
fn position(position: Option<&WindowPosition>) -> Value {
    use WindowPositionPreset as P;
    match position {
        None => Value::from("center"),
        Some(WindowPosition::Preset(preset)) => Value::from(match preset {
            P::TopLeft => "top-left",
            P::Top => "top",
            P::TopRight => "top-right",
            P::Left => "left",
            P::Center => "center",
            P::Right => "right",
            P::BottomLeft => "bottom-left",
            P::Bottom => "bottom",
            P::BottomRight => "bottom-right",
        }),
        Some(WindowPosition::Coordinates { x, y, physical }) => {
            let mut point = Map::new();
            point.insert(
                "x".into(),
                crate::props::integral(serde_json::Value::from(*x)),
            );
            point.insert(
                "y".into(),
                crate::props::integral(serde_json::Value::from(*y)),
            );
            if *physical {
                point.insert("physical".into(), Value::from(true));
            }
            Value::Object(point)
        }
    }
}

thread_local! {
    /// What the last start spent in the app (build, compile, first document), the test tree apart.
    pub(crate) static START_MS: std::cell::Cell<f64> = const { std::cell::Cell::new(0.0) };
}

/// An app rendered without a window.
pub struct Headless {
    core: Option<Core<Recorder>>,
    receiver: Receiver<Message>,
    recorder: Recorder,
    tree: Tree,
    /// The trees of the windows `open_window` opened, by their ids.
    windows: FxHashMap<String, Tree>,
    /// Recorded commands already applied to `tree` and `windows`.
    applied: usize,
    /// Frames shown (`advance`).
    frames: u64,
    /// The batches a window refused on its thread (`refuse`), as `error` events still to deliver:
    /// each with the window (`None`: the first) and what it said.
    #[cfg(test)]
    refused: Vec<(Option<String>, String)>,
    /// Those events wait for `deliver_refusals` (else each settling delivers them).
    #[cfg(test)]
    hold_refusals: bool,
}

impl Headless {
    /// Runs `view` once (its signals live as long as the `Headless`), compiles it and commits it
    /// (mounts run). `viewport` is the size the breakpoints see (the Window's size when `None`).
    pub fn new<V: View + 'static>(
        view: impl FnOnce() -> V + 'static,
        viewport: Option<(f64, f64)>,
    ) -> Self {
        Self::start(view, viewport, None)
    }

    /// `new`, with `on_error` hearing what the app reports.
    #[cfg(test)]
    pub(crate) fn reporting<V: View + 'static>(
        view: impl FnOnce() -> V + 'static,
        on_error: impl Fn(&crate::app::AppError) + 'static,
    ) -> Self {
        Self::start(view, None, Some(std::rc::Rc::new(on_error)))
    }

    fn start<V: View + 'static>(
        view: impl FnOnce() -> V + 'static,
        viewport: Option<(f64, f64)>,
        on_error: Option<crate::app::OnError>,
    ) -> Self {
        let (sender, receiver) = mpsc::channel();
        let recorder = Recorder::default();
        let started = std::time::Instant::now();
        let core = Core::start(
            view,
            AppOptions::default(),
            on_error,
            recorder.clone(),
            sender,
            viewport,
        )
        .expect("a headless host always starts");
        START_MS.with(|cell| cell.set(started.elapsed().as_secs_f64() * 1e3));
        let root = recorder
            .recorded
            .borrow_mut()
            .root
            .take()
            .expect("the start gave the root");
        if let Err(error) = tarve_native::host::Host::check(&Command::Update {
            root: Box::new(root.clone()),
        }) {
            panic!(
                "tarve: the app's first document is one native would refuse: {}",
                dom::with(|dom| dom.name_elements(&error))
            );
        }
        let mut tree = Tree {
            root: root.id.clone(),
            ..Tree::default()
        };
        tree.insert(root);
        let mut headless = Self {
            core: Some(core),
            receiver,
            recorder,
            tree,
            windows: FxHashMap::default(),
            applied: 0,
            frames: 0,
            #[cfg(test)]
            refused: Vec::new(),
            #[cfg(test)]
            hold_refusals: false,
        };
        headless.sync();
        headless
    }

    fn core(&mut self) -> &mut Core<Recorder> {
        self.core
            .as_mut()
            .expect("the app runs until the Headless drops")
    }

    /// Applies what was sent since the last call to the tree.
    fn sync(&mut self) {
        let mut recorded = self.recorder.recorded.borrow_mut();
        let recorded = &mut *recorded;
        for command in &recorded.commands[self.applied..] {
            #[cfg(test)]
            if crate::app::backend::refused(&mut recorded.refusals, command, false) {
                let window = crate::app::backend::tree_command(command)
                    .and_then(|(window, _)| window)
                    .map(str::to_string);
                self.refused.push((window, "refused on purpose".into()));
                continue;
            }
            if let Err(error) = route(&mut self.tree, &mut self.windows, command) {
                panic!(
                    "tarve: the app sent a command native would refuse: {error}\n{}",
                    outline(command)
                );
            }
        }
        self.applied = recorded.commands.len();
    }

    /// Runs posted work and spawned results waiting, then sends what changed (and, as their
    /// windows would, the refusals of what it sent).
    fn settle(&mut self, held: bool) {
        let mut held = held;
        while let Ok(message) = self.receiver.try_recv() {
            held |= self.core().handle(message);
        }
        self.core().commit(held);
        self.sync();
        #[cfg(test)]
        if !self.hold_refusals {
            self.deliver_refusals();
        }
    }

    /// Sends what changed without applying it to the tree native would hold (the next `commands`
    /// or `document` does): what a change costs the app alone.
    pub fn commit(&mut self) {
        self.core().commit(false);
    }

    /// The document native would show: `{ version, renderer, window, root }`.
    pub fn document(&mut self) -> Value {
        self.sync();
        let root = serde_json::to_value(self.tree.build(&self.tree.root)).unwrap_or(Value::Null);
        let renderer = match RendererPreference::default() {
            RendererPreference::Auto => "auto",
            RendererPreference::Gpu => "gpu",
            RendererPreference::Cpu => "cpu",
        };
        let mut document = Map::new();
        document.insert("version".into(), Value::from(VERSION));
        document.insert("renderer".into(), Value::from(renderer));
        document.insert("window".into(), self.window());
        document.insert("root".into(), root);
        Value::Object(document)
    }

    /// The window's options as they stand (the first ones and every change since), as TSX's
    /// document shows the options of the last render.
    fn window(&self) -> Value {
        let recorded = self.recorder.recorded.borrow();
        if recorded.window.is_none() {
            return Value::Null;
        }
        let window = &self
            .core
            .as_ref()
            .expect("the app runs until the Headless drops")
            .window;
        let mut out = Map::new();
        out.insert("title".into(), Value::from(window.title.clone()));
        out.insert(
            "width".into(),
            crate::props::integral(serde_json::Value::from(window.width)),
        );
        out.insert(
            "height".into(),
            crate::props::integral(serde_json::Value::from(window.height)),
        );
        out.insert(
            "minWidth".into(),
            crate::props::integral(serde_json::Value::from(window.min_width)),
        );
        out.insert(
            "minHeight".into(),
            crate::props::integral(serde_json::Value::from(window.min_height)),
        );
        out.insert("background".into(), Value::from(window.background.clone()));
        out.insert("decorations".into(), Value::from(window.decorations));
        out.insert("resizable".into(), Value::from(window.resizable));
        out.insert("position".into(), position(window.position.as_ref()));
        out.insert("debug".into(), Value::from(window.debug));
        out.insert("visible".into(), Value::from(window.visible));
        let mut put = |key: &str, value: Value| {
            out.insert(key.into(), value);
        };
        match window.chrome {
            WindowChrome::System => {}
            WindowChrome::RoundSmall => put("chrome", Value::from("roundSmall")),
            WindowChrome::None => put("chrome", Value::from("none")),
        }
        if window.color_scheme.dark() {
            put("colorScheme", Value::from("dark"));
        }
        if let Some(opacity) = window.opacity {
            put(
                "opacity",
                crate::props::integral(serde_json::Value::from(opacity)),
            );
        }
        let numbers = [
            ("maxWidth", window.max_width),
            ("maxHeight", window.max_height),
            ("aspectRatio", window.aspect_ratio),
        ];
        for (key, number) in numbers {
            if let Some(number) = number {
                put(key, crate::props::integral(serde_json::Value::from(number)));
            }
        }
        if let Some(zoom) = window.zoom.filter(|zoom| *zoom != 1.0) {
            put(
                "zoom",
                crate::props::integral(serde_json::Value::from(zoom)),
            );
        }
        let flags = [
            ("clickThrough", window.click_through),
            ("contentProtection", window.content_protection),
            ("allWorkspaces", window.all_workspaces),
            ("zoomShortcuts", window.zoom_shortcuts),
            ("maximized", window.maximized),
            ("skipTaskbar", window.skip_taskbar),
        ];
        for (key, flag) in flags {
            if flag {
                put(key, Value::from(true));
            }
        }
        match window.level {
            WindowLevel::Normal => {}
            WindowLevel::AlwaysOnTop => put("level", Value::from("alwaysOnTop")),
            WindowLevel::AlwaysOnBottom => put("level", Value::from("alwaysOnBottom")),
        }
        match window.activation {
            WindowActivation::Normal => {}
            WindowActivation::Never => put("activation", Value::from("never")),
            WindowActivation::WhileEditing => put("activation", Value::from("whileEditing")),
        }
        let backdrop = match window.backdrop {
            WindowBackdrop::None => None,
            WindowBackdrop::Transparent => Some("transparent"),
            WindowBackdrop::Blur => Some("blur"),
            WindowBackdrop::Mica => Some("mica"),
            WindowBackdrop::Acrylic => Some("acrylic"),
        };
        if let Some(backdrop) = backdrop {
            put("backdrop", Value::from(backdrop));
        }
        if window.backdrop_keep_inactive {
            put("backdropKeepInactive", Value::from(true));
        }
        if let Some(tint) = &window.backdrop_tint {
            put("backdropTint", Value::from(tint.clone()));
        }
        if let Some(widget) = window.desktop_widget {
            put(
                "desktopWidget",
                serde_json::json!({ "columns": widget.columns, "rows": widget.rows }),
            );
        }
        Value::Object(out)
    }

    /// Calls the handler named as TSX names it (`onClick`, `onChange`…) of the node at
    /// `position` (child indices from the root in `document()`), with its payload made from `args`
    /// (TSX's parameters); then runs the effects it queued and sends what changed. A click reaches
    /// what a native click reaches: a scene entity's `onClick` too (`onSceneClick`).
    pub fn fire(
        &mut self,
        position: &[usize],
        handler: &str,
        args: &[Value],
    ) -> Result<(), String> {
        self.sync();
        let id = self
            .tree
            .at(position)
            .ok_or_else(|| format!("no node at {position:?}"))?;
        let names: &[&str] = if handler == "onClick" {
            &["onClick", "onSceneClick"]
        } else {
            &[handler]
        };
        let found: Vec<_> = dom::with(|dom| {
            names
                .iter()
                .filter_map(|name| Some((*name, dom.handler_of(&id, name)?)))
                .collect()
        });
        if found.is_empty() {
            return Err(format!("the node at {position:?} has no {handler}"));
        }
        let mut called = Ok(());
        self.core().guard(|| {
            for (name, found) in &found {
                if called.is_ok() {
                    called = crate::event::call_with_args(name, found, args);
                }
            }
        });
        called?;
        self.settle(false);
        Ok(())
    }

    /// Moves the app's clock on by `by`: posted work waiting runs, the timers due by then run (in
    /// order, each at its time), a frame shows in each window (their callbacks run), then what
    /// changed is sent.
    pub fn advance(&mut self, by: Duration) {
        let mut left = by;
        while let Some(wait) = crate::timers::wait().filter(|wait| *wait <= left) {
            crate::timers::advance(wait);
            left -= wait;
            self.core().run_timers();
        }
        crate::timers::advance(left);
        self.frames += 1;
        let frames = self.frames;
        self.core().run_frames(&None, frames);
        for window in crate::timers::opened_windows_waiting() {
            self.core().run_frames(&Some(window), frames);
        }
        self.settle(false);
    }

    /// The window's size changes: what reads the viewport compiles again.
    pub fn resize(&mut self, width: f64, height: f64) {
        dom::with(|dom| dom.viewport_changed((width, height)));
        self.settle(false);
    }

    /// MEASUREMENT HOOK: compiles what changed into one command and drops it, outside any commit;
    /// whether there was one.
    #[doc(hidden)]
    pub fn flush_now(&mut self) -> bool {
        dom::with(crate::compile::flush).is_some()
    }
}

/// MEASUREMENT HOOK: turns the compiles kept per call site on or off on this thread; whether this
/// build has them.
#[doc(hidden)]
pub fn templates(on: bool) -> bool {
    crate::compile::site::set_on(on);
    true
}

/// TEST HOOK: records the call sites `create!` names from now (`true`), or stops and gives them:
/// the file, line and column of their `Location`, its address, and their tag's place.
#[doc(hidden)]
pub fn sites_logged(on: bool) -> Vec<(&'static str, u32, u32, usize, u64)> {
    crate::compile::site::log(on)
        .into_iter()
        .map(|(at, place)| {
            (
                at.file(),
                at.line(),
                at.column(),
                std::ptr::from_ref(at) as usize,
                place,
            )
        })
        .collect()
}

/// TEST HOOK: compiles kept on this thread, and the call sites that stopped trying.
#[doc(hidden)]
pub fn sites_counts() -> (usize, usize) {
    crate::compile::site::counts()
}

/// MEASUREMENT HOOK: forgets every call site of this thread (what it kept freed).
#[doc(hidden)]
pub fn sites_reset() {
    crate::compile::site::reset();
}

/// MEASUREMENT HOOK: `n` call site lookups as `create!` makes them: of one site, or of `n` sites
/// each seen once (`distinct`).
#[doc(hidden)]
pub fn site_lookups(n: u64, distinct: bool) {
    crate::compile::site::lookups(n, distinct);
}

impl Headless {
    /// Delivers a native event as the window would (`held`: native holds its frame for the
    /// answer), and commits.
    #[cfg(test)]
    pub(crate) fn send(&mut self, event: Event, held: bool) {
        let held = self.core().handle(Message::Native(HostEvent {
            event,
            window: None,
            held,
        }));
        self.settle(held);
    }

    /// Delivers a native event as window `window` (one `open_window` opened) would, and commits. A
    /// window that sends `Closed` is gone, as native's is.
    #[cfg(test)]
    pub(crate) fn send_to(&mut self, window: &str, event: Event) {
        let closed = matches!(event, Event::Closed);
        if closed {
            self.sync();
        }
        self.core().handle(Message::Native(HostEvent {
            event,
            window: Some(window.into()),
            held: false,
        }));
        if closed {
            self.windows.remove(window);
        }
        self.settle(false);
    }

    /// The next `times` commands of `window`'s tree (`None`: the first's) are refused: `now` as the
    /// bridge's checks refuse one when it is sent, else as the window refuses a batch against its
    /// tree on its thread (an `error` event after, which settling delivers; an update it takes).
    #[cfg(test)]
    pub(crate) fn refuse(&mut self, window: Option<&str>, now: bool, times: usize) {
        let refusal = crate::app::backend::Refusal {
            window: window.map(str::to_string),
            now,
            times,
        };
        self.recorder.recorded.borrow_mut().refusals.push(refusal);
    }

    /// No refusal (`refuse`) waits any more.
    #[cfg(test)]
    pub(crate) fn refuse_nothing(&mut self) {
        self.recorder.recorded.borrow_mut().refusals.clear();
    }

    /// Settling keeps the refusals' events (`refuse`) till `deliver_refusals`: native's arrive after
    /// what the app sent next.
    #[cfg(test)]
    pub(crate) fn hold_refusals(&mut self, hold: bool) {
        self.hold_refusals = hold;
    }

    /// Delivers the `error` events of the batches refused on their windows' threads, as one wake of
    /// the app thread, and commits; again for what that sent.
    #[cfg(test)]
    pub(crate) fn deliver_refusals(&mut self) {
        while !self.refused.is_empty() {
            for (window, message) in std::mem::take(&mut self.refused) {
                let event = Event::Error(tarve_native::host::ErrorReport {
                    fatal: None,
                    message,
                    refused: true,
                });
                self.core().handle(Message::Native(HostEvent {
                    event,
                    window: window.map(Into::into),
                    held: false,
                }));
            }
            self.core().commit(false);
            self.sync();
        }
    }

    /// The error the app ends with, if it does.
    #[cfg(test)]
    pub(crate) fn failure(&mut self) -> Option<String> {
        self.core().failure().map(str::to_string)
    }

    /// Delivers native events arriving together (one wake of the app thread), and commits once.
    #[cfg(test)]
    pub(crate) fn send_many(&mut self, events: impl IntoIterator<Item = Event>) {
        let mut held = false;
        for event in events {
            held |= self.core().handle(Message::Native(HostEvent {
                event,
                window: None,
                held: false,
            }));
        }
        self.settle(held);
    }

    /// Lets go of what the test window holds (its tree and the commands sent): what is left is the
    /// app's own. The window shows nothing after.
    pub fn forget_window(&mut self) {
        self.sync();
        self.tree = Tree::default();
        self.applied = 0;
        self.recorder.recorded.borrow_mut().commands = Vec::new();
    }

    /// The drawing native holds for the `<canvas>` `id`: the last `Command::CanvasDraw` it got.
    pub fn canvas_drawing(&mut self, id: &str) -> Option<CanvasDrawing> {
        self.sync();
        self.tree.drawings.get(id).cloned()
    }

    /// Every command sent since the last call (the first frame's root is not one), each checked
    /// as native checks it and applied to the tree `document` shows.
    pub fn commands(&mut self) -> Vec<Command> {
        self.sync();
        self.applied = 0;
        std::mem::take(&mut self.recorder.recorded.borrow_mut().commands)
    }

    /// The native node with `id`, as native holds it now (its children nested).
    #[cfg(test)]
    pub(crate) fn node(&mut self, id: &str) -> Option<NativeNode> {
        self.sync();
        self.tree
            .nodes
            .contains_key(id)
            .then(|| self.tree.build(id))
    }

    /// The tree window `window` (one `open_window` opened) holds, as `document` gives the first's
    /// root.
    #[cfg(test)]
    pub(crate) fn window_root(&mut self, window: &str) -> Option<Value> {
        self.sync();
        let tree = self.windows.get(window)?;
        Some(serde_json::to_value(tree.build(&tree.root)).unwrap_or(Value::Null))
    }

    /// The native id of the root's descendant at `position`.
    #[cfg(test)]
    pub(crate) fn id_at(&mut self, position: &[usize]) -> Option<String> {
        self.sync();
        self.tree.at(position)
    }
}

impl Drop for Headless {
    fn drop(&mut self) {
        if let Some(core) = self.core.take() {
            // A headless host ends with no error of its own; what the app sent is in the record.
            let _ = core.shutdown();
        }
    }
}

/// What the last `Headless::new` on this thread spent in the app (building the view, compiling it,
/// its first document and mounts), in ms: without checking that document and keeping it as a tree.
pub fn last_start_ms() -> f64 {
    START_MS.with(std::cell::Cell::get)
}

/// Elements alive on this thread (every `Headless` of it shares them): what a view holds, for
/// benchmarks.
pub fn live_elements() -> usize {
    dom::with(|dom| dom.len())
}

/// Reactive nodes (signals, computeds, effects, owners) alive on this thread.
pub fn live_reactive_nodes() -> usize {
    crate::reactive::live_nodes()
}

/// Elements compiled since the last call: what a change touched.
pub fn take_compiled() -> usize {
    dom::with(|dom| std::mem::take(&mut dom.compiled))
}

/// Bytes the element arena and the reactive runtime hold for slots no element or node uses: what a
/// count of the heap's bytes takes off to leave what the app holds.
pub fn arena_slack() -> usize {
    dom::with(|dom| dom.kinds().1) + crate::reactive::live_kinds().1
}

/// The tree native holds: nodes by id (their children taken out), each one's child ids, and the
/// parent of each listed node. Each command is checked as the window checks it before applying
/// any of it (native's own check of what a Rust app sends, `Host::check`; native/src/tree.rs
/// `Tree::mutate`, `patch`, `set_nodes`): a batch against the tree before it, then applied whole.
#[derive(Default)]
struct Tree {
    root: String,
    nodes: FxHashMap<String, NativeNode>,
    children: FxHashMap<String, Vec<String>>,
    parents: FxHashMap<String, String>,
    /// Each `<canvas>`'s drawing, by its id.
    drawings: FxHashMap<String, CanvasDrawing>,
}

/// How deep native lets a tree go.
const DEPTH_LIMIT: usize = 128;

/// A command applied to the window it is for, as native's bridge routes it (bridge.rs
/// `validate_command_from`): the first window's `tree`, or one `OpenWindow` opened (`ToWindow`
/// addresses it, a `Close` in it closes it).
fn route(
    tree: &mut Tree,
    windows: &mut FxHashMap<String, Tree>,
    command: &Command,
) -> Result<(), String> {
    match command {
        Command::OpenWindow { window, document } => {
            tarve_native::host::Host::check(command)?;
            let mut opened = Tree {
                root: document.root.id.clone(),
                ..Tree::default()
            };
            opened.insert(document.root.clone());
            windows.insert(window.clone(), opened);
            Ok(())
        }
        Command::ToWindow { window, command } => {
            if window.is_empty() {
                return Err("Window id must not be empty".into());
            }
            match &**command {
                Command::ToWindow { .. } | Command::OpenWindow { .. } => {
                    Err("A window command cannot open or address another window".into())
                }
                Command::Close => {
                    windows.remove(window);
                    Ok(())
                }
                command => windows.get_mut(window).map_or(Ok(()), |opened| {
                    opened
                        .apply(command)
                        .map_err(|error| format!("{error} (in window {window})"))
                }),
            }
        }
        command => tree.apply(command),
    }
}

/// A command by the ids it names, for a refusal's message: a mutation batch's creates (with what
/// they nest), patches, lists and removes.
fn outline(command: &Command) -> String {
    fn nested(node: &NativeNode) -> String {
        if node.children.is_empty() {
            return format!("{} {}", node.kind.as_str(), node.id);
        }
        format!(
            "{} {} [{}]",
            node.kind.as_str(),
            node.id,
            node.children
                .iter()
                .map(nested)
                .collect::<Vec<_>>()
                .join(", ")
        )
    }
    let Command::Mutate { mutations } = command else {
        return String::new();
    };
    mutations
        .iter()
        .map(|mutation| match mutation {
            TreeMutation::Create { node } => format!("create {}", nested(node)),
            TreeMutation::Patch { node } => format!("patch {}", node.id),
            TreeMutation::Children { id, children } => format!("children {id} = {children:?}"),
            TreeMutation::Remove { id } => format!("remove {id}"),
        })
        .collect::<Vec<_>>()
        .join("\n")
}

/// The nodes a batch creates (tree.rs `CreatedNodes`): each one and whether it lies inside another
/// created node, the roots, and the height of each root's subtree that has children.
#[derive(Default)]
struct Created<'a> {
    nodes: FxHashMap<&'a str, bool>,
    roots: Vec<&'a str>,
    heights: FxHashMap<&'a str, usize>,
}

impl<'a> Created<'a> {
    fn contains(&self, id: &str) -> bool {
        self.nodes.contains_key(id)
    }

    fn nested(&self, id: &str) -> bool {
        self.nodes.get(id).is_some_and(|nested| *nested)
    }

    fn add(
        &mut self,
        node: &'a NativeNode,
        held: &FxHashMap<String, NativeNode>,
    ) -> Result<(), String> {
        self.roots.push(&node.id);
        let height = self.add_subtree(node, false, held)?;
        if height > 0 {
            self.heights.insert(&node.id, height);
        }
        Ok(())
    }

    fn add_subtree(
        &mut self,
        node: &'a NativeNode,
        nested: bool,
        held: &FxHashMap<String, NativeNode>,
    ) -> Result<usize, String> {
        if held.contains_key(&node.id) || self.nodes.insert(&node.id, nested).is_some() {
            return Err(format!("Create references an existing node: {}", node.id));
        }
        let mut height = 0;
        for child in &node.children {
            height = height.max(1 + self.add_subtree(child, true, held)?);
        }
        Ok(height)
    }
}

/// What a checked batch changes in the tree.
struct Plan {
    removed: Vec<String>,
    parents: Vec<(String, String)>,
}

impl Tree {
    fn insert(&mut self, mut node: NativeNode) {
        let children = std::mem::take(&mut node.children);
        self.children.insert(
            node.id.clone(),
            children.iter().map(|child| child.id.clone()).collect(),
        );
        for child in children {
            self.parents.insert(child.id.clone(), node.id.clone());
            self.insert(child);
        }
        self.nodes.insert(node.id.clone(), node);
    }

    /// Takes a patch's properties, keeping the node's children (checked already).
    fn patch(&mut self, node: &NativeNode) {
        if let Some(slot) = self.nodes.get_mut(&node.id) {
            let mut node = node.clone();
            node.children.clear();
            *slot = node;
        }
    }

    fn apply(&mut self, command: &Command) -> Result<(), String> {
        if matches!(
            command,
            Command::Patch { .. } | Command::Mutate { .. } | Command::Update { .. }
        ) {
            tarve_native::host::Host::check(command)?;
        }
        match command {
            Command::Patch { nodes } => {
                if let Some(node) = nodes.iter().find(|node| {
                    !self
                        .nodes
                        .get(&node.id)
                        .is_some_and(|held| held.kind == node.kind)
                }) {
                    return Err(format!(
                        "Patch references a missing or changed node: {}",
                        node.id
                    ));
                }
                for node in nodes {
                    self.patch(node);
                }
            }
            Command::SetNodes { nodes } => {
                if nodes.iter().any(|set| set.id.is_empty()) {
                    return Err("A node update needs ids".into());
                }
                if let Some(set) = nodes
                    .iter()
                    .find(|set| !self.nodes.contains_key(set.id.as_ref()))
                {
                    return Err(format!("Node update references a missing node: {}", set.id));
                }
                for set in nodes {
                    let node = self.nodes.get_mut(set.id.as_ref()).expect("checked");
                    if let Some(style) = &set.style {
                        for (key, value) in style.iter() {
                            node.style.set_typed(key, value.clone());
                        }
                    }
                    if let Some(text) = &set.text {
                        node.text = text.clone();
                    }
                }
            }
            Command::Mutate { mutations } => self.mutate(mutations)?,
            Command::Update { root } => {
                self.nodes.clear();
                self.children.clear();
                self.parents.clear();
                self.drawings.clear();
                self.root = root.id.clone();
                self.insert((**root).clone());
            }
            Command::CanvasDraw { id, drawing } => {
                self.drawings.insert(id.clone(), (**drawing).clone());
            }
            _ => {}
        }
        Ok(())
    }

    /// A mutation batch, checked whole against the tree before it, then applied as native applies
    /// it: removals, creations, patches, then the lists it sets.
    fn mutate(&mut self, mutations: &[TreeMutation]) -> Result<(), String> {
        let plan = self.check(mutations)?;
        for id in &plan.removed {
            self.nodes.remove(id);
            self.children.remove(id);
            self.parents.remove(id);
            self.drawings.remove(id);
        }
        for mutation in mutations {
            if let TreeMutation::Create { node } = mutation {
                self.insert((**node).clone());
            }
        }
        for mutation in mutations {
            if let TreeMutation::Patch { node } = mutation {
                self.patch(node);
            }
        }
        for (child, parent) in plan.parents {
            self.parents.insert(child, parent);
        }
        for mutation in mutations {
            if let TreeMutation::Children { id, children } = mutation {
                self.children.insert(id.clone(), children.clone());
            }
        }
        Ok(())
    }

    /// What native refuses of a batch against the tree (tree.rs `mutate_prevalidated`,
    /// `remove_subtrees`, `validate_structure`), with native's messages; the batch alone is
    /// checked by native's own check (`Host::check`) first.
    fn check(&self, mutations: &[TreeMutation]) -> Result<Plan, String> {
        let mut creates = Vec::new();
        let mut patches: Vec<&NativeNode> = Vec::new();
        let mut lists: FxHashMap<&str, &[String]> = FxHashMap::default();
        let mut removes: Vec<&str> = Vec::new();
        for mutation in mutations {
            match mutation {
                TreeMutation::Create { node } => creates.push(&**node),
                TreeMutation::Patch { node } => patches.push(node),
                TreeMutation::Children { id, children } => {
                    if lists.insert(id, children).is_some() {
                        return Err(format!("Duplicate children mutation: {id}"));
                    }
                }
                TreeMutation::Remove { id } => removes.push(id),
            }
        }
        let mut made = Created::default();
        for node in creates {
            made.add(node, &self.nodes)?;
        }
        let mut patched = FxHashSet::default();
        for node in &patches {
            if made.contains(&node.id) {
                return Err(format!(
                    "Created node must carry its final properties: {}",
                    node.id
                ));
            }
            let Some(held) = self.nodes.get(&node.id) else {
                return Err(format!("Patch references a missing node: {}", node.id));
            };
            if held.kind != node.kind {
                return Err(format!("Patch changes node kind: {}", node.id));
            }
            if !patched.insert(node.id.as_str()) {
                return Err(format!("Duplicate property patch: {}", node.id));
            }
        }
        for &id in lists.keys() {
            if !self.nodes.contains_key(id) && !made.contains(id) {
                return Err(format!("Children mutation references a missing node: {id}"));
            }
            // Its children came with it: one list per node.
            if made.nested(id) || made.heights.contains_key(id) {
                return Err(format!("Duplicate children mutation: {id}"));
            }
        }
        let mut removed: FxHashSet<&str> = FxHashSet::default();
        let mut removed_roots = Vec::with_capacity(removes.len());
        for &id in &removes {
            if id == self.root {
                return Err("Structural mutations cannot remove the root Window".into());
            }
            if made.contains(id) {
                return Err(format!(
                    "Mutation batch cannot create and remove the same node: {id}"
                ));
            }
            if !self.nodes.contains_key(id) || !removed.insert(id) {
                return Err(format!(
                    "Remove references a missing or duplicate node: {id}"
                ));
            }
            removed_roots.push(id);
        }
        // A removed node goes with all it holds, but what a list of the batch moves elsewhere.
        let listed: FxHashSet<&str> = lists
            .values()
            .flat_map(|children| children.iter())
            .map(String::as_str)
            .filter(|id| self.nodes.contains_key(*id))
            .collect();
        let mut stack: Vec<&str> = removed.iter().copied().collect();
        while let Some(id) = stack.pop() {
            for child in self.children.get(id).into_iter().flatten() {
                if removed.contains(child.as_str()) || listed.contains(child.as_str()) {
                    continue;
                }
                removed.insert(child);
                stack.push(child);
            }
        }
        for id in lists
            .keys()
            .copied()
            .chain(patches.iter().map(|node| node.id.as_str()))
        {
            if removed.contains(id) {
                return Err(format!("Removed node also has another mutation: {id}"));
            }
        }
        // The structure the batch leaves: one tree under the root.
        let alive =
            |id: &str| made.contains(id) || (self.nodes.contains_key(id) && !removed.contains(id));
        let mut parents: FxHashMap<&str, &str> = FxHashMap::default();
        for (&parent, children) in &lists {
            for child in children.iter() {
                if *child == self.root {
                    return Err("Root Window cannot become a child".into());
                }
                if !alive(child) {
                    return Err(format!("Dangling child {child} under {parent}"));
                }
                if made.nested(child) {
                    return Err(format!(
                        "Node {child} cannot have two parents: the node it was created in and {parent}"
                    ));
                }
                if let Some(previous) = parents.insert(child, parent) {
                    return Err(format!(
                        "Node {child} cannot have two parents: {previous} and {parent}"
                    ));
                }
            }
        }
        let updated: FxHashSet<&str> = lists
            .keys()
            .copied()
            .filter(|id| self.nodes.contains_key(*id))
            .collect();
        let list_kept = |parent: &str| !updated.contains(parent) && !removed.contains(parent);
        for (&child, &parent) in &parents {
            if let Some(current) = self.parents.get(child)
                && current != parent
                && list_kept(current.as_str())
            {
                return Err(format!(
                    "Node {child} cannot have two parents: {current} and {parent}"
                ));
            }
        }
        for &id in &removed_roots {
            if let Some(current) = self.parents.get(id)
                && list_kept(current.as_str())
            {
                return Err(format!("Dangling child {id} under {current}"));
            }
        }
        for &parent in &updated {
            for child in self.children.get(parent).into_iter().flatten() {
                if !removed.contains(child.as_str()) && !parents.contains_key(child.as_str()) {
                    return Err(format!("Structural mutation leaves node detached: {child}"));
                }
            }
        }
        if let Some(id) = made.roots.iter().find(|id| !parents.contains_key(**id)) {
            return Err(format!("Structural mutation leaves node detached: {id}"));
        }
        // Each node moved or new reaches the root, with no cycle, within the depth limit.
        let current_parent = |id: &str| self.parents.get(id).map(String::as_str);
        let final_parent = |id: &str| parents.get(id).copied().or_else(|| current_parent(id));
        let mut depths: FxHashMap<&str, usize> = FxHashMap::default();
        let mut checked: FxHashSet<&str> = FxHashSet::default();
        for &id in parents.keys() {
            let moved = made.contains(id) || current_parent(id) != final_parent(id);
            if !moved || checked.contains(id) {
                continue;
            }
            let mut chain: Vec<&str> = Vec::new();
            let mut on_chain: FxHashSet<&str> = FxHashSet::default();
            let mut current = id;
            let base = loop {
                if let Some(depth) = depths.get(current) {
                    break *depth;
                }
                if current == self.root {
                    break 0;
                }
                if !on_chain.insert(current) {
                    return Err(format!("Structural mutation creates a cycle at {current}"));
                }
                chain.push(current);
                let Some(parent) = final_parent(current) else {
                    return Err(format!(
                        "Structural mutation leaves node detached: {current}"
                    ));
                };
                current = parent;
            };
            for (steps, node) in chain.iter().rev().enumerate() {
                depths.insert(node, base + steps + 1);
            }
            let mut stack = vec![(id, depths[id])];
            while let Some((node, depth)) = stack.pop() {
                if depth > DEPTH_LIMIT {
                    return Err("UI tree exceeds depth limit".into());
                }
                if !checked.insert(node) {
                    continue;
                }
                match lists.get(node) {
                    Some(children) => {
                        stack.extend(children.iter().map(|child| (child.as_str(), depth + 1)))
                    }
                    None if self.nodes.contains_key(node) => {
                        stack.extend(
                            self.children
                                .get(node)
                                .into_iter()
                                .flatten()
                                .map(|child| (child.as_str(), depth + 1)),
                        );
                    }
                    None => {
                        if made
                            .heights
                            .get(node)
                            .is_some_and(|height| depth + height > DEPTH_LIMIT)
                        {
                            return Err("UI tree exceeds depth limit".into());
                        }
                    }
                }
            }
        }
        Ok(Plan {
            removed: removed.into_iter().map(str::to_string).collect(),
            parents: parents
                .into_iter()
                .map(|(child, parent)| (child.to_string(), parent.to_string()))
                .collect(),
        })
    }

    fn build(&self, id: &str) -> NativeNode {
        let mut node = self.nodes[id].clone();
        node.children = self
            .children
            .get(id)
            .map(|children| children.iter().map(|child| self.build(child)).collect())
            .unwrap_or_default();
        node
    }

    fn at(&self, position: &[usize]) -> Option<String> {
        let mut id = self.root.clone();
        for &index in position {
            id = self.children.get(&id)?.get(index)?.clone();
        }
        Some(id)
    }
}

#[cfg(test)]
mod tests {
    use super::{Tree, route};
    use rustc_hash::FxHashMap;
    use tarve_native::host::{
        Command, Document, Node as NativeNode, NodeStyle, TreeMutation, WindowOptions,
    };

    fn node(id: &str, kind: &str, children: Vec<NativeNode>) -> NativeNode {
        let mut node = NativeNode::blank(id.to_string(), kind, NodeStyle::default());
        node.children = children;
        node
    }

    fn create(node: NativeNode) -> TreeMutation {
        TreeMutation::Create {
            node: Box::new(node),
        }
    }

    fn list(id: &str, children: &[&str]) -> TreeMutation {
        TreeMutation::Children {
            id: id.into(),
            children: children.iter().map(|child| child.to_string()).collect(),
        }
    }

    fn remove(id: &str) -> TreeMutation {
        TreeMutation::Remove { id: id.into() }
    }

    fn patch(id: &str, kind: &str) -> TreeMutation {
        TreeMutation::Patch {
            node: Box::new(node(id, kind, Vec::new())),
        }
    }

    /// `w` holding `a` (holding the text `t`) and `b`.
    fn tree() -> Tree {
        let mut tree = Tree {
            root: "w".into(),
            ..Tree::default()
        };
        tree.insert(node(
            "w",
            "window",
            vec![
                node("a", "view", vec![node("t", "text", Vec::new())]),
                node("b", "view", Vec::new()),
            ],
        ));
        tree
    }

    /// A batch native refuses is refused with native's reason, and leaves the tree as it was; the
    /// batches it takes apply whole, checked against the tree before them.
    #[test]
    fn the_tree_refuses_the_batches_native_refuses() {
        let refused: Vec<(&str, Vec<TreeMutation>)> = vec![
            (
                "Duplicate children mutation: c",
                vec![
                    create(node("n", "view", vec![node("c", "view", Vec::new())])),
                    list("c", &["t"]),
                    list("a", &[]),
                    list("w", &["a", "b", "n"]),
                ],
            ),
            (
                "Duplicate children mutation: n",
                vec![
                    create(node("n", "view", vec![node("c", "view", Vec::new())])),
                    list("n", &["c", "t"]),
                    list("a", &[]),
                    list("w", &["a", "b", "n"]),
                ],
            ),
            (
                "Duplicate children mutation: a",
                vec![list("a", &["t"]), list("a", &["t"])],
            ),
            (
                "Create references an existing node: t",
                vec![
                    create(node("n", "view", vec![node("t", "text", Vec::new())])),
                    list("w", &["a", "b", "n"]),
                ],
            ),
            // A node the batch removes with its parent is still there while it creates.
            (
                "Create references an existing node: t",
                vec![
                    remove("a"),
                    create(node("n", "view", vec![node("t", "text", Vec::new())])),
                    list("w", &["b", "n"]),
                ],
            ),
            (
                "Mutation batch cannot create and remove the same node: n",
                vec![create(node("n", "view", Vec::new())), remove("n")],
            ),
            (
                "Remove references a missing or duplicate node: b",
                vec![remove("b"), remove("b"), list("w", &["a"])],
            ),
            ("Dangling child b under w", vec![remove("b")]),
            (
                "Structural mutation leaves node detached: n",
                vec![create(node("n", "view", Vec::new()))],
            ),
            (
                "Structural mutation leaves node detached: b",
                vec![list("w", &["a"])],
            ),
            (
                "Created node must carry its final properties: n",
                vec![
                    create(node("n", "view", Vec::new())),
                    patch("n", "view"),
                    list("w", &["a", "b", "n"]),
                ],
            ),
            ("Patch changes node kind: a", vec![patch("a", "text")]),
            (
                "Patch references a missing node: z",
                vec![patch("z", "view")],
            ),
            (
                "Node t cannot have two parents: a and b",
                vec![list("b", &["t"])],
            ),
            (
                "Removed node also has another mutation: t",
                vec![remove("a"), patch("t", "text"), list("w", &["b"])],
            ),
            (
                "Structural mutation creates a cycle at",
                vec![list("a", &["b", "t"]), list("b", &["a"]), list("w", &[])],
            ),
            (
                "Root Window cannot become a child",
                vec![list("a", &["t", "w"])],
            ),
            ("Dangling child z under a", vec![list("a", &["t", "z"])]),
        ];
        for (reason, batch) in refused {
            let mut tree = tree();
            let shown = |tree: &Tree| serde_json::to_value(tree.build("w")).unwrap();
            let before = shown(&tree);
            match tree.apply(&Command::Mutate { mutations: batch }) {
                Ok(()) => panic!("taken, though native refuses it: {reason}"),
                Err(error) => assert!(error.starts_with(reason), "{error:?} is not {reason:?}"),
            }
            assert_eq!(shown(&tree), before, "a refused batch changes nothing");
        }
        // A node created with nothing nested lists its children by mutation, a live one among them;
        // a node moves out of a removed one, which takes the rest with it.
        let mut tree = tree();
        let batch = vec![
            create(node("n", "row", Vec::new())),
            create(node("m", "text", Vec::new())),
            list("n", &["t", "m"]),
            remove("a"),
            list("w", &["n", "b"]),
        ];
        tree.apply(&Command::Mutate { mutations: batch }).unwrap();
        let ids = |node: &NativeNode| {
            node.children
                .iter()
                .map(|child| child.id.clone())
                .collect::<Vec<_>>()
        };
        let root = tree.build("w");
        assert_eq!(ids(&root), ["n", "b"]);
        assert_eq!(ids(&root.children[0]), ["t", "m"]);
        assert!(!tree.nodes.contains_key("a") && tree.parents["t"] == "n");
        // Removing a node and its child's list in one batch: both checked against the tree before.
        tree.apply(&Command::Mutate {
            mutations: vec![remove("n"), list("w", &["b"])],
        })
        .unwrap();
        assert!(
            !["n", "t", "m"]
                .iter()
                .any(|id| tree.nodes.contains_key(*id) || tree.parents.contains_key(*id))
        );
        assert!(
            tree.apply(&Command::Patch {
                nodes: vec![node("t", "text", Vec::new())]
            })
            .is_err(),
            "a patch of a removed node"
        );
        assert!(
            tree.apply(&Command::Update {
                root: Box::new(node("w", "view", Vec::new()))
            })
            .is_err(),
            "a document whose root is no Window"
        );
    }

    /// A window `OpenWindow` opened takes its batches (`ToWindow`) checked against its own tree, as
    /// native's bridge routes them; one addressing another window from inside is refused.
    #[test]
    fn a_second_windows_batches_are_checked_against_its_tree() {
        let (mut first, mut windows) = (tree(), FxHashMap::default());
        let to = |command: Command| Command::ToWindow {
            window: "second".into(),
            command: Box::new(command),
        };
        let document = Document::new(
            WindowOptions::default(),
            node("s", "window", vec![node("x", "view", Vec::new())]),
        );
        route(
            &mut first,
            &mut windows,
            &Command::OpenWindow {
                window: "second".into(),
                document: Box::new(document),
            },
        )
        .unwrap();
        route(
            &mut first,
            &mut windows,
            &to(Command::Mutate {
                mutations: vec![
                    create(node("y", "view", Vec::new())),
                    list("s", &["x", "y"]),
                ],
            }),
        )
        .unwrap();
        let error = route(
            &mut first,
            &mut windows,
            &to(Command::Mutate {
                mutations: vec![remove("x")],
            }),
        )
        .unwrap_err();
        assert!(error.starts_with("Dangling child x under s"), "{error:?}");
        assert!(
            route(
                &mut first,
                &mut windows,
                &to(Command::Mutate {
                    mutations: vec![remove("a")]
                })
            )
            .is_err(),
            "the first window's node"
        );
        assert!(
            route(&mut first, &mut windows, &to(to(Command::Close))).is_err(),
            "a window command inside one"
        );
        route(
            &mut first,
            &mut windows,
            &Command::Mutate {
                mutations: vec![remove("b"), list("w", &["a"])],
            },
        )
        .unwrap();
        route(&mut first, &mut windows, &to(Command::Close)).unwrap();
        assert!(windows.is_empty(), "closed");
    }
}
