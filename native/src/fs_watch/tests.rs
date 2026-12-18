use super::*;

fn raw_bytes(events: &[(i32, u32, &str)]) -> Vec<u8> {
    let mut bytes = Vec::new();
    for (wd, mask, name) in events {
        // The kernel pads names with NULs to a multiple of 16 bytes.
        let length = if name.is_empty() {
            0
        } else {
            (name.len() + 1).div_ceil(16) * 16
        };
        bytes.extend_from_slice(&wd.to_ne_bytes());
        bytes.extend_from_slice(&mask.to_ne_bytes());
        bytes.extend_from_slice(&0_u32.to_ne_bytes());
        bytes.extend_from_slice(&(length as u32).to_ne_bytes());
        let mut padded = name.as_bytes().to_vec();
        padded.resize(length, 0);
        bytes.extend(padded);
    }
    bytes
}

fn event(event_type: &'static str, filename: &str) -> Option<Change> {
    Some(Change {
        event_type,
        filename: filename.into(),
    })
}

#[test]
fn a_read_splits_into_its_events() {
    let bytes = raw_bytes(&[
        (1, IN_CREATE, "notes.txt"),
        (1, IN_MODIFY, ""),
        (2, IN_IGNORED, ""),
    ]);
    assert_eq!(
        parse(&bytes),
        vec![
            Raw {
                wd: 1,
                mask: IN_CREATE,
                name: Some("notes.txt".into())
            },
            Raw {
                wd: 1,
                mask: IN_MODIFY,
                name: None
            },
            Raw {
                wd: 2,
                mask: IN_IGNORED,
                name: None
            },
        ]
    );
}

#[test]
fn masks_fold_as_libuv_folds_them() {
    assert_eq!(event_type(IN_MODIFY), Some("change"));
    assert_eq!(event_type(IN_ATTRIB), Some("change"));
    for mask in [
        IN_CREATE,
        IN_DELETE,
        IN_MOVED_FROM,
        IN_MOVED_TO,
        IN_DELETE_SELF,
        IN_MOVE_SELF,
        IN_CREATE | IN_ISDIR,
        IN_MODIFY | IN_MOVED_TO,
        // A subdirectory's chmod or utimes: libuv reads IN_ISDIR as one more flag.
        IN_ATTRIB | IN_ISDIR,
        IN_MODIFY | IN_ISDIR,
    ] {
        assert_eq!(event_type(mask), Some("rename"), "mask {mask:#x}");
    }
    assert_eq!(event_type(IN_IGNORED), None);
    assert_eq!(event_type(IN_ISDIR), None);
}

#[test]
fn a_directory_watch_names_its_entries() {
    let mut watches = Watches {
        base: "inbox".into(),
        recursive: false,
        directories: [(1, String::new())].into(),
        ..Default::default()
    };
    let raw = |mask, name: Option<&str>| Raw {
        wd: 1,
        mask,
        name: name.map(Into::into),
    };
    assert_eq!(
        watches.translate(&raw(IN_CREATE, Some("a.txt"))),
        (event("rename", "a.txt"), None)
    );
    assert_eq!(
        watches.translate(&raw(IN_MODIFY, Some("a.txt"))),
        (event("change", "a.txt"), None)
    );
    // Not recursive: a new directory is reported, not watched.
    assert_eq!(
        watches.translate(&raw(IN_CREATE | IN_ISDIR, Some("sub"))),
        (event("rename", "sub"), None)
    );
    // The directory itself went away: its own name, then the watch ends.
    assert_eq!(
        watches.translate(&raw(IN_DELETE_SELF, None)),
        (event("rename", "inbox"), None)
    );
    assert_eq!(watches.translate(&raw(IN_IGNORED, None)), (None, None));
    assert!(watches.directories.is_empty());
    assert_eq!(
        watches.translate(&raw(IN_MODIFY, Some("late"))),
        (None, None)
    );
}

