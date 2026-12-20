use super::locale::*;
use super::*;
use crate::bridge::Events;
use serde_json::json;
use std::time::Duration;

fn sink() -> (Arc<Events>, EventSink) {
    let events = Events::for_tests();
    (events.clone(), EventSink::for_tests(events))
}

fn wake() -> Wake {
    Arc::new(|| {})
}

#[test]
fn windows_power_status_reads_as_the_dom_battery_api() {
    // On battery, 80 %, an hour left.
    assert_eq!(
        battery_from_windows(0, 1, 80, 3600),
        Battery {
            present: true,
            level: Some(0.8),
            charging: false,
            charging_time: None,
            discharging_time: Some(3600.0),
        }
    );
    // Charging at half: no estimate of the time to full.
    let charging = battery_from_windows(1, 8, 50, u32::MAX);
    assert!(charging.charging && charging.charging_time.is_none());
    assert_eq!(charging.discharging_time, None);
    // Full on AC.
    assert_eq!(
        battery_from_windows(1, 1, 100, u32::MAX).charging_time,
        Some(0.0)
    );
    // A desktop: no battery, on mains.
    assert_eq!(
        battery_from_windows(1, 128, 255, u32::MAX),
        Battery {
            present: false,
            level: None,
            charging: true,
            charging_time: None,
            discharging_time: None,
        }
    );
    // Windows does not know: no battery is claimed.
    assert!(!battery_from_windows(255, 255, 255, u32::MAX).present);
}

#[test]
fn upower_display_device_reads_as_the_dom_battery_api() {
    assert_eq!(
        battery_from_upower(2, true, 42.0, 2, 5400, 0),
        Battery {
            present: true,
            level: Some(0.42),
            charging: false,
            charging_time: None,
            discharging_time: Some(5400.0),
        }
    );
    assert_eq!(
        battery_from_upower(2, true, 60.0, 1, 0, 1200).charging_time,
        Some(1200.0)
    );
    let full = battery_from_upower(2, true, 100.0, 4, 0, 0);
    assert!(full.charging);
    assert_eq!(full.charging_time, Some(0.0));
    // Pending discharge drains the battery too.
    assert!(!battery_from_upower(2, true, 90.0, 6, 0, 0).charging);
    // No battery (the display device of a desktop is of an unknown type).
    let desktop = battery_from_upower(0, false, 0.0, 0, 0, 0);
    assert!(!desktop.present && desktop.charging && desktop.level.is_none());
}

#[test]
fn network_readings_tell_online_and_metered() {
    assert_eq!(
        network_from_nm(70, 1),
        Network {
            online: true,
            metered: Some(true)
        }
    );
    assert_eq!(network_from_nm(70, 4).metered, Some(false));
    // Connected to a site only (a captive portal, no internet).
    assert_eq!(
        network_from_nm(60, 0),
        Network {
            online: false,
            metered: None
        }
    );
    assert_eq!(network_from_windows(Some(3), Some(1)).metered, Some(false));
    assert_eq!(network_from_windows(Some(3), Some(3)).metered, Some(true));
    assert_eq!(
        network_from_windows(Some(2), Some(2)),
        Network {
            online: false,
            metered: None
        }
    );
    assert!(!network_from_windows(None, None).online);
}

#[test]
fn every_event_has_one_shape_and_says_when_it_is_unsupported() {
    assert_eq!(
        power_event(Ok(Some(true)), Some("suspend")),
        json!({"type":"power","supported":true,"onBattery":true,"event":"suspend"})
    );
    assert_eq!(
        power_event(Ok(None), None),
        json!({"type":"power","supported":true,"onBattery":null})
    );
    assert_eq!(
        battery_event(Err("none here".into())),
        json!({"type":"battery","supported":false,"error":"none here"})
    );
    assert_eq!(
        network_event(Ok(Network {
            online: true,
            metered: None
        })),
        json!({"type":"network","supported":true,"online":true,"metered":null})
    );
    assert_eq!(
        memory_event(Err("no".into())),
        json!({"type":"memoryPressure","supported":false,"low":false,"error":"no"})
    );
    assert_eq!(
        locale_event(Err("no".into())),
        json!({"type":"locale","supported":false,"error":"no"})
    );
}

#[test]
fn a_state_is_pushed_only_when_it_changed_and_events_always() {
    let (events, sink) = sink();
    let reporter = Reporter::new(sink);
    reporter.update(|| memory_event(Ok(false)));
    reporter.update(|| memory_event(Ok(false)));
    reporter.update(|| memory_event(Ok(true)));
    reporter.push(power_event(Ok(None), Some("resume")));
    reporter.push(power_event(Ok(None), Some("resume")));
    let pushed = events.take_json(Duration::ZERO);
    assert_eq!(
        pushed
            .iter()
            .map(|event| event["type"].as_str())
            .collect::<Vec<_>>(),
        [
            Some("memoryPressure"),
            Some("memoryPressure"),
            Some("power"),
            Some("power")
        ]
    );
    assert_eq!(pushed[1]["low"], true);
}

#[test]
fn an_unknown_topic_is_an_error_and_starts_nothing() {
    let (events, sink) = sink();
    let mut state = SystemState::new();
    state.watch(&["weather".into()], &sink, &wake(), None);
    let pushed = events.take_json(Duration::ZERO);
    assert_eq!(pushed.len(), 1);
    assert_eq!(pushed[0]["message"], "systemWatch: unknown topic weather");
    assert!(state.watches.is_empty());
}

#[test]
fn the_locale_is_reported_when_followed_and_again_only_when_it_changed() {
    let (events, sink) = sink();
    let mut state = SystemState::new();
    state.watch(&["locale".into()], &sink, &wake(), None);
    let first = events.take_json(Duration::ZERO);
    assert_eq!(first.len(), 1);
    assert_eq!(first[0]["type"], "locale");
    #[cfg(any(target_os = "windows", target_os = "linux"))]
    {
        assert_eq!(first[0]["supported"], true, "{}", first[0]);
        assert!(
            first[0]["languages"]
                .as_array()
                .is_some_and(|list| !list.is_empty())
        );
        let day = first[0]["firstDayOfWeek"].as_u64().unwrap_or(0);
        assert!((1..=7).contains(&day));
    }
    // Idling reads nothing; a change the system tells of reads again, and the same locale is
    // not reported twice.
    state.sync();
    locale_changed();
    state.sync();
    assert!(events.take_json(Duration::ZERO).is_empty());
    // Stopped: a change is not followed.
    state.watch(&[], &sink, &wake(), None);
    assert!(state.locale.is_none());
}

#[test]
fn a_one_time_read_answers_with_its_request_id() {
    let (events, sink) = sink();
    let state = SystemState::new();
    state.state(
        requests::SystemState {
            request_id: "r1".into(),
            topic: "locale".into(),
        },
        &sink,
    );
    let answer = events.take_json(Duration::from_secs(10));
    assert_eq!(answer.len(), 1);
    assert_eq!(answer[0]["type"], "locale");
    assert_eq!(answer[0]["requestId"], "r1");
}

#[test]
fn start_at_login_entries_quote_their_command() {
    let command: Vec<String> = [
        "C:\\Program Files\\Acme\\acme.exe",
        "--hidden",
        "say \"hi\"",
        "C:\\dir\\",
    ]
    .map(String::from)
    .to_vec();
    assert_eq!(
        windows_command_line(&command),
        r#""C:\Program Files\Acme\acme.exe" "--hidden" "say \"hi\"" "C:\dir\\""#
    );
    let linux: Vec<String> = ["/opt/acme app/acme", "50%", "$HOME", "a\\b"]
        .map(String::from)
        .to_vec();
    assert_eq!(
        desktop_exec(&linux),
        r#""/opt/acme app/acme" "50%%" "\\$HOME" "a\\\\b""#
    );
    assert_eq!(file_slug("Acme Notes/1"), "Acme-Notes-1");
    assert_eq!(file_slug("dev.acme.Notes"), "dev.acme.Notes");
    assert_eq!(file_slug("??"), "app");
}

