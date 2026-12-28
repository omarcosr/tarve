//! A node's `scene3d`: a `<scene>`'s settings and its entities', GPU resources' and compute
//! passes' properties (packages/core/src/scene.ts `FIELDS`). TypeScript and Go send it as JSON or
//! wire values, read into these types once as the node arrives; a Rust app builds them. A field is
//! `None` when it is absent or not of its type, and the scene reads it as its default
//! (`scene3d::props`): the app's types check the values before they are sent.
use serde::de::{Deserializer, IgnoredAny, MapAccess, SeqAccess, Visitor};
use serde::ser::{SerializeMap, Serializer};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::fmt;
use std::marker::PhantomData;

/// Three numbers: a position, Euler radians (XYZ), a scale per axis.
pub type Vec3 = [f32; 3];

/// A shader's or compute pass's bindings, by the name its WGSL declares each under.
pub type Bindings = BTreeMap<String, Binding>;

/// The uniform block (`uniforms.<name>` in WGSL): 1 to 4 numbers each (`f32`, `vec2/3/4<f32>`)
/// or 16 (`mat4x4<f32>`, column by column).
pub type Uniforms = BTreeMap<String, Vec<f32>>;

/// Every field a scene node carries; each kind reads its own (`scene.ts` `FIELDS`). The groups only
/// some kinds set are boxed: a node keeps one of these per entity.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Scene3d {
    pub position: Option<Vec3>,
    pub rotation: Option<Vec3>,
    pub scale: Option<Scale>,
    pub visible: Option<bool>,
    /// Radians per second about each axis.
    pub spin: Option<Vec3>,
    pub transition: Option<Transition>,
    /// `<scene>`'s CSS colour behind everything.
    pub background: Option<String>,
    pub ambient: Option<Box<Ambient>>,
    pub msaa: Option<u64>,
    pub tonemapping: Option<bool>,
    pub bloom: Option<bool>,
    /// `<camera>`: `perspective` or `orthographic`.
    pub projection: Option<String>,
    pub fov: Option<f32>,
    pub near: Option<f32>,
    pub far: Option<f32>,
    pub look_at: Option<Vec3>,
    /// Drag rotates and the wheel zooms about a target; `None` when off.
    pub orbit: Option<Box<Orbit>>,
    /// `<light>`: `directional`, `point` or `spot`.
    pub r#type: Option<String>,
    pub color: Option<String>,
    pub intensity: Option<f32>,
    pub range: Option<f32>,
    pub angle: Option<f32>,
    pub shadows: Option<bool>,
    pub geometry: Option<Box<Geometry>>,
    pub material: Option<Box<Material>>,
    pub animation: Option<Box<Animation>>,
    /// `<model>`: the `<buffer>` its world-space vertex positions are written to each frame.
    pub vertices: Option<String>,
    /// `<model>`: the `<buffer>` its triangles' vertex indices are written to.
    pub indices: Option<String>,
    /// `<instances>`' copies: position, Euler rotation and uniform scale, 7 numbers each.
    pub instances: Option<Vec<f32>>,
    pub billboard: Option<bool>,
    /// A `<buffer>`'s or `<texture>`'s name, as shaders bind it.
    pub name: Option<String>,
    pub size: Option<Size>,
    /// A `<buffer>`'s contents at the start (`data` and `dataType`).
    pub data: Option<BufferData>,
    /// `<texture>`: `2d` or `3d`.
    pub dimension: Option<String>,
    pub format: Option<String>,
    /// `<compute>`'s WGSL.
    pub code: Option<String>,
    pub entry: Option<String>,
    /// Workgroups dispatched along x, y and z.
    pub workgroups: Option<[u32; 3]>,
    pub bindings: Bindings,
    pub uniforms: Uniforms,
}

impl Scene3d {
    /// No field set, as `Default`: what a node without `scene3d` reads as.
    pub const EMPTY: Self = Self {
        position: None,
        rotation: None,
        scale: None,
        visible: None,
        spin: None,
        transition: None,
        background: None,
        ambient: None,
        msaa: None,
        tonemapping: None,
        bloom: None,
        projection: None,
        fov: None,
        near: None,
        far: None,
        look_at: None,
        orbit: None,
        r#type: None,
        color: None,
        intensity: None,
        range: None,
        angle: None,
        shadows: None,
        geometry: None,
        material: None,
        animation: None,
        vertices: None,
        indices: None,
        instances: None,
        billboard: None,
        name: None,
        size: None,
        data: None,
        dimension: None,
        format: None,
        code: None,
        entry: None,
        workgroups: None,
        bindings: BTreeMap::new(),
        uniforms: BTreeMap::new(),
    };

    /// For a node: `None` when no field is set (TypeScript sends `{}` for an entity without props).
    pub fn boxed(self) -> Option<Box<Self>> {
        (self != Self::EMPTY).then(|| Box::new(self))
    }
}

/// A node's `scene3d` read from JSON (`Scene3d::boxed`).
pub(crate) fn props<'de, D: Deserializer<'de>>(
    deserializer: D,
) -> Result<Option<Box<Scene3d>>, D::Error> {
    Scene3d::deserialize(deserializer).map(Scene3d::boxed)
}

/// A uniform scale or one per axis.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Scale {
    Uniform(f32),
    Axes(Vec3),
}

