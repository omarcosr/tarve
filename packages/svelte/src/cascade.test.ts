import { afterEach, describe, expect, test } from "bun:test";
import { elementStyle, generatedContent, parseCss, registerCss, resetCss, resizeRestyles } from "./css";
import { documentInstance as document, windowInstance, type TElement } from "./dom";
import { mediaHolds, parseMedia } from "./media";
import { setEnvironment } from "../../core/src/viewport";

const styleOf = (element: TElement) => elementStyle(element, (element.getAttribute("class") ?? "").split(/\s+/).filter(Boolean));
const make = (className: string, parent?: TElement, tag = "div") => {
  const element = document.createElement(tag);
  element.setAttribute("class", className);
  parent?.appendChild(element);
  return element;
};
const warnings: string[] = [];
const sheet = (css: string) => registerCss(parseCss(css, message => warnings.push(message)));

afterEach(() => {
  resetCss();
  warnings.length = 0;
  windowInstance.innerWidth = 1120;
  windowInstance.innerHeight = 820;
});

describe("a later rule builds on an earlier one", () => {
  test("one side of a box keeps the others", () => {
    sheet(".a { margin: 10px; padding: 10px 5px; border: 1px solid red } .b { margin-top: 0; padding-left: 0; border-bottom: 3px solid blue }");
    expect(styleOf(make("a b"))).toEqual({
      margin: { top: 0, right: 10, bottom: 10, left: 10 }, padding: { top: 10, right: 5, bottom: 10, left: 0 },
      borderStyle: "solid", borderWidth: { top: 1, right: 1, bottom: 3, left: 1 }, borderColor: "red", borderColors: { top: "red", right: "red", bottom: "blue", left: "red" },
    });
  });

  test("inline styles too", () => {
    sheet(".a { margin: 10px }");
    const element = make("a");
    element.style.cssText = "margin-top: 3px";
    expect(styleOf(element)).toEqual({ margin: { top: 3, right: 10, bottom: 10, left: 10 } });
  });

  test("the rule itself is not changed for the elements it styles alone", () => {
    sheet(".a { margin: 10px; border: 1px solid red } .b { margin-top: 0; border-top-color: blue }");
    styleOf(make("a b"));
    expect(styleOf(make("a"))).toEqual({ margin: 10, borderWidth: 1, borderStyle: "solid", borderColor: "red" });
  });

  test("background-color goes over an earlier background colour and under its gradient", () => {
    sheet(".red { background: red } .grad { background: linear-gradient(red, blue) } .image { background-image: linear-gradient(red, blue) } .blue { background-color: blue } .green { background: green }");
    expect(styleOf(make("red blue"))).toEqual({ backgroundColor: "blue" });
    expect(styleOf(make("grad blue"))).toEqual({ background: "linear-gradient(red, blue)", backgroundColor: "blue" });
    expect(styleOf(make("image blue green"))).toEqual({ background: "green" });
  });

  test("a hovered side's colour keeps the other sides'", () => {
    sheet(".a { border: 1px solid red } .a:hover { border-top-color: blue }");
    expect(styleOf(make("a"))!.hover).toEqual({ borderColors: { top: "blue", right: "red", bottom: "red", left: "red" } });
  });
});

