import { nativeAssetPath } from "#tarve/assets";
import { _nativeJsx, jsx, type BaseProps, type Child, type VNode } from "./jsx-runtime";
import type { NativeNode, Scene3dAnimation, Scene3dBuffer, Scene3dCamera, Scene3dCompute, Scene3dGeometry, Scene3dLight, Scene3dMaterial, Scene3dSettings, Scene3dTexture, Scene3dTransform } from "./protocol";

/** The kinds a `<scene>` holds, at any depth. */
export const SCENE_ENTITY_KINDS: ReadonlySet<string> = new Set(["group", "camera", "light", "mesh", "model", "instances", "buffer", "texture", "compute"]);
/** `<scene>` and its entities. */
export const SCENE_KINDS: ReadonlySet<string> = new Set(["scene", ...SCENE_ENTITY_KINDS]);

/** What a pointer hit on a mesh, model or instances: its node id and, for `<instances>`, which copy. */
export interface ScenePointerEvent {
  id: string;
  /** `<instances>`: the copy hit (its offset in `instances` divided by 7). */
  index?: number;
}
export interface ModelLoadEvent {
  /** The file's animation clip names, in order (what `animation.clip` names or indexes). */
  clips: string[];
  /** How many vertices its meshes hold: the positions `vertices` writes. */
  vertices: number;
  /** How many triangles `indices` writes, 3 indices each. */
  triangles: number;
}
export interface ModelErrorEvent { message: string }

/** `<scene>`: a laid-out box (style sizes, rounds, clips and fades it) that renders the 3D entities inside it. */
export interface SceneProps extends BaseProps, Scene3dSettings {
  /** A press on the scene box that no orbit drag took. */
  onClick?: () => void;
  /** The scene cannot render (no 3D support in this build, no GPU, a failure of the 3D renderer): it shows nothing until the app changes its scene settings or its entities, when it tries again (as an `<img>` given a new `src`); a change of its box's style or layout alone does not. */
  onError?: (event: ModelErrorEvent) => void;
}
/**
 * Every entity's transform, relative to its parent entity. `rotation` is Euler radians (XYZ order),
 * `scale` a number or per axis, `spin` radians per second turned natively (no JS per frame), and
 * `transition` animates changes of `position`, `rotation` and `scale` natively.
 */
export interface EntityProps extends Scene3dTransform {
  id?: string;
  key?: string | number;
  children?: Child;
}
/** Native picking on meshes, models and instances. */
export interface PickableProps {
  onClick?: (event: ScenePointerEvent) => void;
  onPointerEnter?: (event: ScenePointerEvent) => void;
  onPointerLeave?: (event: ScenePointerEvent) => void;
}
export type GroupProps = EntityProps;
export type CameraProps = EntityProps & Omit<Scene3dCamera, keyof Scene3dTransform>;
export type LightProps = EntityProps & Omit<Scene3dLight, keyof Scene3dTransform>;
export interface MeshProps extends EntityProps, PickableProps {
  geometry: Scene3dGeometry;
  material?: Scene3dMaterial;
  /** `material.texture` cannot load (no such file, not an image): the mesh draws without it. */
  onError?: (event: ModelErrorEvent) => void;
}
export interface ModelProps extends EntityProps, PickableProps {
  /** A `.glb`/`.gltf` file; a relative path resolves against the app, as an image's does. */
  src: string;
  animation?: Scene3dAnimation;
  /** In place of every material in the file (a glowing or ghostly look); without it, the file's own. */
  material?: Scene3dMaterial;
  /** A `<buffer>`'s name: each frame the meshes' world-space vertex positions (`vec4<f32>`, w = 1, as skinned and animated) are written into it, `onLoad`'s `vertices` of them. */
  vertices?: string;
  /** A `<buffer>`'s name: the triangles are written into it as `u32` indices of the vertices `vertices` writes, 3 each, `onLoad`'s `triangles` of them (as three.js's `geometry.index`), when the model is spawned and whenever the buffer is made again or this name changes. A mesh without indices draws its vertices in order; a triangle strip is listed as three.js's GLTFLoader lists it (every other triangle reversed to keep its winding, degenerate ones kept); one of lines or points is left out. */
  indices?: string;
  onLoad?: (event: ModelLoadEvent) => void;
  onError?: (event: ModelErrorEvent) => void;
}
export interface InstancesProps extends EntityProps, PickableProps {
  geometry: Scene3dGeometry;
  material?: Scene3dMaterial;
  /** 7 numbers per copy: `x, y, z, rx, ry, rz, uniformScale`. Drawn GPU-instanced. */
  instances: readonly number[] | Float32Array | Float64Array;
  /** Every copy faces the camera each frame, as a sprite does: a `plane` shows its face with the texture's top up, `rz` turns it in place, `rx` and `ry` are ignored. */
  billboard?: boolean;
  /** `material.texture` cannot load (no such file, not an image): the copies draw without it. */
  onError?: (event: ModelErrorEvent) => void;
}
/** A scene's GPU resource or compute pass: no transform, no children. */
interface GpuNodeProps {
  id?: string;
  key?: string | number;
  /** The GPU refuses it (a size or format it cannot hold, WGSL that does not compile, a binding naming no resource). */
  onError?: (event: ModelErrorEvent) => void;
}
export interface BufferProps extends GpuNodeProps, Omit<Scene3dBuffer, "data"> {
  /** What it starts with; a `Uint32Array` or `Int32Array` sets `dataType`. */
  data?: readonly number[] | Float32Array | Uint32Array | Int32Array;
}
export interface TextureProps extends GpuNodeProps, Scene3dTexture {}
export interface ComputeProps extends GpuNodeProps, Scene3dCompute {}

