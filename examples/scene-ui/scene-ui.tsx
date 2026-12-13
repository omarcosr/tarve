// 3D inside ordinary UI: a product configurator. The <scene> is one rounded, clipped box in the
// layout; sidebar controls restyle its mesh, and the view and size buttons drawn over the scene
// turn and resize it with a native `transition`.
import { Badge, Column, Pressable, Row, Select, Slider, Switch, Text, ToggleGroup, View, Window, createApp, type Scene3dGeometry, type Vec3 } from "@tarve/core";

const colors = [
  { name: "Coral", value: "#ff6b5b" },
  { name: "Ocean", value: "#2f80ed" },
  { name: "Mint", value: "#2ecc9a" },
  { name: "Gold", value: "#d4a017" },
  { name: "Graphite", value: "#3a3f4b" },
] as const;
const shapes: Record<string, { label: string; geometry: Scene3dGeometry }> = {
  torus: { label: "Ring", geometry: { type: "torus", radius: 0.7, tube: 0.25 } },
  sphere: { label: "Orb", geometry: { type: "sphere", radius: 0.8, segments: 48 } },
  box: { label: "Cube", geometry: { type: "box", size: [1.2, 1.2, 1.2] } },
  cylinder: { label: "Puck", geometry: { type: "cylinder", radius: 0.8, height: 0.5 } },
  capsule: { label: "Pill", geometry: { type: "capsule", radius: 0.45, length: 0.9 } },
};
const views: Record<string, Vec3> = { front: [0, 0, 0], side: [0, Math.PI / 2, 0], top: [Math.PI / 2, 0, 0] };
const sizes: Record<string, { scale: number; price: number }> = { S: { scale: 0.75, price: 39 }, M: { scale: 1, price: 49 }, L: { scale: 1.3, price: 64 } };

const state = {
  color: colors[0].value as string,
  metallic: 0.2,
  roughness: 0.35,
  shape: "torus",
  view: "front",
  size: "M",
  turntable: true,
};

function Preview() {
  return (
    <scene id="preview" style={{ flex: 1, radius: 20, overflow: "hidden" }} background="#eef0f5" ambient={{ intensity: 500 }}>
      <camera position={[0, 1.8, 4.2]} lookAt={[0, 0.9, 0]} fov={40} orbit={{ target: [0, 0.9, 0], minDistance: 2.5, maxDistance: 8 }} />
      <light type="directional" intensity={5000} rotation={[-0.8, 0.5, 0]} shadows />
      <light type="point" color="#ffd9b0" intensity={40000} position={[-2, 2.5, 2]} range={10} />
      <mesh id="pedestal" geometry={{ type: "cylinder", radius: 1.4, height: 0.2 }} position={[0, 0.1, 0]} material={{ color: "#ffffff", roughness: 0.8 }} />
      <group position={[0, 1.1, 0]} spin={state.turntable ? [0, 0.5, 0] : undefined}>
        <mesh id="product" geometry={shapes[state.shape]!.geometry}
          material={{ color: state.color, metallic: state.metallic, roughness: state.roughness }}
          rotation={views[state.view]} scale={sizes[state.size]!.scale} transition={{ duration: 450, easing: "ease-in-out" }} />
      </group>
    </scene>
  );
}

/** UI drawn over the scene box: siblings after it in a positioned view paint on top. */
function Overlay() {
  const pick = (value: string | string[]) => typeof value === "string" && value !== "" ? value : undefined;
  return (
    <>
      <Column gap={4} style={{ position: "absolute", left: 20, top: 20, padding: 14, radius: 12, background: "#ffffffd9" }}>
        <Text size={18} weight={600}>{shapes[state.shape]!.label} lamp</Text>
        <Row gap={8}>
          <Text id="price" size={15} color="#4b5563">${sizes[state.size]!.price}</Text>
          <Badge variant="secondary">{colors.find(color => color.value === state.color)?.name ?? "Custom"}</Badge>
        </Row>
      </Column>
      <Row gap={10} justify="center" style={{ position: "absolute", left: 0, right: 0, bottom: 20 }}>
        <ToggleGroup id="view" type="single" value={state.view} style={{ background: "#ffffffd9", radius: 10 }}
          items={[{ value: "front", label: "Front" }, { value: "side", label: "Side" }, { value: "top", label: "Top" }]}
          onValueChange={value => { state.view = pick(value) ?? state.view; }} />
        <ToggleGroup id="size" type="single" value={state.size} style={{ background: "#ffffffd9", radius: 10 }}
          items={Object.keys(sizes).map(size => ({ value: size, label: size }))}
          onValueChange={value => { state.size = pick(value) ?? state.size; }} />
      </Row>
    </>
  );
}

function Sidebar() {
  return (
    <Column gap={20} padding={20} style={{ width: 280, shrink: 0, background: "#ffffff", borderWidth: 1, borderColor: "#e5e7eb", radius: 20 }}>
      <Text size={20} weight={700}>Configure</Text>
      <Column gap={8}>
        <Text size={13} weight={600} color="#4b5563">Shape</Text>
        <Select id="shape" value={state.shape} style={{ width: "100%" }}
          options={Object.entries(shapes).map(([value, shape]) => ({ value, label: shape.label }))}
          onValueChange={value => { state.shape = value; }} />
      </Column>
      <Column gap={8}>
        <Text size={13} weight={600} color="#4b5563">Colour</Text>
        <Row gap={10}>
          {colors.map(color => (
            <Pressable key={color.value} id={`color-${color.name.toLowerCase()}`} control={{ role: "radio", label: color.name, checked: state.color === color.value }}
              onClick={() => { state.color = color.value; }}
              style={{ width: 30, height: 30, radius: 15, background: color.value, borderWidth: state.color === color.value ? 3 : 0, borderColor: "#111827" }} />
          ))}
        </Row>
      </Column>
      <Column gap={8}>
        <Text size={13} weight={600} color="#4b5563">Metallic {state.metallic.toFixed(2)}</Text>
        <Slider id="metallic" label="Metallic" value={state.metallic} min={0} max={1} step={0.05} style={{ width: "100%" }}
          onValueChange={value => { state.metallic = value; }} />
      </Column>
      <Column gap={8}>
        <Text size={13} weight={600} color="#4b5563">Roughness {state.roughness.toFixed(2)}</Text>
        <Slider id="roughness" label="Roughness" value={state.roughness} min={0} max={1} step={0.05} style={{ width: "100%" }}
          onValueChange={value => { state.roughness = value; }} />
      </Column>
      <Switch id="turntable" label="Turntable" checked={state.turntable} onCheckedChange={checked => { state.turntable = checked; }} />
    </Column>
  );
}

function SceneUi() {
  return (
    <Window title="Configurator — 3D in a layout" width={1040} height={700} minWidth={760} minHeight={520} style={{ background: "#f3f4f6" }}>
      <Row flex={1} gap={20} padding={20} align="stretch" style={{ minHeight: 0 }}>
        <Sidebar />
        <View flex={1} style={{ minWidth: 0, radius: 20, boxShadow: [{ y: 8, blur: 24, color: "#0000001f" }] }}>
          <Preview />
          <Overlay />
        </View>
      </Row>
    </Window>
  );
}

createApp(SceneUi);
