//! `<Scene>` and the entities it holds (packages/core/src/scene.ts): `<Group>`, `<Camera>`,
//! `<Light>`, `<Mesh>`, `<Model>`, `<Instances>` placed in 3D, and the GPU resources and passes
//! `<GpuBuffer>`, `<GpuTexture>`, `<Compute>`. The scene is a laid-out box (its style sizes, rounds
//! and clips it); each entity is a native node of its kind whose props are its `scene3d`, written
//! from typed values (`Vec3`, `Geometry`, `Material`, …) when the node compiles. The intrinsic
//! `<scene>`, `<mesh>`, … (elements/scene.rs) are the same nodes.
//!
//! Native keeps `scene3d` typed (`tarve_native::host::Scene3dProps`, read by native's
//! `scene3d/props.rs`) with its `scene3d` feature: the element keeps its props typed and `scene3d()`
//! fills native's `Scene3d` with them when the node compiles. Without the feature native shows no
//! scene and reads none of it: the node holds only a fingerprint of them, so that the scene reports
//! again once they change.
use crate::dom::attr::{AttrDef, AttrValue};
use crate::dom::kind::Kind;
use crate::dom::{self, Dom, El, Element, Item, Node};
use crate::elements::{ElementProps, Tag};
use crate::event::{ON_SCENE_CLICK, ON_SCENE_ERROR, ON_SCENE_HOVER, ON_SCENE_LOAD};
use crate::object::{FromMap, FromOptions, ObjectMap, OptionsInfo};
use crate::props::{Build, Callback, IntoProp, IntoPropValue, Prop, Props, StandIn};
use crate::style::Style;
use crate::surface::props;
use crate::view::View;
use std::hash::Hash;
use std::marker::PhantomData;
use tarve_native::host::Node as NativeNode;

/// The kinds a `<scene>` holds, at any depth.
const ENTITY_KINDS: [&str; 9] = ["group", "camera", "light", "mesh", "model", "instances", "buffer", "texture", "compute"];
const TRANSFORM: [&str; 6] = ["position", "rotation", "scale", "visible", "spin", "transition"];

/// The props each kind carries in `scene3d` (scene.ts `FIELDS`).
fn fields(kind: &str) -> &'static [&'static str] {
    match kind {
        "scene" => &["background", "ambient", "msaa", "tonemapping", "bloom"],
        "camera" => &["position", "rotation", "scale", "visible", "spin", "transition", "projection", "fov", "near", "far", "lookAt", "orbit"],
        "light" => &["position", "rotation", "scale", "visible", "spin", "transition", "type", "color", "intensity", "range", "angle", "shadows"],
        "mesh" => &["position", "rotation", "scale", "visible", "spin", "transition", "geometry", "material"],
        "model" => &["position", "rotation", "scale", "visible", "spin", "transition", "animation", "material", "vertices", "indices"],
        "instances" => &["position", "rotation", "scale", "visible", "spin", "transition", "geometry", "material", "instances", "billboard"],
        "buffer" => &["name", "size", "data", "dataType"],
        "texture" => &["name", "size", "dimension", "format"],
        "compute" => &["code", "entry", "workgroups", "bindings", "uniforms"],
        _ => &TRANSFORM,
    }
}

/// A typed scene value an element holds until its node compiles.
pub trait SceneValue: std::any::Any + std::fmt::Debug {}

impl<T: std::any::Any + std::fmt::Debug> SceneValue for T {}

/// Three numbers: a position, Euler radians, a scale per axis.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Vec3(pub [f64; 3]);

macro_rules! vec3_from {
    ($($from:ty),*) => {$(
        impl IntoPropValue<Vec3> for [$from; 3] {
            fn into_prop_value(self) -> Vec3 {
                Vec3(self.map(f64::from))
            }
        }
        impl IntoProp<Prop<Vec3>> for [$from; 3] {
            fn into_prop(self) -> Prop<Vec3> {
                Prop::Static(<Self as IntoPropValue<Vec3>>::into_prop_value(self))
            }
        }
        impl IntoProp<Option<Vec3>> for [$from; 3] {
            fn into_prop(self) -> Option<Vec3> {
                Some(<Self as IntoPropValue<Vec3>>::into_prop_value(self))
            }
        }
    )*};
}

vec3_from!(i32, f32, f64);

impl IntoProp<Prop<Vec3>> for Vec3 {
    fn into_prop(self) -> Prop<Vec3> {
        Prop::Static(self)
    }
}

impl StandIn for Vec3 {
    fn stand_in() -> Self {
        Self::default()
    }
}

/// A uniform scale or one per axis.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Scale {
    Uniform(f64),
    Axes([f64; 3]),
}

/// No scaling.
impl StandIn for Scale {
    fn stand_in() -> Self {
        Self::Uniform(1.0)
    }
}

macro_rules! scale_from {
    ($($from:ty),*) => {$(
        impl IntoPropValue<Scale> for $from {
            fn into_prop_value(self) -> Scale {
                Scale::Uniform(f64::from(self))
            }
        }
        impl IntoPropValue<Scale> for [$from; 3] {
            fn into_prop_value(self) -> Scale {
                Scale::Axes(self.map(f64::from))
            }
        }
        impl IntoProp<Prop<Scale>> for $from {
            fn into_prop(self) -> Prop<Scale> {
                Prop::Static(<Self as IntoPropValue<Scale>>::into_prop_value(self))
            }
        }
        impl IntoProp<Prop<Scale>> for [$from; 3] {
            fn into_prop(self) -> Prop<Scale> {
                Prop::Static(<Self as IntoPropValue<Scale>>::into_prop_value(self))
            }
        }
    )*};
}

scale_from!(i32, f32, f64);

/// Numbers in order (`instances`, a buffer's `data`, a texture's `size`), and the type a typed
/// array names (`Vec<u32>`: `u32`, `Vec<i32>`: `i32`).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Numbers {
    pub values: Vec<f64>,
    pub data_type: Option<&'static str>,
}

macro_rules! numbers_from {
    ($($from:ty => $data_type:expr),*) => {$(
        impl<const N: usize> IntoPropValue<Numbers> for [$from; N] {
            fn into_prop_value(self) -> Numbers {
                Numbers { values: self.iter().map(|value| f64::from(*value)).collect(), data_type: None }
            }
        }
        impl<const N: usize> IntoProp<Prop<Numbers>> for [$from; N] {
            fn into_prop(self) -> Prop<Numbers> {
                Prop::Static(<Self as IntoPropValue<Numbers>>::into_prop_value(self))
            }
        }
        impl<const N: usize> IntoProp<Option<Numbers>> for [$from; N] {
            fn into_prop(self) -> Option<Numbers> {
                Some(<Self as IntoPropValue<Numbers>>::into_prop_value(self))
            }
        }
        impl IntoPropValue<Numbers> for Vec<$from> {
            fn into_prop_value(self) -> Numbers {
                Numbers { values: self.into_iter().map(f64::from).collect(), data_type: $data_type }
            }
        }
        impl IntoProp<Prop<Numbers>> for Vec<$from> {
            fn into_prop(self) -> Prop<Numbers> {
                Prop::Static(<Self as IntoPropValue<Numbers>>::into_prop_value(self))
            }
        }
        impl IntoProp<Option<Numbers>> for Vec<$from> {
            fn into_prop(self) -> Option<Numbers> {
                Some(<Self as IntoPropValue<Numbers>>::into_prop_value(self))
            }
        }
    )*};
}

numbers_from!(i32 => Some("i32"), u32 => Some("u32"), f32 => None, f64 => None);

impl IntoProp<Prop<Numbers>> for Numbers {
    fn into_prop(self) -> Prop<Numbers> {
        Prop::Static(self)
    }
}

impl StandIn for Numbers {
    fn stand_in() -> Self {
        Self::default()
    }
}

