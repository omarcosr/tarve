import { describe, expect, test } from "bun:test";
import { isAbsolute, join } from "node:path";
import { Camera, Compute, GpuBuffer, GpuTexture, Image, Instances, Light, Mesh, Model, Scene, View, Window, type VNode } from "./index";
import { compileTree, diffTreeMutations } from "./reconciler";
import { createElementDispatcher, type ElementEvent } from "./app/element-events";

const box = { type: "box", size: [1, 2, 3] } as const;

describe("<scene>", () => {
  test("compiles the scene box and every entity kind with its scene3d fields", () => {
    const tree = compileTree(
      <Window title="3d">
        <scene id="stage" style={{ width: 400, height: 300, radius: 8 }} background="#101018" ambient={{ color: "#ffffff", intensity: 200 }} msaa={1} tonemapping={false} bloom>
          <camera id="cam" position={[0, 2, 6]} lookAt={[0, 0, 0]} fov={45} orbit={{ target: [0, 1, 0], autoRotate: 0.25 }} />
          <light id="sun" type="directional" intensity={8000} rotation={[-0.5, 0.25, 0]} shadows />
          <group id="rig" position={[1, 0, 0]} scale={2} spin={[0, 0.5, 0]} transition={{ duration: 300, easing: "ease-out" }}>
            <mesh id="cube" geometry={box} material={{ color: "tomato", roughness: 0.5 }} visible={false} />
          </group>
          <model id="robot" src="/models/robot.glb" animation={{ clip: "Walk", speed: 2 }} material={{ emissive: "orange", emissiveIntensity: 8, side: "double" }} vertices="points" indices="triangles" />
          <instances id="dots" geometry={{ type: "sphere", radius: 0.25 }} instances={new Float32Array([0, 0, 0, 0, 0, 0, 1, 1, 2, 3, 0, 0.5, 0, 2])} />
          <instances id="sparks" geometry={{ type: "plane", size: [0.2, 0.2] }} material={{ color: "#ffaa33", blend: "additive", opacity: 0.8 }} billboard instances={[0, 1, 0, 0, 0, 0.5, 1]} />
        </scene>
      </Window>,
    );
    const node = (id: string) => tree.nodes.get(id)!;
    expect(node("stage")).toMatchObject({ kind: "scene", style: { width: 400, height: 300, radius: 8 },
      scene3d: { background: "#101018", ambient: { color: "#ffffff", intensity: 200 }, msaa: 1, tonemapping: false, bloom: true } });
    expect(node("stage").children.map(child => child.id)).toEqual(["cam", "sun", "rig", "robot", "dots", "sparks"]);
    expect(node("cam")).toMatchObject({ kind: "camera", scene3d: { position: [0, 2, 6], lookAt: [0, 0, 0], fov: 45, orbit: { target: [0, 1, 0], autoRotate: 0.25 } } });
    expect(node("sun")).toMatchObject({ kind: "light", scene3d: { type: "directional", intensity: 8000, rotation: [-0.5, 0.25, 0], shadows: true } });
    expect(node("rig")).toMatchObject({ kind: "group", scene3d: { position: [1, 0, 0], scale: 2, spin: [0, 0.5, 0], transition: { duration: 300, easing: "ease-out" } } });
    expect(node("rig").children.map(child => child.id)).toEqual(["cube"]);
    expect(node("cube")).toMatchObject({ kind: "mesh", scene3d: { geometry: { type: "box", size: [1, 2, 3] }, material: { color: "tomato", roughness: 0.5 }, visible: false } });
    expect(node("robot")).toMatchObject({ kind: "model", src: "/models/robot.glb",
      scene3d: { animation: { clip: "Walk", speed: 2 }, material: { emissive: "orange", emissiveIntensity: 8, side: "double" }, vertices: "points", indices: "triangles" } });
    expect(node("dots")).toMatchObject({ kind: "instances", scene3d: { geometry: { type: "sphere", radius: 0.25 } } });
    expect(node("sparks").scene3d).toEqual({ geometry: { type: "plane", size: [0.2, 0.2] }, material: { color: "#ffaa33", blend: "additive", opacity: 0.8 }, billboard: true, instances: [0, 1, 0, 0, 0, 0.5, 1] });
    // A typed array goes over the wire as JSON numbers, not as an indexed object.
    expect(JSON.parse(JSON.stringify(node("dots").scene3d))).toEqual({ geometry: { type: "sphere", radius: 0.25 }, instances: [0, 0, 0, 0, 0, 0, 1, 1, 2, 3, 0, 0.5, 0, 2] });
  });

  test("a relative model src and texture resolve against the app, as an image src does", () => {
    const tree = compileTree(
      <Window title="3d">
        <Image id="poster" src={join("assets", "robot.png")} />
        <Scene id="stage">
          <Model id="robot" src={join("assets", "robot.glb")} />
          <Mesh id="floor" geometry={{ type: "plane", size: [10, 10] }} material={{ texture: join("assets", "robot.png") }} />
        </Scene>
      </Window>,
    );
    const src = tree.nodes.get("robot")!.src!;
    const texture = (tree.nodes.get("floor")!.scene3d as { material: { texture: string } }).material.texture;
    const image = tree.nodes.get("poster")!.src!;
    expect(isAbsolute(image)).toBe(true);
    expect(src).toBe(image.replace(/robot\.png$/, "robot.glb"));
    expect(texture).toBe(image);
  });

  test("a changed entity prop patches only that entity", () => {
    const view = (x: number, color: string) => compileTree(
      <Window title="3d">
        <Scene id="stage" background="#000000">
          <Camera id="cam" position={[0, 0, 5]} />
          <Light id="lamp" type="point" intensity={1000} />
          <Mesh id="cube" position={[x, 0, 0]} geometry={box} material={{ color }} />
        </Scene>
      </Window>,
    );
    const first = view(0, "red");
    expect(diffTreeMutations(first, view(0, "red"))).toEqual([]);
    const moved = view(1, "red");
    expect(diffTreeMutations(first, moved)).toEqual([
      { type: "patch", node: expect.objectContaining({ id: "cube", kind: "mesh", children: [], scene3d: { position: [1, 0, 0], geometry: box, material: { color: "red" } } }) },
    ]);
    expect(diffTreeMutations(moved, view(1, "blue"))).toEqual([
      { type: "patch", node: expect.objectContaining({ id: "cube", scene3d: expect.objectContaining({ material: { color: "blue" } }) }) },
    ]);
  });

  test("instances changed in place and rendered again patch the new transforms", () => {
    const data = [0, 0, 0, 0, 0, 0, 1];
    const view = () => compileTree(<Window title="3d"><Scene id="stage"><Instances id="dots" geometry={box} instances={data} /></Scene></Window>);
    const before = view();
    data[0] = 5;
    expect(diffTreeMutations(before, view())).toEqual([
      { type: "patch", node: expect.objectContaining({ id: "dots", scene3d: { geometry: box, instances: [5, 0, 0, 0, 0, 0, 1] } }) },
    ]);
  });

  test("picking, hover and model load events reach the entity's handlers", () => {
    const seen: unknown[] = [];
    const tree = compileTree(
      <Window title="3d">
        <Scene id="stage" onClick={() => seen.push(["box"])}>
          <Mesh id="cube" geometry={box} onClick={event => seen.push(["click", event])}
            onPointerEnter={event => seen.push(["enter", event])} onPointerLeave={event => seen.push(["leave", event])} />
          <Mesh geometry={box} onClick={event => seen.push(["anonymous", event])} />
          <Instances id="dots" geometry={box} instances={[0, 0, 0, 0, 0, 0, 1, 1, 0, 0, 0, 0, 0, 1]} onClick={event => seen.push(["click", event])} />
          <Model id="robot" src="/models/robot.glb" onLoad={event => seen.push(["load", event])} onError={event => seen.push(["error", event])} />
        </Scene>
      </Window>,
    );
    const dispatch = createElementDispatcher((_event, _target, handler, ...args) => { handler(...args); return true; }, id => tree.handlers.get(id), () => {});
    const send = (event: ElementEvent) => dispatch(event, tree.handlers.get(event.id));
    const anonymous = tree.nodes.get("stage")!.children[1]!.id;
    send({ type: "click", id: "stage" });
    send({ type: "hover", id: "cube", entered: true });
    send({ type: "click", id: "cube" });
    send({ type: "hover", id: "cube", entered: false });
    send({ type: "click", id: anonymous });
    send({ type: "click", id: "dots", index: 1 });
    send({ type: "scene", id: "robot", event: "loaded", clips: ["Idle", "Walk"], vertices: 1728, triangles: 576 });
    send({ type: "scene", id: "robot", event: "error", message: "not a glTF file" });
    expect(seen).toEqual([
      ["box"],
      ["enter", { id: "cube" }],
      ["click", { id: "cube" }],
      ["leave", { id: "cube" }],
      ["anonymous", { id: anonymous }],
      ["click", { id: "dots", index: 1 }],
      ["load", { clips: ["Idle", "Walk"], vertices: 1728, triangles: 576 }],
      ["error", { message: "not a glTF file" }],
    ]);
  });

  test("a mesh's or instances' texture that cannot load reaches that entity's onError", () => {
    const seen: unknown[] = [];
    const tree = compileTree(
      <Window title="3d">
        <Scene id="stage" onError={event => seen.push(["stage", event])}>
          <Mesh id="floor" geometry={box} material={{ texture: "/textures/missing.png" }} onError={event => seen.push(["floor", event])} />
          <instances id="dots" geometry={box} material={{ texture: "/textures/garbled.png" }} instances={[0, 0, 0, 0, 0, 0, 1]} onError={event => seen.push(["dots", event])} />
        </Scene>
      </Window>,
    );
    const dispatch = createElementDispatcher((_event, _target, handler, ...args) => { handler(...args); return true; }, id => tree.handlers.get(id), () => {});
    const send = (event: ElementEvent) => dispatch(event, tree.handlers.get(event.id));
    send({ type: "scene", id: "floor", event: "error", message: "texture: path not found" });
    send({ type: "scene", id: "dots", event: "error", message: "texture: not a PNG" });
    expect(seen).toEqual([
      ["floor", { message: "texture: path not found" }],
      ["dots", { message: "texture: not a PNG" }],
    ]);
  });

  test("the scene's own error (no 3D support, the renderer failed) reaches its onError", () => {
    const seen: unknown[] = [];
    const tree = compileTree(
      <Window title="3d">
        <Scene id="stage" onError={event => seen.push(event)}><Camera /></Scene>
      </Window>,
    );
    const dispatch = createElementDispatcher((_event, _target, handler, ...args) => { handler(...args); return true; }, id => tree.handlers.get(id), () => {});
    dispatch({ type: "scene", id: "stage", event: "error", message: "no 3D support" }, tree.handlers.get("stage"));
    expect(seen).toEqual([{ message: "no 3D support" }]);
  });

  test("buffers, textures, compute passes and shader materials compile with their scene3d fields", () => {
    const shader = {
      code: "fn fragment(in: VertexOutput) -> vec4<f32> { return textureSample(density, linear_sampler, in.uv); }",
      bindings: { density: { texture: "density" }, linear_sampler: { sampler: "linear", address: "repeat" } },
      uniforms: { tint: [1, 0.5, 0, 1] },
    } as const;
    const tree = compileTree(
      <Window title="3d">
        <Scene id="stage">
          <buffer id="cells" name="cells" size={64} data={new Uint32Array([1, 2, 3])} />
          <GpuBuffer id="points" name="points" size={16} data={new Float32Array([0.5, 1.5])} />
          <GpuTexture id="volume" name="density" size={[32, 32, 32]} format="rgba16float" />
          <Compute id="step" code="@compute @workgroup_size(8) fn main() {}" workgroups={[4, 4, 4]}
            bindings={{ cells: { buffer: "cells", access: "read_write", type: "array<u32>" }, volume: { texture: "density", access: "write" } }} uniforms={{ dt: 0.016 }} />
          <mesh id="box" geometry={box} material={{ blend: "additive", side: "back", shader }} />
          <Model id="fox" src="/models/fox.glb" vertices="points" material={{ shader: { ...shader, vertex: "displace" } }} />
        </Scene>
      </Window>,
    );
    const node = (id: string) => tree.nodes.get(id)!;
    expect(node("stage").children.map(child => child.kind)).toEqual(["buffer", "buffer", "texture", "compute", "mesh", "model"]);
    // Typed data goes over the wire as JSON numbers; integer arrays say so.
    expect(JSON.parse(JSON.stringify(node("cells").scene3d))).toEqual({ name: "cells", size: 64, data: [1, 2, 3], dataType: "u32" });
    expect(JSON.parse(JSON.stringify(node("points").scene3d))).toEqual({ name: "points", size: 16, data: [0.5, 1.5] });
    expect(node("volume").scene3d).toEqual({ name: "density", size: [32, 32, 32], format: "rgba16float" });
    expect(node("step").scene3d).toEqual({ code: "@compute @workgroup_size(8) fn main() {}", workgroups: [4, 4, 4],
      bindings: { cells: { buffer: "cells", access: "read_write", type: "array<u32>" }, volume: { texture: "density", access: "write" } }, uniforms: { dt: 0.016 } });
    expect(node("box").scene3d).toEqual({ geometry: box, material: { blend: "additive", side: "back", shader } });
    expect(node("fox")).toMatchObject({ kind: "model", src: "/models/fox.glb", scene3d: { vertices: "points", material: { shader: { ...shader, vertex: "displace" } } } });
  });

  test("a buffer's, texture's or compute pass's failure reaches its onError", () => {
    const seen: unknown[] = [];
    const tree = compileTree(
      <Window title="3d">
        <Scene id="stage">
          <texture id="volume" name="density" size={[8, 8]} onError={event => seen.push(["volume", event])} />
          <compute id="step" code="fn main() {}" onError={event => seen.push(["step", event])} />
        </Scene>
      </Window>,
    );
    const dispatch = createElementDispatcher((_event, _target, handler, ...args) => { handler(...args); return true; }, id => tree.handlers.get(id), () => {});
    const send = (event: ElementEvent) => dispatch(event, tree.handlers.get(event.id));
    send({ type: "scene", id: "volume", event: "error", message: "texture \"density\": this GPU cannot store rgba16float texels" });
    send({ type: "scene", id: "step", event: "error", message: "compute: no entry point main" });
    expect(seen).toEqual([
      ["volume", { message: "texture \"density\": this GPU cannot store rgba16float texels" }],
      ["step", { message: "compute: no entry point main" }],
    ]);
  });

  test("entities outside a scene, other nodes inside one and partial instances are errors", () => {
    expect(() => compileTree(<Window title="3d"><mesh geometry={box} /></Window>)).toThrow("<mesh> must be inside a <scene>.");
    expect(() => compileTree(<Window title="3d"><compute code="fn main() {}" /></Window>)).toThrow("<compute> must be inside a <scene>.");
    expect(() => compileTree(<Window title="3d"><scene><group><View /></group></scene></Window>)).toThrow("<view> cannot be inside a <group>");
    expect(() => compileTree(<Window title="3d"><scene><instances geometry={box} instances={[0, 0, 0]} /></scene></Window>)).toThrow("7 numbers per copy");
  });

  test("a buffer or texture without a name, a texture without a size and code-less WGSL are errors", () => {
    const inScene = (child: VNode) => () => compileTree(<Window title="3d"><scene>{child}</scene></Window>);
    expect(inScene(<buffer name="" size={4} />)).toThrow("<buffer> needs a name");
    expect(inScene(<texture name="volume" size={[8]} />)).toThrow("<texture> needs a size");
    expect(inScene(<compute code="" />)).toThrow("<compute> needs code");
    expect(inScene(<mesh geometry={box} material={{ shader: {} as never }} />)).toThrow("material.shader needs code");
  });
});
