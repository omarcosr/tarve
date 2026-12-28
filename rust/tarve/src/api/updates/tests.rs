//! Manifests, URLs, deltas, the watchdog script and the files a plain install holds.
use super::*;
use flate2::Compression;
use flate2::write::GzEncoder;
use ring::signature::{Ed25519KeyPair, KeyPair};

fn scratch(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("tarve-updates-{}-{name}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    dir
}

fn digest(bytes: &[u8]) -> String {
    hex(&Sha256::digest(bytes))
}

fn manifest(sha: &str) -> Value {
    serde_json::json!({
        "name": "App",
        "version": "1.2.0",
        "pubDate": "2026-01-02T03:04:05.678Z",
        "platforms": { "win32-x64": { "url": "app-1.2.0.exe", "sha256": sha, "size": 10,
            "deltas": [{ "from": sha, "url": "../deltas/d1", "sha256": sha, "size": 4 }] } },
        "packs": { "win32-x64": { "tjs": { "url": "p.tarvepack", "sha256": sha, "size": 3, "compat": sha, "features": ["net"] } } },
    })
}

#[test]
fn a_manifest_reads_with_its_deltas_and_packs() {
    let sha = digest(b"x");
    let parsed = validate_update_manifest(&manifest(&sha)).unwrap();
    assert_eq!(parsed.version, "1.2.0");
    assert_eq!(parsed.platforms["win32-x64"].deltas[0].size, 4);
    assert_eq!(parsed.packs["win32-x64"]["tjs"].features, ["net"]);
    for (field, value, reason) in [
        ("version", serde_json::json!("one"), "version"),
        ("pubDate", serde_json::json!("yesterday"), "pubDate"),
        ("name", serde_json::json!(""), "name"),
        (
            "platforms",
            serde_json::json!({ "Win32": {} }),
            "platform Win32",
        ),
        (
            "platforms",
            serde_json::json!({ "win32-x64": { "url": "a", "sha256": "zz", "size": 1 } }),
            "platforms.win32-x64.sha256",
        ),
        (
            "platforms",
            serde_json::json!({ "win32-x64": { "url": "a", "sha256": sha, "size": 0.5 } }),
            "platforms.win32-x64.size",
        ),
    ] {
        let mut bad = manifest(&sha);
        bad[field] = value;
        assert_eq!(
            validate_update_manifest(&bad),
            Err(invalid_manifest(reason)),
            "{field}"
        );
    }
}

#[test]
fn a_signed_manifest_verifies_and_a_changed_one_does_not() {
    use base64::Engine;
    let engine = base64::engine::general_purpose::STANDARD;
    let random = ring::rand::SystemRandom::new();
    let pair =
        Ed25519KeyPair::from_pkcs8(Ed25519KeyPair::generate_pkcs8(&random).unwrap().as_ref())
            .unwrap();
    let key = engine.encode(pair.public_key().as_ref());
    let payload = manifest(&digest(b"x")).to_string();
    let signature = engine.encode(pair.sign(payload.as_bytes()).as_ref());
    let signed = SignedUpdateManifest {
        payload: payload.clone(),
        signature: signature.clone(),
    };
    assert_eq!(
        verify_update_manifest(&signed, &key).unwrap().version,
        "1.2.0"
    );
    let changed = SignedUpdateManifest {
        payload: payload.replace("1.2.0", "9.9.9"),
        signature,
    };
    assert_eq!(
        verify_update_manifest(&changed, &key),
        Err(Error::Invalid(
            "Update manifest signature is invalid".into()
        ))
    );
    assert!(
        matches!(verify_update_manifest(&signed, "short"), Err(Error::Invalid(message)) if message.contains("32 bytes"))
    );
}

#[test]
fn update_urls_resolve_against_the_manifest_and_must_be_https_outside_loopback() {
    let base = Url::parse("https://updates.example.com/app/latest.json?x=1").unwrap();
    assert_eq!(
        base.join("app-1.2.0.exe").unwrap().to_string(),
        "https://updates.example.com/app/app-1.2.0.exe"
    );
    assert_eq!(
        base.join("../deltas/./d1").unwrap().to_string(),
        "https://updates.example.com/deltas/d1"
    );
    assert_eq!(
        base.join("/root").unwrap().to_string(),
        "https://updates.example.com/root"
    );
    assert_eq!(
        base.join("//cdn.example.com/a").unwrap().to_string(),
        "https://cdn.example.com/a"
    );
    assert_eq!(
        base.join("http://localhost:8080/a").unwrap().to_string(),
        "http://localhost:8080/a"
    );
    assert_eq!(
        assert_update_url("https://example.com/latest.json", false),
        Ok(())
    );
    assert_eq!(
        assert_update_url("http://127.0.0.1:3000/latest.json", false),
        Ok(())
    );
    assert_eq!(assert_update_url("http://[::1]/latest.json", false), Ok(()));
    assert_eq!(
        assert_update_url("http://example.com/latest.json", true),
        Ok(())
    );
    assert!(
        matches!(assert_update_url("http://example.com/latest.json", false), Err(Error::Invalid(message)) if message.contains("must use HTTPS"))
    );
    assert!(
        matches!(assert_update_url("not a url", false), Err(Error::Invalid(message)) if message.contains("Invalid update URL"))
    );
}

#[test]
fn dates_are_the_iso_ones_date_parse_reads() {
    for good in [
        "2026-01-02",
        "2026-01-02T03:04Z",
        "2026-01-02T03:04:05.678Z",
        "2026-01-02T03:04:05+01:00",
        "2026-01-02T03:04:05",
    ] {
        assert!(is_date(good), "{good}");
    }
    for bad in [
        "",
        "2026-13-01",
        "2026-01-02T",
        "2026-01-02T03:04:05.Z",
        "02/01/2026",
        "2026-01-02T03:04:05+0100",
    ] {
        assert!(!is_date(bad), "{bad}");
    }
}

fn leb(mut value: u64) -> Vec<u8> {
    let mut out = Vec::new();
    loop {
        let byte = (value & 0x7f) as u8;
        value >>= 7;
        if value == 0 {
            out.push(byte);
            return out;
        }
        out.push(byte | 0x80);
    }
}

fn gz(data: &[u8]) -> Vec<u8> {
    let mut encoder = GzEncoder::new(Vec::new(), Compression::default());
    encoder.write_all(data).unwrap();
    encoder.finish().unwrap()
}

#[test]
fn malformed_deltas_are_refused_and_none_writes_more_than_the_release_size() {
    let dir = scratch("delta");
    let (base, delta, output) = (dir.join("base"), dir.join("delta"), dir.join("out"));
    fs::write(&base, [7u8; 100]).unwrap();
    let craft = |target: u64, magic: &[u8], tail: &[u8], ops: &[Vec<u8>]| {
        let mut data = magic.to_vec();
        data.push(1);
        data.extend(leb(target));
        for op in ops {
            data.extend(op);
        }
        data.extend(tail);
        gz(&data)
    };
    let copy = |offset: u64, length: u64| [vec![1], leb(offset), leb(length)].concat();
    let add = |data: &[u8]| [vec![2], leb(data.len() as u64), data.to_vec()].concat();
    let end = vec![0];
    let apply = |data: &[u8], size: u64| {
        let _ = fs::remove_file(&output);
        fs::write(&delta, data).unwrap();
        delta::apply_update_delta(&base, &delta, &output, size)
    };
    let good = apply(
        &craft(
            10,
            b"TARVEDLT",
            &[],
            &[copy(0, 6), add(&[1, 2, 3, 4]), end.clone()],
        ),
        10,
    );
    assert_eq!(good, Ok(digest(&[7, 7, 7, 7, 7, 7, 1, 2, 3, 4])));
    // 1-byte copies, each number padded to 8 bytes: 17 bytes unpacked per byte written.
    let mut padded = vec![1];
    padded.extend([0x80; 7]);
    padded.push(0);
    padded.push(0x81);
    padded.extend([0x80; 6]);
    padded.push(0);
    let mut huge = b"TARVEDLT\x01".to_vec();
    huge.extend(leb(1 << 20));
    huge.extend(padded.repeat(1 << 20));
    let cut = craft(10, b"TARVEDLT", &[], &[copy(0, 10), end.clone()]);
    let cases: Vec<(&str, Vec<u8>, u64, &str)> = vec![
        (
            "the size comes from the signed manifest",
            craft(10, b"TARVEDLT", &[], &[copy(0, 10), end.clone()]),
            9,
            "builds 10 bytes, the release's executable has 9",
        ),
        (
            "another format",
            craft(10, b"TARVEDLX", &[], &[copy(0, 10), end.clone()]),
            10,
            "Not a Tarve update delta",
        ),
        (
            "an operation of no length",
            craft(
                10,
                b"TARVEDLT",
                &[],
                &[copy(0, 0), copy(0, 10), end.clone()],
            ),
            10,
            "no length",
        ),
        (
            "literal bytes past the size",
            craft(10, b"TARVEDLT", &[], &[add(&[1; 11]), end.clone()]),
            10,
            "writes past",
        ),
        (
            "copies past the size",
            craft(10, b"TARVEDLT", &[], &[copy(0, 6), copy(0, 6), end.clone()]),
            10,
            "writes past",
        ),
        (
            "a copy past the installed file",
            craft(10, b"TARVEDLT", &[], &[copy(95, 10), end.clone()]),
            10,
            "reads past",
        ),
        (
            "a copy from far past it",
            craft(10, b"TARVEDLT", &[], &[copy(1 << 52, 10), end.clone()]),
            10,
            "reads past",
        ),
        (
            "a number too large",
            craft(
                10,
                b"TARVEDLT",
                &[],
                &[
                    vec![1, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0x7f],
                    end.clone(),
                ],
            ),
            10,
            "invalid number",
        ),
        (
            "an unknown operation",
            craft(10, b"TARVEDLT", &[], &[vec![9], end.clone()]),
            10,
            "unknown operation 9",
        ),
        (
            "no end",
            craft(10, b"TARVEDLT", &[], &[copy(0, 10)]),
            10,
            "truncated",
        ),
        (
            "too little",
            craft(10, b"TARVEDLT", &[], &[copy(0, 5), end.clone()]),
            10,
            "incomplete",
        ),
        (
            "data after the end",
            craft(10, b"TARVEDLT", &[5], &[copy(0, 10), end.clone()]),
            10,
            "after its end",
        ),
        (
            "not gzip",
            b"not gzip at all".to_vec(),
            10,
            "not valid gzip",
        ),
        ("cut-off gzip", cut[..20].to_vec(), 10, "not valid gzip"),
        (
            "unpacking to far more than the size",
            gz(&huge),
            1 << 20,
            "more than its target size allows",
        ),
    ];
    for (name, data, size, want) in cases {
        let result = apply(&data, size);
        assert!(
            matches!(&result, Err(error) if error.to_string().contains(want)),
            "{name}: {result:?}, want {want:?}"
        );
        if let Ok(metadata) = fs::metadata(&output) {
            assert!(
                metadata.len() <= size,
                "{name}: wrote {} bytes",
                metadata.len()
            );
        }
    }
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn windows_command_lines_quote_as_command_line_to_argv_reads_them() {
    let args: Vec<String> = [
        "plain",
        "",
        "two words",
        "quote\"inside",
        "trailing\\",
        "back\\\\\"slash",
        "tab\there",
        "nbsp\u{a0}x",
    ]
    .map(String::from)
    .to_vec();
    assert_eq!(
        trial::windows_command_line(&args),
        "plain \"\" \"two words\" \"quote\\\"inside\" trailing\\ \"back\\\\\\\\\\\"slash\" \"tab\there\" \"nbsp\u{a0}x\""
    );
    assert_eq!(trial::shell_string("it's"), r"'it'\''s'");
}

/// The script and the command line packages/core writes for the same input, through bun; `None`
/// where bun or the TypeScript sources are not there.
fn typescript_watchdog(
    executable: &str,
    sha: &str,
    timeout: u64,
    args: &[String],
) -> Option<(String, String)> {
    let root = std::env::var_os("TARVE_ROOT").map_or_else(
        || Path::new(env!("CARGO_MANIFEST_DIR")).join("..").join(".."),
        PathBuf::from,
    );
    let source = |name: &str| root.join("packages").join("core").join("src").join(name);
    if !source("updates.ts").exists() {
        return None;
    }
    let dir = scratch("watchdog");
    let input = dir.join("input.json");
    fs::write(&input, serde_json::json!({ "executable": executable, "sha": sha, "timeout": timeout, "args": args }).to_string()).unwrap();
    let script = dir.join("watchdog.ts");
    let slash = |path: PathBuf| path.to_string_lossy().replace('\\', "/");
    fs::write(
        &script,
        format!(
            "import {{ readFileSync }} from \"node:fs\";\nimport {{ watchdogScript }} from {:?};\nimport {{ windowsCommandLine }} from {:?};\nconst input = JSON.parse(readFileSync(process.argv[2], \"utf8\"));\nprocess.stdout.write(JSON.stringify({{ script: watchdogScript(input.executable, input.sha, input.timeout), commandLine: windowsCommandLine(input.args) }}));\n",
            slash(source("updates.ts")),
            slash(source("update-trial.ts")),
        ),
    )
    .unwrap();
    let output = std::process::Command::new("bun")
        .arg(&script)
        .arg(&input)
        .output()
        .ok()?;
    let _ = fs::remove_dir_all(&dir);
    assert!(
        output.status.success(),
        "bun: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    let out: Value = serde_json::from_slice(&output.stdout).unwrap();
    Some((
        out["script"].as_str()?.to_string(),
        out["commandLine"].as_str()?.to_string(),
    ))
}

#[test]
fn the_watchdog_script_and_its_arguments_are_the_ones_updates_ts_writes() {
    let executable = std::env::temp_dir()
        .join("it's \u{2018}\u{fc}n\u{ef}\u{2019} $HOME")
        .join("App")
        .to_string_lossy()
        .into_owned();
    let sha = digest(b"build");
    let args: Vec<String> = [
        "plain",
        "",
        "two words",
        "quote\"inside",
        "trailing\\",
        "back\\\\\"slash",
        "tab\there",
        "nbsp\u{a0}x",
        "line\u{2028}x",
        "\u{fc}'\u{2019}$HOME `x`",
    ]
    .map(String::from)
    .to_vec();
    let Some((script, command_line)) = typescript_watchdog(&executable, &sha, 1234, &args) else {
        eprintln!("skipped: bun or packages/core is not here (TARVE_ROOT names the repository)");
        return;
    };
    let ours = trial::watchdog_script(&executable, &sha, 1234);
    for (line, (ts, rust)) in script.split('\n').zip(ours.split('\n')).enumerate() {
        assert_eq!(rust, ts, "line {} differs from updates.ts", line + 1);
    }
    assert_eq!(ours.split('\n').count(), script.split('\n').count());
    assert_eq!(trial::windows_command_line(&args), command_line);
}

#[test]
fn a_plain_install_holds_the_update_files_while_it_swaps_and_lets_go_after() {
    let dir = scratch("install");
    let executable = dir.join(if cfg!(windows) { "App.exe" } else { "App" });
    let head: &[u8] = if cfg!(windows) { b"MZ" } else { b"\x7fELF" };
    fs::write(&executable, [head, b"old"].concat()).unwrap();
    let file = dir.join("new");
    fs::write(&file, [head, b"new"].concat()).unwrap();
    let files = trial::files(&executable);
    fs::write(&files.trial, "abc\n").unwrap();
    let options = || InstallUpdateOptions {
        executable: Some(executable.clone()),
        restart: false,
        ..InstallUpdateOptions::default()
    };
    assert!(
        matches!(install_update(&file, options()), Err(Error::Unsupported(message)) if message.contains("on trial"))
    );
    fs::remove_file(&files.trial).unwrap();
    install_update(&file, options()).unwrap();
    assert_eq!(fs::read(&executable).unwrap(), [head, b"new"].concat());
    assert!(
        !files.trial.exists() && !files.alive.exists(),
        "the hold is let go"
    );
    if cfg!(windows) {
        assert_eq!(fs::read(&files.old).unwrap(), [head, b"old"].concat());
    }
    cleanup_update(Some(&executable));
    assert!(!files.old.exists());
    let rollback = InstallUpdateOptions {
        rollback: Some(Rollback::default()),
        ..options()
    };
    fs::write(&file, [head, b"newer"].concat()).unwrap();
    assert!(
        matches!(install_update(&file, rollback), Err(Error::Invalid(message)) if message.contains("restart"))
    );
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn only_the_process_given_the_marker_confirms_and_only_once() {
    let dir = scratch("confirm");
    let healthy = dir.join("App.update-healthy");
    trial::set_marker(Some(healthy.clone()));
    assert!(confirm_update());
    assert_eq!(
        fs::read_to_string(&healthy).unwrap(),
        std::process::id().to_string()
    );
    assert!(!confirm_update());
    let _ = fs::remove_dir_all(&dir);
}

/// This test binary started again on trial (the watchdog's variable naming the marker): the marker
/// left its environment before `main`, so nothing it starts inherits it, and `confirm_update` works
/// before any app runs.
#[test]
fn a_start_on_trial_confirms_before_run_and_its_children_do_not_inherit_the_marker() {
    const NAME: &str = "api::updates::tests::a_start_on_trial_confirms_before_run_and_its_children_do_not_inherit_the_marker";
    if std::env::var_os("TARVE_TEST_ON_TRIAL").is_some() {
        assert_eq!(
            std::env::var_os("TARVE_UPDATE_TRIAL"),
            None,
            "the marker is still in the environment"
        );
        assert!(confirm_update(), "confirm_update before run");
        assert!(!confirm_update());
        return;
    }
    if !cfg!(any(windows, target_os = "linux")) {
        return;
    }
    let dir = scratch("trial-start");
    let healthy = dir.join("App.update-healthy");
    let output = std::process::Command::new(std::env::current_exe().unwrap())
        .args(["--exact", NAME, "--test-threads=1"])
        .env("TARVE_UPDATE_TRIAL", &healthy)
        .env("TARVE_TEST_ON_TRIAL", "1")
        .output()
        .unwrap();
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(
        output.status.success() && stdout.contains("1 passed"),
        "{stdout}{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let pid: u32 = fs::read_to_string(&healthy).unwrap().parse().unwrap();
    assert_ne!(pid, std::process::id(), "the started copy confirmed");
    let _ = fs::remove_dir_all(&dir);
}

#[cfg(unix)]
#[test]
fn a_launch_handed_to_the_watchdog_keeps_arguments_that_are_not_unicode() {
    use std::os::unix::ffi::OsStringExt;
    let args = [OsString::from_vec(b"caf\xe9 it's.note".to_vec())];
    assert_eq!(
        trial::launch_text(&args, Path::new("/w")),
        b"directory='/w'\nset -- 'caf\xe9 it'\\''s.note'\n"
    );
}

#[test]
fn a_macos_bundle_is_planned_downloaded_beside_and_takes_a_zipped_app_only() {
    let app = Path::new("/Applications").join("Acme Notes.app");
    let executable = app.join("Contents").join("MacOS").join("Acme Notes");
    assert_eq!(bundle::bundle_of(&executable), Some(app.clone()));
    assert_eq!(
        bundle::bundle_of(&Path::new("/usr").join("local").join("bin").join("notes")),
        None
    );
    assert_eq!(
        bundle::bundle_of(
            &Path::new("/Applications")
                .join("Notes")
                .join("Contents")
                .join("MacOS")
                .join("Notes")
        ),
        None
    );
    assert_eq!(
        bundle::plan(&executable),
        Some(bundle::Plan {
            bundle: app.clone(),
            executable: Path::new("Contents").join("MacOS").join("Acme Notes"),
            staging: Path::new("/Applications").join(".Acme Notes.app.update"),
            backup: PathBuf::from(format!("{}.old", app.display())),
        })
    );
    assert_eq!(bundle::plan(&Path::new("/opt").join("notes")), None);
    assert_eq!(
        bundle::download_path(&executable, "1.2.0"),
        Path::new("/Applications").join(".Acme Notes.app.1.2.0.download")
    );
    assert_eq!(
        bundle::download_path(&Path::new("/opt").join("notes"), "1.2.0"),
        Path::new("/opt").join(".notes.1.2.0.download")
    );
    let zip = b"PK\x03\x04";
    let macho = [0xcf, 0xfa, 0xed, 0xfe];
    assert!(
        looks_executable(zip, "darwin-arm64")
            && looks_executable(&[0xca, 0xfe, 0xba, 0xbf], "darwin-x64")
    );
    assert!(!looks_executable(zip, "linux-x64") && !looks_executable(zip, "win32-x64"));
    let file = Path::new("update");
    assert!(
        matches!(bundle::plan_install(&executable, file, zip, true), Ok(Some(plan)) if plan.bundle == app)
    );
    assert!(
        matches!(bundle::plan_install(&executable, file, &macho, true), Err(Error::Invalid(message)) if message.contains("not a zipped .app"))
    );
    assert!(
        matches!(bundle::plan_install(&Path::new("/opt").join("notes"), file, zip, true), Err(Error::Invalid(message)) if message.contains("zipped app bundle"))
    );
    assert!(matches!(
        bundle::plan_install(&executable, file, &macho, false),
        Ok(None)
    ));
    assert!(matches!(
        bundle::plan_install(&executable, file, zip, false),
        Err(Error::Invalid(_))
    ));
}

#[test]
fn a_bundle_update_replaces_the_whole_app_and_keeps_the_old_one_until_cleanup() {
    fn unzip(
        apps: &'static [&'static str],
        executable: &'static [u8],
    ) -> impl FnOnce(&Path, &Path) -> Result<(), Error> {
        move |_zip: &Path, into: &Path| {
            for app in apps {
                let path = into.join(app).join("Contents").join("MacOS").join("Acme");
                fs::create_dir_all(path.parent().unwrap())?;
                fs::write(&path, executable)?;
            }
            Ok(())
        }
    }
    let dir = scratch("bundle");
    let app = dir.join("Acme.app");
    let executable = app.join("Contents").join("MacOS").join("Acme");
    fs::create_dir_all(executable.parent().unwrap()).unwrap();
    fs::write(&executable, b"\xcf\xfa\xed\xfeold").unwrap();
    fs::write(app.join("Contents").join("Info.plist"), "old").unwrap();
    let zip = bundle::download_path(&executable, "1.2.0");
    fs::write(&zip, b"PK\x03\x04").unwrap();
    let plan = bundle::plan(&executable).unwrap();
    assert!(
        matches!(bundle::install(&zip, &plan, unzip(&["A.app", "B.app"], b"\xcf\xfa\xed\xfenew")), Err(Error::Invalid(message)) if message.contains("2 .app bundles"))
    );
    assert!(
        matches!(bundle::install(&zip, &plan, unzip(&["Acme.app"], b"MZnew")), Err(Error::Invalid(message)) if message.contains("no Mach-O"))
    );
    assert_eq!(fs::read(&executable).unwrap(), b"\xcf\xfa\xed\xfeold");
    assert!(
        !plan.staging.exists() && zip.exists(),
        "a refused update leaves the bundle and the download as they were"
    );
    bundle::install(&zip, &plan, unzip(&["Acme.app"], b"\xcf\xfa\xed\xfenew")).unwrap();
    assert_eq!(fs::read(&executable).unwrap(), b"\xcf\xfa\xed\xfenew");
    assert!(
        !app.join("Contents").join("Info.plist").exists(),
        "the whole bundle was replaced, not its executable"
    );
    assert_eq!(
        fs::read(plan.backup.join("Contents").join("MacOS").join("Acme")).unwrap(),
        b"\xcf\xfa\xed\xfeold"
    );
    assert!(!plan.staging.exists() && !zip.exists());
    cleanup_update(Some(&executable));
    assert!(!plan.backup.exists() && executable.exists());
    let _ = fs::remove_dir_all(&dir);
}
