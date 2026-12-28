//! `<Select id value options placeholder disabled open onOpenChange onValueChange glass>`
//! (packages/core/src/select.ts): a trigger showing the chosen option's label that opens a list of
//! the options under it. The arrows, Home and End choose without opening it, typing chooses the
//! option it names, Escape and a press outside close it.
//!
//! The element is the box around the trigger (its `id` and `style`); its role and ARIA attributes
//! (and `disabled`) are the trigger's, the combobox a user reaches. Its other props, as in TSX, go
//! nowhere.
use super::glass::{self, Glass, Resolved};
use super::virtual_list::fill;
use super::{Column, Icon, Pressable, Row, Scroll, Text, View};
use crate::dom::attr::{AttrDef, AttrValue};
use crate::dom::kind::Kind;
use crate::dom::{self, D_PROPS, D_STYLE, El, Element, Key, Node};
use std::cell::RefCell;
use crate::elements::{CONTROL, ControlProps, ElementProps, tag};
use crate::event::TypeAhead;
use crate::props::{Callback, IntoProp, Prop, create};
use crate::reactive::{Computed, Owner, computed, effect, signal, untrack};
use crate::style::{Style, StyleKey, tokens};
use crate::surface::props;
use crate::view::follow;
use std::rc::Rc;
use std::sync::LazyLock;
use tarve_style::theme::ThemeColor;
use tarve_style::{Shared, Sides, StyleValue};

crate::options! {
    /// One option of a Select (`{ value: "a", label: "Apple", disabled: true }`).
    #[derive(Clone, Debug, PartialEq)]
    pub struct SelectOption {
        pub value: String,
        pub label: String,
        pub disabled: bool,
    }
}

impl SelectOption {
    pub fn new(value: impl Into<String>, label: impl Into<String>) -> Self {
        Self { value: value.into(), label: label.into(), disabled: false }
    }
}

/// What a Select's builder holds beside its element.
#[derive(Default)]
pub struct SelectState {
    value: Option<Prop<String>>,
    options: Option<Prop<Vec<SelectOption>>>,
    placeholder: Option<Prop<String>>,
    open: Option<Prop<bool>>,
    on_open_change: Option<Callback<bool>>,
    on_value_change: Option<Callback<String>>,
    glass: Option<Prop<Glass>>,
}

/// Whether the list shows: the box rises above its siblings (`zIndex`).
static EXPANDED: AttrDef = AttrDef { name: "expanded", apply: |_, _| {} };

fn look(el: &El) -> Style {
    let expanded = el.attr(EXPANDED.name).is_some_and(|value| value.as_bool());
    Style::new()
        .with(StyleKey::Direction, "column")
        .with(StyleKey::Position, "relative")
        .with(StyleKey::Width, 220)
        .with(StyleKey::Height, 38)
        .with(StyleKey::Shrink, 0)
        .with(StyleKey::ZIndex, if expanded { 100 } else { 0 })
}

tag!(SelectTag, "Select", Kind { defaults: Some(look), ..Kind::block("Select", "column") }, [OWN], state = SelectState, form_control);

pub type SelectProps = ElementProps<SelectTag>;

props! {
    impl ElementProps<SelectTag> => OWN {
        /// The chosen option's value.
        pub fn value(mut self, value: impl IntoProp<Prop<String>>) -> Self {
            self.state.value = Some(value.into_prop());
            self
        }

        /// The options (`[{ value, label, disabled }]`), their values unique.
        {list: SelectOption}
        pub fn options(mut self, options: impl IntoProp<Prop<Vec<SelectOption>>>) -> Self {
            self.state.options = Some(options.into_prop());
            self
        }

        /// What the trigger shows while no option is chosen ("Select an option").
        pub fn placeholder(mut self, placeholder: impl IntoProp<Prop<String>>) -> Self {
            self.state.placeholder = Some(placeholder.into_prop());
            self
        }

        /// Whether the list shows, when the app holds it (else the Select keeps it).
        pub fn open(mut self, open: impl IntoProp<Prop<bool>>) -> Self {
            self.state.open = Some(open.into_prop());
            self
        }

        pub fn onOpenChange(mut self, f: impl Fn(bool) + 'static) -> Self {
            self.state.on_open_change = Some(Callback::new(f));
            self
        }

        /// An option was chosen: its value.
        pub fn onValueChange(mut self, f: impl Fn(String) + 'static) -> Self {
            self.state.on_value_change = Some(Callback::new(f));
            self
        }

        /// A Liquid Glass capsule trigger and a glass list.
        [false, true, "regular", "clear", "tinted"]
        {object: glass::GlassOptions}
        pub fn glass(mut self, glass: impl IntoProp<Prop<Glass>>) -> Self {
            self.state.glass = Some(glass.into_prop());
            self
        }

        /// What it holds is its own: children go nowhere, as in TSX.
        pub fn children<V: crate::view::View>(self, _children: impl FnOnce() -> V) -> Self {
            self
        }
    }
}

