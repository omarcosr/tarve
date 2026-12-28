//! `<Command id query items value placeholder emptyText onQueryChange onValueChange onSelect
//! onEscape>` (packages/core/src/popups.ts): a search field over a list of commands, those the
//! query names (by label, value or keyword) under their groups' headings. `query` and `value` are
//! the app's; choosing an item tells `onValueChange` then `onSelect`. The field and the items rove
//! in one group.
//!
//! Its element is the column holding them: of its props only `id`, `style` and `onEscape` are its
//! own; the rest go nowhere, as in TSX.
//! Differs from TSX: `ref` attaches to the element (the column), where TSX drops it.
use super::dropdown_menu::{assert_unique, bounded_height};
use super::part_ids::part_id;
use super::popover::{sides, text_node};
use super::virtual_list::{Built, build_first, content_owned};
use super::{For, Icon, Input, Pressable, Row, Scroll, Show, Text};
use crate::dom::attr::AttrValue;
use crate::dom::kind::Kind;
use crate::dom::{self, D_PROPS, Key, Node};
use crate::elements::attrs::DISABLED;
use crate::elements::{CONTROL, ControlProps, ElementProps, tag};
use crate::props::{Callback, IntoProp, Prop, create};
use crate::reactive::{Computed, Owner, computed, effect, untrack};
use crate::style::{Style, StyleKey, tokens};
use crate::surface::props;
use crate::view::View;
use std::rc::Rc;
use std::sync::LazyLock;
use tarve_style::StyleValue;
use tarve_style::theme::ThemeColor;

const COMMAND_MAX_HEIGHT: f64 = 280.0;

crate::options! {
    /// A command (`{ value: "new", label: "New", group: "File", shortcut: "Ctrl+N" }`); `keywords`
    /// are other words the query finds it by.
    #[derive(Clone, Debug, PartialEq, Hash)]
    pub struct CommandItem {
        pub value: String,
        pub label: String,
        pub keywords: Vec<String>,
        pub icon: Option<String>,
        pub group: Option<String>,
        pub shortcut: Option<String>,
        pub disabled: bool,
    }
}

impl CommandItem {
    pub fn new(value: impl Into<String>, label: impl Into<String>) -> Self {
        Self { value: value.into(), label: label.into(), ..Self::default() }
    }
}

/// popups.ts `includesQuery`: the trimmed query, ignoring case, in the label, value or a keyword.
pub(crate) fn includes_query(label: &str, value: &str, keywords: &[String], query: &str) -> bool {
    let needle = query.trim().to_lowercase();
    needle.is_empty() || [label, value].into_iter().chain(keywords.iter().map(String::as_str)).any(|part| part.to_lowercase().contains(&needle))
}

/// A search field's row: a magnifier before the field, a rule under them.
pub(crate) fn search_row(icon: f64, gap: f64, left: f64, field: Node) -> Node {
    create(Row, move |p| {
        p.gap(gap)
            .style(
                Style::new()
                    .with(StyleKey::Align, "center")
                    .with(StyleKey::Padding, sides(None, None, None, Some(left)))
                    .with(StyleKey::BorderWidth, sides(None, None, Some(1.0), None))
                    .with(StyleKey::BorderColor, ThemeColor::Border),
            )
            .children(move || (create(Icon, move |p| p.name("search").size(icon).color("var(--muted-foreground)")), field))
    })
}

/// The search field in its row: the row is the field, so the bare input draws no ring.
pub(crate) static FIELD: LazyLock<Style> = LazyLock::new(|| {
    let no_ring = Style::new().with(StyleKey::OutlineWidth, 0);
    Style::new()
        .with(StyleKey::Flex, 1)
        .with(StyleKey::MinWidth, 0)
        .with(StyleKey::BorderWidth, 0)
        .with(StyleKey::Background, "#00000000")
        .with(StyleKey::Focus, no_ring.clone())
        .with(StyleKey::FocusVisible, no_ring)
});

/// The field for `query`, telling `on_change` each edit.
pub(crate) fn search_field(id: Prop<String>, query: Prop<String>, placeholder: Prop<String>, on_change: Option<Callback<String>>) -> Node {
    create(Input, move |p| {
        let p = p.id(id).value(query).placeholder(placeholder);
        let p = match on_change {
            Some(on_change) => p.onChange(move |text| on_change.call(text)),
            None => p,
        };
        p.rovingGroup(true).style(FIELD.clone())
    })
}