/// Changes of the transform animate over `duration` ms (`easing`: a CSS timing function name).
#[derive(Clone, Debug, PartialEq)]
pub struct Transition {
    pub duration: f32,
    pub easing: Option<String>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Ambient {
    pub color: Option<String>,
    pub intensity: Option<f32>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Orbit {
    pub target: Option<Vec3>,
    pub min_distance: Option<f32>,
    pub max_distance: Option<f32>,
    /// Radians per second about the target while nobody drags.
    pub auto_rotate: Option<f32>,
}

/// `box` (by default), `sphere`, `plane`, `cylinder`, `torus` or `capsule`, and its measures.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Geometry {
    pub r#type: Option<String>,
    /// A box's three sides, a plane's two.
    pub size: Option<Vec<f32>>,
    pub radius: Option<f32>,
    pub segments: Option<u64>,
    pub height: Option<f32>,
    pub tube: Option<f32>,
    pub length: Option<f32>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Material {
    pub color: Option<String>,
    pub metallic: Option<f32>,
    pub roughness: Option<f32>,
    pub emissive: Option<String>,
    pub emissive_intensity: Option<f32>,
    pub opacity: Option<f32>,
    pub unlit: Option<bool>,
    /// An image file's path.
    pub texture: Option<String>,
    /// `normal`, `alpha` or `additive`.
    pub blend: Option<String>,
    /// `front`, `back` or `double`.
    pub side: Option<String>,
    pub shader: Option<Shader>,
}

/// The app's WGSL drawing a surface in place of the PBR one.
#[derive(Clone, Debug, PartialEq)]
pub struct Shader {
    pub code: String,
    pub fragment: Option<String>,
    pub vertex: Option<String>,
    pub bindings: Bindings,
    pub uniforms: Uniforms,
}

/// A clip by name or index.
#[derive(Clone, Debug, PartialEq)]
pub enum Clip {
    Name(String),
    Index(u64),
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Animation {
    pub clip: Option<Clip>,
    pub r#loop: Option<bool>,
    pub speed: Option<f32>,
    pub playing: Option<bool>,
}

/// A `<buffer>`'s size in bytes or a `<texture>`'s in texels (each at least 1).
#[derive(Clone, Debug, PartialEq)]
pub enum Size {
    Bytes(u64),
    Texels(Vec<u32>),
}

/// A `<buffer>`'s first contents, by `dataType`.
#[derive(Clone, Debug, PartialEq)]
pub enum BufferData {
    F32(Vec<f32>),
    U32(Vec<u32>),
    I32(Vec<i32>),
}

impl BufferData {
    /// Its bytes, little-endian.
    pub fn bytes(&self) -> Vec<u8> {
        match self {
            Self::F32(values) => values
                .iter()
                .flat_map(|value| value.to_le_bytes())
                .collect(),
            Self::U32(values) => values
                .iter()
                .flat_map(|value| value.to_le_bytes())
                .collect(),
            Self::I32(values) => values
                .iter()
                .flat_map(|value| value.to_le_bytes())
                .collect(),
        }
    }
}

/// How a shader uses a resource it binds.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Access {
    /// A texture read through a sampler or `textureLoad`.
    Sampled,
    Read,
    Write,
    ReadWrite,
}

impl Access {
    fn named(name: Option<&str>, default: Self) -> Self {
        match name {
            Some("sampled") => Self::Sampled,
            Some("read") => Self::Read,
            Some("write") => Self::Write,
            Some("read_write") => Self::ReadWrite,
            _ => default,
        }
    }

    fn name(self) -> &'static str {
        match self {
            Self::Sampled => "sampled",
            Self::Read => "read",
            Self::Write => "write",
            Self::ReadWrite => "read_write",
        }
    }

    pub fn writes(self) -> bool {
        matches!(self, Self::Write | Self::ReadWrite)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Address {
    Clamp,
    Repeat,
    Mirror,
}

/// One named binding of a shader: a `<buffer>`, a `<texture>` or a sampler.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum Binding {
    Buffer {
        resource: String,
        /// `Read` or `ReadWrite`.
        access: Access,
        /// The WGSL type the shader sees it as.
        wgsl: String,
    },
    Texture {
        resource: String,
        access: Access,
    },
    Sampler {
        linear: bool,
        address: Address,
    },
}

/// A JSON number as `serde_json::Value` keeps it: whole numbers apart from fractions. What each
/// field reads of a number goes through it, the app's JSON or a Rust app's `f64` (`Number::of`).
#[derive(Clone, Copy, Debug)]
pub enum Number {
    Unsigned(u64),
    Signed(i64),
    Float(f64),
}

impl Number {
    /// `value` as a Rust app's JSON wrote it: whole numbers below 9e15 as integers; none when it is
    /// not finite (JSON's `null`).
    pub fn of(value: f64) -> Option<Self> {
        if !value.is_finite() {
            return None;
        }
        if value.fract() == 0.0 && value.abs() < 9.0e15 {
            let whole = value as i64;
            return Some(u64::try_from(whole).map_or(Self::Signed(whole), Self::Unsigned));
        }
        Some(Self::Float(value))
    }

    pub fn as_f32(self) -> Option<f32> {
        let value = match self {
            Self::Unsigned(n) => n as f64,
            Self::Signed(n) => n as f64,
            Self::Float(n) => n,
        } as f32;
        value.is_finite().then_some(value)
    }

    pub fn as_u64(self) -> Option<u64> {
        match self {
            Self::Unsigned(n) => Some(n),
            Self::Signed(n) => u64::try_from(n).ok(),
            Self::Float(_) => None,
        }
    }

    pub fn as_i64(self) -> Option<i64> {
        match self {
            Self::Unsigned(n) => i64::try_from(n).ok(),
            Self::Signed(n) => Some(n),
            Self::Float(_) => None,
        }
    }
}

/// What a value of any JSON type reads as: `None` (the value skipped) when it is not of the type.
trait Lenient: Sized {
    fn number(_: Number) -> Option<Self> {
        None
    }
    fn boolean(_: bool) -> Option<Self> {
        None
    }
    fn string(_: &str) -> Option<Self> {
        None
    }
    fn seq<'de, A: SeqAccess<'de>>(mut seq: A) -> Result<Option<Self>, A::Error> {
        while seq.next_element::<IgnoredAny>()?.is_some() {}
        Ok(None)
    }
    fn map<'de, A: MapAccess<'de>>(mut map: A) -> Result<Option<Self>, A::Error> {
        while map.next_entry::<IgnoredAny, IgnoredAny>()?.is_some() {}
        Ok(None)
    }
}

/// `T` read from a value of any type (`Lenient`).
struct Loose<T>(Option<T>);

impl<T: Lenient> Lenient for Box<T> {
    fn number(value: Number) -> Option<Self> {
        T::number(value).map(Box::new)
    }
    fn boolean(value: bool) -> Option<Self> {
        T::boolean(value).map(Box::new)
    }
    fn string(value: &str) -> Option<Self> {
        T::string(value).map(Box::new)
    }
    fn seq<'de, A: SeqAccess<'de>>(seq: A) -> Result<Option<Self>, A::Error> {
        Ok(T::seq(seq)?.map(Box::new))
    }
    fn map<'de, A: MapAccess<'de>>(map: A) -> Result<Option<Self>, A::Error> {
        Ok(T::map(map)?.map(Box::new))
    }
}

impl<'de, T: Lenient> Deserialize<'de> for Loose<T> {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct Any<T>(PhantomData<T>);
        impl<'de, T: Lenient> Visitor<'de> for Any<T> {
            type Value = Loose<T>;
            fn expecting(&self, formatter: &mut fmt::Formatter) -> fmt::Result {
                formatter.write_str("any value")
            }
            fn visit_bool<E>(self, value: bool) -> Result<Self::Value, E> {
                Ok(Loose(T::boolean(value)))
            }
            fn visit_i64<E>(self, value: i64) -> Result<Self::Value, E> {
                Ok(Loose(T::number(Number::Signed(value))))
            }
            fn visit_u64<E>(self, value: u64) -> Result<Self::Value, E> {
                Ok(Loose(T::number(Number::Unsigned(value))))
            }
            fn visit_f64<E>(self, value: f64) -> Result<Self::Value, E> {
                Ok(Loose(T::number(Number::Float(value))))
            }
            fn visit_str<E>(self, value: &str) -> Result<Self::Value, E> {
                Ok(Loose(T::string(value)))
            }
            fn visit_bytes<E>(self, _: &[u8]) -> Result<Self::Value, E> {
                Ok(Loose(None))
            }
            fn visit_unit<E>(self) -> Result<Self::Value, E> {
                Ok(Loose(None))
            }
            fn visit_none<E>(self) -> Result<Self::Value, E> {
                Ok(Loose(None))
            }
            fn visit_some<D: Deserializer<'de>>(self, value: D) -> Result<Self::Value, D::Error> {
                Loose::deserialize(value)
            }
            fn visit_seq<A: SeqAccess<'de>>(self, seq: A) -> Result<Self::Value, A::Error> {
                T::seq(seq).map(Loose)
            }
            fn visit_map<A: MapAccess<'de>>(self, map: A) -> Result<Self::Value, A::Error> {
                T::map(map).map(Loose)
            }
        }
        deserializer.deserialize_any(Any(PhantomData))
    }
}

