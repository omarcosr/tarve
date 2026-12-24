import { describe, expect, test } from "bun:test";
import { Window } from "@tarve/core";
import { jsx } from "@tarve/core/jsx-runtime";
import { compileTree } from "../../core/src/reconciler";
import { easing, interpolateFrames, keyframesOf } from "./dom-animation";
import { cssStyle, elementStyle, parseCss, registerCss, resetCss } from "./css";
import { declarationList, documentInstance as document, type TElement } from "./dom";
import { build } from "./render";

const context = { width: 1000, height: 800, fontSize: 16 };
const boxed = { ...context, box: { width: 100, height: 100 } };
/** `later` over the style `earlier` gave, as a later rule applies over an earlier one. */
const over = (earlier: string, later: string, at = context) => cssStyle(later, at, undefined, cssStyle(earlier, at));
const closeTo = (actual: unknown, expected: number[]) => {
  expect((actual as number[]).length).toBe(expected.length);
  expected.forEach((value, index) => expect((actual as number[])[index]!).toBeCloseTo(value, 9));
};

/** The native nodes an element tree compiles to, by id. */
function compiled(html: string): Map<string, { kind: string; style: Record<string, unknown>; scrollOrientation?: string }> {
  const root = document.createElement("div");
  root.innerHTML = html;
  document.body.appendChild(root);
  try {
    return compileTree(jsx(Window, { title: "css", children: build(root as TElement) })).nodes as never;
  } finally {
    root.remove();
  }
}

describe("border corners and sides", () => {
  test("each corner takes its own radius; an elliptical one is the circle inside its curve", () => {
    expect(cssStyle("border-radius: 6px; border-top-left-radius: 0; border-bottom-right-radius: 1rem")).toEqual({ radius: { topLeft: 0, topRight: 6, bottomRight: 16, bottomLeft: 6 } });
    expect(cssStyle("border-radius: 10px / 20px")).toEqual({ radius: 10 });
    // Horizontal radii 10 20 10 20, vertical 5 30 5 30: the smaller of each corner's pair.
    expect(cssStyle("border-radius: 10px 20px / 5px 30px")).toEqual({ radius: { topLeft: 5, topRight: 20, bottomRight: 5, bottomLeft: 20 } });
    expect(cssStyle("border-top-right-radius: 4px 2px")).toEqual({ radius: { topRight: 2 } });
    expect(over("border-radius: 8px", "border-top-left-radius: 50%")).toEqual({ radius: { topLeft: "50%", topRight: 8, bottomRight: 8, bottomLeft: 8 } });
  });

  test("a side's width and style, several styles at once, and a side with none", () => {
    expect(cssStyle("border-top-width: 2px; border-left-width: 0.25rem")).toEqual({ borderWidth: { top: 2, left: 4 } });
    expect(cssStyle("border-width: 1px 2px 3px")).toEqual({ borderWidth: { top: 1, right: 2, bottom: 3, left: 2 } });
    // `none` (and `hidden`) leave a side with no border width; Tarve draws one style round the box.
    expect(cssStyle("border: 1px solid red; border-style: dashed none")).toEqual({ borderWidth: { top: 1, right: 0, bottom: 1, left: 0 }, borderStyle: "dashed", borderColor: "red" });
    expect(cssStyle("border: 2px solid red; border-left-style: hidden").borderWidth).toEqual({ top: 2, right: 2, bottom: 2, left: 0 });
    expect(over("border: 1px solid red", "border-right: none")).toEqual({ borderWidth: { top: 1, right: 0, bottom: 1, left: 1 }, borderStyle: "solid", borderColor: "red" });
  });
});

