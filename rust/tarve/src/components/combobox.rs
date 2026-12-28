//! `<Combobox id open query options value placeholder searchPlaceholder emptyText disabled
//! onOpenChange onQueryChange onValueChange contentStyle>` (packages/core/src/popups.ts): a
//! select whose list, under its trigger in a portal, has a search field over the options the query
//! names. The arrows, Home and End on the trigger open it, Escape and a press outside close it;
//! choosing an option closes it and gives focus back to the trigger. `open`, `query` and `value`
//! are the app's.
//!
//! Its element is the box around the trigger: of its props only `id` and `style` are its own
//! (`disabled` is the combobox's); the rest go nowhere, as in TSX.
//! Differs from TSX: `ref` attaches to the element (the box around the trigger), where TSX drops it.
use super::command::{includes_query, search_field, search_row};
use super::dropdown_menu::{MENU_MAX_HEIGHT, assert_unique, bounded_height, focus};
use super::part_ids::part_id;
use super::popover::{OPEN, own_props, sides, styled, surface, text_node};
use super::virtual_list::{Built, build_first, content_owned};
use super::{Column, For, Icon, Pressable, Scroll, Text};
use crate::dom::attr::AttrValue;
use crate::dom::kind::Kind;
use crate::dom::{self, D_PROPS, D_STYLE, El, Key, Node};
use crate::elements::attrs::DISABLED;
use crate::elements::{CONTROL, ControlProps, ElementProps, tag};
use crate::event::ON_ESCAPE;
use crate::props::{Callback, IntoProp, Prop, create};
use crate::reactive::{Computed, Owner, computed, effect, untrack};
use crate::style::{Style, StyleKey, StyleProp, StyleValue, tokens};
use crate::surface::props;
use crate::view::View;
use std::rc::Rc;
use std::sync::LazyLock;
use tarve_style::theme::ThemeColor;

crate::options! {
    /// An option of a Combobox (`{ value: "pear", label: "Pear", keywords: ["fruit"] }`);
    /// `keywords` are other words the query finds it by.
    #[derive(Clone, Debug, PartialEq, Hash)]
    pub struct ComboboxOption {
        pub value: String,
        pub label: String,
        pub keywords: Vec<String>,
        pub disabled: bool,
    }
}

impl ComboboxOption {
    pub fn new(value: impl Into<String>, label: impl Into<String>) -> Self {
        Self { value: value.into(), label: label.into(), ..Self::default() }
    }
}

/// `{ position: "relative", width: 220, zIndex }`, under the element's own style.
fn look(el: &El) -> Style {
    super::popover::raised(el).with(StyleKey::Width, 220)
}

static TRIGGER: LazyLock<Style> = LazyLock::new(|| {
    Style::new()
        .with(StyleKey::Width, "100%")
        .with(StyleKey::Height, 38)
        .with(StyleKey::Direction, "row")
        .with(StyleKey::Align, "center")
        .with(StyleKey::Justify, "between")
        .with(StyleKey::Padding, sides(None, Some(10.0), None, Some(12.0)))
        .with(StyleKey::Background, ThemeColor::Input)
        .with(StyleKey::BorderWidth, 1)
        .with(StyleKey::BorderColor, ThemeColor::Border)
        .with(StyleKey::Radius, tokens::RADIUS_SM)
        .with(StyleKey::Hover, Style::new().with(StyleKey::BorderColor, ThemeColor::MutedForeground))
        .with(StyleKey::Disabled, Style::new().with(StyleKey::Background, ThemeColor::Disabled).with(StyleKey::Foreground, ThemeColor::DisabledForeground))
});

/// What a Combobox's builder holds beside its element.
#[derive(Default)]
pub struct ComboboxState {
    open: Option<Prop<bool>>,
    query: Option<Prop<String>>,
    options: Option<Prop<Vec<ComboboxOption>>>,
    value: Option<Prop<String>>,
    placeholder: Option<Prop<String>>,
    search_placeholder: Option<Prop<String>>,
    empty_text: Option<Prop<String>>,
    on_open_change: Option<Callback<bool>>,
    on_query_change: Option<Callback<String>>,
    on_value_change: Option<Callback<String>>,
    content_style: Option<StyleProp>,
}