fn look(_: &crate::dom::El) -> Style {
    Style::new()
        .with(StyleKey::Direction, "column")
        .with(StyleKey::MinWidth, 260)
        .with(StyleKey::Background, ThemeColor::Card)
        .with(StyleKey::BorderWidth, 1)
        .with(StyleKey::BorderColor, ThemeColor::Border)
        .with(StyleKey::Radius, tokens::RADIUS_MD)
}

/// What a Command's builder holds beside its element.
#[derive(Default)]
pub struct CommandState {
    query: Option<Prop<String>>,
    items: Option<Prop<Vec<CommandItem>>>,
    value: Option<Prop<String>>,
    placeholder: Option<Prop<String>>,
    empty_text: Option<Prop<String>>,
    on_query_change: Option<Callback<String>>,
    on_value_change: Option<Callback<String>>,
    on_select: Option<Callback<String>>,
}

tag!(CommandTag, "Command", Kind { defaults: Some(look), ..Kind::block("Command", "column") }, [OWN], state = CommandState);

pub type CommandProps = ElementProps<CommandTag>;

props! {
    impl ElementProps<CommandTag> => OWN {
        /// What the field holds (the app's: each edit is told to `onQueryChange`).
        pub fn query(mut self, query: impl IntoProp<Prop<String>>) -> Self {
            self.state.query = Some(query.into_prop());
            self
        }

        /// The commands (`[{ value, label, keywords, icon, group, shortcut, disabled }]`), their
        /// values unique.
        {list: CommandItem}
        pub fn items(mut self, items: impl IntoProp<Prop<Vec<CommandItem>>>) -> Self {
            self.state.items = Some(items.into_prop());
            self
        }

        /// The chosen command's value: its row is marked.
        pub fn value(mut self, value: impl IntoProp<Prop<String>>) -> Self {
            self.state.value = Some(value.into_prop());
            self
        }

        /// What the empty field shows ("Type a command or search...").
        pub fn placeholder(mut self, placeholder: impl IntoProp<Prop<String>>) -> Self {
            self.state.placeholder = Some(placeholder.into_prop());
            self
        }

        /// What shows when the query names nothing ("No results found.").
        pub fn emptyText(mut self, text: impl IntoProp<Prop<String>>) -> Self {
            self.state.empty_text = Some(text.into_prop());
            self
        }

        pub fn onQueryChange(mut self, f: impl Fn(String) + 'static) -> Self {
            self.state.on_query_change = Some(Callback::new(f));
            self
        }

        /// A command was chosen: its value (before `onSelect`).
        pub fn onValueChange(mut self, f: impl Fn(String) + 'static) -> Self {
            self.state.on_value_change = Some(Callback::new(f));
            self
        }

        /// A command was chosen: its value.
        pub fn onSelect(mut self, f: impl Fn(String) + 'static) -> Self {
            self.state.on_select = Some(Callback::new(f));
            self
        }

        /// What it holds is its commands: children go nowhere, as in TSX.
        pub fn children<V: View>(self, _children: impl FnOnce() -> V) -> Self {
            self
        }
    }
}

#[allow(non_snake_case)]
pub fn Command(props: CommandProps) -> Node {
    props.render(|root, state| {
        let CommandState { query, items, value, placeholder, empty_text, on_query_change, on_value_change, on_select } = state;
        let (id, _) = super::popover::own_props(root.key(), |name| name == "onEscape");
        root.attr(&CONTROL, Prop::Static(AttrValue::shared(ControlProps::new("navigation").orientation("vertical"))));

        let query = Prop::given_or(query, String::new());
        let items = Prop::given_or(items, Vec::new());
        let visible: Computed<Rc<Vec<CommandItem>>> = {
            let query = query.clone();
            computed(move || {
                let items = items.get();
                assert_unique("Command", items.iter().map(|item| item.value.as_str()));
                let query = query.get();
                Rc::new(items.into_iter().filter(|item| includes_query(&item.label, &item.value, &item.keywords, &query)).collect())
            })
        };
        let value = Prop::given(value);
        let value: Rc<dyn Fn() -> Option<String>> = Rc::new(move || value.get());
        let choose: Rc<dyn Fn(String)> = Rc::new(move |value| {
            if let Some(on_value_change) = &on_value_change {
                on_value_change.call(value.clone());
            }
            if let Some(on_select) = &on_select {
                on_select.call(value);
            }
        });

        let field = search_field(part_id(&id, "-input"), query, Prop::given_or(placeholder, "Type a command or search...".to_string()), on_query_change);
        let search = search_row(15.0, 8.0, 10.0, field);
        let empty_text = Prop::given_or(empty_text, "No results found.".to_string());
        let results = {
            let id = id.clone();
            create(Scroll, move |p| {
                p.id(part_id(&id, "-results"))
                    .style(move || {
                        let height = visible.with(|visible| match visible.len() {
                            0 => 46.0,
                            count => bounded_height(count, 36.0, COMMAND_MAX_HEIGHT, groups(visible).len() as f64 * 32.0 + 8.0),
                        });
                        Style::new().with(StyleKey::Gap, 2).with(StyleKey::Height, height).with(StyleKey::Padding, 4)
                    })
                    .children(move || {
                        let shown = computed(move || visible.with(|visible| !visible.is_empty()));
                        let empty = {
                            let id = part_id(&id, "-empty");
                            move || {
                                let (id, empty_text) = (id.clone(), empty_text.clone());
                                create(Text, move |p| {
                                    p.id(id).size(13).color("var(--muted-foreground)").style(Style::new().with(StyleKey::Padding, 10)).children(move || text_node(empty_text))
                                })
                            }
                        };
                        create(Show, move |p| p.when(move || shown.get()).fallback(empty).children(move || entries(&id, visible, value.clone(), choose.clone())))
                    })
            })
        };
        root.children((search, results));
        root.into_node()
    })
}

