//! Dialogs the system shows for the app: files and folders to open or save, a web sign-in
//! (Android), and runtime permissions (Android's prompt; desktops grant everything).
use super::request::Request;
use super::{AppHandle, Error, methods, unexpected};
use std::collections::BTreeMap;
use std::sync::Arc;
use tarve_native::host::{self, Command, Event};

pub use tarve_native::host::{FileDialogFilter, FileDialogOptions};

/// A runtime permission's state.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PermissionState {
    Granted,
    Prompt,
    Denied,
}

impl PermissionState {
    fn parse(state: &str) -> Self {
        match state {
            "granted" => Self::Granted,
            "prompt" => Self::Prompt,
            _ => Self::Denied,
        }
    }
}

/// `web_sign_in`'s options: the https page to sign in at, the https URL whose cookies are read,
/// and the cookies wanted (at least one).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct WebSignInOptions {
    pub url: String,
    pub cookie_url: String,
    pub cookies: Vec<String>,
}

fn validate(options: &FileDialogOptions) -> Result<(), Error> {
    let long = |text: &Option<String>, limit: usize| {
        text.as_ref()
            .is_some_and(|text| text.encode_utf16().count() > limit)
    };
    if long(&options.title, 4096)
        || long(&options.file_name, 4096)
        || long(&options.directory, 32_768)
    {
        return super::invalid("file dialog text exceeds length limit");
    }
    if options.filters.len() > 64 {
        return super::invalid("file dialog filter limit exceeded");
    }
    for filter in &options.filters {
        if filter.name.is_empty()
            || filter.name.encode_utf16().count() > 256
            || filter.extensions.is_empty()
            || filter.extensions.len() > 64
        {
            return super::invalid("file dialog filters require a name and 1-64 extensions");
        }
        let invalid = filter.extensions.iter().any(|extension| {
            let value = extension.trim();
            let value = value.strip_prefix('.').unwrap_or(value);
            value.is_empty()
                || value.encode_utf16().count() > 32
                || value.contains(['\\', '/', '*', '?'])
        });
        if invalid {
            return super::invalid("invalid file dialog extension");
        }
    }
    Ok(())
}

fn file_dialog<T: Send + 'static>(
    app: &AppHandle,
    mode: &'static str,
    options: FileDialogOptions,
    pick: fn(Vec<String>) -> T,
) -> Result<Request<T>, Error> {
    host::install_file_dialog();
    validate(&options)?;
    Ok(app.request(
        move |request_id| {
            Command::FileDialog(host::FileDialog {
                mode: mode.into(),
                options,
                request_id,
            })
        },
        move |event| match event {
            Event::FileDialog(answer) => match answer.error {
                Some(error) => Err(Error::Native(error)),
                None => Ok(pick(answer.paths)),
            },
            _ => unexpected("file dialog"),
        },
    ))
}

fn check_names(names: &[String]) -> Result<(), Error> {
    let valid = |name: &String| {
        let mut chars = name.chars();
        chars
            .next()
            .is_some_and(|c| c.is_ascii_alphabetic() || c == '_')
            && chars.all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '.')
    };
    if names.iter().all(valid) {
        Ok(())
    } else {
        super::invalid("permissions need names like CAMERA or android.permission.CAMERA")
    }
}

fn permissions_answer(event: Event) -> Result<BTreeMap<String, PermissionState>, Error> {
    match event {
        Event::Permissions(answer) => match answer.error {
            Some(error) => Err(Error::Native(error)),
            None => Ok(answer
                .results
                .iter()
                .map(|(name, state)| (name.clone(), PermissionState::parse(state)))
                .collect()),
        },
        _ => unexpected("permissions"),
    }
}

/// Asks native for the permissions `names` (`check` or `request`), on the app thread.
pub(crate) fn permissions(
    state: &mut super::State,
    window: &Option<Arc<str>>,
    action: &'static str,
    names: Vec<String>,
) -> Request<BTreeMap<String, PermissionState>> {
    host::install_device();
    if names.is_empty() {
        return Request::done(Ok(BTreeMap::new()));
    }
    state.request(
        window,
        move |request_id| {
            Command::Permissions(host::Permissions {
                action: action.into(),
                permissions: names,
                request_id,
            })
        },
        permissions_answer,
    )
}

fn permissions_request(
    app: &AppHandle,
    action: &'static str,
    names: &[String],
) -> Result<Request<BTreeMap<String, PermissionState>>, Error> {
    host::install_device();
    check_names(names)?;
    if names.is_empty() {
        return Ok(Request::done(Ok(BTreeMap::new())));
    }
    let names = names.to_vec();
    Ok(app.request(
        move |request_id| {
            Command::Permissions(host::Permissions {
                action: action.into(),
                permissions: names,
                request_id,
            })
        },
        permissions_answer,
    ))
}

methods! { METHODS;
    /// A file to open; `None` when cancelled.
    pub fn open_file_dialog(&self, options: FileDialogOptions) -> Result<Request<Option<String>>, Error> {
        file_dialog(self, "openFile", options, |paths| paths.into_iter().next())
    }

    /// Files to open; none when cancelled.
    pub fn open_files_dialog(&self, options: FileDialogOptions) -> Result<Request<Vec<String>>, Error> {
        file_dialog(self, "openFiles", options, |paths| paths)
    }

    /// A folder; `None` when cancelled.
    pub fn open_folder_dialog(&self, options: FileDialogOptions) -> Result<Request<Option<String>>, Error> {
        file_dialog(self, "openFolder", options, |paths| paths.into_iter().next())
    }

    /// Where to save; `None` when cancelled.
    pub fn save_file_dialog(&self, options: FileDialogOptions) -> Result<Request<Option<String>>, Error> {
        file_dialog(self, "saveFile", options, |paths| paths.into_iter().next())
    }

    /// Android: signs in at `url` in the system's browser view; the cookies wanted of `cookie_url`
    /// once they are set (`None`: none was).
    pub fn web_sign_in(&self, options: WebSignInOptions) -> Result<Request<Option<String>>, Error> {
        host::install_device();
        if !options.url.starts_with("https://") || !options.cookie_url.starts_with("https://") || options.cookies.is_empty() {
            return super::invalid("web_sign_in needs https url and cookie_url and at least one cookie name");
        }
        Ok(self.request(
            move |request_id| Command::WebSignIn(host::WebSignIn { url: options.url, cookie_url: options.cookie_url, cookies: options.cookies, request_id }),
            |event| match event {
                Event::WebSignIn(answer) => match answer.error {
                    Some(error) => Err(Error::Native(error)),
                    None => Ok(answer.cookie.flatten()),
                },
                _ => unexpected("web_sign_in"),
            },
        ))
    }

    /// The state of runtime permissions by name (`CAMERA`, `android.permission.CAMERA`).
    pub fn check_permissions(&self, names: &[String]) -> Result<Request<BTreeMap<String, PermissionState>>, Error> {
        permissions_request(self, "check", names)
    }

    /// Shows Android's prompt for the permissions `names` not granted yet; their states after.
    pub fn request_permissions(&self, names: &[String]) -> Result<Request<BTreeMap<String, PermissionState>>, Error> {
        permissions_request(self, "request", names)
    }
}
