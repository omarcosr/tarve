//! The `error` events the native side sends to the app.
use crate::event::{ErrorReport, Event};

fn report(message: impl ToString, fatal: Option<bool>) -> Event {
    Event::Error(ErrorReport {
        fatal,
        message: message.to_string(),
        refused: false,
    })
}

/// An error the app reports; whether it is fatal is left to where it happens (before `ready` it fails it).
pub fn error(message: impl ToString) -> Event {
    report(message, None)
}

/// `error` for a batch of the tree the window refused whole (`ErrorReport::refused`).
pub fn refused(message: impl ToString) -> Event {
    Event::Error(ErrorReport {
        fatal: None,
        message: message.to_string(),
        refused: true,
    })
}

/// An error that ended the window (or the app, for the main window); `closed` follows.
pub fn fatal_error(message: impl ToString) -> Event {
    report(message, Some(true))
}

/// An error that leaves the app usable (window finish such as rounded corners or the
/// border colour): reported, but it does not fail `ready`.
pub fn nonfatal_error(message: impl ToString) -> Event {
    report(message, Some(false))
}
