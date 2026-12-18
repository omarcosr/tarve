package tarve

import (
	"fmt"
	"reflect"
	"slices"
)

// ScenePointerEvent is what a pointer hit on a mesh, model or instances: its node id and, for
// <instances>, which copy (Index, nil otherwise).
type ScenePointerEvent struct {
	ID    string
	Index *int
}

// ModelLoadEvent is a <model>'s onLoad: the file's animation clip names, how many vertices its
// meshes hold and how many triangles its indices write.
type ModelLoadEvent struct {
	Clips               []string
	Vertices, Triangles int
}

// ModelErrorEvent is a scene's, mesh's, model's or GPU node's onError.
type ModelErrorEvent struct{ Message string }

// sceneFields are the props each kind carries in "scene3d".
var sceneTransform = []string{"position", "rotation", "scale", "visible", "spin", "transition"}
var sceneFields = map[string][]string{
	"scene":     {"background", "ambient", "msaa", "tonemapping", "bloom"},
	"group":     sceneTransform,
	"camera":    append(slices.Clone(sceneTransform), "projection", "fov", "near", "far", "lookAt", "orbit"),
	"light":     append(slices.Clone(sceneTransform), "type", "color", "intensity", "range", "angle", "shadows"),
	"mesh":      append(slices.Clone(sceneTransform), "geometry", "material"),
	"model":     append(slices.Clone(sceneTransform), "animation", "material", "vertices", "indices"),
	"instances": append(slices.Clone(sceneTransform), "geometry", "material", "instances", "billboard"),
	"buffer":    {"name", "size", "data", "dataType"},
	"texture":   {"name", "size", "dimension", "format"},
	"compute":   {"code", "entry", "workgroups", "bindings", "uniforms"},
}

// Scene is <scene>: a laid-out box (style sizes, rounds, clips and fades it) that renders the 3D
// entities inside it. Props: background, ambient, msaa, tonemapping, bloom, onClick (a press no
// orbit drag took), onError (func(ModelErrorEvent): no 3D support, no GPU, a 3D renderer failure).
func Scene(p Props, kids ...Child) *VNode { return jsx("scene", props(p, kids)) }

// Group is <group>: moves, turns and scales the entities inside it together.
func Group(p Props, kids ...Child) *VNode { return jsx("group", props(p, kids)) }

// Camera is <camera>: the first in document order views the scene.
func Camera(p Props) *VNode { return jsx("camera", props(p, nil)) }

// Light is <light> (type "directional", "point" or "spot").
func Light(p Props) *VNode { return jsx("light", props(p, nil)) }

// Mesh is <mesh>: a built-in shape (geometry {"type": "box"…}). onClick, onPointerEnter and
// onPointerLeave take func(ScenePointerEvent).
func Mesh(p Props, kids ...Child) *VNode { return jsx("mesh", props(p, kids)) }

// Model is <model>: a .glb/.gltf file (src) with its animations; onLoad takes func(ModelLoadEvent).
func Model(p Props, kids ...Child) *VNode { return jsx("model", props(p, kids)) }

// Instances is <instances>: many copies of one shape in one draw, 7 numbers per copy in
// "instances" (x, y, z, rx, ry, rz, uniformScale).
func Instances(p Props, kids ...Child) *VNode { return jsx("instances", props(p, kids)) }

// GpuBuffer is <buffer>: a GPU storage buffer the scene's shaders bind by name.
func GpuBuffer(p Props) *VNode { return jsx("buffer", props(p, nil)) }

// GpuTexture is <texture>: a 2D or 3D GPU texture the scene's shaders bind by name.
func GpuTexture(p Props) *VNode { return jsx("texture", props(p, nil)) }

// Compute is <compute>: a WGSL compute pass run each frame before the scene is drawn.
func Compute(p Props) *VNode { return jsx("compute", props(p, nil)) }

// copySceneData copies plain data without nil values, number slices as []any: compiled nodes are
// never written once made, so they cannot share a slice the app changes in place.
func copySceneData(v any) any {
	switch x := v.(type) {
	case nil:
		return nil
	case map[string]any:
		out := make(map[string]any, len(x))
		for k, item := range x {
			if item != nil {
				out[k] = copySceneData(item)
			}
		}
		return out
	case []any:
		out := make([]any, len(x))
		for i, item := range x {
			out[i] = copySceneData(item)
		}
		return out
	case string, bool:
		return x
	}
	rv := reflect.ValueOf(v)
	if rv.Kind() == reflect.Slice || rv.Kind() == reflect.Array {
		out := make([]any, rv.Len())
		for i := range out {
			out[i] = copySceneData(rv.Index(i).Interface())
		}
		return out
	}
	return v
}