/// The trigger's attributes a Select's element passes on (select.ts `accessibleProps`).
fn accessible(name: &str) -> bool {
    name == "role" || name == "aria" || name.starts_with("aria-") || name == "onAccessibleAction" || name == "disabled"
}

fn sides(left: f64, right: f64) -> StyleValue {
    StyleValue::Sides(Shared::new(Sides { left: Some(left.into()), right: Some(right.into()), ..Sides::default() }))
}

#[allow(non_snake_case)]
pub fn Select(props: SelectProps) -> Node {
    props.render(|root, state| {
        let SelectState { value, options, placeholder, open, on_open_change, on_value_change, glass } = state;
        let root_key = root.key();
        let disabled_now = dom::with(|dom| dom.get(root_key).is_some_and(El::is_disabled));
        let id = super::part_ids::own_id(root_key);
        let rtl = root.watched(|el| crate::state::direction(el.text_direction().as_deref()).is_rtl());
        // `disabled` is the trigger's once handed over: followed from there.
        let disabled: Rc<RefCell<Prop<bool>>> = Rc::new(RefCell::new(Prop::Static(disabled_now)));
        let options = options.unwrap_or(Prop::Static(Vec::new()));
        let options: Computed<Rc<Vec<SelectOption>>> = computed(move || {
            let options = options.get();
            let mut values: Vec<&str> = options.iter().map(|option| option.value.as_str()).collect();
            values.sort_unstable();
            values.dedup();
            assert!(values.len() == options.len(), "tarve: Select option values must be unique");
            Rc::new(options)
        });
        let value: Rc<dyn Fn() -> Option<String>> = match value {
            Some(value) => Rc::new(move || value.present()),
            None => Rc::new(|| None),
        };
        let placeholder = placeholder.map_or(Prop::Static("Select an option".to_string()), |placeholder| placeholder.with_default("Select an option".to_string()));
        let surface: Prop<Option<Resolved>> = match glass {
            Some(glass) => glass.with_default(Glass { options: None }).map(|glass| glass.resolve().map(|glass| Resolved { tint: None, ..glass })),
            None => Prop::Static(None),
        };

        let own_open = signal(false);
        let open: Rc<Option<Prop<bool>>> = Rc::new(open);
        // The app's `open` while it gives one (not left out), else the Select's own.
        let expanded = {
            let open = open.clone();
            move || match open.as_ref().as_ref().and_then(Prop::present) {
                Some(open) => open,
                None => own_open.get(),
            }
        };
        let set_open = {
            let open = open.clone();
            Rc::new(move |next: bool| {
                if untrack(|| open.as_ref().as_ref().and_then(Prop::present)).is_none() {
                    own_open.set(next);
                }
                if let Some(on_open_change) = &on_open_change {
                    on_open_change.call(next);
                }
            })
        };
        let on_value_change = Rc::new(on_value_change);
        let change = {
            let on_value_change = on_value_change.clone();
            move |next: String| {
                if let Some(on_value_change) = &*on_value_change {
                    on_value_change.call(next);
                }
            }
        };
        let selected_label = {
            let value = value.clone();
            move || {
                let value = value();
                options.with(|options| options.iter().find(|option| Some(&option.value) == value.as_ref()).map(|option| option.label.clone()))
                    .unwrap_or_else(|| placeholder.get())
            }
        };
        let is_selected = {
            let value = value.clone();
            move || {
                let value = value();
                options.with(|options| options.iter().any(|option| Some(&option.value) == value.as_ref()))
            }
        };
        let expanded_attr = expanded.clone();

        // The enabled option `direction` steps from the chosen one (wrapping), or an end of them.
        let step = {
            let value = value.clone();
            let change = change.clone();
            move |direction: Option<i64>, end: bool| {
                let next = untrack(|| {
                    let value = value();
                    options.with(|options| {
                        let enabled: Vec<&SelectOption> = options.iter().filter(|option| !option.disabled).collect();
                        if enabled.is_empty() {
                            return None;
                        }
                        let count = enabled.len() as i64;
                        let index = match direction {
                            None => if end { count - 1 } else { 0 },
                            Some(direction) => match enabled.iter().position(|option| Some(&option.value) == value.as_ref()) {
                                None => if direction > 0 { 0 } else { count - 1 },
                                Some(current) => (current as i64 + direction + count) % count,
                            },
                        };
                        Some(enabled[index as usize].value.clone())
                    })
                });
                if let Some(next) = next {
                    change(next);
                }
            }
        };
        let type_ahead = {
            let value = value.clone();
            let change = change.clone();
            move |event: TypeAhead| {
                let next = untrack(|| {
                    let value = value();
                    options.with(|options| {
                        let from = options.iter().position(|option| Some(&option.value) == value.as_ref());
                        let index = crate::typeahead::type_ahead_match(
                            &event.query,
                            options.len(),
                            |index| (!options[index].disabled).then(|| options[index].label.clone()),
                            from,
                        )?;
                        (Some(&options[index].value) != value.as_ref()).then(|| options[index].value.clone())
                    })
                });
                if let Some(next) = next {
                    change(next);
                }
            }
        };

        // What shows the glass (its label's weight and inks, the caret): built again if it changes.
        let label = {
            let selected_label = selected_label.clone();
            let is_selected = is_selected.clone();
            let expanded = expanded.clone();
            follow(surface.clone(), move |surface| {
                let (ink, soft, glassy) = (ink_of(&surface), soft_of(&surface), surface.is_some());
                let selected_label = selected_label.clone();
                let is_selected = is_selected.clone();
                let expanded = expanded.clone();
                let label_soft = soft.clone();
                let text = create(Text, move |p| {
                    let p = p.size(14);
                    let p = if glassy { p.weight(500) } else { p };
                    p.color(move || {
                        if is_selected() {
                            ink.clone()
                        } else if glassy {
                            label_soft.clone()
                        } else {
                            "var(--placeholder)".to_string()
                        }
                    })
                    .children(move || selected_label.clone())
                });
                let caret = create(Icon, move |p| {
                    p.name(move || if expanded() && glassy { "chevron-up" } else { "chevron-down" }.to_string()).size(14).color(soft)
                });
                (text, caret)
            })
        };
        let popup = {
            let expanded = expanded.clone();
            let set_open = set_open.clone();
            let id = id.clone();
            let surface = surface.clone();
            let rtl = rtl.clone();
            let disabled = disabled.clone();
            move || {
                let disabled = disabled.borrow().clone();
                if !expanded() || disabled.get() {
                    return None;
                }
                let (surface, listed, rtl) = (surface.get(), options.get(), rtl.get());
                let value = value.clone();
                let set_open = set_open.clone();
                let change = change.clone();
                let id = id.get();
                Some(untrack(move || popup(&id, listed, surface, value, set_open, change, pad(rtl))))
            }
        };

        let trigger = {
            let id = id.clone();
            let expanded_now = expanded.clone();
            let set_open = set_open.clone();
            create(Pressable, move |p| {
                let on_blur = set_open.clone();
                let on_click = set_open.clone();
                let on_key = set_open.clone();
                let selected_label = selected_label.clone();
                let expanded_control = expanded_now.clone();
                let p = p.id(id.map(|id| format!("{id}-trigger")))
                    .focusable(true)
                    .control(move || ControlProps::new("select").label(selected_label()).expanded(expanded_control()))
                    .onClick(move |_| on_click(!untrack(&expanded_now)))
                    .onBlur(move || on_blur(false))
                    .onKeyDown(move |key: String| match key.as_str() {
                        "ArrowDown" => step(Some(1), false),
                        "ArrowUp" => step(Some(-1), false),
                        "Home" => step(None, false),
                        "End" => step(None, true),
                        "Escape" => on_key(false),
                        _ => {}
                    })
                    .onTypeAhead(type_ahead);
                let p = match surface.zip(rtl) {
                    Prop::Static((surface, rtl)) => p.style(trigger_look(&surface, pad(rtl))),
                    Prop::Dynamic(read) => p.style(move || {
                        let (surface, rtl) = read();
                        trigger_look(&surface, pad(rtl))
                    }),
                };
                p.children(move || (label, popup))
            })
        };
        if let Some(&trigger_key) = trigger.keys().first() {
            let dropped = dom::with(|dom| dom.hand_over(root_key, trigger_key, accessible));
            drop(dropped);
            *disabled.borrow_mut() = dom::watched(trigger_key, El::is_disabled);
        }
        // After the hand-over, which leaves the element only what it keeps of its own.
        root.attr_marking(&EXPANDED, Prop::Dynamic(Rc::new(expanded_attr)), D_STYLE);
        root.children(trigger);
        root.into_node()
    })
}