tag!(ComboboxTag, "Combobox", Kind { defaults: Some(look), ..Kind::block("Combobox", "view") }, [OWN], state = ComboboxState);

pub type ComboboxProps = ElementProps<ComboboxTag>;

props! {
    impl ElementProps<ComboboxTag> => OWN {
        /// Whether the list shows (the app's: a change is asked through `onOpenChange`).
        pub fn open(mut self, open: impl IntoProp<Prop<bool>>) -> Self {
            self.state.open = Some(open.into_prop());
            self
        }

        /// What the search field holds (the app's: each edit is told to `onQueryChange`).
        pub fn query(mut self, query: impl IntoProp<Prop<String>>) -> Self {
            self.state.query = Some(query.into_prop());
            self
        }

        /// The options (`[{ value, label, keywords, disabled }]`), their values unique.
        {list: ComboboxOption}
        pub fn options(mut self, options: impl IntoProp<Prop<Vec<ComboboxOption>>>) -> Self {
            self.state.options = Some(options.into_prop());
            self
        }

        /// The chosen option's value.
        pub fn value(mut self, value: impl IntoProp<Prop<String>>) -> Self {
            self.state.value = Some(value.into_prop());
            self
        }

        /// What the trigger shows while no option is chosen ("Select an option").
        pub fn placeholder(mut self, placeholder: impl IntoProp<Prop<String>>) -> Self {
            self.state.placeholder = Some(placeholder.into_prop());
            self
        }

        /// What the empty search field shows ("Search...").
        pub fn searchPlaceholder(mut self, placeholder: impl IntoProp<Prop<String>>) -> Self {
            self.state.search_placeholder = Some(placeholder.into_prop());
            self
        }

        /// What shows when the query names no option ("No results found.").
        pub fn emptyText(mut self, text: impl IntoProp<Prop<String>>) -> Self {
            self.state.empty_text = Some(text.into_prop());
            self
        }

        pub fn onOpenChange(mut self, f: impl Fn(bool) + 'static) -> Self {
            self.state.on_open_change = Some(Callback::new(f));
            self
        }

        pub fn onQueryChange(mut self, f: impl Fn(String) + 'static) -> Self {
            self.state.on_query_change = Some(Callback::new(f));
            self
        }

        /// An option was chosen: its value.
        pub fn onValueChange(mut self, f: impl Fn(String) + 'static) -> Self {
            self.state.on_value_change = Some(Callback::new(f));
            self
        }

        /// The list's style, over its own.
        pub fn contentStyle(mut self, style: impl IntoProp<StyleProp>) -> Self {
            self.state.content_style = Some(style.into_prop());
            self
        }

        /// What it holds is its options: children go nowhere, as in TSX.
        pub fn children<V: View>(self, _children: impl FnOnce() -> V) -> Self {
            self
        }
    }
}

