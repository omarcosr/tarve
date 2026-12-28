//! Compile errors: each case compiles a snippet with rustc against the built macro crate and the
//! stand-in `__private` (built as an external crate named `tarve`, as users get it), then checks
//! every error's message and the source text it points at.

use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::sync::OnceLock;

#[path = "../../tarve/tests/support/cargo.rs"]
mod cargo;
#[path = "../../tarve/tests/support/rustc.rs"]
mod support_rustc;

const PRELUDE: &str = r#"
#![allow(dead_code, unused, non_snake_case)]
use tarve::{Children, Node};
use tarve_macros::{component, view, Props};
"#;

fn rustc(dir: &Path, args: &[&str], file: &Path) -> Output {
    let rustc = std::env::var("RUSTC").unwrap_or_else(|_| "rustc".into());
    Command::new(rustc)
        .args(["--edition=2024", "--error-format=json"])
        .args(args)
        .arg("--out-dir")
        .arg(dir)
        .arg("-L")
        .arg(dir)
        .arg(&built().dependencies)
        .arg(file)
        .output()
        .expect("run rustc")
}

fn tmp_dir() -> PathBuf {
    let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("compile_fail");
    std::fs::create_dir_all(&dir).expect("tmp dir");
    dir
}

/// `libtarve.rlib`, built once from the stand-in against the `tarve_style` built for the tests.
fn stand_in() -> &'static Path {
    static LIB: OnceLock<PathBuf> = OnceLock::new();
    LIB.get_or_init(|| {
        let dir = tmp_dir();
        let src = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/common/mod.rs");
        let style = format!("tarve_style={}", built().style.display());
        let args = [
            "--crate-type=rlib",
            "--crate-name=tarve",
            "--extern",
            &style,
        ];
        let out = rustc(&dir, &args, &src);
        assert!(
            out.status.success(),
            "stand-in failed to build:\n{}",
            String::from_utf8_lossy(&out.stderr)
        );
        dir.join("libtarve.rlib")
    })
}

/// The proc-macro library built for this test.
fn macro_lib() -> PathBuf {
    built().macros.clone()
}

/// The proc-macro library, the `tarve_style` it was built against, and rustc's `@file` finding the
/// crates of the build.
struct Built {
    macros: PathBuf,
    style: PathBuf,
    dependencies: String,
}

/// What cargo built for this test, with its features: a deps dir holds every build's libraries
/// (another command's `hot` one too), so cargo names them, building this test again as cargo test
/// does (`--no-run --message-format=json`, with its profile, target dir and features: nothing to
/// build when they are fresh).
fn built() -> &'static Built {
    static BUILT: OnceLock<Built> = OnceLock::new();
    BUILT.get_or_init(|| {
        let mut cargo = cargo::as_built(&[
            "test",
            "--no-run",
            "--message-format=json",
            "-p",
            "tarve-macros",
            "--test",
            env!("CARGO_CRATE_NAME"),
        ]);
        if cfg!(feature = "hot") {
            cargo.args(["--features", "hot"]);
        }
        let out = cargo.output().expect("run cargo");
        assert!(
            out.status.success(),
            "cargo test --no-run failed:\n{}",
            String::from_utf8_lossy(&out.stderr)
        );
        let (mut macros, mut style, mut files) = (None, None, Vec::new());
        for line in String::from_utf8_lossy(&out.stdout).lines() {
            let json = Json::parse(line);
            if json.get("reason").and_then(Json::str) != Some("compiler-artifact") {
                continue;
            }
            let made: Vec<PathBuf> = json
                .get("filenames")
                .and_then(Json::array)
                .into_iter()
                .flatten()
                .filter_map(Json::str)
                .map(PathBuf::from)
                .collect();
            let file = |suffix: &str| {
                made.iter()
                    .find(|file| file.to_string_lossy().ends_with(suffix))
                    .cloned()
            };
            match json
                .get("target")
                .and_then(|target| target.get("name"))
                .and_then(Json::str)
            {
                Some("tarve_macros") => {
                    macros = macros.or_else(|| file(std::env::consts::DLL_SUFFIX))
                }
                // Each tarve_style of the build (the proc macro's, the test's) has the test's features.
                Some("tarve_style") => style = style.or_else(|| file(".rlib")),
                _ => {}
            }
            files.extend(made);
        }
        Built {
            macros: macros.expect("cargo named the tarve_macros library"),
            style: style.expect("cargo named the tarve_style library"),
            dependencies: support_rustc::dependency_args(&tmp_dir(), files),
        }
    })
}

struct Diag {
    message: String,
    /// The source text under the primary span.
    snippet: String,
    line: usize,
}