/// Options the macro's object literals build: each member optional.
macro_rules! scene_options {
    ($(#[$meta:meta])* pub struct $name:ident { $($field:ident : $type:ty $(as $tsx:ident)?),* $(,)? }) => {
        crate::options! {
            $(#[$meta])*
            #[derive(Clone, Debug, PartialEq)]
            pub struct $name {
                $(pub $field: Option<$type> $(as $tsx)?,)*
            }
        }
    };
}

scene_options! {
    /// `transition={{ duration, easing }}`: changes of the transform animate natively (ms).
    pub struct Transition { duration: f64, easing: String }
}

scene_options! {
    /// `ambient={{ color, intensity }}`.
    pub struct Ambient { color: String, intensity: f64 }
}

scene_options! {
    /// `orbit={{ target, minDistance, maxDistance, autoRotate }}`: drag rotates, wheel zooms.
    pub struct OrbitOptions { target: Vec3, min_distance: f64 as minDistance, max_distance: f64 as maxDistance, auto_rotate: f64 as autoRotate }
}

scene_options! {
    /// `geometry={{ type: "box", size }}`, `{ type: "sphere", radius, segments }`, `{ type: "plane",
    /// size }`, `{ type: "cylinder", radius, height }`, `{ type: "torus", radius, tube }`,
    /// `{ type: "capsule", radius, length }`.
    pub struct Geometry { r#type: String, size: Numbers, radius: f64, segments: f64, height: f64, tube: f64, length: f64 }
}

scene_options! {
    /// `material.shader`: the app's WGSL in place of the PBR surface.
    pub struct Shader { code: String, fragment: String, vertex: String, bindings: Bindings, uniforms: Uniforms }
}

scene_options! {
    /// `material={{ color, metallic, roughness, emissive, emissiveIntensity, opacity, unlit,
    /// texture, blend, side, shader }}`.
    pub struct Material {
        color: String,
        metallic: f64,
        roughness: f64,
        emissive: String,
        emissive_intensity: f64 as emissiveIntensity,
        opacity: f64,
        unlit: bool,
        texture: String,
        blend: String,
        side: String,
        shader: Shader,
    }
}

/// A clip by name or index.
#[derive(Clone, Debug, PartialEq)]
pub enum Clip {
    Name(String),
    Index(f64),
}

impl IntoProp<Option<Clip>> for &str {
    fn into_prop(self) -> Option<Clip> {
        Some(Clip::Name(self.to_string()))
    }
}

impl IntoProp<Option<Clip>> for String {
    fn into_prop(self) -> Option<Clip> {
        Some(Clip::Name(self))
    }
}

impl IntoProp<Option<Clip>> for i32 {
    fn into_prop(self) -> Option<Clip> {
        Some(Clip::Index(f64::from(self)))
    }
}

scene_options! {
    /// `animation={{ clip, loop, speed, playing }}`.
    pub struct Animation { clip: Clip, r#loop: bool, speed: f64, playing: bool }
}

/// A camera's `orbit`: on, off, or with its limits.
#[derive(Clone, Debug, PartialEq)]
pub enum Orbit {
    On(bool),
    With(OrbitOptions),
}

/// Off.
impl StandIn for Orbit {
    fn stand_in() -> Self {
        Self::On(false)
    }
}

impl IntoPropValue<Orbit> for bool {
    fn into_prop_value(self) -> Orbit {
        Orbit::On(self)
    }
}

impl IntoPropValue<Orbit> for OrbitOptions {
    fn into_prop_value(self) -> Orbit {
        Orbit::With(self)
    }
}

impl IntoProp<Prop<Orbit>> for bool {
    fn into_prop(self) -> Prop<Orbit> {
        Prop::Static(<Self as IntoPropValue<Orbit>>::into_prop_value(self))
    }
}

impl IntoProp<Prop<Orbit>> for OrbitOptions {
    fn into_prop(self) -> Prop<Orbit> {
        Prop::Static(<Self as IntoPropValue<Orbit>>::into_prop_value(self))
    }
}

/// One named binding of a WGSL shader: a scene `buffer`, `texture` or a `sampler`.
#[derive(Clone, Debug, PartialEq)]
pub enum Binding {
    /// `access`: `read` (default), `write` or `read_write`; `type` (default `array<f32>`).
    Buffer { buffer: String, access: Option<String>, r#type: Option<String> },
    /// `access`: `sampled` (default), `read`, `write` or `read_write`.
    Texture { texture: String, access: Option<String> },
    /// `linear` or `nearest`; `address`: `clamp` (default), `repeat` or `mirror`.
    Sampler { sampler: String, address: Option<String> },
}

crate::options! {
    /// A binding's object literal: `{ buffer, access, type }`, `{ texture, access }` or
    /// `{ sampler, address }`.
    #[derive(Clone, Debug, PartialEq)]
    pub struct BindingOptions {
        pub buffer: Option<String>,
        pub texture: Option<String>,
        pub sampler: Option<String>,
        pub access: Option<String>,
        pub r#type: Option<String>,
        pub address: Option<String>,
    }
}

impl FromOptions for Binding {
    type Options = BindingOptions;
    fn from_options(options: BindingOptions) -> Self {
        match options {
            BindingOptions { buffer: Some(buffer), access, r#type, .. } => Self::Buffer { buffer, access, r#type },
            BindingOptions { texture: Some(texture), access, .. } => Self::Texture { texture, access },
            BindingOptions { sampler: Some(sampler), address, .. } => Self::Sampler { sampler, address },
            _ => panic!("A shader binding names a buffer, a texture or a sampler."),
        }
    }
}

/// A compute pass's or shader's bindings, by the name WGSL declares each under.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Bindings(pub Vec<(String, Binding)>);

/// `bindings={{ field: { texture: "field" } }}`: its keys are the names.
impl FromMap for Bindings {
    type Map = ObjectMap<Binding>;
    fn from_map(map: ObjectMap<Binding>) -> Self {
        Bindings(Vec::from_map(map))
    }
}

impl OptionsInfo for Bindings {
    const MEMBERS: &'static [crate::surface::PropInfo] = &[];
}

impl<const N: usize> IntoPropValue<Bindings> for [(&str, Binding); N] {
    fn into_prop_value(self) -> Bindings {
        Bindings(self.into_iter().map(|(name, binding)| (name.to_string(), binding)).collect())
    }
}

impl<const N: usize> IntoProp<Prop<Bindings>> for [(&str, Binding); N] {
    fn into_prop(self) -> Prop<Bindings> {
        Prop::Static(<Self as IntoPropValue<Bindings>>::into_prop_value(self))
    }
}

impl<const N: usize> IntoProp<Option<Bindings>> for [(&str, Binding); N] {
    fn into_prop(self) -> Option<Bindings> {
        Some(<Self as IntoPropValue<Bindings>>::into_prop_value(self))
    }
}

impl IntoProp<Prop<Bindings>> for Bindings {
    fn into_prop(self) -> Prop<Bindings> {
        Prop::Static(self)
    }
}

impl StandIn for Bindings {
    fn stand_in() -> Self {
        Self::default()
    }
}

/// One uniform: a number, or 2–4 numbers or 16 (a `mat4x4<f32>`).
#[derive(Clone, Debug, PartialEq)]
pub enum Uniform {
    Number(f64),
    Numbers(Vec<f64>),
}

macro_rules! uniform_from {
    ($($from:ty),*) => {$(
        impl IntoProp<Uniform> for $from {
            fn into_prop(self) -> Uniform {
                Uniform::Number(f64::from(self))
            }
        }
        impl<const N: usize> IntoProp<Uniform> for [$from; N] {
            fn into_prop(self) -> Uniform {
                Uniform::Numbers(self.map(f64::from).to_vec())
            }
        }
    )*};
}

uniform_from!(i32, f32, f64);

impl IntoProp<Uniform> for Vec<f64> {
    fn into_prop(self) -> Uniform {
        Uniform::Numbers(self)
    }
}

/// The uniform block (`uniforms.<name>` in WGSL), by name.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Uniforms(pub Vec<(String, Uniform)>);

/// `uniforms={{ time: 0.5 }}`: its keys are the names.
impl FromMap for Uniforms {
    type Map = ObjectMap<Uniform>;
    fn from_map(map: ObjectMap<Uniform>) -> Self {
        Uniforms(Vec::from_map(map))
    }
}

impl OptionsInfo for Uniforms {
    const MEMBERS: &'static [crate::surface::PropInfo] = &[];
}

impl<const N: usize> IntoPropValue<Uniforms> for [(&str, f64); N] {
    fn into_prop_value(self) -> Uniforms {
        Uniforms(self.into_iter().map(|(name, value)| (name.to_string(), Uniform::Number(value))).collect())
    }
}

impl<const N: usize> IntoProp<Prop<Uniforms>> for [(&str, f64); N] {
    fn into_prop(self) -> Prop<Uniforms> {
        Prop::Static(<Self as IntoPropValue<Uniforms>>::into_prop_value(self))
    }
}

impl<const N: usize> IntoProp<Option<Uniforms>> for [(&str, f64); N] {
    fn into_prop(self) -> Option<Uniforms> {
        Some(<Self as IntoPropValue<Uniforms>>::into_prop_value(self))
    }
}

impl IntoProp<Prop<Uniforms>> for Uniforms {
    fn into_prop(self) -> Prop<Uniforms> {
        Prop::Static(self)
    }
}

impl StandIn for Uniforms {
    fn stand_in() -> Self {
        Self::default()
    }
}

/// A compute pass's `workgroups`: `x`, or `[x, y, z]`.
#[derive(Clone, Debug, PartialEq)]
pub enum Workgroups {
    X(f64),
    Xyz(Vec<f64>),
}

/// One workgroup.
impl StandIn for Workgroups {
    fn stand_in() -> Self {
        Self::X(1.0)
    }
}

impl IntoPropValue<Workgroups> for i32 {
    fn into_prop_value(self) -> Workgroups {
        Workgroups::X(f64::from(self))
    }
}

impl<const N: usize> IntoPropValue<Workgroups> for [i32; N] {
    fn into_prop_value(self) -> Workgroups {
        Workgroups::Xyz(self.iter().map(|count| f64::from(*count)).collect())
    }
}

impl IntoProp<Prop<Workgroups>> for i32 {
    fn into_prop(self) -> Prop<Workgroups> {
        Prop::Static(<Self as IntoPropValue<Workgroups>>::into_prop_value(self))
    }
}

impl<const N: usize> IntoProp<Prop<Workgroups>> for [i32; N] {
    fn into_prop(self) -> Prop<Workgroups> {
        Prop::Static(<Self as IntoPropValue<Workgroups>>::into_prop_value(self))
    }
}

/// A buffer's `size` (bytes) or a texture's (`[width, height]` or `[width, height, depth]`).
#[derive(Clone, Debug, PartialEq)]
pub enum Size {
    Bytes(f64),
    Texels(Vec<f64>),
}

/// No bytes.
impl StandIn for Size {
    fn stand_in() -> Self {
        Self::Bytes(0.0)
    }
}

impl IntoPropValue<Size> for i32 {
    fn into_prop_value(self) -> Size {
        Size::Bytes(f64::from(self))
    }
}

impl IntoPropValue<Size> for f64 {
    fn into_prop_value(self) -> Size {
        Size::Bytes(self)
    }
}

impl<const N: usize> IntoPropValue<Size> for [i32; N] {
    fn into_prop_value(self) -> Size {
        Size::Texels(self.iter().map(|texels| f64::from(*texels)).collect())
    }
}

impl IntoProp<Prop<Size>> for i32 {
    fn into_prop(self) -> Prop<Size> {
        Prop::Static(<Self as IntoPropValue<Size>>::into_prop_value(self))
    }
}

impl IntoProp<Prop<Size>> for f64 {
    fn into_prop(self) -> Prop<Size> {
        Prop::Static(<Self as IntoPropValue<Size>>::into_prop_value(self))
    }
}

impl<const N: usize> IntoProp<Prop<Size>> for [i32; N] {
    fn into_prop(self) -> Prop<Size> {
        Prop::Static(<Self as IntoPropValue<Size>>::into_prop_value(self))
    }
}

/// What a pointer hit on a mesh, model or instances: its node id and, for `<instances>`, the copy.
#[derive(Clone, Debug, PartialEq)]
pub struct ScenePointerEvent {
    pub id: String,
    pub index: Option<u32>,
}

/// A model loaded: its animation clips, and how many vertices and triangles it writes.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ModelLoadEvent {
    pub clips: Vec<String>,
    pub vertices: usize,
    pub triangles: usize,
}

/// A scene, model, texture or GPU resource could not be made.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ModelErrorEvent {
    pub message: String,
}

/// A scene field's value as the element holds it: typed until `scene3d()` reads it.
#[derive(Debug)]
struct SceneField(Box<dyn SceneValue>);

/// A scene field as the element's attribute.
fn field<T: SceneValue + 'static>(el: &Element, def: &'static AttrDef, value: Prop<T>) {
    el.attr(def, value.map(|value| AttrValue::shared(SceneField(Box::new(value)))));
}

/// A scene field's value, when it is a `T`.
fn typed<'a, T: 'static>(el: &'a El, name: &str) -> Option<&'a T> {
    let SceneField(value) = el.attr(name)?.get::<SceneField>()?;
    (&**value as &dyn std::any::Any).downcast_ref()
}

/// Each scene field's attribute definition, by its TSX name.
macro_rules! scene_fields {
    ($($name:ident)*) => {
        #[allow(non_upper_case_globals)]
        pub(crate) mod scene_field {
            use crate::dom::attr::AttrDef;
            $(pub(crate) static $name: AttrDef = AttrDef { name: crate::object::unraw(stringify!($name)), apply: |_, _| {} };)*
        }
    };
}

scene_fields! {
    background ambient msaa tonemapping bloom position rotation scale visible spin transition projection fov near far
    lookAt orbit r#type color intensity range angle shadows geometry material animation vertices indices instances
    billboard name size data dataType dimension format code entry workgroups bindings uniforms
}

static SRC: AttrDef = AttrDef { name: "src", apply: |value, node| node.extra_mut().src = value.as_text().into_owned().into() };

/// The kind's own scene field `name`, when it is set (to a `T`).
#[cfg(any(feature = "scene3d", feature = "testing"))]
fn own<'a, T: 'static>(el: &'a El, names: &[&str], name: &str) -> Option<&'a T> {
    if names.contains(&name) { typed(el, name) } else { None }
}

/// The entity's `scene3d`: each scene field of its kind as native reads it, the `dataType` a
/// buffer's typed `data` names unless it sets one; none when no field is set.
#[cfg(any(feature = "scene3d", feature = "testing"))]
fn scene3d(el: &El, kind: &str) -> tarve_native::host::Scene3dProps {
    to_native::scene3d(el, fields(kind)).boxed()
}

/// Without the `scene3d` feature: what the kind's fields hold, as a fingerprint.
#[cfg(not(any(feature = "scene3d", feature = "testing")))]
fn scene3d(el: &El, kind: &str) -> tarve_native::host::Scene3dProps {
    use std::fmt::Write;
    use std::hash::{DefaultHasher, Hasher};
    struct Feed<'a>(&'a mut DefaultHasher);
    impl Write for Feed<'_> {
        fn write_str(&mut self, text: &str) -> std::fmt::Result {
            self.0.write(text.as_bytes());
            Ok(())
        }
    }
    let names = fields(kind);
    let mut hasher = DefaultHasher::new();
    for (def, value) in el.attrs() {
        if let (true, Some(field)) = (names.contains(&def.name), value.get::<SceneField>()) {
            let _ = write!(Feed(&mut hasher), "{}={field:?};", def.name);
        }
    }
    tarve_native::host::Scene3dSent::of(&hasher)
}

/// Native's `Scene3d` of the typed values, each read as native reads the same value's JSON
/// (`Number`): a number that is not finite as none, a count as a whole number.
#[cfg(any(feature = "scene3d", feature = "testing"))]
mod to_native {
    use super::*;
    use tarve_native::host::scene3d::{self as native, Number};

    fn real(value: f64) -> Option<f32> {
        Number::of(value)?.as_f32()
    }

    fn whole(value: f64) -> Option<u64> {
        Number::of(value)?.as_u64()
    }

    fn vec3(value: &[f64; 3]) -> Option<native::Vec3> {
        Some([real(value[0])?, real(value[1])?, real(value[2])?])
    }

    /// All of them, or none.
    fn reals(values: &[f64]) -> Option<Vec<f32>> {
        values.iter().map(|value| real(*value)).collect()
    }

    fn numbers(values: &[f64]) -> Vec<Option<Number>> {
        values.iter().map(|value| Number::of(*value)).collect()
    }

    fn scale(scale: &Scale) -> Option<native::Scale> {
        match scale {
            Scale::Uniform(scale) => real(*scale).map(native::Scale::Uniform),
            Scale::Axes(axes) => vec3(axes).map(native::Scale::Axes),
        }
    }

    fn transition(transition: &Transition) -> Option<native::Transition> {
        Some(native::Transition { duration: real(transition.duration?)?, easing: transition.easing.clone() })
    }

    fn ambient(ambient: &Ambient) -> native::Ambient {
        native::Ambient { color: ambient.color.clone(), intensity: ambient.intensity.and_then(real) }
    }

    fn orbit(orbit: &Orbit) -> Option<native::Orbit> {
        match orbit {
            Orbit::On(on) => on.then(native::Orbit::default),
            Orbit::With(options) => Some(native::Orbit {
                target: options.target.as_ref().and_then(|target| vec3(&target.0)),
                min_distance: options.min_distance.and_then(real),
                max_distance: options.max_distance.and_then(real),
                auto_rotate: options.auto_rotate.and_then(real),
            }),
        }
    }

    fn geometry(geometry: &Geometry) -> native::Geometry {
        native::Geometry {
            r#type: geometry.r#type.clone(),
            size: geometry.size.as_ref().and_then(|size| reals(&size.values)),
            radius: geometry.radius.and_then(real),
            segments: geometry.segments.and_then(whole),
            height: geometry.height.and_then(real),
            tube: geometry.tube.and_then(real),
            length: geometry.length.and_then(real),
        }
    }

    fn binding(binding: &Binding) -> native::Binding {
        match binding {
            Binding::Buffer { buffer, access, r#type } => native::Binding::buffer(buffer.clone(), access.as_deref(), r#type.clone()),
            Binding::Texture { texture, access } => native::Binding::texture(texture.clone(), access.as_deref()),
            Binding::Sampler { sampler, address } => native::Binding::sampler(sampler, address.as_deref()),
        }
    }

    /// By name, the last of a name.
    fn bindings(bindings: Option<&Bindings>) -> native::Bindings {
        bindings.into_iter().flat_map(|bindings| &bindings.0).map(|(name, value)| (name.clone(), binding(value))).collect()
    }

    /// By name, the last of a name; a name whose last is not a uniform left out.
    fn uniforms(uniforms: Option<&Uniforms>) -> native::Uniforms {
        let mut out = native::Uniforms::new();
        for (name, uniform) in uniforms.into_iter().flat_map(|uniforms| &uniforms.0) {
            let values = match uniform {
                Uniform::Number(value) => real(*value).map(|value| vec![value]),
                Uniform::Numbers(values) => reals(values).and_then(native::uniform),
            };
            match values {
                Some(values) => out.insert(name.clone(), values),
                None => out.remove(name),
            };
        }
        out
    }

    fn material(material: &Material) -> native::Material {
        native::Material {
            color: material.color.clone(),
            metallic: material.metallic.and_then(real),
            roughness: material.roughness.and_then(real),
            emissive: material.emissive.clone(),
            emissive_intensity: material.emissive_intensity.and_then(real),
            opacity: material.opacity.and_then(real),
            unlit: material.unlit,
            texture: material.texture.clone(),
            blend: material.blend.clone(),
            side: material.side.clone(),
            shader: material.shader.as_ref().and_then(|shader| {
                Some(native::Shader {
                    code: shader.code.clone()?,
                    fragment: shader.fragment.clone(),
                    vertex: shader.vertex.clone(),
                    bindings: bindings(shader.bindings.as_ref()),
                    uniforms: uniforms(shader.uniforms.as_ref()),
                })
            }),
        }
    }

    fn animation(animation: &Animation) -> native::Animation {
        native::Animation {
            clip: animation.clip.as_ref().and_then(|clip| match clip {
                Clip::Name(name) => Some(native::Clip::Name(name.clone())),
                Clip::Index(index) => whole(*index).map(native::Clip::Index),
            }),
            r#loop: animation.r#loop,
            speed: animation.speed.and_then(real),
            playing: animation.playing,
        }
    }

    fn size(size: &Size) -> Option<native::Size> {
        match size {
            Size::Bytes(bytes) => whole(*bytes).map(native::Size::Bytes),
            Size::Texels(texels) => Some(native::Size::texels(numbers(texels))),
        }
    }

    fn workgroups(workgroups: &Workgroups) -> Option<[u32; 3]> {
        match workgroups {
            Workgroups::X(x) => Number::of(*x).and_then(native::workgroups_x),
            Workgroups::Xyz(counts) => Some(native::workgroups_xyz(numbers(counts))),
        }
    }

    pub(super) fn scene3d(el: &El, names: &[&str]) -> native::Scene3d {
        let text = |name| own::<String>(el, names, name).cloned();
        let flag = |name| own::<bool>(el, names, name).copied();
        let real_of = |name| own::<f64>(el, names, name).and_then(|value| real(*value));
        let vec3_of = |name| own::<Vec3>(el, names, name).and_then(|value| vec3(&value.0));
        let data = own::<Numbers>(el, names, "data");
        let data_type = own::<String>(el, names, "dataType").map(String::as_str).or(data.and_then(|data| data.data_type));
        native::Scene3d {
            position: vec3_of("position"),
            rotation: vec3_of("rotation"),
            scale: own::<Scale>(el, names, "scale").and_then(scale),
            visible: flag("visible"),
            spin: vec3_of("spin"),
            transition: own::<Transition>(el, names, "transition").and_then(transition),
            background: text("background"),
            ambient: own::<Ambient>(el, names, "ambient").map(|value| Box::new(ambient(value))),
            msaa: own::<f64>(el, names, "msaa").and_then(|value| whole(*value)),
            tonemapping: flag("tonemapping"),
            bloom: flag("bloom"),
            projection: text("projection"),
            fov: real_of("fov"),
            near: real_of("near"),
            far: real_of("far"),
            look_at: vec3_of("lookAt"),
            orbit: own::<Orbit>(el, names, "orbit").and_then(orbit).map(Box::new),
            r#type: text("type"),
            color: text("color"),
            intensity: real_of("intensity"),
            range: real_of("range"),
            angle: real_of("angle"),
            shadows: flag("shadows"),
            geometry: own::<Geometry>(el, names, "geometry").map(|value| Box::new(geometry(value))),
            material: own::<Material>(el, names, "material").map(|value| Box::new(material(value))),
            animation: own::<Animation>(el, names, "animation").map(|value| Box::new(animation(value))),
            vertices: text("vertices"),
            indices: text("indices"),
            instances: own::<Numbers>(el, names, "instances").map(|copies| copies.values.iter().map(|value| real(*value).unwrap_or(0.0)).collect()),
            billboard: flag("billboard"),
            name: text("name"),
            size: own::<Size>(el, names, "size").and_then(size),
            data: data.map(|data| native::BufferData::typed(numbers(&data.values), data_type)),
            dimension: text("dimension"),
            format: text("format"),
            code: text("code"),
            entry: text("entry"),
            workgroups: own::<Workgroups>(el, names, "workgroups").and_then(workgroups),
            bindings: bindings(own::<Bindings>(el, names, "bindings")),
            uniforms: uniforms(own::<Uniforms>(el, names, "uniforms")),
        }
    }
}

/// `scene3d`; an entity's children must be entities (scene.ts `compileSceneNode`).
fn finish(dom: &Dom, el: &El, node: &mut NativeNode, _: &mut Style) {
    let kind = el.element_kind().map_or("", |kind| kind.native);
    node.extra_mut().scene3d = scene3d(el, kind);
    for item in dom.items(dom.key_of_wire(&node.id).unwrap_or_else(|| unreachable!("a compiled element"))) {
        let Item::Element(child) = item else {
            panic!("tarve: text cannot be inside a <{kind}>: a scene holds only entities.");
        };
        let child_kind = dom.get(child).and_then(El::element_kind).map_or("", |kind| kind.native);
        if !ENTITY_KINDS.contains(&child_kind) {
            panic!(
                "<{child_kind}> cannot be inside a <{kind}>: a scene holds only <group>, <camera>, <light>, <mesh>, <model>, <instances>, <buffer>, <texture> and <compute>."
            );
        }
    }
}

/// A scene's kind (`Scene`, `<scene>`).
pub(crate) const fn scene_kind(name: &'static str) -> Kind {
    Kind { finish: Some(finish), ..Kind::block(name, "scene") }
}

/// An entity's kind: native kind `native`, its props in `scene3d`.
pub(crate) const fn entity_kind(name: &'static str, native: &'static str) -> Kind {
    Kind { finish: Some(finish), ..Kind::block(name, native) }
}

/// The props of a scene (`Scene`, `<scene>`), as the `SCENE` table of `$tag`'s builder.
macro_rules! scene_props {
    ($tag:ty) => {
        $crate::surface::props! {
            impl $crate::elements::ElementProps<$tag> => SCENE {
                /// The clear colour (transparent by default).
                pub fn background(self, color: impl $crate::props::IntoProp<$crate::props::Prop<String>>) -> Self {
                    $crate::components::scene::set_field(self.element(), &$crate::components::scene::scene_field::background, color.into_prop());
                    self
                }

                /// `{ color, intensity }`.
                {object: $crate::components::scene::Ambient}
                pub fn ambient(self, ambient: impl $crate::props::IntoProp<$crate::props::Prop<$crate::components::scene::Ambient>>) -> Self {
                    $crate::components::scene::set_field(self.element(), &$crate::components::scene::scene_field::ambient, ambient.into_prop());
                    self
                }

                /// Samples per pixel (4 by default).
                [1, 4]
                pub fn msaa(self, msaa: impl $crate::props::IntoProp<$crate::props::Prop<f64>>) -> Self {
                    $crate::components::scene::set_field(self.element(), &$crate::components::scene::scene_field::msaa, msaa.into_prop());
                    self
                }

                /// On by default.
                pub fn tonemapping(self, on: impl $crate::props::IntoProp<$crate::props::Prop<bool>>) -> Self {
                    $crate::components::scene::set_field(self.element(), &$crate::components::scene::scene_field::tonemapping, on.into_prop());
                    self
                }

                pub fn bloom(self, on: impl $crate::props::IntoProp<$crate::props::Prop<bool>>) -> Self {
                    $crate::components::scene::set_field(self.element(), &$crate::components::scene::scene_field::bloom, on.into_prop());
                    self
                }

                /// The scene cannot render (no 3D in this build, no GPU, a failure of the renderer).
                pub fn onError(self, f: impl FnMut($crate::components::ModelErrorEvent) + 'static) -> Self {
                    self.element().on($crate::event::ON_SCENE_ERROR, f);
                    self
                }
            }
        }
    };
}
pub(crate) use scene_props;

/// Writes a scene field (`scene_props!`'s setters).
pub(crate) fn set_field<T: SceneValue + 'static>(el: &Element, def: &'static AttrDef, value: Prop<T>) {
    field(el, def, value);
}

crate::elements::tag!(SceneTag, "Scene", scene_kind("Scene"), [SCENE, OWN]);

scene_props!(SceneTag);

pub type SceneProps = ElementProps<SceneTag>;

/// A laid-out box rendering the 3D entities inside it.
#[allow(non_snake_case)]
pub fn Scene(props: SceneProps) -> Node {
    props.into_node()
}

props! {
    impl ElementProps<SceneTag> => OWN {
        /// Its entities.
        pub fn children<V: View>(self, children: impl FnOnce() -> V) -> Self {
            self.lazy_children(children)
        }
    }
}

/// An entity's tag.
#[doc(hidden)]
pub trait Entity: Tag {}
/// An entity placed in 3D (no GPU resource): a transform and child entities.
#[doc(hidden)]
pub trait Placed: Entity {}
/// A mesh, model or instances: native picking.
#[doc(hidden)]
pub trait Pickable: Entity {}
/// What reports `onError`: a mesh, model or instances (its texture), a GPU resource or pass.
#[doc(hidden)]
pub trait Failing: Entity {}
#[doc(hidden)]
pub trait Shaped: Entity {}
#[doc(hidden)]
pub trait Painted: Entity {}
#[doc(hidden)]
pub trait CameraEntity: Entity {}
#[doc(hidden)]
pub trait LightEntity: Entity {}
#[doc(hidden)]
pub trait ModelEntity: Entity {}
#[doc(hidden)]
pub trait InstancesEntity: Entity {}
/// A buffer or texture: shared with shaders by name, with a size.
#[doc(hidden)]
pub trait Resource: Entity {}
#[doc(hidden)]
pub trait BufferEntity: Entity {}
#[doc(hidden)]
pub trait TextureEntity: Entity {}
#[doc(hidden)]
pub trait ComputeEntity: Entity {}

/// The builder of an entity.
pub struct EntityProps<T: Entity> {
    el: Element,
    enter: Option<Callback<ScenePointerEvent>>,
    leave: Option<Callback<ScenePointerEvent>>,
    tag: PhantomData<T>,
}

impl<T: Entity> Props for EntityProps<T> {
    type Builder = Self;
    const ELEMENT: bool = true;
    fn builder() -> Self {
        Self { el: Element::new(T::kind()), enter: None, leave: None, tag: PhantomData }
    }
}

impl<T: Entity> crate::object::BuiltIn for EntityProps<T> {}

impl<T: Entity> Build for EntityProps<T> {
    type Output = Self;
    fn build(self) -> Self {
        self
    }
}

impl<T: Entity> EntityProps<T> {
    /// The entity's node (scene.ts `expandScene`'s checks first).
    pub fn into_node(self) -> Node {
        let Self { el, enter, leave, .. } = self;
        let key = el.key();
        let kind = T::kind().native;
        dom::with(|dom| {
            let Some(own) = dom.get(key) else {
                return;
            };
            let has = |name: &str| own.attr(name).is_some();
            if matches!(kind, "mesh" | "instances") && !typed::<Geometry>(own, "geometry").is_some_and(|geometry| geometry.r#type.is_some()) {
                panic!("<{kind}> needs a geometry such as {{ type: \"box\" }}.");
            }
            if kind == "light" && !has("type") {
                panic!("<light> needs a type: \"directional\", \"point\" or \"spot\".");
            }
            if matches!(kind, "buffer" | "texture") && !typed::<String>(own, "name").is_some_and(|name| !name.is_empty()) {
                panic!("<{kind}> needs a name: what shaders bind it by.");
            }
            if kind == "texture" && !typed::<Size>(own, "size").is_some_and(|size| matches!(size, Size::Texels(texels) if (2..=3).contains(&texels.len()))) {
                panic!("<texture> needs a size: [width, height] or [width, height, depth].");
            }
            if kind == "compute" && !typed::<String>(own, "code").is_some_and(|code| !code.is_empty()) {
                panic!("<compute> needs code: WGSL with its entry point.");
            }
            if typed::<Material>(own, "material").and_then(|material| material.shader.as_ref()).is_some_and(|shader| shader.code.is_none()) {
                panic!("<{kind}> material.shader needs code: WGSL with its fragment function.");
            }
            if kind == "instances" {
                let count = typed::<Numbers>(own, "instances").map(|instances| instances.values.len());
                if count.is_none_or(|count| count % 7 != 0) {
                    let got = count.map_or_else(|| "none".to_string(), |count| count.to_string());
                    panic!("<instances> takes 7 numbers per copy (x, y, z, rx, ry, rz, scale); got {got}.");
                }
            }
            if kind == "model" && own.attr("src").is_none_or(|src| src.as_text().is_empty()) {
                panic!("<model> needs a src: a .glb or .gltf file.");
            }
        });
        if enter.is_some() || leave.is_some() {
            el.on(ON_SCENE_HOVER, move |(entered, index): (bool, Option<u32>)| {
                let callback = if entered { &enter } else { &leave };
                if let Some(callback) = callback {
                    callback.call(ScenePointerEvent { id: dom::with(|dom| dom.native_id(key)), index });
                }
            });
        }
        el.into_node()
    }

    fn field<V: SceneValue + 'static>(self, def: &'static AttrDef, value: Prop<V>) -> Self {
        field(&self.el, def, value);
        self
    }
}

/// The body of an entity's `Tag` impl: `impl Tag for MeshTag { entity_tag!(MeshTag, "Mesh",
/// "mesh", [PLACED, MESH]); }` (on one line: build.rs lists the tags of `impl .. Tag for` lines).
macro_rules! entity_tag {
    ($tag:ident, $tsx:literal, $native:literal, [$($table:ident),*]) => {
        type State = ();

        fn kind() -> &'static $crate::dom::kind::Kind {
            static KIND: $crate::dom::kind::Kind = $crate::components::scene::entity_kind($tsx, $native);
            &KIND
        }

        const INFO: &'static $crate::surface::TagInfo = &$crate::surface::TagInfo {
            name: $tsx,
            props: &[$crate::components::scene::EntityProps::<$tag>::ENTITY $(, $crate::components::scene::EntityProps::<$tag>::$table)*],
        };
    };
}
pub(crate) use entity_tag;

