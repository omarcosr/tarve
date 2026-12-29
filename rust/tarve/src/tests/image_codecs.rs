//! The image codecs and the SVG parser are the app's only once it puts image data or an SVG into
//! the protocol: a counter fills no slot, and each way image data or an SVG goes in fills the ones
//! it needs (tarve_native `image_codecs`, `svg`). Each case runs in a process of its own, as the
//! slots are the process's.
use super::Counter;
use crate::prelude::*;
use crate::testing::Headless;
use std::sync::Arc;
use tarve_native::host::{
    self, IconImage, Payload, SystemImage, image_codecs_installed, svg_installed,
};

/// The icon slot, the full one, SVG's.
type Slots = (bool, bool, bool);

const NONE: Slots = (false, false, false);
const ICON: Slots = (true, false, false);
const SVG: Slots = (false, false, true);
/// An image may be an SVG.
const FULL: Slots = (true, true, true);

const PNG: &[u8] = b"\x89PNG\r\n\x1a\n\0\0\0\x0dIHDR";

fn rgba() -> Arc<[u8]> {
    Arc::from(&[0u8, 0, 0, 255][..])
}

fn slots() -> Slots {
    let (icon, full) = image_codecs_installed();
    (icon, full, svg_installed())
}

/// The case named `name`: what it does, and the slots filled after.
fn run(name: &str) -> Slots {
    match name {
        "counter" => drop(Headless::new(Counter, None)),
        "img path" => drop(Headless::new(|| view! { <img id="a" src="a.png" /> }, None)),
        "image bytes" => drop(Headless::new(
            || view! { <Image id="a" src={Arc::<[u8]>::from(PNG)} /> },
            None,
        )),
        "image pixels" => {
            let source = crate::components::image::ImageSource::Rgba {
                rgba: rgba(),
                width: 1,
                height: 1,
                premultiplied: false,
                cache_key: None,
            };
            drop(Headless::new(
                move || view! { <Image id="a" src={source.clone()} /> },
                None,
            ));
        }
        "paste handler" => drop(Headless::new(
            || view! { <div id="a" onPaste={|_| {}} /> },
            None,
        )),
        "data drop handler" => drop(Headless::new(
            || view! { <div id="a" onDataDrop={|_| {}} /> },
            None,
        )),
        "icon file" => drop(crate::IconSource::from("a.jpg")),
        // What a JPEG or WebP icon's and a non-PNG capture's errors name in an app that shows no image.
        "every decoder asked for" => crate::host::install_image_codecs(),
        "icon pixels" => drop(IconImage::rgba(1, 1, rgba())),
        "image for the system" => drop(SystemImage::new(host::ImageSource::Rgba {
            key: "k".into(),
            data: Payload::from(&rgba()[..]),
            width: 1,
            height: 1,
            premultiplied: false,
        })),
        "canvas path" => drop(host::CanvasImageSource::Path {
            path: host::Src::new("a.png"),
        }),
        "svg element" => drop(Headless::new(
            || view! { <svg id="a"><path d="M0 0 L4 4" /></svg> },
            None,
        )),
        "icon component" => drop(Headless::new(
            || view! { <Icon id="a" name="check" /> },
            None,
        )),
        "spinner" => drop(Headless::new(|| view! { <Spinner id="a" /> }, None)),
        other => panic!("no case {other}"),
    }
    slots()
}

const CASES: &[(&str, Slots)] = &[
    ("counter", NONE),
    ("img path", FULL),
    ("image bytes", FULL),
    ("image pixels", NONE),
    ("paste handler", FULL),
    ("data drop handler", FULL),
    ("icon file", ICON),
    ("every decoder asked for", FULL),
    ("icon pixels", NONE),
    ("image for the system", FULL),
    ("canvas path", FULL),
    ("svg element", SVG),
    ("icon component", SVG),
    ("spinner", SVG),
];

/// Runs in the process `each_way_in_fills_the_slots_it_needs` starts for one case.
#[test]
fn one_case() {
    let Ok(name) = std::env::var("TARVE_CODECS_CASE") else {
        return;
    };
    assert_eq!(slots(), NONE, "{name}: filled before it ran");
    let expected = CASES
        .iter()
        .find(|(case, _)| *case == name)
        .expect("a case")
        .1;
    assert_eq!(
        run(&name),
        expected,
        "{name}: (icon slot, full slot, SVG slot)"
    );
}

#[test]
fn each_way_in_fills_the_slots_it_needs() {
    let exe = std::env::current_exe().unwrap();
    for (name, _) in CASES {
        let output = std::process::Command::new(&exe)
            .args([
                "--exact",
                "tests::image_codecs::one_case",
                "--test-threads",
                "1",
            ])
            .env("TARVE_CODECS_CASE", name)
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{name}: {}{}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        );
        assert!(
            String::from_utf8_lossy(&output.stdout).contains("1 passed"),
            "{name}: the case did not run"
        );
    }
}