/// Label and caret padding, the caret on the trailing side.
fn pad(rtl: bool) -> impl Fn(f64, f64) -> StyleValue + Copy {
    move |label: f64, caret: f64| if rtl { sides(caret, label) } else { sides(label, caret) }
}

fn ink_of(surface: &Option<Resolved>) -> String {
    surface.as_ref().map_or_else(|| "var(--foreground)".to_string(), |surface| glass::ink(surface).to_string())
}

fn soft_of(surface: &Option<Resolved>) -> String {
    surface.as_ref().map_or_else(|| "var(--muted-foreground)".to_string(), |surface| glass::wash(surface, 55.0))
}

/// The trigger's look, glass or plain.
fn trigger_look(surface: &Option<Resolved>, pad: impl Fn(f64, f64) -> StyleValue) -> Style {
    match surface {
        Some(surface) => glass::control_with(surface, 19.0, true, false)
            .with(StyleKey::Width, "100%")
            .with(StyleKey::Height, 38)
            .with(StyleKey::Direction, "row")
            .with(StyleKey::Align, "center")
            .with(StyleKey::Justify, "between")
            .with(StyleKey::Padding, pad(16.0, 12.0))
            .with(StyleKey::Disabled, Style::new().with(StyleKey::Opacity, 0.45)),
        None => Style::new()
            .with(StyleKey::Width, "100%")
            .with(StyleKey::Height, 38)
            .with(StyleKey::Direction, "row")
            .with(StyleKey::Align, "center")
            .with(StyleKey::Justify, "between")
            .with(StyleKey::Padding, pad(12.0, 10.0))
            .with(StyleKey::Background, ThemeColor::Input)
            .with(StyleKey::BorderWidth, 1)
            .with(StyleKey::BorderColor, ThemeColor::Border)
            .with(StyleKey::Radius, tokens::RADIUS_SM)
            .with(StyleKey::Hover, Style::new().with(StyleKey::BorderColor, ThemeColor::MutedForeground))
            .with(
                StyleKey::Disabled,
                Style::new().with(StyleKey::Background, ThemeColor::Disabled).with(StyleKey::Foreground, ThemeColor::DisabledForeground),
            ),
    }
}