/// The visible commands by group, groups in the order their first command comes.
fn groups(visible: &[CommandItem]) -> Vec<(&str, Vec<&CommandItem>)> {
    let mut groups: Vec<(&str, Vec<&CommandItem>)> = Vec::new();
    for item in visible {
        let group = item.group.as_deref().unwrap_or("");
        match groups.iter_mut().find(|(name, _)| *name == group) {
            Some((_, bucket)) => bucket.push(item),
            None => groups.push((group, vec![item])),
        }
    }
    groups
}

/// A row of the results: a group's heading or a command.
#[derive(Clone)]
enum Entry {
    Heading(String),
    Item(CommandItem),
}

/// The visible commands under their groups' headings: `<For>` keeps a row by its heading or its
/// command's value, and the list brings a kept command's row up to date as its item or its being
/// chosen changes: a row holds no computed, effect or region of its own.
fn entries(id: &Prop<String>, visible: Computed<Rc<Vec<CommandItem>>>, value: Rc<dyn Fn() -> Option<String>>, choose: Rc<dyn Fn(String)>) -> Node {
    // Each command's row with its item and whether it is chosen.
    let built: Built<String, (CommandItem, bool)> = Built::default();
    // Its content built again keeps its nodes: a label changed sets the text of the same one.
    let update = {
        let built = built.clone();
        move |owner: Owner, element: Key, item: &CommandItem, chosen: bool, content: bool| {
            dom::wrote(element, |dom| {
                dom.set_attr(element, &DISABLED, item.disabled.into(), D_PROPS);
                dom.set_attr(element, &CONTROL, AttrValue::shared(ControlProps::new("menuitem").label(item.label.clone())), D_PROPS);
                dom.replace_style(element, ITEM_LOOKS[usize::from(chosen)].clone());
            });
            if content {
                let item = item.clone();
                built.again(item.value.clone().as_str(), owner, &[element], move || vec![item_content(item).into_node()]);
            }
        }
    };
    // The commands whose being chosen changed show it.
    {
        let (built, value, update) = (built.clone(), value.clone(), update.clone());
        let mut before: Option<String> = None;
        effect(move || {
            let now = value();
            untrack(|| {
                for changed in [before.take(), now.clone()].into_iter().flatten() {
                    let chosen = now.as_deref() == Some(changed.as_str());
                    for (owner, element, (item, _), _) in built.moved_every(changed.as_str(), |(item, was)| (*was != chosen).then(|| (item.clone(), chosen))) {
                        update(owner, element, &item, chosen, false);
                    }
                }
            });
            before = now;
        });
    }
    let each = {
        let built = built.clone();
        move || {
            let visible = visible.get();
            untrack(|| {
                built.begin();
                let mut entries = Vec::with_capacity(visible.len());
                for (group, items) in groups(&visible) {
                    if !group.is_empty() {
                        entries.push(Entry::Heading(group.to_string()));
                    }
                    for item in items {
                        if let Some((owner, element, (_, chosen))) = built.moved(item.value.as_str(), |(was, chosen)| (was != item).then(|| (item.clone(), *chosen))) {
                            update(owner, element, item, chosen, true);
                        }
                        entries.push(Entry::Item(item.clone()));
                    }
                }
                built.end();
                entries
            })
        }
    };
    // What a press on a command does, one for every command: it reads the item as it is then.
    let press: Rc<dyn Fn(&str)> = {
        let built = built.clone();
        Rc::new(move |own: &str| {
            if let Some(item) = built.with(own, |(item, _)| item.clone()).filter(|item| !item.disabled) {
                choose(item.value);
            }
        })
    };
    let id = id.clone();
    let key = |entry: &Entry| match entry {
        Entry::Heading(group) => (0u8, group.clone()),
        Entry::Item(item) => (1u8, item.value.clone()),
    };
    create(For, move |p| {
        p.each(each).key(key).kept_children(move |entry: Entry| match entry {
            Entry::Heading(group) => {
                let heading_id = part_id(&id, format!("-group-{group}"));
                create(Text, move |p| {
                    p.id(heading_id)
                        .size(12)
                        .weight(600)
                        .color("var(--muted-foreground)")
                        .style(Style::new().with(StyleKey::Padding, sides(Some(8.0), Some(8.0), Some(4.0), Some(8.0))))
                        .children(move || group)
                })
            }
            Entry::Item(item) => {
                let own = item.value.clone();
                let chosen = untrack(|| value()).as_deref() == Some(own.as_str());
                let item_id = part_id(&id, format!("-item-{own}"));
                let (disabled, control) = (item.disabled, ControlProps::new("menuitem").label(item.label.clone()));
                let (owner, (content, record)) = content_owned(item_id.is_dynamic(), || {
                    let owner = Owner::current().expect("a row of <For> has an owner");
                    build_first(owner, || item_content(item.clone()))
                });
                let on_click = {
                    let (press, own) = (press.clone(), own.clone());
                    move |_| press(&own)
                };
                let look = ITEM_LOOKS[usize::from(chosen)].clone();
                let node = create(Pressable, move |p| p.id(item_id).disabled(disabled).control(control).onClick(on_click).style(look).children(move || content));
                built.built_kept(own, owner, node.keys()[0], (item, chosen), record);
                node
            }
        })
    })
}

