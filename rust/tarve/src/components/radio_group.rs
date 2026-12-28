//! `<RadioGroup value options orientation disabled onValueChange>` (packages/core/src/controls.ts): a
//! column (a row when `horizontal`) of radios, the chosen one's ring thick; the arrows move between
//! them (a radiogroup), a press asks for an option's value. The parent holds the value. The element
//! is the group; `disabled` disables its radios, not it.
use super::checkbox::{prop_text, style_prop};
use super::tabs::{ItemKey, item_list, item_of, lookup};
use super::{Pressable, Text, View};
use crate::dom::attr::{AttrDef, AttrValue};
use crate::dom::kind::{Content, Kind};
use crate::dom::{D_STYLE, Dom, El, Node};
use crate::elements::attrs::take_disabled;
use crate::elements::{AriaOptions, CONTROL, ControlProps, ElementProps, tag};
use crate::object::{FromOptions, Member, OptionsInfo, key};
use crate::props::{Callback, IntoProp, Prop, create};
use crate::reactive::untrack;
use crate::style::{Style, StyleKey};
use crate::surface::{PropInfo, props};
use rustc_hash::FxHashMap;
use std::cell::RefCell;
use std::rc::Rc;
use std::sync::LazyLock;
use tarve_native::host::{Aria, AriaToken};
use tarve_style::theme::ThemeColor;

/// A radio of a RadioGroup (`{ value: "a", label: "A", disabled: true }`); its `id`, `role`,
/// `aria` and `aria-*` members (`"aria-describedby": "hint"`, written into `aria`) are the radio's.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct RadioOption {
    pub value: String,
    pub label: String,
    pub disabled: bool,
    /// The radio's node id.
    pub id: Option<String>,
    pub role: Option<String>,
    pub aria: Option<Aria>,
}

impl RadioOption {
    pub fn value(mut self, value: impl IntoProp<String>) -> Self {
        self.value = value.into_prop();
        self
    }

    pub fn label(mut self, label: impl IntoProp<String>) -> Self {
        self.label = label.into_prop();
        self
    }

    pub fn disabled(mut self, disabled: impl IntoProp<bool>) -> Self {
        self.disabled = disabled.into_prop();
        self
    }

    pub fn id(mut self, id: impl IntoProp<Option<String>>) -> Self {
        self.id = id.into_prop();
        self
    }

    pub fn role(mut self, role: impl IntoProp<Option<String>>) -> Self {
        self.role = role.into_prop();
        self
    }

    pub fn aria(mut self, aria: impl IntoProp<Option<Aria>>) -> Self {
        self.aria = aria.into_prop();
        self
    }

    /// `{ ...base }`: every member from `base`.
    pub fn spread(self, base: Self) -> Self {
        base
    }
}

/// How an `aria-*` member's value reads, by the type of the `aria` field it sets (aria.ts `read`;
/// elements/base.rs keeps the elements' own, private there).
trait ReadAria: Sized {
    fn read(value: &AttrValue) -> Self;
}

/// `value === true || value === "true"`.
fn flag(value: &AttrValue) -> bool {
    match value {
        AttrValue::Bool(flag) => *flag,
        AttrValue::Text(text) => text == "true",
        _ => false,
    }
}

impl ReadAria for Option<String> {
    fn read(value: &AttrValue) -> Self {
        Some(value.as_text().into_owned())
    }
}

impl ReadAria for bool {
    fn read(value: &AttrValue) -> Self {
        flag(value)
    }
}

impl ReadAria for Option<bool> {
    fn read(value: &AttrValue) -> Self {
        Some(flag(value))
    }
}

impl ReadAria for Option<AriaToken> {
    fn read(value: &AttrValue) -> Self {
        Some(match value {
            AttrValue::Bool(flag) => AriaToken::Flag(*flag),
            AttrValue::Text(text) if text == "true" => AriaToken::Flag(true),
            AttrValue::Text(text) if text == "false" => AriaToken::Flag(false),
            other => AriaToken::Name(other.as_text().into_owned()),
        })
    }
}

impl ReadAria for Option<f64> {
    fn read(value: &AttrValue) -> Self {
        match value {
            AttrValue::Bool(flag) => Some(if *flag { 1.0 } else { 0.0 }),
            other => other.as_number(),
        }
    }
}

impl ReadAria for Vec<String> {
    fn read(value: &AttrValue) -> Self {
        value.as_text().split_whitespace().map(str::to_string).collect()
    }
}

