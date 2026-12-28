//! A batch native refused leaves that window's tree other than what the app's elements hold: the
//! window's tree goes whole on the next flush (`Dom::replace_root`, `Dom::replace_windows`), which
//! native takes as an update by id (it cannot refuse one it got), keeping what a node whose id stays
//! holds. A whole tree native refuses (the document itself) is reported once, and sent again only
//! once the tree changed.
use std::sync::Arc;

/// A window: `None` the first, else one `open_window` opened.
type Window = Option<Arc<str>>;

#[derive(Default)]
pub(crate) struct Recovery {
    /// Windows sent whole (or to be on the next flush), nothing of their tree sent after: a refusal
    /// of theirs arriving now is of a batch before it, which the whole tree replaces.
    resent: Vec<Window>,
    /// Windows whose whole tree native refused, with what it said: it holds an older tree than
    /// their batches change, so their next change goes whole.
    broken: Vec<(Window, String)>,
    /// A window to send whole was marked during this flush: the commit flushes again.
    pub(crate) marked: bool,
}

impl Recovery {
    /// Nothing refused waits: all the ordinary path checks.
    pub(crate) fn idle(&self) -> bool {
        self.resent.is_empty() && self.broken.is_empty()
    }

    /// Whether native refused `window`'s whole tree and it did not change since.
    pub(crate) fn broken(&self, window: Option<&Arc<str>>) -> bool {
        self.broken.iter().any(|(at, _)| at.as_ref() == window)
    }

    /// Whether a refusal of `window` arriving now is of a batch the whole tree sent since replaced.
    pub(crate) fn superseded(&self, window: Option<&Arc<str>>) -> bool {
        self.resent.iter().any(|at| at.as_ref() == window) || self.broken(window)
    }

    /// `window`'s whole tree goes on the next flush, before any batch of it.
    pub(crate) fn going_whole(&mut self, window: Option<&Arc<str>>) {
        if !self.resent.iter().any(|at| at.as_ref() == window) {
            self.resent.push(window.cloned());
        }
    }

    /// `window`'s whole tree went.
    pub(crate) fn sent_whole(&mut self, window: Option<&Arc<str>>) {
        self.broken.retain(|(at, _)| at.as_ref() != window);
        self.going_whole(window);
    }

    /// A batch of `window`'s tree went: a refusal from now on may be of it.
    pub(crate) fn sent_batch(&mut self, window: Option<&Arc<str>>) {
        self.resent.retain(|at| at.as_ref() != window);
    }

    /// Native refused `window`'s whole tree, saying `message`: whether that is news (the first such
    /// refusal, or another message).
    pub(crate) fn refused_whole(&mut self, window: Option<&Arc<str>>, message: &str) -> bool {
        self.resent.retain(|at| at.as_ref() != window);
        match self.broken.iter_mut().find(|(at, _)| at.as_ref() == window) {
            Some((_, said)) if said == message => false,
            Some((_, said)) => {
                message.clone_into(said);
                true
            }
            None => {
                self.broken.push((window.cloned(), message.to_string()));
                true
            }
        }
    }

    /// `window` closed: nothing of it waits.
    pub(crate) fn closed(&mut self, window: &Arc<str>) {
        self.resent.retain(|at| at.as_ref() != Some(window));
        self.broken.retain(|(at, _)| at.as_ref() != Some(window));
    }
}