impl Lenient for Number {
    fn number(value: Number) -> Option<Self> {
        Some(value)
    }
}

impl Lenient for f32 {
    fn number(value: Number) -> Option<Self> {
        value.as_f32()
    }
}

impl Lenient for u64 {
    fn number(value: Number) -> Option<Self> {
        value.as_u64()
    }
}

impl Lenient for bool {
    fn boolean(value: bool) -> Option<Self> {
        Some(value)
    }
}

impl Lenient for String {
    fn string(value: &str) -> Option<Self> {
        Some(value.to_owned())
    }
}

/// The elements of `seq` each read as `T`.
fn elements<'de, T: Lenient, A: SeqAccess<'de>>(mut seq: A) -> Result<Vec<Option<T>>, A::Error> {
    let mut out = Vec::with_capacity(seq.size_hint().unwrap_or(0).min(4096));
    while let Some(Loose(value)) = seq.next_element::<Loose<T>>()? {
        out.push(value);
    }
    Ok(out)
}

/// Exactly `N` numbers.
fn exact<'de, const N: usize, A: SeqAccess<'de>>(mut seq: A) -> Result<Option<[f32; N]>, A::Error> {
    let (mut out, mut count, mut numbers) = ([0.0; N], 0, true);
    while let Some(Loose(value)) = seq.next_element::<Loose<f32>>()? {
        match (out.get_mut(count), value) {
            (Some(slot), Some(value)) => *slot = value,
            _ => numbers = false,
        }
        count += 1;
    }
    Ok((numbers && count == N).then_some(out))
}

impl Lenient for [f32; 3] {
    fn seq<'de, A: SeqAccess<'de>>(seq: A) -> Result<Option<Self>, A::Error> {
        exact(seq)
    }
}

impl Lenient for Scale {
    fn number(value: Number) -> Option<Self> {
        value.as_f32().map(Self::Uniform)
    }
    fn seq<'de, A: SeqAccess<'de>>(seq: A) -> Result<Option<Self>, A::Error> {
        Ok(exact(seq)?.map(Self::Axes))
    }
}

/// Numbers, all of them, or none.
struct Numbers(Vec<f32>);

impl Lenient for Numbers {
    fn seq<'de, A: SeqAccess<'de>>(seq: A) -> Result<Option<Self>, A::Error> {
        Ok(elements::<f32, A>(seq)?
            .into_iter()
            .collect::<Option<_>>()
            .map(Self))
    }
}

/// Numbers, what is not one as 0.
struct Zeroed(Vec<f32>);

impl Lenient for Zeroed {
    fn seq<'de, A: SeqAccess<'de>>(seq: A) -> Result<Option<Self>, A::Error> {
        Ok(Some(Self(
            elements::<f32, A>(seq)?
                .into_iter()
                .map(|value| value.unwrap_or(0.0))
                .collect(),
        )))
    }
}

/// A buffer's `data` before its `dataType` is known.
struct RawData(Vec<Option<Number>>);

impl Lenient for RawData {
    fn seq<'de, A: SeqAccess<'de>>(seq: A) -> Result<Option<Self>, A::Error> {
        elements(seq).map(|values| Some(Self(values)))
    }
}

impl BufferData {
    /// `data`'s numbers (`None` where one is not a number) as `data_type` names them: `u32`, `i32`,
    /// `f32` otherwise; what is not of the type as 0.
    pub fn typed(values: Vec<Option<Number>>, data_type: Option<&str>) -> Self {
        let values = values.into_iter();
        match data_type {
            Some("u32") => BufferData::U32(
                values
                    .map(|value| value.and_then(Number::as_u64).unwrap_or(0) as u32)
                    .collect(),
            ),
            Some("i32") => BufferData::I32(
                values
                    .map(|value| value.and_then(Number::as_i64).unwrap_or(0) as i32)
                    .collect(),
            ),
            _ => BufferData::F32(
                values
                    .map(|value| value.and_then(Number::as_f32).unwrap_or(0.0))
                    .collect(),
            ),
        }
    }
}

impl Size {
    /// A texture's texels per side (`None` where one is not a number): whole, from 1 to
    /// `u32::MAX`; 1 where it is not.
    pub fn texels(values: impl IntoIterator<Item = Option<Number>>) -> Self {
        Self::Texels(
            values
                .into_iter()
                .map(|value| {
                    value
                        .and_then(Number::as_u64)
                        .unwrap_or(1)
                        .clamp(1, u64::from(u32::MAX)) as u32
                })
                .collect(),
        )
    }
}

