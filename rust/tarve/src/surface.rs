//! What the crate exposes, read from the tables elements and components are defined by: each
//! `props!` block defines its setters and lists them in the same expansion, each tag names its
//! tables (`Tag::INFO`), and `elements`/`components` list their tags. `describe()` (feature
//! `testing`) writes it as rust/parity/coverage.ts reads it.

/// One prop of a tag (or member of an options type): its TSX name, for a union every literal it
/// accepts (as written), and for one taking object literals the members of its options type.
#[doc(hidden)]
pub struct PropInfo {
    pub name: &'static str,
    pub values: &'static [&'static str],
    pub members: &'static [PropInfo],
}

/// A tag: its TSX name and the prop tables its builder has.
#[doc(hidden)]
pub struct TagInfo {
    pub name: &'static str,
    pub props: &'static [&'static [PropInfo]],
}

/// Defines setters on a builder and, in the same expansion, the table listing them
/// (`pub const $table`): `props! { impl ElementProps<T> where [T: Tag] => COMMON { … } }`. Each
/// setter is `pub fn name(...) -> Self`, optionally preceded by the literals its union accepts
/// (`["sm", "lg"]`), its TSX name when the method's is not it (`@"aria-label"`), and the options
/// type of a prop taking object literals: `{object: GlassOptions}` (`glass={{ tint }}` builds a
/// `GlassOptions` and passes it to the setter) or `{list: SelectOption}` (`options={[{ value }]}`
/// passes a `Vec<SelectOption>`), which writes the prop's `Member` impl.
macro_rules! props {
    (
        impl $ty:ty $(where [$($ig:ident $(: $ib:path)?),*])? => $table:ident { $($body:tt)* }
    ) => {
        $crate::surface::props!(@go [$($($ig $(: $ib)?),*)?] [$ty] $table { $($body)* });
    };
    (
        @go $generics:tt [$ty:ty] $table:ident {
            $(
                $(#[$meta:meta])*
                $([$($value:literal),* $(,)?])?
                $(@ $tsx:literal)?
                $({ $kind:ident : $options:ty })?
                pub fn $name:ident $(<$($g:ident $(: $b:path)?),* $(,)?>)? ($($args:tt)*) -> Self $body:block
            )*
        }
    ) => {
        $crate::surface::props!(@inherent $generics [$ty] {
            $(
                $crate::surface::props! {
                    @fn [$(#[$meta])*] $name [$(<$($g $(: $b)?),*>)?] ($($args)*) $body
                }
            )*

            /// The props this block defines (`surface::describe`).
            #[doc(hidden)]
            pub const $table: &'static [$crate::surface::PropInfo] = &[$(
                $crate::surface::PropInfo {
                    name: $crate::surface::props!(@name $name $($tsx)?),
                    values: &[$($(stringify!($value)),*)?],
                    members: $crate::surface::props!(@members $($options)?),
                },
            )*];
        });
        $(
            $crate::surface::props!(@member [$($kind $options)?] $generics [$ty] $name $crate::surface::props!(@name $name $($tsx)?));
            $crate::surface::props!(@hot $generics [$ty] [$($($g)*)?] $name ($($args)*));
        )*
    };
    // A setter taking one `impl IntoProp<..>` returns at once when given a fixed `None` that
    // leaves its prop out (`IntoProp::is_left_out`), as if it were not written.
    (@fn $attrs:tt $name:ident $gen:tt (mut $s:ident, $($rest:tt)*) $body:block) => {
        $crate::surface::props!(@skip $attrs $name $gen [mut $s] $s ($($rest)*) $body);
    };
    (@fn $attrs:tt $name:ident $gen:tt ($s:ident, $($rest:tt)*) $body:block) => {
        $crate::surface::props!(@skip $attrs $name $gen [$s] $s ($($rest)*) $body);
    };
    (@skip $attrs:tt $name:ident $gen:tt $recv:tt $s:ident ($arg:ident : impl IntoProp < $($t:tt)+) $body:block) => {
        $crate::surface::props!(@checked $attrs $name $gen $recv $s $arg [IntoProp < $($t)+] $body);
    };
    (@skip $attrs:tt $name:ident $gen:tt $recv:tt $s:ident ($arg:ident : impl $a:ident :: IntoProp < $($t:tt)+) $body:block) => {
        $crate::surface::props!(@checked $attrs $name $gen $recv $s $arg [$a :: IntoProp < $($t)+] $body);
    };
    (@skip $attrs:tt $name:ident $gen:tt $recv:tt $s:ident ($arg:ident : impl $a:ident :: $b:ident :: IntoProp < $($t:tt)+) $body:block) => {
        $crate::surface::props!(@checked $attrs $name $gen $recv $s $arg [$a :: $b :: IntoProp < $($t)+] $body);
    };
    (@skip [$($attr:tt)*] $name:ident [$($gen:tt)*] [$($recv:tt)*] $s:ident ($($args:tt)*) $body:block) => {
        $($attr)*
        pub fn $name $($gen)* ($($recv)*, $($args)*) -> Self $body
    };
    (@checked [$($attr:tt)*] $name:ident [$($gen:tt)*] [$($recv:tt)*] $s:ident $arg:ident [$($bound:tt)*] $body:block) => {
        $($attr)*
        pub fn $name $($gen)* ($($recv)*, $arg: impl $($bound)*) -> Self {
            if $crate::props::IntoProp::is_left_out(&$arg) {
                return $s;
            }
            $body
        }
    };
    (@fn [$($attr:tt)*] $name:ident [$($gen:tt)*] ($($args:tt)*) $body:block) => {
        $($attr)*
        pub fn $name $($gen)* ($($args)*) -> Self $body
    };
    (@member [] $generics:tt [$ty:ty] $name:ident $tsx:expr) => {};
    (@hot [$($generics:tt)*] [$ty:ty] [] $name:ident ($(mut)? self, $arg:ident : impl IntoProp<$target:ty>)) => {
        #[cfg(feature = "hot")]
        impl<$($generics)*> $crate::hot::HotTarget<{ $crate::__private::key($crate::object::unraw(stringify!($name))) }> for $ty {
            type Target = $target;
        }
    };
    (@hot $($rest:tt)*) => {};
    (@inherent [$($generics:tt)*] [$ty:ty] { $($items:tt)* }) => {
        #[allow(non_snake_case)]
        impl<$($generics)*> $ty {
            $($items)*
        }
    };
    (@member [object $options:ty] [$($generics:tt)*] [$ty:ty] $name:ident $tsx:expr) => {
        impl<$($generics)*> $crate::__private::Member<{ $crate::__private::key($crate::object::unraw($tsx)) }> for $ty {
            type Value = $options;
            type Output = Self;
            fn member(self, value: $options) -> Self {
                self.$name(value)
            }
        }
    };
    (@member [list $options:ty] [$($generics:tt)*] [$ty:ty] $name:ident $tsx:expr) => {
        impl<$($generics)*> $crate::__private::Member<{ $crate::__private::key($crate::object::unraw($tsx)) }> for $ty {
            type Value = ::std::vec::Vec<$options>;
            type Output = Self;
            fn member(self, value: ::std::vec::Vec<$options>) -> Self {
                self.$name(value)
            }
        }
    };
    (@members) => {
        &[]
    };
    (@members $options:ty) => {
        <$options as $crate::object::OptionsInfo>::MEMBERS
    };
    (@name $name:ident) => {
        stringify!($name)
    };
    (@name $name:ident $tsx:literal) => {
        $tsx
    };
}
pub(crate) use props;

/// Everything the crate exposes, as rust/parity/coverage.ts reads it: elements and components
/// with their props (TSX names, union literals), the events `testing::Headless::fire` takes, the
/// app options, functions, classes and values.
#[cfg(feature = "testing")]
pub fn describe() -> serde_json::Value {
    use serde_json::{Map, Value};
    fn props<'a>(out: &mut Map<String, Value>, list: impl IntoIterator<Item = &'a PropInfo>) {
        for prop in list {
            let mut info = Map::new();
            if !prop.values.is_empty() {
                let values = prop
                    .values
                    .iter()
                    .map(|text| serde_json::from_str(text).unwrap_or(Value::Null))
                    .collect();
                info.insert("values".into(), Value::Array(values));
            }
            if !prop.members.is_empty() {
                let mut members = Map::new();
                props(&mut members, prop.members);
                info.insert("members".into(), Value::Object(members));
            }
            out.insert(
                prop.name.trim_start_matches("r#").to_string(),
                Value::Object(info),
            );
        }
    }
    fn tags(tags: &[&TagInfo]) -> Value {
        let mut out = Map::new();
        for tag in tags {
            let mut list = Map::new();
            for table in tag.props {
                props(&mut list, *table);
            }
            let mut entry = Map::new();
            entry.insert("props".into(), Value::Object(list));
            out.insert(tag.name.to_string(), Value::Object(entry));
        }
        Value::Object(out)
    }
    let names =
        |names: &[&str]| Value::Array(names.iter().map(|name| Value::from(*name)).collect());
    // An event is a handler native fires on elements, or a handler prop (`onOpenChange`) of a tag.
    let mut events: Vec<&str> = crate::event::HANDLERS.to_vec();
    for tag in crate::elements::TAGS.iter().chain(crate::components::TAGS) {
        for prop in tag.props.iter().flat_map(|table| table.iter()) {
            let handler = prop
                .name
                .strip_prefix("on")
                .is_some_and(|rest| rest.starts_with(|c: char| c.is_ascii_uppercase()));
            if handler && !events.contains(&prop.name) {
                events.push(prop.name);
            }
        }
    }
    let mut surface = Map::new();
    surface.insert("elements".into(), tags(crate::elements::TAGS));
    surface.insert("components".into(), tags(crate::components::TAGS));
    surface.insert("events".into(), names(&events));
    surface.insert("appOptions".into(), names(crate::app::AppOptions::FIELDS));
    for (group, exported) in crate::prelude::EXPORTS {
        surface.insert((*group).into(), names(exported));
    }
    crate::api::describe(&mut surface);
    if let Some(Value::Array(functions)) = surface.get_mut("functions") {
        functions.extend(
            crate::visual_testing::FUNCTIONS
                .iter()
                .map(|name| Value::from(*name)),
        );
    }
    Value::Object(surface)
}

/// Re-exports items under their names and lists those names by group (`functions`, `classes`,
/// `values`) for `describe`: `exports! { functions { signal = crate::reactive::signal } }`.
macro_rules! exports {
    ($($group:ident { $($name:ident = $($segment:ident)::+),* $(,)? })*) => {
        $($(pub use $($segment)::+ as $name;)*)*

        /// The names re-exported here, by group (`surface::describe`).
        #[cfg(feature = "testing")]
        pub(crate) const EXPORTS: &[(&str, &[&str])] = &[$((stringify!($group), &[$(stringify!($name)),*])),*];
    };
}
pub(crate) use exports;
