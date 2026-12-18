//! `fs.watch` for the JS app (packages/core/android/shims/fs.ts) over src/fs_watch.rs: each
//! watcher's thread queues its changes and wakes the app loop, which hands them to
//! `__tarveWatchEvent`.

use super::{exception, io_error};
use crate::android::{LOG_ERROR, log, notify_host};
use crate::fs_watch::{Change, Watcher};
use rquickjs::{Ctx, Function, Object};
use std::collections::{HashMap, HashSet};
use std::sync::Mutex;

struct Watching {
    watchers: HashMap<u32, Watcher>,
    /// Watchers that keep the app loop running (`persistent`, not `unref()`ed).
    referenced: HashSet<u32>,
}

static WATCHING: Mutex<Option<Watching>> = Mutex::new(None);
static CHANGES: Mutex<Vec<(u32, Change)>> = Mutex::new(Vec::new());

fn watching<T>(f: impl FnOnce(&mut Watching) -> T) -> T {
    f(WATCHING
        .lock()
        .unwrap_or_else(|p| p.into_inner())
        .get_or_insert_with(|| Watching {
            watchers: HashMap::new(),
            referenced: HashSet::new(),
        }))
}

/// A persistent watcher keeps the app loop running, as in Node and Bun.
pub(super) fn alive() -> bool {
    watching(|watching| !watching.referenced.is_empty())
}

pub(super) fn install<'js>(ctx: &Ctx<'js>, host: &Object<'js>) -> rquickjs::Result<()> {
    host.set(
        "watch",
        Function::new(
            ctx.clone(),
            |ctx: Ctx<'js>, id: u32, path: String, recursive: bool, persistent: bool| {
                let watcher =
                    crate::fs_watch::watch(std::path::Path::new(&path), recursive, move |change| {
                        CHANGES
                            .lock()
                            .unwrap_or_else(|p| p.into_inner())
                            .push((id, change));
                        notify_host();
                    })
                    .map_err(|error| io_error(&ctx, "watch", &path, error))?;
                watching(|watching| {
                    watching.watchers.insert(id, watcher);
                    if persistent {
                        watching.referenced.insert(id);
                    }
                });
                Ok::<_, rquickjs::Error>(())
            },
        )?,
    )?;
    host.set(
        "watchRef",
        Function::new(ctx.clone(), |id: u32, referenced: bool| {
            watching(|watching| {
                if referenced && watching.watchers.contains_key(&id) {
                    watching.referenced.insert(id);
                } else {
                    watching.referenced.remove(&id);
                }
            });
        })?,
    )?;
    host.set(
        "unwatch",
        Function::new(ctx.clone(), |id: u32| {
            let watcher = watching(|watching| {
                watching.referenced.remove(&id);
                watching.watchers.remove(&id)
            });
            if let Some(watcher) = watcher {
                watcher.close();
            }
            CHANGES
                .lock()
                .unwrap_or_else(|p| p.into_inner())
                .retain(|(watched, _)| *watched != id);
        })?,
    )?;
    Ok(())
}

/// Hands the queued changes to the app.
pub(super) fn deliver(context: &rquickjs::Context) {
    let changes = std::mem::take(&mut *CHANGES.lock().unwrap_or_else(|p| p.into_inner()));
    if changes.is_empty() {
        return;
    }
    context.with(|ctx| {
        let Ok(callback) = ctx.globals().get::<_, Function>("__tarveWatchEvent") else {
            return;
        };
        for (
            id,
            Change {
                event_type,
                filename,
            },
        ) in changes
        {
            if let Err(error) = callback.call::<_, ()>((id, event_type, filename)) {
                log(LOG_ERROR, &exception(&ctx, error));
            }
        }
    });
}
