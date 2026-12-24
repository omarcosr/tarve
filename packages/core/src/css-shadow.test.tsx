import { describe, expect, test } from "bun:test";
import { Column, Text, Window } from "./components";
import { cssColor, normalizeGradient, parseBoxShadow, parseGradient, parseTextShadow, parseTransform } from "./css-shadow";
import { lightTheme, resolveThemeStyle, themeColorScheme } from "./theme";
import { compileTree } from "./reconciler";
import { darkTheme, theme } from "./theme";
import { tw } from "./tailwind";

describe("CSS shadow syntax", () => {
  test("colours convert to #rrggbbaa", () => {
    expect(cssColor("#abc")).toBe("#aabbcc");
    expect(cssColor("#abcd")).toBe("#aabbccdd");
    expect(cssColor("rgba(0, 0, 0, 0.2)")).toBe("#00000033");
    expect(cssColor("rgb(255 128 0 / 50%)")).toBe("#ff800080");
    expect(cssColor("hsl(0, 100%, 50%)")).toBe("#ff0000ff");
    expect(cssColor("hsl(0.5turn 100% 50%)")).toBe("#00ffffff");
    expect(cssColor("hsl(-120 100% 50%)")).toBe("#0000ffff");
    expect(cssColor("transparent")).toBe("#00000000");
    expect(cssColor("var(--ring)")).toBe("var(--ring)");
    expect(() => cssColor("constructor")).toThrow("Unsupported colour");
  });

  // Expected values: the CSS Color web platform tests.
  test("oklch(), oklab() and color-mix() convert to sRGB", () => {
    expect(cssColor("oklch(51.975% 0.17686 142.495)")).toBe("#008000ff");
    expect(cssColor("oklab(51.975% -0.1403 0.10768 / 50%)")).toBe("#00800080");
    expect(cssColor("OKLCH(1 0 none)")).toBe("#ffffffff");
    expect(cssColor("color-mix(in srgb, red, blue)")).toBe("#800080ff");
    expect(cssColor("color-mix(in hsl, hsl(120deg 10% 20%), hsl(30deg 30% 40%))")).toBe("#545c3dff");
    expect(cssColor("color-mix(in hsl, hsl(120deg 10% 20%) 25%, hsl(30deg 30% 40%))")).toBe("#706a43ff");
    // A transparent side takes opacity and leaves the colour; percentages short of 100% do too.
    expect(cssColor("color-mix(in oklab, red 50%, transparent)")).toBe("#ff000080");
    expect(cssColor("color-mix(in srgb, red 20%, red 20%)")).toBe("#ff000066");
    // Opposite hues mix through the same half of the wheel, whichever comes first.
    expect(cssColor("color-mix(in hsl, cyan 75%, red)")).toBe("#00ff40ff");
    expect(cssColor("color-mix(in hsl, red 75%, cyan)")).toBe("#ffbf00ff");
    expect(cssColor("color-mix(in hsl longer hue, red, red)")).toBe("#00ffffff");
    expect(cssColor("color-mix(in hsl decreasing hue, red, red)")).toBe("#ff0000ff");
    // A grey has no hue of its own to mix.
    expect(cssColor("color-mix(in hsl, hsl(120 100% 50%), white)")).toBe(cssColor("hsl(120 50% 75%)"));
    for (const bad of ["oklch(50%)", "oklch(50% 0.1 20 30)", "color-mix(red, blue)", "color-mix(in srgb, red 0%, blue 0%)", "color-mix(in srgb, red, nonsense)", "light-dark(red)"]) {
      expect(() => cssColor(bad)).toThrow("Unsupported colour");
    }
  });

  test("light-dark() and theme tokens inside color-mix() follow the theme", () => {
    const background = (value: string, selected = lightTheme) => resolveThemeStyle({ background: value }, selected).background;
    expect(background("light-dark(#111, #eee)")).toBe("#111111ff");
    expect(background("light-dark(#111, #eee)", darkTheme)).toBe("#eeeeeeff");
    expect(background("color-mix(in srgb, var(--primary) 50%, transparent)", { ...darkTheme, colors: { ...darkTheme.colors, primary: "#102030" } })).toBe("#10203080");
    expect(resolveThemeStyle({ filter: "drop-shadow(0 1px 2px color-mix(in srgb, red 50%, transparent))" }, lightTheme).filter)
      .toEqual({ dropShadow: { x: 0, y: 1, blur: 2, color: "#ff000080" } });
  });
  test("a theme may write its colours as any CSS colour, and its scheme follows them", () => {
    const night = { ...lightTheme, colors: { ...lightTheme.colors, background: "oklch(20% 0.02 260)", primary: "light-dark(red, oklch(51.975% 0.17686 142.495))" } };
    expect(resolveThemeStyle({ background: "var(--primary)", foreground: "light-dark(#111111, #eeeeee)" }, night)).toEqual({ background: "#008000ff", foreground: "#eeeeeeff" });
    expect(resolveThemeStyle({ background: "var(--primary)/50" }, night).background).toBe("#00800080");
    // A system colour or a token says nothing about the scheme by itself.
    for (const background of ["Canvas", "var(--card)"]) expect(themeColorScheme({ ...lightTheme, colors: { ...lightTheme.colors, background } })).toBe("light");
  });

  test("box-shadow lists, inset in any position, defaults and none", () => {
    expect(parseBoxShadow("inset 0 1px 2px rgba(0,0,0,.2), 0 8px 24px -4px #0003")).toEqual([
      { x: 0, y: 1, blur: 2, spread: 0, color: "#00000033", inset: true },
      { x: 0, y: 8, blur: 24, spread: -4, color: "#00000033" },
    ]);
    expect(parseBoxShadow("2px 2px red inset")).toEqual([{ x: 2, y: 2, blur: 0, spread: 0, color: "#ff0000", inset: true }]);
    expect(parseBoxShadow("3px 4px")).toEqual([{ x: 3, y: 4, blur: 0, spread: 0, color: "#000000" }]);
    expect(parseBoxShadow("0 0.5rem 1.5rem #000")).toEqual([{ x: 0, y: 8, blur: 24, spread: 0, color: "#000000" }]);
    expect(parseBoxShadow("none")).toEqual([]);
  });

  test("invalid box-shadow strings throw", () => {
    expect(() => parseBoxShadow("2px")).toThrow("x and y");
    expect(() => parseBoxShadow("1em 2px #000")).toThrow();
    expect(() => parseBoxShadow("1px 1px -2px #000")).toThrow("negative");
    expect(() => parseBoxShadow("1px 1px 1px 1px 1px #000")).toThrow("Too many");
    expect(() => parseBoxShadow("1px 1px #000 #fff")).toThrow("Unexpected");
  });

  test("text-shadow takes one shadow with optional blur", () => {
    expect(parseTextShadow("1px 2px #0006")).toEqual({ x: 1, y: 2, color: "#00000066" });
    expect(parseTextShadow("1px 2px 0 red")).toEqual({ x: 1, y: 2, color: "#ff0000" });
    expect(parseTextShadow("none")).toBeUndefined();
    expect(parseTextShadow("1px 1px 3px #000")).toEqual({ x: 1, y: 1, blur: 3, color: "#000000" });
    expect(() => parseTextShadow("1px 1px -3px #000")).toThrow("blur");
    expect(() => parseTextShadow("1px 1px #000, 2px 2px #fff")).toThrow("single");
  });

  test("strings are normalized in base and state styles with theme tokens resolved", () => {
    const tree = compileTree(<Window theme={darkTheme}>
      <Column id="card" style={{
        boxShadow: `0 4px 12px ${theme.colors.border}`,
        hover: { boxShadow: "inset 0 0 0 2px rgba(37, 99, 235, 0.5)", textShadow: "1px 1px #000" },
      }}>
        <Text id="label" style={{ textShadow: "none" }}>Hi</Text>
      </Column>
    </Window>);
    const card = tree.nodes.get("card")!.style;
    expect(card.boxShadow).toEqual([{ x: 0, y: 4, blur: 12, spread: 0, color: darkTheme.colors.border }]);
    expect(card.hover?.boxShadow).toEqual([{ x: 0, y: 0, blur: 0, spread: 2, color: "#2563eb80", inset: true }]);
    expect(card.hover?.textShadow).toEqual({ x: 1, y: 1, color: "#000000" });
    expect(tree.nodes.get("label")!.style.textShadow).toBeUndefined();
  });

  test("transform syntax composes translate and scale like CSS", () => {
    expect(parseTransform("translateY(-2px) scale(1.02)")).toEqual({ y: -2, scale: 1.02 });
    expect(parseTransform("scale(2) translateX(10px)")).toEqual({ x: 20, scale: 2 });
    expect(parseTransform("translate(4px, 0) scaleX(2) scaleY(0.5)")).toEqual({ x: 4, scaleX: 2, scaleY: 0.5 });
    expect(parseTransform("none")).toEqual({});
    expect(parseTransform("translateX(-100%)")).toEqual({ xPercent: -100 });
    expect(parseTransform("scale(2) translate(10px, 50%)")).toEqual({ x: 20, yPercent: 100, scale: 2 });
    expect(parseTransform("translateY(.5%) translateY(2px)")).toEqual({ y: 2, yPercent: 0.5 });
    expect(parseTransform("translateX(-50%) translateY(0.45rem)")).toEqual({ xPercent: -50, y: 7.2 });
    expect(() => parseTransform("rotate(10deg)")).toThrow("translate and scale only");
    expect(() => parseTransform("scale(0)")).toThrow("Invalid scale");
    expect(() => parseTransform("translateX(1em)")).toThrow("length");
    expect(() => parseTransform("scale(2) junk")).toThrow("Invalid transform");
    const tree = compileTree(<Window><Column id="c" style={{ hover: { transform: "translateY(-4px)" } }} /></Window>);
    expect(tree.nodes.get("c")!.style.hover?.transform).toEqual({ y: -4 });
  });
});