describe("states take their place in the cascade", () => {
  test("an inline declaration, or a stronger rule, wins over a hover rule", () => {
    sheet(".a { color: red } .a:hover { color: blue; opacity: 0.5; margin-top: 4px } #id { color: green } .b:hover { color: blue !important }");
    const element = make("a");
    expect(styleOf(element)).toEqual({ color: "red", hover: { color: "blue", opacity: 0.5, margin: { top: 4 } } });
    element.style.cssText = "opacity: 1; margin: 1px 2px";
    expect(styleOf(element)).toEqual({ color: "red", opacity: 1, margin: { top: 1, right: 2, bottom: 1, left: 2 }, hover: { color: "blue" } });
    element.style.cssText = "margin-left: 9px";
    expect(styleOf(element)!.hover).toEqual({ color: "blue", opacity: 0.5, margin: { top: 4, left: 9 } });
    const strong = make("a");
    strong.setAttribute("id", "id");
    expect(styleOf(strong)!.hover).toEqual({ opacity: 0.5, margin: { top: 4 } });
    const important = make("b");
    important.style.cssText = "color: black";
    expect(styleOf(important)).toEqual({ color: "black", hover: { color: "blue" } });
    important.style.cssText = "color: black !important";
    expect(styleOf(important)).toEqual({ color: "black" });
  });

  test("a state keeps the other sides, and its em is of the font size it sets", () => {
    sheet(".a { margin: 10px; padding: 1em; font-size: 10px } .a:hover { margin-top: 0; font-size: 20px }");
    expect(styleOf(make("a"))).toEqual({ margin: 10, padding: 10, fontSize: 10, hover: { margin: { top: 0, right: 10, bottom: 10, left: 10 }, fontSize: 20, padding: 20 } });
  });

  test(":not(:hover) applies until the element is hovered", () => {
    sheet(".a { opacity: 1; color: red } .a:not(:hover) { opacity: 0.5; color: red } .b:not(:hover, :focus) { order: 2; color: blue }");
    expect(styleOf(make("a"))).toEqual({ opacity: 0.5, color: "red", hover: { opacity: 1 } });
    const back = { order: 0, color: "inherit" };
    expect(styleOf(make("b"))).toEqual({ order: 2, color: "blue", hover: back, focus: back });
  });

  test("a state that makes the element static, or takes it out of the flow, moves its offsets", () => {
    sheet(".skip { position: absolute; left: -9999px; top: calc(100% + 4px); margin: 2px } .skip:focus { position: static } .pin { position: static; top: 5px } .pin:hover { position: absolute }");
    expect(styleOf(make("skip"))).toMatchObject({ position: "absolute", left: -9999, focus: { position: "relative", top: "auto", left: "auto", margin: 2 } });
    sheet(".out { position: absolute; margin: 0 } .out:hover { position: static }");
    expect(styleOf(make("out"))).toEqual({ position: "absolute", margin: 0, hover: { position: "relative" } });
    expect(styleOf(make("pin"))).toEqual({ hover: { position: "absolute", top: 5 } });
  });
});

test("a shorthand resets the longhands before it", () => {
  sheet(`.a { row-gap: 2px; flex-grow: 2; overflow-x: auto; font-weight: 700; line-height: 2 }
    .b { gap: 9px; flex: none; overflow: hidden; font: 12px serif }`);
  expect(styleOf(make("a b"))).toEqual({ gap: 9, flex: "none", overflow: "hidden", fontSize: 12, fontFamily: "serif", fontWeight: 400, fontStyle: "normal" });
});

test("offsets do not move an element the whole cascade leaves static, and are there for the one it positions", () => {
  sheet(".menu { position: absolute; top: calc(100% + 4px); left: 8px; margin: 2px } .flat { position: static } .placed { position: absolute }");
  expect(styleOf(make("menu flat"))).toEqual({ margin: 2 });
  expect(styleOf(make("menu flat placed"))).toEqual({ position: "absolute", top: "100%", left: 8, margin: { top: 6, right: 2, bottom: 2, left: 2 } });
  const inline = make("menu");
  inline.style.cssText = "position: static";
  expect(styleOf(inline)).toEqual({ margin: 2 });
});