impl Lenient for Size {
    fn number(value: Number) -> Option<Self> {
        value.as_u64().map(Self::Bytes)
    }
    fn seq<'de, A: SeqAccess<'de>>(seq: A) -> Result<Option<Self>, A::Error> {
        Ok(Some(Self::texels(elements::<Number, A>(seq)?)))
    }
}

/// A `workgroups` count: whole, at most `u32::MAX`; 1 when it is not.
fn count(value: Option<Number>) -> u32 {
    value
        .and_then(Number::as_u64)
        .map_or(1, |n| n.min(u64::from(u32::MAX)) as u32)
}

/// `workgroups` given as one count: none when it is not whole.
pub fn workgroups_x(value: Number) -> Option<[u32; 3]> {
    value.as_u64().map(|_| [count(Some(value)), 1, 1])
}

/// `workgroups` given as counts along x, y and z (`None` where one is not a number; past the third
/// left out).
pub fn workgroups_xyz(values: impl IntoIterator<Item = Option<Number>>) -> [u32; 3] {
    let mut counts = [1; 3];
    for (slot, value) in counts.iter_mut().zip(values) {
        *slot = count(value);
    }
    counts
}

struct Workgroups([u32; 3]);

impl Lenient for Workgroups {
    fn number(value: Number) -> Option<Self> {
        workgroups_x(value).map(Self)
    }
    fn seq<'de, A: SeqAccess<'de>>(seq: A) -> Result<Option<Self>, A::Error> {
        Ok(Some(Self(workgroups_xyz(elements::<Number, A>(seq)?))))
    }
}

impl Lenient for Clip {
    fn number(value: Number) -> Option<Self> {
        value.as_u64().map(Self::Index)
    }
    fn string(value: &str) -> Option<Self> {
        Some(Self::Name(value.to_owned()))
    }
}

/// An object's members by name, read with `read` (each a `Loose` value) until the object ends.
fn members<'de, K: Deserialize<'de>, A: MapAccess<'de>>(
    mut map: A,
    mut read: impl FnMut(K, &mut A) -> Result<(), A::Error>,
) -> Result<(), A::Error> {
    while let Some(key) = map.next_key::<K>()? {
        read(key, &mut map)?;
    }
    Ok(())
}

fn value<'de, T: Lenient, A: MapAccess<'de>>(map: &mut A) -> Result<Option<T>, A::Error> {
    Ok(map.next_value::<Loose<T>>()?.0)
}

fn skip<'de, A: MapAccess<'de>>(map: &mut A) -> Result<(), A::Error> {
    map.next_value::<IgnoredAny>().map(|_| ())
}

#[derive(Deserialize)]
#[serde(field_identifier, rename_all = "camelCase")]
enum TransitionField {
    Duration,
    Easing,
    #[serde(other)]
    Other,
}

impl Lenient for Transition {
    fn map<'de, A: MapAccess<'de>>(map: A) -> Result<Option<Self>, A::Error> {
        let (mut duration, mut easing) = (None, None);
        members(map, |key, map| {
            match key {
                TransitionField::Duration => duration = value(map)?,
                TransitionField::Easing => easing = value(map)?,
                TransitionField::Other => skip(map)?,
            }
            Ok(())
        })?;
        Ok(duration.map(|duration| Self { duration, easing }))
    }
}

#[derive(Deserialize)]
#[serde(field_identifier, rename_all = "camelCase")]
enum AmbientField {
    Color,
    Intensity,
    #[serde(other)]
    Other,
}

impl Lenient for Ambient {
    fn map<'de, A: MapAccess<'de>>(map: A) -> Result<Option<Self>, A::Error> {
        let mut out = Self::default();
        members(map, |key, map| {
            match key {
                AmbientField::Color => out.color = value(map)?,
                AmbientField::Intensity => out.intensity = value(map)?,
                AmbientField::Other => skip(map)?,
            }
            Ok(())
        })?;
        Ok(Some(out))
    }
}

#[derive(Deserialize)]
#[serde(field_identifier, rename_all = "camelCase")]
enum OrbitField {
    Target,
    MinDistance,
    MaxDistance,
    AutoRotate,
    #[serde(other)]
    Other,
}

impl Lenient for Orbit {
    fn boolean(value: bool) -> Option<Self> {
        value.then(Self::default)
    }
    fn map<'de, A: MapAccess<'de>>(map: A) -> Result<Option<Self>, A::Error> {
        let mut out = Self::default();
        members(map, |key, map| {
            match key {
                OrbitField::Target => out.target = value(map)?,
                OrbitField::MinDistance => out.min_distance = value(map)?,
                OrbitField::MaxDistance => out.max_distance = value(map)?,
                OrbitField::AutoRotate => out.auto_rotate = value(map)?,
                OrbitField::Other => skip(map)?,
            }
            Ok(())
        })?;
        Ok(Some(out))
    }
}

#[derive(Deserialize)]
#[serde(field_identifier, rename_all = "camelCase")]
enum GeometryField {
    Type,
    Size,
    Radius,
    Segments,
    Height,
    Tube,
    Length,
    #[serde(other)]
    Other,
}

impl Lenient for Geometry {
    fn map<'de, A: MapAccess<'de>>(map: A) -> Result<Option<Self>, A::Error> {
        let mut out = Self::default();
        members(map, |key, map| {
            match key {
                GeometryField::Type => out.r#type = value(map)?,
                GeometryField::Size => out.size = value::<Numbers, A>(map)?.map(|size| size.0),
                GeometryField::Radius => out.radius = value(map)?,
                GeometryField::Segments => out.segments = value(map)?,
                GeometryField::Height => out.height = value(map)?,
                GeometryField::Tube => out.tube = value(map)?,
                GeometryField::Length => out.length = value(map)?,
                GeometryField::Other => skip(map)?,
            }
            Ok(())
        })?;
        Ok(Some(out))
    }
}

#[derive(Deserialize)]
#[serde(field_identifier, rename_all = "camelCase")]
enum MaterialField {
    Color,
    Metallic,
    Roughness,
    Emissive,
    EmissiveIntensity,
    Opacity,
    Unlit,
    Texture,
    Blend,
    Side,
    Shader,
    #[serde(other)]
    Other,
}