/// The list of options, below the trigger in a portal.
fn popup(
    id: &str,
    options: Rc<Vec<SelectOption>>,
    surface: Option<Resolved>,
    value: Rc<dyn Fn() -> Option<String>>,
    set_open: Rc<dyn Fn(bool)>,
    change: impl Fn(String) + Clone + 'static,
    pad: impl Fn(f64, f64) -> StyleValue,
) -> Node {
    let ink = ink_of(&surface);
    let height = (options.len() as f64 * 34.0 + 8.0).clamp(40.0, 240.0);
    let style = match &surface {
        Some(surface) => glass::popup(surface, 18.0)
            .with(StyleKey::Position, "absolute")
            .with(StyleKey::Top, 44)
            .with(StyleKey::Left, 0)
            .with(StyleKey::Width, "100%")
            .with(StyleKey::Height, height)
            .with(StyleKey::Padding, 5)
            .with(StyleKey::Gap, 1)
            .with(StyleKey::PointerEvents, "block")
            .with(StyleKey::PositionTryFallbacks, "flip-block"),
        None => Style::new()
            .with(StyleKey::Position, "absolute")
            .with(StyleKey::Top, 42)
            .with(StyleKey::Left, 0)
            .with(StyleKey::Width, "100%")
            .with(StyleKey::Height, height)
            .with(StyleKey::Padding, 4)
            .with(StyleKey::Background, ThemeColor::Card)
            .with(StyleKey::BorderWidth, 1)
            .with(StyleKey::BorderColor, ThemeColor::Border)
            .with(StyleKey::Radius, tokens::RADIUS_MD)
            .with(StyleKey::PointerEvents, "block")
            .with(StyleKey::PositionTryFallbacks, "flip-block"),
    };
    let option_padding = pad(8.0, 12.0);
    // Every option's look, enabled and disabled, made once for the list.
    let looks = surface.as_ref().map(|surface| (glass_look(&option_padding, false), glass_look(&option_padding, true), glass_lens(surface)));
    // The check an option shows while it is chosen.
    let check: Rc<dyn Fn() -> Node> = {
        let (ink, glassy) = (ink.clone(), surface.is_some());
        Rc::new(move || {
            let ink = ink.clone();
            if glassy { create(Icon, move |p| p.name("check").size(14).strokeWidth(2.5).color(ink)) } else { create(Icon, move |p| p.name("check").size(14).color(ink)) }
        })
    };
    let owner = Owner::current().expect("a Select's popup has an owner");
    // Each option's element and the place of its check, with whether it shows it: one effect brings
    // the options whose being chosen changed up to date.
    let mut marks: Vec<(Key, Key, bool)> = Vec::with_capacity(options.len());
    let shown_value = untrack(|| value());
    let items: Vec<Node> = options
        .iter()
        .map(|option| {
            let option_id = format!("{id}-option-{}", option.value);
            let chosen = shown_value.as_deref() == Some(option.value.as_str());
            let choose = {
                let set_open = set_open.clone();
                let change = change.clone();
                let next = option.value.clone();
                move |_| {
                    set_open(false);
                    change(next.clone());
                }
            };
            let holder = Element::fragment(None);
            let holder_key = holder.key();
            if chosen {
                let check = check.clone();
                fill(owner, holder_key, move || check());
            }
            let holder = holder.into_node();
            let node = match (&surface, &looks) {
                (Some(surface), Some((enabled, disabled, lens))) => {
                    let (look, lens) = if option.disabled { (disabled.clone(), None) } else { (enabled.clone(), Some(lens.clone())) };
                    glass_option(option, option_id, chosen, surface.clone(), ink.clone(), look, lens, holder, choose)
                }
                _ => plain_option(option, option_id, chosen, ink.clone(), holder, choose),
            };
            marks.push((node.keys()[0], holder_key, chosen));
            node
        })
        .collect();
    {
        let options = options.clone();
        effect(move || {
            let now = value();
            untrack(|| {
                for (option, (element, holder, shown)) in options.iter().zip(marks.iter_mut()) {
                    let chosen = now.as_deref() == Some(option.value.as_str());
                    if chosen == *shown {
                        continue;
                    }
                    *shown = chosen;
                    let element = *element;
                    dom::wrote(element, |dom| dom.set_attr(element, &CONTROL, AttrValue::shared(option_control(option, chosen)), D_PROPS));
                    let check = check.clone();
                    fill(owner, *holder, move || if chosen { check() } else { Node::default() });
                }
            });
        });
    }
    let close = set_open.clone();
    create(Scroll, move |p| {
        p.id(format!("{id}-popup"))
            .portal(true)
            .dismissOnOutside(true)
            .onOutsideClick(move || close(false))
            .style(style)
            .children(move || create(Column, move |p| p.gap(2).style(Style::new().with(StyleKey::Width, "100%")).children(move || items)))
    })
}