props! {
    impl EntityProps<T> where [T: Entity] => ENTITY {
        /// Its node's id (the path to it by default).
        pub fn id(self, id: impl IntoProp<Prop<String>>) -> Self {
            self.el.id(id.into_prop());
            self
        }

        /// Its identity among what a region builds: built again with the same key, it keeps its
        /// native node wherever it moved (`rerun`).
        pub fn key<K: Hash>(self, key: K) -> Self {
            crate::rerun::key(crate::keyed::hash(&key));
            self
        }
    }
}

props! {
    impl EntityProps<T> where [T: Placed] => PLACED {
        pub fn position(self, position: impl IntoProp<Prop<Vec3>>) -> Self {
            self.field(&scene_field::position, position.into_prop())
        }

        /// Euler radians, XYZ order.
        pub fn rotation(self, rotation: impl IntoProp<Prop<Vec3>>) -> Self {
            self.field(&scene_field::rotation, rotation.into_prop())
        }

        /// A number, or one per axis.
        pub fn scale(self, scale: impl IntoProp<Prop<Scale>>) -> Self {
            self.field(&scene_field::scale, scale.into_prop())
        }

        pub fn visible(self, visible: impl IntoProp<Prop<bool>>) -> Self {
            self.field(&scene_field::visible, visible.into_prop())
        }

        /// Radians per second about each axis, turned natively.
        pub fn spin(self, spin: impl IntoProp<Prop<Vec3>>) -> Self {
            self.field(&scene_field::spin, spin.into_prop())
        }

        /// Changes of `position`, `rotation` and `scale` animate natively.
        {object: Transition}
        pub fn transition(self, transition: impl IntoProp<Prop<Transition>>) -> Self {
            self.field(&scene_field::transition, transition.into_prop())
        }

        /// Entities placed relative to it.
        pub fn children(self, children: impl View) -> Self {
            self.el.children(children);
            self
        }
    }
}