impl Lenient for Material {
    fn map<'de, A: MapAccess<'de>>(map: A) -> Result<Option<Self>, A::Error> {
        let mut out = Self::default();
        members(map, |key, map| {
            match key {
                MaterialField::Color => out.color = value(map)?,
                MaterialField::Metallic => out.metallic = value(map)?,
                MaterialField::Roughness => out.roughness = value(map)?,
                MaterialField::Emissive => out.emissive = value(map)?,
                MaterialField::EmissiveIntensity => out.emissive_intensity = value(map)?,
                MaterialField::Opacity => out.opacity = value(map)?,
                MaterialField::Unlit => out.unlit = value(map)?,
                MaterialField::Texture => out.texture = value(map)?,
                MaterialField::Blend => out.blend = value(map)?,
                MaterialField::Side => out.side = value(map)?,
                MaterialField::Shader => out.shader = value(map)?,
                MaterialField::Other => skip(map)?,
            }
            Ok(())
        })?;
        Ok(Some(out))
    }
}

#[derive(Deserialize)]
#[serde(field_identifier, rename_all = "camelCase")]
enum ShaderField {
    Code,
    Fragment,
    Vertex,
    Bindings,
    Uniforms,
    #[serde(other)]
    Other,
}

impl Lenient for Shader {
    fn map<'de, A: MapAccess<'de>>(map: A) -> Result<Option<Self>, A::Error> {
        let (mut code, mut fragment, mut vertex) = (None, None, None);
        let (mut bindings, mut uniforms) = (Bindings::new(), Uniforms::new());
        members(map, |key, map| {
            match key {
                ShaderField::Code => code = value(map)?,
                ShaderField::Fragment => fragment = value(map)?,
                ShaderField::Vertex => vertex = value(map)?,
                ShaderField::Bindings => bindings = bindings_of(value(map)?),
                ShaderField::Uniforms => uniforms = uniforms_of(value(map)?),
                ShaderField::Other => skip(map)?,
            }
            Ok(())
        })?;
        Ok(code.map(|code| Self {
            code,
            fragment,
            vertex,
            bindings,
            uniforms,
        }))
    }
}

#[derive(Deserialize)]
#[serde(field_identifier, rename_all = "camelCase")]
enum AnimationField {
    Clip,
    Loop,
    Speed,
    Playing,
    #[serde(other)]
    Other,
}

impl Lenient for Animation {
    fn map<'de, A: MapAccess<'de>>(map: A) -> Result<Option<Self>, A::Error> {
        let mut out = Self::default();
        members(map, |key, map| {
            match key {
                AnimationField::Clip => out.clip = value(map)?,
                AnimationField::Loop => out.r#loop = value(map)?,
                AnimationField::Speed => out.speed = value(map)?,
                AnimationField::Playing => out.playing = value(map)?,
                AnimationField::Other => skip(map)?,
            }
            Ok(())
        })?;
        Ok(Some(out))
    }
}

#[derive(Deserialize)]
#[serde(field_identifier, rename_all = "camelCase")]
enum BindingField {
    Buffer,
    Texture,
    Sampler,
    Access,
    Type,
    Address,
    #[serde(other)]
    Other,
}

impl Lenient for Binding {
    fn map<'de, A: MapAccess<'de>>(map: A) -> Result<Option<Self>, A::Error> {
        let mut names: [Option<String>; 6] = Default::default();
        members(map, |key, map| {
            let slot = match key {
                BindingField::Buffer => 0,
                BindingField::Texture => 1,
                BindingField::Sampler => 2,
                BindingField::Access => 3,
                BindingField::Type => 4,
                BindingField::Address => 5,
                BindingField::Other => return skip(map),
            };
            names[slot] = value(map)?;
            Ok(())
        })?;
        let [buffer, texture, sampler, access, wgsl, address] = names;
        if let Some(resource) = buffer {
            return Ok(Some(Self::buffer(resource, access.as_deref(), wgsl)));
        }
        if let Some(resource) = texture {
            return Ok(Some(Self::texture(resource, access.as_deref())));
        }
        Ok(sampler.map(|filter| Self::sampler(&filter, address.as_deref())))
    }
}

impl Binding {
    /// `{ buffer, access, type }`: read (`read`, `sampled` or none) or read-write, `array<f32>`
    /// unless `wgsl` names another type.
    pub fn buffer(resource: String, access: Option<&str>, wgsl: Option<String>) -> Self {
        Self::Buffer {
            resource,
            access: match Access::named(access, Access::Read) {
                Access::Sampled | Access::Read => Access::Read,
                _ => Access::ReadWrite,
            },
            wgsl: wgsl.unwrap_or_else(|| "array<f32>".to_string()),
        }
    }

    /// `{ texture, access }`: sampled unless `access` names another use.
    pub fn texture(resource: String, access: Option<&str>) -> Self {
        Self::Texture {
            resource,
            access: Access::named(access, Access::Sampled),
        }
    }

    /// `{ sampler, address }`: linear unless `filter` is `nearest`; clamped unless `address` is
    /// `repeat` or `mirror`.
    pub fn sampler(filter: &str, address: Option<&str>) -> Self {
        Self::Sampler {
            linear: filter != "nearest",
            address: match address {
                Some("repeat") => Address::Repeat,
                Some("mirror") => Address::Mirror,
                _ => Address::Clamp,
            },
        }
    }
}

/// An object's members read as `T`, in name order; those not of the type left out.
struct Named<T>(BTreeMap<String, T>);

impl<T: Lenient> Lenient for Named<T> {
    fn map<'de, A: MapAccess<'de>>(map: A) -> Result<Option<Self>, A::Error> {
        let mut out = BTreeMap::new();
        members(map, |name: String, map| {
            // As a JSON object keeps the last of a name.
            match value(map)? {
                Some(member) => out.insert(name, member),
                None => out.remove(&name),
            };
            Ok(())
        })?;
        Ok(Some(Self(out)))
    }
}

fn bindings_of(named: Option<Named<Binding>>) -> Bindings {
    named.map_or_else(Bindings::new, |named| named.0)
}

/// A uniform's numbers: one, or a list of 1 to 4 or 16.
struct Uniform(Vec<f32>);

impl Lenient for Uniform {
    fn number(value: Number) -> Option<Self> {
        value.as_f32().map(|value| Self(vec![value]))
    }
    fn seq<'de, A: SeqAccess<'de>>(seq: A) -> Result<Option<Self>, A::Error> {
        Ok(Numbers::seq(seq)?
            .and_then(|numbers| uniform(numbers.0))
            .map(Self))
    }
}

/// A uniform given as a list: 1 to 4 numbers or 16, else none.
pub fn uniform(numbers: Vec<f32>) -> Option<Vec<f32>> {
    matches!(numbers.len(), 1..=4 | 16).then_some(numbers)
}