#[test]
fn a_file_watch_reports_the_files_own_name() {
    let mut watches = Watches {
        base: "config.json".into(),
        recursive: false,
        directories: [(3, String::new())].into(),
        ..Default::default()
    };
    let raw = |mask| Raw {
        wd: 3,
        mask,
        name: None,
    };
    assert_eq!(
        watches.translate(&raw(IN_MODIFY)),
        (event("change", "config.json"), None)
    );
    assert_eq!(
        watches.translate(&raw(IN_MOVE_SELF)),
        (event("rename", "config.json"), None)
    );
    // IN_Q_OVERFLOW comes on no watch (wd -1): libuv, and so Node, report nothing for it.
    let overflow = Raw {
        wd: -1,
        mask: 0x4000,
        name: None,
    };
    assert_eq!(watches.translate(&overflow), (None, None));
}

#[test]
fn a_recursive_watch_names_paths_relative_to_the_root_and_follows_new_directories() {
    let mut watches = Watches {
        base: "project".into(),
        recursive: true,
        directories: [(1, String::new()), (2, "src".into()), (3, "src/ui".into())].into(),
        ..Default::default()
    };
    let raw = |wd, mask, name: Option<&str>| Raw {
        wd,
        mask,
        name: name.map(Into::into),
    };
    assert_eq!(
        watches.translate(&raw(3, IN_MODIFY, Some("app.tsx"))),
        (event("change", "src/ui/app.tsx"), None)
    );
    assert_eq!(
        watches.translate(&raw(2, IN_CREATE | IN_ISDIR, Some("lib"))),
        (
            event("rename", "src/lib"),
            Some(Tree::Added("src/lib".into()))
        )
    );
    assert_eq!(
        watches.translate(&raw(1, IN_MOVED_TO | IN_ISDIR, Some("docs"))),
        (event("rename", "docs"), Some(Tree::Added("docs".into())))
    );
    // A subdirectory's own deletion is its parent's event, not a second one.
    assert_eq!(
        watches.translate(&raw(3, IN_DELETE_SELF, None)),
        (None, None)
    );
    assert_eq!(
        watches.translate(&raw(1, IN_MOVED_FROM | IN_ISDIR, Some("src"))),
        (event("rename", "src"), Some(Tree::Removed("src".into())))
    );
    // A file moved out is no directory to forget.
    assert_eq!(
        watches.translate(&raw(1, IN_MOVED_FROM, Some("notes.txt"))),
        (event("rename", "notes.txt"), None)
    );
}

#[test]
fn a_directory_moved_away_is_forgotten_with_everything_under_it() {
    let mut watches = Watches {
        base: "project".into(),
        recursive: true,
        directories: [
            (1, String::new()),
            (2, "src".into()),
            (3, "src/ui".into()),
            (4, "srcs".into()),
        ]
        .into(),
        ..Default::default()
    };
    watches.found("src/ui/new.txt".into());
    watches.found("srcs/kept.txt".into());
    let mut gone = watches.forget("src");
    gone.sort();
    assert_eq!(gone, [2, 3]);
    let mut left: Vec<_> = watches.directories.values().cloned().collect();
    left.sort();
    assert_eq!(left, ["", "srcs"]);
    assert_eq!(watches.listed, ["srcs/kept.txt".to_string()].into());
}

#[test]
fn what_a_new_directorys_listing_reported_is_a_change_when_its_create_event_follows() {
    let mut watches = Watches {
        base: "project".into(),
        recursive: true,
        directories: [(1, String::new()), (2, "nest".into())].into(),
        ..Default::default()
    };
    let raw = |mask, name: &str| Raw {
        wd: 2,
        mask,
        name: Some(name.into()),
    };
    // The new directory's listing, made while entries landed in it after its watch.
    assert_eq!(
        Some(watches.found("nest/a.txt".into())),
        event("rename", "nest/a.txt")
    );
    assert_eq!(
        Some(watches.found("nest/deep".into())),
        event("rename", "nest/deep")
    );
    // Their create events, queued before the listing: no second "rename", nothing listed twice.
    assert_eq!(
        watches.translate(&raw(IN_CREATE, "a.txt")),
        (event("change", "nest/a.txt"), None)
    );
    assert_eq!(
        watches.translate(&raw(IN_CREATE | IN_ISDIR, "deep")),
        (event("change", "nest/deep"), None)
    );
    // From then on each event is what it says.
    assert_eq!(
        watches.translate(&raw(IN_DELETE, "a.txt")),
        (event("rename", "nest/a.txt"), None)
    );
    assert_eq!(
        watches.translate(&raw(IN_CREATE, "a.txt")),
        (event("rename", "nest/a.txt"), None)
    );
    // A listed entry another event named first (it was there before the watch) is done with.
    watches.found("nest/b.txt".into());
    assert_eq!(
        watches.translate(&raw(IN_DELETE, "b.txt")),
        (event("rename", "nest/b.txt"), None)
    );
    assert_eq!(
        watches.translate(&raw(IN_MOVED_TO | IN_ISDIR, "b.txt")),
        (
            event("rename", "nest/b.txt"),
            Some(Tree::Added("nest/b.txt".into()))
        )
    );
    assert!(watches.listed.is_empty());
}