describe("translate, rotate, scale and transform-origin", () => {
  test("the properties alone, and over `transform` in CSS's order: translate, rotate, scale, transform", () => {
    expect(cssStyle("translate: 10px 20%; rotate: 45deg; scale: 2")).toEqual({ transform: { x: 10, yPercent: 20, rotate: 45, scale: 2 } });
    expect(cssStyle("rotate: z 0.25turn; scale: 150% 50%")).toEqual({ transform: { rotate: 90, scaleX: 1.5, scaleY: 0.5 } });
    expect(cssStyle("translate: 10px; transform: rotate(10deg)")).toEqual({ transform: { x: 10, rotate: 10 } });
    // From different rules: the transform of one, the properties of another.
    expect(over("transform: rotate(10deg)", "scale: 2")).toEqual({ transform: { rotate: 10, scale: 2 } });
    expect(over("translate: 10px", "transform: translateX(5px) scale(2)")).toEqual({ transform: { x: 15, scale: 2 } });
    // `rotate` before a translating transform turns the move too: a point at the box's top left
    // goes to (100, 10) when it turns 90° about the centre of a 100px box after moving 10px right.
    const turned = cssStyle("rotate: 90deg; transform: translateX(10px)", boxed);
    expect(turned.transform).toBeUndefined();
    closeTo(turned.transformMatrix, [0, 1, -1, 0, 100, 10]);
    // A 3D turn has no Tarve equivalent: ignored.
    expect(cssStyle("rotate: x 45deg")).toEqual({});
  });

  test("transform-origin: keywords and percentages of the box, lengths once its size is known", () => {
    expect(cssStyle("transform-origin: top left; rotate: 90deg")).toEqual({ transform: { rotate: 90, originX: 0, originY: 0 } });
    expect(over("transform-origin: right 10px", "transform: scale(2)", boxed)).toEqual({ transform: { scale: 2, originX: 1, originY: 0.1 } });
    // Without the box a length has no fraction: the box turns about its centre, as before.
    expect(cssStyle("transform-origin: 10px 10px; rotate: 90deg")).toEqual({ transform: { rotate: 90 } });
    // A transform list out of Tarve's order turns about the origin too: scale(2) translateX(10px) from 0 0.
    closeTo(cssStyle("transform-origin: 0 0; transform: scale(2) translateX(10px)", boxed).transformMatrix, [2, 0, 0, 2, 20, 0]);
  });

  test("they animate and transition as the transform", () => {
    expect(interpolateFrames(keyframesOf([{ offset: 1, rotate: "360deg" }]), 0.25)).toEqual({ rotate: "90deg" });
    expect(keyframesOf([{ offset: 1, scale: "2" }])[0]!.values).toEqual({ scale: "1" });
    expect(keyframesOf([{ offset: 0, translate: "10px 50%" }]).at(-1)!.values).toEqual({ translate: "0px 0%" });
    expect(cssStyle("rotate: 90deg; scale: 1.5")).toEqual(cssStyle("transform: rotate(90deg) scale(1.5)"));
    expect(cssStyle("transition: translate 0.3s ease-out").transition).toEqual({ transform: { duration: 300, easing: "easeOut" } });
  });
});

describe("transition and animation longhands", () => {
  test("lists cycle to the length of transition-property, and a later rule changes one longhand", () => {
    expect(cssStyle("transition-property: opacity, transform, color; transition-duration: 1s, 2s; transition-delay: 50ms; transition-timing-function: ease-in").transition).toEqual({
      opacity: { duration: 1000, delay: 50, easing: "easeIn" }, transform: { duration: 2000, delay: 50, easing: "easeIn" }, foreground: { duration: 1000, delay: 50, easing: "easeIn" },
    });
    expect(over("transition: opacity 1s ease-in", "transition-duration: 2s").transition).toEqual({ opacity: { duration: 2000, easing: "easeIn" } });
    expect(over("transition: opacity 1s", "transition: none").transition).toBeUndefined();
    // Native times transitions by a curve or steps: `linear()` keeps the transition, at its default curve.
    expect(cssStyle("transition: opacity 1s linear(0, 0.25, 1)").transition).toEqual({ opacity: { duration: 1000 } });
  });

  test("longhands of rules that make no transition alone still make one together", () => {
    resetCss();
    registerCss(parseCss(".fade { transition-property: opacity; transition-timing-function: ease-in } .slow { transition-duration: 1s } .off { transition: none } .on { transition-duration: 2s }"));
    const element = document.createElement("div");
    element.className = "fade slow";
    expect(elementStyle(element, ["fade", "slow"])?.transition).toEqual({ opacity: { duration: 1000, easing: "easeIn" } });
    // After `transition: none` the property is `none`: a duration alone transitions nothing.
    element.className = "off on";
    expect(elementStyle(element, ["off", "on"])?.transition).toBeUndefined();
    resetCss();
  });

  test("an element's first animation takes each longhand's first value; linear() eases through its points", () => {
    expect(cssStyle("animation-name: spin, fade; animation-duration: 1s, 2s; animation-timing-function: cubic-bezier(0, 0, 1, 1), ease")).toEqual({
      animationName: "spin", animationDuration: "1s", animationTimingFunction: "cubic-bezier(0, 0, 1, 1)",
    });
    expect(over("animation-duration: 3s", "animation: spin 1s").animationDuration).toBeUndefined();
    // Points (0, 0), (0.75, 0.25), (1, 1).
    const curve = easing("linear(0, 0.25 75%, 1)");
    expect(curve(0.375)).toBeCloseTo(0.125, 9);
    expect(curve(0.875)).toBeCloseTo(0.625, 9);
    expect(curve(1)).toBe(1);
  });
});

