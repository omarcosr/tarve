import { afterEach, describe, expect, test } from "bun:test";
import { createApp } from "./app";
import type { NativeBridge } from "./bridge";
import { Button, Input, View, Window } from "./components";
import type { NativeNode, SceneDocument } from "./protocol";
import { compileTree } from "./reconciler";
import { tw } from "./tailwind";
import { ACCENT_FALLBACK, Theme, colorScheme, createTheme, darkTheme, lightTheme, theme, type ThemeDefinition } from "./theme";
import { setEnvironment, setSystemAppearance, setSystemAppearanceSource, systemAppearance, type SystemAppearanceAnswer } from "./viewport";

const desktop = { fontScale: 1, reducedMotion: false, pointer: "fine" as const };
const palette = {
  canvas: "#000000", canvasText: "#ffffff", highlight: "#1aebff", highlightText: "#000000",
  buttonFace: "#000000", buttonText: "#ffffff", grayText: "#3ff23f", linkText: "#ffff00",
};
afterEach(() => {
  setSystemAppearanceSource(undefined);
  setEnvironment(desktop);
});

/** A system that answers `answer` and counts the times it was asked. */
function system(answer: SystemAppearanceAnswer) {
  const asked = { count: 0 };
  setSystemAppearanceSource(() => {
    asked.count++;
    return answer;
  });
  return asked;
}

const styleOf = (view: Parameters<typeof compileTree>[0], id: string) => compileTree(view).nodes.get(id)!.style as Record<string, unknown>;