/** `<scene>` as a component. */
export function Scene(props: SceneProps): VNode { return jsx("scene", props); }
/** `<group>`: moves, turns and scales the entities inside it together. */
export function Group(props: GroupProps): VNode { return jsx("group", props); }
/** `<camera>`: the first in document order views the scene. */
export function Camera(props: CameraProps): VNode { return jsx("camera", props); }
/** `<light>`. */
export function Light(props: LightProps): VNode { return jsx("light", props); }
/** `<mesh>`: a built-in shape. */
export function Mesh(props: MeshProps): VNode { return jsx("mesh", props); }
/** `<model>`: a glTF file, with its animations. */
export function Model(props: ModelProps): VNode { return jsx("model", props); }
/** `<instances>`: many copies of one shape in one draw. */
export function Instances(props: InstancesProps): VNode { return jsx("instances", props); }
/** `<buffer>`: a GPU storage buffer the scene's shaders bind by name. */
export function GpuBuffer(props: BufferProps): VNode { return jsx("buffer", props); }
/** `<texture>`: a 2D or 3D GPU texture the scene's shaders bind by name. */
export function GpuTexture(props: TextureProps): VNode { return jsx("texture", props); }
/** `<compute>`: a WGSL compute pass run each frame before the scene is drawn. */
export function Compute(props: ComputeProps): VNode { return jsx("compute", props); }

const TRANSFORM = ["position", "rotation", "scale", "visible", "spin", "transition"];
/** The props each kind carries in `scene3d`. */
const FIELDS: Record<string, readonly string[]> = {
  scene: ["background", "ambient", "msaa", "tonemapping", "bloom"],
  group: TRANSFORM,
  camera: [...TRANSFORM, "projection", "fov", "near", "far", "lookAt", "orbit"],
  light: [...TRANSFORM, "type", "color", "intensity", "range", "angle", "shadows"],
  mesh: [...TRANSFORM, "geometry", "material"],
  model: [...TRANSFORM, "animation", "material", "vertices", "indices"],
  instances: [...TRANSFORM, "geometry", "material", "instances", "billboard"],
  buffer: ["name", "size", "data", "dataType"],
  texture: ["name", "size", "dimension", "format"],
  compute: ["code", "entry", "workgroups", "bindings", "uniforms"],
};

/**
 * A copy of plain data without undefined values, typed arrays as number arrays: compiled nodes are
 * never written once made, so they cannot share an array the app changes in place.
 */
function copyData(value: unknown): unknown {
  if (typeof value !== "object" || value === null) return value;
  if (ArrayBuffer.isView(value)) return Array.from(value as unknown as ArrayLike<number>);
  if (Array.isArray(value)) return value.map(copyData);
  const out: Record<string, unknown> = {};
  for (const key in value) {
    const item = (value as Record<string, unknown>)[key];
    if (item !== undefined) out[key] = copyData(item);
  }
  return out;
}

