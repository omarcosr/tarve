//! The props every element-backed tag takes beside `COMMON`'s (jsx-runtime.ts `BaseProps`): the
//! `aria-*` attributes, `role` and `aria` (reconciler/aria.ts), `ref`, `control`, motion, and the
//! node flags of boxes (`portal`, `modal`, `dismissOnOutside`, …). Each is an attribute written
//! into its native node; structured ones (`control={{ … }}`) are `AttrValue::shared`.
use super::{ElementProps, Tag};
use crate::dom::attr::{AttrDef, AttrValue};
use crate::dom::{Dom, El, Key};
use crate::event::{Highlight, ON_HIGHLIGHT, ON_PASTE, Paste};
use crate::props::{IntoProp, Prop};
use crate::refs::IntoRef;
use crate::style::{Style, StyleKey, StyleValue};
use crate::surface::props;
use std::borrow::Cow;
use tarve_native::host::{
    self, AccessibleNode, Aria, AriaToken, ClientKeys, ClientLine, ClientRect, ClientSelection,
    Control, DropEffect, MotionWait, Node as NativeNode, TextClient, TextHighlight,
    TextHighlightRange,
};
use tarve_style::Shared;

fn aria(node: &mut NativeNode) -> &mut Aria {
    node.extra_mut().aria.get_or_insert_with(Default::default)
}

/// How an `aria-*` attribute's value reads, by the type of the field it sets (aria.ts `read`).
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
        value
            .as_text()
            .split_whitespace()
            .map(str::to_string)
            .collect()
    }
}

/// The `aria-*` attributes: each one's setter, TSX name and the field of `aria` it sets.
macro_rules! aria_attributes {
    ($($method:ident $tsx:literal => $field:ident $([$($value:literal),*])?;)*) => {
        #[allow(non_upper_case_globals)]
        mod defs {
            use super::*;
            $(pub(super) static $method: AttrDef = AttrDef { name: $tsx, apply: |value, node| aria(node).$field = ReadAria::read(value) };)*
        }

        props! {
            impl ElementProps<T> where [T: Tag] => ARIA {
                $(
                    $([$($value),*])?
                    @ $tsx
                    pub fn $method(self, value: impl IntoProp<Prop<AttrValue>>) -> Self {
                        self.element().attr(&defs::$method, value.into_prop());
                        self
                    }
                )*
            }
        }
    };
}

