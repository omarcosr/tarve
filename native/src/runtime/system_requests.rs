//! Requests answered beside the tree: file dialogs (`fileDialog`), web sign-in (`webSignIn`,
//! Android), runtime permissions (`permissions`), the device services of crate::device
//! (`share`, `location`, `authenticate`) and the frame and memory statistics (`stats`).
use super::*;

impl App {
    /// Windows and Linux block in the dialog and answer here; Android opens the system
    /// document picker, which answers through the bridge's queue once the user picks.
    pub(super) fn file_dialog(
        &mut self,
        request_id: String,
        mode: &str,
        options: FileDialogOptions,
    ) {
        #[cfg(target_os = "android")]
        let result = crate::android::file_dialog::start(&request_id, mode, &options)
            .map(|()| None::<Vec<String>>);
        #[cfg(not(target_os = "android"))]
        let result = run_file_dialog(self.window.as_ref(), mode, options).map(Some);
        let (paths, error) = match result {
            Ok(Some(paths)) => (paths, None),
            Ok(None) => return,
            Err(message) => (Vec::new(), Some(message)),
        };
        self.events
            .push(Event::FileDialog(crate::event::FileDialogAnswer {
                error,
                paths,
                request_id,
            }));
    }

    /// Android opens the sign-in page; elsewhere the request fails at once.
    pub(super) fn web_sign_in(&mut self, request: crate::protocol::requests::WebSignIn) {
        #[cfg(target_os = "android")]
        let started = crate::android::web_sign_in::start(
            &request.request_id,
            &request.url,
            &request.cookie_url,
            &request.cookies,
        );
        #[cfg(not(target_os = "android"))]
        let started: Result<(), String> = {
            let _ = (&request.url, &request.cookie_url, &request.cookies);
            Err("webSignIn is available on Android only".into())
        };
        if let Err(message) = started {
            self.events
                .push(Event::WebSignIn(crate::event::WebSignInAnswer {
                    cookie: None,
                    error: Some(message),
                    request_id: request.request_id,
                }));
        }
    }

    /// Runtime permissions: Android asks the user (`dev.tarve.TarvePermissions`) and answers
    /// through the bridge's queue; desktops have no per-app permission prompt, so every name
    /// is granted there.
    pub(super) fn permissions(&mut self, request: crate::protocol::requests::Permissions) {
        #[cfg(target_os = "android")]
        let result = match request.action.as_str() {
            "check" => crate::android::permissions::check(&request.permissions).map(Some),
            "request" => {
                crate::android::permissions::request(&request.request_id, &request.permissions)
            }
            other => Err(format!("unknown permissions action {other}")),
        };
        #[cfg(not(target_os = "android"))]
        let result: Result<Option<std::collections::BTreeMap<String, String>>, String> =
            match request.action.as_str() {
                "check" | "request" => Ok(Some(
                    request
                        .permissions
                        .iter()
                        .map(|name| (name.clone(), "granted".to_string()))
                        .collect(),
                )),
                other => Err(format!("unknown permissions action {other}")),
            };
        let (results, error) = match result {
            Ok(Some(results)) => (results, None),
            Ok(None) => return,
            Err(message) => (Default::default(), Some(message)),
        };
        self.events
            .push(Event::Permissions(crate::event::PermissionsAnswer {
                error,
                request_id: request.request_id,
                results,
            }));
    }

    /// The app's MPRIS player (crate::mpris), named by its identity, else its title; its
    /// controls come back as `systemMedia` actions, and why it could not start as an error.
    #[cfg(target_os = "linux")]
    pub(super) fn start_media_player(&self) -> Result<crate::mpris::Player, String> {
        let identity = self.document.app_identity.as_ref();
        let title = &self.document.window.title;
        let name = crate::mpris::bus_name(
            identity.map_or(title.as_str(), |identity| identity.id.as_str()),
            std::process::id(),
        );
        let proxy = std::sync::Mutex::new(self.event_proxy.clone());
        let events = self.events.clone();
        crate::mpris::Player::new(
            name,
            identity.map_or_else(|| title.clone(), |identity| identity.name.clone()),
            identity
                .map(|identity| identity.id.clone())
                .unwrap_or_default(),
            std::sync::Arc::new(move |action, time| {
                let proxy = proxy.lock().unwrap_or_else(|p| p.into_inner());
                let _ = proxy.send_event(Command::SystemMediaEvent {
                    action: action.into(),
                    time,
                });
            }),
            move |message| events.push(error(message)),
        )
    }

    /// The system share sheet (crate::device): answered once it is shown, or with
    /// `supported: false` where the platform has none.
    pub(super) fn share(&mut self, request: crate::protocol::requests::Share) {
        let (supported, error) = match crate::device::share(self.window.as_deref(), &request) {
            Ok(supported) => (supported, None),
            Err(message) => (true, Some(message)),
        };
        self.events.push(Event::Share(crate::event::ShareAnswer {
            error,
            request_id: request.request_id,
            supported,
        }));
    }

    /// `setSystemBars` (crate::device). Laying out edge to edge (or no longer) moves the UI at once.
    pub(super) fn system_bars(&mut self, request: &crate::protocol::requests::SystemBars) {
        let event = crate::device::system_bars(request);
        if matches!(&event, Event::SystemBars(answer) if answer.supported)
            && request.edge_to_edge.is_some()
            && let Some(window) = &self.window
        {
            self.tree.dirty.layout = true;
            request_frame(window);
        }
        self.events.push(event);
    }

    /// `getCurrentPosition` / `watchPosition` (crate::device); answers arrive later.
    pub(super) fn location(&mut self, request: crate::protocol::requests::Location) {
        crate::device::location(request, self.events.clone());
    }

    /// `recognizeSpeech` (crate::device): Android SpeechRecognizer; answers arrive later.
    pub(super) fn speech(&mut self, request: crate::protocol::requests::Speech) {
        crate::device::speech(request, self.events.clone());
    }

    /// `authenticate` (crate::device): BiometricPrompt, Windows Hello; answers arrive later.
    pub(super) fn authenticate(&mut self, request: crate::protocol::requests::Authenticate) {
        crate::device::authenticate(self.window.as_deref(), request, self.events.clone());
    }

    /// Frame phase percentiles and memory by startup stage; `reset` clears the samples. The
    /// answer goes once the video memory is read, off this thread (`with_video_memory`).
    pub(super) fn stats(&mut self, request_id: String, reset: bool) {
        let (decoded, encoded) = self.tree.image_memory();
        let mb = |bytes: usize| (bytes as f64 / 1048576.0 * 10.0).round() / 10.0;
        let phases = self.frame_stats.summary();
        let images = crate::event::ImageMemory {
            decoded_mb: mb(decoded),
            encoded_mb: mb(encoded),
        };
        let input = self.input_latency.summary();
        if reset {
            self.frame_stats.reset();
            self.input_latency.reset();
        }
        let events = self.events.clone();
        crate::stats::with_video_memory(
            self.memory_stages.summary(),
            crate::stats::process_video_memory,
            move |memory| {
                events.push(Event::Stats(Box::new(crate::event::StatsAnswer {
                    request_id,
                    stats: crate::event::Stats {
                        images: Some(images),
                        input: Some(input),
                        memory: Some(memory),
                        phases: Some(phases),
                    },
                })));
            },
        );
    }
}