props! {
    impl EntityProps<T> where [T: Pickable] => PICKABLE {
        pub fn onClick(self, f: impl Fn(ScenePointerEvent) + 'static) -> Self {
            let key = self.el.key();
            self.el.on(ON_SCENE_CLICK, move |index: Option<u32>| f(ScenePointerEvent { id: dom::with(|dom| dom.native_id(key)), index }));
            self
        }

        pub fn onPointerEnter(mut self, f: impl Fn(ScenePointerEvent) + 'static) -> Self {
            self.enter = Some(Callback::new(f));
            self
        }

        pub fn onPointerLeave(mut self, f: impl Fn(ScenePointerEvent) + 'static) -> Self {
            self.leave = Some(Callback::new(f));
            self
        }
    }
}

props! {
    impl EntityProps<T> where [T: Failing] => FAILING {
        /// It cannot be made (a texture that does not load, a size or WGSL the GPU refuses).
        pub fn onError(self, f: impl FnMut(ModelErrorEvent) + 'static) -> Self {
            self.el.on(ON_SCENE_ERROR, f);
            self
        }
    }
}

props! {
    impl EntityProps<T> where [T: Shaped] => SHAPED {
        /// A built-in shape: `{ type: "box" }`, `"sphere"`, `"plane"`, `"cylinder"`, `"torus"`,
        /// `"capsule"`.
        {object: Geometry}
        pub fn geometry(self, geometry: impl IntoProp<Prop<Geometry>>) -> Self {
            self.field(&scene_field::geometry, geometry.into_prop())
        }
    }
}