#[test]
fn an_autostart_entry_keeps_the_installed_name_and_icon_with_its_own_exec() {
    let installed = "[Desktop Entry]\nType=Application\nName=Acme Notes\nName[pt]=Notas\nExec=/usr/bin/acme %U\nIcon=acme\nMimeType=x-scheme-handler/acme;\nActions=New;\n\n[Desktop Action New]\nName=New\nExec=/usr/bin/acme --new\n";
    let command = vec!["/usr/bin/acme".to_string(), "--hidden".to_string()];
    let entry = autostart_entry(Some(installed), "ignored", &command);
    assert_eq!(
        entry,
        "[Desktop Entry]\nType=Application\nName=Acme Notes\nName[pt]=Notas\nIcon=acme\nExec=\"/usr/bin/acme\" \"--hidden\"\nTerminal=false\nX-GNOME-Autostart-enabled=true\n"
    );
    assert!(autostart_enabled(&entry));
    let bare = autostart_entry(None, "Acme", &command);
    assert!(bare.contains("\nName=Acme\n"));
    assert!(!autostart_enabled(&format!("{bare}Hidden=true\n")));
    assert!(!autostart_enabled(
        "[Desktop Entry]\nX-GNOME-Autostart-enabled=false\n"
    ));
    // Another group's keys are not the entry's.
    assert!(autostart_enabled(
        "[Desktop Entry]\nName=A\n[Desktop Action Off]\nHidden=true\n"
    ));
}

/// A directory of its own under the temp directory, removed when dropped.
struct TempDir(std::path::PathBuf);

