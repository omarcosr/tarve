import { afterEach, describe, expect, test } from "bun:test";
import { Button, Column, Text, View, Window, colorScheme, darkTheme, lightTheme, onSystemAppearanceChange, systemAppearance, theme, tw, type RgbaImage, type SystemAppearance } from "@tarve/core";
import { HeadlessBridge } from "@tarve/headless";
import { cleanup, render, type RenderResult } from "./index";

afterEach(cleanup);

function pixel(image: RgbaImage, x: number, y: number): string {
  const at = (Math.round(y) * image.width + Math.round(x)) * 4;
  return "#" + [0, 1, 2].map((k) => image.rgba[at + k]!.toString(16).padStart(2, "0")).join("");
}

/** The colour at the centre of node `id`. */
async function colourOf(view: RenderResult, id: string): Promise<string> {
  const box = (await view.box(id))!;
  return pixel(view.pixels(), box.x + box.width / 2, box.y + box.height / 2);
}

function count(image: RgbaImage, colour: string): number {
  let n = 0;
  for (let y = 0; y < image.height; y++) for (let x = 0; x < image.width; x++) if (pixel(image, x, y) === colour) n++;
  return n;
}

const palette = {
  canvas: "#000000", canvasText: "#ffffff", highlight: "#1aebff", highlightText: "#000000",
  buttonFace: "#000000", buttonText: "#ffffff", grayText: "#3ff23f", linkText: "#ffff00",
};

