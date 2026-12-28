//! A mounted canvas's pixels in a real window (tests/canvas_window.rs drives it with
//! TARVE_SCRIPT): a click on "Run" fills canvas `a` red, makes a pattern of it, fills `a` blue,
//! fills `b` with the pattern and has an OffscreenCanvas draw `a`, then reads `a`, `b` and the
//! OffscreenCanvas back and writes their first pixel to TARVE_CANVAS_OUT. The pattern is `a` as it
//! was when it was made; the OffscreenCanvas draws `a` as it is when it draws.
#![allow(non_snake_case)]
use tarve::canvas::{ContextSettings, Repetition};
use tarve::prelude::*;
use tarve::{AppHandle, Error, OffscreenCanvas};

fn hex(pixels: &[u8]) -> String {
    pixels
        .iter()
        .take(4)
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

async fn snapshot(app: &AppHandle) -> Result<Vec<String>, Error> {
    let a = app.canvas("a").get_context(ContextSettings::default())?;
    let b = app.canvas("b").get_context(ContextSettings::default())?;
    a.set_fill_style("#ff0000");
    a.fill_rect(0.0, 0.0, 4.0, 2.0);
    let pattern = b.create_pattern(&app.canvas("a"), Repetition::Repeat)?;
    a.set_fill_style("#0000ff");
    a.fill_rect(0.0, 0.0, 4.0, 2.0);
    b.set_fill_style(pattern);
    b.fill_rect(0.0, 0.0, 4.0, 2.0);
    let offscreen = OffscreenCanvas::new(4, 2);
    let context = offscreen.get_context(ContextSettings::default())?;
    context.draw_image(&app.canvas("a"), 0.0, 0.0)?;
    offscreen.loaded().await?;
    let a_pixels = a.read_image_data(0.0, 0.0, 1.0, 1.0).await?;
    let b_pixels = b.read_image_data(0.0, 0.0, 1.0, 1.0).await?;
    let offscreen_pixels = context.get_image_data(0.0, 0.0, 1.0, 1.0)?;
    Ok(vec![
        format!("a {}", hex(a_pixels.data())),
        format!("b {}", hex(b_pixels.data())),
        format!("offscreen {}", hex(offscreen_pixels.data())),
    ])
}

fn App() -> impl View {
    let app = tarve::use_app();
    let status = signal(String::from("idle"));
    let run = move |_| {
        let app = app.clone();
        app.clone().spawn_local(async move {
            let lines = snapshot(&app)
                .await
                .unwrap_or_else(|error| vec![format!("error {error}")]);
            if let Ok(path) = std::env::var("TARVE_CANVAS_OUT") {
                let _ = std::fs::write(path, lines.join("\n"));
            }
            status.set("done".into());
        });
    };
    view! {
        <div style="padding: 20px">
            <canvas id="a" width={4} height={2} />
            <canvas id="b" width={4} height={2} />
            <Text>{move || status.get()}</Text>
            <Button onClick={run}>"Run"</Button>
        </div>
    }
}

fn main() {
    tarve::run(App);
}