props! {
    impl EntityProps<T> where [T: Painted] => PAINTED {
        {object: Material}
        pub fn material(self, material: impl IntoProp<Prop<Material>>) -> Self {
            let material = material.into_prop().map(|mut material: Material| {
                material.texture = material.texture.map(|texture| super::image::asset_path(&texture));
                material
            });
            self.field(&scene_field::material, material)
        }
    }
}

props! {
    impl EntityProps<T> where [T: CameraEntity] => CAMERA {
        ["orthographic", "perspective"]
        pub fn projection(self, projection: impl IntoProp<Prop<String>>) -> Self {
            self.field(&scene_field::projection, projection.into_prop())
        }

        /// Degrees (50 by default).
        pub fn fov(self, fov: impl IntoProp<Prop<f64>>) -> Self {
            self.field(&scene_field::fov, fov.into_prop())
        }

        pub fn near(self, near: impl IntoProp<Prop<f64>>) -> Self {
            self.field(&scene_field::near, near.into_prop())
        }

        pub fn far(self, far: impl IntoProp<Prop<f64>>) -> Self {
            self.field(&scene_field::far, far.into_prop())
        }

        pub fn lookAt(self, target: impl IntoProp<Prop<Vec3>>) -> Self {
            self.field(&scene_field::lookAt, target.into_prop())
        }

        /// Drag rotates, wheel zooms, right-drag pans: `true`, or `{ target, minDistance,
        /// maxDistance, autoRotate }`.
        {object: OrbitOptions}
        pub fn orbit(self, orbit: impl IntoProp<Prop<Orbit>>) -> Self {
            self.field(&scene_field::orbit, orbit.into_prop())
        }
    }
}