describe("system theme integration", () => {
  test("inactive styles follow the window's focus, repainting without a layout", async () => {
    const changes: boolean[] = [];
    const view = await render(() => (
      <Column gap={8} padding={8}>
        <View id="object" style={{ width: 40, height: 20, background: "#00ff00", inactive: { background: "#808080" } }} />
        <View id="tailwind" style={{ width: 40, height: 20, ...tw("bg-white inactive:bg-black") }} />
      </Column>
    ));
    view.app.onFocusChange((focused) => changes.push(focused));
    expect(await colourOf(view, "object")).toBe("#00ff00");
    expect(await colourOf(view, "tailwind")).toBe("#ffffff");
    const { layouts } = await view.app.inspect();

    await view.fireEvent.windowFocus(false);
    expect(await colourOf(view, "object")).toBe("#808080");
    expect(await colourOf(view, "tailwind")).toBe("#000000");
    expect((await view.app.inspect()).layouts).toBe(layouts);
    expect(changes).toEqual([false]);

    await view.fireEvent.windowFocus(true);
    expect(await colourOf(view, "object")).toBe("#00ff00");
    expect(changes).toEqual([false, true]);
  });

  test("the default text selection turns the inactive selection colour while the window is not active; an authored one stays", async () => {
    const view = await render(() => (
      <Column padding={8} gap={8}>
        <Text id="plain" style={{ userSelect: "text", fontSize: 16 }}>Selectable words here</Text>
        <Text id="authored" style={{ userSelect: "text", selectionColor: "#3366ff", fontSize: 16 }}>Selectable words here</Text>
      </Column>
    ));
    const select = async (id: string) => {
      const box = (await view.box(id))!;
      view.app.debug({ type: "input", action: "move", x: box.x + 1, y: box.y + box.height / 2 });
      view.app.debug({ type: "input", action: "down" });
      view.app.debug({ type: "input", action: "move", x: box.x + box.width - 1, y: box.y + box.height / 2 });
      view.app.debug({ type: "input", action: "up" });
      await view.settle();
    };
    await select("plain");
    expect(count(view.pixels(), "#dbeafe")).toBeGreaterThan(50);
    await view.fireEvent.windowFocus(false);
    const inactive = view.pixels();
    expect(count(inactive, "#dbeafe")).toBe(0);
    // #dbeafe's grey of the same relative luminance (0.8106).
    expect(count(inactive, "#e8e8e8")).toBeGreaterThan(50);

    await view.fireEvent.windowFocus(true);
    await select("authored");
    expect(count(view.pixels(), "#3366ff")).toBeGreaterThan(50);
    await view.fireEvent.windowFocus(false);
    // As in Chrome: an authored selection colour stays unless an inactive one is given.
    expect(count(view.pixels(), "#3366ff")).toBeGreaterThan(50);
  });

  test('the "system" theme, dark styles and colorScheme() follow the system\'s light or dark setting', async () => {
    const seen: SystemAppearance[] = [];
    const view = await render(() => (
      <Window width={200} height={120} theme="system">
        <View id="box" style={{ width: 60, height: 30, background: "#ffffff", dark: { background: "#000000" } }} />
      </Window>
    ), { systemAppearance: { colorScheme: "light" } });
    const off = onSystemAppearanceChange((appearance) => seen.push(appearance));
    try {
      expect(pixel(view.pixels(), 190, 110)).toBe(lightTheme.colors.background);
      expect(await colourOf(view, "box")).toBe("#ffffff");

      await view.fireEvent.systemAppearance({ colorScheme: "dark" });
      expect(pixel(view.pixels(), 190, 110)).toBe(darkTheme.colors.background);
      expect(await colourOf(view, "box")).toBe("#000000");
      expect(colorScheme()).toBe("dark");
      expect(seen.map((appearance) => appearance.colorScheme)).toEqual(["dark"]);
    } finally {
      off();
    }
  });

  test("the accent token follows the system's accent colour live, with a fallback where it has none", async () => {
    const view = await render(() => (
      <Column padding={8} gap={8}>
        <View id="token" style={{ width: 40, height: 20, background: theme.colors.accent }} />
        <View id="tailwind" style={{ width: 40, height: 20, ...tw("bg-accent") }} />
      </Column>
    ), { systemAppearance: { accentColor: "#ff0000" } });
    expect(await colourOf(view, "token")).toBe("#ff0000");
    expect(await colourOf(view, "tailwind")).toBe("#ff0000");

    await view.fireEvent.systemAppearance({ accentColor: "#00aa00" });
    expect(await colourOf(view, "token")).toBe("#00aa00");
    expect(systemAppearance().accentColor).toBe("#00aa00");

    await view.fireEvent.systemAppearance({ accentColor: null });
    expect(await colourOf(view, "tailwind")).toBe("#0078d4");
  });

  test("high contrast: the flag, contrast-more and forced-colors styles, and a theme that follows the palette", async () => {
    const seen: boolean[] = [];
    const view = await render(() => (
      <Column padding={8} gap={8}>
        <View id="box" style={{ width: 40, height: 20, background: "#cccccc", ...tw("contrast-more:bg-black forced-colors:bg-[#ffff00]") }} />
        <Button id="save">Save</Button>
      </Column>
    ), { width: 200, height: 120 });
    const off = onSystemAppearanceChange((appearance) => seen.push(appearance.highContrast));
    try {
      expect(await colourOf(view, "box")).toBe("#cccccc");
      await view.fireEvent.systemAppearance({ highContrast: true });
      expect(await colourOf(view, "box")).toBe("#000000");
      expect(systemAppearance().highContrast).toBe(true);

      await view.fireEvent.systemAppearance({ forcedColors: palette });
      expect(await colourOf(view, "box")).toBe("#ffff00");
      // The window takes the palette's canvas; the button its button face and text.
      expect(pixel(view.pixels(), 190, 110)).toBe(palette.canvas);
      expect(seen).toEqual([true, true]);
    } finally {
      off();
    }
  });

  test("the headless bridge answers the simulated contrast settings before its window opens, as tarve_contrast does", () => {
    const bridge = new HeadlessBridge({ systemAppearance: { highContrast: true, forcedColors: palette } });
    expect(bridge.contrast()).toEqual({ highContrast: true, forcedColors: palette });
    bridge.setSystemAppearance({ forcedColors: null });
    expect(bridge.contrast()).toEqual({ highContrast: true });
    bridge.setSystemAppearance({ highContrast: false });
    expect(bridge.contrast()).toBeUndefined();
  });
});
