//! Element attributes that are native node fields (`disabled`, `placeholder`, …). Each is a
//! `static AttrDef` declared where it is used, with the function that writes it into the node:
//! a new attribute is a new static, no shared table to edit.
use std::any::Any;
use std::borrow::Cow;
use std::rc::Rc;
use tarve_native::host::Node as NativeNode;

pub(crate) struct AttrDef {
    pub name: &'static str,
    pub apply: fn(&AttrValue, &mut NativeNode),
}

/// An attribute's value. `Shared` holds a structured one (an `aria` object, a `control`), which
/// its `apply` downcasts; two are equal when they are the same value. `Null` is TSX's `null`: a
/// reactive SVG attribute left out keeps its place and writes nothing (`svg::write_attrs`).
#[derive(Clone, Debug)]
pub enum AttrValue {
    Bool(bool),
    Number(f64),
    Text(Cow<'static, str>),
    Null,
    Shared(Shared),
}

/// A structured attribute value.
#[derive(Clone)]
pub struct Shared(pub Rc<dyn Any>);

impl std::fmt::Debug for Shared {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Shared(..)")
    }
}

impl PartialEq for AttrValue {
    fn eq(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::Bool(a), Self::Bool(b)) => a == b,
            (Self::Number(a), Self::Number(b)) => a == b,
            (Self::Text(a), Self::Text(b)) => a == b,
            (Self::Null, Self::Null) => true,
            (Self::Shared(a), Self::Shared(b)) => Rc::ptr_eq(&a.0, &b.0),
            _ => false,
        }
    }
}

impl AttrValue {
    /// A structured value.
    pub fn shared<T: 'static>(value: T) -> Self {
        Self::Shared(Shared(Rc::new(value)))
    }

    /// The structured value, when it is a `T`.
    pub fn get<T: 'static>(&self) -> Option<&T> {
        match self {
            Self::Shared(shared) => shared.0.downcast_ref(),
            _ => None,
        }
    }

    pub fn as_bool(&self) -> bool {
        match self {
            Self::Bool(value) => *value,
            Self::Number(value) => *value != 0.0,
            Self::Text(text) => !text.is_empty(),
            Self::Null => false,
            Self::Shared(_) => true,
        }
    }

    pub fn as_number(&self) -> Option<f64> {
        match self {
            Self::Number(value) => Some(*value),
            Self::Text(text) => text.parse().ok(),
            Self::Bool(_) | Self::Null | Self::Shared(_) => None,
        }
    }

    pub fn as_text(&self) -> Cow<'_, str> {
        match self {
            Self::Text(text) => Cow::Borrowed(text.as_ref()),
            Self::Number(value) => Cow::Owned(crate::props::number(*value).to_string()),
            Self::Bool(value) => Cow::Owned(value.to_string()),
            Self::Null => Cow::Borrowed("null"),
            Self::Shared(_) => Cow::Borrowed(""),
        }
    }
}

impl From<bool> for AttrValue {
    fn from(value: bool) -> Self {
        Self::Bool(value)
    }
}
impl From<f64> for AttrValue {
    fn from(value: f64) -> Self {
        Self::Number(value)
    }
}
impl From<String> for AttrValue {
    fn from(value: String) -> Self {
        Self::Text(Cow::Owned(value))
    }
}
impl From<&'static str> for AttrValue {
    fn from(value: &'static str) -> Self {
        Self::Text(Cow::Borrowed(value))
    }
}
impl From<Cow<'static, str>> for AttrValue {
    fn from(value: Cow<'static, str>) -> Self {
        Self::Text(value)
    }
}
impl From<i32> for AttrValue {
    fn from(value: i32) -> Self {
        Self::Number(f64::from(value))
    }
}

/// What a prop of any scalar kind takes (an `aria-*` attribute: `{true}`, `"true"`, `{2}`).
macro_rules! scalar_prop {
    ($($type:ty),*) => {$(
        impl crate::props::IntoPropValue<AttrValue> for $type {
            fn into_prop_value(self) -> AttrValue {
                AttrValue::from(self)
            }
        }
        impl crate::props::IntoProp<crate::props::Prop<AttrValue>> for $type {
            fn into_prop(self) -> crate::props::Prop<AttrValue> {
                crate::props::Prop::Static(AttrValue::from(self))
            }
        }
    )*};
}

scalar_prop!(bool, i32, f64, String, &'static str);

/// No text: an attribute left out is not written (`Element::attr`); a plain read gives this.
impl crate::props::StandIn for AttrValue {
    fn stand_in() -> Self {
        Self::Text(Cow::Borrowed(""))
    }
}

impl crate::props::IntoProp<crate::props::Prop<AttrValue>> for AttrValue {
    fn into_prop(self) -> crate::props::Prop<AttrValue> {
        crate::props::Prop::Static(self)
    }
}
