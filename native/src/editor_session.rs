//! The soft keyboard of a hinted field on Android types through TarveActivity's editor view
//! (`android::editor`), whose input connection outlives the field it typed for. The tree ends a
//! composition itself (committed in its field as focus leaves it or the keyboard restarts,
//! dropped when the tree cancels it: a press on the field, an app edit or selection), while the
//! connection still holds it and commits it as it closes: again, into whatever has focus next or
//! at a caret that moved. Each connection gets a session; its edits carry it and apply only while
//! it is the current one, to the field it was opened for.
use crate::event::Event;
use crate::tree::Tree;

/// What the keyboard did in the editor view.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Edit {
    /// The composition so far (empty: none).
    Compose(String),
    /// Text to type, ending the composition.
    Commit(String),
    /// `deleteSurroundingText` (UTF-16 units) or, with `code_points`,
    /// `deleteSurroundingTextInCodePoints`.
    Delete {
        before: usize,
        after: usize,
        code_points: bool,
    },
}

#[derive(Default)]
pub(crate) struct EditorSession {
    current: u32,
    /// The field the current session types into; None while the editor view is not in use.
    field: Option<String>,
}

impl EditorSession {
    /// Starts a new session for `field` (None: the editor view is no longer used); what the
    /// connections of earlier ones send is dropped from now on, so a composition the tree
    /// ended no longer needs blocking in it. One still open in the current session's field is
    /// committed there first, as an EditText's `restartInput` ends it (a new keyboard on the
    /// same field). The session the editor view's next connection carries, and the commit's
    /// events.
    pub(crate) fn restart(&mut self, tree: &mut Tree, field: Option<String>) -> (u32, Vec<Event>) {
        let events = match self.field.as_deref() {
            Some(open) if tree.ime_target() == Some(open) => tree.ime_finish(),
            _ => vec![],
        };
        self.current = self.current.wrapping_add(1);
        if let Some(field) = &field {
            tree.ime_enabled(field);
        }
        self.field = field;
        (self.current, events)
    }

    /// Whether the session must restart (and the editor view with it): its field lost focus, or
    /// the tree cancelled a composition in it that the editor view still holds.
    pub(crate) fn stale(&self, tree: &Tree) -> bool {
        self.field.as_deref().is_some_and(|field| {
            tree.focused.as_deref() != Some(field) || tree.ime_blocked_on(field)
        })
    }

    /// Applies the current session's edits to its field, in order, as an IME's; the rest are
    /// dropped, and so is everything while the session is stale.
    pub(crate) fn apply(&self, tree: &mut Tree, edits: Vec<(u32, Edit)>) -> Vec<Event> {
        let mut events = vec![];
        let Some(field) = self.field.as_deref() else {
            return events;
        };
        for (session, edit) in edits {
            if session != self.current || self.stale(tree) {
                continue;
            }
            match edit {
                Edit::Compose(text) => {
                    let end = text.len();
                    tree.ime_preedit(field, &text, Some((end, end)));
                }
                Edit::Commit(text) => events.extend(tree.ime_commit(field, &text)),
                Edit::Delete {
                    before,
                    after,
                    code_points,
                } => events.extend(tree.delete_surrounding(field, before, after, code_points)),
            }
        }
        events
    }
}