describe("em and rem", () => {
  test("em is of the element's own font size, and in font-size of the inherited one", () => {
    sheet(".p { font-size: 20px } .c { padding: 1em } .d { padding: 1em; font-size: 2em } .e { font-size: 50% } .size { font-size: 10px }");
    const parent = make("p");
    expect(styleOf(make("c", parent))).toEqual({ padding: 20 });
    expect(styleOf(make("d", parent))).toEqual({ fontSize: 40, padding: 40 });
    expect(styleOf(make("e", parent))).toEqual({ fontSize: 10 });
    expect(styleOf(make("c size", parent))).toEqual({ padding: 10, fontSize: 10 });
    expect(styleOf(make("c", make("e", parent)))).toEqual({ padding: 10 });
    expect(styleOf(make("c"))).toEqual({ padding: 16 });
    const inline = make("c", parent);
    inline.style.cssText = "font-size: 30px; margin: 2em";
    expect(styleOf(inline)).toEqual({ padding: 30, fontSize: 30, margin: 60 });
  });

  test("elements of one class under different font sizes do not share a style", () => {
    sheet(".p { font-size: 20px } .q { font-size: 30px } .c { padding: 1em }");
    const [p, q] = [make("c", make("p")), make("c", make("q"))];
    expect([styleOf(p), styleOf(q), styleOf(p)]).toEqual([{ padding: 20 }, { padding: 30 }, { padding: 20 }]);
  });

  test("a heading's own font size is of the inherited one, its other lengths of the size it is drawn at", () => {
    sheet(".p { font-size: 20px } .full { font-size: 100% } .big { font-size: 1.5em } .pad { padding: 1em }");
    expect(styleOf(make("full", undefined, "h1"))).toEqual({ fontSize: 16 });
    expect(styleOf(make("big", make("p"), "h2"))).toEqual({ fontSize: 30 });
    expect(styleOf(make("full", make("p")))).toEqual({ fontSize: 20 });
    expect(styleOf(make("pad", undefined, "h1"))).toEqual({ padding: 32 });
    expect(styleOf(make("pad"))).toEqual({ padding: 16 });
  });

  test("the root's strongest font-size rule is rem, wherever it stands", () => {
    sheet(":root { font-size: 20px } html { font-size: 10px } .a { padding: 1rem }");
    expect(styleOf(make("a", make("")))).toEqual({ padding: 20 });
  });

  test("a font size a script sets on the root reaches rem and em", () => {
    sheet(".a { padding: 2rem } .b { margin: 1em }");
    const [a, b] = [make("a", document.body), make("b", document.body)];
    const root = document.documentElement;
    expect([styleOf(a), styleOf(b)]).toEqual([{ padding: 32 }, { margin: 16 }]);
    try {
      const versions = [a._attrVersion, b._attrVersion];
      root.style.setProperty("font-size", "20px");
      expect([styleOf(a), styleOf(b)]).toEqual([{ padding: 40 }, { margin: 20 }]);
      expect([a._attrVersion > versions[0]!, b._attrVersion > versions[1]!]).toEqual([true, true]);
    } finally {
      root.removeAttribute("style");
      a.remove(); b.remove();
    }
  });

  test("rem follows the root's font size, whichever sheet comes first", () => {
    sheet(".a { padding: 2rem }");
    const element = make("a");
    expect(styleOf(element)).toEqual({ padding: 32 });
    sheet("html { font-size: 62.5% }");
    expect(styleOf(element)).toEqual({ padding: 20 });
  });

  test("a root font size under @media applies while it holds", () => {
    sheet(".a { padding: 1rem } @media (min-width: 1000px) { :root { font-size: 125% } }");
    const element = make("a", make(""));
    expect(styleOf(element)).toEqual({ padding: 20 });
    windowInstance.innerWidth = 900;
    expect(styleOf(element)).toEqual({ padding: 16 });
  });
});