fn uniforms_of(named: Option<Named<Uniform>>) -> Uniforms {
    named.map_or_else(Uniforms::new, |named| {
        named
            .0
            .into_iter()
            .map(|(name, uniform)| (name, uniform.0))
            .collect()
    })
}

#[derive(Deserialize)]
#[serde(field_identifier, rename_all = "camelCase")]
enum Field {
    Position,
    Rotation,
    Scale,
    Visible,
    Spin,
    Transition,
    Background,
    Ambient,
    Msaa,
    Tonemapping,
    Bloom,
    Projection,
    Fov,
    Near,
    Far,
    LookAt,
    Orbit,
    Type,
    Color,
    Intensity,
    Range,
    Angle,
    Shadows,
    Geometry,
    Material,
    Animation,
    Vertices,
    Indices,
    Instances,
    Billboard,
    Name,
    Size,
    Data,
    DataType,
    Dimension,
    Format,
    Code,
    Entry,
    Workgroups,
    Bindings,
    Uniforms,
    #[serde(other)]
    Other,
}

impl Lenient for Scene3d {
    fn map<'de, A: MapAccess<'de>>(map: A) -> Result<Option<Self>, A::Error> {
        let mut out = Self::default();
        let (mut data, mut data_type) = (None::<RawData>, None::<String>);
        members(map, |key, map| {
            match key {
                Field::Position => out.position = value(map)?,
                Field::Rotation => out.rotation = value(map)?,
                Field::Scale => out.scale = value(map)?,
                Field::Visible => out.visible = value(map)?,
                Field::Spin => out.spin = value(map)?,
                Field::Transition => out.transition = value(map)?,
                Field::Background => out.background = value(map)?,
                Field::Ambient => out.ambient = value(map)?,
                Field::Msaa => out.msaa = value(map)?,
                Field::Tonemapping => out.tonemapping = value(map)?,
                Field::Bloom => out.bloom = value(map)?,
                Field::Projection => out.projection = value(map)?,
                Field::Fov => out.fov = value(map)?,
                Field::Near => out.near = value(map)?,
                Field::Far => out.far = value(map)?,
                Field::LookAt => out.look_at = value(map)?,
                Field::Orbit => out.orbit = value(map)?,
                Field::Type => out.r#type = value(map)?,
                Field::Color => out.color = value(map)?,
                Field::Intensity => out.intensity = value(map)?,
                Field::Range => out.range = value(map)?,
                Field::Angle => out.angle = value(map)?,
                Field::Shadows => out.shadows = value(map)?,
                Field::Geometry => out.geometry = value(map)?,
                Field::Material => out.material = value(map)?,
                Field::Animation => out.animation = value(map)?,
                Field::Vertices => out.vertices = value(map)?,
                Field::Indices => out.indices = value(map)?,
                Field::Instances => {
                    out.instances = value::<Zeroed, A>(map)?.map(|copies| copies.0);
                }
                Field::Billboard => out.billboard = value(map)?,
                Field::Name => out.name = value(map)?,
                Field::Size => out.size = value(map)?,
                Field::Data => data = value(map)?,
                Field::DataType => data_type = value(map)?,
                Field::Dimension => out.dimension = value(map)?,
                Field::Format => out.format = value(map)?,
                Field::Code => out.code = value(map)?,
                Field::Entry => out.entry = value(map)?,
                Field::Workgroups => {
                    out.workgroups = value::<Workgroups, A>(map)?.map(|counts| counts.0);
                }
                Field::Bindings => out.bindings = bindings_of(value(map)?),
                Field::Uniforms => out.uniforms = uniforms_of(value(map)?),
                Field::Other => skip(map)?,
            }
            Ok(())
        })?;
        out.data = data.map(|data| BufferData::typed(data.0, data_type.as_deref()));
        Ok(Some(out))
    }
}

impl<'de> Deserialize<'de> for Scene3d {
    /// Any value: an object's fields, nothing from any other.
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        Ok(Loose::<Self>::deserialize(deserializer)?
            .0
            .unwrap_or_default())
    }
}

/// An object of the members set (`Some`), as the app's JSON names them.
struct Members<M: SerializeMap>(M);

impl<M: SerializeMap> Members<M> {
    fn put<T: Serialize + ?Sized>(
        &mut self,
        name: &str,
        value: Option<&T>,
    ) -> Result<(), M::Error> {
        match value {
            Some(value) => self.0.serialize_entry(name, value),
            None => Ok(()),
        }
    }

    fn number(&mut self, name: &str, value: Option<f32>) -> Result<(), M::Error> {
        self.put(name, value.map(Written).as_ref())
    }

    fn numbers(&mut self, name: &str, values: Option<&[f32]>) -> Result<(), M::Error> {
        self.put(name, values.map(Numbers32).as_ref())
    }
}

/// An `f32` written as the JSON number it was read from: whole numbers as integers, fractions as
/// their shortest decimal (0.3, where widening the bits gives 0.30000001192092896).
struct Written(f32);

impl Serialize for Written {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let value = self.0;
        if value.fract() == 0.0 && value.abs() < 9_007_199_254_740_992.0 {
            serializer.serialize_i64(value as i64)
        } else {
            serializer.serialize_f64(
                value
                    .to_string()
                    .parse()
                    .unwrap_or_else(|_| f64::from(value)),
            )
        }
    }
}

/// Numbers, each `Written`.
struct Numbers32<'a>(&'a [f32]);

impl Serialize for Numbers32<'_> {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.collect_seq(self.0.iter().map(|value| Written(*value)))
    }
}

/// Uniforms, their numbers `Written`.
struct WrittenUniforms<'a>(&'a Uniforms);

impl Serialize for WrittenUniforms<'_> {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.collect_map(
            self.0
                .iter()
                .map(|(name, values)| (name, Numbers32(values))),
        )
    }
}

impl Serialize for Scale {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        match self {
            Self::Uniform(scale) => Written(*scale).serialize(serializer),
            Self::Axes(axes) => Numbers32(axes).serialize(serializer),
        }
    }
}

impl Serialize for Transition {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let mut out = Members(serializer.serialize_map(None)?);
        out.number("duration", Some(self.duration))?;
        out.put("easing", self.easing.as_ref())?;
        out.0.end()
    }
}