describe("CSS gradients", () => {
  test("linear-gradient syntax", () => {
    expect(parseGradient("linear-gradient(135deg, #2563eb, rgb(147 51 234) 80%)")).toEqual({
      type: "linear", angle: 135, stops: [{ color: "#2563eb" }, { color: "rgb(147 51 234)", offset: 0.8 }],
    });
    expect(parseGradient("linear-gradient(0.25turn, red, blue)")).toMatchObject({ angle: 90 });
    expect(parseGradient("linear-gradient(to right top, red, blue)")).toMatchObject({ to: "top right" });
    expect(parseGradient("linear-gradient(red, blue)")).toEqual({ type: "linear", stops: [{ color: "red" }, { color: "blue" }] });
    expect(parseGradient("linear-gradient(red 0 50%, blue 12px)").stops).toEqual([
      { color: "red", offset: 0 }, { color: "red", offset: 0.5 }, { color: "blue", offset: "12px" },
    ]);
    expect(() => parseGradient("linear-gradient(to top bottom, red, blue)")).toThrow("direction");
    expect(() => parseGradient("linear-gradient(red 1em, blue)")).toThrow("px or %");
  });

  test("repeating gradients", () => {
    expect(parseGradient("repeating-linear-gradient(45deg, #000 0 10px, #fff 10px 20px)")).toEqual({
      type: "linear", angle: 45, repeating: true,
      stops: [{ color: "#000", offset: 0 }, { color: "#000", offset: "10px" }, { color: "#fff", offset: "10px" }, { color: "#fff", offset: "20px" }],
    });
    expect(parseGradient("repeating-radial-gradient(circle 40px, red, blue 10%)")).toMatchObject({ type: "radial", shape: "circle", size: "40px", repeating: true });
  });

  test("radial-gradient syntax", () => {
    expect(parseGradient("radial-gradient(#fff, #000)")).toEqual({ type: "radial", stops: [{ color: "#fff" }, { color: "#000" }] });
    expect(parseGradient("radial-gradient(circle at top left, #fff, #000)")).toMatchObject({ shape: "circle", at: { x: 0, y: 0 } });
    expect(parseGradient("radial-gradient(ellipse farthest-corner at 25% 75%, #fff, #000)")).toMatchObject({ shape: "ellipse", size: "farthest-corner", at: { x: 0.25, y: 0.75 } });
    expect(parseGradient("radial-gradient(closest-side, #fff, #000)")).toMatchObject({ size: "closest-side" });
    expect(parseGradient("radial-gradient(30px, #fff, #000)")).toMatchObject({ shape: "circle", size: "30px" });
    expect(parseGradient("radial-gradient(50% 10px at center, #fff, #000)")).toMatchObject({ shape: "ellipse", size: ["50%", "10px"], at: { x: 0.5, y: 0.5 } });
    expect(parseGradient("radial-gradient(at 10px 20%, #fff, #000)")).toMatchObject({ at: { x: "10px", y: 0.2 } });
    expect(parseGradient("radial-gradient(at right 10px bottom 25%, #fff, #000)")).toMatchObject({ at: { x: "10px", xEdge: "right", y: 0.75 } });
    expect(parseGradient("radial-gradient(at left 15% top 4px, #fff, #000)")).toMatchObject({ at: { x: 0.15, y: "4px" } });
    expect(parseGradient("radial-gradient(at bottom 5px center, #fff, #000)")).toMatchObject({ at: { x: 0.5, y: "5px", yEdge: "bottom" } });
    expect(parseGradient("radial-gradient(at top right, #fff, #000)")).toMatchObject({ at: { x: 1, y: 0 } });
    expect(() => parseGradient("radial-gradient(at left right, #fff, #000)")).toThrow("position");
    expect(() => parseGradient("radial-gradient(at center 5px top, #fff, #000)")).toThrow("position");
    expect(() => parseGradient("radial-gradient(circle 50%, #fff, #000)")).toThrow("circle");
    expect(() => parseGradient("radial-gradient(ellipse 10px, #fff, #000)")).toThrow("ellipse");
    expect(() => parseGradient("radial-gradient(closest-side 10px, #fff, #000)")).toThrow("not both");
  });

  test("normalization resolves colours and percentages but leaves px and gaps to the native side", () => {
    const stops = normalizeGradient({ type: "linear", stops: ["red", { color: "blue", offset: "20%" }, { color: "white", offset: "8px" }] }, cssColor).stops;
    expect(stops).toEqual([{ color: "#ff0000" }, { color: "#0000ff", offset: 0.2 }, { color: "#ffffff", offset: "8px" }]);
    expect(() => normalizeGradient({ type: "linear", stops: [{ color: "red", offset: "2em" as "2px" }] }, cssColor)).toThrow("px or %");
    expect(normalizeGradient({ type: "linear", stops: ["red"] }, cssColor).stops).toHaveLength(2);
  });

  test("styles resolve gradient strings, objects and theme tokens, including states", () => {
    const resolved = resolveThemeStyle({
      background: "linear-gradient(to right, var(--primary), transparent)",
      hover: { background: { type: "radial", stops: ["#fff", "#000"] } },
    }, lightTheme);
    expect(resolved.background as unknown).toEqual({
      type: "linear", to: "right",
      stops: [{ color: resolveThemeStyle({ background: "var(--primary)" }, lightTheme).background }, { color: "#00000000" }],
    });
    expect(resolved.hover?.background).toEqual({ type: "radial", stops: [{ color: "#ffffff" }, { color: "#000000" }] });
    expect(resolveThemeStyle({ background: "repeating-linear-gradient(red 0 4px, blue 4px 8px)" }, lightTheme).background).toMatchObject({ repeating: true });
    const painted = resolveThemeStyle({ foreground: "linear-gradient(red, blue)", hover: { borderColor: "radial-gradient(#fff, #000)" } }, lightTheme);
    expect(painted.foreground).toEqual({ type: "linear", stops: [{ color: "#ff0000" }, { color: "#0000ff" }] });
    expect(painted.hover?.borderColor).toMatchObject({ type: "radial" });
  });

  test("slider track and thumb paints take gradients and the thumb a CSS shadow, in states too", () => {
    const slider = resolveThemeStyle({
      trackBackground: "linear-gradient(to right, red, blue)",
      thumbColor: "radial-gradient(#fff, #000)",
      thumbBorderColor: "rgb(255 0 0)",
      thumbShadow: "0 2px 6px rgba(0,0,0,.5)",
      active: { thumbColor: "linear-gradient(red, blue)", thumbShadow: "none" },
    }, lightTheme);
    expect(slider.trackBackground).toEqual({ type: "linear", to: "right", stops: [{ color: "#ff0000" }, { color: "#0000ff" }] });
    expect(slider.thumbColor).toMatchObject({ type: "radial" });
    expect(slider.thumbBorderColor).toBe("#ff0000ff");
    expect(slider.thumbShadow).toEqual([{ x: 0, y: 2, blur: 6, spread: 0, color: "#00000080" }]);
    expect(slider.active?.thumbColor).toMatchObject({ type: "linear" });
    expect(slider.active?.thumbShadow).toEqual([]);
  });

  test("every CSS named colour resolves", () => {
    expect(cssColor("lime")).toBe("#00ff00");
    expect(cssColor("RebeccaPurple")).toBe("#663399");
    expect(cssColor("lightgoldenrodyellow")).toBe("#fafad2");
    expect(cssColor("transparent")).toBe("#00000000");
  });

  test("conic-gradient syntax", () => {
    expect(parseGradient("conic-gradient(red, blue)")).toEqual({ type: "conic", stops: [{ color: "red" }, { color: "blue" }] });
    expect(parseGradient("conic-gradient(from 0.25turn at 25% 10px, red 0deg, blue 90deg 180deg, rgb(0 0 0 / 50%) 75%)")).toEqual({
      type: "conic", from: 90, at: { x: 0.25, y: "10px" },
      stops: [
        { color: "red", offset: 0 }, { color: "blue", offset: 0.25 }, { color: "blue", offset: 0.5 },
        { color: "rgb(0 0 0 / 50%)", offset: 0.75 },
      ],
    });
    expect(parseGradient("conic-gradient(at right 10px top, red, blue)")).toEqual({
      type: "conic", at: { x: "10px", xEdge: "right", y: 0 }, stops: [{ color: "red" }, { color: "blue" }],
    });
    expect(parseGradient("conic-gradient(from 0, red, blue)")).toEqual({ type: "conic", stops: [{ color: "red" }, { color: "blue" }] });
    expect(parseGradient("repeating-conic-gradient(#000 0 25%, #fff 0 50%)")).toMatchObject({ type: "conic", repeating: true });
    expect(() => parseGradient("conic-gradient(from 10px, red, blue)")).toThrow("conic-gradient angle");
    expect(() => parseGradient("conic-gradient(red 10px, blue)")).toThrow("angles or %");
  });

  test("conic normalization turns angle and percent offsets into fractions of a turn", () => {
    const stops = normalizeGradient({ type: "conic", stops: ["red", { color: "blue", offset: "90deg" }, { color: "white", offset: "75%" }, { color: "black", offset: 1 }] }, cssColor).stops;
    expect(stops).toEqual([{ color: "#ff0000" }, { color: "#0000ff", offset: 0.25 }, { color: "#ffffff", offset: 0.75 }, { color: "#000000", offset: 1 }]);
    expect(() => normalizeGradient({ type: "conic", stops: [{ color: "red", offset: "4px" as "4deg" }, "blue"] }, cssColor)).toThrow("angles or %");
    expect(resolveThemeStyle({ background: "conic-gradient(from 45deg, var(--primary), transparent)" }, lightTheme).background).toMatchObject({ type: "conic", from: 45 });
  });
});