/// Compiles `body` after the prelude and returns its errors in order.
fn compile(name: &str, body: &str) -> (Vec<Diag>, String) {
    let source = format!("{PRELUDE}{body}");
    let dir = tmp_dir();
    let file = dir.join(format!("{name}.rs"));
    std::fs::write(&file, &source).expect("write case");
    let tarve = format!("tarve={}", stand_in().display());
    let macros = format!("tarve_macros={}", macro_lib().display());
    let crate_name = format!("--crate-name={name}");
    let args = [
        "--crate-type=lib",
        "--emit=metadata",
        &crate_name,
        "--extern",
        &tarve,
        "--extern",
        &macros,
    ];
    let output = rustc(&dir, &args, &file);
    let stderr = String::from_utf8_lossy(&output.stderr).into_owned();
    let lines: Vec<&str> = source.lines().collect();
    let prelude_lines = PRELUDE.lines().count();
    let mut diags = Vec::new();
    for line in stderr.lines().filter(|l| l.starts_with('{')) {
        let json = Json::parse(line);
        if json.get("level").and_then(Json::str) != Some("error") {
            continue;
        }
        let message = json
            .get("message")
            .and_then(Json::str)
            .unwrap_or_default()
            .to_owned();
        if message.starts_with("aborting due to") {
            continue;
        }
        let spans = json.get("spans").and_then(Json::array).unwrap_or_default();
        let Some(mut span) = spans
            .iter()
            .find(|s| matches!(s.get("is_primary"), Some(Json::Bool(true))))
        else {
            diags.push(Diag {
                message,
                snippet: String::new(),
                line: 0,
            });
            continue;
        };
        // A span inside the stand-in's macros: the macro call in the snippet that led there.
        let in_case = |s: &Json| {
            s.get("file_name")
                .and_then(Json::str)
                .is_some_and(|f| Path::new(f).ends_with(file.file_name().unwrap_or_default()))
        };
        while !in_case(span) {
            match span.get("expansion").and_then(|e| e.get("span")) {
                Some(outer) => span = outer,
                None => break,
            }
        }
        let num = |k: &str| span.get(k).and_then(Json::num).unwrap_or_default();
        let (l0, l1, c0, c1) = (
            num("line_start"),
            num("line_end"),
            num("column_start"),
            num("column_end"),
        );
        if !in_case(span) {
            diags.push(Diag {
                message,
                snippet: format!("<outside the case, line {l0}>"),
                line: 0,
            });
            continue;
        }
        let mut snippet = String::new();
        for l in l0..=l1 {
            let text: Vec<char> = lines
                .get(l - 1)
                .copied()
                .unwrap_or_default()
                .chars()
                .collect();
            let from = if l == l0 { c0 - 1 } else { 0 };
            let to = if l == l1 { c1 - 1 } else { text.len() };
            if l > l0 {
                snippet.push('\n');
            }
            snippet.extend(&text[from.min(text.len())..to.min(text.len())]);
        }
        diags.push(Diag {
            message,
            snippet,
            line: l0.saturating_sub(prelude_lines),
        });
    }
    (diags, stderr)
}

/// Checks the errors, in order: (message start, text under the primary span).
#[track_caller]
fn expect(name: &str, body: &str, expected: &[(&str, &str)]) {
    let (diags, stderr) = compile(name, body);
    let found: Vec<(&str, &str, usize)> = diags
        .iter()
        .map(|d| (d.message.as_str(), d.snippet.as_str(), d.line))
        .collect();
    let ok = found.len() == expected.len()
        && found
            .iter()
            .zip(expected)
            .all(|((m, s, _), (em, es))| m.starts_with(em) && s == es);
    assert!(
        ok,
        "expected {expected:#?}\nfound {found:#?}\n\nrustc output:\n{stderr}"
    );
}

#[test]
fn markup_errors() {
    expect(
        "markup",
        r#"
fn a() -> impl Sized { view! { <div><span></div> } }
fn b() -> impl Sized { view! { <div></span> } }
fn c() -> impl Sized { view! { <section> } }
fn d() -> impl Sized { view! { </div> } }
fn e() -> impl Sized { view! { <p title= /> } }
fn f() -> impl Sized { view! { <p id="1" title id="2"/> } }
fn g() -> impl Sized { view! { <p {props}/> } }
fn h() -> impl Sized { view! { <p>{...}</p> } }
fn i() -> impl Sized { view! { <p>a <5 b</p> } }
fn j() -> impl Sized { view! { <Menu.my-item/> } }
fn l() -> impl Sized { view! { <b children={1}>x</b> } }
fn k() -> impl Sized { view! { <p>, x</p> } }
"#,
        &[
            ("`<span>` has no closing tag `</span>`", "<span"),
            ("expected `</div>`, found `</span>`", "</span>"),
            ("`<section>` has no closing tag `</section>`", "<section"),
            ("unexpected closing tag `</div>`", "</div>"),
            ("expected a value for `title` after `=`", "="),
            ("duplicate attribute `id`", "id"),
            ("expected `{...props}`", "{props}"),
            ("expected an expression after `...`", "{...}"),
            ("expected a tag name after `<`", "<"),
            (
                "`-` and `:` can't appear in the component path `Menu.my-item`",
                "Menu.my-item",
            ),
            ("`<b>` has both a `children` attribute and children", "<b"),
            ("cannot find type `Menu` in this scope", "Menu"),
        ],
    );
}