props! {
    impl EntityProps<T> where [T: LightEntity] => LIGHT {
        ["directional", "point", "spot"]
        pub fn r#type(self, kind: impl IntoProp<Prop<String>>) -> Self {
            self.field(&scene_field::r#type, kind.into_prop())
        }

        pub fn color(self, color: impl IntoProp<Prop<String>>) -> Self {
            self.field(&scene_field::color, color.into_prop())
        }

        /// Lux for a directional light, lumens for point and spot.
        pub fn intensity(self, intensity: impl IntoProp<Prop<f64>>) -> Self {
            self.field(&scene_field::intensity, intensity.into_prop())
        }

        pub fn range(self, range: impl IntoProp<Prop<f64>>) -> Self {
            self.field(&scene_field::range, range.into_prop())
        }

        /// A spot's cone, radians.
        pub fn angle(self, angle: impl IntoProp<Prop<f64>>) -> Self {
            self.field(&scene_field::angle, angle.into_prop())
        }

        pub fn shadows(self, shadows: impl IntoProp<Prop<bool>>) -> Self {
            self.field(&scene_field::shadows, shadows.into_prop())
        }
    }
}

props! {
    impl EntityProps<T> where [T: ModelEntity] => MODEL {
        /// A `.glb`/`.gltf` file.
        pub fn src(self, src: impl IntoProp<Prop<String>>) -> Self {
            self.el.attr(&SRC, src.into_prop().map(|src: String| super::image::asset_path(&src)));
            self
        }

        /// `{ clip, loop, speed, playing }`.
        {object: Animation}
        pub fn animation(self, animation: impl IntoProp<Prop<Animation>>) -> Self {
            self.field(&scene_field::animation, animation.into_prop())
        }

        /// A `<buffer>`'s name: each frame its meshes' world-space vertex positions go into it.
        pub fn vertices(self, buffer: impl IntoProp<Prop<String>>) -> Self {
            self.field(&scene_field::vertices, buffer.into_prop())
        }

        /// A `<buffer>`'s name: its triangles go into it as `u32` indices of `vertices`'.
        pub fn indices(self, buffer: impl IntoProp<Prop<String>>) -> Self {
            self.field(&scene_field::indices, buffer.into_prop())
        }

        pub fn onLoad(self, f: impl FnMut(ModelLoadEvent) + 'static) -> Self {
            self.el.on(ON_SCENE_LOAD, f);
            self
        }
    }
}