describe("math and units", () => {
  test("a percentage with px limits is one under min- and max-, beside the element's own", () => {
    expect(cssStyle("width: clamp(200px, 50%, 50rem)")).toEqual({ width: "50%", minWidth: 200, maxWidth: 800 });
    expect(cssStyle("max-width: 300px; width: min(100% - 2rem, 600px)")).toEqual({ maxWidth: 300 });
    expect(cssStyle("height: max(50%, 10rem)")).toEqual({ height: "50%", minHeight: 160 });
  });

  test("math the box cannot resolve leaves the earlier declaration", () => {
    expect(cssStyle("max-width: 9px; max-width: min(100% - 2wat, 6px)")).toEqual({ maxWidth: 9 });
  });

  test("an offset mixing a percentage with a length is the percentage, moved by that side's margin", () => {
    expect(cssStyle("margin: 4px 6px; top: calc(100% + 0.5rem); left: calc(50% - 10px)")).toEqual({ top: "100%", left: "50%", margin: { top: 12, right: 6, bottom: 4, left: -4 } });
  });

  test("a later offset or margin replaces its own part of the two alone", () => {
    const menu = "position: absolute; top: calc(100% + 4px); margin: 2px";
    expect(over(menu, "top: calc(100% + 8px)")).toMatchObject({ top: "100%", margin: { top: 10, right: 2 } });
    expect(over(menu, "margin: 0")).toMatchObject({ top: "100%", margin: { top: 4, right: 0 } });
    expect(over(menu, "top: 0")).toMatchObject({ top: 0, margin: 2 });
    expect(over(menu, "inset: calc(50% - 6px) 0 auto")).toMatchObject({ top: "50%", right: 0, left: 0, margin: { top: -4, left: 2 } });
  });

  test("grid tracks take a length under min(100%, …), and the percentage of a calc() with a length", () => {
    expect(cssStyle("grid-template-columns: repeat(auto-fill, minmax(min(100%, 10rem), 1fr))")).toEqual({ columns: "repeat(auto-fill, minmax(160px, 1fr))" });
    expect(cssStyle("grid-template-columns: calc(50% - 4px) 1fr")).toEqual({ columns: "50% 1fr" });
    expect(cssStyle("grid-template-columns: 1fr 2fr; grid-template-columns: max(50%, 80px) 1fr")).toEqual({ columns: "1fr 2fr" });
  });

  test("a size, padding or margin mixing a percentage with a length has no native form and leaves the earlier declaration", () => {
    const earlier = "width: 90%; padding: 4px; margin-top: 2px; margin-inline: 3px; flex-basis: 30%; max-height: 80%; gap: 4px; border-width: 1px";
    expect(over(earlier, "padding: 0 min(5%, 16px); margin: 0 max(1rem, 5%); gap: 1rem min(5%, 16px); border-width: 1px max(2px, 1%); width: calc(100% - 2rem); padding: 0 calc(50% - 1rem); margin-top: calc(10% + 2em); margin-inline: calc(50% - 1rem); flex-basis: calc(100% / 4 - 1rem); max-height: calc(100% - 4rem)")).toEqual(cssStyle(earlier));
    expect(over("flex: 1", "flex: 0 0 calc(50% - 4px)")).toEqual({ flex: 1 });
  });

  test("elsewhere a percentage with a length is invalid, but for font-size, whose percentage is of the inherited size", () => {
    expect(cssStyle("font-size: calc(50% + 1rem)", { ...context, fontSize: 20 })).toEqual({ fontSize: 26 });
    expect(cssStyle("gap: calc(10% + 1rem)")).toEqual({});
    // An invalid declaration leaves what the earlier one set.
    const earlier = "gap: 4px; row-gap: 2px; border-width: 1px; border-inline-width: 3px; border-inline-start-width: 5px; text-indent: 3px; background-size: cover; line-height: 20px";
    expect(over(earlier, "gap: calc(10% + 1rem); row-gap: calc(5% - 2px); border-width: calc(10% + 1px); border-inline-width: calc(1% + 1px); "
      + "border-inline-start-width: calc(1% + 1px); text-indent: calc(50% + 1em); background-size: calc(10% + 1rem) auto; line-height: calc(10% + 2px)")).toEqual(cssStyle(earlier));
  });

  test("ch and ex are half an em without the font's metrics, lh the line box, and absolute units in px", () => {
    expect(cssStyle("font-size: 20px; width: 10ch; height: 2ex", context)).toEqual({ fontSize: 20, width: 100, height: 20 });
    expect(cssStyle("line-height: 20px; margin-top: 2lh", context)).toEqual({ lineHeight: "20px", margin: { top: 40 } });
    expect(cssStyle("font-size: 10px; line-height: 2; padding-top: 1lh", context)).toEqual({ fontSize: 10, lineHeight: 2, padding: { top: 20 } });
    // With no line-height set, a line is Tarve's 1.5 (the theme's font), of the root's 16px for rlh.
    expect(cssStyle("margin-top: 1rlh").margin).toEqual({ top: 24 });
    const inch = cssStyle("width: 2.54cm; height: 25.4mm; min-width: 101.6Q; max-width: 6pc; min-height: 72pt; max-height: 1in");
    for (const key of ["width", "height", "minWidth", "maxWidth", "minHeight", "maxHeight"]) expect(inch[key] as number).toBeCloseTo(96, 9);
  });

  test("trigonometry, powers, rounding, remainders, signs and constants", () => {
    const style = cssStyle([
      ["width", "calc(sin(30deg) * 100px + cos(60deg) * 10px)"], ["height", "calc(tan(45deg) * 1px + pow(2, 3) * 1px + sqrt(16) * 1px)"],
      ["min-width", "hypot(3px, 4px)"], ["max-width", "calc(log(8, 2) * 1px + exp(0) * 1px)"], ["min-height", "round(2.5px, 1px)"], ["max-height", "round(down, -2.5px, 1px)"],
      ["top", "round(to-zero, -7px, 5px)"], ["left", "mod(-7px, 3px)"], ["right", "rem(-7px, 3px)"], ["bottom", "calc(abs(-4px) * sign(-3))"],
      ["opacity", "calc(atan2(1, 1) / 1rad)"], ["z-index", "calc(infinity)"], ["line-height", "calc(e * pi / pi / e)"],
    ]);
    // An infinite result is the largest value the property holds (a 32-bit z-index).
    expect(style).toEqual({
      width: 55, height: 13, minWidth: 5, maxWidth: 4, minHeight: 3, maxHeight: -3, top: -5, left: 2, right: -1, bottom: -4,
      opacity: expect.closeTo(Math.PI / 4, 6), zIndex: 2147483647, lineHeight: 1,
    });
    expect(cssStyle("rotate: calc(asin(1) - acos(1) + atan(0))")).toEqual({ transform: { rotate: 90 } });
  });
});