#[test]
fn several_errors_in_one_view() {
    expect(
        "several",
        r#"
fn a() -> impl Sized {
    view! {
        <div width=1 width=2>
            <p title= >
        </div>
        <span>
    }
}
"#,
        &[
            ("duplicate attribute `width`", "width"),
            ("expected a value for `title` after `=`", "="),
            ("`<p>` has no closing tag `</p>`", "<p"),
            ("`<span>` has no closing tag `</span>`", "<span"),
        ],
    );
}

/// Unfinished markup still expands to the setter calls typed so far, so rust-analyzer can
/// complete them; rustc reports them as unknown methods after the syntax error.
#[test]
fn partial_input() {
    expect(
        "partial",
        r#"
fn a() -> impl Sized { view! { <div title="x" cl } }
fn b() -> impl Sized { view! { <div @click={1}/> } }
fn c() -> impl Sized { view! { <div title="x" <p/></div> } }
"#,
        &[
            (
                "unclosed tag `<div`: expected `>` or `/>`",
                "<div title=\"x\" cl",
            ),
            ("expected an attribute, `>` or `/>`, found `@`", "@"),
            ("expected `>` or `/>` to end `<div`", "<"),
            ("no method named `cl` found", "cl"),
            ("no method named `click` found", "click"),
        ],
    );
}

#[test]
fn style_errors() {
    expect(
        "style",
        r#"
fn a() -> impl Sized { view! { <p style="color: red; colr: blue"/> } }
fn b() -> impl Sized { view! { <p style={{ 1: 2 }}/> } }
fn c() -> impl Sized { view! { <p style={{ foreground "red" }}/> } }
fn d() -> impl Sized { view! { <p style={{ "--x": 1 }}/> } }
fn e() -> impl Sized { view! { <p style={{ dark: { "2 xl": { opacity: 1 } } }}/> } }
fn f() -> impl Sized { view! { <p style="display: flexx"/> } }
fn g() -> impl Sized { view! { <p style="--gap: 4px; gap: var(--gap); width: var(--nope)"/> } }
fn h() -> impl Sized { let base = (); view! { <p style={{ ..=base, padding: 2 }}/> } }
"#,
        &[
            (
                "invalid style: colr: unknown property (did you mean `color`?)",
                "\"color: red; colr: blue\"",
            ),
            ("expected `name: value` or `...expr` in a style object", "1"),
            ("expected `:` after `foreground`", "\"red\""),
            ("`--x` can't be a style property name", "\"--x\""),
            ("`2 xl` can't be a style property name", "\"2 xl\""),
            (
                "invalid style: display: `flexx` has no Tarve form (did you mean `flex`?)",
                "\"display: flexx\"",
            ),
            (
                "invalid style: width: `--nope` is a custom property",
                "\"--gap: 4px; gap: var(--gap); width: var(--nope)\"",
            ),
            ("expected `...expr` in a style object", "..="),
        ],
    );
}