impl TempDir {
    fn new(name: &str) -> TempDir {
        let path = std::env::temp_dir().join(format!("tarve-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&path);
        std::fs::create_dir_all(&path).expect("temp dir");
        TempDir(path)
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

#[test]
fn xdg_start_at_login_writes_reads_and_removes_the_autostart_entry() {
    let root = TempDir::new("autostart");
    let autostart = root.0.join("config/autostart");
    let applications = root.0.join("share/applications");
    std::fs::create_dir_all(&applications).unwrap();
    std::fs::write(
        applications.join("dev.acme.Notes.desktop"),
        "[Desktop Entry]\nName=Acme Notes\nIcon=dev.acme.Notes\nExec=/usr/bin/acme %U\n",
    )
    .unwrap();
    let request = |enabled| requests::StartAtLogin {
        request_id: "r".into(),
        id: "dev.acme.Notes".into(),
        name: "Acme".into(),
        command: vec!["/opt/acme/acme".into(), "--hidden".into()],
        enabled,
    };
    let dirs = XdgDirs {
        autostart: autostart.clone(),
        system_autostart: vec![root.0.join("etc/xdg/autostart")],
        applications: vec![root.0.join("missing"), applications],
    };
    assert_eq!(xdg_start_at_login(&dirs, &request(None)), Ok(false));
    assert_eq!(xdg_start_at_login(&dirs, &request(Some(true))), Ok(true));
    let written = std::fs::read_to_string(autostart.join("dev.acme.Notes.desktop")).unwrap();
    assert!(
        written.contains("Name=Acme Notes\nIcon=dev.acme.Notes\n"),
        "{written}"
    );
    assert!(
        written.contains("Exec=\"/opt/acme/acme\" \"--hidden\"\n"),
        "{written}"
    );
    // The user turned it off in their session's startup applications, and gave it keys of
    // their own since.
    std::fs::write(
        autostart.join("dev.acme.Notes.desktop"),
        format!("# mine\n{written}Hidden=true\nX-KDE-autostart-phase=2\n\n[Desktop Action Quit]\nExec=/opt/acme/acme --quit\n"),
    )
    .unwrap();
    assert_eq!(xdg_start_at_login(&dirs, &request(None)), Ok(false));
    let moved = requests::StartAtLogin {
        command: vec!["/usr/bin/acme".into()],
        ..request(Some(true))
    };
    assert_eq!(xdg_start_at_login(&dirs, &moved), Ok(true));
    // Turned on again it keeps them, with its own Exec.
    assert_eq!(
        std::fs::read_to_string(autostart.join("dev.acme.Notes.desktop")).unwrap(),
        "# mine\n[Desktop Entry]\nType=Application\nName=Acme Notes\nIcon=dev.acme.Notes\nExec=\"/usr/bin/acme\"\nTerminal=false\nX-GNOME-Autostart-enabled=true\nHidden=false\nX-KDE-autostart-phase=2\n\n[Desktop Action Quit]\nExec=/opt/acme/acme --quit\n"
    );
    assert_eq!(
        std::fs::read_dir(&autostart).unwrap().count(),
        1,
        "nothing beside the entry"
    );
    assert_eq!(xdg_start_at_login(&dirs, &request(Some(false))), Ok(false));
    assert!(!autostart.join("dev.acme.Notes.desktop").exists());
    assert_eq!(xdg_start_at_login(&dirs, &request(Some(false))), Ok(false));
    let no_command = requests::StartAtLogin {
        command: vec![],
        ..request(Some(true))
    };
    assert_eq!(
        xdg_start_at_login(&dirs, &no_command).map_err(|failure| failure.error),
        Err("startAtLogin needs a command".into())
    );
}

#[test]
fn a_system_wide_autostart_entry_starts_the_app_until_the_user_hides_it() {
    let root = TempDir::new("autostart-system");
    let system = root.0.join("etc/xdg/autostart");
    std::fs::create_dir_all(&system).unwrap();
    let installed =
        "[Desktop Entry]\nType=Application\nName=Acme Notes\nExec=/usr/bin/acme --hidden\n";
    std::fs::write(system.join("dev.acme.Notes.desktop"), installed).unwrap();
    let dirs = XdgDirs {
        autostart: root.0.join("config/autostart"),
        system_autostart: vec![root.0.join("missing"), system.clone()],
        applications: vec![],
    };
    let request = |enabled| requests::StartAtLogin {
        request_id: "r".into(),
        id: "dev.acme.Notes".into(),
        name: "Acme".into(),
        command: vec!["/usr/bin/acme".into()],
        enabled,
    };
    // The session starts it from the system's entry.
    assert_eq!(xdg_start_at_login(&dirs, &request(None)), Ok(true));
    // Off: the user's entry of that name hides it; the system's stays as it was.
    assert_eq!(xdg_start_at_login(&dirs, &request(Some(false))), Ok(false));
    let user = dirs.autostart.join("dev.acme.Notes.desktop");
    assert_eq!(
        std::fs::read_to_string(&user).unwrap(),
        format!("{installed}Hidden=true\n")
    );
    assert_eq!(
        std::fs::read_to_string(system.join("dev.acme.Notes.desktop")).unwrap(),
        installed
    );
    assert_eq!(xdg_start_at_login(&dirs, &request(None)), Ok(false));
    // On again.
    assert_eq!(xdg_start_at_login(&dirs, &request(Some(true))), Ok(true));
    assert!(autostart_enabled(&std::fs::read_to_string(&user).unwrap()));
}

#[cfg(target_os = "linux")]
fn autostart_request(command: &str, enabled: Option<bool>) -> requests::StartAtLogin {
    requests::StartAtLogin {
        request_id: "r".into(),
        id: "dev.acme.Notes".into(),
        name: "Acme".into(),
        command: vec![command.into()],
        enabled,
    }
}

#[cfg(target_os = "linux")]
#[test]
fn autostart_requests_at_once_each_write_the_entry_whole() {
    let root = TempDir::new("autostart-at-once");
    let dirs = Arc::new(XdgDirs {
        autostart: root.0.join("autostart"),
        system_autostart: vec![],
        applications: vec![],
    });
    // Long enough that each write is still under way when the other request starts its own.
    let document = "x".repeat(1 << 20);
    let start = Arc::new(std::sync::Barrier::new(2));
    let writers: Vec<_> = ["/opt/a/acme", "/opt/b/acme"]
        .into_iter()
        .map(|command| {
            let (dirs, start) = (dirs.clone(), start.clone());
            let document = document.clone();
            std::thread::spawn(move || {
                let mut request = autostart_request(command, Some(true));
                request.command.push(document);
                start.wait();
                (0..50)
                    .map(|_| xdg_start_at_login(&dirs, &request))
                    .find(|answer| *answer != Ok(true))
            })
        })
        .collect();
    for writer in writers {
        assert_eq!(writer.join().unwrap(), None, "a request failed");
    }
    let entry = std::fs::read_to_string(dirs.autostart.join("dev.acme.Notes.desktop")).unwrap();
    let execs: Vec<&str> = entry
        .lines()
        .filter(|line| line.starts_with("Exec="))
        .collect();
    let written = |command: &str| format!("Exec=\"{command}\" \"{document}\"");
    assert!(
        execs == [written("/opt/a/acme")] || execs == [written("/opt/b/acme")],
        "the entry has {} Exec lines, or one neither request wrote",
        execs.len()
    );
    assert_eq!(
        std::fs::read_dir(&dirs.autostart).unwrap().count(),
        1,
        "nothing beside the entry"
    );
}

/// Run by `every_process_writes_a_file_through_a_temporary_of_its_own` in a process of its own:
/// prints this process's temporary for the path in TARVE_TEMPORARY_FOR.
#[test]
#[expect(
    clippy::print_stdout,
    reason = "the test that runs it reads its output"
)]
fn prints_the_temporary_of_this_process() {
    if let Ok(path) = std::env::var("TARVE_TEMPORARY_FOR") {
        let temporary = temporary_beside(std::path::Path::new(&path));
        println!("TEMPORARY {}", temporary.display());
    }
}

#[test]
fn every_process_writes_a_file_through_a_temporary_of_its_own() {
    // Android's app and its background job's process write the same bytecode cache and assets.
    let path = std::env::temp_dir().join("tarve-app-0123.qbc");
    let other = std::process::Command::new(std::env::current_exe().unwrap())
        .args([
            "--exact",
            "system_state::tests::prints_the_temporary_of_this_process",
            "--nocapture",
        ])
        .env("TARVE_TEMPORARY_FOR", &path)
        .output()
        .unwrap();
    let printed = String::from_utf8_lossy(&other.stdout);
    let theirs = printed
        .lines()
        .find_map(|line| line.strip_prefix("TEMPORARY "))
        .expect("the other process prints its temporary");
    let (first, second) = (temporary_beside(&path), temporary_beside(&path));
    for ours in [&first, &second] {
        assert_ne!(ours.to_string_lossy(), theirs);
        assert_ne!(ours, &path);
        assert_eq!(
            ours.parent(),
            path.parent(),
            "beside the file: renamed on one file system"
        );
    }
    assert_ne!(first, second);
}

#[test]
fn temporaries_left_by_ended_processes_are_removed_and_a_running_writers_stay() {
    let root = TempDir::new("left-temporaries");
    let running = |pid: u32| pid == 4242;
    let names = [
        // An ended process's write of the bytecode cache, twice.
        ".tarve-app-0123.qbc.977.0.tmp",
        ".tarve-app-4567.qbc.978.12.tmp",
        // A running process's, the cache itself, another file's temporary, names that are not temporaries.
        ".tarve-app-0123.qbc.4242.3.tmp",
        "tarve-app-0123.qbc",
        ".notes.json.977.0.tmp",
        ".tarve-app-0123.qbc.x.0.tmp",
        ".tarve-app-0123.qbc.977.tmp",
        "tarve-app-0123.qbc.977.0.tmp",
    ];
    for name in names {
        std::fs::write(root.0.join(name), b"x").unwrap();
    }
    remove_left_temporaries(&root.0, "tarve-app-", running);
    let mut left: Vec<String> = std::fs::read_dir(&root.0)
        .unwrap()
        .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    left.sort();
    let mut kept: Vec<String> = names[2..].iter().map(|name| (*name).to_owned()).collect();
    kept.sort();
    assert_eq!(left, kept);
}

#[cfg(target_os = "linux")]
#[test]
fn a_process_runs_while_proc_has_it() {
    assert!(process_runs(std::process::id()));
    let mut ended = std::process::Command::new("true").spawn().unwrap();
    let pid = ended.id();
    ended.wait().unwrap();
    assert!(!process_runs(pid));
}

#[cfg(target_os = "linux")]
#[test]
fn an_autostart_entry_that_is_a_link_stays_one() {
    let root = TempDir::new("autostart-link");
    let dotfiles = root.0.join("dotfiles");
    let autostart = root.0.join("autostart");
    std::fs::create_dir_all(&dotfiles).unwrap();
    std::fs::create_dir_all(&autostart).unwrap();
    let mine = dotfiles.join("acme.desktop");
    std::fs::write(
        &mine,
        "[Desktop Entry]\nType=Application\nName=Acme Notes\nExec=/usr/bin/acme\nHidden=true\n",
    )
    .unwrap();
    let link = autostart.join("dev.acme.Notes.desktop");
    std::os::unix::fs::symlink(&mine, &link).unwrap();
    let dirs = XdgDirs {
        autostart,
        system_autostart: vec![],
        applications: vec![],
    };
    assert_eq!(
        xdg_start_at_login(&dirs, &autostart_request("/opt/acme/acme", Some(true))),
        Ok(true)
    );
    assert!(link.is_symlink());
    assert_eq!(
        std::fs::read_to_string(&mine).unwrap(),
        "[Desktop Entry]\nType=Application\nName=Acme Notes\nExec=\"/opt/acme/acme\"\nHidden=false\nX-GNOME-Autostart-enabled=true\n"
    );
    assert_eq!(
        std::fs::read_dir(&dotfiles).unwrap().count(),
        1,
        "nothing beside the entry"
    );
}

#[cfg(target_os = "linux")]
#[test]
fn xdg_directories_ignore_relative_paths() {
    let env = |vars: &'static [(&'static str, &'static str)]| {
        move |name: &str| {
            vars.iter()
                .find(|(key, _)| *key == name)
                .map(|(_, value)| value.to_string())
        }
    };
    let dirs = xdg_dirs(&env(&[
        ("HOME", "/home/ana"),
        ("XDG_CONFIG_HOME", "config"),
        ("XDG_DATA_HOME", "./share"),
        ("XDG_DATA_DIRS", "relative/share:/opt/share:"),
        ("XDG_CONFIG_DIRS", "etc:/opt/etc"),
    ]))
    .unwrap();
    let path = std::path::PathBuf::from;
    assert_eq!(dirs.autostart, path("/home/ana/.config/autostart"));
    assert_eq!(dirs.system_autostart, [path("/opt/etc/autostart")]);
    assert_eq!(
        dirs.applications,
        [
            path("/home/ana/.local/share/applications"),
            path("/opt/share/applications")
        ]
    );
    // Unset, the lists are the specification's defaults.
    let defaults = xdg_dirs(&env(&[("HOME", "/home/ana")])).unwrap();
    assert_eq!(defaults.system_autostart, [path("/etc/xdg/autostart")]);
    assert_eq!(
        defaults.applications,
        [
            path("/home/ana/.local/share/applications"),
            path("/usr/local/share/applications"),
            path("/usr/share/applications")
        ]
    );
    assert!(xdg_dirs(&env(&[("XDG_CONFIG_HOME", "config")])).is_err());
}

#[test]
fn memory_readings_and_their_thresholds() {
    let text =
        "MemTotal:       16000000 kB\nMemFree:          100000 kB\nMemAvailable:     700000 kB\n";
    assert_eq!(meminfo(text), Some((16_000_000, 700_000)));
    assert_eq!(meminfo("MemTotal: 1 kB\n"), None);
    // Low under 5 %, recovered only over 10 %.
    assert!(memory_low(false, 16_000_000, 700_000));
    assert!(!memory_low(false, 16_000_000, 900_000));
    assert!(memory_low(true, 16_000_000, 1_500_000));
    assert!(!memory_low(true, 16_000_000, 1_700_000));
    let psi = "some avg10=12.50 avg60=3.00 avg300=1.00 total=123\nfull avg10=0.00 avg60=0.00 avg300=0.00 total=0\n";
    assert_eq!(psi_some_avg10(psi), Some(12.5));
    assert_eq!(psi_some_avg10("full avg10=1.00\n"), None);
}

#[test]
fn windows_pictures_turn_into_cldr_patterns() {
    assert_eq!(
        windows_to_cldr("dddd, d' de 'MMMM' de 'yyyy"),
        "EEEE, d 'de' MMMM 'de' y"
    );
    assert_eq!(windows_to_cldr("dd/MM/yyyy"), "dd/MM/y");
    assert_eq!(windows_to_cldr("M/d/yy"), "M/d/yy");
    assert_eq!(windows_to_cldr("ddd MMM d"), "EEE MMM d");
    assert_eq!(windows_to_cldr("h:mm:ss tt"), "h:mm:ss a");
    assert_eq!(windows_to_cldr("HH'h'mm"), "HH'h'mm");
    assert_eq!(windows_to_cldr("H.mm 'Uhr'"), "H.mm 'Uhr'");
    assert_eq!(windows_to_cldr("yyyy'年'M'月'd'日'"), "y年M月d日");
    assert_eq!(windows_to_cldr("'It''s' h"), "'It''s' h");
}

#[test]
fn strftime_formats_turn_into_cldr_patterns() {
    assert_eq!(strftime_to_cldr("%m/%d/%y"), "MM/dd/yy");
    assert_eq!(strftime_to_cldr("%d.%m.%Y"), "dd.MM.y");
    assert_eq!(strftime_to_cldr("%r"), "hh:mm:ss a");
    assert_eq!(strftime_to_cldr("%H:%M:%S"), "HH:mm:ss");
    assert_eq!(strftime_to_cldr("%-d de %B de %Y"), "d 'de' MMMM 'de' y");
    assert_eq!(strftime_to_cldr("%Ey年%m月%d日"), "yy年MM月dd日");
    assert_eq!(strftime_to_cldr("%I:%M %p"), "hh:mm a");
    assert_eq!(strftime_to_cldr("%T %%"), "HH:mm:ss %");
}

#[test]
fn patterns_tell_their_clock_and_drop_their_seconds() {
    assert_eq!(uses_12_hour("hh:mm:ss a"), Some(true));
    assert_eq!(uses_12_hour("HH:mm"), Some(false));
    assert_eq!(uses_12_hour("'h' HH"), Some(false));
    assert_eq!(uses_12_hour("dd/MM/y"), None);
    assert_eq!(without_seconds("hh:mm:ss a"), "hh:mm a");
    assert_eq!(without_seconds("HH:mm:ss"), "HH:mm");
    assert_eq!(without_seconds("HH:mm"), "HH:mm");
    // glibc's own T_FMT of each locale: the seconds go with their unit, the minutes keep theirs.
    let short = |t_fmt: &str| without_seconds(&strftime_to_cldr(t_fmt));
    assert_eq!(short("%H時%M分%S秒"), "HH時mm分"); // ja_JP
    assert_eq!(short("%H时%M分%S秒"), "HH时mm分"); // zh_CN
    assert_eq!(short("%H시 %M분 %S초"), "HH시 mm분"); // ko_KR
    assert_eq!(short("%r"), "hh:mm a"); // en_US
    assert_eq!(short("%T"), "HH:mm"); // de_DE, fr_FR
    assert_eq!(without_seconds("HH'h'mm'm'ss's'"), "HH'h'mm'm'");
}

#[test]
fn posix_locales_turn_into_bcp47_tags() {
    assert_eq!(posix_to_bcp47("pt_BR.UTF-8").as_deref(), Some("pt-BR"));
    assert_eq!(posix_to_bcp47("de_DE@euro").as_deref(), Some("de-DE"));
    assert_eq!(posix_to_bcp47("sr_RS@latin").as_deref(), Some("sr-Latn-RS"));
    assert_eq!(posix_to_bcp47("es_419").as_deref(), Some("es-419"));
    assert_eq!(posix_to_bcp47("fr").as_deref(), Some("fr"));
    assert_eq!(posix_to_bcp47("C.UTF-8"), None);
    assert_eq!(posix_to_bcp47("POSIX"), None);
    assert_eq!(posix_to_bcp47("english"), None);
    assert_eq!(region_of("sr-Latn-RS").as_deref(), Some("RS"));
    assert_eq!(region_of("pt-BR").as_deref(), Some("BR"));
    assert_eq!(region_of("fr"), None);
}

#[test]
fn linux_languages_and_formats_follow_the_session_environment() {
    let env = |vars: &'static [(&'static str, &'static str)]| {
        move |name: &str| {
            vars.iter()
                .find(|(key, _)| *key == name)
                .map(|(_, value)| value.to_string())
        }
    };
    let session = env(&[
        ("LANGUAGE", "pt_BR:pt:en"),
        ("LANG", "en_US.UTF-8"),
        ("LC_TIME", "pt_BR.UTF-8"),
    ]);
    assert_eq!(linux_languages(&session), ["pt-BR", "pt", "en", "en-US"]);
    assert_eq!(linux_format_locale(&session), "pt-BR");
    // Messages in C: gettext ignores LANGUAGE.
    let c = env(&[("LANGUAGE", "fr"), ("LANG", "C.UTF-8")]);
    assert_eq!(linux_languages(&c), ["en-US"]);
    assert_eq!(linux_format_locale(&c), "en-US");
    // LC_ALL wins over every other.
    let all = env(&[("LC_ALL", "de_DE.UTF-8"), ("LC_TIME", "pt_BR.UTF-8")]);
    assert_eq!(linux_languages(&all), ["de-DE"]);
    assert_eq!(linux_format_locale(&all), "de-DE");
}