/// The `aria-*` members (jsx-runtime.ts `AriaAttributes`): each one's setter, its TSX name and the
/// field of the radio's `aria` it sets (the last written wins, as aria.ts `setAria`).
macro_rules! aria_members {
    ($($method:ident $tsx:literal => $field:ident;)*) => {
        #[allow(non_snake_case)]
        impl RadioOption {
            $(
                #[doc = concat!("`", $tsx, "`: the radio's.")]
                pub fn $method(mut self, value: impl Into<AttrValue>) -> Self {
                    self.aria.get_or_insert_with(Aria::default).$field = ReadAria::read(&value.into());
                    self
                }
            )*
        }

        impl OptionsInfo for RadioOption {
            const MEMBERS: &'static [PropInfo] = &[
                PropInfo { name: "value", values: &[], members: &[] },
                PropInfo { name: "label", values: &[], members: &[] },
                PropInfo { name: "disabled", values: &[], members: &[] },
                PropInfo { name: "id", values: &[], members: &[] },
                PropInfo { name: "role", values: &[], members: &[] },
                PropInfo { name: "aria", values: &[], members: <AriaOptions as OptionsInfo>::MEMBERS },
                $(PropInfo { name: $tsx, values: &[], members: &[] },)*
            ];
        }
    };
}

aria_members! {
    ariaLabel "aria-label" => label;
    ariaDescription "aria-description" => description;
    ariaRoledescription "aria-roledescription" => role_description;
    ariaKeyshortcuts "aria-keyshortcuts" => key_shortcuts;
    ariaPlaceholder "aria-placeholder" => placeholder;
    ariaValuetext "aria-valuetext" => value_text;
    ariaLive "aria-live" => live;
    ariaRelevant "aria-relevant" => relevant;
    ariaOrientation "aria-orientation" => orientation;
    ariaSort "aria-sort" => sort;
    ariaChecked "aria-checked" => checked;
    ariaPressed "aria-pressed" => pressed;
    ariaCurrent "aria-current" => current;
    ariaInvalid "aria-invalid" => invalid;
    ariaHaspopup "aria-haspopup" => has_popup;
    ariaSelected "aria-selected" => selected;
    ariaExpanded "aria-expanded" => expanded;
    ariaBusy "aria-busy" => busy;
    ariaRequired "aria-required" => required;
    ariaReadonly "aria-readonly" => read_only;
    ariaDisabled "aria-disabled" => disabled;
    ariaHidden "aria-hidden" => hidden;
    ariaModal "aria-modal" => modal;
    ariaMultiselectable "aria-multiselectable" => multiselectable;
    ariaMultiline "aria-multiline" => multiline;
    ariaAtomic "aria-atomic" => atomic;
    ariaLevel "aria-level" => level;
    ariaPosinset "aria-posinset" => pos_in_set;
    ariaSetsize "aria-setsize" => set_size;
    ariaRowindex "aria-rowindex" => row_index;
    ariaColindex "aria-colindex" => col_index;
    ariaRowcount "aria-rowcount" => row_count;
    ariaColcount "aria-colcount" => col_count;
    ariaRowspan "aria-rowspan" => row_span;
    ariaColspan "aria-colspan" => col_span;
    ariaValuenow "aria-valuenow" => value_now;
    ariaValuemin "aria-valuemin" => value_min;
    ariaValuemax "aria-valuemax" => value_max;
    ariaLabelledby "aria-labelledby" => labelled_by;
    ariaDescribedby "aria-describedby" => described_by;
    ariaControls "aria-controls" => controls;
    ariaOwns "aria-owns" => owns;
    ariaFlowto "aria-flowto" => flow_to;
    ariaDetails "aria-details" => details;
    ariaErrormessage "aria-errormessage" => error_message;
    ariaActivedescendant "aria-activedescendant" => active_descendant;
}

impl IntoProp<Prop<RadioOption>> for RadioOption {
    fn into_prop(self) -> Prop<RadioOption> {
        Prop::Static(self)
    }
}

impl crate::props::StandIn for RadioOption {
    fn stand_in() -> Self {
        Self::default()
    }
}

impl FromOptions for RadioOption {
    type Options = Self;
    fn from_options(options: Self) -> Self {
        options
    }
}

/// `aria: { … }`, an object literal.
impl Member<{ key("aria") }> for RadioOption {
    type Value = Option<Aria>;
    type Output = Self;
    fn member(mut self, value: Option<Aria>) -> Self {
        self.aria = value;
        self
    }
}