/// A literal value a style object's key does not take is an error on the value, as `style="..."`
/// refuses one: the CSS parser's message where native reads the key's strings as CSS, else what
/// the key takes.
#[test]
fn style_object_values() {
    expect(
        "style_values",
        r##"
fn a() -> impl Sized { view! { <p style={{ padding: "abc", width: "banana" }}/> } }
fn b() -> impl Sized { view! { <p style={{ color: "notacolor", background: "#ggg" }}/> } }
fn c() -> impl Sized { view! { <p style={{ width: "20px", gap: "1rem", fontWeight: "bold" }}/> } }
fn d() -> impl Sized { view! { <p style={{ display: "inline", cursor: "hand", opacity: true }}/> } }
fn e() -> impl Sized { view! { <p style={{ hover: { background: "nope" }, padding: { top: "x" } }}/> } }
fn f() -> impl Sized { view! { <p style={{ flexWrap: "both", justifyContent: "middle", borderRadius: "big" }}/> } }
fn g() -> impl Sized { view! { <p style={{ boxShadow: "1px", wrap: "yes", overflowX: "sideways" }}/> } }
fn h() -> impl Sized { view! { <p style={{ fontFamily: 3, top: "-10px", group: 1 }}/> } }
fn i(base: tarve::Style) -> impl Sized { view! { <p style={{ ...base, margin: "wide" }}/> } }
"##,
        &[
            ("invalid style: `padding`: invalid value `abc`", "\"abc\""),
            (
                "invalid style: `width`: invalid value `banana`",
                "\"banana\"",
            ),
            (
                "invalid style: `color`: `notacolor` is not a colour",
                "\"notacolor\"",
            ),
            (
                "invalid style: `background`: `#ggg` is not a colour",
                "\"#ggg\"",
            ),
            (
                "invalid style: `width` takes px as a number, `\"N%\"`, `\"auto\"`, a viewport unit (`\"50vh\"`) or `calc(..)`, not `\"20px\"` (px is a number: `20`)",
                "\"20px\"",
            ),
            (
                "invalid style: `gap` takes a number, not `\"1rem\"`",
                "\"1rem\"",
            ),
            (
                "invalid style: `fontWeight` takes a number, not `\"bold\"`",
                "\"bold\"",
            ),
            (
                "invalid style: `display` takes one of `\"flex\"`, `\"grid\"`, `\"block\"`, `\"none\"`, not `\"inline\"`",
                "\"inline\"",
            ),
            (
                "invalid style: `cursor`: `hand` has no Tarve form",
                "\"hand\"",
            ),
            (
                "invalid style: `opacity` takes a number, not `true`",
                "true",
            ),
            (
                "invalid style: `background`: `nope` is not a colour",
                "\"nope\"",
            ),
            ("invalid style: `padding.top`: invalid value `x`", "\"x\""),
            (
                "invalid style: `flexWrap`: invalid value `both`",
                "\"both\"",
            ),
            (
                "invalid style: `justifyContent`: `middle` has no Tarve form",
                "\"middle\"",
            ),
            (
                "invalid style: `borderRadius`: invalid value `big`",
                "\"big\"",
            ),
            (
                "invalid style: `boxShadow`: a shadow needs x and y offsets: `1px`",
                "\"1px\"",
            ),
            (
                "invalid style: `wrap` takes `true`, `false` or `\"reverse\"`, not `\"yes\"`",
                "\"yes\"",
            ),
            (
                "invalid style: `overflowX`: invalid value `sideways`",
                "\"sideways\"",
            ),
            ("invalid style: `fontFamily` takes a string, not `3`", "3"),
            ("invalid style: `top` takes px as a number", "\"-10px\""),
            (
                "invalid style: `group` takes `true` or `false`, not `1`",
                "1",
            ),
            ("invalid style: `margin`: invalid value `wide`", "\"wide\""),
        ],
    );
}

/// What TSX's style type takes, and what native reads as CSS text, compiles: px as numbers,
/// `"N%"`, viewport units, `calc()`, theme colours, CSS colours and gradients, Tarve's keywords
/// and CSS's where an alias takes them, shadows, transforms, filters, track lists, fonts.
#[test]
fn style_object_values_tsx_takes() {
    expect(
        "style_values_ok",
        r##"
fn a() -> impl Sized { view! { <div>
    <p style={{ padding: 8, margin: "auto", width: "50%", height: "100vh", minWidth: 0, maxWidth: "calc(100% - 20px)", top: -4, left: "10%", basis: "auto" }}/>
    <p style={{ background: "primary", color: "red", borderColor: "transparent", outlineColor: "currentColor", foreground: "linear-gradient(to right, red, blue)" }}/>
    <p style={{ backgroundColor: "rgb(0 0 0 / 50%)", caretColor: "var(--primary)", selectionColor: "#2563eb80", maskImage: "linear-gradient(to bottom, black 60%, transparent)" }}/>
    <p style={{ display: "flex", direction: "row", flexDirection: "column", justify: "between", justifyContent: "space-between", alignItems: "center", align: "start", alignContent: "space-around" }}/>
    <p style={{ wrap: true, flexWrap: "wrap-reverse", overflow: "auto", overflowY: "scroll", position: "absolute", cursor: "pointer", boxSizing: "content-box", visibility: "hidden" }}/>
    <p style={{ fontWeight: 700, fontSize: 14, lineHeight: "20px", fontFamily: "Inter, sans-serif", textAlign: "center", textDecorationThickness: "auto", letterSpacing: -0.5 }}/>
    <p style={{ boxShadow: "0 1px 2px #0003", textShadow: "1px 1px 2px black", transform: "translateY(-2px) scale(1.02)", filter: "grayscale(1) blur(4px)", backdropFilter: "blur(8px)" }}/>
    <p style={{ flex: "1 1 176px", grow: 1, columns: "repeat(auto-fill, minmax(176px, 1fr))", rows: 2, gridColumn: "span 2", gridRow: 1, autoRows: "minmax(0, 1fr)" }}/>
    <p style={{ radius: "50%", borderRadius: 8, borderWidth: 1, trackThickness: "fill", opacity: 0.5, zIndex: 10, aspectRatio: 1.5, objectFit: "cover", wrap: "reverse" }}/>
    <p style={{ scrollbarColor: "#888 transparent", positionTryFallbacks: "flip-block", hover: { background: "muted" }, padding: { top: "5%", left: 2 }, margin: { left: "auto" } }}/>
    <p style={{ flex: 1, columns: 3, gridColumn: "1 / 3", flexWrap: "nowrap", justify: "evenly", color: "inherit", background: "var(--primary)/50", width: "10dvh" }}/>
</div> } }
"##,
        &[],
    );
}