aria_attributes! {
    aria_label "aria-label" => label;
    aria_description "aria-description" => description;
    aria_roledescription "aria-roledescription" => role_description;
    aria_keyshortcuts "aria-keyshortcuts" => key_shortcuts;
    aria_placeholder "aria-placeholder" => placeholder;
    aria_valuetext "aria-valuetext" => value_text;
    aria_live "aria-live" => live ["off", "polite", "assertive"];
    aria_relevant "aria-relevant" => relevant;
    aria_orientation "aria-orientation" => orientation ["horizontal", "vertical"];
    aria_sort "aria-sort" => sort ["ascending", "descending", "other", "none"];
    aria_checked "aria-checked" => checked [false, true, "false", "true", "mixed"];
    aria_pressed "aria-pressed" => pressed [false, true, "false", "true", "mixed"];
    aria_current "aria-current" => current [false, true, "false", "true", "page", "step", "location", "date", "time"];
    aria_invalid "aria-invalid" => invalid [false, true, "false", "true", "grammar", "spelling"];
    aria_haspopup "aria-haspopup" => has_popup [false, true, "false", "true", "menu", "listbox", "tree", "grid", "dialog"];
    aria_selected "aria-selected" => selected [false, true, "false", "true"];
    aria_expanded "aria-expanded" => expanded [false, true, "false", "true"];
    aria_busy "aria-busy" => busy [false, true, "false", "true"];
    aria_required "aria-required" => required [false, true, "false", "true"];
    aria_readonly "aria-readonly" => read_only [false, true, "false", "true"];
    aria_disabled "aria-disabled" => disabled [false, true, "false", "true"];
    aria_hidden "aria-hidden" => hidden [false, true, "false", "true"];
    aria_modal "aria-modal" => modal [false, true, "false", "true"];
    aria_multiselectable "aria-multiselectable" => multiselectable [false, true, "false", "true"];
    aria_multiline "aria-multiline" => multiline [false, true, "false", "true"];
    aria_atomic "aria-atomic" => atomic [false, true, "false", "true"];
    aria_level "aria-level" => level;
    aria_posinset "aria-posinset" => pos_in_set;
    aria_setsize "aria-setsize" => set_size;
    aria_rowindex "aria-rowindex" => row_index;
    aria_colindex "aria-colindex" => col_index;
    aria_rowcount "aria-rowcount" => row_count;
    aria_colcount "aria-colcount" => col_count;
    aria_rowspan "aria-rowspan" => row_span;
    aria_colspan "aria-colspan" => col_span;
    aria_valuenow "aria-valuenow" => value_now;
    aria_valuemin "aria-valuemin" => value_min;
    aria_valuemax "aria-valuemax" => value_max;
    aria_labelledby "aria-labelledby" => labelled_by;
    aria_describedby "aria-describedby" => described_by;
    aria_controls "aria-controls" => controls;
    aria_owns "aria-owns" => owns;
    aria_flowto "aria-flowto" => flow_to;
    aria_details "aria-details" => details;
    aria_errormessage "aria-errormessage" => error_message;
    aria_activedescendant "aria-activedescendant" => active_descendant;
    ariaLabel "ariaLabel" => label;
}

impl IntoProp<Option<AriaToken>> for bool {
    fn into_prop(self) -> Option<AriaToken> {
        Some(AriaToken::Flag(self))
    }
}

impl IntoProp<Option<AriaToken>> for &str {
    fn into_prop(self) -> Option<AriaToken> {
        Some(match self {
            "true" => AriaToken::Flag(true),
            "false" => AriaToken::Flag(false),
            name => AriaToken::Name(name.to_string()),
        })
    }
}

/// `aria={{ … }}`'s members, and those of each of its virtual nodes (`nodes: [{ id, x, … }]`,
/// which carry them flattened): one table for both.
macro_rules! aria_options {
    ($($field:ident: $type:ty as $tsx:ident,)*) => {
        crate::options! {
            /// `aria={{ label: "Close", expanded: true }}`: WAI-ARIA role, states, relations and live
            /// region, and the virtual accessible nodes of a custom-drawn node (native's `Aria`).
            #[derive(Clone, Debug, Default, PartialEq)]
            pub struct AriaOptions(Aria) {
                $($field: $type as $tsx,)*
                nodes: Vec<AccessibleNode> => AccessibleNodeOptions,
            }
        }

        crate::options! {
            /// One virtual accessible node of `aria`'s `nodes`: a part of what the node draws, in its
            /// border box, with its own role and states.
            #[derive(Clone, Debug, Default, PartialEq)]
            pub struct AccessibleNodeOptions(AccessibleNode) {
                id: String,
                value: Option<String>,
                x: f64,
                y: f64,
                width: f64,
                height: f64,
                children: Vec<AccessibleNode>,
                $(aria.$field: $type as $tsx,)*
            }
        }
    };
}