/// What a RadioGroup's builder holds beside its element.
#[derive(Default)]
pub struct RadioGroupState {
    value: Option<Prop<String>>,
    options: Option<Prop<Vec<RadioOption>>>,
    orientation: Option<Prop<String>>,
    on_value_change: Option<Callback<String>>,
}

static ORIENTATION: AttrDef = AttrDef { name: "orientation", apply: |_, _| {} };

fn horizontal(el: &El) -> bool {
    el.attr(ORIENTATION.name).is_some_and(|value| value.as_text() == "horizontal")
}

static ROW: LazyLock<Style> =
    LazyLock::new(|| Style::new().with(StyleKey::Direction, "row").with(StyleKey::Align, "center").with(StyleKey::Gap, 8));
static COLUMN: LazyLock<Style> = LazyLock::new(|| Style::new().with(StyleKey::Direction, "column").with(StyleKey::Gap, 8));

fn look(el: &El) -> Style {
    if horizontal(el) { ROW.clone() } else { COLUMN.clone() }
}

fn resolve(_: &Dom, el: &El) -> (&'static str, Content) {
    (if horizontal(el) { "row" } else { "column" }, Content::Block)
}

static RADIO: LazyLock<Style> = LazyLock::new(|| {
    Style::new().with(StyleKey::Direction, "row").with(StyleKey::Align, "center").with(StyleKey::Gap, 9).with(StyleKey::MinHeight, 28)
});

fn ring(selected: bool) -> Style {
    Style::new()
        .with(StyleKey::Width, 18)
        .with(StyleKey::Height, 18)
        .with(StyleKey::Shrink, 0)
        .with(StyleKey::Radius, 9)
        .with(StyleKey::BorderWidth, if selected { 5 } else { 1 })
        .with(StyleKey::BorderColor, if selected { ThemeColor::Primary } else { ThemeColor::Border })
        .with(StyleKey::Background, ThemeColor::Input)
}

static SELECTED: LazyLock<Style> = LazyLock::new(|| ring(true));
static IDLE: LazyLock<Style> = LazyLock::new(|| ring(false));

tag!(
    RadioGroupTag,
    "RadioGroup",
    Kind { defaults: Some(look), resolve: Some(resolve), ..Kind::block("RadioGroup", "column") },
    [OWN],
    state = RadioGroupState,
    form_control
);

pub type RadioGroupProps = ElementProps<RadioGroupTag>;

props! {
    impl ElementProps<RadioGroupTag> => OWN {
        /// The chosen option's value.
        pub fn value(mut self, value: impl IntoProp<Prop<String>>) -> Self {
            self.state.value = Some(value.into_prop());
            self
        }

        /// The radios (`[{ value, label, disabled, id, role, aria, "aria-*" }]`).
        {list: RadioOption}
        pub fn options(mut self, options: impl IntoProp<Prop<Vec<RadioOption>>>) -> Self {
            self.state.options = Some(options.into_prop());
            self
        }

        /// A column of radios (`vertical`, by default) or a row.
        ["horizontal", "vertical"]
        pub fn orientation(mut self, orientation: impl IntoProp<Prop<String>>) -> Self {
            let orientation = orientation.into_prop();
            self.element().attr_marking(&ORIENTATION, orientation.clone(), D_STYLE);
            self.state.orientation = Some(orientation);
            self
        }

        /// A press on a radio: its option's value.
        pub fn onValueChange(mut self, f: impl Fn(String) + 'static) -> Self {
            self.state.on_value_change = Some(Callback::new(f));
            self
        }

        /// What it holds is its own: children go nowhere, as in TSX.
        pub fn children<V: crate::view::View>(self, _children: impl FnOnce() -> V) -> Self {
            self
        }
    }
}

/// What a radio's node is made with: its id, role and ARIA. One that changes is another radio.
type Identity = (Option<String>, Option<String>, Option<Aria>);

fn identity(option: &RadioOption) -> Identity {
    (option.id.clone(), option.role.clone(), option.aria.clone())
}