#[allow(non_snake_case)]
pub fn Combobox(props: ComboboxProps) -> Node {
    props.render(|root, state| {
        let ComboboxState {
            open,
            query,
            options,
            value,
            placeholder,
            search_placeholder,
            empty_text,
            on_open_change,
            on_query_change,
            on_value_change,
            content_style,
        } = state;
        let (id, disabled) = own_props(root.key(), |_| false);
        let open = Prop::given_or(open, false);
        let query = Prop::given_or(query, String::new());
        let options = Prop::given_or(options, Vec::new());
        let options: Computed<Rc<Vec<ComboboxOption>>> = computed(move || {
            let options = options.get();
            assert_unique("Combobox", options.iter().map(|option| option.value.as_str()));
            Rc::new(options)
        });
        let value = Prop::given(value);
        let value: Rc<dyn Fn() -> Option<String>> = Rc::new(move || value.get());
        let placeholder = Prop::given_or(placeholder, "Select an option".to_string());
        let selected: Computed<Option<String>> = {
            let value = value.clone();
            computed(move || {
                let value = value();
                options.with(|options| options.iter().find(|option| Some(&option.value) == value.as_ref()).map(|option| option.label.clone()))
            })
        };
        let set_open: Rc<dyn Fn(bool)> = {
            let disabled = disabled.clone();
            Rc::new(move |next| {
                if let (false, Some(on_open_change)) = (untrack(|| disabled.get()), &on_open_change) {
                    on_open_change.call(next);
                }
            })
        };
        let choose: Rc<dyn Fn(String)> = {
            let (set_open, id) = (set_open.clone(), id.clone());
            Rc::new(move |next| {
                if let Some(on_value_change) = &on_value_change {
                    on_value_change.call(next);
                }
                set_open(false);
                // The chosen option leaves with the popup: focus goes back to the trigger, as a
                // Select keeps it.
                focus(untrack(|| format!("{}-trigger", id.get())));
            })
        };

        root.attr(&CONTROL, Prop::Static(AttrValue::shared(ControlProps::new("navigation").orientation("vertical"))));
        {
            let set_open = set_open.clone();
            root.on(ON_ESCAPE, move |()| set_open(false));
        }
        root.attr_marking(&OPEN, open.clone(), D_STYLE);

        let shown = computed({
            let (open, disabled) = (open.clone(), disabled.clone());
            move || open.get() && !disabled.get()
        });
        let label = {
            let placeholder = placeholder.clone();
            create(Text, move |p| {
                p.size(14)
                    .color(move || if selected.get().is_some() { "var(--foreground)" } else { "var(--placeholder)" }.to_string())
                    .children(move || move || selected.get().unwrap_or_else(|| placeholder.get()))
            })
        };
        let caret = create(Icon, |p| p.name("chevron-down").size(14).color("var(--muted-foreground)"));
        let search_placeholder = Prop::given_or(search_placeholder, "Search...".to_string());
        let empty_text = Prop::given_or(empty_text, "No results found.".to_string());
        let popup = {
            let (id, set_open) = (id.clone(), set_open.clone());
            move || {
                if !shown.get() {
                    return None;
                }
                let (id, set_open, choose, value, query, on_query_change) =
                    (id.clone(), set_open.clone(), choose.clone(), value.clone(), query.clone(), on_query_change.clone());
                let (search_placeholder, empty_text) = (search_placeholder.clone(), empty_text.clone());
                let style = styled(
                    Prop::Static(surface("bottom").with(StyleKey::Width, "100%").with(StyleKey::Margin, sides(Some(4.0), None, None, None))),
                    content_style.as_ref(),
                    |style| style,
                );
                Some(untrack(move || {
                    let visible: Computed<Rc<Vec<ComboboxOption>>> = {
                        let query = query.clone();
                        computed(move || {
                            let query = query.get();
                            options.with(|options| {
                                Rc::new(options.iter().filter(|option| includes_query(&option.label, &option.value, &option.keywords, &query)).cloned().collect())
                            })
                        })
                    };
                    let field = search_field(part_id(&id, "-input"), query, search_placeholder, on_query_change);
                    let search = search_row(14.0, 6.0, 8.0, field);
                    let content_id = part_id(&id, "-content");
                    let empty = computed(move || visible.with(|visible| visible.is_empty()));
                    let results = move || {
                        let empty = empty.get();
                        let (id, value, choose, empty_text) = (id.clone(), value.clone(), choose.clone(), empty_text.clone());
                        untrack(move || list(&id, empty, visible, value, choose, empty_text))
                    };
                    create(Column, move |p| {
                        p.id(content_id)
                            .portal(true)
                            .dismissOnOutside(true)
                            .onOutsideClick(move || set_open(false))
                            .keepFocus(true)
                            .gap(4)
                            .style(style)
                            .children(move || (search, results))
                    })
                }))
            }
        };
        let trigger = {
            let id = id.clone();
            let (open, set_open) = (open.clone(), set_open.clone());
            create(Pressable, move |p| {
                let (on_click, on_escape, on_key) = (set_open.clone(), set_open.clone(), set_open);
                let expanded = open.clone();
                p.id(part_id(&id, "-trigger"))
                    .disabled(disabled)
                    .rovingGroup(true)
                    .control(move || ControlProps::new("select").label(selected.get().unwrap_or_else(|| placeholder.get())).expanded(expanded.get()))
                    .onClick(move |_| on_click(!untrack(|| open.get())))
                    .onEscape(move || on_escape(false))
                    .onKeyDown(move |key: String| match key.as_str() {
                        "Escape" => on_key(false),
                        "ArrowDown" | "ArrowUp" | "Home" | "End" => on_key(true),
                        _ => {}
                    })
                    .style(TRIGGER.clone())
                    .children(move || (label, caret, popup))
            })
        };
        root.children(trigger);
        root.into_node()
    })
}