func sceneEvent(id string, index *int) ScenePointerEvent {
	return ScenePointerEvent{ID: id, Index: index}
}

// expandScene is the native element a scene intrinsic compiles as: its props gathered into "scene3d".
func expandScene(kind string, p Props, path string) *VNode {
	fields := sceneFields[kind]
	scene3d := S{}
	for _, key := range fields {
		if v, ok := p[key]; ok && v != nil {
			scene3d[key] = copySceneData(v)
		}
	}
	if kind == "scene" {
		rest := Props{}
		for k, v := range p {
			if !slices.Contains(fields, k) && k != "onError" {
				rest[k] = v
			}
		}
		if p["onError"] != nil {
			rest["onSceneError"] = p["onError"]
		}
		rest["scene3d"] = scene3d
		return nativeJsx("scene", rest)
	}
	if kind == "mesh" || kind == "instances" {
		if g, ok := asMap(p["geometry"]); !ok || g["type"] == nil {
			panic(fmt.Sprintf(`tarve: <%s> needs a geometry such as {"type": "box"}.`, kind))
		}
	}
	if kind == "light" && p["type"] == nil {
		panic(`tarve: <light> needs a type: "directional", "point" or "spot".`)
	}
	if (kind == "buffer" || kind == "texture") && str(p, "name") == "" {
		panic(fmt.Sprintf("tarve: <%s> needs a name: what shaders bind it by.", kind))
	}
	if kind == "buffer" && p["dataType"] == nil {
		switch p["data"].(type) {
		case []uint32:
			scene3d["dataType"] = "u32"
		case []int32:
			scene3d["dataType"] = "i32"
		}
	}
	if kind == "texture" {
		size, _ := scene3d["size"].([]any)
		if len(size) < 2 || len(size) > 3 {
			panic("tarve: <texture> needs a size: [width, height] or [width, height, depth].")
		}
	}
	if kind == "compute" && str(p, "code") == "" {
		panic("tarve: <compute> needs code: WGSL with its entry point.")
	}
	material, _ := scene3d["material"].(map[string]any)
	if kind == "mesh" || kind == "instances" || kind == "model" {
		if shader, ok := material["shader"]; ok {
			if s, _ := asMap(shader); s == nil || func() bool { _, ok := s["code"].(string); return !ok }() {
				panic(fmt.Sprintf("tarve: <%s> material.shader needs code: WGSL with its fragment function.", kind))
			}
		}
	}
	if kind == "instances" {
		list, _ := scene3d["instances"].([]any)
		if scene3d["instances"] == nil || len(list)%7 != 0 {
			count := "none"
			if scene3d["instances"] != nil {
				count = fmt.Sprint(len(list))
			}
			panic("tarve: <instances> takes 7 numbers per copy (x, y, z, rx, ry, rz, scale); got " + count + ".")
		}
	}
	if texture, ok := material["texture"].(string); ok {
		material["texture"] = nativeAssetPath(texture)
	}
	id := str(p, "id")
	if id == "" {
		id = path
	}
	native := Props{"id": id, "scene3d": scene3d, "children": p["children"]}
	// A hit <instances> copy's click gives its index; a mesh's or a model's the pointer's details.
	if onClick, ok := p["onClick"].(func(ScenePointerEvent)); ok {
		native["onClick"] = func(index *int) { onClick(sceneEvent(id, index)) }
	}
	enter, _ := p["onPointerEnter"].(func(ScenePointerEvent))
	leave, _ := p["onPointerLeave"].(func(ScenePointerEvent))
	if enter != nil || leave != nil {
		native["onHover"] = func(entered bool, index *int) {
			if entered && enter != nil {
				enter(sceneEvent(id, index))
			} else if !entered && leave != nil {
				leave(sceneEvent(id, index))
			}
		}
	}
	if p["onError"] != nil {
		native["onSceneError"] = p["onError"]
	}
	if kind == "model" {
		src := str(p, "src")
		if src == "" {
			panic("tarve: <model> needs a src: a .glb or .gltf file.")
		}
		native["src"] = nativeAssetPath(src)
		if p["onLoad"] != nil {
			native["onSceneLoad"] = p["onLoad"]
		}
	}
	return nativeJsx(kind, native)
}