props! {
    impl EntityProps<T> where [T: InstancesEntity] => INSTANCES {
        /// 7 numbers per copy: `x, y, z, rx, ry, rz, uniformScale`.
        pub fn instances(self, instances: impl IntoProp<Prop<Numbers>>) -> Self {
            self.field(&scene_field::instances, instances.into_prop())
        }

        /// Every copy faces the camera.
        pub fn billboard(self, billboard: impl IntoProp<Prop<bool>>) -> Self {
            self.field(&scene_field::billboard, billboard.into_prop())
        }
    }
}

props! {
    impl EntityProps<T> where [T: Resource] => RESOURCE {
        /// What shaders bind it by.
        pub fn name(self, name: impl IntoProp<Prop<String>>) -> Self {
            self.field(&scene_field::name, name.into_prop())
        }

        /// A buffer's bytes; a texture's `[width, height]` or `[width, height, depth]`.
        pub fn size(self, size: impl IntoProp<Prop<Size>>) -> Self {
            self.field(&scene_field::size, size.into_prop())
        }
    }
}

props! {
    impl EntityProps<T> where [T: BufferEntity] => BUFFER {
        /// What it starts with; a `Vec<u32>` or `Vec<i32>` sets `dataType`.
        pub fn data(self, data: impl IntoProp<Prop<Numbers>>) -> Self {
            self.field(&scene_field::data, data.into_prop())
        }

        ["f32", "i32", "u32"]
        pub fn dataType(self, data_type: impl IntoProp<Prop<String>>) -> Self {
            self.field(&scene_field::dataType, data_type.into_prop())
        }
    }
}

props! {
    impl EntityProps<T> where [T: TextureEntity] => TEXTURE {
        ["2d", "3d"]
        pub fn dimension(self, dimension: impl IntoProp<Prop<String>>) -> Self {
            self.field(&scene_field::dimension, dimension.into_prop())
        }

        ["r32float", "rg32float", "rgba16float", "rgba32float", "rgba8unorm"]
        pub fn format(self, format: impl IntoProp<Prop<String>>) -> Self {
            self.field(&scene_field::format, format.into_prop())
        }
    }
}

props! {
    impl EntityProps<T> where [T: ComputeEntity] => COMPUTE {
        /// WGSL with its entry point.
        pub fn code(self, code: impl IntoProp<Prop<String>>) -> Self {
            self.field(&scene_field::code, code.into_prop())
        }

        /// The entry point (`main` by default).
        pub fn entry(self, entry: impl IntoProp<Prop<String>>) -> Self {
            self.field(&scene_field::entry, entry.into_prop())
        }

        /// `x`, or `[x, y, z]`.
        pub fn workgroups(self, workgroups: impl IntoProp<Prop<Workgroups>>) -> Self {
            self.field(&scene_field::workgroups, workgroups.into_prop())
        }

        /// Its bindings by WGSL name: `{{ field: { texture: "field" } }}`.
        {object: Bindings}
        pub fn bindings(self, bindings: impl IntoProp<Prop<Bindings>>) -> Self {
            self.field(&scene_field::bindings, bindings.into_prop())
        }

        /// Its uniform block by name: `{{ time: 0.5 }}`.
        {object: Uniforms}
        pub fn uniforms(self, uniforms: impl IntoProp<Prop<Uniforms>>) -> Self {
            self.field(&scene_field::uniforms, uniforms.into_prop())
        }
    }
}