impl Serialize for Ambient {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let mut out = Members(serializer.serialize_map(None)?);
        out.put("color", self.color.as_ref())?;
        out.number("intensity", self.intensity)?;
        out.0.end()
    }
}

impl Serialize for Orbit {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let mut out = Members(serializer.serialize_map(None)?);
        out.numbers("target", self.target.as_ref().map(|target| &target[..]))?;
        out.number("minDistance", self.min_distance)?;
        out.number("maxDistance", self.max_distance)?;
        out.number("autoRotate", self.auto_rotate)?;
        out.0.end()
    }
}

impl Serialize for Geometry {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let mut out = Members(serializer.serialize_map(None)?);
        out.put("type", self.r#type.as_ref())?;
        out.numbers("size", self.size.as_deref())?;
        out.number("radius", self.radius)?;
        out.put("segments", self.segments.as_ref())?;
        out.number("height", self.height)?;
        out.number("tube", self.tube)?;
        out.number("length", self.length)?;
        out.0.end()
    }
}

impl Serialize for Material {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let mut out = Members(serializer.serialize_map(None)?);
        out.put("color", self.color.as_ref())?;
        out.number("metallic", self.metallic)?;
        out.number("roughness", self.roughness)?;
        out.put("emissive", self.emissive.as_ref())?;
        out.number("emissiveIntensity", self.emissive_intensity)?;
        out.number("opacity", self.opacity)?;
        out.put("unlit", self.unlit.as_ref())?;
        out.put("texture", self.texture.as_ref())?;
        out.put("blend", self.blend.as_ref())?;
        out.put("side", self.side.as_ref())?;
        out.put("shader", self.shader.as_ref())?;
        out.0.end()
    }
}

impl Serialize for Shader {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let mut out = Members(serializer.serialize_map(None)?);
        out.put("code", Some(&self.code))?;
        out.put("fragment", self.fragment.as_ref())?;
        out.put("vertex", self.vertex.as_ref())?;
        out.put(
            "bindings",
            (!self.bindings.is_empty()).then_some(&self.bindings),
        )?;
        out.put(
            "uniforms",
            (!self.uniforms.is_empty())
                .then_some(WrittenUniforms(&self.uniforms))
                .as_ref(),
        )?;
        out.0.end()
    }
}

impl Serialize for Clip {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        match self {
            Self::Name(name) => name.serialize(serializer),
            Self::Index(index) => index.serialize(serializer),
        }
    }
}

impl Serialize for Animation {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let mut out = Members(serializer.serialize_map(None)?);
        out.put("clip", self.clip.as_ref())?;
        out.put("loop", self.r#loop.as_ref())?;
        out.number("speed", self.speed)?;
        out.put("playing", self.playing.as_ref())?;
        out.0.end()
    }
}

impl Serialize for Size {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        match self {
            Self::Bytes(bytes) => bytes.serialize(serializer),
            Self::Texels(texels) => texels.serialize(serializer),
        }
    }
}

impl Serialize for Binding {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let mut out = Members(serializer.serialize_map(None)?);
        match self {
            Self::Buffer {
                resource,
                access,
                wgsl,
            } => {
                out.put("buffer", Some(resource))?;
                out.put("access", Some(access.name()))?;
                out.put("type", Some(wgsl))?;
            }
            Self::Texture { resource, access } => {
                out.put("texture", Some(resource))?;
                out.put("access", Some(access.name()))?;
            }
            Self::Sampler { linear, address } => {
                out.put("sampler", Some(if *linear { "linear" } else { "nearest" }))?;
                out.put(
                    "address",
                    Some(match address {
                        Address::Clamp => "clamp",
                        Address::Repeat => "repeat",
                        Address::Mirror => "mirror",
                    }),
                )?;
            }
        }
        out.0.end()
    }
}