#[allow(non_snake_case)]
pub fn RadioGroup(props: RadioGroupProps) -> Node {
    props.render(|root, state| {
        let RadioGroupState { value, options, orientation, on_value_change } = state;
        let value = Prop::given_or(value, String::new());
        let orientation = Prop::given_or(orientation, "vertical".to_string());
        // `disabled` is the radios', not the group's.
        let disabled = take_disabled(root.key());
        root.attr(&CONTROL, orientation.map(|orientation| AttrValue::shared(ControlProps::new("radiogroup").orientation(orientation))));
        match options {
            Some(Prop::Dynamic(read)) => {
                let list = lookup(item_list(Some(Prop::Dynamic(read))), |option: &RadioOption| option.value.as_str());
                // Each radio's identity, and how often it changed, by its key.
                let made: RefCell<FxHashMap<ItemKey, (Identity, u32)>> = RefCell::default();
                root.children(move || {
                    let options = list.get();
                    let mut made = made.borrow_mut();
                    made.retain(|key, _| options.get(key).is_some());
                    let radios: Vec<Node> = options
                        .items
                        .iter()
                        .zip(&options.keys)
                        .map(|(option, key)| {
                            let now = identity(option);
                            let generation = match made.get_mut(key) {
                                Some((was, generation)) => {
                                    if *was != now {
                                        *was = now;
                                        *generation += 1;
                                    }
                                    *generation
                                }
                                None => {
                                    made.insert(key.clone(), (now, 0));
                                    0
                                }
                            };
                            let own = key.clone();
                            let source = move || {
                                let item = item_of(list, own);
                                Prop::Dynamic(Rc::new(move || item.get().unwrap_or_default()))
                            };
                            untrack(|| radio(option, key.1, generation, source, &disabled, &value, &on_value_change))
                        })
                        .collect();
                    radios
                });
            }
            options => {
                let options = options.map_or_else(Vec::new, |options| options.get());
                let radios: Vec<Node> = options
                    .iter()
                    .map(|option| {
                        let fixed = option.clone();
                        radio(option, 0, 0, move || Prop::Static(fixed), &disabled, &value, &on_value_change)
                    })
                    .collect();
                root.children(radios);
            }
        }
        root.into_node()
    })
}

/// A radio of `option`, kept by its value, which `copy` of that value it is and `generation` while
/// its region runs again; its label and state follow the option `source` makes (with the radio).
fn radio(
    option: &RadioOption,
    copy: usize,
    generation: u32,
    source: impl FnOnce() -> Prop<RadioOption> + 'static,
    disabled: &Prop<bool>,
    value: &Prop<String>,
    on_value_change: &Option<Callback<String>>,
) -> Node {
    let RadioOption { value: own, id, role, aria, .. } = option.clone();
    let (disabled, value, on_value_change) = (disabled.clone(), value.clone(), on_value_change.clone());
    create(Pressable, move |p| {
        let p = p.key((own.clone(), copy, generation));
        let source = source();
        let label = source.clone().map(|option| option.label);
        let inactive = disabled.zip(source).map(|(disabled, option)| disabled || option.disabled);
        let selected = {
            let own = own.clone();
            value.map(move |value| value == own)
        };
        let p = match role {
            Some(role) => p.role(role),
            None => p,
        };
        let p = match aria {
            Some(aria) => p.aria(Prop::Static(aria)),
            None => p,
        };
        let p = match id {
            Some(id) => p.id(id),
            None => p,
        };
        let control = label.clone().zip(selected.clone()).map(|(label, selected)| ControlProps::new("radio").label(label).checked(selected));
        let ink = inactive.clone().map(|inactive| if inactive { "var(--disabled-foreground)" } else { "var(--foreground)" }.to_string());
        p.disabled(inactive)
            .control(control)
            .onClick(move |_| {
                if let Some(on_value_change) = &on_value_change {
                    on_value_change.call(own.clone());
                }
            })
            .style(RADIO.clone())
            .children(move || {
                let ring = create(View, move |p| p.style(style_prop(selected.map(|selected| if selected { SELECTED.clone() } else { IDLE.clone() }))));
                let text = create(Text, move |p| p.color(ink).children(move || prop_text(label)));
                (ring, text)
            })
    })
}

#[cfg(test)]
mod tests {
    use super::super::checkbox::tests::{find, follows};
    use super::RadioOption;
    use crate::prelude::*;
    use crate::testing::Headless;
    use tarve_native::host::{Click, Event};

    fn option(value: &str) -> RadioOption {
        RadioOption::default().value(value).label(value.to_uppercase())
    }

    #[test]
    fn value_and_each_member_of_its_options_follow_their_props() {
        let two = || vec![option("a"), option("b")];
        follows(String::from("a"), String::from("b"), move |value: Prop<String>| view! { <RadioGroup value={value} options={two()} /> });
        follows(false, true, move |disabled: Prop<bool>| view! { <RadioGroup value="a" options={two()} disabled={disabled} /> });
        let changed = [
            vec![option("a"), option("b").label("Bee")],
            vec![option("a"), option("b").disabled(true)],
            vec![option("a"), option("b").id("radio-b")],
            vec![option("a"), option("b").role("option")],
            vec![option("a"), option("b").ariaDescribedby("hint").ariaPosinset(2)],
            vec![option("b"), option("c")],
        ];
        for options in changed {
            follows(two(), options, |options: Prop<Vec<RadioOption>>| view! { <RadioGroup value="b" options={options} /> });
        }
    }

