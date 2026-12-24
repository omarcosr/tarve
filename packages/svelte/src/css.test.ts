import { describe, expect, test } from "bun:test";
import { interpolateFrames, keyframesOf } from "./dom-animation";
import { cssStyle, elementStyle, isComponentClass, parseCss, registerCss, resetCss } from "./css";
import { documentInstance as document, TWindow, windowInstance, type TElement } from "./dom";
import { emitSystemAppearance, setEnvironment, setSystemAppearance, setSystemAppearanceSource } from "../../core/src/viewport";

const styleOf = (element: TElement) => elementStyle(element, (element.getAttribute("class") ?? "").split(/\s+/).filter(Boolean));

describe("Svelte CSS", () => {
  test("declarations become Tarve style", () => {
    expect(cssStyle("padding: 4px 8px; background-color: #fff; border: 1px solid #ccc; flex-direction: column; opacity: 0.5; margin-top: 2px")).toEqual({
      padding: { top: 4, right: 8, bottom: 4, left: 8 }, backgroundColor: "#fff", borderWidth: 1, borderStyle: "solid", borderColor: "#ccc", direction: "column", opacity: 0.5, margin: { top: 2 },
    });
    expect(cssStyle("margin: 10px auto")).toEqual({ margin: { top: 10, right: "auto", bottom: 10, left: "auto" } });
    expect(cssStyle("direction: rtl; flex-direction: column")).toEqual({ textDirection: "rtl", direction: "column" });
    // Logical properties keep their start/end (the reconciler maps them by direction); shorthands split.
    expect(cssStyle("margin-inline: 4px 8px; padding-block: 1rem; inset-inline-start: 10px; padding-inline-end: 2px; border-start-end-radius: 6px")).toEqual({
      marginInlineStart: 4, marginInlineEnd: 8, paddingBlockStart: 16, paddingBlockEnd: 16, insetInlineStart: 10, paddingInlineEnd: 2, borderStartEndRadius: 6,
    });
    expect(cssStyle("border-inline-start: 4px solid #e11; border-inline-end-width: 1px; border-inline-color: red blue")).toEqual({
      borderInlineStartWidth: 4, borderStyle: "solid", borderInlineStartColor: "red", borderInlineEndWidth: 1, borderInlineEndColor: "blue",
    });
    expect(cssStyle("border-top: 4px solid #e11; border-left: 1px solid #ff0")).toEqual({
      borderWidth: { top: 4, left: 1 }, borderStyle: "solid", borderColor: "#e11", borderColors: { top: "#e11", left: "#ff0" },
    });
    // A side colour over a whole border keeps the others; a whole colour drops the sides.
    expect(cssStyle("border: 1px solid #333; border-top-color: red").borderColors).toEqual({ top: "red", right: "#333", bottom: "#333", left: "#333" });
    expect(cssStyle("border-color: red blue").borderColors).toEqual({ top: "red", right: "blue", bottom: "red", left: "blue" });
    expect(cssStyle("border-top-color: red; border-color: blue")).toEqual({ borderColor: "blue" });
    expect(cssStyle("place-items: center; place-content: space-between start; place-self: end")).toEqual({
      alignItems: "center", justifyItems: "center", alignContent: "space-between", justifyContent: "start", alignSelf: "end", justifySelf: "end",
    });
    expect(cssStyle("border-radius: 4px 8px")).toEqual({ radius: { topLeft: 4, topRight: 8, bottomRight: 4, bottomLeft: 8 } });
    expect(cssStyle("top: calc(100% + 0.5rem); max-height: min(20rem, 60vh); min-width: clamp(10px, 5vw, 40px)", { width: 1000, height: 400, fontSize: 16 })).toEqual({
      top: "100%", margin: { top: 8 }, maxHeight: 240, minWidth: 40,
    });
    expect(cssStyle("padding: 0 clamp(0.75rem, 2vw, 1.75rem) calc(env(safe-area-inset-bottom) + 0.9rem); grid-template-columns: auto minmax(0, 1fr) auto; height: calc(100vh - 2 * 1rem)", { width: 1000, height: 400, fontSize: 16 })).toEqual({
      padding: { top: 0, right: 20, bottom: 14.4, left: 20 }, columns: "auto minmax(0, 1fr) auto", height: 368,
    });
    expect(cssStyle("width: calc(100% - 2rem)")).toEqual({});
    // Transforms in Tarve's order stay box-independent (centre origin, percents of the box).
    expect(cssStyle("transform: rotate(180deg)")).toEqual({ transform: { rotate: 180 } });
    expect(cssStyle("transform: translateX(-50%) translateY(0.45rem) scale(0.97)")).toEqual({ transform: { y: 7.2, xPercent: -50, scale: 0.97 } });
    expect(cssStyle("transform: none")).toEqual({ transform: {} });
    expect(cssStyle("transform: scale(2) translateX(10px)").transformMatrix).toBeDefined();
    expect(cssStyle("font: italic 600 14px/20px Inter, sans-serif; width: 50vw", { width: 1000, height: 800, fontSize: 16 })).toEqual({
      fontStyle: "italic", fontWeight: 600, fontSize: 14, lineHeight: "20px", fontFamily: "Inter, sans-serif", width: 500,
    });
  });

  test("a value Tarve cannot take leaves the earlier declaration, as CSS drops an invalid one", () => {
    expect(cssStyle([["color", "red"], ["color", "nonsense"], ["box-shadow", "0 1px"], ["box-shadow", "0 1px 2px what(1)"]])).toEqual({ color: "red", boxShadow: "0 1px" });
    expect(cssStyle("background: bogus(1); border: 1px solid what; text-align: middle; user-select: contain; filter: glow(2px); text-decoration: blink")).toEqual({});
    expect(cssStyle("background: linear-gradient(red 10%, blue); background: linear-gradient(color-mix(in srgb, red 150%, blue), blue)")).toEqual({ background: "linear-gradient(red 10%, blue)" });
    // Valid words with no native form are skipped, not taken for a bad colour.
    expect(cssStyle("border: thin solid red; outline: 2px auto blue")).toEqual({ borderStyle: "solid", borderColor: "red", outlineWidth: 2, outlineColor: "blue" });
    expect(cssStyle("text-decoration: underline dotted red 2px")).toEqual({ textDecoration: "underline", textDecorationStyle: "dotted", textDecorationColor: "red", textDecorationThickness: 2 });
    // The text and script forms of an inline style ignore it too.
    const element = document.createElement("div");
    element.setAttribute("style", "color: red; color: rgb(from red r g)");
    element.style.setProperty("color", "nonsense");
    expect(element.getAttribute("style")).toBe("color: red;");
    // Native takes no zero scale and no NaN matrix.
    expect(cssStyle("transform: scale(0)").transform).toEqual({ scale: 1e-5 });
    expect(cssStyle("transform: scale(big)")).toEqual({});
    // `none` clears the paint, and a later colour still shows.
    expect(cssStyle("background: none")).toEqual({ backgroundColor: "transparent" });
    expect(cssStyle("background: none; background-color: red")).toEqual({ backgroundColor: "red" });
    expect(cssStyle("background: url(a.png) center / cover, oklch(60% 0.1 20)")).toEqual({ backgroundImage: "url(a.png)", backgroundSize: "cover", backgroundColor: "oklch(60% 0.1 20)" });
    expect(cssStyle("background: url(a.png), linear-gradient(color-mix(in srgb, rgb(1, 2, 3) 50%, red), blue) no-repeat").backgroundImage)
      .toBe("url(a.png), linear-gradient(color-mix(in srgb, rgb(1, 2, 3) 50%, red), blue)");
    // Both of a rule's declarations are kept: the fallback applies where the second is not supported.
    const warnings: string[] = [];
    expect(parseCss(".a { color: red; color: rgb(from red r g) }", message => warnings.push(message))[0]!.declarations).toEqual([["color", "red"], ["color", "rgb(from red r g)"]]);
    expect(warnings).toEqual([".a { color: rgb(from red r g) } is not supported"]);
  });

  test(":is() and :where() keep the selectors they can read", () => {
    resetCss();
    const warnings: string[] = [];
    registerCss(parseCss(":where(.field, :host) { opacity: 0.5 } :not(:host) { opacity: 0.1 }", message => warnings.push(message)));
    const field = document.createElement("div"); field.className = "field";
    expect(styleOf(field)).toEqual({ opacity: 0.5 });
    expect(warnings).toHaveLength(1);
    resetCss();
  });

  test("calc() keeps the one unit it computes in", () => {
    expect(cssStyle("line-height: calc(1.5 * 1.2); opacity: calc(1 - 0.25); flex-basis: calc(100% / 4); transform: rotate(calc(0.25 * 360deg))")).toEqual({
      lineHeight: 1.8, opacity: 0.75, basis: "25%", transform: { rotate: 90 },
    });
  });

  test("light-dark() takes the side of the element's color-scheme, and `light dark` the system's", () => {
    setSystemAppearanceSource(() => ({ colorScheme: "dark" }));
    try {
      resetCss();
      registerCss(parseCss(`
        .page { --ink: light-dark(#111, #eee) }
        .dark { color-scheme: dark }
        .light { color-scheme: light }
        .both { color-scheme: light dark }
        .text { color: var(--ink); background: light-dark(rgb(1, 2, 3), color-mix(in srgb, red, blue)) }
      `));
      const lone = document.createElement("div");
      lone.setAttribute("style", "color-scheme: dark; color: light-dark(#111, #eee)");
      expect(styleOf(lone)?.color).toBe("#eee");
      const page = document.createElement("div"), box = document.createElement("div"), text = document.createElement("div");
      page.className = "page"; text.className = "text";
      page.appendChild(box); box.appendChild(text);
      const side = (name: string) => { box.className = name; return styleOf(text); };
      const light = { color: "#111", background: "rgb(1, 2, 3)" }, dark = { color: "#eee", background: "color-mix(in srgb, red, blue)" };
      expect([side(""), side("light"), side("dark"), side("both")]).toEqual([light, light, dark, dark]);
    } finally {
      setSystemAppearanceSource(undefined);
      resetCss();
    }
  });

  test("an animation drops the keyframe values a style cannot hold", () => {
    const element = document.createElement("div");
    document.body.appendChild(element);
    const animation = element.animate([{ opacity: 0, background: "nonsense", color: "red" }, { opacity: 1, background: "nonsense", color: "blue" }], { duration: 1000 });
    expect((animation.effect.getKeyframes() as { values: object }[]).map(frame => frame.values)).toEqual([{ opacity: "0", color: "red" }, { opacity: "1", color: "blue" }]);
    animation.cancel();
    element.remove();
  });
  test("transition timing functions reach native as CSS writes them, layout moves included", () => {
    expect(cssStyle("transition: transform 0.3s cubic-bezier(0.34, 1.56, 0.64, 1), opacity 200ms steps(4, jump-end) 50ms, left 1s step-start").transition).toEqual({
      transform: { duration: 300, easing: "cubic-bezier(0.34, 1.56, 0.64, 1)" },
      opacity: { duration: 200, delay: 50, easing: "steps(4, jump-end)" },
      left: { duration: 1000, easing: "steps(1, jump-start)" },
    });
    expect(cssStyle("transition: layout 250ms ease-out").transition).toEqual({ layout: { duration: 250, easing: "easeOut" } });
  });

  test("sticky, visibility, order, wrap-reverse and grid-auto-flow keep their CSS meaning", () => {
    expect(cssStyle("position: sticky; top: 0; bottom: 1rem")).toEqual({ position: "sticky", top: 0, bottom: 16 });
    expect(cssStyle("position: fixed").position).toBe("absolute");
    expect(cssStyle("visibility: hidden; order: -2")).toEqual({ visibility: "hidden", order: -2 });
    expect(cssStyle("flex-wrap: wrap-reverse").wrap).toBe("reverse");
    expect(cssStyle("flex-wrap: wrap").wrap).toBe(true);
    expect(cssStyle("flex-wrap: nowrap").wrap).toBe(false);
    expect(cssStyle("grid-auto-flow: column").autoFlow).toBe("column");
    expect(cssStyle("grid-auto-flow: dense column").autoFlow).toBe("column dense");
    expect(cssStyle("grid-auto-flow: row dense").autoFlow).toBe("row dense");
    expect(cssStyle("grid-auto-flow: dense").autoFlow).toBe("dense");
    // `visibility` flips discretely: it transitions like the other animated properties.
    expect(cssStyle("transition: visibility 0.2s, opacity 0.2s ease-in").transition).toEqual({
      visibility: { duration: 200 }, opacity: { duration: 200, easing: "easeIn" },
    });
    // The fade-out idiom: hidden only once the fade ends; no duration and no delay is no transition.
    expect(cssStyle("transition: opacity 0.3s, visibility 0s 0.3s").transition).toEqual({
      opacity: { duration: 300 }, visibility: { duration: 0, delay: 300 },
    });
    expect(cssStyle("transition: visibility 0s").transition).toBeUndefined();
  });

  test("a line-height length is a px line box whatever the font size; a number stays a multiple", () => {
    const context = { width: 1000, height: 800, fontSize: 16 };
    expect(cssStyle("font-size: 20px; line-height: 30px", context)).toEqual({ fontSize: 20, lineHeight: "30px" });
    expect(cssStyle("line-height: 1.5rem", context)).toEqual({ lineHeight: "24px" });
    expect(cssStyle("font-size: 10px; line-height: 2em", context)).toEqual({ fontSize: 10, lineHeight: "20px" });
    expect(cssStyle("line-height: calc(10px + 8px)", context)).toEqual({ lineHeight: "18px" });
    expect(cssStyle("font-size: 20px; line-height: 1.5", context)).toEqual({ fontSize: 20, lineHeight: 1.5 });
  });

  test("compound, descendant, child, sibling and structural selectors", () => {
    resetCss();
    const warnings: string[] = [];
    registerCss(parseCss(`
      .card.s1 { padding: 8px }
      button.s1:hover { color: red }
      .list.s1 > .item.s1 { gap: 1px }
      .list.s1 .label.s1 { font-size: 12px }
      .item.s1 + .item.s1 { margin-top: 4px }
      .item.s1:nth-child(odd) { background: #eee }
      .item.s1:not(.active) { opacity: 0.5 }
      input.s1:checked ~ span.s1 { color: green }
      .x::before { content: "" }
      .x::marker { color: red }
    `, message => warnings.push(message)));
    expect(warnings).toHaveLength(1);
    const card = document.createElement("div"); card.className = "card s1";
    expect(styleOf(card)).toEqual({ padding: 8 });
    const button = document.createElement("button"); button.className = "s1";
    expect(styleOf(button)).toEqual({ hover: { color: "red" } });
    const list = document.createElement("div"); list.className = "list s1";
    const items = [0, 1, 2].map(index => {
      const item = document.createElement("div"); item.className = `item s1${index === 1 ? " active" : ""}`;
      const label = document.createElement("span"); label.className = "label s1";
      item.appendChild(label);
      list.appendChild(item);
      return item;
    });
    expect(styleOf(items[0]!)).toEqual({ gap: 1, background: "#eee", opacity: 0.5 });
    expect(styleOf(items[1]!)).toEqual({ gap: 1, margin: { top: 4 } });
    expect(styleOf(items[2]!)).toEqual({ gap: 1, margin: { top: 4 }, background: "#eee", opacity: 0.5 });
    expect(styleOf(items[0]!.firstChild as TElement)).toEqual({ fontSize: 12 });
    const box = document.createElement("label");
    const input = document.createElement("input"); input.setAttribute("type", "checkbox"); input.className = "s1";
    const text = document.createElement("span"); text.className = "s1";
    box.append(input, text);
    expect(styleOf(text)).toBeUndefined();
    input.checked = true;
    expect(styleOf(text)).toEqual({ color: "green" });
    resetCss();
  });

  test("@media width queries and custom properties", () => {
    resetCss();
    registerCss(parseCss(`
      .root { --accent: #f00; --gap: 6px }
      .panel { color: var(--accent); gap: var(--gap); padding: var(--missing, 3px) }
      @media (max-width: 600px) { .panel { gap: 2px } }
    `));
    const root = document.createElement("div"); root.className = "root";
    const panel = document.createElement("div"); panel.className = "panel";
    root.appendChild(panel);
    windowInstance.innerWidth = 1000;
    expect(styleOf(panel)).toEqual({ color: "#f00", gap: 6, padding: 3 });
    windowInstance.innerWidth = 500;
    expect(styleOf(panel)).toEqual({ color: "#f00", gap: 2, padding: 3 });
    windowInstance.innerWidth = 1120;
    resetCss();
  });

  test("a rule under a hovered ancestor is the native group hover; an unfocused ancestor's :focus rule does not apply", () => {
    resetCss();
    registerCss(parseCss(`
      .card { padding: 4px }
      .title { opacity: 0 }
      .card:hover .title { opacity: 1 }
      .card:focus .title { color: red }
      .tile { aspect-ratio: 2 / 3 }
    `));
    const card = document.createElement("div"); card.className = "card";
    const title = document.createElement("span"); title.className = "title";
    card.appendChild(title);
    expect(styleOf(card)).toEqual({ padding: 4, group: true });
    expect(styleOf(title)).toEqual({ opacity: 0, groupHover: { opacity: 1 } });
    const tile = document.createElement("div"); tile.className = "tile";
    expect(styleOf(tile)).toEqual({ aspectRatio: 2 / 3 });
    // A component class is not a Tailwind utility, unless the app's sheets import Tailwind.
    expect(isComponentClass("tile")).toBe(true);
    resetCss();
    // ::placeholder and the scrollbar parts style the element; thumb hover and the track are dropped.
    const warnings: string[] = [];
    registerCss(parseCss(`
      .field::placeholder { color: #888 }
      .list::-webkit-scrollbar { width: 5px }
      .list::-webkit-scrollbar-thumb { background: rgba(255, 255, 255, 0.12); border-radius: 9px }
      .list::-webkit-scrollbar-thumb:hover { background: red }
      .list::-webkit-scrollbar-track { background: transparent }
      .bare::-webkit-scrollbar { display: none }
      .anim { opacity: 1 }
      @media (prefers-reduced-motion: reduce) { .anim { opacity: 0.5 } }
      @media (display-mode: fullscreen) { .anim { color: red } }
    `, message => warnings.push(message)));
    expect(warnings).toEqual([]);
    const field = document.createElement("input"); field.className = "field";
    expect(styleOf(field)).toEqual({ placeholderColor: "#888" });
    const list = document.createElement("div"); list.className = "list";
    expect(styleOf(list)).toEqual({ scrollbarWidth: "thin", scrollbarColor: "rgba(255, 255, 255, 0.12)" });
    const bare = document.createElement("div"); bare.className = "bare";
    expect(styleOf(bare)).toEqual({ scrollbarWidth: "none" });
    const anim = document.createElement("div"); anim.className = "anim";
    expect(styleOf(anim)).toEqual({ opacity: 1 });
    windowInstance._fullscreen = true;
    expect(styleOf(anim)).toEqual({ opacity: 1, color: "red" });
    windowInstance._fullscreen = false;
    resetCss();
    registerCss(parseCss(`@import "tailwindcss";\n.tile { opacity: 1 }`));
    registerCss(parseCss(`@import "tailwindcss";\n.bg-linear-to-t { opacity: 1 }`));
    expect(isComponentClass("tile")).toBe(false);
    resetCss();
  });
});