/// The options the query names, or the empty text.
fn list(
    id: &Prop<String>,
    empty: bool,
    visible: Computed<Rc<Vec<ComboboxOption>>>,
    value: Rc<dyn Fn() -> Option<String>>,
    choose: Rc<dyn Fn(String)>,
    empty_text: Prop<String>,
) -> Node {
    if empty {
        let id = part_id(id, "-empty");
        return create(Text, move |p| {
            p.id(id).size(13).color("var(--muted-foreground)").style(Style::new().with(StyleKey::Padding, 8)).children(move || text_node(empty_text))
        });
    }
    let (results_id, id) = (part_id(id, "-results"), id.clone());
    create(Scroll, move |p| {
        p.id(results_id)
            .style(move || {
                let height = visible.with(|visible| bounded_height(visible.len(), 34.0, MENU_MAX_HEIGHT, 0.0));
                Style::new().with(StyleKey::Gap, 2).with(StyleKey::Height, height)
            })
            .children(move || options(&id, visible, value, choose))
    })
}

/// The options shown: `<For>` keeps an option's row by its value, and the list brings a kept row up
/// to date as its option or its being chosen changes: a row holds no computed, effect or region of
/// its own.
fn options(id: &Prop<String>, visible: Computed<Rc<Vec<ComboboxOption>>>, value: Rc<dyn Fn() -> Option<String>>, choose: Rc<dyn Fn(String)>) -> Node {
    // Each row with its option and whether it is chosen.
    let built: Built<String, (ComboboxOption, bool)> = Built::default();
    // Its content built again keeps its nodes: a label changed sets the text of the same one.
    let update = {
        let built = built.clone();
        move |owner: Owner, element: Key, option: &ComboboxOption, chosen: bool| {
            dom::wrote(element, |dom| {
                dom.set_attr(element, &DISABLED, option.disabled.into(), D_PROPS);
                dom.set_attr(element, &CONTROL, AttrValue::shared(option_control(option, chosen)), D_PROPS);
                dom.replace_style(element, OPTION_LOOKS[usize::from(chosen)].clone());
            });
            let option = option.clone();
            built.again(option.value.clone().as_str(), owner, &[element], move || vec![option_content(&option, chosen)]);
        }
    };
    // The rows whose being chosen changed show it.
    {
        let (built, value, update) = (built.clone(), value.clone(), update.clone());
        let mut before: Option<String> = None;
        effect(move || {
            let now = value();
            untrack(|| {
                for changed in [before.take(), now.clone()].into_iter().flatten() {
                    let chosen = now.as_deref() == Some(changed.as_str());
                    for (owner, element, (option, _), _) in built.moved_every(changed.as_str(), |(option, was)| (*was != chosen).then(|| (option.clone(), chosen))) {
                        update(owner, element, &option, chosen);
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
                for option in visible.iter() {
                    if let Some((owner, element, (_, chosen))) = built.moved(option.value.as_str(), |(was, chosen)| (was != option).then(|| (option.clone(), *chosen))) {
                        update(owner, element, option, chosen);
                    }
                }
                built.end();
            });
            visible.as_ref().clone()
        }
    };
    // What a press on an option does, one for every option: it reads the option as it is then.
    let press: Rc<dyn Fn(&str)> = {
        let built = built.clone();
        Rc::new(move |own: &str| {
            if let Some(option) = built.with(own, |(option, _)| option.clone()).filter(|option| !option.disabled) {
                choose(option.value);
            }
        })
    };
    let id = id.clone();
    create(For, move |p| {
        p.each(each).key(|option: &ComboboxOption| option.value.clone()).kept_children(move |option: ComboboxOption| {
            let own = option.value.clone();
            let chosen = untrack(|| value()).as_deref() == Some(own.as_str());
            let (option_id, disabled, control) = (part_id(&id, format!("-option-{own}")), option.disabled, option_control(&option, chosen));
            let (owner, (content, record)) = content_owned(option_id.is_dynamic(), || {
                let owner = Owner::current().expect("a row of <For> has an owner");
                build_first(owner, || option_content(&option, chosen))
            });
            let on_click = {
                let (press, own) = (press.clone(), own.clone());
                move |_| press(&own)
            };
            let look = OPTION_LOOKS[usize::from(chosen)].clone();
            let node = create(Pressable, move |p| {
                p.id(option_id).disabled(disabled).rovingGroup(true).control(control).onClick(on_click).style(look).children(move || content)
            });
            built.built_kept(own, owner, node.keys()[0], (option, chosen), record);
            node
        })
    })
}

fn option_control(option: &ComboboxOption, chosen: bool) -> ControlProps {
    ControlProps::new("option").label(option.label.clone()).selected(chosen)
}

/// What an option shows: its label, then a check while it is chosen.
fn option_content(option: &ComboboxOption, chosen: bool) -> Node {
    let color = if option.disabled { "var(--disabled-foreground)" } else { "var(--foreground)" };
    let label = option.label.clone();
    let text = create(Text, move |p| p.color(color).children(move || label));
    let check = chosen.then(|| create(Icon, |p| p.name("check").size(14)));
    (text, check).into_node()
}

/// An option's look, not chosen and chosen: one each, which every such option holds.
static OPTION_LOOKS: LazyLock<[Style; 2]> = LazyLock::new(|| {
    [false, true].map(|chosen| {
        Style::new()
            .with(StyleKey::MinHeight, 32)
            .with(StyleKey::Padding, sides(None, Some(8.0), None, Some(8.0)))
            .with(StyleKey::Direction, "row")
            .with(StyleKey::Align, "center")
            .with(StyleKey::Justify, "between")
            .with(StyleKey::Radius, tokens::RADIUS_SM)
            .with(StyleKey::Background, if chosen { StyleValue::from(ThemeColor::Muted) } else { StyleValue::from("#00000000") })
            .with(StyleKey::Hover, Style::new().with(StyleKey::Background, ThemeColor::Muted))
            .with(StyleKey::Focus, Style::new().with(StyleKey::Background, ThemeColor::Muted))
    })
});

#[cfg(test)]
mod tests {
    use super::super::popover::testing::{fire, follows, shows};
    use crate::prelude::*;
    use crate::testing::Headless;
    use serde_json::json;
    use std::cell::RefCell;
    use std::rc::Rc;
    use tarve_native::host::Command;

    #[test]
    fn it_filters_chooses_closes_and_gives_focus_back() {
        let log = Rc::new(RefCell::new(Vec::new()));
        let heard = log.clone();
        let mut app = Headless::new(
            move || {
                let (open, query, value) = (signal(false), signal(String::new()), signal(String::new()));
                let opened = heard.clone();
                view! {
                    <Combobox id="c" open={open} query={query} value={value}
                        options={[{ value: "apple", label: "Apple" }, { value: "pear", label: "Pear", keywords: ["fruit"] }, { value: "fig", label: "Fig", disabled: true }]}
                        onOpenChange={move |next| { opened.borrow_mut().push(format!("open {next}")); open.set(next); }}
                        onQueryChange={move |next| query.set(next)}
                        onValueChange={move |next: String| { heard.borrow_mut().push(next.clone()); value.set(next); }} />
                }
            },
            None,
        );
        let trigger = app.node("c-trigger").unwrap();
        assert_eq!(trigger.extra().control.as_ref().unwrap().label, "Select an option");
        fire(&mut app, "c-trigger", "onKeyDown", &[json!("Home")]);
        assert!(shows(&mut app, "c-content") && shows(&mut app, "c-option-apple"));
        fire(&mut app, "c-input", "onChange", &[json!("FRUIT")]);
        assert!(shows(&mut app, "c-option-pear") && !shows(&mut app, "c-option-apple"));
        app.commands();
        fire(&mut app, "c-option-pear", "onClick", &[]);
        let commands = app.commands();
        assert!(commands.iter().any(|command| matches!(command, Command::Focus { id, .. } if id == "c-trigger")), "{commands:?}");
        assert!(!shows(&mut app, "c-content"));
        assert_eq!(*log.borrow(), ["open true", "pear", "open false"]);
        assert_eq!(app.node("c-trigger").unwrap().extra().control.as_ref().unwrap().label, "Pear");
        fire(&mut app, "c-trigger", "onClick", &[]);
        fire(&mut app, "c-input", "onChange", &[json!("zz")]);
        assert!(shows(&mut app, "c-empty"));
        fire(&mut app, "c", "onEscape", &[]);
        assert!(!shows(&mut app, "c-content"));
    }

    #[test]
    fn its_props_follow_their_signals() {
        follows("A".to_string(), "B".to_string(), |text| view! { <Combobox id="c" open={true} placeholder={text} options={[{ value: "a", label: "A" }]} /> });
        follows("A".to_string(), "B".to_string(), |text| view! { <Combobox id="c" open={true} searchPlaceholder={text} options={[{ value: "a", label: "A" }]} /> });
        follows("A".to_string(), "B".to_string(), |text| view! { <Combobox id="c" open={true} emptyText={text} /> });
        follows(false, true, |disabled| view! { <Combobox id="c" open={true} disabled={disabled} options={[{ value: "a", label: "A" }]} /> });
        let options = |more: bool| {
            let mut options = vec![ComboboxOption::new("a", if more { "Apple" } else { "A" }), ComboboxOption::new("b", "B")];
            options[1].disabled = more;
            options
        };
        follows(false, true, move |more: Prop<bool>| view! { <Combobox id="c" open={true} value="a" options={move || options(more.get())} /> });
        follows(String::new(), "a".to_string(), |query| view! { <Combobox id="c" open={true} query={query} options={[{ value: "a", label: "A" }, { value: "ab", label: "AB" }, { value: "b", label: "B" }]} /> });
    }

    #[test]
    fn its_id_follows_its_signal() {
        follows("c".to_string(), "k".to_string(), |id| view! { <Combobox id={id} open={true} options={[{ value: "a", label: "A" }]} /> });
        follows("c".to_string(), "k".to_string(), |id| view! { <Combobox id={id} open={true} /> });
    }

    #[test]
    fn an_options_id_follows_the_id_after_the_option_changed() {
        let (id, options) = (signal(String::from("c")), signal(vec![ComboboxOption::new("a", "A"), ComboboxOption::new("b", "B")]));
        let mut app = Headless::new(move || view! { <Combobox id={move || id.get()} open={true} options={options} /> }, None);
        options.set(vec![ComboboxOption::new("a", "A!"), ComboboxOption::new("b", "B")]);
        app.advance(std::time::Duration::ZERO);
        id.set(String::from("k"));
        app.advance(std::time::Duration::ZERO);
        assert!(shows(&mut app, "k-option-a") && shows(&mut app, "k-option-b") && !shows(&mut app, "c-option-a"));
    }

    #[test]
    fn a_label_changed_under_its_value_keeps_its_nodes() {
        use super::super::popover::testing::relabel;
        let options = |label: &'static str| vec![ComboboxOption::new("a", label), ComboboxOption::new("b", "Beta")];
        relabel("Alpha", "Alpha 2", ("Alpha", "Alpha 2"), move |label: Prop<&'static str>| view! { <Combobox id="c" open={true} options={move || options(label.get())} /> });
        // Chosen, its check stays beside it.
        relabel("Alpha", "Alpha 2", ("Beta", "Beta"), move |label: Prop<&'static str>| view! { <Combobox id="c" open={true} value="b" options={move || options(label.get())} /> });
    }

    #[test]
    #[should_panic(expected = "Combobox values must be unique")]
    fn values_must_be_unique() {
        Headless::new(|| view! { <Combobox open={true} options={[{ value: "a", label: "A" }, { value: "a", label: "B" }]} /> }, None);
    }

    #[test]
    fn its_style_props_follow_their_signals() {
        use super::super::popover::testing::pad;
        follows(pad(4.0), pad(5.0), |style: Prop<crate::style::Style>| {
            view! { <Combobox id="c" open={true} contentStyle={move || style.get()} options={[{ value: "a", label: "A" }]} /> }
        });
    }
}