impl Serialize for Scene3d {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let mut out = Members(serializer.serialize_map(None)?);
        out.numbers("position", self.position.as_ref().map(|v| &v[..]))?;
        out.numbers("rotation", self.rotation.as_ref().map(|v| &v[..]))?;
        out.put("scale", self.scale.as_ref())?;
        out.put("visible", self.visible.as_ref())?;
        out.numbers("spin", self.spin.as_ref().map(|v| &v[..]))?;
        out.put("transition", self.transition.as_ref())?;
        out.put("background", self.background.as_ref())?;
        out.put("ambient", self.ambient.as_ref())?;
        out.put("msaa", self.msaa.as_ref())?;
        out.put("tonemapping", self.tonemapping.as_ref())?;
        out.put("bloom", self.bloom.as_ref())?;
        out.put("projection", self.projection.as_ref())?;
        out.number("fov", self.fov)?;
        out.number("near", self.near)?;
        out.number("far", self.far)?;
        out.numbers("lookAt", self.look_at.as_ref().map(|v| &v[..]))?;
        out.put("orbit", self.orbit.as_ref())?;
        out.put("type", self.r#type.as_ref())?;
        out.put("color", self.color.as_ref())?;
        out.number("intensity", self.intensity)?;
        out.number("range", self.range)?;
        out.number("angle", self.angle)?;
        out.put("shadows", self.shadows.as_ref())?;
        out.put("geometry", self.geometry.as_ref())?;
        out.put("material", self.material.as_ref())?;
        out.put("animation", self.animation.as_ref())?;
        out.put("vertices", self.vertices.as_ref())?;
        out.put("indices", self.indices.as_ref())?;
        out.numbers("instances", self.instances.as_deref())?;
        out.put("billboard", self.billboard.as_ref())?;
        out.put("name", self.name.as_ref())?;
        out.put("size", self.size.as_ref())?;
        match &self.data {
            Some(BufferData::F32(values)) => out.numbers("data", Some(values))?,
            Some(BufferData::U32(values)) => {
                out.put("data", Some(values))?;
                out.put("dataType", Some("u32"))?;
            }
            Some(BufferData::I32(values)) => {
                out.put("data", Some(values))?;
                out.put("dataType", Some("i32"))?;
            }
            None => {}
        }
        out.put("dimension", self.dimension.as_ref())?;
        out.put("format", self.format.as_ref())?;
        out.put("code", self.code.as_ref())?;
        out.put("entry", self.entry.as_ref())?;
        out.put("workgroups", self.workgroups.as_ref())?;
        out.put(
            "bindings",
            (!self.bindings.is_empty()).then_some(&self.bindings),
        )?;
        out.put(
            "uniforms",
            (!self.uniforms.is_empty())
                .then_some(WrittenUniforms(&self.uniforms))
                .as_ref(),
        )?;
        out.0.end()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn read(value: serde_json::Value) -> Scene3d {
        serde_json::from_str(&value.to_string()).unwrap()
    }

    #[test]
    fn values_not_of_a_fields_type_read_as_absent() {
        let props = read(json!({
            "position": [1, 2], "rotation": [0, "x", 0], "scale": "big", "visible": 1,
            "spin": [0, 1, 0], "msaa": 1.5, "fov": "wide", "orbit": false,
            "geometry": "box", "material": {"color": 3, "metallic": 0.25, "shader": {"fragment": "f"}},
            "animation": {"clip": -1}, "size": 16.5, "workgroups": "many", "unknown": {"a": [1]},
        }));
        let expected = Scene3d {
            spin: Some([0.0, 1.0, 0.0]),
            material: Some(Box::new(Material {
                metallic: Some(0.25),
                ..Material::default()
            })),
            animation: Some(Box::default()),
            ..Scene3d::default()
        };
        assert_eq!(props, expected);
        assert_eq!(read(json!(5)), Scene3d::default());
        assert_eq!(
            read(json!([1, {"position": [1, 2, 3]}])),
            Scene3d::default()
        );
    }

    #[test]
    fn a_node_keeps_none_when_nothing_is_set() {
        let scene3d = |json: &str| {
            serde_json::from_str::<crate::protocol::Node>(json)
                .unwrap()
                .extra()
                .scene3d
                .clone()
        };
        for json in [
            r#"{"id":"g","kind":"group","scene3d":{}}"#,
            r#"{"id":"g","kind":"group","scene3d":{"unknown":1,"position":"x"}}"#,
            r#"{"id":"g","kind":"group","scene3d":null}"#,
            r#"{"id":"g","kind":"group"}"#,
        ] {
            assert_eq!(scene3d(json), None, "{json}");
        }
        assert_eq!(
            scene3d(r#"{"id":"g","kind":"group","scene3d":{"visible":false}}"#),
            Some(Box::new(Scene3d {
                visible: Some(false),
                ..Scene3d::default()
            }))
        );
    }

    #[test]
    fn numbers_read_as_json_keeps_them() {
        let props = read(json!({
            "msaa": 1, "scale": 2,
            "size": [4, 0, -2, 2.5, "x"], "workgroups": [3, 2.5, 1_000_000_000_000_u64, 9],
            "instances": [1, "x", 2.5], "uniforms": {"a": 1, "b": [1, 2, 3, 4, 5], "c": [1, "x"], "d": [0, 1]},
            "data": [1, -1, 2.5, "x", 4294967296_u64], "dataType": "u32",
        }));
        assert_eq!(props.msaa, Some(1));
        assert_eq!(props.scale, Some(Scale::Uniform(2.0)));
        assert_eq!(props.size, Some(Size::Texels(vec![4, 1, 1, 1, 1])));
        assert_eq!(props.workgroups, Some([3, 1, u32::MAX]));
        assert_eq!(props.instances, Some(vec![1.0, 0.0, 2.5]));
        assert_eq!(
            props.uniforms,
            Uniforms::from([("a".into(), vec![1.0]), ("d".into(), vec![0.0, 1.0])])
        );
        assert_eq!(props.data, Some(BufferData::U32(vec![1, 0, 0, 0, 0])));
        let data =
            |data_type: &str| read(json!({"dataType": data_type, "data": [1, -2, 2.5]})).data;
        assert_eq!(data("i32"), Some(BufferData::I32(vec![1, -2, 0])));
        assert_eq!(data("f32"), Some(BufferData::F32(vec![1.0, -2.0, 2.5])));
    }

    #[test]
    fn bindings_read_by_name_the_last_of_a_name_kept() {
        let props: Scene3d = serde_json::from_str(
            r#"{"bindings": {
                "z": {"sampler": "nearest", "address": "repeat"},
                "a": {"texture": "t", "buffer": "b", "access": "write"},
                "m": {"texture": "t"},
                "x": {"buffer": "gone"},
                "x": {"nothing": true}
            }}"#,
        )
        .unwrap();
        assert_eq!(
            props.bindings.into_iter().collect::<Vec<_>>(),
            vec![
                (
                    "a".to_string(),
                    Binding::Buffer {
                        resource: "b".into(),
                        access: Access::ReadWrite,
                        wgsl: "array<f32>".into()
                    }
                ),
                (
                    "m".to_string(),
                    Binding::Texture {
                        resource: "t".into(),
                        access: Access::Sampled
                    }
                ),
                (
                    "z".to_string(),
                    Binding::Sampler {
                        linear: false,
                        address: Address::Repeat
                    }
                ),
            ]
        );
    }

    #[test]
    fn numbers_are_written_as_the_json_they_were_read_from() {
        let json = json!({
            "position": [1, 0.5, -2], "scale": 0.3, "fov": 60, "near": 0.1, "intensity": 0.3,
            "transition": {"duration": 300}, "orbit": {"autoRotate": 0.25, "minDistance": 2},
            "material": {"metallic": 0.7, "opacity": 0.9}, "instances": [0.1, 0, 1],
            "uniforms": {"time": [0.3], "tint": [1, 0.5, 0.25, 1]},
        });
        assert_eq!(serde_json::to_value(read(json.clone())).unwrap(), json);
    }

    #[test]
    fn what_is_written_reads_back_the_same() {
        let props = read(json!({
            "position": [1, 2, 3], "scale": [1, 2, 3], "transition": {"duration": 300, "easing": "ease"},
            "orbit": {"target": [0, 1, 0], "autoRotate": 0.5}, "geometry": {"type": "plane", "size": [2, 3]},
            "material": {"color": "red", "shader": {"code": "c", "uniforms": {"t": [1, 2]},
                "bindings": {"s": {"sampler": "linear"}}}},
            "animation": {"clip": "walk", "loop": false}, "size": 64, "workgroups": [8, 8, 1],
            "data": [1, 2], "dataType": "i32", "instances": [0, 0, 0, 0, 0, 0, 1],
        }));
        let written = serde_json::to_string(&props).unwrap();
        assert_eq!(serde_json::from_str::<Scene3d>(&written).unwrap(), props);
        let value: Scene3d =
            serde_json::from_value(serde_json::from_str::<serde_json::Value>(&written).unwrap())
                .unwrap();
        assert_eq!(value, props, "read from a value as from JSON text");
    }
}