/// Entities: each a tag type, its marker traits and its function.
macro_rules! entities {
    ($($(#[$meta:meta])* $name:ident($tag:ident: $($trait:ident)*);)*) => {$(
        pub struct $tag;

        impl Entity for $tag {}
        $(impl $trait for $tag {})*

        $(#[$meta])*
        #[allow(non_snake_case)]
        pub fn $name(props: EntityProps<$tag>) -> Node {
            props.into_node()
        }
    )*};
}
pub(crate) use entities;

entities! {
    /// Moves, turns and scales the entities inside it together.
    Group(GroupTag: Placed);
    /// The first in document order views the scene.
    Camera(CameraTag: Placed CameraEntity);
    Light(LightTag: Placed LightEntity);
    /// A built-in shape.
    Mesh(MeshTag: Placed Pickable Failing Shaped Painted);
    /// A glTF file, with its animations.
    Model(ModelTag: Placed Pickable Failing Painted ModelEntity);
    /// Many copies of one shape in one draw.
    Instances(InstancesTag: Placed Pickable Failing Shaped Painted InstancesEntity);
    /// A GPU storage buffer the scene's shaders bind by name.
    GpuBuffer(GpuBufferTag: Failing Resource BufferEntity);
    /// A 2D or 3D GPU texture the scene's shaders bind by name.
    GpuTexture(GpuTextureTag: Failing Resource TextureEntity);
    /// A WGSL compute pass run each frame before the scene is drawn.
    Compute(ComputeTag: Failing ComputeEntity);
}

impl Tag for GroupTag { entity_tag!(GroupTag, "Group", "group", [PLACED]); }
impl Tag for CameraTag { entity_tag!(CameraTag, "Camera", "camera", [PLACED, CAMERA]); }
impl Tag for LightTag { entity_tag!(LightTag, "Light", "light", [PLACED, LIGHT]); }
impl Tag for MeshTag { entity_tag!(MeshTag, "Mesh", "mesh", [PLACED, PICKABLE, FAILING, SHAPED, PAINTED]); }
impl Tag for ModelTag { entity_tag!(ModelTag, "Model", "model", [PLACED, PICKABLE, FAILING, PAINTED, MODEL]); }
impl Tag for InstancesTag { entity_tag!(InstancesTag, "Instances", "instances", [PLACED, PICKABLE, FAILING, SHAPED, PAINTED, INSTANCES]); }
impl Tag for GpuBufferTag { entity_tag!(GpuBufferTag, "GpuBuffer", "buffer", [FAILING, RESOURCE, BUFFER]); }
impl Tag for GpuTextureTag { entity_tag!(GpuTextureTag, "GpuTexture", "texture", [FAILING, RESOURCE, TEXTURE]); }
impl Tag for ComputeTag { entity_tag!(ComputeTag, "Compute", "compute", [FAILING, COMPUTE]); }

#[cfg(test)]
mod tests {
    use super::*;
    use crate::prelude::*;
    use crate::testing::Headless;
    use serde_json::json;
    use tarve_native::host::{Click, Event, Hover, SceneEvent};

    #[test]
    fn entities_write_their_props_into_scene3d() {
        let mut app = Headless::new(
            || {
                view! {
                    <Scene id="world" background="#101010" ambient={{ color: "#ffffff", intensity: 0.3 }} bloom msaa={4} style={{ width: 300, height: 200 }}>
                        <Camera id="eye" position={[0, 1, 5]} fov={60} near={0.1} lookAt={[0, 0, 0]} projection="perspective" orbit={{ minDistance: 2, maxDistance: 10 }} />
                        <Group id="g" position={[1, 0, 0]} scale={2} transition={{ duration: 300 }}>
                            <Mesh id="box" geometry={{ r#type: "box", size: vec![1.0, 2.0, 1.0] }} material={{ color: "#ff0000", metallic: 0.5 }} />
                        </Group>
                        <Model id="duck" src="duck.glb" animation={{ clip: "walk", r#loop: true, speed: 2.0 }} />
                        <Instances id="stars" geometry={{ r#type: "box" }} instances={vec![0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 1.0]} billboard />
                        <GpuBuffer id="verts" name="verts" data={vec![1u32, 2, 3]} />
                        <GpuTexture id="field" name="field" size={[8, 8]} format="r32float" />
                        <Compute id="step" code="@compute @workgroup_size(1) fn main() {}" workgroups={[1, 1, 1]} uniforms={[("time", 1.0)]}
                            bindings={[("field", Binding::Texture { texture: "field".into(), access: Some("write".into()) })]} />
                    </Scene>
                }
            },
            None,
        );
        let scene3d = |app: &mut Headless, id: &str| app.node(id).unwrap().extra().scene3d.clone();
        let json = |value: serde_json::Value| serde_json::from_value::<tarve_native::host::scene3d::Scene3d>(value).unwrap().boxed();
        assert_eq!(scene3d(&mut app, "world"), json(json!({ "background": "#101010", "ambient": { "color": "#ffffff", "intensity": 0.3 }, "bloom": true, "msaa": 4 })));
        assert_eq!(
            scene3d(&mut app, "eye"),
            json(json!({ "position": [0, 1, 5], "fov": 60, "near": 0.1, "lookAt": [0, 0, 0], "projection": "perspective", "orbit": { "minDistance": 2, "maxDistance": 10 } }))
        );
        assert_eq!(scene3d(&mut app, "g"), json(json!({ "position": [1, 0, 0], "scale": 2, "transition": { "duration": 300 } })));
        assert_eq!(scene3d(&mut app, "box"), json(json!({ "geometry": { "type": "box", "size": [1, 2, 1] }, "material": { "color": "#ff0000", "metallic": 0.5 } })));
        let duck = app.node("duck").unwrap();
        assert_eq!((duck.extra().src.as_str(), &duck.extra().scene3d), (super::super::image::asset_path("duck.glb").as_str(), &json(json!({ "animation": { "clip": "walk", "loop": true, "speed": 2 } }))));
        assert_eq!(scene3d(&mut app, "stars"), json(json!({ "geometry": { "type": "box" }, "instances": [0, 0, 0, 0, 0, 0, 1], "billboard": true })));
        assert_eq!(scene3d(&mut app, "verts"), json(json!({ "name": "verts", "data": [1, 2, 3], "dataType": "u32" })));
        assert_eq!(scene3d(&mut app, "field"), json(json!({ "name": "field", "size": [8, 8], "format": "r32float" })));
        assert_eq!(
            scene3d(&mut app, "step"),
            json(json!({ "code": "@compute @workgroup_size(1) fn main() {}", "workgroups": [1, 1, 1], "uniforms": { "time": 1 }, "bindings": { "field": { "texture": "field", "access": "write" } } }))
        );
    }

    #[test]
    fn values_native_cannot_take_read_as_their_json_reads() {
        let mut app = Headless::new(
            || {
                view! {
                    <Scene id="world" msaa={2.5}>
                        <Camera id="eye" fov={f64::NAN} near={1e39} orbit={false} position={[0.0, f64::INFINITY, 0.0]} />
                        <Group id="g" transition={{ easing: "linear" }} scale={[1.0, f64::NAN, 1.0]} rotation={[0.5, 0.0, -0.0]} />
                        <GpuBuffer id="ints" name="ints" data={vec![-1i32, 2]} />
                        <GpuTexture id="t" name="t" size={[0, 4]} />
                        <Compute id="c" code="x" workgroups={[2, -1, 3, 4]}
                            uniforms={Uniforms(vec![("v".into(), Uniform::Numbers(vec![1.0; 5])), ("w".into(), Uniform::Number(2.0)), ("w".into(), Uniform::Number(3.5))])}
                            bindings={[("a", Binding::Texture { texture: "x".into(), access: None }), ("a", Binding::Sampler { sampler: "nearest".into(), address: Some("repeat".into()) })]} />
                    </Scene>
                }
            },
            None,
        );
        let scene3d = |app: &mut Headless, id: &str| app.node(id).unwrap().extra().scene3d.clone();
        let json = |value: serde_json::Value| serde_json::from_value::<tarve_native::host::scene3d::Scene3d>(value).unwrap().boxed();
        assert_eq!(scene3d(&mut app, "world"), json(json!({ "msaa": 2.5 })));
        assert_eq!(scene3d(&mut app, "world"), None, "no field native takes");
        assert_eq!(scene3d(&mut app, "eye"), json(json!({ "fov": null, "near": 1e39, "orbit": false, "position": [0, null, 0] })));
        assert_eq!(scene3d(&mut app, "g"), json(json!({ "transition": { "easing": "linear" }, "scale": [1, null, 1], "rotation": [0.5, 0, 0] })));
        assert_eq!(scene3d(&mut app, "ints"), json(json!({ "name": "ints", "data": [-1, 2], "dataType": "i32" })));
        assert_eq!(scene3d(&mut app, "t"), json(json!({ "name": "t", "size": [0, 4] })));
        assert_eq!(
            scene3d(&mut app, "c"),
            json(json!({ "code": "x", "workgroups": [2, -1, 3, 4], "uniforms": { "v": [1, 1, 1, 1, 1], "w": 3.5 }, "bindings": { "a": { "sampler": "nearest", "address": "repeat" } } }))
        );
    }

    #[test]
    fn picks_and_loads_reach_their_handlers() {
        let heard = signal(Vec::<String>::new());
        let mut app = Headless::new(
            move || {
                let hear = move |what: String| heard.update(|heard| heard.push(what));
                view! {
                    <Scene>
                        <Instances id="stars" geometry={{ r#type: "box" }} instances={vec![0.0; 14]}
                            onClick={move |event: ScenePointerEvent| hear(format!("click {} {:?}", event.id, event.index))}
                            onPointerEnter={move |event: ScenePointerEvent| hear(format!("enter {:?}", event.index))}
                            onPointerLeave={move |event: ScenePointerEvent| hear(format!("leave {:?}", event.index))} />
                        <Model id="duck" src="duck.glb" onLoad={move |load: ModelLoadEvent| hear(format!("load {:?} {}", load.clips, load.vertices))}
                            onError={move |error: ModelErrorEvent| hear(format!("error {}", error.message))} />
                    </Scene>
                }
            },
            None,
        );
        app.send(Event::Click(Click { id: "stars".into(), index: Some(1), pointer: None }), false);
        app.send(Event::Hover(Hover { entered: true, id: "stars".into(), index: Some(0) }), false);
        app.send(Event::Hover(Hover { entered: false, id: "stars".into(), index: Some(0) }), false);
        let loaded = SceneEvent { clips: Some(vec!["walk".into()]), event: "loaded", id: "duck".into(), message: None, triangles: Some(4), vertices: Some(8) };
        app.send(Event::Scene(loaded), false);
        app.send(Event::Scene(SceneEvent { clips: None, event: "error", id: "duck".into(), message: Some("bad file".into()), triangles: None, vertices: None }), false);
        assert_eq!(heard.get_untracked(), ["click stars Some(1)", "enter Some(0)", "leave Some(0)", "load [\"walk\"] 8", "error bad file"]);
    }

    #[test]
    #[should_panic(expected = "<instances> takes 7 numbers per copy (x, y, z, rx, ry, rz, scale); got 3.")]
    fn instances_take_seven_numbers_a_copy() {
        let _ = Headless::new(|| view! { <Scene><Instances geometry={{ r#type: "box" }} instances={vec![0.0; 3]} /></Scene> }, None);
    }
}