aria_options! {
    role: Option<String> as role,
    label: Option<String> as label,
    description: Option<String> as description,
    role_description: Option<String> as roleDescription,
    key_shortcuts: Option<String> as keyShortcuts,
    placeholder: Option<String> as placeholder,
    checked: Option<AriaToken> as checked,
    pressed: Option<AriaToken> as pressed,
    selected: Option<bool> as selected,
    expanded: Option<bool> as expanded,
    current: Option<AriaToken> as current,
    busy: bool as busy,
    invalid: Option<AriaToken> as invalid,
    required: bool as required,
    read_only: bool as readOnly,
    disabled: bool as disabled,
    hidden: bool as hidden,
    modal: bool as modal,
    multiselectable: bool as multiselectable,
    multiline: bool as multiline,
    orientation: Option<String> as orientation,
    has_popup: Option<AriaToken> as hasPopup,
    sort: Option<String> as sort,
    level: Option<f64> as level,
    pos_in_set: Option<f64> as posInSet,
    set_size: Option<f64> as setSize,
    row_index: Option<f64> as rowIndex,
    col_index: Option<f64> as colIndex,
    row_count: Option<f64> as rowCount,
    col_count: Option<f64> as colCount,
    row_span: Option<f64> as rowSpan,
    col_span: Option<f64> as colSpan,
    value_now: Option<f64> as valueNow,
    value_min: Option<f64> as valueMin,
    value_max: Option<f64> as valueMax,
    value_text: Option<String> as valueText,
    labelled_by: Vec<String> as labelledBy,
    described_by: Vec<String> as describedBy,
    controls: Vec<String> as controls,
    owns: Vec<String> as owns,
    flow_to: Vec<String> as flowTo,
    details: Vec<String> as details,
    error_message: Option<String> as errorMessage,
    active_descendant: Option<String> as activeDescendant,
    live: Option<String> as live,
    atomic: Option<bool> as atomic,
    relevant: Option<String> as relevant,
    actions: Vec<String> as actions,
}

/// `aria={{ … }}` over the node's `aria`: each field it sets wins (aria.ts `setAria`).
fn merge_aria(into: &mut Aria, from: &Aria) {
    let blank = Aria::default();
    macro_rules! fields {
        ($($field:ident),*) => {$(
            if from.$field != blank.$field {
                into.$field = from.$field.clone();
            }
        )*};
    }
    fields!(
        role,
        label,
        description,
        role_description,
        key_shortcuts,
        placeholder,
        checked,
        pressed,
        selected,
        expanded,
        current,
        busy,
        invalid,
        required,
        read_only,
        disabled,
        hidden,
        modal,
        multiselectable,
        multiline,
        orientation,
        has_popup,
        sort,
        level,
        pos_in_set,
        set_size,
        row_index,
        col_index,
        row_count,
        col_count,
        row_span,
        col_span,
        value_now,
        value_min,
        value_max,
        value_text,
        labelled_by,
        described_by,
        controls,
        owns,
        flow_to,
        details,
        error_message,
        active_descendant,
        live,
        atomic,
        relevant,
        actions,
        nodes
    );
}

crate::options! {
    /// A control's accessible role and state (`control={{ role: "switch", checked: true }}`): what
    /// native's `Control` is, with its decoder's defaults (`max` 100, `step` 1). Its texts take a
    /// literal without allocating and a `String` without copying it.
    #[derive(Clone, Debug, PartialEq)]
    pub struct ControlProps {
        pub role: Cow<'static, str>,
        pub label: Cow<'static, str>,
        pub checked: Option<bool>,
        pub selected: Option<bool>,
        pub expanded: Option<bool>,
        pub group: Cow<'static, str>,
        pub orientation: Cow<'static, str>,
        pub value: f64,
        pub min: f64,
        pub max: f64 = 100.0,
        pub step: f64 = 1.0,
        pub required: bool,
        pub description: Cow<'static, str>,
        pub sort_direction: Cow<'static, str> as sortDirection,
        pub multiselectable: bool,
    }
}

impl ControlProps {
    /// A control of `role`.
    pub fn new(role: impl Into<Cow<'static, str>>) -> Self {
        Self {
            role: role.into(),
            ..Self::default()
        }
    }

    pub(crate) fn native(&self) -> Control {
        Control {
            role: self.role.to_string(),
            label: self.label.to_string(),
            checked: self.checked,
            selected: self.selected,
            expanded: self.expanded,
            group: self.group.to_string(),
            orientation: self.orientation.to_string(),
            value: self.value,
            min: self.min,
            max: self.max,
            step: self.step,
            required: self.required,
            description: self.description.to_string(),
            sort_direction: self.sort_direction.to_string(),
            multiselectable: self.multiselectable,
        }
    }
}