#[test]
fn style_keys_nothing_draws() {
    expect(
        "refused",
        r#"
fn a() -> impl Sized { view! { <p style={{ backgroundImage: "url(a.png)" }}/> } }
fn b() -> impl Sized { view! { <p style={{ hover: { animationName: "spin" } }}/> } }
fn c() -> impl Sized { view! { <p style="color: red; content: 'x'"/> } }
fn d() -> impl Sized { view! { <p style={{ animation: "spin 1s" }}/> } }
fn e() -> impl Sized { view! { <p style="position: static; top: 4px; object-fit: cover"/> } }
"#,
        &[
            (
                "`backgroundImage`: Tarve draws no background image",
                "backgroundImage",
            ),
            (
                "`animationName`: Tarve runs no CSS animation",
                "animationName",
            ),
            (
                "invalid style: content: Tarve has no generated content",
                "\"color: red; content: 'x'\"",
            ),
            ("`animation`: Tarve runs no CSS animation", "animation"),
        ],
    );
}

#[test]
fn style_prop_errors() {
    expect(
        "style_prop",
        r#"
#[component]
fn Popover(contentStyle: Option<tarve::Style>) -> Node { Node::Text(String::new()) }
fn a() -> Node { view! { <Popover contentStyle={{ paddng: 4 }}/> } }
fn b() -> Node { view! { <Popover contentStyle="colr: red"/> } }
"#,
        &[
            (
                "unknown style key `paddng` (did you mean `padding`?)",
                "paddng",
            ),
            (
                "invalid style: colr: unknown property (did you mean `color`?)",
                "\"colr: red\"",
            ),
        ],
    );
    expect(
        "app_style_prop",
        r#"
#[component]
fn Panel(headerStyle: Option<tarve::Style>) -> Node { Node::Text(String::new()) }
fn a() -> Node { view! { <Panel headerStyle={{ paddng: 4 }}/> } }
fn b() -> Node { view! { <p style={{ opacity: 1, colr: "red" }}/> } }
"#,
        &[
            ("unknown style key `colr` (did you mean `color`?)", "colr"),
            (
                "no method named `paddng` found for struct `StyleOptions` in the current scope",
                "paddng",
            ),
        ],
    );
}

#[test]
fn map_errors() {
    expect(
        "map",
        r#"
#[component]
fn Scene(uniforms: Vec<(String, f64)>, bindings: Vec<(String, tarve::Size)>, glass: tarve::GlassOptions) -> Node { Node::Text(String::new()) }
fn a() -> Node { view! { <Scene uniforms={{ time: "x" }} bindings={{ f: { ww: 1 } }} glass={{ tme: 1 }}/> } }
"#,
        &[
            (
                "the trait bound `&str: IntoProp<f64>` is not satisfied",
                "\"x\"",
            ),
            ("no method named `ww` found for struct `Size`", "ww"),
            (
                "no method named `tme` found for struct `GlassOptions`",
                "tme",
            ),
        ],
    );
}

