//! crate::files' file manager on Linux: `org.freedesktop.FileManager1.ShowItems` (Nautilus,
//! Dolphin, Nemo, Thunar, Caja…), else `xdg-open` on the folder.
use std::path::Path;

/// Opens the file manager on the folder holding `path`, `path` selected; without a file manager
/// on the session bus, `xdg-open` opens the folder.
pub(super) fn show_in_folder(path: &Path) -> Result<(), String> {
    let uri = super::file_uri(path);
    let Err(error) = async_io::block_on(show_items(&uri)) else {
        return Ok(());
    };
    open_folder(path).map_err(|fallback| {
        format!(
            "could not show {}: no file manager answered on the session bus ({error}) and {fallback}",
            path.display()
        )
    })
}

/// `ShowItems([uri], "")` on the session bus.
pub(super) async fn show_items(uri: &str) -> zbus::Result<()> {
    let connection = crate::dbus::session().await?;
    let proxy = zbus::Proxy::new(
        &connection,
        "org.freedesktop.FileManager1",
        "/org/freedesktop/FileManager1",
        "org.freedesktop.FileManager1",
    )
    .await?;
    proxy.call::<_, _, ()>("ShowItems", &(vec![uri], "")).await
}

fn open_folder(path: &Path) -> Result<(), String> {
    let folder = path.parent().unwrap_or(path);
    let mut child = std::process::Command::new("xdg-open")
        .arg(folder)
        .spawn()
        .map_err(|error| format!("xdg-open could not start: {error}"))?;
    // xdg-open may stay until the file manager it started ends: it is waited for (and reaped)
    // on a thread of its own instead of the request's.
    std::thread::Builder::new()
        .name("tarve-xdg-open".into())
        .spawn(move || child.wait())
        .map_err(|error| format!("xdg-open: {error}"))?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::{Arc, Mutex};

    /// Each `ShowItems` call's URIs and startup id.
    type Shown = Arc<Mutex<Vec<(Vec<String>, String)>>>;

    struct FileManager {
        shown: Shown,
    }

    #[zbus::interface(name = "org.freedesktop.FileManager1")]
    impl FileManager {
        fn show_items(&self, uris: Vec<String>, startup_id: String) {
            self.shown.lock().unwrap().push((uris, startup_id));
        }
    }

    /// A real session bus (scripts/test-linux-session-bus.sh): a fake file manager owns the
    /// name and hears the file's URI; once it is gone the call fails, which is when
    /// `show_in_folder` falls back to xdg-open.
    #[test]
    #[ignore = "needs a private session bus: scripts/test-linux-session-bus.sh"]
    fn show_items_reaches_the_file_manager_on_the_session_bus() {
        crate::dbus::assert_private_bus();
        let shown = Shown::default();
        let service = async_io::block_on(async {
            zbus::connection::Builder::session()?
                .name("org.freedesktop.FileManager1")?
                .serve_at(
                    "/org/freedesktop/FileManager1",
                    FileManager {
                        shown: shown.clone(),
                    },
                )?
                .build()
                .await
        })
        .expect("a fake file manager on the session bus");
        let uri = crate::files::file_uri(Path::new("/tmp/a b.txt"));
        async_io::block_on(show_items(&uri)).expect("ShowItems answered");
        assert_eq!(
            *shown.lock().unwrap(),
            [(vec!["file:///tmp/a%20b.txt".to_owned()], String::new())]
        );
        async_io::block_on(service.close()).unwrap();
        assert!(async_io::block_on(show_items(&uri)).is_err());
    }
}