describe("nesting", () => {
  test("nested rules, & anywhere, relative selectors and nested @media", () => {
    sheet(`.card { color: red;
      &:hover { color: blue }
      .title { opacity: 0.5 }
      > .icon { opacity: 0.6 }
      &.big { gap: 4px }
      .dark & { gap: 9px }
      @media (max-width: 600px) { gap: 1px; .title { opacity: 0.1 } }
      padding: 3px;
    }`);
    const card = make("card");
    expect(styleOf(card)).toEqual({ color: "red", padding: 3, hover: { color: "blue" } });
    expect(styleOf(make("title", make("", card)))).toEqual({ opacity: 0.5 });
    expect(styleOf(make("icon", card))).toEqual({ opacity: 0.6 });
    expect(styleOf(make("icon", make("", card)))).toBeUndefined();
    expect(styleOf(make("card big"))!.gap).toBe(4);
    expect(styleOf(make("card", make("dark")))!.gap).toBe(9);
    expect(warnings).toEqual([]);
    windowInstance.innerWidth = 500;
    expect(styleOf(make("card"))!.gap).toBe(1);
    expect(styleOf(make("title", make("card")))).toEqual({ opacity: 0.1 });
  });

  test("a list of parents, and & as the end of a complex one", () => {
    sheet(".a, .b { & + & { gap: 2px } } .x .y { .z & { gap: 3px } } p { .q& { gap: 4px } }");
    const row = make("");
    const [, second] = [make("a", row), make("b", row)];
    expect(styleOf(second)).toEqual({ gap: 2 });
    // `.z :is(.x .y)`: .z need not be above .x.
    expect(styleOf(make("y", make("z", make("x"))))).toEqual({ gap: 3 });
    expect(styleOf(make("q", undefined, "p"))).toEqual({ gap: 4 });
  });

  test("& of a list weighs as its most specific selector", () => {
    sheet(".a, #b { &.on { color: red } } .a.on.c { color: blue }");
    expect(styleOf(make("a on c"))).toEqual({ color: "red" });
  });

  test("braces and semicolons in strings and custom properties are text", () => {
    sheet(`.a { --x: { a: b; c: d }; background-image: url("data:image/svg+xml;utf8,<svg>{}</svg>"); opacity: 0.5 } .b { opacity: 0.6 }`);
    expect(styleOf(make("a"))).toEqual({ backgroundImage: 'url("data:image/svg+xml;utf8,<svg>{}</svg>")', opacity: 0.5 });
    expect(styleOf(make("b"))).toEqual({ opacity: 0.6 });
  });

  test("@scope", () => {
    sheet(".card { gap: 2px } @scope (.card) { img { opacity: 0.5 } :scope { gap: 1px } }");
    const card = make("card");
    expect(styleOf(card)).toEqual({ gap: 1 });
    expect(styleOf(make("", card, "img"))).toEqual({ opacity: 0.5 });
    expect(styleOf(make("", undefined, "img"))).toBeUndefined();
  });
});

describe("!important and layers", () => {
  test("!important wins over specificity and inline styles, property by property", () => {
    sheet("#id.a { color: red; opacity: 0.5 } .a { color: blue !important; margin-top: 0 !important; opacity: 0.1 } .a:hover { color: green !important }");
    const element = make("a");
    element.setAttribute("id", "id");
    element.style.cssText = "color: pink; margin: 10px";
    expect(styleOf(element)).toEqual({ color: "blue", opacity: 0.5, margin: { top: 0, right: 10, bottom: 10, left: 10 }, hover: { color: "green" } });
  });

  test("an inline !important wins over the sheets'", () => {
    sheet(".a { color: blue !important; opacity: 0.5 !important }");
    const element = make("a");
    element.style.cssText = "color: pink ! important; opacity: 0.2";
    expect(styleOf(element)).toEqual({ color: "pink", opacity: 0.5 });
    element.style.setProperty("color", "pink");
    element.style.setProperty("opacity", "0.3", "important");
    expect(styleOf(element)).toEqual({ color: "blue", opacity: 0.3 });
    expect(element.style.cssText).toBe("color: pink; opacity: 0.3 !important;");
  });

  test("layers order rules before specificity; outside any wins; important reverses it", () => {
    sheet(`@layer base, theme;
      @layer theme { .a { gap: 2px; opacity: 0.2 !important } }
      @layer base { #id { gap: 1px; padding: 1px; opacity: 0.1 !important } @layer inner { #id.a { padding: 9px } } }
      .a { row-gap: 5px; }
      @layer theme { #id { row-gap: 6px } }`);
    const element = make("a");
    element.setAttribute("id", "id");
    expect(styleOf(element)).toEqual({ gap: 2, padding: 1, rowGap: 5, opacity: 0.1 });
    expect(warnings).toEqual([]);
  });

  test("the order of layers holds across sheets", () => {
    sheet("@layer one, two;");
    sheet("@layer two { .a { gap: 2px } }");
    sheet("@layer one { .a { gap: 1px } }");
    expect(styleOf(make("a"))).toEqual({ gap: 2 });
  });
});

