//! The string unions TSX closes on the built-in tags' props (rust/parity/inventory.json, open
//! ones aside: `string & {}`, `${number}%`): a string literal outside one is a TSX type error.

const SETS: [&[&str]; 65] = [
    &["default", "destructive", "ghost", "outline", "secondary"],
    &["never", "normal", "whileEditing"],
    &[
        "baseline",
        "center",
        "end",
        "flex-end",
        "flex-start",
        "start",
        "stretch",
    ],
    &["dark", "light"],
    &["false", "true"],
    &["false", "mixed", "true"],
    &["date", "false", "location", "page", "step", "time", "true"],
    &["dialog", "false", "grid", "listbox", "menu", "tree", "true"],
    &["false", "grammar", "spelling", "true"],
    &["assertive", "off", "polite"],
    &["horizontal", "vertical"],
    &["ascending", "descending", "none", "other"],
    &["characters", "none", "off", "on", "sentences", "words"],
    &["off", "on"],
    &["acrylic", "blur", "mica", "none", "transparent"],
    &["default", "destructive", "secondary"],
    &["none", "roundSmall", "system"],
    &["f32", "i32", "u32"],
    &["2d", "3d"],
    &["ltr", "rtl"],
    &["column", "row"],
    &["copy", "link", "move", "none"],
    &["done", "enter", "go", "next", "previous", "search", "send"],
    &["evenodd", "nonzero"],
    &["local", "manual"],
    &["contain", "cover"],
    &["contain", "cover", "fill"],
    &["contain", "cover", "fill", "none"],
    &["italic", "normal", "oblique"],
    &[
        "r32float",
        "rg32float",
        "rgba16float",
        "rgba32float",
        "rgba8unorm",
    ],
    &["clear", "regular", "tinted"],
    &[
        "decimal", "email", "none", "numeric", "search", "tel", "text", "url",
    ],
    &[
        "around",
        "between",
        "center",
        "end",
        "evenly",
        "flex-end",
        "flex-start",
        "start",
        "stretch",
    ],
    &["spacing", "spacingAndGlyphs"],
    &["alwaysOnBottom", "alwaysOnTop", "normal"],
    &["align", "stretch"],
    &[
        "bell",
        "check",
        "chevron-down",
        "chevron-left",
        "chevron-right",
        "chevron-up",
        "download",
        "folder",
        "heart",
        "house",
        "info",
        "mail",
        "minus",
        "pause",
        "play",
        "plus",
        "search",
        "settings",
        "skip-back",
        "skip-forward",
        "star",
        "trash-2",
        "user",
        "x",
    ],
    &["both", "horizontal", "vertical"],
    &[
        "bottom",
        "bottom-end",
        "bottom-start",
        "left",
        "left-end",
        "left-start",
        "right",
        "right-end",
        "right-start",
        "top",
        "top-end",
        "top-start",
    ],
    &["bottom-left", "bottom-right", "top-left", "top-right"],
    &[
        "bottom",
        "bottom-left",
        "bottom-right",
        "center",
        "left",
        "right",
        "top",
        "top-left",
        "top-right",
    ],
    &["orthographic", "perspective"],
    &[
        "alert",
        "alertdialog",
        "application",
        "article",
        "banner",
        "blockquote",
        "button",
        "caption",
        "cell",
        "checkbox",
        "code",
        "columnheader",
        "combobox",
        "comment",
        "complementary",
        "contentinfo",
        "definition",
        "deletion",
        "dialog",
        "document",
        "emphasis",
        "feed",
        "figure",
        "form",
        "generic",
        "grid",
        "gridcell",
        "group",
        "heading",
        "image",
        "img",
        "insertion",
        "link",
        "list",
        "listbox",
        "listitem",
        "log",
        "main",
        "mark",
        "marquee",
        "math",
        "menu",
        "menubar",
        "menuitem",
        "menuitemcheckbox",
        "menuitemradio",
        "meter",
        "navigation",
        "none",
        "note",
        "option",
        "paragraph",
        "presentation",
        "progressbar",
        "radio",
        "radiogroup",
        "region",
        "row",
        "rowgroup",
        "rowheader",
        "scrollbar",
        "search",
        "searchbox",
        "separator",
        "slider",
        "spinbutton",
        "status",
        "strong",
        "switch",
        "tab",
        "table",
        "tablist",
        "tabpanel",
        "term",
        "textbox",
        "time",
        "timer",
        "toolbar",
        "tooltip",
        "tree",
        "treegrid",
        "treeitem",
    ],
    &["multiple", "none", "single"],
    &["multiple", "single"],
    &["incoming", "outgoing"],
    &["bottom", "left", "right", "top"],
    &["left", "right"],
    &["default", "lg", "sm"],
    &["auto", "exact"],
    &["error", "ready", "uploading"],
    &["butt", "round", "square"],
    &["bevel", "miter", "round"],
    &["end", "middle", "start"],
    &["system"],
    &[
        "email", "number", "password", "search", "tel", "text", "url",
    ],
    &["directional", "point", "spot"],
    &["button", "reset", "submit"],
    &[
        "checkbox", "color", "date", "email", "file", "number", "password", "radio", "range",
        "search", "tel", "text", "time", "url",
    ],
    &["default", "destructive", "success"],
    &["default", "destructive", "outline", "secondary"],
    &["default", "outline"],
    &[
        "blockquote",
        "code",
        "h1",
        "h2",
        "h3",
        "h4",
        "large",
        "lead",
        "muted",
        "p",
        "small",
    ],
    &["close", "minimize", "toggleFullscreen", "toggleMaximize"],
    &["off", "soft"],
];