#[test]
fn entries_are_listed_relative_and_slash_separated() {
    let root = std::env::temp_dir().join(format!("tarve-fs-watch-tree-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(root.join("a/b")).unwrap();
    std::fs::create_dir_all(root.join("c")).unwrap();
    std::fs::write(root.join("a/file.txt"), "x").unwrap();
    let sorted = |mut found: Vec<(String, bool)>| {
        found.sort();
        found
    };
    assert_eq!(
        sorted(entries(&root, "")),
        [("a".to_string(), true), ("c".to_string(), true)]
    );
    assert_eq!(
        sorted(entries(&root, "a")),
        [("a/b".to_string(), true), ("a/file.txt".to_string(), false)]
    );
    std::fs::remove_dir_all(&root).unwrap();
}

/// The real inotify, where it exists: what Node reports for the same steps.
#[cfg(target_os = "linux")]
#[test]
fn inotify_reports_creates_writes_and_new_subdirectories() {
    use std::sync::mpsc;
    use std::time::Duration;
    let root = std::env::temp_dir().join(format!("tarve-fs-watch-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(&root).unwrap();
    let (sender, changes) = mpsc::channel();
    let watcher = watch(&root, true, move |change| {
        let _ = sender.send(change);
    })
    .unwrap();
    let next = || changes.recv_timeout(Duration::from_secs(5)).unwrap();
    std::fs::create_dir(root.join("sub")).unwrap();
    // Reported once the new directory is watched.
    assert_eq!(Some(next()), event("rename", "sub"));
    std::fs::write(root.join("sub/a.txt"), "x").unwrap();
    assert_eq!(Some(next()), event("rename", "sub/a.txt"));
    assert_eq!(Some(next()), event("change", "sub/a.txt"));
    std::fs::set_permissions(
        root.join("sub"),
        std::os::unix::fs::PermissionsExt::from_mode(0o700),
    )
    .unwrap();
    assert_eq!(Some(next()), event("rename", "sub"));

    // A tree made at once: what lands in a directory before its watch does is still reported.
    std::fs::create_dir_all(root.join("nest/deep")).unwrap();
    std::fs::write(root.join("nest/deep/b.txt"), "x").unwrap();
    let wanted = ["nest", "nest/deep", "nest/deep/b.txt"];
    let mut seen = std::collections::HashSet::new();
    while !wanted.iter().all(|name| seen.contains(*name)) {
        seen.insert(next().filename);
    }

    // A directory moved out of the tree is no longer watched under its old name.
    let outside = root.with_extension("outside");
    let _ = std::fs::remove_dir_all(&outside);
    std::fs::rename(root.join("sub"), &outside).unwrap();
    // Reported once the watcher let go of it.
    while next().filename != "sub" {}
    std::fs::write(outside.join("moved.txt"), "x").unwrap();
    std::fs::write(root.join("marker.txt"), "x").unwrap();
    loop {
        let change = next();
        assert_ne!(change.filename, "sub/moved.txt");
        if change.filename == "marker.txt" {
            break;
        }
    }

    watcher.close();
    std::fs::write(root.join("after.txt"), "x").unwrap();
    // The watcher's thread ends without reporting after the close: its sender goes.
    loop {
        match changes.recv_timeout(Duration::from_secs(5)) {
            Ok(change) => assert_ne!(change.filename, "after.txt"),
            Err(error) => {
                assert_eq!(error, mpsc::RecvTimeoutError::Disconnected);
                break;
            }
        }
    }
    assert!(
        watch(&root.join("missing"), false, |_| {}).is_err(),
        "a missing path throws, as fs.watch does"
    );
    std::fs::remove_dir_all(&root).unwrap();
    std::fs::remove_dir_all(&outside).unwrap();
}