describe("intrinsic sizes", () => {
  test("fit-content leaves a block parent a block; in a flex column it shrinks to its content and margin auto centres it", () => {
    const nodes = compiled(`<div id="parent"><p>a</p><p>b</p><div style="width: fit-content">x</div></div>
      <div id="mixed"><span style="display: inline-block">a</span><div id="fit" style="width: fit-content; margin: 0 auto">x</div></div>`);
    // The paragraphs' margins still collapse.
    expect(nodes.get("parent")!.style.display).toBe("block");
    // An inline-level child already makes its parent a flex column.
    expect(nodes.get("mixed")!.style.display).not.toBe("block");
    expect(nodes.get("fit")!.style).toMatchObject({ alignSelf: "start", margin: { left: "auto", right: "auto" } });
  });

  test("in a row the width already is the content's; a fit-content height stops the row stretching it", () => {
    const nodes = compiled(`<div style="display: flex"><div id="wide" style="width: max-content">x</div><div id="short" style="height: fit-content">y</div></div>`);
    expect(nodes.get("wide")!.style.alignSelf).toBeUndefined();
    expect(nodes.get("short")!.style.alignSelf).toBe("start");
    expect(compiled(`<div style="display: grid"><div id="cell" style="width: min-content">x</div></div>`).get("cell")!.style.justifySelf).toBe("start");
  });
});

