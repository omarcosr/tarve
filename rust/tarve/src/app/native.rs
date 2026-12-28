//! The native window, through `tarve_native::host`: events reach the app thread through its
//! channel as native made them (moved, never serialized).
use super::Message;
use super::backend::{Backend, Start};
use tarve_native::host::{self, Command, Document, HostEvent};

#[derive(Default)]
pub(crate) struct Native {
    host: Option<host::Host>,
}

impl Backend for Native {
    fn start(&mut self, start: Start) -> Result<(), String> {
        let Start {
            window,
            root,
            options,
            events,
        } = start;
        let mut document = Document::new(window, root);
        document.keep_running = options.keep_running;
        document.low_power = options.low_power;
        document.memory_trim_delay = options.memory_trim_delay;
        document.msaa = options.msaa;
        document.keyboard_events = options.keyboard_events;
        document.pointer_events = options.pointer_events;
        crate::api::document(&options, &mut document);
        let host = host::start(document, move |event: HostEvent| {
            // The app thread gone (it ended or panicked), nothing waits for the event.
            let _ = events.send(Message::Native(event));
        })?;
        self.host = Some(host);
        Ok(())
    }

    fn send(&mut self, command: Command) -> Result<(), String> {
        match &self.host {
            Some(host) => host.send(command),
            None => Err("the window is not open".into()),
        }
    }

    fn finish(&mut self) -> Result<(), String> {
        match self.host.take() {
            Some(host) => host.join(),
            None => Ok(()),
        }
    }

    fn host(&self) -> Option<host::Host> {
        self.host.clone()
    }

    fn system_dark() -> bool {
        host::system_appearance().color_scheme == "dark"
    }
}

/// An app that did not finish (its thread panicked): the window closes, and its thread is waited
/// for, so the process never stays on a window nobody answers.
impl Drop for Native {
    fn drop(&mut self) {
        if let Some(host) = self.host.take() {
            if let Err(error) = host.send(Command::Quit) {
                eprintln!("tarve: the window could not be closed: {error}");
                return;
            }
            if let Err(error) = host.join() {
                eprintln!("tarve: the window's thread ended with an error: {error}");
            }
        }
    }
}