const sceneEvent = (id: string, index: number | undefined): ScenePointerEvent => index === undefined ? { id } : { id, index };

/** The native element a scene intrinsic (`<scene>`, `<mesh>`…) compiles as: its props gathered into `scene3d`. */
export function expandScene(type: string, props: Record<string, any>, path: string): VNode {
  const fields = FIELDS[type]!;
  const scene3d: Record<string, unknown> = {};
  for (const key of fields) if (props[key] !== undefined) scene3d[key] = copyData(props[key]);
  if (type === "scene") {
    const rest: Record<string, any> = {};
    for (const key in props) if (!fields.includes(key) && key !== "onError") rest[key] = props[key];
    if (props.onError) rest.onSceneError = props.onError;
    return _nativeJsx("scene", { ...rest, scene3d });
  }
  if ((type === "mesh" || type === "instances") && typeof props.geometry?.type !== "string") throw new TypeError(`<${type}> needs a geometry such as { type: "box" }.`);
  if (type === "light" && props.type === undefined) throw new TypeError(`<light> needs a type: "directional", "point" or "spot".`);
  if ((type === "buffer" || type === "texture") && (typeof props.name !== "string" || !props.name)) throw new TypeError(`<${type}> needs a name: what shaders bind it by.`);
  if (type === "buffer" && props.dataType === undefined) {
    if (props.data instanceof Uint32Array) scene3d.dataType = "u32";
    else if (props.data instanceof Int32Array) scene3d.dataType = "i32";
  }
  if (type === "texture" && (!Array.isArray(props.size) || props.size.length < 2 || props.size.length > 3)) throw new TypeError(`<texture> needs a size: [width, height] or [width, height, depth].`);
  if (type === "compute" && (typeof props.code !== "string" || !props.code)) throw new TypeError("<compute> needs code: WGSL with its entry point.");
  if ((type === "mesh" || type === "instances" || type === "model") && props.material?.shader !== undefined && typeof props.material.shader.code !== "string") throw new TypeError(`<${type}> material.shader needs code: WGSL with its fragment function.`);
  if (type === "instances") {
    const count = (scene3d.instances as number[] | undefined)?.length;
    if (count === undefined || count % 7 !== 0) throw new RangeError(`<instances> takes 7 numbers per copy (x, y, z, rx, ry, rz, scale); got ${count ?? "none"}.`);
  }
  const material = scene3d.material as Scene3dMaterial | undefined;
  if (typeof material?.texture === "string") (material as { texture: string }).texture = nativeAssetPath(material.texture);
  const id = String(props.id ?? path);
  const native: Record<string, unknown> = { id, scene3d, children: props.children };
  const { onClick, onPointerEnter, onPointerLeave } = props as PickableProps;
  // A hit `<instances>` copy's click gives its index; a mesh's or a model's gives the pointer's details.
  if (onClick) native.onClick = (hit?: number | object) => onClick(sceneEvent(id, typeof hit === "number" ? hit : undefined));
  if (onPointerEnter || onPointerLeave) {
    native.onHover = (entered: boolean, index?: number) => (entered ? onPointerEnter : onPointerLeave)?.(sceneEvent(id, index));
  }
  if (props.onError) native.onSceneError = props.onError;
  if (type === "model") {
    if (typeof props.src !== "string" || !props.src) throw new TypeError("<model> needs a src: a .glb or .gltf file.");
    native.src = nativeAssetPath(props.src);
    if (props.onLoad) native.onSceneLoad = props.onLoad;
  }
  return _nativeJsx(type, native);
}

/** Writes a compiled scene node's `scene3d` (and a model's `src`), once its children are compiled: entities all. */
export function compileSceneNode(node: NativeNode, props: Record<string, any>): void {
  for (const child of node.children) {
    if (!SCENE_ENTITY_KINDS.has(child.kind)) {
      throw new Error(`<${child.kind}> cannot be inside a <${node.kind}>: a scene holds only <group>, <camera>, <light>, <mesh>, <model>, <instances>, <buffer>, <texture> and <compute>.`);
    }
  }
  node.scene3d = props.scene3d;
  if (node.kind === "model") node.src = props.src;
}