#[test]
fn the_first_day_of_the_week_is_iso_numbered() {
    // glibc: en_US counts from Sunday's 1997-11-30; de_DE's first weekday is the 2nd.
    assert_eq!(glibc_first_day(19971130, 1), 7);
    assert_eq!(glibc_first_day(19971130, 2), 1);
    assert_eq!(glibc_first_day(19971201, 1), 1);
    assert_eq!(glibc_first_day(19971130, 7), 6);
    // Windows counts from Monday's 0.
    assert_eq!(windows_first_day("0"), 1);
    assert_eq!(windows_first_day("6"), 7);
}

#[test]
fn system_commands_parse() {
    use crate::protocol::Command;
    let watch =
        Command::from_json(br#"{"type":"systemWatch","topics":["power","screens"]}"#).unwrap();
    assert!(
        matches!(watch, Command::SystemWatch { ref topics } if topics == &["power", "screens"])
    );
    let login = Command::from_json(
        br#"{"type":"startAtLogin","requestId":"r","id":"a","name":"A","command":["x"],"enabled":true}"#,
    )
    .unwrap();
    assert!(matches!(
        login,
        Command::StartAtLogin(requests::StartAtLogin {
            enabled: Some(true),
            ..
        })
    ));
    let awake =
        Command::from_json(br#"{"type":"keepAwake","requestId":"r","display":true}"#).unwrap();
    assert!(matches!(
        awake,
        Command::KeepAwake(requests::KeepAwake {
            system: false,
            display: true,
            ..
        })
    ));
    let state =
        Command::from_json(br#"{"type":"systemState","requestId":"r","topic":"battery"}"#).unwrap();
    assert!(
        matches!(state, Command::SystemState(requests::SystemState { ref topic, .. }) if topic == "battery")
    );
}

/// The monitors' watch neither starts nor ends waiting on a display server still connecting,
/// and waits for a thread that follows (it may use the windows' own Wayland display). One test:
/// every window shares the one watch.
#[cfg(target_os = "linux")]
#[test]
fn the_monitors_watch_waits_on_the_display_server_neither_starting_nor_while_connecting() {
    use std::sync::mpsc;
    let no_failure: ScreensFailed = Arc::new(|_: String| {});
    let (connect, connecting) = mpsc::channel::<()>();
    let (fail, failed) = mpsc::channel();
    let fail = Mutex::new(fail);
    let (started, watching) = mpsc::channel();
    let (end, ended) = mpsc::channel::<()>();
    // A display server that answers only once let: the watch starts without waiting for it.
    let window = std::thread::spawn(move || {
        let watch = super::linux::follow_screens(
            move |_, _| {
                let _ = connecting.recv();
                Err("the display server went away".into())
            },
            Arc::new(move |error| {
                let _ = fail.lock().map(|fail| fail.send(error));
            }),
        );
        let _ = started.send(());
        let _ = ended.recv();
        drop(watch);
    });
    watching
        .recv_timeout(Duration::from_secs(5))
        .expect("the watch started while the display server had not answered");
    connect.send(()).unwrap();
    assert_eq!(
        failed.recv_timeout(Duration::from_secs(5)),
        Ok("the display server went away".to_string())
    );
    end.send(()).unwrap();
    window.join().unwrap();

    // The last window closes while the display server has not answered yet: it does not wait.
    let (connect, connecting) = mpsc::channel::<()>();
    let (closed, close_returned) = mpsc::channel();
    let failure = no_failure.clone();
    std::thread::spawn(move || {
        let watch = super::linux::follow_screens(
            move |_, _| {
                let _ = connecting.recv();
                Ok(())
            },
            failure,
        );
        drop(watch);
        let _ = closed.send(());
    });
    close_returned
        .recv_timeout(Duration::from_secs(5))
        .expect("closing waited on a display server still connecting");
    connect.send(()).unwrap();

    // Following, the thread is waited for: it is done once the last watch is.
    let (following, followed) = mpsc::channel();
    let (done, finished) = mpsc::channel();
    let watch = super::linux::follow_screens(
        move |stop, connected| {
            connected();
            let _ = following.send(());
            let mut fd = libc::pollfd {
                fd: stop,
                events: libc::POLLIN,
                revents: 0,
            };
            // SAFETY: the stop pipe's read end, open while the thread runs.
            unsafe { libc::poll(&mut fd, 1, -1) };
            let _ = done.send(());
            Ok(())
        },
        no_failure,
    );
    followed
        .recv_timeout(Duration::from_secs(5))
        .expect("the thread follows");
    drop(watch);
    assert_eq!(finished.try_recv(), Ok(()));
}

/// logind, UPower, the desktops' keep-awake services and glibc locales, faked: on a private bus
/// that stands for both the system and the session bus, each test in a process and on a bus of
/// its own (scripts/test-linux-system-state.sh), and locales generated there.
#[cfg(target_os = "linux")]
mod linux_bus {
    use super::super::linux;
    use super::*;
    use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
    use std::sync::mpsc;

    fn on_private_bus() -> libc::pid_t {
        std::env::var("TARVE_SYSTEM_STATE_TEST_BUS")
            .ok()
            .and_then(|pid| pid.parse().ok())
            .expect("run by scripts/test-linux-system-state.sh, on a private bus")
    }

    /// A fake service on the private bus: `object` at `path`, under `name`.
    fn serve(
        name: &'static str,
        path: &'static str,
        object: impl zbus::object_server::Interface,
    ) -> zbus::Connection {
        async_io::block_on(async {
            zbus::connection::Builder::session()?
                .serve_at(path, object)?
                .name(name)?
                .build()
                .await
        })
        .expect("a fake service on the private bus")
    }

    fn pipe() -> (OwnedFd, OwnedFd) {
        let mut fds = [-1; 2];
        // SAFETY: an array of two descriptors the call fills.
        assert_eq!(unsafe { libc::pipe2(fds.as_mut_ptr(), libc::O_CLOEXEC) }, 0);
        // SAFETY: two descriptors the call opened, owned from here on.
        unsafe { (OwnedFd::from_raw_fd(fds[0]), OwnedFd::from_raw_fd(fds[1])) }
    }

    /// Whether the app closed its end of an inhibitor's pipe (logind's lock is gone), waiting up
    /// to `within` for it.
    fn released(inhibitor: &OwnedFd, within: Duration) -> bool {
        let mut fd = libc::pollfd {
            fd: inhibitor.as_raw_fd(),
            events: 0,
            revents: 0,
        };
        // SAFETY: one live descriptor.
        let ready = unsafe { libc::poll(&mut fd, 1, within.as_millis() as i32) };
        ready > 0 && fd.revents & libc::POLLHUP != 0
    }

    /// An inhibitor logind handed out: what, how, and the read end of its pipe.
    type Inhibitor = (String, String, OwnedFd);

    /// logind's Inhibit as logind does it: the caller gets a pipe's write end; the lock lasts
    /// until every copy of it is closed. `hangs`: it never answers.
    struct FakeLogind {
        inhibited: Mutex<mpsc::Sender<Inhibitor>>,
        hangs: bool,
    }

    #[zbus::interface(name = "org.freedesktop.login1.Manager")]
    impl FakeLogind {
        async fn inhibit(
            &self,
            what: String,
            _who: String,
            _why: String,
            mode: String,
        ) -> zbus::zvariant::OwnedFd {
            let (read, write) = pipe();
            let _ = self
                .inhibited
                .lock()
                .map(|inhibited| inhibited.send((what, mode, read)));
            if self.hangs {
                std::future::pending::<()>().await;
            }
            write.into()
        }
    }

    fn logind(hangs: bool) -> (zbus::Connection, mpsc::Receiver<Inhibitor>) {
        let (inhibited, inhibitors) = mpsc::channel();
        let object = FakeLogind {
            inhibited: Mutex::new(inhibited),
            hangs,
        };
        (
            serve("org.freedesktop.login1", "/org/freedesktop/login1", object),
            inhibitors,
        )
    }

    fn prepare_for_sleep(logind: &zbus::Connection, starting: bool) {
        async_io::block_on(logind.emit_signal(
            None::<&str>,
            "/org/freedesktop/login1",
            "org.freedesktop.login1.Manager",
            "PrepareForSleep",
            &(starting,),
        ))
        .expect("PrepareForSleep");
    }

    #[test]
    #[ignore = "needs a private bus: scripts/test-linux-system-state.sh"]
    fn a_suspend_reaches_the_app_before_the_system_goes() {
        on_private_bus();
        let (logind, inhibitors) = logind(false);
        let (events, sink) = sink();
        let watch = linux::watch_power(Reporter::new(sink)).expect("the watch starts");
        assert_eq!(
            events.take_json(Duration::from_secs(10))[0]["type"],
            "power"
        );
        let (what, mode, delay) = inhibitors
            .recv_timeout(Duration::from_secs(10))
            .expect("a delay for the next suspend");
        assert_eq!((what.as_str(), mode.as_str()), ("sleep", "delay"));
        // The suspend is queued for the app while logind still waits.
        prepare_for_sleep(&logind, true);
        let queued = events.queued_json(Duration::from_secs(10));
        assert_eq!(queued[0]["event"], "suspend");
        assert!(!released(&delay, Duration::ZERO));
        // The app took it: the system may go.
        events.take_json(Duration::ZERO);
        assert!(released(&delay, Duration::from_secs(1)));
        // Resumed: the app hears it, and the next suspend waits for it again.
        prepare_for_sleep(&logind, false);
        assert_eq!(
            events.take_json(Duration::from_secs(10))[0]["event"],
            "resume"
        );
        let (_, _, delay) = inhibitors
            .recv_timeout(Duration::from_secs(10))
            .expect("a delay again");
        // An app that does not take it holds the suspend up only so long.
        prepare_for_sleep(&logind, true);
        assert!(released(&delay, Duration::from_secs(10)));
        assert_eq!(events.queued_json(Duration::ZERO)[0]["event"], "suspend");
        drop(watch);
    }

    /// UPower's display device: a laptop on AC charging at 80 %, 30 minutes to full.
    struct FakeDisplayDevice;

    #[zbus::interface(name = "org.freedesktop.UPower.Device")]
    impl FakeDisplayDevice {
        #[zbus(property, name = "Type")]
        fn kind(&self) -> u32 {
            2
        }
        #[zbus(property)]
        fn is_present(&self) -> bool {
            true
        }
        #[zbus(property)]
        fn percentage(&self) -> f64 {
            80.0
        }
        #[zbus(property)]
        fn state(&self) -> u32 {
            1
        }
        #[zbus(property)]
        fn time_to_empty(&self) -> i64 {
            0
        }
        #[zbus(property)]
        fn time_to_full(&self) -> i64 {
            1800
        }
    }

    #[test]
    #[ignore = "needs a private bus: scripts/test-linux-system-state.sh"]
    fn upower_starting_late_and_leaving_is_followed_until_the_bus_goes() {
        let bus = on_private_bus();
        let (events, sink) = sink();
        let watch = linux::watch_battery(Reporter::new(sink)).expect("the watch starts");
        let first = events.take_json(Duration::from_secs(10));
        assert_eq!(first[0]["supported"], false, "{first:?}");
        // UPower starts: the battery is read.
        let upower = serve(
            "org.freedesktop.UPower",
            "/org/freedesktop/UPower/devices/DisplayDevice",
            FakeDisplayDevice,
        );
        let started = events.take_json(Duration::from_secs(10));
        assert_eq!(
            (
                &started[0]["supported"],
                &started[0]["level"],
                &started[0]["charging"],
                &started[0]["chargingTime"]
            ),
            (&json!(true), &json!(0.8), &json!(true), &json!(1800.0)),
            "{started:?}"
        );
        // UPower leaves: the battery is unknown again.
        async_io::block_on(upower.close()).expect("UPower leaves");
        let left = events.take_json(Duration::from_secs(10));
        assert_eq!(left[0]["supported"], false, "{left:?}");
        // The bus goes: the app hears that nothing is followed any more.
        // SAFETY: the private bus's daemon, which the script started for this test.
        assert_eq!(unsafe { libc::kill(bus, libc::SIGTERM) }, 0);
        let lost = events.take_json(Duration::from_secs(10));
        assert_eq!(
            lost[0]["error"], "the system D-Bus connection closed",
            "{lost:?}"
        );
        drop(watch);
    }

    /// Every call the desktop's fake services heard, in order.
    type Calls = Arc<Mutex<Vec<String>>>;

    fn heard(calls: &Calls, call: String) {
        calls.lock().unwrap_or_else(|p| p.into_inner()).push(call);
    }

    struct FakeGnome(Calls);

    #[zbus::interface(name = "org.gnome.SessionManager")]
    impl FakeGnome {
        fn inhibit(&self, app_id: String, _toplevel_xid: u32, _reason: String, flags: u32) -> u32 {
            let cookie = 10 + flags;
            heard(
                &self.0,
                format!("GNOME Inhibit {app_id} {flags} -> {cookie}"),
            );
            cookie
        }
        fn uninhibit(&self, cookie: u32) {
            heard(&self.0, format!("GNOME Uninhibit {cookie}"));
        }
    }

    struct FakePowerManagement(Calls);

    #[zbus::interface(name = "org.freedesktop.PowerManagement.Inhibit")]
    impl FakePowerManagement {
        fn inhibit(&self, application: String, _reason: String) -> u32 {
            heard(
                &self.0,
                format!("PowerManagement Inhibit {application} -> 7"),
            );
            7
        }
        #[zbus(name = "UnInhibit")]
        fn un_inhibit(&self, cookie: u32) {
            heard(&self.0, format!("PowerManagement UnInhibit {cookie}"));
        }
    }

    struct FakeScreenSaver(Calls);

    #[zbus::interface(name = "org.freedesktop.ScreenSaver")]
    impl FakeScreenSaver {
        fn inhibit(&self, application: String, _reason: String) -> u32 {
            heard(&self.0, format!("ScreenSaver Inhibit {application} -> 9"));
            9
        }
        #[zbus(name = "UnInhibit")]
        fn un_inhibit(&self, cookie: u32) {
            heard(&self.0, format!("ScreenSaver UnInhibit {cookie}"));
        }
    }

    fn awake(system: bool, display: bool) -> requests::KeepAwake {
        requests::KeepAwake {
            request_id: "r".into(),
            system,
            display,
            name: "Acme".into(),
            reason: String::new(),
        }
    }

    fn answer(
        sender: mpsc::Sender<Result<(), (bool, String)>>,
    ) -> Done<Result<(), (bool, String)>> {
        Box::new(move |result| {
            let _ = sender.send(result);
        })
    }

    fn keep_awake(
        held: &mut linux::KeepAwake,
        system: bool,
        display: bool,
    ) -> Result<(), (bool, String)> {
        let (sender, answered) = mpsc::channel();
        held.set(&awake(system, display), answer(sender));
        answered
            .recv_timeout(Duration::from_secs(30))
            .expect("an answer")
    }

    fn calls(calls: &Calls) -> Vec<String> {
        calls.lock().unwrap_or_else(|p| p.into_inner()).clone()
    }

    #[test]
    #[ignore = "needs a private bus: scripts/test-linux-system-state.sh"]
    fn on_gnome_the_session_manager_holds_the_suspend_and_the_idle() {
        on_private_bus();
        let (_logind, inhibitors) = logind(false);
        let heard = Calls::default();
        let _gnome = serve(
            "org.gnome.SessionManager",
            "/org/gnome/SessionManager",
            FakeGnome(heard.clone()),
        );
        // GNOME's screen saver proxy is there too; GNOME's own idle inhibit makes it needless.
        let _saver = serve(
            "org.freedesktop.ScreenSaver",
            "/org/freedesktop/ScreenSaver",
            FakeScreenSaver(heard.clone()),
        );
        let mut held = linux::KeepAwake::default();
        assert_eq!(keep_awake(&mut held, true, false), Ok(()));
        let (what, mode, block) = inhibitors.try_recv().expect("a logind inhibitor");
        assert_eq!((what.as_str(), mode.as_str()), ("sleep:idle", "block"));
        assert_eq!(calls(&heard), ["GNOME Inhibit Acme 4 -> 14"]);
        // The display too: the session must not go idle.
        assert_eq!(keep_awake(&mut held, true, true), Ok(()));
        assert_eq!(
            calls(&heard)[1..],
            ["GNOME Inhibit Acme 12 -> 22", "GNOME Uninhibit 14"]
        );
        // Released: everything goes.
        assert_eq!(keep_awake(&mut held, false, false), Ok(()));
        assert_eq!(calls(&heard)[3..], ["GNOME Uninhibit 22"]);
        assert!(released(&block, Duration::from_secs(1)));
        assert!(inhibitors.try_recv().is_err());
    }

    #[test]
    #[ignore = "needs a private bus: scripts/test-linux-system-state.sh"]
    fn elsewhere_power_management_and_the_screen_saver_hold() {
        on_private_bus();
        let (_logind, inhibitors) = logind(false);
        let heard = Calls::default();
        let _power = serve(
            "org.freedesktop.PowerManagement",
            "/org/freedesktop/PowerManagement/Inhibit",
            FakePowerManagement(heard.clone()),
        );
        let _saver = serve(
            "org.freedesktop.ScreenSaver",
            "/org/freedesktop/ScreenSaver",
            FakeScreenSaver(heard.clone()),
        );
        let mut held = linux::KeepAwake::default();
        assert_eq!(keep_awake(&mut held, true, false), Ok(()));
        let (_, _, block) = inhibitors.try_recv().expect("a logind inhibitor");
        assert_eq!(calls(&heard), ["PowerManagement Inhibit Acme -> 7"]);
        assert_eq!(keep_awake(&mut held, false, true), Ok(()));
        assert_eq!(calls(&heard)[1..], ["ScreenSaver Inhibit Acme -> 9"]);
        assert_eq!(keep_awake(&mut held, true, false), Ok(()));
        assert_eq!(calls(&heard)[2..], ["ScreenSaver UnInhibit 9"]);
        assert_eq!(keep_awake(&mut held, false, false), Ok(()));
        assert_eq!(calls(&heard)[3..], ["PowerManagement UnInhibit 7"]);
        assert!(released(&block, Duration::from_secs(1)));
    }

    #[test]
    #[ignore = "needs a private bus: scripts/test-linux-system-state.sh"]
    fn a_display_the_screen_saver_alone_keeps_on_is_held() {
        on_private_bus();
        let heard = Calls::default();
        let _saver = serve(
            "org.freedesktop.ScreenSaver",
            "/org/freedesktop/ScreenSaver",
            FakeScreenSaver(heard.clone()),
        );
        let mut held = linux::KeepAwake::default();
        // No logind: the answer names it, and says the display is held.
        let answer = keep_awake(&mut held, false, true);
        assert!(
            matches!(&answer, Err((true, error)) if error.starts_with("logind: ")),
            "{answer:?}"
        );
        assert_eq!(calls(&heard), ["ScreenSaver Inhibit Acme -> 9"]);
    }

    /// GNOME's session manager that never answers an Inhibit with `hangs` flags; it tells which
    /// connection asked with which flags.
    struct StalledGnome {
        asked: Mutex<mpsc::Sender<(u32, String)>>,
        hangs: u32,
    }

    #[zbus::interface(name = "org.gnome.SessionManager")]
    impl StalledGnome {
        async fn inhibit(
            &self,
            #[zbus(header)] header: zbus::message::Header<'_>,
            _app_id: String,
            _toplevel_xid: u32,
            _reason: String,
            flags: u32,
        ) -> u32 {
            let sender = header.sender().map(|sender| sender.to_string());
            let _ = self
                .asked
                .lock()
                .map(|asked| asked.send((flags, sender.unwrap_or_default())));
            if flags == self.hangs {
                std::future::pending::<()>().await;
            }
            10 + flags
        }
        fn uninhibit(&self, _cookie: u32) {}
    }

    #[test]
    #[ignore = "needs a private bus: scripts/test-linux-system-state.sh"]
    fn a_change_gnome_never_answers_lets_its_connection_go_and_the_next_asks_anew() {
        use futures_lite::StreamExt;
        on_private_bus();
        let (_logind, _inhibitors) = logind(false);
        let (asked, asks) = mpsc::channel();
        let _gnome = serve(
            "org.gnome.SessionManager",
            "/org/gnome/SessionManager",
            StalledGnome {
                asked: Mutex::new(asked),
                hangs: 12,
            },
        );
        let bus = async_io::block_on(zbus::Connection::session()).expect("the private bus");
        let mut owners = async_io::block_on(async {
            zbus::fdo::DBusProxy::new(&bus)
                .await?
                .receive_name_owner_changed()
                .await
        })
        .expect("name owner changes");
        let mut held = linux::KeepAwake::default();
        assert_eq!(keep_awake(&mut held, true, false), Ok(()));
        let (flags, first) = asks.try_recv().expect("GNOME is asked");
        assert_eq!(flags, 4);
        // The display too: GNOME never answers, so whatever it holds for that connection is
        // unknown.
        let answer = keep_awake(&mut held, true, true);
        assert!(
            matches!(&answer, Err((true, error)) if error.contains("org.gnome.SessionManager: no answer")),
            "{answer:?}"
        );
        assert_eq!(asks.try_recv().map(|(flags, _)| flags), Ok(12));
        // That connection is gone, and with it every inhibit it held.
        let gone = async_io::block_on(futures_lite::future::or(
            async {
                while let Some(change) = owners.next().await {
                    let args = change.args().expect("NameOwnerChanged's arguments");
                    if args.name().as_str() == first && args.new_owner().is_none() {
                        return true;
                    }
                }
                false
            },
            async {
                async_io::Timer::after(Duration::from_secs(10)).await;
                false
            },
        ));
        assert!(gone, "the connection that asked {first} stayed");
        // The next change asks on a connection of its own.
        assert_eq!(keep_awake(&mut held, true, false), Ok(()));
        let (flags, next) = asks.try_recv().expect("GNOME is asked again");
        assert_eq!(flags, 4);
        assert_ne!(next, first);
    }

    /// UPower that never answers what it is asked; it tells when it is.
    struct HungUPower(Mutex<mpsc::Sender<()>>);

    #[zbus::interface(name = "org.freedesktop.UPower")]
    impl HungUPower {
        #[zbus(property)]
        async fn on_battery(&self) -> bool {
            let _ = self.0.lock().map(|asked| asked.send(()));
            std::future::pending().await
        }
    }

    #[test]
    #[ignore = "needs a private bus: scripts/test-linux-system-state.sh"]
    fn a_upower_that_never_answers_holds_a_suspend_up_only_so_long() {
        on_private_bus();
        let (logind, inhibitors) = logind(false);
        let (events, sink) = sink();
        let watch = linux::watch_power(Reporter::new(sink)).expect("the watch starts");
        assert_eq!(
            events.take_json(Duration::from_secs(10))[0]["type"],
            "power"
        );
        let (_, _, delay) = inhibitors
            .recv_timeout(Duration::from_secs(10))
            .expect("a delay for the next suspend");
        // UPower starts, and the watch reads it: it never answers.
        let (asked, asks) = mpsc::channel();
        let _upower = serve(
            "org.freedesktop.UPower",
            "/org/freedesktop/UPower",
            HungUPower(Mutex::new(asked)),
        );
        asks.recv_timeout(Duration::from_secs(10))
            .expect("UPower is read");
        // A suspend meanwhile still reaches the app, and the system goes once it took it.
        prepare_for_sleep(&logind, true);
        let queued = events.queued_json(Duration::from_secs(20));
        assert!(
            queued.iter().any(|event| event["event"] == "suspend"),
            "{queued:?}"
        );
        events.take_json(Duration::ZERO);
        assert!(released(&delay, Duration::from_secs(1)));
        drop(watch);
    }

    #[test]
    #[ignore = "needs a private bus: scripts/test-linux-system-state.sh"]
    fn with_nothing_to_hold_the_system_the_answer_says_so() {
        on_private_bus();
        let mut held = linux::KeepAwake::default();
        let answer = keep_awake(&mut held, true, false);
        assert!(
            matches!(&answer, Err((false, error)) if error.starts_with("logind: ")),
            "{answer:?}"
        );
    }

    #[test]
    #[ignore = "needs a private bus: scripts/test-linux-system-state.sh"]
    fn a_logind_that_never_answers_holds_up_neither_the_windows_nor_the_next_change() {
        on_private_bus();
        let (_logind, inhibitors) = logind(true);
        let mut held = linux::KeepAwake::default();
        let (sender, answered) = mpsc::channel();
        held.set(&awake(true, false), answer(sender.clone()));
        inhibitors
            .recv_timeout(Duration::from_secs(10))
            .expect("logind is asked");
        // Changed again while logind hangs: the windows' thread goes on at once.
        let (returned, came_back) = mpsc::channel();
        std::thread::spawn(move || {
            held.set(&awake(false, false), answer(sender));
            let _ = returned.send(held);
        });
        let _held = came_back
            .recv_timeout(Duration::from_secs(1))
            .expect("the change returned while logind hung");
        // The hung call ends in bounded time with an error; the release that follows applies.
        let first = answered.recv_timeout(Duration::from_secs(30));
        assert!(
            matches!(&first, Ok(Err((false, error))) if error.contains("logind: no answer")),
            "{first:?}"
        );
        assert_eq!(answered.recv_timeout(Duration::from_secs(30)), Ok(Ok(())));
    }

    #[test]
    #[ignore = "needs generated locales: scripts/test-linux-system-state.sh"]
    fn glibc_formats_keep_their_separators_and_a_missing_locale_reads_as_c() {
        assert!(
            std::env::var_os("LOCPATH").is_some(),
            "run by scripts/test-linux-system-state.sh, with generated locales"
        );
        let read = |vars: &[(&str, &str)]| {
            let vars: Vec<(String, String)> = vars
                .iter()
                .map(|(key, value)| (key.to_string(), value.to_string()))
                .collect();
            linux::locale_from(&move |name: &str| {
                vars.iter()
                    .find(|(key, _)| key == name)
                    .map(|(_, value)| value.clone())
            })
        };
        // glibc's thousands separator in these is U+202F.
        for name in ["fr_FR.UTF-8", "sv_SE.UTF-8", "ru_RU.UTF-8"] {
            let locale = read(&[("LC_ALL", name)]);
            assert_eq!(
                (
                    locale.group_separator.as_str(),
                    locale.decimal_separator.as_str()
                ),
                ("\u{202f}", ","),
                "{name}"
            );
        }
        let french = read(&[("LANG", "fr_FR.UTF-8")]);
        assert_eq!(
            (french.format_locale.as_str(), french.currency.as_deref()),
            ("fr-FR", Some("EUR"))
        );
        assert_eq!(french.short_time, "HH:mm");
        assert_eq!(read(&[("LANG", "ja_JP.UTF-8")]).short_time, "HH時mm分");
        assert_eq!(read(&[("LANG", "ko_KR.UTF-8")]).short_time, "HH시 mm분");
        // Not installed: glibc formats as C, and the answer names C's locale.
        let missing = read(&[("LANG", "xx_YY.UTF-8")]);
        assert_eq!(
            (
                missing.format_locale.as_str(),
                missing.region.as_deref(),
                missing.short_date.as_str(),
                missing.decimal_separator.as_str(),
                missing.currency.as_deref()
            ),
            ("en-US", Some("US"), "MM/dd/yy", ".", None)
        );
    }
}

#[cfg(target_os = "windows")]
mod windows_sources {
    use super::*;
    use windows_sys::Win32::System::Power::{ES_DISPLAY_REQUIRED, ES_SYSTEM_REQUIRED};

    fn awake(system: bool, display: bool) -> requests::KeepAwake {
        requests::KeepAwake {
            request_id: "r".into(),
            system,
            display,
            name: String::new(),
            reason: String::new(),
        }
    }

    #[test]
    fn keeping_awake_sets_the_union_of_every_windows_holds_and_releases_it() {
        let (events, sink) = sink();
        let mut first = SystemState::new();
        let mut second = SystemState::new();
        first.keep_awake(awake(true, false), &sink);
        assert_eq!(super::super::windows::execution_state(), ES_SYSTEM_REQUIRED);
        second.keep_awake(awake(false, true), &sink);
        assert_eq!(
            super::super::windows::execution_state(),
            ES_SYSTEM_REQUIRED | ES_DISPLAY_REQUIRED
        );
        // The second window closed: its display hold goes, the first one's stays.
        drop(second);
        assert_eq!(super::super::windows::execution_state(), ES_SYSTEM_REQUIRED);
        first.keep_awake(awake(false, false), &sink);
        assert_eq!(super::super::windows::execution_state(), 0);
        let answers = events.take_json(Duration::ZERO);
        assert_eq!(answers.len(), 3);
        assert!(
            answers
                .iter()
                .all(|answer| answer
                    == &json!({"type":"keepAwake","requestId":"r","supported":true}))
        );
    }

    #[test]
    fn power_and_battery_watches_report_at_once_and_unregister_when_dropped() {
        let (events, sink) = sink();
        let mut state = SystemState::new();
        let before = super::super::windows::registrations();
        state.watch(&["power".into(), "battery".into()], &sink, &wake(), None);
        let reported = events.take_json(Duration::ZERO);
        let power = reported.iter().find(|event| event["type"] == "power");
        let battery = reported.iter().find(|event| event["type"] == "battery");
        assert_eq!(power.map(|event| &event["supported"]), Some(&json!(true)));
        assert_eq!(battery.map(|event| &event["supported"]), Some(&json!(true)));
        assert_eq!(super::super::windows::registrations(), before + 2);
        // Nobody follows them: no callback stays registered.
        state.watch(&[], &sink, &wake(), None);
        assert_eq!(super::super::windows::registrations(), before);
    }

    #[test]
    fn memory_and_network_watches_report_their_state() {
        let (events, sink) = sink();
        let mut state = SystemState::new();
        state.watch(&["memory".into(), "network".into()], &sink, &wake(), None);
        let mut reported = Vec::new();
        let deadline = std::time::Instant::now() + Duration::from_secs(20);
        while reported.len() < 2 && std::time::Instant::now() < deadline {
            reported.extend(events.take_json(Duration::from_secs(1)));
        }
        let memory = reported
            .iter()
            .find(|event| event["type"] == "memoryPressure");
        assert_eq!(memory.map(|event| &event["supported"]), Some(&json!(true)));
        let network = reported.iter().find(|event| event["type"] == "network");
        assert!(
            network.is_some_and(|event| event["supported"] == true && event["online"].is_boolean()),
            "{reported:?}"
        );
        drop(state);
    }

    /// The Run value as the setup writes it, under a name of its own, removed however the test
    /// ends.
    struct RunValue(String);

    impl Drop for RunValue {
        fn drop(&mut self) {
            let request = requests::StartAtLogin {
                request_id: "r".into(),
                id: self.0.clone(),
                name: String::new(),
                command: vec![],
                enabled: Some(false),
            };
            let _ = super::super::windows::start_at_login(&request);
        }
    }

    #[test]
    fn start_at_login_is_the_run_value_the_setup_writes() {
        use windows_sys::Win32::System::Registry::{
            HKEY_CURRENT_USER, REG_BINARY, RegSetKeyValueW,
        };
        let id = format!("Tarve.Tests.StartAtLogin.{}", std::process::id());
        let _cleanup = RunValue(id.clone());
        let request = |enabled| requests::StartAtLogin {
            request_id: "r".into(),
            id: id.clone(),
            name: "Tarve test".into(),
            command: vec![
                "C:\\Windows\\System32\\cmd.exe".into(),
                "/c".into(),
                "exit".into(),
            ],
            enabled,
        };
        let start_at_login = super::super::windows::start_at_login;
        assert_eq!(start_at_login(&request(None)), Ok(false));
        assert_eq!(start_at_login(&request(Some(true))), Ok(true));
        // The user turns it off in Task Manager: it reads as off, and turning it on clears that.
        let wide = |text: &str| -> Vec<u16> { text.encode_utf16().chain([0]).collect() };
        let off = [3u8, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0];
        // SAFETY: NUL-terminated names and a buffer of the size given.
        let status = unsafe {
            RegSetKeyValueW(
                HKEY_CURRENT_USER,
                wide(
                    "Software\\Microsoft\\Windows\\CurrentVersion\\Explorer\\StartupApproved\\Run",
                )
                .as_ptr(),
                wide(&id).as_ptr(),
                REG_BINARY,
                off.as_ptr().cast(),
                off.len() as u32,
            )
        };
        assert_eq!(status, 0);
        assert_eq!(start_at_login(&request(None)), Ok(false));
        assert_eq!(start_at_login(&request(Some(true))), Ok(true));
        assert_eq!(start_at_login(&request(Some(false))), Ok(false));
        assert_eq!(start_at_login(&request(Some(false))), Ok(false));
    }
}