/// Props whose every built-in tag takes the same closed union, by name: (prop, set).
const SHARED: [(&str, u16); 57] = [
    ("actionVariant", 0),
    ("activation", 1),
    ("align", 2),
    ("appearance", 3),
    ("aria-atomic", 4),
    ("aria-busy", 4),
    ("aria-checked", 5),
    ("aria-current", 6),
    ("aria-disabled", 4),
    ("aria-expanded", 4),
    ("aria-haspopup", 7),
    ("aria-hidden", 4),
    ("aria-invalid", 8),
    ("aria-live", 9),
    ("aria-modal", 4),
    ("aria-multiline", 4),
    ("aria-multiselectable", 4),
    ("aria-orientation", 10),
    ("aria-pressed", 5),
    ("aria-readonly", 4),
    ("aria-required", 4),
    ("aria-selected", 4),
    ("aria-sort", 11),
    ("autoCapitalize", 12),
    ("autoCorrect", 13),
    ("backdrop", 14),
    ("bubbleVariant", 15),
    ("chrome", 16),
    ("dataType", 17),
    ("dimension", 18),
    ("dir", 19),
    ("direction", 20),
    ("dropEffect", 21),
    ("enterKeyHint", 22),
    ("fillRule", 23),
    ("filterMode", 24),
    ("fontStyle", 28),
    ("format", 29),
    ("glass", 30),
    ("inputMode", 31),
    ("justify", 32),
    ("lengthAdjust", 33),
    ("level", 34),
    ("method", 35),
    ("placement", 38),
    ("projection", 41),
    ("role", 42),
    ("sortMode", 24),
    ("spacing", 49),
    ("spellCheck", 4),
    ("status", 50),
    ("strokeLinecap", 51),
    ("strokeLinejoin", 52),
    ("textAnchor", 53),
    ("theme", 54),
    ("windowAction", 63),
    ("wrap", 64),
];

/// Props closed on some tags only, or on each its own: (prop, tag, set).
const BY_TAG: [(&str, &str, u16); 47] = [
    ("fit", "Avatar", 25),
    ("fit", "Image", 26),
    ("fit", "img", 25),
    ("fit", "video", 27),
    ("name", "Icon", 36),
    ("orientation", "ButtonGroup", 10),
    ("orientation", "Direction", 10),
    ("orientation", "List", 37),
    ("orientation", "RadioGroup", 10),
    ("orientation", "Resizable", 10),
    ("orientation", "Scroll", 37),
    ("orientation", "ScrollArea", 37),
    ("orientation", "Separator", 10),
    ("orientation", "Slider", 10),
    ("orientation", "hr", 10),
    ("position", "Toaster", 39),
    ("position", "Window", 40),
    ("selectionMode", "DataGrid", 43),
    ("selectionMode", "TreeView", 44),
    ("side", "Bubble", 45),
    ("side", "ContextMenu", 46),
    ("side", "Drawer", 46),
    ("side", "DropdownMenu", 46),
    ("side", "HoverCard", 46),
    ("side", "Message", 45),
    ("side", "Popover", 46),
    ("side", "Sheet", 46),
    ("side", "Tooltip", 46),
    ("side", "textPath", 47),
    ("size", "Button", 48),
    ("size", "Toggle", 48),
    ("size", "button", 48),
    ("type", "Input", 55),
    ("type", "Light", 56),
    ("type", "ToggleGroup", 44),
    ("type", "button", 57),
    ("type", "input", 58),
    ("type", "light", 56),
    ("variant", "Alert", 59),
    ("variant", "Badge", 60),
    ("variant", "Bubble", 15),
    ("variant", "Button", 0),
    ("variant", "Glass", 30),
    ("variant", "Toast", 59),
    ("variant", "Toggle", 61),
    ("variant", "Typography", 62),
    ("variant", "button", 0),
];

