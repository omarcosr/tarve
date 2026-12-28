//! A node's `scene3d` (`protocol::scene3d`) read into what the scene world applies. Absent or
//! malformed values read as their defaults: the app's types check them before they are sent.
use crate::protocol::scene3d::{self as app, Scene3d};
pub(crate) use crate::protocol::scene3d::{Access, Address, Binding};
use crate::protocol::{Node, NodeKind};

pub(crate) type Vec3 = [f32; 3];

/// A colour in sRGB, straight alpha, 0..1.
pub(crate) type Rgba = [f32; 4];

static UNSET: Scene3d = Scene3d::EMPTY;

/// What `node` set in `scene3d`.
fn of(node: &Node) -> &Scene3d {
    node.extra().scene3d.as_deref().unwrap_or(&UNSET)
}

/// A CSS colour (`#rrggbb`, `rgb()`, a name…) in sRGB.
pub(crate) fn color(text: Option<&str>) -> Option<Rgba> {
    let text = text?.trim();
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
    fn read(props: &Scene3d) -> Self {
        let transition = props.transition.as_ref().and_then(|transition| {
            (transition.duration > 0.0).then_some(Transition {
                seconds: transition.duration / 1000.0,
                easing: match transition.easing.as_deref() {
                    Some("linear") => Easing::Linear,
                    Some("ease-in") => Easing::EaseIn,
                    Some("ease-out") => Easing::EaseOut,
                    Some("ease-in-out") => Easing::EaseInOut,
                    _ => Easing::Ease,
                },
            })
        });
        Self {
            position: props.position.unwrap_or([0.0; 3]),
            rotation: props.rotation,
            scale: match props.scale {
                Some(app::Scale::Uniform(scale)) => [scale; 3],
                Some(app::Scale::Axes(axes)) => axes,
                None => [1.0; 3],
            },
            visible: props.visible.unwrap_or(true),
            spin: props.spin.unwrap_or([0.0; 3]),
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
    pub(crate) fn read(props: Option<&Scene3d>) -> Self {
        let props = props.unwrap_or(&UNSET);
        let ambient = props.ambient.as_ref().map(|ambient| {
            (
                color(ambient.color.as_deref()).unwrap_or([1.0; 4]),
                ambient.intensity,
            )
        });
        Self {
            background: color(props.background.as_deref()).unwrap_or([0.0; 4]),
            ambient,
            msaa: if props.msaa == Some(1) { 1 } else { 4 },
            tonemapping: props.tonemapping.unwrap_or(true),
            bloom: props.bloom.unwrap_or(false),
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
    fn read(geometry: Option<&app::Geometry>) -> Self {
        let or = |field: fn(&app::Geometry) -> Option<f32>, fallback: f32| {
            geometry.and_then(field).unwrap_or(fallback)
        };
        let size = geometry.and_then(|geometry| geometry.size.as_deref());
        match geometry
            .and_then(|geometry| geometry.r#type.as_deref())
            .unwrap_or("box")
        {
            "sphere" => Self::Sphere {
                radius: or(|geometry| geometry.radius, 0.5),
                segments: geometry
                    .and_then(|geometry| geometry.segments)
                    .map_or(32, |n| n.clamp(3, 512) as u32),
            },
            "plane" => Self::Plane {
                size: size
                    .and_then(|size| <[f32; 2]>::try_from(size).ok())
                    .unwrap_or([1.0, 1.0]),
            },
            "cylinder" => Self::Cylinder {
                radius: or(|geometry| geometry.radius, 0.5),
                height: or(|geometry| geometry.height, 1.0),
            },
            "torus" => Self::Torus {
                radius: or(|geometry| geometry.radius, 0.5),
                tube: or(|geometry| geometry.tube, 0.2),
            },
            "capsule" => Self::Capsule {
                radius: or(|geometry| geometry.radius, 0.5),
                length: or(|geometry| geometry.length, 1.0),
            },
            _ => Self::Box {
                size: size
                    .and_then(|size| <[f32; 3]>::try_from(size).ok())
                    .unwrap_or([1.0; 3]),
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

/// A shader's bindings by WGSL name, and its uniform block: 1 to 4 numbers each (`f32`,
/// `vec2/3/4<f32>`) or 16 (`mat4x4<f32>`, column by column).
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct Bindings {
    pub resources: Vec<(String, Binding)>,
    pub uniforms: Vec<(String, Vec<f32>)>,
}

impl Bindings {
    fn of(bindings: &app::Bindings, uniforms: &app::Uniforms) -> Self {
        Self {
            resources: bindings
                .iter()
                .map(|(name, binding)| (name.clone(), binding.clone()))
                .collect(),
            uniforms: uniforms
                .iter()
                .map(|(name, values)| (name.clone(), values.clone()))
                .collect(),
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
    fn of(shader: &app::Shader) -> Self {
        Self {
            code: shader.code.clone(),
            fragment: shader
                .fragment
                .clone()
                .unwrap_or_else(|| "fragment".to_string()),
            vertex: shader.vertex.clone(),
            bindings: Bindings::of(&shader.bindings, &shader.uniforms),
        }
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
    let props = of(node);
    Compute {
        code: props.code.clone().unwrap_or_default(),
        entry: props.entry.clone().unwrap_or_else(|| "main".to_string()),
        workgroups: props.workgroups.unwrap_or([1; 3]),
        bindings: Bindings::of(&props.bindings, &props.uniforms),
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
    let props = of(node);
    let name = props.name.as_deref().filter(|name| !name.is_empty())?;
    let resource = match node.kind {
        NodeKind::Buffer => Resource::Buffer {
            size: match props.size {
                Some(app::Size::Bytes(size)) => size,
                _ => 0,
            },
            data: props.data.as_ref().map(app::BufferData::bytes),
        },
        NodeKind::Texture => {
            let size: &[u32] = match &props.size {
                Some(app::Size::Texels(size)) => size,
                _ => &[],
            };
            let three_d = props.dimension.as_deref() == Some("3d") || size.len() == 3;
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
                format: match props.format.as_deref() {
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
    fn read(material: Option<&app::Material>) -> Self {
        let unset = app::Material::default();
        let material = material.unwrap_or(&unset);
        Self {
            color: color(material.color.as_deref()).unwrap_or([1.0; 4]),
            metallic: material.metallic.unwrap_or(0.0).clamp(0.0, 1.0),
            roughness: material.roughness.unwrap_or(0.5).clamp(0.0, 1.0),
            emissive: color(material.emissive.as_deref()).unwrap_or([0.0, 0.0, 0.0, 1.0]),
            emissive_intensity: material.emissive_intensity.unwrap_or(1.0),
            opacity: material.opacity.unwrap_or(1.0).clamp(0.0, 1.0),
            unlit: material.unlit.unwrap_or(false),
            texture: material
                .texture
                .as_deref()
                .filter(|path| !path.is_empty())
                .map(str::to_string),
            blend: match material.blend.as_deref() {
                Some("alpha") => Blend::Alpha,
                Some("additive") => Blend::Additive,
                _ => Blend::Normal,
            },
            side: match material.side.as_deref() {
                Some("back") => Side::Back,
                Some("double") => Side::Double,
                _ => Side::Front,
            },
            shader: material.shader.as_ref().map(Shader::of),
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
    fn read(animation: Option<&app::Animation>) -> Self {
        Self {
            clip: match animation.and_then(|animation| animation.clip.as_ref()) {
                Some(app::Clip::Name(name)) => Clip::Name(name.clone()),
                Some(app::Clip::Index(index)) => Clip::Index(*index as usize),
                None => Clip::Index(0),
            },
            looped: animation
                .and_then(|animation| animation.r#loop)
                .unwrap_or(true),
            speed: animation
                .and_then(|animation| animation.speed)
                .unwrap_or(1.0),
            playing: animation
                .and_then(|animation| animation.playing)
                .unwrap_or(true),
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
    let props = of(node);
    let name = |name: &Option<String>| {
        name.as_deref()
            .filter(|name| !name.is_empty())
            .map(str::to_string)
    };
    let kind = match node.kind {
        NodeKind::Group => Kind::Group,
        NodeKind::Camera => Kind::Camera(camera(props)),
        NodeKind::Light => Kind::Light(Light {
            kind: match props.r#type.as_deref() {
                Some("point") => LightType::Point,
                Some("spot") => LightType::Spot,
                _ => LightType::Directional,
            },
            color: color(props.color.as_deref()).unwrap_or([1.0; 4]),
            intensity: props.intensity,
            range: props.range,
            angle: props.angle,
            shadows: props.shadows.unwrap_or(false),
        }),
        NodeKind::Mesh => Kind::Mesh(
            Geometry::read(props.geometry.as_deref()),
            Material::read(props.material.as_deref()),
        ),
        NodeKind::Model => Kind::Model {
            src: node.extra().src.as_str().to_owned(),
            animation: Animation::read(props.animation.as_deref()),
            material: props
                .material
                .as_deref()
                .map(|material| Material::read(Some(material))),
            vertices: name(&props.vertices),
            indices: name(&props.indices),
        },
        NodeKind::Instances => Kind::Instances {
            geometry: Geometry::read(props.geometry.as_deref()),
            material: Material::read(props.material.as_deref()),
            billboard: props.billboard.unwrap_or(false),
        },
        _ => return None,
    };
    Some(Entity {
        common: Common::read(props),
        kind,
    })
}

fn camera(props: &Scene3d) -> Camera {
    let orbit = props.orbit.as_ref().map(|orbit| Orbit {
        target: orbit.target,
        min_distance: orbit.min_distance.unwrap_or(0.0).max(0.0),
        max_distance: orbit.max_distance.unwrap_or(f32::INFINITY),
        auto_rotate: orbit.auto_rotate.unwrap_or(0.0),
    });
    Camera {
        orthographic: props.projection.as_deref() == Some("orthographic"),
        fov_degrees: props.fov.unwrap_or(50.0).clamp(1.0, 179.0),
        near: props.near.filter(|near| *near > 0.0),
        far: props.far.filter(|far| *far > 0.0),
        look_at: props.look_at,
        orbit,
    }
}

/// `<instances>`' numbers as sent, 7 a copy (`instances`).
pub(crate) fn copies(node: &Node) -> Option<&[f32]> {
    node.extra().scene3d.as_deref()?.instances.as_deref()
}

/// `<instances>`' copies: position, Euler rotation (XYZ) and uniform scale, 7 numbers each. A
/// trailing partial copy is left out.
pub(crate) fn instances(node: &Node) -> Vec<[f32; 7]> {
    copies(node).map_or_else(Vec::new, |values| values.as_chunks::<7>().0.to_vec())
}
