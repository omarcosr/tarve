//! A node's `scene3d` read into what the scene world applies. Absent or malformed values read
//! as their defaults: the app's types check them before they are sent.
use crate::protocol::{Node, NodeKind};
use serde_json::Value;

pub(crate) type Vec3 = [f32; 3];

/// A colour in sRGB, straight alpha, 0..1.
pub(crate) type Rgba = [f32; 4];

fn number(value: &Value) -> Option<f32> {
    value.as_f64().map(|n| n as f32).filter(|n| n.is_finite())
}

fn vec3(value: &Value) -> Option<Vec3> {
    let array = value.as_array()?;
    if array.len() != 3 {
        return None;
    }
    Some([number(&array[0])?, number(&array[1])?, number(&array[2])?])
}

/// A CSS colour (`#rrggbb`, `rgb()`, a name…) in sRGB.
pub(crate) fn color(value: &Value) -> Option<Rgba> {
    let text = value.as_str()?.trim();
    if text.eq_ignore_ascii_case("transparent") {
        return Some([0.0; 4]);
    }
    let parsed = vello::peniko::color::parse_color(text).ok()?;
    Some(
        parsed
            .to_alpha_color::<vello::peniko::color::Srgb>()
            .components,
    )
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Easing {
    Linear,
    Ease,
    EaseIn,
    EaseOut,
    EaseInOut,
}

impl Easing {
    /// CSS's cubic-bézier timing functions at `t` (0..1).
    pub(crate) fn at(self, t: f32) -> f32 {
        let t = t.clamp(0.0, 1.0);
        let (x1, y1, x2, y2) = match self {
            Self::Linear => return t,
            Self::Ease => (0.25, 0.1, 0.25, 1.0),
            Self::EaseIn => (0.42, 0.0, 1.0, 1.0),
            Self::EaseOut => (0.0, 0.0, 0.58, 1.0),
            Self::EaseInOut => (0.42, 0.0, 0.58, 1.0),
        };
        let bezier = |a: f32, b: f32, s: f32| {
            let u = 1.0 - s;
            3.0 * u * u * s * a + 3.0 * u * s * s * b + s * s * s
        };
        // x(s) is monotonic on 0..1: bisect for the s whose x is t.
        let (mut low, mut high) = (0.0_f32, 1.0_f32);
        for _ in 0..24 {
            let mid = (low + high) / 2.0;
            if bezier(x1, x2, mid) < t {
                low = mid;
            } else {
                high = mid;
            }
        }
        bezier(y1, y2, (low + high) / 2.0)
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Transition {
    pub seconds: f32,
    pub easing: Easing,
}

/// What every entity carries.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Common {
    pub position: Vec3,
    /// Euler radians, XYZ order; `None` when not given.
    pub rotation: Option<Vec3>,
    pub scale: Vec3,
    pub visible: bool,
    /// Radians per second about each axis.
    pub spin: Vec3,
    pub transition: Option<Transition>,
}

impl Common {
    fn read(value: &Value) -> Self {
        let scale = match &value["scale"] {
            Value::Number(_) => number(&value["scale"]).map(|s| [s; 3]),
            other => vec3(other),
        };
        let transition = value["transition"].as_object().and_then(|transition| {
            let ms = transition.get("duration").and_then(number)?;
            (ms > 0.0).then(|| Transition {
                seconds: ms / 1000.0,
                easing: match transition.get("easing").and_then(Value::as_str) {
                    Some("linear") => Easing::Linear,
                    Some("ease-in") => Easing::EaseIn,
                    Some("ease-out") => Easing::EaseOut,
                    Some("ease-in-out") => Easing::EaseInOut,
                    _ => Easing::Ease,
                },
            })
        });
        Self {
            position: vec3(&value["position"]).unwrap_or([0.0; 3]),
            rotation: vec3(&value["rotation"]),
            scale: scale.unwrap_or([1.0; 3]),
            visible: value["visible"].as_bool().unwrap_or(true),
            spin: vec3(&value["spin"]).unwrap_or([0.0; 3]),
            transition,
        }
    }
}

/// `<scene>`'s own settings.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Settings {
    pub background: Rgba,
    pub ambient: Option<(Rgba, Option<f32>)>,
    pub msaa: u32,
    pub tonemapping: bool,
    pub bloom: bool,
}

impl Settings {
    pub(crate) fn read(value: &Value) -> Self {
        let ambient = value["ambient"].as_object().map(|ambient| {
            (
                ambient.get("color").and_then(color).unwrap_or([1.0; 4]),
                ambient.get("intensity").and_then(number),
            )
        });
        Self {
            background: color(&value["background"]).unwrap_or([0.0; 4]),
            ambient,
            msaa: if value["msaa"].as_u64() == Some(1) {
                1
            } else {
                4
            },
            tonemapping: value["tonemapping"].as_bool().unwrap_or(true),
            bloom: value["bloom"].as_bool().unwrap_or(false),
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Orbit {
    pub target: Option<Vec3>,
    pub min_distance: f32,
    pub max_distance: f32,
    /// Radians per second about the target while nobody drags.
    pub auto_rotate: f32,
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Camera {
    pub orthographic: bool,
    pub fov_degrees: f32,
    pub near: Option<f32>,
    pub far: Option<f32>,
    pub look_at: Option<Vec3>,
    pub orbit: Option<Orbit>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum LightType {
    Directional,
    Point,
    Spot,
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Light {
    pub kind: LightType,
    pub color: Rgba,
    pub intensity: Option<f32>,
    pub range: Option<f32>,
    pub angle: Option<f32>,
    pub shadows: bool,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Geometry {
    Box { size: Vec3 },
    Sphere { radius: f32, segments: u32 },
    Plane { size: [f32; 2] },
    Cylinder { radius: f32, height: f32 },
    Torus { radius: f32, tube: f32 },
    Capsule { radius: f32, length: f32 },
}

impl Geometry {
    fn read(value: &Value) -> Self {
        let or = |key: &str, fallback: f32| number(&value[key]).unwrap_or(fallback);
        match value["type"].as_str().unwrap_or("box") {
            "sphere" => Self::Sphere {
                radius: or("radius", 0.5),
                segments: value["segments"]
                    .as_u64()
                    .map_or(32, |n| n.clamp(3, 512) as u32),
            },
            "plane" => Self::Plane {
                size: value["size"]
                    .as_array()
                    .filter(|size| size.len() == 2)
                    .and_then(|size| Some([number(&size[0])?, number(&size[1])?]))
                    .unwrap_or([1.0, 1.0]),
            },
            "cylinder" => Self::Cylinder {
                radius: or("radius", 0.5),
                height: or("height", 1.0),
            },
            "torus" => Self::Torus {
                radius: or("radius", 0.5),
                tube: or("tube", 0.2),
            },
            "capsule" => Self::Capsule {
                radius: or("radius", 0.5),
                length: or("length", 1.0),
            },
            _ => Self::Box {
                size: vec3(&value["size"]).unwrap_or([1.0; 3]),
            },
        }
    }

    /// Equal geometries share one mesh (and draw in one batch); the bits make it a map key.
    pub(crate) fn key(&self) -> (u8, [u32; 3]) {
        let bits = |values: [f32; 3]| values.map(f32::to_bits);
        match *self {
            Self::Box { size } => (0, bits(size)),
            Self::Sphere { radius, segments } => (1, [radius.to_bits(), segments, 0]),
            Self::Plane { size } => (2, bits([size[0], size[1], 0.0])),
            Self::Cylinder { radius, height } => (3, bits([radius, height, 0.0])),
            Self::Torus { radius, tube } => (4, bits([radius, tube, 0.0])),
            Self::Capsule { radius, length } => (5, bits([radius, length, 0.0])),
        }
    }
}

/// `material.blend`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) enum Blend {
    /// Opaque, or alpha-blended when the colour's alpha or `opacity` is below 1.
    Normal,
    /// Alpha-blended whatever the alpha, writing no depth.
    Alpha,
    /// Adds its light to what is behind it, writing no depth.
    Additive,
}

/// `material.side`: the faces drawn.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) enum Side {
    Front,
    Back,
    Double,
}

/// How a shader uses a resource it binds.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) enum Access {
    /// A texture read through a sampler or `textureLoad`.
    Sampled,
    Read,
    Write,
    ReadWrite,
}

impl Access {
    fn read(value: Option<&Value>, default: Self) -> Self {
        match value.and_then(Value::as_str) {
            Some("sampled") => Self::Sampled,
            Some("read") => Self::Read,
            Some("write") => Self::Write,
            Some("read_write") => Self::ReadWrite,
            _ => default,
        }
    }

    pub(crate) fn writes(self) -> bool {
        matches!(self, Self::Write | Self::ReadWrite)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) enum Address {
    Clamp,
    Repeat,
    Mirror,
}

/// One named binding of a shader: a `<buffer>`, a `<texture>` or a sampler.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub(crate) enum Binding {
    Buffer {
        resource: String,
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

impl Binding {
    fn read(value: &Value) -> Option<Self> {
        let value = value.as_object()?;
        if let Some(resource) = value.get("buffer").and_then(Value::as_str) {
            return Some(Self::Buffer {
                resource: resource.to_string(),
                access: match Access::read(value.get("access"), Access::Read) {
                    Access::Sampled | Access::Read => Access::Read,
                    _ => Access::ReadWrite,
                },
                wgsl: value
                    .get("type")
                    .and_then(Value::as_str)
                    .unwrap_or("array<f32>")
                    .to_string(),
            });
        }
        if let Some(resource) = value.get("texture").and_then(Value::as_str) {
            return Some(Self::Texture {
                resource: resource.to_string(),
                access: Access::read(value.get("access"), Access::Sampled),
            });
        }
        let filter = value.get("sampler").and_then(Value::as_str)?;
        Some(Self::Sampler {
            linear: filter != "nearest",
            address: match value.get("address").and_then(Value::as_str) {
                Some("repeat") => Address::Repeat,
                Some("mirror") => Address::Mirror,
                _ => Address::Clamp,
            },
        })
    }
}

/// A shader's bindings by WGSL name, and its uniform block: 1 to 4 numbers each (`f32`,
/// `vec2/3/4<f32>`) or 16 (`mat4x4<f32>`, column by column).
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct Bindings {
    pub resources: Vec<(String, Binding)>,
    pub uniforms: Vec<(String, Vec<f32>)>,
}

impl Bindings {
    fn read(value: &Value) -> Self {
        let resources = value["bindings"]
            .as_object()
            .map_or_else(Vec::new, |bindings| {
                bindings
                    .iter()
                    .filter_map(|(name, binding)| Some((name.clone(), Binding::read(binding)?)))
                    .collect()
            });
        let uniforms = value["uniforms"]
            .as_object()
            .map_or_else(Vec::new, |uniforms| {
                uniforms
                    .iter()
                    .filter_map(|(name, value)| {
                        let values: Vec<f32> = match value {
                            Value::Array(items) => {
                                items.iter().map(number).collect::<Option<_>>()?
                            }
                            other => vec![number(other)?],
                        };
                        matches!(values.len(), 1..=4 | 16).then(|| (name.clone(), values))
                    })
                    .collect()
            });
        Self {
            resources,
            uniforms,
        }
    }

    /// Equal but for the uniforms' values: the same shader and bind group layout serve both.
    pub(crate) fn same_layout(&self, other: &Self) -> bool {
        self.resources == other.resources
            && self.uniforms.len() == other.uniforms.len()
            && self
                .uniforms
                .iter()
                .zip(&other.uniforms)
                .all(|((a, x), (b, y))| a == b && x.len() == y.len())
    }
}

/// `material.shader`: the app's WGSL functions drawing the surface.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Shader {
    pub code: String,
    pub fragment: String,
    /// The app's vertex function; Bevy's mesh vertex stage when `None`.
    pub vertex: Option<String>,
    pub bindings: Bindings,
}

impl Shader {
    fn read(value: &Value) -> Option<Self> {
        let code = value["code"].as_str()?.to_string();
        Some(Self {
            code,
            fragment: value["fragment"].as_str().unwrap_or("fragment").to_string(),
            vertex: value["vertex"].as_str().map(str::to_string),
            bindings: Bindings::read(value),
        })
    }

    pub(crate) fn same_layout(&self, other: &Self) -> bool {
        self.code == other.code
            && self.fragment == other.fragment
            && self.vertex == other.vertex
            && self.bindings.same_layout(&other.bindings)
    }
}

/// `<compute>`: the app's WGSL compute entry point, run each frame.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Compute {
    pub code: String,
    pub entry: String,
    pub workgroups: [u32; 3],
    pub bindings: Bindings,
}

pub(crate) fn compute(node: &Node) -> Compute {
    let value = &node.extra().scene3d;
    let count = |value: &Value| {
        value
            .as_u64()
            .map_or(1, |n| n.min(u64::from(u32::MAX)) as u32)
    };
    let workgroups = match &value["workgroups"] {
        Value::Array(counts) => {
            let mut workgroups = [1; 3];
            for (slot, value) in workgroups.iter_mut().zip(counts) {
                *slot = count(value);
            }
            workgroups
        }
        other => [count(other), 1, 1],
    };
    Compute {
        code: value["code"].as_str().unwrap_or_default().to_string(),
        entry: value["entry"].as_str().unwrap_or("main").to_string(),
        workgroups,
        bindings: Bindings::read(value),
    }
}

/// A `<texture>`'s texel format.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) enum Format {
    Rgba8Unorm,
    Rgba16Float,
    Rgba32Float,
    R32Float,
    Rg32Float,
}

impl Format {
    /// Its WGSL name, as a storage texture's format.
    pub(crate) fn wgsl(self) -> &'static str {
        match self {
            Self::Rgba8Unorm => "rgba8unorm",
            Self::Rgba16Float => "rgba16float",
            Self::Rgba32Float => "rgba32float",
            Self::R32Float => "r32float",
            Self::Rg32Float => "rg32float",
        }
    }
}

/// A `<buffer>` or `<texture>`'s description: what it is made from, not its contents.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Resource {
    Buffer {
        size: u64,
        /// `data`, as the bytes it starts with (`dataType`: f32, u32 or i32 each).
        data: Option<Vec<u8>>,
    },
    Texture {
        size: [u32; 3],
        three_d: bool,
        format: Format,
    },
}

/// A `<buffer>` or `<texture>` node's name and description; `None` without a name.
pub(crate) fn resource(node: &Node) -> Option<(String, Resource)> {
    let value = &node.extra().scene3d;
    let name = value["name"].as_str().filter(|name| !name.is_empty())?;
    let resource = match node.kind {
        NodeKind::Buffer => {
            let kind = value["dataType"].as_str();
            let data = value["data"].as_array().map(|values| {
                let mut bytes = Vec::with_capacity(values.len() * 4);
                for value in values {
                    bytes.extend_from_slice(&match kind {
                        Some("u32") => (value.as_u64().unwrap_or(0) as u32).to_le_bytes(),
                        Some("i32") => (value.as_i64().unwrap_or(0) as i32).to_le_bytes(),
                        _ => number(value).unwrap_or(0.0).to_le_bytes(),
                    });
                }
                bytes
            });
            Resource::Buffer {
                size: value["size"].as_u64().unwrap_or(0),
                data,
            }
        }
        NodeKind::Texture => {
            let size: Vec<u32> = value["size"].as_array().map_or_else(Vec::new, |size| {
                size.iter()
                    .map(|n| n.as_u64().unwrap_or(1).clamp(1, u64::from(u32::MAX)) as u32)
                    .collect()
            });
            let three_d = value["dimension"].as_str() == Some("3d") || size.len() == 3;
            Resource::Texture {
                size: [
                    size.first().copied().unwrap_or(1),
                    size.get(1).copied().unwrap_or(1),
                    if three_d {
                        size.get(2).copied().unwrap_or(1)
                    } else {
                        1
                    },
                ],
                three_d,
                format: match value["format"].as_str() {
                    Some("rgba8unorm") => Format::Rgba8Unorm,
                    Some("rgba32float") => Format::Rgba32Float,
                    Some("r32float") => Format::R32Float,
                    Some("rg32float") => Format::Rg32Float,
                    _ => Format::Rgba16Float,
                },
            }
        }
        _ => return None,
    };
    Some((name.to_string(), resource))
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Material {
    pub color: Rgba,
    pub metallic: f32,
    pub roughness: f32,
    pub emissive: Rgba,
    pub emissive_intensity: f32,
    pub opacity: f32,
    pub unlit: bool,
    pub texture: Option<String>,
    pub blend: Blend,
    pub side: Side,
    /// In place of the PBR surface: the app's WGSL.
    pub shader: Option<Shader>,
}

impl Material {
    fn read(value: &Value) -> Self {
        Self {
            color: color(&value["color"]).unwrap_or([1.0; 4]),
            metallic: number(&value["metallic"]).unwrap_or(0.0).clamp(0.0, 1.0),
            roughness: number(&value["roughness"]).unwrap_or(0.5).clamp(0.0, 1.0),
            emissive: color(&value["emissive"]).unwrap_or([0.0, 0.0, 0.0, 1.0]),
            emissive_intensity: number(&value["emissiveIntensity"]).unwrap_or(1.0),
            opacity: number(&value["opacity"]).unwrap_or(1.0).clamp(0.0, 1.0),
            unlit: value["unlit"].as_bool().unwrap_or(false),
            texture: value["texture"]
                .as_str()
                .filter(|path| !path.is_empty())
                .map(str::to_string),
            blend: match value["blend"].as_str() {
                Some("alpha") => Blend::Alpha,
                Some("additive") => Blend::Additive,
                _ => Blend::Normal,
            },
            side: match value["side"].as_str() {
                Some("back") => Side::Back,
                Some("double") => Side::Double,
                _ => Side::Front,
            },
            shader: value["shader"]
                .is_object()
                .then(|| Shader::read(&value["shader"]))
                .flatten(),
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Clip {
    Name(String),
    Index(usize),
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Animation {
    pub clip: Clip,
    pub looped: bool,
    pub speed: f32,
    pub playing: bool,
}

impl Animation {
    fn read(value: &Value) -> Self {
        Self {
            clip: match &value["clip"] {
                Value::String(name) => Clip::Name(name.clone()),
                other => Clip::Index(other.as_u64().unwrap_or(0) as usize),
            },
            looped: value["loop"].as_bool().unwrap_or(true),
            speed: number(&value["speed"]).unwrap_or(1.0),
            playing: value["playing"].as_bool().unwrap_or(true),
        }
    }
}

/// What an entity is, by kind.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Kind {
    Group,
    Camera(Camera),
    Light(Light),
    Mesh(Geometry, Material),
    Model {
        src: String,
        animation: Animation,
        /// In place of every material in the file.
        material: Option<Material>,
        /// The `<buffer>` its world-space vertex positions are written to each frame.
        vertices: Option<String>,
        /// The `<buffer>` its triangles' vertex indices are written to.
        indices: Option<String>,
    },
    Instances {
        geometry: Geometry,
        material: Material,
        /// Every copy turns to face the camera.
        billboard: bool,
    },
}

impl Kind {
    /// The same kind of thing: changing between kinds makes the entity again.
    pub(crate) fn same_kind(&self, other: &Self) -> bool {
        std::mem::discriminant(self) == std::mem::discriminant(other)
    }
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Entity {
    pub common: Common,
    pub kind: Kind,
}

/// An entity node's properties; `None` for a node no scene holds as an entity.
pub(crate) fn entity(node: &Node) -> Option<Entity> {
    let value = &node.extra().scene3d;
    let kind = match node.kind {
        NodeKind::Group => Kind::Group,
        NodeKind::Camera => Kind::Camera(camera(value)),
        NodeKind::Light => Kind::Light(Light {
            kind: match value["type"].as_str() {
                Some("point") => LightType::Point,
                Some("spot") => LightType::Spot,
                _ => LightType::Directional,
            },
            color: color(&value["color"]).unwrap_or([1.0; 4]),
            intensity: number(&value["intensity"]),
            range: number(&value["range"]),
            angle: number(&value["angle"]),
            shadows: value["shadows"].as_bool().unwrap_or(false),
        }),
        NodeKind::Mesh => Kind::Mesh(
            Geometry::read(&value["geometry"]),
            Material::read(&value["material"]),
        ),
        NodeKind::Model => Kind::Model {
            src: node.extra().src.clone(),
            animation: Animation::read(&value["animation"]),
            material: value["material"]
                .is_object()
                .then(|| Material::read(&value["material"])),
            vertices: value["vertices"]
                .as_str()
                .filter(|name| !name.is_empty())
                .map(str::to_string),
            indices: value["indices"]
                .as_str()
                .filter(|name| !name.is_empty())
                .map(str::to_string),
        },
        NodeKind::Instances => Kind::Instances {
            geometry: Geometry::read(&value["geometry"]),
            material: Material::read(&value["material"]),
            billboard: value["billboard"].as_bool().unwrap_or(false),
        },
        _ => return None,
    };
    Some(Entity {
        common: Common::read(value),
        kind,
    })
}

fn camera(value: &Value) -> Camera {
    let orbit = match &value["orbit"] {
        Value::Bool(true) => Some(Orbit {
            target: None,
            min_distance: 0.0,
            max_distance: f32::INFINITY,
            auto_rotate: 0.0,
        }),
        Value::Object(orbit) => {
            let get = |key: &str| orbit.get(key).and_then(number);
            Some(Orbit {
                target: orbit.get("target").and_then(vec3),
                min_distance: get("minDistance").unwrap_or(0.0).max(0.0),
                max_distance: get("maxDistance").unwrap_or(f32::INFINITY),
                auto_rotate: get("autoRotate").unwrap_or(0.0),
            })
        }
        _ => None,
    };
    Camera {
        orthographic: value["projection"].as_str() == Some("orthographic"),
        fov_degrees: number(&value["fov"]).unwrap_or(50.0).clamp(1.0, 179.0),
        near: number(&value["near"]).filter(|near| *near > 0.0),
        far: number(&value["far"]).filter(|far| *far > 0.0),
        look_at: vec3(&value["lookAt"]),
        orbit,
    }
}

/// `<instances>`' copies: position, Euler rotation (XYZ) and uniform scale, 7 numbers each. A
/// trailing partial copy is left out.
pub(crate) fn instances(node: &Node) -> Vec<[f32; 7]> {
    let Some(values) = node.extra().scene3d["instances"].as_array() else {
        return Vec::new();
    };
    values
        .as_chunks::<7>()
        .0
        .iter()
        .map(|chunk| {
            let mut copy = [0.0; 7];
            for (slot, value) in copy.iter_mut().zip(chunk) {
                *slot = number(value).unwrap_or(0.0);
            }
            copy
        })
        .collect()
}