#[test]
fn field_name_errors() {
    expect(
        "field_name",
        r#"
use tarve::{Grid, Person, Table};
fn a() -> Node { view! { <Table<Person> columns={[{ key: "n", accessor: "nmae" }]}/> } }
fn b() -> Node { view! { <Grid<Person> columns={[{ key: "agee", header: "Age" }]}/> } }
fn c() -> Node { view! { <Grid<Person> columns={[{ key: "total", value: |p: &Person| p.name.clone() }]}/> } }
fn d(name: &'static str) -> Node { view! { <Table<Person> columns={[{ key: "n", accessor: name }]}/> } }
fn e() -> Node { view! { <Grid<Person> columns={[{ key: "actions", header: "", render: |p: &Person| p.name.clone() }]}/> } }
fn f() -> Node { view! { <Grid<Person> columns={[{ key: "actions", render: |p: &Person| p.name.clone(), sortable: false, searchable: false }]}/> } }
fn g() -> Node { view! { <Grid<Person> columns={[{ key: "actions", render: |p: &Person| p.name.clone(), sortable: true, compare: |a: &Person, b: &Person| a.age.cmp(&b.age) }]}/> } }
fn h() -> Node { view! { <Grid<Person> columns={[{ key: "rank", render: |p: &Person| p.name.clone(), sortable: true }]}/> } }
fn i() -> Node { view! { <Grid<Person> columns={[{ key: "rank", render: |p: &Person| p.name.clone(), searchable: true }]}/> } }
"#,
        &[
            (
                "the trait bound `tarve::__private::Field<3269236999232968286>: IntoAccessor<Person, _>` is not satisfied",
                "\"nmae\"",
            ),
            ("`Person` has no field of this name", "\"agee\""),
            (
                "the trait bound `&str: IntoAccessor<Person, Closure>` is not satisfied",
                "name",
            ),
            ("`Person` has no field of this name", "\"rank\""),
            ("`Person` has no field of this name", "\"rank\""),
        ],
    );
}

#[test]
fn component_errors() {
    expect(
        "component",
        r#"
#[component]
fn Counter(label: String, #[prop(default = 1)] step: i32, children: Children) -> Node { children.render() }
fn a() -> Node { view! { <Counter step={2}>x</Counter> } }
fn b() -> Node { view! { <Counter label="x"/> } }
fn c() -> Node { view! { <Counter label={5}>x</Counter> } }
fn d() -> Node { view! { <Counter label="x" colour="red">x</Counter> } }
fn e() -> Node { view! { <div unknown="x"/> } }
"#,
        &[
            ("missing required prop `label` for `<Counter>`", "Counter"),
            (
                "missing required prop `children` for `<Counter>`",
                "Counter",
            ),
            ("the trait bound `{integer}: IntoProp<", "5"),
            ("no method named `colour` found", "colour"),
            ("no method named `unknown` found", "unknown"),
        ],
    );
}

#[test]
fn object_errors() {
    expect(
        "object",
        r#"
#[component]
fn Counter(count: i32, glass: Option<tarve::GlassOptions>) -> Node { Node::Text(String::new()) }
fn a() -> Node { view! { <div glass={{ tnt: "red" }}/> } }
fn b() -> Node { view! { <div glass={{ blur: "x" }}/> } }
fn c() -> Node { view! { <Counter count={1} glass={{ size: { d: 1 } }}/> } }
fn d() -> Node { view! { <Counter count={{ a: 1 }}/> } }
fn e() -> Node { view! { <div glas={{ tint: "r" }}/> } }
fn f(t: f64) -> Node { view! { <div style={{ padding: { tpo: t }, radius: { top: 1 } }}/> } }
"#,
        &[
            ("`padding` has no member `tpo`", "tpo"),
            ("`radius` has no member `top`", "top"),
            (
                "no method named `tnt` found for struct `GlassOptions`",
                "tnt",
            ),
            (
                "the trait bound `&str: IntoProp<f64>` is not satisfied",
                "\"x\"",
            ),
            ("no method named `d` found for struct `Size`", "d"),
            ("`i32` can't be written as an object literal", "count"),
            ("`ElBuilder` has no prop or field of this name", "glas"),
        ],
    );
}

#[test]
fn prop_attribute_errors() {
    expect(
        "prop_attrs",
        r#"
#[component]
fn A(#[prop(bogus)] a: i32, #[inline] b: i32, spread: i32) -> Node { Node::Text(String::new()) }
#[derive(Props)]
struct BProps { #[prop(default)] x: i32 }
"#,
        &[
            ("expected `into`, `optional` or `default = value`", "bogus"),
            (
                "only doc comments and `#[prop(...)]` go on component props",
                "#[inline]",
            ),
            ("`spread` is reserved for `{...props}`", "spread"),
            (
                "expected `into`, `optional` or `default = value`",
                "default",
            ),
        ],
    );
}

/// Markup given to a prop shown in several places is built for each; markup that moves a captured
/// value out of it can be built once only, which the error names.
#[test]
fn repeated_markup_errors() {
    expect(
        "repeated_markup",
        r#"
use tarve::Each;
#[component]
fn Trail(separator: Each<()>) -> Node { separator.call(()) }
fn a(label: String) -> Node { view! { <Trail separator={<b>{label}</b>}/> } }
fn b(mark: &'static str) -> Node { view! { <Trail separator=<b title={mark}>{mark}</b>/> } }
"#,
        &[(
            "expected a closure that implements the `Fn` trait, but this closure only implements `FnOnce`",
            "<",
        )],
    );
}

/// A string literal outside the union TSX closes a built-in tag's prop on is refused where it is
/// written, as TypeScript refuses it; an app's component takes any, also one named as one of
/// tarve's (the builder's type decides).
#[test]
fn union_literal_errors() {
    expect(
        "union_literal",
        r#"
#[component]
fn Panel(dir: String) -> Node { Node::Text(dir) }
#[component]
fn Text(level: String, children: Children) -> Node { Node::Text(level) }
fn a() -> Node { view! { <button type="sumbit"/> } }
fn b() -> Node { view! { <input type={"chekbox"}/> } }
fn c() -> Node { view! { <input type="month"/> } }
fn d() -> Node { view! { <div><button type="reset"/><input type={"range"}/><Panel dir="sideways"/></div> } }
fn e() -> Node { view! { <tarve::Button id="b" variant="outlne"/> } }
fn f() -> Node { view! { <Text level="h1">"x"</Text> } }
"#,
        &[
            (
                "`type` of `button` takes no \"sumbit\" (did you mean \"submit\"?): it takes \"button\", \"reset\", \"submit\"",
                "\"sumbit\"",
            ),
            (
                "`type` of `input` takes no \"chekbox\" (did you mean \"checkbox\"?): it takes \"checkbox\", \"color\",",
                "\"chekbox\"",
            ),
            (
                "`type` of `input` takes no \"month\": it takes \"checkbox\"",
                "\"month\"",
            ),
            (
                "`variant` of `Button` takes no \"outlne\" (did you mean \"outline\"?): it takes \"default\"",
                "\"outlne\"",
            ),
        ],
    );
}

/// Children given to a component that takes none: the error stands at its tag, not on the view.
#[test]
fn children_where_none_go() {
    expect(
        "no_children",
        r#"
#[component]
fn NoKids(x: i32) -> Node { Node::Text(x.to_string()) }
fn a() -> Node {
    view! {
        <div>
            <b/>
            <NoKids x={1}>"hi"</NoKids>
        </div>
    }
}
"#,
        &[("no method named `children` found", "NoKids")],
    );
}

/// A doc comment in text, which rustc hands the macro as an attribute, says how to write either.
#[test]
fn doc_comments_in_text() {
    expect(
        "doc_text",
        r#"
fn a() -> impl Sized { view! { <p>/// note
</p> } }
"#,
        &[(
            "`///` and `/** */` are Rust doc comments, which text can't hold",
            "/// note",
        )],
    );
}

/// Text a `//` cut short (what is left of a URL) says how to write it.
#[test]
fn a_url_in_text() {
    expect(
        "url_text",
        r#"
fn a() -> impl Sized { view! { <p>See https://tarve.dev
</p> } }
"#,
        &[(
            "`//` starts a Rust comment, so the rest of this line never reaches `view!`",
            "https:",
        )],
    );
}

/// Expansion time of a 1,000-element view, and rustc's time to check it against the stand-in.
/// Run with `cargo test -p tarve-macros --test compile_fail -- --ignored --nocapture`.
#[test]
#[ignore = "measurement"]
fn expansion_time() {
    use std::fmt::Write;
    use std::time::Instant;
    // 1 + 333 × 3 elements. `root` and `row` are no Tailwind classes: they stay run-time strings.
    // `static`: literal styles and classes, built at compile time; `runtime`: the same through
    // `style!` and a class string (values from locals, the class an expression).
    let markup = |styled: &str| {
        let mut markup = String::from("<div class=\"root\">\n");
        for k in 0..333 {
            let (style, class) = match styled {
                "static" => (
                    " style={{ padding: 4, hover: { opacity: 0.5 } }}",
                    " class=\"font-bold text-red-500\"",
                ),
                "runtime" => (
                    " style={{ padding: four, hover: { opacity: half } }}",
                    " class={bold}",
                ),
                _ => ("", ""),
            };
            let _ = writeln!(
                markup,
                "    <section class=\"row\" id={{{k}}}{style}><b{class}>Item number</b><i>{{{k}}}</i></section>"
            );
        }
        markup.push_str("</div>");
        markup
    };
    let dir = tmp_dir();
    let macros = format!("tarve_macros={}", macro_lib().display());
    let tarve = format!("tarve={}", stand_in().display());

    let expand = |name: &str, markup: &str| {
        let timer = dir.join(format!("{name}.rs"));
        let main = format!(
            "fn main() {{ let (min, median, tokens) = tarve_macros::__expand!(time {{ {markup} }}); \
             println!(\"{{min}} {{median}} {{tokens}}\"); }}"
        );
        std::fs::write(&timer, main).expect("write timer");
        let out = rustc(&dir, &["--crate-type=bin", "--extern", &macros], &timer);
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
        let exe = dir.join(format!("{name}{}", std::env::consts::EXE_SUFFIX));
        let run = Command::new(exe).output().expect("run timer");
        let report = String::from_utf8_lossy(&run.stdout);
        let nums: Vec<u64> = report
            .split_whitespace()
            .filter_map(|n| n.parse().ok())
            .collect();
        (nums[0] as f64 / 1e6, nums[1] as f64 / 1e6, nums[2])
    };
    let check = |name: &str, body: &str| {
        let file = dir.join(format!("{name}.rs"));
        std::fs::write(&file, format!("{PRELUDE}{body}")).expect("write case");
        let crate_name = format!("--crate-name={name}");
        let args = [
            "--crate-type=lib",
            "--emit=metadata",
            &crate_name,
            "--extern",
            &tarve,
            "--extern",
            &macros,
        ];
        let mut best = f64::MAX;
        for _ in 0..3 {
            let start = Instant::now();
            let out = rustc(&dir, &args, &file);
            best = best.min(start.elapsed().as_secs_f64());
            assert!(
                out.status.success(),
                "{}",
                String::from_utf8_lossy(&out.stderr)
            );
        }
        best * 1e3
    };
    let base = check(
        "time_base",
        "pub fn page() -> Node { Node::Text(String::new()) }",
    );
    println!("rustc --emit=metadata without a view: {base:.0} ms");
    for name in ["plain", "runtime", "static"] {
        let markup = markup(name);
        let (min, median, tokens) = expand(&format!("expansion_{name}"), &markup);
        let full = check(
            &format!("time_{name}"),
            &format!(
                "pub fn page() -> Node {{ let (four, half, bold) = (4, 0.5, \"font-bold text-red-500\"); view! {{ {markup} }} }}"
            ),
        );
        println!(
            "view! with 1,000 elements ({name}): expansion fastest {min:.2} ms, median {median:.2} ms, \
             {tokens} output tokens; rustc --emit=metadata {full:.0} ms"
        );
    }
}

/// Just enough JSON for rustc's diagnostics.
enum Json {
    Null,
    Bool(bool),
    Num(f64),
    Str(String),
    Arr(Vec<Json>),
    Obj(Vec<(String, Json)>),
}

impl Json {
    fn parse(s: &str) -> Json {
        let mut chars = s.chars().peekable();
        Self::value(&mut chars)
    }

    fn value(c: &mut std::iter::Peekable<std::str::Chars>) -> Json {
        while c.next_if(|ch| ch.is_whitespace()).is_some() {}
        match c.peek().copied() {
            Some('{') => {
                c.next();
                let mut fields = Vec::new();
                loop {
                    while c.next_if(|ch| ch.is_whitespace() || *ch == ',').is_some() {}
                    if c.next_if_eq(&'}').is_some() {
                        return Json::Obj(fields);
                    }
                    let Json::Str(key) = Self::value(c) else {
                        panic!("bad key")
                    };
                    while c.next_if(|ch| ch.is_whitespace() || *ch == ':').is_some() {}
                    fields.push((key, Self::value(c)));
                }
            }
            Some('[') => {
                c.next();
                let mut items = Vec::new();
                loop {
                    while c.next_if(|ch| ch.is_whitespace() || *ch == ',').is_some() {}
                    if c.next_if_eq(&']').is_some() {
                        return Json::Arr(items);
                    }
                    items.push(Self::value(c));
                }
            }
            Some('"') => {
                c.next();
                let mut s = String::new();
                while let Some(ch) = c.next() {
                    match ch {
                        '"' => break,
                        '\\' => match c.next() {
                            Some('n') => s.push('\n'),
                            Some('t') => s.push('\t'),
                            Some('r') => s.push('\r'),
                            Some('u') => {
                                let hex: String = c.by_ref().take(4).collect();
                                s.push(
                                    u32::from_str_radix(&hex, 16)
                                        .ok()
                                        .and_then(char::from_u32)
                                        .unwrap_or('\u{FFFD}'),
                                );
                            }
                            Some(other) => s.push(other),
                            None => break,
                        },
                        _ => s.push(ch),
                    }
                }
                Json::Str(s)
            }
            Some('t') | Some('f') | Some('n') => {
                let word: String =
                    std::iter::from_fn(|| c.next_if(char::is_ascii_alphabetic)).collect();
                match word.as_str() {
                    "true" => Json::Bool(true),
                    "false" => Json::Bool(false),
                    _ => Json::Null,
                }
            }
            _ => {
                let num: String = std::iter::from_fn(|| {
                    c.next_if(|ch| ch.is_ascii_digit() || "+-.eE".contains(*ch))
                })
                .collect();
                Json::Num(num.parse().unwrap_or_default())
            }
        }
    }

    fn get(&self, key: &str) -> Option<&Json> {
        match self {
            Json::Obj(fields) => fields.iter().find(|(k, _)| k == key).map(|(_, v)| v),
            _ => None,
        }
    }

    fn str(&self) -> Option<&str> {
        match self {
            Json::Str(s) => Some(s),
            _ => None,
        }
    }

    fn num(&self) -> Option<usize> {
        match self {
            Json::Num(n) => Some(*n as usize),
            _ => None,
        }
    }

    fn array(&self) -> Option<&[Json]> {
        match self {
            Json::Arr(a) => Some(a),
            _ => None,
        }
    }
}
