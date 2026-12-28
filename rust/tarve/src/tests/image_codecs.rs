//! The image codecs are the app's only once it puts image data into the protocol: a counter fills
//! neither slot, and each way image data goes in fills the one it needs (tarve_native
//! `image_codecs`). Each case runs in a process of its own, as the slots are the process's.
use super::Counter;
use crate::prelude::*;
use crate::testing::Headless;
use std::sync::Arc;
use tarve_native::host::{self, IconImage, Payload, SystemImage, image_codecs_installed};

const NONE: (bool, bool) = (false, false);
const ICON: (bool, bool) = (true, false);
const FULL: (bool, bool) = (true, true);

const PNG: &[u8] = b"\x89PNG\r\n\x1a\n\0\0\0\x0dIHDR";

fn rgba() -> Arc<[u8]> {
    Arc::from(&[0u8, 0, 0, 255][..])
}

/// The case named `name`: what it does, and the slots filled after.
fn run(name: &str) -> (bool, bool) {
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
        other => panic!("no case {other}"),
    }
    image_codecs_installed()
}

const CASES: &[(&str, (bool, bool))] = &[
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
];

/// Runs in the process `each_way_in_fills_the_slots_it_needs` starts for one case.
#[test]
fn one_case() {
    let Ok(name) = std::env::var("TARVE_CODECS_CASE") else {
        return;
    };
    assert_eq!(
        image_codecs_installed(),
        NONE,
        "{name}: filled before it ran"
    );
    let expected = CASES
        .iter()
        .find(|(case, _)| *case == name)
        .expect("a case")
        .1;
    assert_eq!(run(&name), expected, "{name}: (icon slot, full slot)");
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