describe("more properties", () => {
  test("decoration lines, flex-flow, grid lines and areas", () => {
    expect(cssStyle("text-decoration: underline red; text-decoration-line: line-through")).toEqual({ textDecoration: "line-through", textDecorationColor: "red" });
    expect(cssStyle("flex-flow: column wrap")).toEqual({ direction: "column", wrap: true });
    expect(over("flex-direction: column; flex-wrap: wrap", "flex-flow: row-reverse")).toEqual({ direction: "row-reverse", wrap: false });
    expect(cssStyle("grid-column-start: 2; grid-column-end: span 2; grid-row-end: 4")).toEqual({ gridColumn: "2 / span 2", gridRow: "auto / 4" });
    expect(over("grid-column: 1 / 3", "grid-column-end: 5")).toEqual({ gridColumn: "1 / 5" });
    expect(cssStyle("grid-area: 1 / 2 / 3 / 4")).toEqual({ gridRow: "1 / 3", gridColumn: "2 / 4" });
    expect(cssStyle("grid-area: 2 / span 3")).toEqual({ gridRow: "2", gridColumn: "span 3" });
    // A named area has no tracks Tarve names: ignored.
    expect(cssStyle("grid-area: header")).toEqual({});
  });

  test("background size, wrapping, shadows in em and what has no equivalent", () => {
    expect(cssStyle("background-size: 100% 100%; background-position: center; background-repeat: no-repeat")).toEqual({ backgroundSize: "100% 100%" });
    expect(cssStyle("word-wrap: break-word")).toEqual({ overflowWrap: "break-word" });
    expect(cssStyle("overflow-wrap: anywhere")).toEqual({ overflowWrap: "anywhere" });
    expect(cssStyle("border-image: none; list-style: none; list-style-type: disc")).toEqual({});
    expect(cssStyle("font-size: 20px; text-shadow: 0 0 0.5em red; box-shadow: 0 0.25rem 1em rgba(0, 0, 0, 0.5)", context)).toEqual({
      fontSize: 20, textShadow: "0 0 10px red", boxShadow: "0 4px 20px rgba(0, 0, 0, 0.5)",
    });
    expect(cssStyle("box-shadow: red 0 0 4px, inset #000 1px 1px")).toEqual({ boxShadow: "red 0 0 4px, inset #000 1px 1px" });
  });

  test("overflow-x and overflow-y scroll and clip on every block element, not only a div", () => {
    const nodes = compiled(`
      <ul id="list" style="overflow-y: auto; height: 40px; border: 1px solid red; padding: 0"><li>a</li></ul>
      <pre id="code" style="overflow-x: auto">long</pre>
      <p id="clip" style="overflow-x: hidden">text</p>
      <table id="table" style="overflow: auto"><tbody><tr><td>x</td></tr></tbody></table>
      <section id="section" style="overflow-y: scroll">x</section>`);
    expect(nodes.get("list")).toMatchObject({ kind: "scroll", scrollOrientation: "vertical", style: { height: 40, borderWidth: 1 } });
    expect(nodes.get("list-content")!.style.padding).toBe(0);
    expect(nodes.get("code")).toMatchObject({ kind: "scroll", scrollOrientation: "horizontal" });
    expect(nodes.get("clip")!.style.overflow).toBe("hidden");
    expect(nodes.get("table")).toMatchObject({ kind: "scroll", scrollOrientation: "vertical" });
    expect(nodes.get("section")).toMatchObject({ kind: "scroll", scrollOrientation: "vertical" });
  });

  test("the scroll container is the element: its scroll events and offsets, and its user-agent margins", () => {
    const root = document.createElement("div");
    root.innerHTML = `<ul id="list" style="overflow-y: auto; height: 50px"><li>a</li></ul><p id="para" style="overflow: auto; font-size: 20px">text</p>
      <p id="plain" style="overflow-y: visible">text</p>`;
    document.body.appendChild(root);
    try {
      const list = root.querySelector("#list") as TElement;
      let scrolls = 0;
      list.addEventListener("scroll", () => scrolls++);
      const tree = compileTree(jsx(Window, { title: "css", children: build(root as TElement) }));
      tree.handlers.get("list")!.onScroll!(30, 100, {} as never);
      expect(scrolls).toBe(1);
      expect(list.scrollTop).toBe(30);
      // 1em of the paragraph's font size above and below, outside what scrolls.
      expect(tree.nodes.get("para")).toMatchObject({ kind: "scroll", style: { margin: { top: 20, bottom: 20 } } });
      expect(tree.nodes.get("plain")!.kind).toBe("text");
    } finally {
      root.remove();
    }
  });
});

describe("inline style text", () => {
  test("a ; inside parentheses or quotes ends no declaration", () => {
    expect(declarationList("background: url(data:image/png;base64,AAAA); color: red; content: \"a;b\"")).toEqual([
      ["background", "url(data:image/png;base64,AAAA)"], ["color", "red"], ["content", "\"a;b\""],
    ]);
    const element = document.createElement("div");
    element.setAttribute("style", "background: url(data:image/png;base64,AAAA) center / cover; opacity: 0.5");
    expect(element.style.getPropertyValue("background")).toBe("url(data:image/png;base64,AAAA) center / cover");
    expect(cssStyle(element.getAttribute("style")!)).toEqual({ backgroundImage: "url(data:image/png;base64,AAAA)", backgroundSize: "cover", opacity: 0.5 });
  });
});