/// A command's look, not chosen and chosen: one each, which every such command holds.
static ITEM_LOOKS: LazyLock<[Style; 2]> = LazyLock::new(|| {
    [false, true].map(|chosen| {
        Style::new()
            .with(StyleKey::MinHeight, 34)
            .with(StyleKey::Padding, sides(None, Some(8.0), None, Some(8.0)))
            .with(StyleKey::Direction, "row")
            .with(StyleKey::Align, "center")
            .with(StyleKey::Justify, "between")
            .with(StyleKey::Gap, 12)
            .with(StyleKey::Radius, tokens::RADIUS_SM)
            .with(StyleKey::Background, if chosen { StyleValue::from(ThemeColor::Muted) } else { StyleValue::from("#00000000") })
            .with(StyleKey::Hover, Style::new().with(StyleKey::Background, ThemeColor::Muted))
            .with(StyleKey::Focus, Style::new().with(StyleKey::Background, ThemeColor::Muted))
    })
});

/// What a command's row shows: its icon, label and shortcut.
fn item_content(item: CommandItem) -> (Node, Option<Node>) {
    let color = if item.disabled { "var(--disabled-foreground)" } else { "var(--foreground)" };
    let (icon, label) = (item.icon, item.label);
    let row = create(Row, move |p| {
        p.gap(8).children(move || (icon.map(|name| create(Icon, move |p| p.name(name).size(14))), create(Text, move |p| p.color(color).children(move || label))))
    });
    let shortcut = item.shortcut.map(|shortcut| create(Text, move |p| p.size(12).color("var(--muted-foreground)").children(move || shortcut)));
    (row, shortcut)
}

#[cfg(test)]
mod tests {
    use super::super::popover::testing::{fire, follows, shows};
    use crate::prelude::*;
    use crate::testing::Headless;
    use serde_json::json;
    use std::cell::RefCell;
    use std::rc::Rc;

