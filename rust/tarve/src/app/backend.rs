//! Where commands go and events come from: the native window, or a headless host that records the
//! commands (`testing`).
use super::{AppOptions, Message};
use std::sync::mpsc::Sender;
use tarve_native::host::{Command, Host, Node as NativeNode, WindowOptions};

/// What opening the window takes: its options, the first tree, the app's document options,
/// and the channel native events go to.
pub(crate) struct Start {
    pub window: WindowOptions,
    pub root: NativeNode,
    /// The document's options and the channel native events go to: the window's (a headless
    /// host has no document, and its events come from the test).
    pub options: AppOptions,
    pub events: Sender<Message>,
}

pub(crate) trait Backend {
    /// A window shows the app: it answers layout reads and runs on the real clock (a headless
    /// host does neither: its clock moves when the test says).
    const WINDOW: bool = true;
    fn start(&mut self, start: Start) -> Result<(), String>;
    /// Sends `command`; native refuses one that would break its tree.
    fn send(&mut self, command: Command) -> Result<(), String>;
    /// The app ended: waits for the window's thread.
    fn finish(&mut self) -> Result<(), String> {
        Ok(())
    }
    /// A handle other threads send through (the automation script's).
    fn host(&self) -> Option<Host> {
        None
    }
    /// Whether the system is dark (what a `"system"` theme follows).
    fn system_dark() -> bool {
        false
    }
}

/// What a headless host holds: the start it got and every command sent since.
#[cfg(any(test, feature = "testing"))]
#[derive(Default)]
pub(crate) struct Recorded {
    pub window: Option<WindowOptions>,
    pub root: Option<NativeNode>,
    pub commands: Vec<Command>,
    /// Refusals a test asked for, still to come.
    #[cfg(test)]
    pub refusals: Vec<Refusal>,
}

/// Refusals a test asks of the headless host: of the next `times` commands of `window`'s tree
/// (`None`: the first's), as native refuses one.
#[cfg(test)]
pub(crate) struct Refusal {
    pub window: Option<String>,
    /// When sent, as the bridge's checks refuse a command; else on the window's thread, as it
    /// refuses a batch against its tree (an `error` event after; an update it cannot refuse).
    pub now: bool,
    pub times: usize,
}

/// The window of a command of a tree (`None`: the first; an answer to held input is none), and
/// whether it is the whole tree.
#[cfg(test)]
pub(crate) fn tree_command(command: &Command) -> Option<(Option<&str>, bool)> {
    match command {
        Command::Update { .. } => Some((None, true)),
        Command::Patch { nodes } if nodes.is_empty() => None,
        Command::Mutate { .. } | Command::Patch { .. } | Command::SetNodes { .. } => {
            Some((None, false))
        }
        Command::ToWindow { window, command } => {
            tree_command(command).map(|(_, whole)| (Some(window.as_str()), whole))
        }
        _ => None,
    }
}

/// Whether one of `refusals` takes `command` (sent `now`, or reaching the window's thread).
#[cfg(test)]
pub(crate) fn refused(refusals: &mut Vec<Refusal>, command: &Command, now: bool) -> bool {
    let Some((window, whole)) = tree_command(command) else {
        return false;
    };
    if whole && !now {
        return false;
    }
    let Some(at) = refusals
        .iter()
        .position(|refusal| refusal.now == now && refusal.window.as_deref() == window)
    else {
        return false;
    };
    refusals[at].times -= 1;
    if refusals[at].times == 0 {
        refusals.remove(at);
    }
    true
}

/// A host with no window: it records what the app sends.
#[cfg(any(test, feature = "testing"))]
#[derive(Clone, Default)]
pub(crate) struct Headless {
    pub recorded: std::rc::Rc<std::cell::RefCell<Recorded>>,
}

#[cfg(any(test, feature = "testing"))]
impl Backend for Headless {
    const WINDOW: bool = false;

    fn start(&mut self, start: Start) -> Result<(), String> {
        let mut recorded = self.recorded.borrow_mut();
        recorded.window = Some(start.window);
        recorded.root = Some(start.root);
        Ok(())
    }

    fn send(&mut self, command: Command) -> Result<(), String> {
        let mut recorded = self.recorded.borrow_mut();
        #[cfg(test)]
        if refused(&mut recorded.refusals, &command, true) {
            return Err("refused on purpose".into());
        }
        recorded.commands.push(command);
        Ok(())
    }
}