fn option_control(option: &SelectOption, chosen: bool) -> ControlProps {
    ControlProps::new("option").label(option.label.clone()).selected(chosen)
}

/// A plain option's look.
static PLAIN_LOOK: LazyLock<Style> = LazyLock::new(|| {
    Style::new()
        .with(StyleKey::MinHeight, 32)
        .with(StyleKey::Padding, StyleValue::Sides(Shared::new(Sides { left: Some(8.into()), right: Some(8.into()), ..Sides::default() })))
        .with(StyleKey::Radius, tokens::RADIUS_SM)
        .with(StyleKey::Direction, "row")
        .with(StyleKey::Align, "center")
        .with(StyleKey::Justify, "between")
        .with(StyleKey::Shrink, 0)
        .with(StyleKey::Hover, Style::new().with(StyleKey::Background, ThemeColor::Muted))
});

fn plain_option(
    option: &SelectOption,
    id: String,
    chosen: bool,
    ink: String,
    holder: Node,
    choose: impl FnMut(crate::event::PointerDetails) + 'static,
) -> Node {
    let (control, disabled, label) = (option_control(option, chosen), option.disabled, option.label.clone());
    create(Pressable, move |p| {
        let p = p.id(id);
        let p = if disabled { p.disabled(true) } else { p };
        p.focusable(false)
            .control(control)
            .onClick(choose)
            .style(PLAIN_LOOK.clone())
            .children(move || {
                create(Row, move |p| {
                    p.gap(8).children(move || {
                        let color = if disabled { "var(--disabled-foreground)".to_string() } else { ink };
                        let text = create(Text, move |p| p.color(color).children(move || label));
                        (text, holder)
                    })
                })
            })
    })
}