test("unnamed layers of two sheets are two layers", () => {
  sheet("@layer { .x { color: red } }");
  sheet("@layer base { .x { color: green } } @layer { .x { color: blue } }");
  expect(styleOf(make("x"))).toEqual({ color: "blue" });
});

describe("custom properties", () => {
  test("their names are case-sensitive", () => {
    sheet(".a { --MyColor: red; --mycolor: blue; color: var(--MyColor) }");
    expect(styleOf(make("a"))).toEqual({ color: "red" });
  });

  test("one set inline restyles what reads it below, and nothing else", () => {
    sheet(".p { color: var(--tint, black); } .plain { color: green }");
    const top = make(""), middle = make("", top), reader = make("p", middle), plain = make("plain", middle);
    expect(styleOf(reader)).toEqual({ color: "black" });
    styleOf(plain);
    const versions = [reader._attrVersion, plain._attrVersion];
    top.style.setProperty("--tint", "red");
    expect(styleOf(reader)).toEqual({ color: "red" });
    expect([reader._attrVersion > versions[0]!, plain._attrVersion]).toEqual([true, versions[1]]);
  });

  test("one that gives the root its font size reaches rem and em", () => {
    sheet("html { font-size: var(--rfs, 16px) } .a { padding: 1rem } .c { margin: 1em }");
    const [a, c] = [make("a", document.body), make("c", document.body)];
    const root = document.documentElement;
    try {
      expect([styleOf(a), styleOf(c)]).toEqual([{ padding: 16 }, { margin: 16 }]);
      root.style.setProperty("--rfs", "20px");
      expect([styleOf(a), styleOf(c)]).toEqual([{ padding: 20 }, { margin: 20 }]);
      const version = a._attrVersion;
      root.style.setProperty("--other", "1");
      expect(a._attrVersion).toBe(version);
    } finally {
      root.removeAttribute("style");
      a.remove(); c.remove();
    }
  });

  test("one that generated content or a :has() rule uses restyles what reads it", () => {
    sheet(".x::before { content: '*'; color: var(--c, red) } .form:has(.on) { --accent: red } .y { color: var(--accent, blue) }");
    const top = make(""), x = make("x", top), form = make("form", top), y = make("y", make("", form)), control = make("", form);
    generatedContent(x);
    expect(styleOf(y)).toEqual({ color: "blue" });
    const version = x._attrVersion;
    top.style.setProperty("--c", "blue");
    expect(x._attrVersion).toBeGreaterThan(version);
    const other = make("y", make("form", top));
    styleOf(other);
    const untouched = other._attrVersion;
    control.setAttribute("class", "on");
    expect(styleOf(y)).toEqual({ color: "red" });
    // The class changed under another form.
    expect(other._attrVersion).toBe(untouched);
  });

  test("one that does not inherit is the initial value below", () => {
    sheet("@property --x { syntax: '<length>'; inherits: false; initial-value: 0px } .p { --x: 10px } .c { padding: var(--x) }");
    const parent = make("p c");
    expect(styleOf(parent)).toEqual({ padding: 10 });
    expect(styleOf(make("c", parent))).toEqual({ padding: 0 });
  });
});