    #[test]
    fn its_aria_members_are_the_radios() {
        let mut app = Headless::new(
            || view! { <RadioGroup value="a" options={[{ value: "a", label: "A", id: "ra", "aria-describedby": "hint", "aria-setsize": 2, "aria-hidden": true }]} /> },
            None,
        );
        let document = app.document();
        let aria = &find(&document["root"], "ra").unwrap()["aria"];
        assert_eq!(aria["describedBy"], serde_json::json!(["hint"]));
        assert_eq!(aria["setSize"], 2.0);
        assert_eq!(aria["hidden"], true);
    }

    #[test]
    fn an_arrow_chooses_the_next_radio_through_the_click_native_sends() {
        let mut app = Headless::new(
            || {
                let choice = signal(String::from("a"));
                view! { <RadioGroup id="rg" value={move || choice.get()} onValueChange={move |next| choice.set(next)} options={[{ value: "a", label: "A", id: "ra" }, { value: "b", label: "B", id: "rb" }]} /> }
            },
            None,
        );
        // Native moves the focus along the radiogroup and clicks the radio it reaches.
        app.send(Event::Click(Click::of("rb")), false);
        let document = app.document();
        assert_eq!(find(&document["root"], "ra").unwrap()["control"]["checked"], false);
        assert_eq!(find(&document["root"], "rb").unwrap()["control"]["checked"], true);
    }

    #[test]
    fn a_press_asks_for_its_option_and_the_ring_follows_the_value() {
        let mut app = Headless::new(
            || {
                let choice = signal(String::from("a"));
                view! { <RadioGroup id="rg" value={move || choice.get()} onValueChange={move |next| choice.set(next)} options={[{ value: "a", label: "A" }, { value: "b", label: "B", id: "radio-b" }]} /> }
            },
            None,
        );
        let group = |app: &mut Headless| find(&app.document()["root"], "rg").unwrap().clone();
        let first = group(&mut app);
        assert_eq!(first["kind"], "column");
        assert_eq!(first["control"]["role"], "radiogroup");
        assert_eq!(first["children"][0]["control"]["checked"], true);
        assert_eq!(first["children"][1]["id"], "radio-b");
        app.fire(&[0, 1], "onClick", &[]).unwrap();
        let second = group(&mut app);
        assert_eq!(second["children"][0]["control"]["checked"], false);
        assert_eq!(second["children"][1]["control"]["checked"], true);
        assert_eq!(second["children"][1]["children"][0]["style"]["borderWidth"], 5);
    }

    #[test]
    fn disabled_reaches_its_radios_not_the_group_and_horizontal_is_a_row() {
        let mut app = Headless::new(
            || view! { <RadioGroup id="rg" value="a" disabled orientation="horizontal" options={[{ value: "a", label: "A" }, { value: "b", label: "B" }]} /> },
            None,
        );
        let document = app.document();
        let group = find(&document["root"], "rg").unwrap();
        assert_eq!(group["kind"], "row");
        assert_ne!(group["disabled"], true);
        assert_eq!(group["children"][0]["disabled"], true);
        assert_eq!(group["children"][1]["disabled"], true);
    }

    /// TSX keeps options of one value apart by their order: each radio shows its own label, and a
    /// change reaches the copy it is made to; both are checked while the value is theirs.
    #[test]
    fn options_of_one_value_show_their_own() {
        let options = signal(vec![option("a").label("One"), option("a").label("Two"), option("b")]);
        let mut app = Headless::new(move || view! { <RadioGroup id="rg" value="a" options={move || options.get()} /> }, None);
        let radios = |app: &mut Headless| {
            let group = find(&app.document()["root"], "rg").unwrap().clone();
            group["children"].as_array().unwrap().iter().map(|radio| (radio["control"]["label"].as_str().unwrap().to_string(), radio["control"]["checked"] == true)).collect::<Vec<_>>()
        };
        let pair = |label: &str, checked: bool| (label.to_string(), checked);
        assert_eq!(radios(&mut app), [pair("One", true), pair("Two", true), pair("B", false)]);
        options.update(|options| options[1].label = "Deux".into());
        app.advance(std::time::Duration::ZERO);
        assert_eq!(radios(&mut app), [pair("One", true), pair("Deux", true), pair("B", false)]);
    }
}
