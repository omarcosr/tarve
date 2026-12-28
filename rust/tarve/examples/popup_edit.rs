//! Edit actions from the popups in a real window (tests/popup_edit.rs drives it with
//! --tarve-script): Select All, Delete and Undo from an AppMenuBar's Edit menu and from a
//! ContextMenu, each acting on the field that had focus before the menu took it. Each value the
//! field reports is appended to TARVE_POPUP_EDIT_OUT, one per line.
#![allow(non_snake_case)]
use tarve::EditAction;
use tarve::prelude::*;

fn record(value: &str) {
    use std::io::Write;
    if let Ok(path) = std::env::var("TARVE_POPUP_EDIT_OUT")
        && let Ok(mut file) = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(path)
    {
        let _ = writeln!(file, "{value}");
    }
}

fn App() -> impl View {
    let app = tarve::use_app();
    let context = signal(false);
    let choose = move |value: String| {
        let action = match value.as_str() {
            "selectAll" => EditAction::SelectAll,
            "delete" => EditAction::Delete,
            _ => EditAction::Undo,
        };
        app.edit_action(action);
    };
    view! {
        <div style="padding: 20px; gap: 12px">
            <AppMenuBar items={[{ label: "Edit", items: [{ role: "undo" }, { role: "delete" }, { role: "selectAll" }] }]} />
            <Input ariaLabel="Field" onChange={move |text: String| record(&text)} />
            <Button onClick={move |_| context.set(true)}>"Menu"</Button>
            <ContextMenu id="context" open={move || context.get()} trigger={<Text>"Area"</Text>} onOpenChange={move |open| context.set(open)}
                items={[{ value: "undo", label: "Undo it" }, { value: "delete", label: "Delete it" }, { value: "selectAll", label: "Select it all" }]}
                onSelect={choose} />
        </div>
    }
}

fn main() {
    tarve::run(App);
}