crate::options! {
    /// `motionWait={{ key, properties }}`: one `onMotionSettled` once none of `properties` runs a
    /// transition.
    #[derive(Clone, Debug, PartialEq)]
    pub struct MotionWaitProps {
        pub key: u64,
        pub properties: Vec<String>,
    }
}

crate::options! {
    /// `motionFrom={{ opacity: 0 }}`, `<AnimatePresence exit enter>`: motion values (protocol
    /// `MotionValues`), each absent one not written.
    #[derive(Clone, Debug, PartialEq)]
    pub struct MotionFrom {
        pub width: Option<f64>,
        pub height: Option<f64>,
        pub top: Option<f64>,
        pub right: Option<f64>,
        pub bottom: Option<f64>,
        pub left: Option<f64>,
        pub opacity: Option<f64>,
        pub radius: Option<f64>,
        pub transform: Option<MotionTransform> => TransformOptions,
    }
}

/// The `transform` of motion values: Tarve's transform object (`{ scale: 0.9 }`) or CSS text
/// (`"scale(0.9)"`).
#[derive(Clone, Debug, PartialEq)]
pub enum MotionTransform {
    Parts(TransformOptions),
    Text(String),
}

impl crate::object::FromOptions for MotionTransform {
    type Options = TransformOptions;
    fn from_options(options: TransformOptions) -> Self {
        Self::Parts(options)
    }
}

impl IntoProp<Option<MotionTransform>> for &str {
    fn into_prop(self) -> Option<MotionTransform> {
        Some(MotionTransform::Text(self.to_string()))
    }
}

crate::options! {
    /// Tarve's paint-time transform (protocol `Transform`), each absent field not written.
    #[derive(Clone, Debug, PartialEq)]
    pub struct TransformOptions {
        pub x: Option<f64>,
        pub y: Option<f64>,
        pub x_percent: Option<f64> as xPercent,
        pub y_percent: Option<f64> as yPercent,
        pub scale: Option<f64>,
        pub scale_x: Option<f64> as scaleX,
        pub scale_y: Option<f64> as scaleY,
        pub rotate: Option<f64>,
        pub skew_x: Option<f64> as skewX,
        pub skew_y: Option<f64> as skewY,
        pub origin_x: Option<f64> as originX,
        pub origin_y: Option<f64> as originY,
    }
}

impl TransformOptions {
    fn style(&self) -> tarve_style::Transform {
        tarve_style::Transform {
            x: self.x,
            y: self.y,
            x_percent: self.x_percent,
            y_percent: self.y_percent,
            scale: self.scale,
            scale_x: self.scale_x,
            scale_y: self.scale_y,
            rotate: self.rotate,
            skew_x: self.skew_x,
            skew_y: self.skew_y,
            origin_x: self.origin_x,
            origin_y: self.origin_y,
        }
    }
}