/// A glass option's look, at `padding`, enabled or disabled.
fn glass_look(padding: &StyleValue, disabled: bool) -> Style {
    let mut style = Style::new()
        .with(StyleKey::Position, "relative")
        .with(StyleKey::MinHeight, 30)
        .with(StyleKey::Padding, padding.clone())
        .with(StyleKey::Radius, 13)
        .with(StyleKey::Direction, "row")
        .with(StyleKey::Align, "center")
        .with(StyleKey::Gap, 6)
        .with(StyleKey::Shrink, 0)
        .with(StyleKey::Background, "#00000000")
        .with(StyleKey::Group, !disabled)
        .with(
            StyleKey::Transition,
            StyleValue::object([(
                "transform",
                StyleValue::object([("duration", StyleValue::from(420)), ("easing", StyleValue::from("spring"))]),
            )]),
        );
    if !disabled {
        style.set(StyleKey::Active, Style::new().with(StyleKey::Transform, "scale(0.97)"));
    }
    style
}

/// The lens an enabled glass option shows under the pointer.
fn glass_lens(surface: &Resolved) -> Style {
    glass::hover_lens(surface, 13.0, Some((glass::popup_veil(surface), glass::POPUP_BLUR)))
}

/// A glass option's check mark box.
static MARK_LOOK: LazyLock<Style> = LazyLock::new(|| {
    Style::new().with(StyleKey::Width, 16).with(StyleKey::Height, 16).with(StyleKey::Shrink, 0).with(StyleKey::Align, "center").with(StyleKey::Justify, "center")
});

#[allow(clippy::too_many_arguments)]
fn glass_option(
    option: &SelectOption,
    id: String,
    chosen: bool,
    surface: Resolved,
    ink: String,
    style: Style,
    lens: Option<Style>,
    holder: Node,
    choose: impl FnMut(crate::event::PointerDetails) + 'static,
) -> Node {
    let (control, disabled, label) = (option_control(option, chosen), option.disabled, option.label.clone());
    create(Pressable, move |p| {
        let p = p.id(id);
        let p = if disabled { p.disabled(true) } else { p };
        p.focusable(false).control(control).onClick(choose).style(style).children(move || {
            let lens = lens.map(|lens| create(View, move |p| p.style(lens)));
            let mark = create(View, move |p| p.style(MARK_LOOK.clone()).children(move || holder));
            let color = if disabled { glass::wash(&surface, 35.0) } else { ink };
            let text = create(Text, move |p| p.size(14).color(color).children(move || label));
            (lens, mark, text)
        })
    })
}