describe("@supports and @property", () => {
  test("@supports keeps the rules Tarve has a form for", () => {
    sheet(`
      @supports (display: grid) { .a { gap: 1px } }
      @supports not (display: grid) { .a { gap: 2px } }
      @supports (mix-blend-mode: multiply) { .a { padding: 3px } }
      @supports (color: oklch(50% 0.1 20)) and (not (color: nonsense(1))) { .a { margin: 4px } }
      @supports (mask-composite: add) or (backdrop-filter: blur(1px)) { .a { opacity: 0.5 } }
      @supports selector(:has(a)) { .a { row-gap: 6px } }
      @supports selector(::nothing) { .a { column-gap: 7px } }`);
    expect(styleOf(make("a"))).toEqual({ gap: 1, margin: 4, opacity: 0.5, rowGap: 6 });
  });

  test("@property gives a custom property its initial value", () => {
    sheet("@property --size { syntax: '<length>'; inherits: true; initial-value: 4px } .a { gap: var(--size) } .b { --size: 9px }");
    expect(styleOf(make("a"))).toEqual({ gap: 4 });
    expect(styleOf(make("a", make("b")))).toEqual({ gap: 9 });
  });
});

describe("@media", () => {
  const holds = (query: string) => mediaHolds(parseMedia(query));

  test("lists, not, or, ranges and units", () => {
    windowInstance.innerWidth = 800;
    windowInstance.innerHeight = 600;
    for (const query of ["print, (min-width: 800px)", "not print", "not all and (max-width: 700px)", "not (max-width: 700px)", "(max-width: 10px) or (height: 600px)", "(width >= 800px)", "(700px < width <= 50em)",
      "(600px <= height)", "screen and (min-aspect-ratio: 4/3)", "(orientation: landscape)", "((min-width: 1px) and (not (print-colors: x))), all", "(color)", "(width)", "only screen", ""]) expect([query, holds(query)]).toEqual([query, true]);
    for (const query of ["print", "(width > 800px)", "(width < 50em)", "(min-width: 801px), print", "(aspect-ratio > 4/3)", "(orientation: portrait)", "(monochrome)", "(grid)", "not screen", "(max-width: 700px) and (color)"]) expect([query, holds(query)]).toEqual([query, false]);
  });

  test("what it does not know never holds, negated or not, and does not take the rest of a list with it", () => {
    for (const query of ["(moon: full)", "not (moon: full)", "(min-width: 1px) and (moon: full)", "(min-width: 1wat)", "not screen and (moon: full)"]) {
      expect([query, holds(query), parseMedia(query).known]).toEqual([query, false, false]);
    }
    expect(holds("(moon: full), (min-width: 1px)")).toBe(true);
  });

  test("hover and pointer follow the pointing device, reduced motion the system", () => {
    expect([holds("(hover: hover)"), holds("(any-pointer: fine)"), holds("(hover: none)"), holds("(prefers-reduced-motion)")]).toEqual([true, true, false, false]);
    setEnvironment({ fontScale: 1, reducedMotion: true, pointer: "coarse" });
    try {
      expect([holds("(hover: hover)"), holds("(pointer: coarse)"), holds("(hover)"), holds("(prefers-reduced-motion)")]).toEqual([false, true, false, true]);
      expect(windowInstance.matchMedia("(prefers-reduced-motion: reduce)").matches).toBe(true);
    } finally {
      setEnvironment({ fontScale: 1, reducedMotion: false, pointer: "fine" });
    }
  });

  test("nested conditions all have to hold", () => {
    sheet("@media print, (min-width: 500px) { @media (height > 700px), (height < 100px) { .a { gap: 1px } } }");
    const element = make("a");
    expect(styleOf(element)).toEqual({ gap: 1 });
    windowInstance.innerHeight = 700;
    expect(styleOf(element)).toBeUndefined();
    windowInstance.innerHeight = 50;
    expect(styleOf(element)).toEqual({ gap: 1 });
    windowInstance.innerWidth = 499;
    expect(styleOf(element)).toBeUndefined();
  });

  test("a resize restyles where an answer changes, and only there", () => {
    sheet("@media (width > 600px) { .a { gap: 1px } } @media (orientation: portrait) { .a { gap: 2px } }");
    const from = { width: 900, height: 500 };
    expect(resizeRestyles(from, { width: 800, height: 500 })).toBe(false);
    expect(resizeRestyles(from, { width: 600, height: 500 })).toBe(true);
    expect(resizeRestyles(from, { width: 900, height: 950 })).toBe(true);
  });
});