test("prefers-color-scheme, prefers-contrast and forced-colors follow the system's look, and matchMedia reports their changes", () => {
  const desktop = { fontScale: 1, reducedMotion: false, pointer: "fine" as const };
  const palette = {
    canvas: "#000000", canvasText: "#ffffff", highlight: "#1aebff", highlightText: "#000000",
    buttonFace: "#000000", buttonText: "#ffffff", grayText: "#3ff23f", linkText: "#ffff00",
  };
  setSystemAppearanceSource(() => ({ colorScheme: "light" }));
  try {
    registerCss(parseCss(`
      .card { color: black }
      @media (prefers-color-scheme: dark) { .card { color: white } }
      @media (prefers-contrast: more) { .card { opacity: 0.9 } }
      @media (forced-colors: active) { .card { border-color: CanvasText } }
    `));
    const card = document.createElement("div"); card.className = "card";
    expect(styleOf(card)).toEqual({ color: "black" });
    const dark = windowInstance.matchMedia("(prefers-color-scheme: dark)");
    const forced = windowInstance.matchMedia("(forced-colors: active)");
    const changes: string[] = [];
    dark.addEventListener("change", (event: { matches: boolean }) => changes.push(`dark ${event.matches}`));
    forced.addEventListener("change", (event: { matches: boolean }) => changes.push(`forced ${event.matches}`));
    expect(dark.matches || forced.matches).toBe(false);

    setSystemAppearance({ colorScheme: "dark" });
    emitSystemAppearance(error => { throw error; });
    setEnvironment({ ...desktop, highContrast: true, forcedColors: palette });
    emitSystemAppearance(error => { throw error; });
    expect(styleOf(card)).toEqual({ color: "white", opacity: 0.9, borderColor: "CanvasText" });
    expect(changes).toEqual(["dark true", "forced true"]);
    expect(windowInstance.matchMedia("(prefers-contrast: more)").matches).toBe(true);
  } finally {
    setSystemAppearanceSource(undefined);
    setEnvironment(desktop);
    resetCss();
  }
});