/** The colour another implementation (Bun's) reads, as "#rrggbbaa". */
const reference = (value: string) => "#" + Bun.color(value, "[rgba]")!.map(channel => channel.toString(16).padStart(2, "0")).join("");
const channels = (hex: string) => [1, 3, 5, 7].map(at => parseInt(hex.slice(at, at + 2) || "ff", 16));
/** What native paints at `share` of the gradient line: premultiplied, straight between the stops around it. */
function painted(stops: { color: string; offset?: number | string }[], share: number): number[] {
  let index = 0;
  while (index < stops.length - 2 && (stops[index + 1]!.offset as number) <= share) index++;
  const [from, to] = [stops[index]!, stops[index + 1]!];
  const [start, end] = [from.offset as number, to.offset as number];
  const t = end > start ? Math.min(1, Math.max(0, (share - start) / (end - start))) : 1;
  const [a, b] = [channels(from.color), channels(to.color)];
  const alpha = a[3]! * (1 - t) + b[3]! * t;
  return [0, 1, 2].map(k => (a[k]! * a[3]! * (1 - t) + b[k]! * b[3]! * t) / alpha).concat(alpha);
}
const distance = (a: number[], b: number[]) => Math.max(...a.map((value, index) => Math.abs(value - b[index]!)));

describe("CSS Color 4 and 5 colours", () => {
  test("lab(), lch(), hwb() and color() convert to sRGB, with none, percentages and alpha", () => {
    for (const value of [
      "lab(50 40 30)", "lab(50% 40% -30% / 0.5)", "lab(70 -60 60)", "lab(none 20 30)", "lab(100 0 0)",
      "lch(50 40 30)", "lch(50% 30% 120deg / 25%)", "lch(60 0 none)",
      "hwb(120 10% 20%)", "hwb(30deg 20% 10% / .3)", "hwb(200 60% 60%)", "hwb(none 40% 40%)",
      "color(srgb 0.2 0.4 0.6)", "color(srgb-linear 0.2 0.4 0.6)", "color(display-p3 0.5 0.2 0.1)", "color(display-p3 20% 40% 60% / 50%)",
      "color(a98-rgb 0.5 0.2 0.1)", "color(prophoto-rgb 0.5 0.2 0.1)", "color(prophoto-rgb 0.01 0.02 0.03)",
      "color(xyz 0.2 0.3 0.4)", "color(xyz-d65 0.2 0.3 0.4)", "color(xyz-d50 0.3 0.3 0.2)", "COLOR(Display-P3 1 1 1)",
    ]) expect([value, cssColor(value)]).toEqual([value, reference(value)]);
  });

  test("rec2020 is BT.1886's gamma 2.4, as CSS Color 4 now defines it", () => {
    // colorjs.io 0.7.1; Bun still reads the camera curve.
    expect(cssColor("color(rec2020 0.5 0.3 0.2)")).toBe("#903820ff");
    expect(cssColor("color(rec2020 0.5 0.2 0.1)")).toBe("#950100ff");
    expect(cssColor("color(rec2020 0.01 0.02 0.03)")).toBe("#000001ff");
    expect(cssColor("color-mix(in rec2020, color(rec2020 0.6 0.3 0.2), color(rec2020 0.2 0.4 0.5) 25%)")).toBe("#8e4139ff");
  });

  test("relative colours take their origin's channels, calc() over them and its alpha by default", () => {
    for (const value of [
      "rgb(from red r g b / 50%)", "rgb(from #336699 calc(r + 20) g calc(b / 2))", "rgb(from rebeccapurple b r g)", "rgba(from #33669980 r g b)",
      "hsl(from red calc(h + 120) s l)", "hsl(from #808080 h s l)", "hwb(from blue h w calc(b + 20))",
      "lab(from #336699 l a b)", "lab(from #336699 calc(l + 10) a b / calc(alpha / 2))", "lch(from #336699 l c calc(h + 180))",
      "oklab(from #336699 l a b)", "oklch(from #336699 l c calc(h + 90))", "oklch(from lab(50 20 30) l c h)",
      "color(from red display-p3 r g b)", "color(from #336699 srgb calc(r * 0.5) g b)", "color(from #336699 xyz x y z)",
    ]) expect([value, cssColor(value)]).toEqual([value, reference(value)]);
    expect(cssColor("color(from #123456 rec2020 r g b)")).toBe("#123456ff");
  });

  test("color-mix() mixes in lab, lch, hwb, xyz and the RGB spaces of color()", () => {
    for (const value of [
      "color-mix(in lab, red, blue)", "color-mix(in xyz, red, blue)", "color-mix(in xyz-d50, red 30%, blue)", "color-mix(in xyz-d65, #123456, #abcdef)",
      "color-mix(in hwb, red, blue)", "color-mix(in lch, #c08080, #40a080)", "color-mix(in lch longer hue, #c08080, #a0a080)", "color-mix(in lab, red 40%, transparent)",
    ]) expect([value, cssColor(value)]).toEqual([value, reference(value)]);
    // Mixing two colours written in a space is arithmetic in that space.
    for (const space of ["display-p3", "a98-rgb", "prophoto-rgb", "srgb-linear"]) {
      expect(cssColor(`color-mix(in ${space}, color(${space} 0.6 0.3 0.2), color(${space} 0.2 0.4 0.5) 25%)`)).toBe(reference(`color(${space} 0.5 0.325 0.275)`));
    }
  });

  test("a colour past sRGB maps the same way whichever space writes it", () => {
    const green = cssColor("color(display-p3 0 1 0)");
    expect(cssColor("oklch(from color(display-p3 0 1 0) l c h)")).toBe(green);
    expect(cssColor("lab(from color(display-p3 0 1 0) l a b)")).toBe(green);
  });

  test("relative colours and color() read the theme like color-mix()", () => {
    const selected = { ...lightTheme, colors: { ...lightTheme.colors, primary: "#102030" } };
    expect(resolveThemeStyle({ background: "rgb(from var(--primary) r g b / 50%)" }, selected).background).toBe("#10203080");
    expect(resolveThemeStyle({ background: "hsl(from light-dark(red, blue) h s l)" }, darkTheme).background).toBe("#0000ffff");
    expect(resolveThemeStyle({ boxShadow: "0 1px 2px rgb(from var(--primary) r g b / 50%)" }, selected).boxShadow).toEqual([{ x: 0, y: 1, blur: 2, spread: 0, color: "#10203080" }]);
    expect(resolveThemeStyle(tw("bg-[lab(50_40_30)]"), lightTheme).background).toBe(reference("lab(50 40 30)"));
  });

  test("colours still unread throw", () => {
    for (const bad of [
      "lab(50 40)", "lab(50 40 30 20)", "lab(50 40 30 /)", "lch(50 40 30%)", "hwb(120 10 20 30)", "color(foo 1 2 3)", "color(display-p3 1 0)", "color(1 0 0)",
      "rgb(from red r g)", "rgb(from nonsense r g b)", "rgb(from red x g b)", "oklch(from red calc(l + ) c h)", "lab(from red l a b / foo)", "rgb(from)",
      "color-mix(in lab longer hue, red, blue)", "color-mix(in nowhere, red, blue)", "color-mix(in lab, red, blue, green)",
    ]) expect(() => cssColor(bad)).toThrow("Unsupported colour");
  });
});

