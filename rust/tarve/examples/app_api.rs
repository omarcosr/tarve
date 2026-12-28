//! The app API in a real window (tests/app_api.rs drives it with --tarve-script): a click on "Run"
//! reads the screens and native's stats, opens a second window, waits for its first frame, closes
//! it and waits for that, then writes what each call answered to TARVE_APP_API_OUT.
#![allow(non_snake_case)]
use tarve::prelude::*;

fn App() -> impl View {
    let app = tarve::use_app();
    let status = signal(String::from("idle"));
    let run = move |_| {
        let app = app.clone();
        app.clone().spawn_local(async move {
            let mut lines = Vec::new();
            match app.screens().await {
                Ok(screens) => lines.push(format!("screens {}", screens.screens.len())),
                Err(error) => lines.push(format!("screens error {error}")),
            }
            match app.stats(false).await {
                Ok(_) => lines.push("stats ok".to_string()),
                Err(error) => lines.push(format!("stats error {error}")),
            }
            match app.open_window(
                || view! { <div>"Second"</div> }.into_node(),
                tarve::OpenWindowOptions::default(),
            ) {
                Ok(second) => {
                    let ready = second.ready().await;
                    second.close();
                    let closed = second.closed().await;
                    lines.push(format!(
                        "window ready {} closed {}",
                        ready.is_ok(),
                        closed.is_ok()
                    ));
                }
                Err(error) => lines.push(format!("window error {error}")),
            }
            if let Ok(path) = std::env::var("TARVE_APP_API_OUT") {
                let _ = std::fs::write(path, lines.join("\n"));
            }
            status.set("done".into());
        });
    };
    view! {
        <div style="padding: 20px">
            <Text>{move || status.get()}</Text>
            <Button onClick={run}>"Run"</Button>
        </div>
    }
}

fn main() {
    tarve::run(App);
}