    #[test]
    fn the_query_filters_and_a_choice_is_told() {
        let log = Rc::new(RefCell::new(Vec::new()));
        let heard = log.clone();
        let mut app = Headless::new(
            move || {
                let query = signal(String::new());
                let value = signal(String::new());
                let chosen = heard.clone();
                view! {
                    <Command id="cmd" query={query} value={value} onQueryChange={move |next| query.set(next)}
                        onValueChange={move |next: String| { chosen.borrow_mut().push(format!("value {next}")); value.set(next); }}
                        onSelect={move |next| heard.borrow_mut().push(format!("select {next}"))}
                        items={[{ value: "new", label: "New", group: "File" }, { value: "quit", label: "Quit", keywords: ["exit"] }, { value: "off", label: "Off", disabled: true }]} />
                }
            },
            None,
        );
        assert!(shows(&mut app, "cmd-group-File") && shows(&mut app, "cmd-item-quit"));
        fire(&mut app, "cmd-input", "onChange", &[json!("EXIT ")]);
        assert!(shows(&mut app, "cmd-item-quit") && !shows(&mut app, "cmd-item-new") && !shows(&mut app, "cmd-group-File"));
        assert_eq!(app.node("cmd-results").unwrap().style.to_json().get("height"), Some(&json!(76)));
        fire(&mut app, "cmd-item-quit", "onClick", &[]);
        assert_eq!(*log.borrow(), ["value quit", "select quit"]);
        assert_eq!(app.node("cmd-item-quit").unwrap().style.to_json().get("background"), Some(&json!("#f4f4f5")), "the chosen row is marked");
        fire(&mut app, "cmd-input", "onChange", &[json!("zz")]);
        assert!(shows(&mut app, "cmd-empty"));
        assert_eq!(app.node("cmd-results").unwrap().style.to_json().get("height"), Some(&json!(46)));
    }

    #[test]
    fn escape_is_the_apps() {
        let escaped = Rc::new(RefCell::new(0));
        let heard = escaped.clone();
        let mut app = Headless::new(move || view! { <Command id="c" query="" items={[{ value: "a", label: "A" }]} onEscape={move || *heard.borrow_mut() += 1} /> }, None);
        fire(&mut app, "c", "onEscape", &[]);
        assert_eq!(*escaped.borrow(), 1);
        assert!(app.node("c-item-a").is_some());
    }

    #[test]
    fn its_id_follows_its_signal() {
        follows("c".to_string(), "k".to_string(), |id| view! { <Command id={id} items={[{ value: "a", label: "A", group: "G" }]} /> });
        follows("c".to_string(), "k".to_string(), |id| view! { <Command id={id} /> });
    }

    #[test]
    fn an_items_id_follows_the_id_after_the_item_changed() {
        let (id, items) = (signal(String::from("c")), signal(vec![CommandItem::new("a", "A"), CommandItem::new("b", "B")]));
        let mut app = Headless::new(move || view! { <Command id={move || id.get()} items={items} /> }, None);
        items.set(vec![CommandItem::new("a", "A!"), CommandItem::new("b", "B")]);
        app.advance(std::time::Duration::ZERO);
        id.set(String::from("k"));
        app.advance(std::time::Duration::ZERO);
        assert!(shows(&mut app, "k-item-a") && shows(&mut app, "k-item-b") && !shows(&mut app, "c-item-a"));
    }

    #[test]
    #[should_panic(expected = "Command values must be unique")]
    fn values_must_be_unique() {
        Headless::new(|| view! { <Command items={[{ value: "a", label: "A" }, { value: "a", label: "B" }]} /> }, None);
    }

    #[test]
    fn a_label_changed_under_its_value_keeps_its_nodes() {
        use super::super::popover::testing::relabel;
        let items = |label: &'static str| {
            let mut new = CommandItem::new("new", label);
            new.shortcut = Some("Ctrl+N".into());
            vec![new, CommandItem::new("quit", "Quit")]
        };
        relabel("New", "New file", ("New", "New file"), move |label: Prop<&'static str>| view! { <Command id="c" items={move || items(label.get())} /> });
    }

    #[test]
    fn its_props_follow_their_signals() {
        follows("A".to_string(), "B".to_string(), |text| view! { <Command id="c" placeholder={text} items={[{ value: "a", label: "A" }]} /> });
        follows("A".to_string(), "B".to_string(), |text| view! { <Command id="c" emptyText={text} /> });
        let items = |more: bool| {
            let mut new = CommandItem::new("new", if more { "New file" } else { "New" });
            new.group = Some("File".to_string());
            let mut items = vec![new, CommandItem::new("quit", "Quit")];
            items[1].disabled = more;
            items
        };
        follows(false, true, move |more: Prop<bool>| view! { <Command id="c" items={move || items(more.get())} /> });
        follows(String::new(), "n".to_string(), |query| view! { <Command id="c" query={query} items={[{ value: "new", label: "New" }, { value: "now", label: "Now" }, { value: "quit", label: "Quit" }]} /> });
    }
}