/// The literals `prop` of the built-in `tag` takes, when TSX closes its union.
pub(crate) fn values(tag: &str, prop: &str) -> Option<&'static [&'static str]> {
    let set = match SHARED.binary_search_by(|(p, _)| (*p).cmp(prop)) {
        Ok(i) => SHARED[i].1,
        Err(_) => BY_TAG
            .binary_search_by(|(p, t, _)| (*p, *t).cmp(&(prop, tag)))
            .ok()
            .map(|i| BY_TAG[i].2)?,
    };
    Some(SETS[set as usize])
}

/// The error for `text` written as `prop` of `tag`, outside `values`: what it takes, and the one
/// meant when near enough.
pub(crate) fn refusal(tag: &str, prop: &str, text: &str, values: &[&'static str]) -> String {
    let hint = nearest(text, values)
        .map(|v| format!(" (did you mean \"{v}\"?)"))
        .unwrap_or_default();
    let list = values
        .iter()
        .map(|v| format!("\"{v}\""))
        .collect::<Vec<_>>()
        .join(", ");
    format!("`{prop}` of `{tag}` takes no \"{text}\"{hint}: it takes {list}")
}

/// The value of `values` nearest `text`, when one is near enough to be a typo of it.
fn nearest(text: &str, values: &[&'static str]) -> Option<&'static str> {
    let distance = |a: &str, b: &str| {
        let b: Vec<char> = b.chars().collect();
        let mut row: Vec<usize> = (0..=b.len()).collect();
        for (i, ca) in a.chars().enumerate() {
            let mut last = row[0];
            row[0] = i + 1;
            for (j, cb) in b.iter().enumerate() {
                let next = (last + usize::from(ca != *cb))
                    .min(row[j] + 1)
                    .min(row[j + 1] + 1);
                last = row[j + 1];
                row[j + 1] = next;
            }
        }
        row[b.len()]
    };
    values
        .iter()
        .map(|v| (distance(text, v), *v))
        .filter(|(d, v)| *d <= (v.chars().count() / 3).max(1))
        .min_by_key(|(d, _)| *d)
        .map(|(_, v)| v)
}

#[cfg(test)]
mod tests {
    /// The props whose union TSX leaves open (`Length` takes `${number}%`): their `values` in the
    /// inventory are some of what they take.
    const OPEN: [&str; 6] = [
        "AspectRatio.width",
        "Drawer.size",
        "HoverCard.width",
        "Sheet.size",
        "Skeleton.height",
        "Skeleton.width",
    ];

    /// Every prop of a built-in tag in the inventory (`components` and `elements`) is in the tables
    /// with exactly the string literals listed for it, or open; a prop listing none (a free
    /// string, a number) is in none, as a prop sharing its name with a closed one elsewhere.
    #[test]
    fn unions_are_the_inventorys() {
        let path = concat!(env!("CARGO_MANIFEST_DIR"), "/../parity/inventory.json");
        let inventory = std::fs::read_to_string(path).expect("rust/parity/inventory.json");
        let (mut section, mut tag, mut props) = ("", "", false);
        let (mut closed, mut free) = (0, 0);
        for line in inventory.lines() {
            let key = |indent: usize| {
                line.strip_prefix(&" ".repeat(indent))
                    .filter(|rest| !rest.starts_with(' '))
                    .and_then(|rest| rest.strip_prefix('"'))
                    .and_then(|rest| rest.split_once("\": "))
            };
            if let Some((name, _)) = key(2) {
                section = name;
                continue;
            }
            if !matches!(section, "components" | "elements") {
                continue;
            }
            if let Some((name, _)) = key(4) {
                (tag, props) = (name, false);
                continue;
            }
            if let Some((name, _)) = key(6) {
                props = name == "props";
                continue;
            }
            let Some((prop, info)) = key(8).filter(|_| props) else {
                continue;
            };
            let list = info
                .split_once("\"values\":[")
                .map_or("", |(_, rest)| &rest[..rest.find(']').unwrap()]);
            let mut values: Vec<&str> = list
                .split(',')
                .filter_map(|v| v.strip_prefix('"')?.strip_suffix('"'))
                .collect();
            values.sort_unstable();
            let name = format!("{tag}.{prop}");
            let ours = super::values(tag, prop).map(|v| {
                let mut v = v.to_vec();
                v.sort_unstable();
                v
            });
            if values.is_empty() || OPEN.contains(&name.as_str()) {
                assert_eq!(ours, None, "{name} takes any string");
                free += 1;
            } else {
                assert_eq!(ours, Some(values), "{name}");
                closed += 1;
            }
        }
        assert!(
            closed > 3000 && free > 3000,
            "read {closed} closed and {free} other props"
        );
    }
}