test("matchMedia matches no contrast or forced-colors value css.ts would not, and stops following the system with its last listener", () => {
  const desktop = { fontScale: 1, reducedMotion: false, pointer: "fine" as const };
  setSystemAppearanceSource(() => ({ colorScheme: "light" }));
  try {
    for (const query of ["(prefers-contrast: less)", "(prefers-contrast: custom)", "(forced-colors: bogus)"]) {
      expect(windowInstance.matchMedia(query).matches).toBe(false);
    }
    expect(windowInstance.matchMedia("(prefers-contrast: no-preference)").matches).toBe(true);
    expect(windowInstance.matchMedia("(forced-colors: none)").matches).toBe(true);

    const window = new TWindow();
    let widthReads = 0;
    Object.defineProperty(window, "innerWidth", { get: () => { widthReads++; return 1120; } });
    const list = window.matchMedia("(min-width: 100px) and (prefers-contrast: more)");
    const changes: boolean[] = [];
    const listener = (event: { matches: boolean }) => changes.push(event.matches);
    list.addEventListener("change", listener);
    setEnvironment({ ...desktop, highContrast: true });
    emitSystemAppearance(error => { throw error; });
    expect(changes).toEqual([true]);

    list.removeEventListener("change", listener);
    widthReads = 0;
    setEnvironment(desktop);
    emitSystemAppearance(error => { throw error; });
    expect(widthReads).toBe(0);
    expect(list.matches).toBe(false);
  } finally {
    setSystemAppearanceSource(undefined);
    setEnvironment(desktop);
  }
});

test("a keyframe a @keyframes rule leaves out is implicit: the neutral value, so a to-only spinner turns", () => {
  const spin = keyframesOf([{ offset: 1, transform: "rotate(360deg)" }]);
  expect(spin.map(frame => frame.offset)).toEqual([0, 1]);
  expect(interpolateFrames(spin, 0.25)).toEqual({ transform: "rotate(90deg)" });
  // from-only: ends at the element's own value when it has one, else the neutral one.
  expect(keyframesOf([{ offset: 0, opacity: 0 }]).at(-1)!.values).toEqual({ opacity: "1" });
  expect(keyframesOf([{ offset: 0, opacity: 0 }], () => "0.5").at(-1)!.values).toEqual({ opacity: "0.5" });
  expect(keyframesOf([{ offset: 1, transform: "translate(50%, -50%) scale(0.5)" }])[0]!.values.transform).toBe("translate(0%, 0%) scale(1)");
});