describe("system appearance", () => {
  test("an app that reads none of the system's look never asks for it", () => {
    const asked = system({ colorScheme: "dark", accentColor: "#ff0000" });
    styleOf(<Window theme={darkTheme}><View id="box" style={{ background: theme.colors.primary, dark: { opacity: 0.5 } }} /></Window>, "box");
    expect(asked.count).toBe(0);
  });

  test('the "system" theme follows the system\'s light or dark setting, and dark styles with it', () => {
    system({ colorScheme: "dark" });
    const view = <Window theme="system"><View id="box" style={{ background: theme.colors.background, dark: { borderColor: "#ff0000" } }} /></Window>;
    expect(styleOf(view, "box")).toMatchObject({ background: darkTheme.colors.background, borderColor: "#ff0000" });
    expect(colorScheme()).toBe("dark");
    expect(setSystemAppearance({ colorScheme: "light" })).toBe(true);
    const light = styleOf(view, "box");
    expect(light.background).toBe(lightTheme.colors.background);
    expect(light.borderColor).toBeUndefined();
    expect(colorScheme()).toBe("light");
  });

  test("a light and dark pair follows the system the same way", () => {
    system({ colorScheme: "dark" });
    const light = createTheme({ colors: { background: "#fffff0" } });
    const dark = createTheme({ colors: { background: "#101010" } }, darkTheme);
    expect(styleOf(<Window theme={{ light, dark }}><View id="box" style={{ background: theme.colors.background }} /></Window>, "box").background).toBe("#101010");
  });

  test("the accent token is the system's accent colour, the fallback where it has none", () => {
    system({ colorScheme: "light", accentColor: "#FF0000" });
    const view = (
      <Window>
        <View id="token" style={{ background: theme.colors.accent, foreground: theme.colors.accentForeground }} />
        <View id="tailwind" style={tw("bg-accent/50 text-accent-foreground")} />
        <View id="css" style={{ borderColor: "AccentColor" }} />
      </Window>
    );
    const tree = compileTree(view);
    expect(tree.nodes.get("token")!.style).toMatchObject({ background: "#ff0000", foreground: "#ffffff" });
    expect(tree.nodes.get("tailwind")!.style).toMatchObject({ background: "#ff000080", foreground: "#ffffff" });
    expect(tree.nodes.get("css")!.style.borderColor).toBe("#ff0000");

    setSystemAppearance({ colorScheme: "light", accentColor: "#ffd700" });
    // The accent changed after a style resolved to it: the theme resolves anew.
    expect(compileTree(view).nodes.get("token")!.style).toMatchObject({ background: "#ffd700", foreground: "#000000" });

    setSystemAppearance({ colorScheme: "light" });
    expect(compileTree(view).nodes.get("token")!.style.background).toBe(ACCENT_FALLBACK);
  });

  test("a theme's own accent wins over the system's", () => {
    system({ colorScheme: "light", accentColor: "#ff0000" });
    const brand = createTheme({ colors: { accent: "#00aa00" } });
    expect(styleOf(<Window theme={brand}><View id="box" style={{ background: theme.colors.accent }} /></Window>, "box").background).toBe("#00aa00");
  });

  test("contrastMore and forcedColors styles apply under the system's contrast settings, over the others", () => {
    const style = { borderColor: "#cccccc", dark: { borderColor: "#333333" }, contrastMore: { borderColor: "#000000" }, forcedColors: { borderColor: "CanvasText" } };
    const view = <Window><View id="box" style={style} /></Window>;
    expect(styleOf(view, "box").borderColor).toBe("#cccccc");
    setEnvironment({ ...desktop, highContrast: true });
    expect(styleOf(view, "box").borderColor).toBe("#000000");
    setEnvironment({ ...desktop, highContrast: true, forcedColors: palette });
    expect(styleOf(view, "box").borderColor).toBe("#ffffff");
    expect(systemAppearance()).toMatchObject({ highContrast: true, forcedColors: palette });
  });

  test("Tailwind's inactive, contrast-more, forced-colors and not-forced-colors variants", () => {
    expect(tw("bg-white inactive:bg-black contrast-more:border-black forced-colors:border-white not-forced-colors:border-[#ff0000]")).toMatchObject({
      background: "#ffffff",
      inactive: { background: "#000000" },
      contrastMore: { borderColor: "#000000" },
      forcedColors: { borderColor: "#ffffff" },
      notForcedColors: { borderColor: "#ff0000" },
    });
  });

  test("not-forced-colors styles apply whenever no palette is forced", () => {
    const view = <Window><View id="box" style={{ borderColor: "#cccccc", ...tw("not-forced-colors:border-black") }} /></Window>;
    expect(styleOf(view, "box").borderColor).toBe("#000000");
    setEnvironment({ ...desktop, highContrast: true });
    expect(styleOf(view, "box").borderColor).toBe("#000000");
    setEnvironment({ ...desktop, highContrast: true, forcedColors: palette });
    expect(styleOf(view, "box").borderColor).toBe("#cccccc");
  });

  test("a system colour's name is a colour under a colour key only, and asks nothing elsewhere", () => {
    const asked = system({ colorScheme: "light", accentColor: "#ff0000" });
    const plain = styleOf(<Window><View id="box" style={{ fontFamily: "Canvas", gridColumn: "highlight" }} /></Window>, "box");
    expect(plain).toMatchObject({ fontFamily: "Canvas", gridColumn: "highlight" });
    expect(asked.count).toBe(0);
    expect(styleOf(<Window><View id="box" style={{ borderColor: "AccentColor" }} /></Window>, "box").borderColor).toBe("#ff0000");
  });

  /** Starts an app on a bridge whose system has `contrast`: the document the window opens with, how often the view rendered, and whether the system's look was asked. */
  async function start(contrast: ReturnType<NonNullable<NativeBridge["contrast"]>>) {
    let first: SceneDocument | undefined;
    const counts = { renders: 0, asked: 0 };
    const bridge: NativeBridge = {
      contrast: () => contrast,
      systemAppearance: () => { counts.asked++; return { colorScheme: "light", ...contrast }; },
      start(document, onEvent) { first = document; onEvent({ type: "ready" }); },
      send() {},
      join() {},
    };
    const app = createApp(() => { counts.renders++; return <Window><View id="box" style={{ background: theme.colors.background }} /></Window>; }, { bridge });
    await app.ready;
    app.close();
    const find = (node: NativeNode): NativeNode | undefined => node.id === "box" ? node : node.children.map(find).find(Boolean);
    return { box: find(first!.root)!, ...counts };
  }

  test("the first view compiles against the system's forced palette: it shows from the first frame on", async () => {
    const started = await start({ highContrast: true, forcedColors: palette });
    expect(started.box.style.background).toBe(palette.canvas);
  });

  test("with no contrast setting on, the first view compiles once and the system's look is not asked", async () => {
    const started = await start(undefined);
    expect(started.box.style.background).toBe(lightTheme.colors.background);
    expect(started.renders).toBe(1);
    expect(started.asked).toBe(0);
  });

  test("contrast styles ask the system for its look (what has Linux follow its contrast setting)", async () => {
    const view = <Window><View id="box" style={{ borderColor: "#cccccc", ...tw("contrast-more:border-black") }} /></Window>;
    const asked = system({ colorScheme: "light", highContrast: true });
    expect(styleOf(view, "box").borderColor).toBe("#000000");
    expect(asked.count).toBe(1);
  });

  test("a built-in field's theme selection turns the theme's inactive selection colour; a caller's own stays", () => {
    const tree = compileTree(<Window theme={darkTheme}><Input id="plain" value="" /><Input id="own" value="" style={{ selectionColor: "#ff0000" }} /></Window>);
    expect(tree.nodes.get("plain")!.style).toMatchObject({ selectionColor: "#1e3a5f", inactive: { selectionColor: "#393939" } });
    expect(tree.nodes.get("own")!.style.selectionColor).toBe("#ff0000");
    expect(tree.nodes.get("own")!.style.inactive).toBeUndefined();
  });

  test("a theme without an inactive selection colour takes its selection's grey; Theme.create's new selection its own", () => {
    const field = (selected: ThemeDefinition) => (compileTree(<Window theme={selected}><Input id="field" value="" /></Window>).nodes.get("field")!.style.inactive as { selectionColor: string }).selectionColor;
    const { selectionInactive: _, ...older } = lightTheme.colors;
    // #dbeafe's relative luminance is #e8e8e8's, the built-in light theme's.
    expect(field({ ...lightTheme, colors: older })).toBe("#e8e8e8");
    // Red's relative luminance, 0.2126, is #7f7f7f's.
    expect(field(Theme.create(lightTheme, { colors: { selection: "#ff0000" } }))).toBe("#7f7f7f");
    expect(field(Theme.create(lightTheme, { colors: { selection: "#ff0000", selectionInactive: "#123456" } }))).toBe("#123456");
    // A token's colour, however the theme writes it. #3b82f6's relative luminance, 0.2355, is
    // #858585's (rgb() keeps its alpha); blue's, 0.0722, #4c4c4c's.
    const through = (primary: string) => field(Theme.create(lightTheme, { colors: { primary, selection: theme.colors.primary } }));
    expect(through("#3B82F6")).toBe("#858585");
    expect(through("rgb(59 130 246)")).toBe("#858585ff");
    expect(through("blue")).toBe("#4c4c4c");
  });

  test("an element's inactive style takes CSS names, as its other states do", () => {
    const style = styleOf(<Window><div id="box" style={{ inactive: { backgroundColor: "#eeeeee", color: "#555555" } }} /></Window>, "box");
    expect(style.inactive).toEqual({ background: "#eeeeee", foreground: "#555555" });
  });

  test("an element's groupActive style resolves as its other states do", () => {
    const style = styleOf(<Window><div id="box" style={{
      background: "var(--primary)",
      groupActive: { backgroundColor: "#eeeeee", color: "#555555", borderColor: "var(--primary)" },
    }} /></Window>, "box");
    expect(style.background).not.toBe("var(--primary)");
    expect(style.groupActive).toEqual({ background: "#eeeeee", foreground: "#555555", borderColor: style.background });
  });

  test("built-in controls keep visible focus rings and borders under the system's contrast settings", () => {
    const view = <Window><Button id="save">Save</Button><Input id="name" value="" /></Window>;
    const ring = (tree: ReturnType<typeof compileTree>) => (tree.nodes.get("save")!.style.focusVisible as { outlineColor: string }).outlineColor;
    const border = (tree: ReturnType<typeof compileTree>) => [...tree.nodes.values()].find(node => node.kind === "input")!.style.borderColor;
    const plain = compileTree(view);
    expect(ring(plain)).toBe(lightTheme.colors.ring);

    setEnvironment({ ...desktop, highContrast: true });
    const more = compileTree(view);
    expect(ring(more)).toBe(lightTheme.colors.foreground);
    expect(border(more)).toBe(lightTheme.colors.mutedForeground);

    setEnvironment({ ...desktop, highContrast: true, forcedColors: palette });
    const forced = compileTree(view);
    expect(ring(forced)).toBe(palette.highlight);
    expect(border(forced)).toBe(palette.canvasText);
  });

  test("the window carries a control's focus ring, for the scroll area navigateFocus rests on, in light, dark, more contrast and forced colours", () => {
    const rings = (selected: ThemeDefinition) => {
      const tree = compileTree(<Window theme={selected}><Button id="save">Save</Button></Window>);
      return { stop: tree.document.root.style.focusVisible, control: tree.nodes.get("save")!.style.focusVisible };
    };
    const custom = createTheme({ focusOutline: { outlineWidth: 3, outlineStyle: "dashed" } });
    for (const [selected, color] of [[lightTheme, lightTheme.colors.ring], [darkTheme, darkTheme.colors.ring], [custom, lightTheme.colors.ring]] as const) {
      const { stop, control } = rings(selected);
      expect(stop).toEqual(control);
      expect(stop).toMatchObject({ outlineColor: color });
    }
    expect(rings(custom).stop).toMatchObject({ outlineWidth: 3, outlineStyle: "dashed" });

    setEnvironment({ ...desktop, highContrast: true });
    for (const selected of [lightTheme, darkTheme]) {
      const { stop, control } = rings(selected);
      expect(stop).toEqual(control);
      expect(stop).toMatchObject({ outlineColor: selected.colors.foreground });
    }

    setEnvironment({ ...desktop, highContrast: true, forcedColors: palette });
    const { stop, control } = rings(lightTheme);
    expect(stop).toEqual(control);
    expect(stop).toMatchObject({ outlineColor: palette.highlight });
  });

  test("a window's own focus ring is kept, as a control's is, the theme filling only what it leaves out", () => {
    const red = { outlineColor: "#ff0000", outlineWidth: 4 };
    const tree = compileTree(<Window theme={lightTheme} style={{ focusVisible: red }}><Button id="save" style={{ focusVisible: red }}>Save</Button></Window>);
    const stop = tree.document.root.style.focusVisible;
    expect(stop).toEqual(tree.nodes.get("save")!.style.focusVisible);
    expect(stop).toEqual({ ...lightTheme.focusOutline, ...red });
  });
});