impl MotionFrom {
    fn numbers(&self) -> [(&'static str, StyleKey, Option<f64>); 8] {
        [
            ("width", StyleKey::Width, self.width),
            ("height", StyleKey::Height, self.height),
            ("top", StyleKey::Top, self.top),
            ("right", StyleKey::Right, self.right),
            ("bottom", StyleKey::Bottom, self.bottom),
            ("left", StyleKey::Left, self.left),
            ("opacity", StyleKey::Opacity, self.opacity),
            ("radius", StyleKey::Radius, self.radius),
        ]
    }

    /// As native's node takes it (its `motionFrom`): a CSS transform text is not a transform object,
    /// which native rejects.
    pub(crate) fn native(&self) -> host::MotionFrom {
        let mut from = host::MotionFrom::default();
        for (name, _, value) in self.numbers() {
            if let Some(value) = value {
                from.set(name, value);
            }
        }
        from.transform = self.transform.as_ref().map(|transform| match transform {
            MotionTransform::Parts(parts) => host::MotionTransform::Fields(parts.style()),
            MotionTransform::Text(_) => host::MotionTransform::Other,
        });
        from
    }
}

/// The values as a style (`<AnimatePresence exit>`).
impl From<MotionFrom> for Style {
    fn from(from: MotionFrom) -> Self {
        let mut style = Style::new();
        for (_, key, value) in from.numbers() {
            if let Some(value) = value {
                style.set(key, value);
            }
        }
        match &from.transform {
            Some(MotionTransform::Parts(parts)) => style.set(
                StyleKey::Transform,
                StyleValue::Transform(Shared::new(parts.style())),
            ),
            Some(MotionTransform::Text(text)) => {
                style.set(StyleKey::Transform, StyleValue::from(text.as_str()))
            }
            None => {}
        }
        style
    }
}

crate::options! {
    /// `highlight={{ query: "tarve" }}`: matches of a query in its text, marked (native's
    /// `TextHighlight`).
    #[derive(Clone, Debug, Default, PartialEq)]
    pub struct HighlightOptions(TextHighlight) {
        query: String,
        ranges: Vec<TextHighlightRange> => HighlightRange,
        active_index: Option<usize> as activeIndex,
        case_sensitive: bool as caseSensitive,
        whole_word: bool as wholeWord,
        color: Option<String>,
        active_color: Option<String> as activeColor,
    }
}

crate::options! {
    /// One range of `highlight`'s `ranges`, in characters.
    #[derive(Clone, Debug, Default, PartialEq)]
    pub struct HighlightRange(TextHighlightRange) {
        start: usize,
        end: usize,
    }
}

crate::prop_value!(TextHighlight, Aria, TextClient);

impl IntoProp<Option<ClientKeys>> for &str {
    fn into_prop(self) -> Option<ClientKeys> {
        (self == "raw").then_some(ClientKeys::Raw)
    }
}

crate::options! {
    /// `textClient={{ multiline: true, value }}`: an editor the app draws (native's `TextClient`).
    #[derive(Clone, Debug, Default, PartialEq)]
    pub struct TextClientOptions(TextClient) {
        caret: Option<ClientRect> => ClientRectOptions,
        tab: bool,
        multiline: bool,
        read_only: bool as readOnly,
        value: Option<String>,
        value_offset: usize as valueOffset,
        document_length: Option<usize> as documentLength,
        selection: Option<ClientSelection> => ClientSelectionOptions,
        lines: Vec<Option<ClientLine>> => ClientLineOptions,
        keys: Option<ClientKeys>,
    }
}

crate::options! {
    /// `caret`: the caret's box in the node's border box, CSS px.
    #[derive(Clone, Debug, Default, PartialEq)]
    pub struct ClientRectOptions(ClientRect) {
        x: f64,
        y: f64,
        width: f64,
        height: f64,
    }
}

crate::options! {
    /// `selection`: where it started (`anchor`) and where its caret is (`focus`), UTF-16.
    #[derive(Clone, Debug, Default, PartialEq)]
    pub struct ClientSelectionOptions(ClientSelection) {
        anchor: usize,
        focus: usize,
    }
}

crate::options! {
    /// One of `lines`: the text layout a line of `value` is drawn from, at `x`, `y`.
    #[derive(Clone, Debug, Default, PartialEq)]
    pub struct ClientLineOptions(ClientLine) {
        layout: u32,
        x: f64,
        y: f64,
    }
}

/// Kinds that take keyboard focus as a box (`focusable`, `textClient`).
const FOCUS_TARGETS: [&str; 5] = ["view", "row", "column", "scroll", "surface"];

static ROLE: AttrDef = AttrDef {
    name: "role",
    apply: |value, node| aria(node).role = Some(value.as_text().into_owned()),
};
static ARIA: AttrDef = AttrDef {
    name: "aria",
    apply: |value, node| {
        if let Some(from) = value.get::<Aria>() {
            merge_aria(aria(node), from);
        }
    },
};
pub(crate) static CONTROL: AttrDef = AttrDef {
    name: "control",
    apply: |value, node| {
        if let Some(control) = value.get::<ControlProps>() {
            node.extra_mut().control = Some(Box::new(control.native()));
        }
    },
};
pub(crate) static ROVING_GROUP: AttrDef = AttrDef {
    name: "rovingGroup",
    apply: |_, _| {},
};
static HIGHLIGHT: AttrDef = AttrDef {
    name: "highlight",
    apply: |value, node| {
        node.extra_mut().highlight = value
            .get::<TextHighlight>()
            .map(|highlight| Box::new(highlight.clone()))
    },
};
static LAYOUT: AttrDef = AttrDef {
    name: "layout",
    apply: |value, node| node.extra_mut().layout = value.as_bool(),
};
pub(crate) static MOTION_FROM: AttrDef = AttrDef {
    name: "motionFrom",
    apply: |value, node| {
        if let Some(from) = value.get::<MotionFrom>() {
            node.extra_mut().motion_from = Some(Box::new(from.native()));
        }
    },
};
pub(crate) static MOTION_WAIT: AttrDef = AttrDef {
    name: "motionWait",
    apply: |value, node| {
        node.extra_mut().motion_wait = value.get::<MotionWaitProps>().map(|wait| {
            Box::new(MotionWait {
                key: wait.key,
                properties: wait.properties.clone(),
            })
        });
    },
};
pub(crate) static PORTAL: AttrDef = AttrDef {
    name: "portal",
    apply: |value, node| node.portal = value.as_bool(),
};
static MODAL: AttrDef = AttrDef {
    name: "modal",
    apply: |value, node| node.modal = value.as_bool(),
};
pub(crate) static DISMISS_ON_OUTSIDE: AttrDef = AttrDef {
    name: "dismissOnOutside",
    apply: |value, node| node.dismiss_on_outside = value.as_bool(),
};
static DATA_DROP_TARGET: AttrDef = AttrDef {
    name: "dataDropTarget",
    apply: |value, node| node.extra_mut().data_drop_target = value.as_bool(),
};
static DISABLE_AUTO_DIMMING: AttrDef = AttrDef {
    name: "disableAutoDimming",
    apply: |value, node| node.disable_auto_dimming = value.as_bool(),
};
static DROP_EFFECT: AttrDef = AttrDef {
    name: "dropEffect",
    apply: |value, node| {
        node.extra_mut().drop_effect = match value.as_text().as_ref() {
            "none" => Some(DropEffect::None),
            "copy" => Some(DropEffect::Copy),
            "move" => Some(DropEffect::Move),
            "link" => Some(DropEffect::Link),
            _ => None,
        }
    },
};
static TEXT_CLIENT: AttrDef = AttrDef {
    name: "textClient",
    apply: |value, node| {
        if let Some(client) = value.get::<TextClient>() {
            node.extra_mut().text_client = Some(Box::new(client.clone()));
            if FOCUS_TARGETS.contains(&node.kind_name()) {
                node.focus_target = true;
            }
        }
    },
};

/// Roles whose items move focus among themselves with the arrows (reconciler.ts `childGroup`).
const GROUP_ROLES: [&str; 6] = [
    "radiogroup",
    "tablist",
    "navigation",
    "togglegroup",
    "tree",
    "grid",
];
/// Roles that rove within their group without `rovingGroup` (reconciler.ts `semanticRoving`).
const ROVING_ROLES: [&str; 7] = [
    "radio", "tab", "menuitem", "toggle", "treeitem", "row", "gridcell",
];

fn control_role(el: &El) -> Option<&str> {
    el.attr("control")
        .and_then(|value| value.get::<ControlProps>())
        .map(|control| control.role.as_ref())
}

/// Whether `el` joins a roving group (`roving_group`).
pub(crate) fn roves(el: &El) -> bool {
    control_role(el).is_some_and(|role| ROVING_ROLES.contains(&role))
        || el.attr(ROVING_GROUP.name).is_some_and(AttrValue::as_bool)
}

/// The live elements under `key` whose node names it as their roving group: they compile again
/// when its id changes (`Dom::rename`).
pub(crate) fn group_members(dom: &Dom, key: Key) -> Vec<Key> {
    let mut members = Vec::new();
    if dom
        .get(key)
        .and_then(control_role)
        .is_some_and(|role| GROUP_ROLES.contains(&role))
    {
        for &child in dom
            .get(key)
            .map(|el| el.children.as_slice())
            .unwrap_or_default()
        {
            dom.walk(child, &mut |at, el| {
                if el.live() && roves(el) {
                    members.push(at);
                }
            });
        }
    }
    members
}

/// The roving group an element's node joins (reconciler.ts): with `rovingGroup` or a roving role,
/// the nearest element above whose control is a group.
pub(crate) fn roving_group(dom: &Dom, key: Key, node: &mut NativeNode) {
    let Some(el) = dom.get(key) else {
        return;
    };
    if !roves(el) {
        return;
    }
    let mut at = el.parent;
    while let Some(parent) = at {
        let Some(parent_el) = dom.get(parent) else {
            return;
        };
        if control_role(parent_el).is_some_and(|role| GROUP_ROLES.contains(&role)) {
            let group = dom.native_id(parent);
            if let Some(control) = node.extra_mut().control.as_mut() {
                control.group = group.clone();
            }
            node.extra_mut().roving_group = group;
            return;
        }
        at = parent_el.parent;
    }
}

props! {
    impl ElementProps<T> where [T: Tag] => BASE {
        /// WAI-ARIA role: what assistive technology reads it as.
        ["alert", "alertdialog", "application", "article", "banner", "blockquote", "button", "caption", "cell",
         "checkbox", "code", "columnheader", "combobox", "comment", "complementary", "contentinfo",
         "definition", "deletion", "dialog", "document", "emphasis", "feed", "figure", "form", "generic",
         "grid", "gridcell", "group", "heading", "img", "image", "insertion", "link", "list", "listbox",
         "listitem", "log", "main", "mark", "marquee", "math", "menu", "menubar", "menuitem",
         "menuitemcheckbox", "menuitemradio", "meter", "navigation", "none", "note", "option", "paragraph",
         "presentation", "progressbar", "radio", "radiogroup", "region", "row", "rowgroup", "rowheader",
         "scrollbar", "search", "searchbox", "separator", "slider", "spinbutton", "status", "strong", "switch",
         "tab", "table", "tablist", "tabpanel", "term", "textbox", "time", "timer", "toolbar", "tooltip",
         "tree", "treegrid", "treeitem"]
        pub fn role(self, role: impl IntoProp<Prop<String>>) -> Self {
            self.element().attr(&ROLE, role.into_prop());
            self
        }

        /// WAI-ARIA states and relations, as an object (`aria={{ label: "Close" }}`).
        {object: AriaOptions}
        pub fn aria(self, aria: impl IntoProp<Prop<Aria>>) -> Self {
            self.element().attr(&ARIA, aria.into_prop().map(AttrValue::shared));
            self
        }

        /// A handle to the element once it shows (`create_ref()`, or a closure taking it, and
        /// `None` once it goes).
        pub fn r#ref<M>(self, target: impl IntoRef<M>) -> Self {
            let key = self.element().key();
            target.into_ref().attach(key);
            self
        }

        /// Its accessible role and state as a control (`{ role: "switch", checked: true }`).
        {object: ControlProps}
        pub fn control(self, control: impl IntoProp<Prop<ControlProps>>) -> Self {
            self.element().attr(&CONTROL, control.into_prop().map(AttrValue::shared));
            self
        }

        /// The arrows move focus among it and its siblings of the same group.
        pub fn rovingGroup(self, roving: impl IntoProp<Prop<bool>>) -> Self {
            self.element().attr(&ROVING_GROUP, roving.into_prop());
            self
        }

        /// Matches of a query in its text, marked.
        {object: HighlightOptions}
        pub fn highlight(self, highlight: impl IntoProp<Prop<TextHighlight>>) -> Self {
            self.element().attr(&HIGHLIGHT, highlight.into_prop().map(AttrValue::shared));
            self
        }

        /// How many matches `highlight` found.
        pub fn onHighlight(self, f: impl FnMut(Highlight) + 'static) -> Self {
            self.element().on(ON_HIGHLIGHT, f);
            self
        }

        /// Moves to a new box animate (`transition.layout`).
        pub fn layout(self, layout: impl IntoProp<Prop<bool>>) -> Self {
            self.element().attr(&LAYOUT, layout.into_prop());
            self
        }

        /// The values its enter transition starts from.
        {object: MotionFrom}
        pub fn motionFrom(self, from: impl IntoProp<Prop<MotionFrom>>) -> Self {
            self.element().attr(&MOTION_FROM, from.into_prop().map(AttrValue::shared));
            self
        }

        /// One `onMotionSettled` with `key` once none of `properties` runs a transition.
        {object: MotionWaitProps}
        pub fn motionWait(self, wait: impl IntoProp<Prop<MotionWaitProps>>) -> Self {
            self.element().attr(&MOTION_WAIT, wait.into_prop().map(AttrValue::shared));
            self
        }

        /// What the clipboard held instead of text (files, an image), pasted while it has focus.
        pub fn onPaste(self, f: impl FnMut(Paste) + 'static) -> Self {
            // A pasted image reaches the handler decoded.
            tarve_native::host::install_image_codecs();
            self.element().on(ON_PASTE, f);
            self
        }

        /// Drawn above everything, where it is laid out (an overlay, a popup).
        pub fn portal(self, portal: impl IntoProp<Prop<bool>>) -> Self {
            self.element().attr(&PORTAL, portal.into_prop());
            self
        }

        /// Keyboard focus stays inside it while it shows, and goes back where it was after.
        pub fn modal(self, modal: impl IntoProp<Prop<bool>>) -> Self {
            self.element().attr(&MODAL, modal.into_prop());
            self
        }

        /// A press outside it calls `onOutsideClick` instead of reaching what is under it.
        pub fn dismissOnOutside(self, dismiss: impl IntoProp<Prop<bool>>) -> Self {
            self.element().attr(&DISMISS_ON_OUTSIDE, dismiss.into_prop());
            self
        }

        /// Takes text, URLs, files and images dragged in from other apps (on by its handlers).
        pub fn dataDropTarget(self, target: impl IntoProp<Prop<bool>>) -> Self {
            // A dropped image is decoded: whether there is one decides what the target takes.
            tarve_native::host::install_image_codecs();
            self.element().attr(&DATA_DROP_TARGET, target.into_prop());
            self
        }

        /// While disabled, what it holds keeps its own look.
        pub fn disableAutoDimming(self, keep: impl IntoProp<Prop<bool>>) -> Self {
            self.element().attr(&DISABLE_AUTO_DIMMING, keep.into_prop());
            self
        }

        /// What a drop of data on it does.
        ["copy", "move", "link", "none"]
        pub fn dropEffect(self, effect: impl IntoProp<Prop<String>>) -> Self {
            self.element().attr(&DROP_EFFECT, effect.into_prop());
            self
        }

        /// An editor the app draws types into it.
        {object: TextClientOptions}
        pub fn textClient(self, client: impl IntoProp<Prop<TextClient>>) -> Self {
            self.element().attr(&TEXT_CLIENT, client.into_prop().map(AttrValue::shared));
            self
        }
    }
}