describe("gradient interpolation and colour hints", () => {
  const normalized = (value: string) => normalizeGradient(parseGradient(value), cssColor).stops as { color: string; offset?: number | string }[];

  test("an interpolation method paints the colours color-mix() makes in that space", () => {
    for (const [space, from, to] of [
      ["oklch", "#c08080", "#8080c0"], ["oklab", "#c08080", "#40a080"], ["lab", "#c08080", "#40a080"], ["lch", "#c08080", "#40a080"],
      ["hwb", "#c08080", "#8080c0"], ["xyz", "#c08080", "#2040a0"], ["lch longer hue", "#c08080", "#a0a080"], ["oklch", "#c0808080", "#8080c0"],
    ]) {
      const stops = normalized(`linear-gradient(in ${space}, ${from}, ${to})`);
      for (let percent = 0; percent <= 100; percent += 5) {
        // One level from the stops' interpolation, half a level of rounding on either side.
        expect(distance(painted(stops, percent / 100), channels(reference(`color-mix(in ${space}, ${from}, ${to} ${percent}%)`)))).toBeLessThanOrEqual(2);
      }
    }
  });

  test("a colour hint bends the blend as CSS says", () => {
    for (const hint of [5, 30, 50, 70, 95]) {
      const stops = normalized(`linear-gradient(#c08080, ${hint}%, #2040a0)`);
      const exponent = Math.log(0.5) / Math.log(hint / 100);
      for (let percent = 0; percent <= 100; percent += 2.5) {
        const share = (percent / 100) ** exponent;
        expect(distance(painted(stops, percent / 100), channels(reference(`color-mix(in srgb, #c08080, #2040a0 ${share * 100}%)`)))).toBeLessThanOrEqual(2);
      }
    }
    expect(normalized("linear-gradient(red, 50%, blue)")).toEqual([{ color: "#ff0000", offset: 0 }, { color: "#0000ff", offset: 1 }]);
    // A hint on a stop switches colour there.
    expect(normalized("linear-gradient(red 20%, 20%, blue 80%)")).toEqual([{ color: "#ff0000", offset: 0.2 }, { color: "#0000ff", offset: 0.2 }, { color: "#0000ff", offset: 0.8 }]);
    expect(normalized("linear-gradient(red 20%, 90%, blue 80%)")).toEqual([{ color: "#ff0000", offset: 0.2 }, { color: "#ff0000", offset: 0.9 }, { color: "#0000ff", offset: 0.9 }]);
  });

  test("hints and methods in px, every kind of gradient and its header", () => {
    const px = normalized("linear-gradient(red 10px, 30px, blue 100px)");
    expect(px.every(stop => typeof stop.offset === "string" && stop.offset.endsWith("px"))).toBe(true);
    expect([px[0], px.at(-1)]).toEqual([{ color: "#ff0000", offset: "10px" }, { color: "#0000ff", offset: "100px" }]);
    expect(normalizeGradient(parseGradient("repeating-radial-gradient(circle 40px in lch, #fff, #000 10%)"), cssColor)).toMatchObject({ type: "radial", shape: "circle", size: "40px", repeating: true });
    expect(normalizeGradient(parseGradient("conic-gradient(in oklab from 10deg at 25% 10px, red, 70%, lime)"), cssColor)).toMatchObject({ type: "conic", from: 10, at: { x: 0.25, y: "10px" } });
    expect(normalizeGradient(parseGradient("linear-gradient(to right in oklch longer hue, red, blue)"), cssColor)).toMatchObject({ type: "linear", to: "right" });
    expect(normalizeGradient(parseGradient("linear-gradient(in hsl, red, blue)"), cssColor)).not.toHaveProperty("interpolation");
    // Positions in two units only the box resolves: stops without positions, which spread evenly between those with one.
    const mixed = normalized("linear-gradient(in oklch, #c08080 10px, #8080c0, #c0c080 50%)");
    const middle = mixed.findIndex(stop => stop.color === "#8080c0");
    expect(middle).toBeGreaterThan(1);
    expect(mixed.length - 1 - middle).toBe(middle);
    const resolved = resolveThemeStyle({ background: "linear-gradient(in oklch, var(--primary), transparent)" }, lightTheme).background as unknown as { stops: { color: string }[] };
    expect(resolved.stops.every(stop => /^#[\da-f]{8}$/.test(stop.color) || /^#[\da-f]{6}$/.test(stop.color))).toBe(true);
  });

  test("stops past sRGB interpolate unclipped and map after, missing components taken from the other stop", () => {
    // colorjs.io 0.7.1: Color.mix in the space, then toGamut({ space: "srgb", method: "css" }), at every eighth.
    for (const [gradient, expected] of [
      ["linear-gradient(in oklch, oklch(0.7 0.3 140), oklch(0.6 0.3 300))",
        [[21, 192, 0], [0, 187, 114], [0, 178, 154], [0, 170, 179], [0, 161, 201], [0, 149, 232], [37, 126, 255], [112, 100, 255], [160, 50, 255]]],
      ["linear-gradient(in display-p3, color(display-p3 0 1 0), color(display-p3 0 0 1))",
        [[0, 251, 41], [0, 220, 45], [0, 189, 67], [0, 159, 96], [0, 128, 127], [0, 98, 162], [0, 65, 199], [0, 33, 232], [0, 0, 255]]],
    ] as const) {
      const stops = normalized(gradient);
      expected.forEach((rgb, eighth) => expect(distance(painted(stops, eighth / 8), [...rgb, 255])).toBeLessThanOrEqual(2));
    }
    const none = normalized("linear-gradient(in oklch, oklch(0.6 0.1 none), oklch(0.8 0.15 30))");
    for (const [share, rgb] of [[0, [180, 104, 92]], [0.5, [225, 127, 111]], [1, [255, 154, 136]]] as const) {
      expect(distance(painted(none, share), [...rgb, 255])).toBeLessThanOrEqual(2);
    }
  });

  test("repeating px gradients stay within native's stop limits on a 4K box", () => {
    // d3d11.rs paints a repeating gradient flat past 20,000 stops over the box, paint_values.rs a repeating radial past 4,096.
    // Its `premultiplied_stops` draws a span whose alpha changes with eight.
    const drawn = (gradient: string) => {
      const stops = normalized(gradient);
      if (gradient.includes("radial")) return stops.length;
      return stops.reduce((count, stop, index) => count + (index > 0 && channels(stop.color)[3] !== channels(stops[index - 1]!.color)[3] ? 8 : 1), 0);
    };
    for (const [gradient, period] of [
      ["repeating-linear-gradient(90deg, rgb(255 0 0 / .1) 0px, 2px, blue 8px)", 8],
      ["repeating-linear-gradient(90deg in oklab, rgb(255 0 0 / .1) 0px, blue 8px)", 8],
      ["repeating-linear-gradient(90deg in oklch longer hue, red 0px, blue 5px)", 5],
      ["repeating-linear-gradient(90deg in oklab, red 0px, blue 5px)", 5],
    ] as const) expect([gradient, drawn(gradient) * (Math.ceil(3840 / period) + 1) <= 20_000]).toEqual([gradient, true]);
    for (const gradient of ["repeating-radial-gradient(circle at 0 0 in oklch longer hue, red 0px, blue 5px)", "repeating-radial-gradient(circle in oklab, rgb(255 0 0 / .5) 0px, blue 5px)"]) {
      expect([gradient, drawn(gradient) * Math.ceil(Math.hypot(3840, 2160) / 5) <= 4096]).toEqual([gradient, true]);
    }
  });

  test("positions only the box resolves keep the stops few, and a missing component its neighbour's", () => {
    expect(normalized("linear-gradient(in oklch longer hue, red 10%, blue 20px, red, blue, red, blue, red, blue)").length).toBeLessThanOrEqual(7 * 32 + 1);
    const stops = normalized("linear-gradient(in oklch, oklch(.6 .1 none) 20px, oklch(.6 .1 200))");
    for (const { color } of stops) expect(distance(channels(color), [13, 146, 152, 255])).toBeLessThanOrEqual(1);
    // One in the middle takes each neighbour's on that side.
    const middle = normalized("linear-gradient(in oklch, oklch(.6 .1 40) 10%, oklch(.6 .1 none) 100px, oklch(.6 .1 200))");
    const at = middle.flatMap(({ color, offset }) => offset === "100px" ? [color] : []);
    expect(at).toHaveLength(2);
    expect(distance(channels(at[0]!), channels(middle[0]!.color))).toBeLessThanOrEqual(1);
    expect(distance(channels(at[1]!), [13, 146, 152, 255])).toBeLessThanOrEqual(1);
  });

  test("with positions in two units, each segment takes the stops its own colours need", () => {
    const stops = normalized("linear-gradient(in oklch, red 10px, blue 30%, #0000fe 50%, #0000fd 70%, lime 400px, #00fe00 80%, #00fd00 90%, white)");
    const between = (from: number | string, to: number | string) => stops.findIndex(stop => stop.offset === to) - stops.findIndex(stop => stop.offset === from) - 1;
    expect(between("10px", 0.3)).toBeGreaterThan(0);
    expect([between(0.3, 0.5), between(0.5, 0.7), between("400px", 0.8), between(0.8, 0.9)]).toEqual([0, 0, 0, 0]);
  });

  test("a colour function with a space after its parenthesis is a stop, not an interpolation method", () => {
    for (const gradient of ["linear-gradient(color-mix( in srgb, red, blue), blue)", "linear-gradient(color-mix(\n  in srgb, red, blue), blue)"]) {
      expect(normalized(gradient)).toEqual([{ color: "#800080ff" }, { color: "#0000ff" }]);
    }
  });

  test("hints and methods it cannot read throw", () => {
    for (const bad of [
      "linear-gradient(in nowhere, red, blue)", "linear-gradient(in lab longer hue, red, blue)", "linear-gradient(to in oklch right, red, blue)", "linear-gradient(in, red, blue)",
      "linear-gradient(10%, red, blue)", "linear-gradient(red, blue, 10%)", "linear-gradient(red, 10%, 20%, blue)", "linear-gradient(red, 1em, blue)",
      "linear-gradient(red 10px, 50%, blue)", "conic-gradient(red, 10px, blue)",
    ]) expect(() => normalizeGradient(parseGradient(bad), cssColor)).toThrow(TypeError);
  });
});
