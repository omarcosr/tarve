import { describe, expect, test } from "bun:test";
import { Window, View } from "./components";
import { theme } from "./theme";
import { AnimatePresence } from "./motion";
import type { Style } from "./protocol";
import { compileTree } from "./reconciler";
import { diffTrees } from "./reconciler/diff";
import { withRenderScope } from "./render-scope";

const view = (present: boolean, onEnd?: (event: { property: string }) => void) => (
  <Window title="motion">
    <AnimatePresence id="toast" present={present} enter={{ opacity: 0 }} exit={{ opacity: 0 }} transition={{ opacity: { duration: 100 } }}>
      <View id="box" style={{ opacity: 1, width: 40 }} onTransitionEnd={onEnd as never} />
    </AnimatePresence>
  </Window>
);

describe("AnimatePresence", () => {
  test("a present child mounts with its enter values as motionFrom", () => {
    const tree = compileTree(view(true));
    const box = tree.nodes.get("box")!;
    expect(box.motionFrom).toEqual({ opacity: 0 });
    expect(box.style.opacity).toBe(1);
  });

  test("backdrop blur, filter blur and multiple backgrounds compile to their native forms", () => {
    const tree = compileTree(<Window>
      <View id="chip" style={{ backdropBlur: 12, background: "#ffffff22" }} />
      <View id="search" style={{ backdropFilter: "blur(20px) saturate(160%)" }} />
      <View id="glow" style={{ filter: "blur(90px)", background: "red", radius: 999 }} />
      <View id="app" style={{ background: "radial-gradient(circle at top, #ff000033, transparent 60%), linear-gradient(#111, #000)" }} />
      <View id="stack" style={{ background: theme.colors.background, backgroundLayers: ["linear-gradient(#0000, #000c)", theme.colors.muted] }} />
      <View id="tw" className="blur-xl backdrop-blur-sm" />
    </Window>);
    const style = (id: string) => tree.nodes.get(id)!.style as Record<string, any>;
    expect(style("chip").glass).toEqual({ blur: 12 });
    expect(style("chip").backdropBlur).toBeUndefined();
    expect(style("search").glass).toEqual({ blur: 20, saturate: 1.6 });
    expect(style("glow").filter).toEqual({ blur: 90 });
    expect(style("app").background.type).toBe("linear");
    expect(style("app").backgroundLayers).toHaveLength(1);
    expect(style("app").backgroundLayers[0].type).toBe("radial");
    expect(style("stack").backgroundLayers[1]).toMatch(/^#/);
    expect(style("tw")).toMatchObject({ filter: { blur: 24 }, glass: { blur: 8 } });
    expect(() => compileTree(<Window><View style={{ filter: "url(#f)" }} /></Window>)).toThrow("blur(), drop-shadow() and the colour functions only");
    const more = compileTree(<Window>
      <View id="icon" style={{ filter: "drop-shadow(0 2px 6px rgba(0, 0, 0, 0.5)) blur(2px)" }} />
      <View id="hero" style={{ maskImage: "linear-gradient(to bottom, black 60%, transparent)" }} />
    </Window>);
    const icon = more.nodes.get("icon")!.style as Record<string, any>;
    expect(icon.filter).toEqual({ blur: 2, dropShadow: { x: 0, y: 2, blur: 6, color: "#00000080" } });
    const hero = more.nodes.get("hero")!.style as Record<string, any>;
    expect(hero.maskImage.type).toBe("linear");
    expect(hero.maskImage.stops.at(-1).color).toBe("#00000000");
  });

  test("colour filter functions compile in written order from strings, objects, lists and classes", () => {
    const tree = compileTree(<Window>
      <View id="css" style={{ filter: "sepia(50%) blur(4px) hue-rotate(0.25turn) drop-shadow(1px 2px red) opacity(.5)" }} />
      <View id="object" style={{ filter: { contrast: 1.2, grayscale: 1 } }} />
      <View id="list" style={{ filter: [{ invert: 1 }, { brightness: 2 }] }} />
      <View id="plain" style={{ filter: { blur: 3 } }} />
      <View id="none" style={{ filter: "none" }} />
      <View id="backdrop" style={{ backdropFilter: "blur(10px) grayscale() brightness(80%)" }} />
      <View id="tw" className="hue-rotate-90 grayscale blur-sm backdrop-blur-sm backdrop-saturate-150 backdrop-sepia" />
    </Window>);
    const style = (id: string) => tree.nodes.get(id)!.style as Record<string, any>;
    expect(style("css").filter).toEqual([
      { sepia: 0.5 }, { blur: 4 }, { hueRotate: 90 }, { dropShadow: { x: 1, y: 2, blur: 0, color: "#ff0000" } }, { opacity: 0.5 },
    ]);
    expect(style("object").filter).toEqual([{ contrast: 1.2 }, { grayscale: 1 }]);
    expect(style("list").filter).toEqual([{ invert: 1 }, { brightness: 2 }]);
    expect(style("plain").filter).toEqual({ blur: 3 });
    expect(style("none").filter).toBeUndefined();
    expect(style("backdrop").glass).toEqual({ blur: 10, filter: [{ grayscale: 1 }, { brightness: 0.8 }] });
    // Tailwind lists its functions blur, brightness, contrast, grayscale, hue-rotate, … whatever the class order.
    expect(style("tw").filter).toEqual([{ blur: 8 }, { grayscale: 1 }, { hueRotate: 90 }]);
    expect(style("tw").glass).toEqual({ blur: 8, filter: [{ saturate: 1.5 }, { sepia: 1 }] });
    expect(() => compileTree(<Window><View style={{ filter: "saturate(-1)" }} /></Window>)).toThrow("not negative");
    expect(() => compileTree(<Window><View style={{ backdropFilter: "drop-shadow(0 0 red)" }} /></Window>)).toThrow("drop-shadow()");
  });

  test("a colourless drop-shadow() casts currentColor, and backdrop blurs run where they are written", () => {
    const tree = compileTree(<Window>
      <View id="shadow" style={{ filter: "drop-shadow(1px 2px) drop-shadow(0 1px 2px CurrentColor)", hover: { filter: "drop-shadow(0 0 4px)" } }} />
      <View id="before" style={{ backdropFilter: "brightness(2) blur(8px)" }} />
      <View id="after" style={{ backdropFilter: "blur(8px) brightness(2)" }} />
      <View id="two" style={{ backdropFilter: "blur(6px) blur(8px)" }} />
      <View id="saturateFirst" style={{ backdropFilter: "saturate(2) blur(4px)" }} />
    </Window>);
    const style = (id: string) => tree.nodes.get(id)!.style as Record<string, any>;
    expect(style("shadow").filter).toEqual([
      { dropShadow: { x: 1, y: 2, blur: 0, color: "currentColor" } }, { dropShadow: { x: 0, y: 1, blur: 2, color: "currentColor" } },
    ]);
    expect(style("shadow").hover.filter).toEqual({ dropShadow: { x: 0, y: 0, blur: 4, color: "currentColor" } });
    expect(style("before").glass).toEqual({ blur: 0, filter: [{ brightness: 2 }, { blur: 8 }] });
    expect(style("after").glass).toEqual({ blur: 8, filter: [{ brightness: 2 }] });
    // Two gaussians one after the other are one whose variance is theirs added.
    expect(style("two").glass).toEqual({ blur: 10 });
    expect(style("saturateFirst").glass).toEqual({ blur: 0, filter: [{ saturate: 2 }, { blur: 4 }] });
  });

  test("style.animation keyframes resolve CSS transforms and theme colours", () => {
    const tree = compileTree(<Window><View id="skeleton" style={{ animation: { from: { opacity: 0.4, transform: "scale(1.05)", background: theme.colors.muted }, to: { opacity: 1 }, duration: 1200, iterations: "infinite", direction: "alternate" } }} /></Window>);
    const animation = tree.nodes.get("skeleton")!.style.animation!;
    expect(animation).toMatchObject({ duration: 1200, iterations: "infinite", direction: "alternate", to: { opacity: 1 } });
    expect(animation.from.transform).toEqual({ scale: 1.05 });
    expect(animation.from.background).toMatch(/^#/);
  });

  test("transform enters from a CSS string and an exit transform is awaited", () => {
    const scope = {};
    const slide = (present: boolean) => (
      <Window title="motion">
        <AnimatePresence id="slide" present={present} enter={{ opacity: 0, transform: "translateY(12px)" }} exit={{ transform: { y: -8 } }}
          transition={{ transform: { duration: 120 }, opacity: { duration: 120 } }}>
          <View id="card" style={{ opacity: 1 }} />
        </AnimatePresence>
      </Window>
    );
    const entered = compileTree(slide(true), false, "auto", [], scope).nodes.get("card")!;
    expect(entered.motionFrom).toEqual({ opacity: 0, transform: { y: 12 } });
    const exiting = compileTree(slide(false), false, "auto", [], scope);
    expect(exiting.nodes.get("card")?.style.transform).toEqual({ y: -8 });
    const wait = exiting.nodes.get("card")!.motionWait!;
    expect(wait.properties).toEqual(["transform"]);
    exiting.handlers.get("card")!.onMotionSettled!({ key: wait.key });
    expect(compileTree(slide(false), false, "auto", [], scope).nodes.has("card")).toBe(false);
  });

  test("an absent child is kept with its exit targets until native reports its exit ended", () => {
    const scope = {};
    const ended: string[] = [];
    const onEnd = (event: { property: string }) => { ended.push(event.property); };
    compileTree(view(true, onEnd), false, "auto", [], scope);
    const exiting = compileTree(view(false, onEnd), false, "auto", [], scope);
    const box = exiting.nodes.get("box")!;
    expect(box.style.opacity).toBe(0);
    expect(box.style.transition).toEqual({ opacity: { duration: 100 } });
    // The end of an entrance is the child's own business: it does not remove the node.
    exiting.handlers.get("box")!.onTransitionEnd!({ property: "opacity" });
    expect(compileTree(view(false, onEnd), false, "auto", [], scope).nodes.has("box")).toBe(true);
    exiting.handlers.get("box")!.onMotionSettled!({ key: box.motionWait!.key });
    expect(compileTree(view(false, onEnd), false, "auto", [], scope).nodes.has("box")).toBe(false);
    expect(ended).toEqual(["opacity"]);
  });

  test("a component child that hands only onTransitionEnd and style on leaves once its properties ended", () => {
    const scope = {};
    const ended: string[] = [];
    const Card = ({ style, onTransitionEnd }: { style?: Style; onTransitionEnd?: (event: { property: any }) => void }) => <View id="box" style={style} onTransitionEnd={onTransitionEnd} />;
    const scene = (present: boolean) => (
      <Window title="motion">
        <AnimatePresence id="toast" present={present} exit={{ opacity: 0, width: 10 }}>
          <Card style={{ opacity: 1, width: 40 }} onTransitionEnd={event => ended.push(event.property)} />
        </AnimatePresence>
      </Window>
    );
    compileTree(scene(true), false, "auto", [], scope);
    const exiting = compileTree(scene(false), false, "auto", [], scope);
    for (const [property, there] of [["opacity", true], ["width", false]] as const) {
      exiting.handlers.get("box")!.onTransitionEnd!({ property });
      expect(compileTree(scene(false), false, "auto", [], scope).nodes.has("box")).toBe(there);
    }
    expect(ended).toEqual(["opacity", "width"]);
  });

  test("becoming present again during an exit cancels it", () => {
    const scope = {};
    compileTree(view(true), false, "auto", [], scope);
    const stale = compileTree(view(false), false, "auto", [], scope).nodes.get("box")!.motionWait!.key;
    const back = compileTree(view(true), false, "auto", [], scope);
    expect(back.nodes.get("box")!.style.opacity).toBe(1);
    // Completing the stale exit no longer removes anything.
    const again = compileTree(view(false), false, "auto", [], scope);
    expect(again.nodes.get("box")!.style.opacity).toBe(0);
    again.handlers.get("box")!.onMotionSettled!({ key: stale });
    expect(compileTree(view(false), false, "auto", [], scope).nodes.has("box")).toBe(true);
  });

  test("removes at once when nothing needs animating", () => {
    const scope = {};
    const still = (present: boolean) => (
      <Window title="motion">
        <AnimatePresence id="toast" present={present} exit={{ opacity: 1 }}>
          <View id="box" style={{ opacity: 1 }} />
        </AnimatePresence>
      </Window>
    );
    compileTree(still(true), false, "auto", [], scope);
    expect(compileTree(still(false), false, "auto", [], scope).nodes.has("box")).toBe(false);
  });

  test("forgets a boundary that two renders skipped", () => {
    const scope = {};
    compileTree(view(true), false, "auto", [], scope);
    const empty = <Window title="motion"><View id="other" /></Window>;
    compileTree(empty, false, "auto", [], scope);
    compileTree(empty, false, "auto", [], scope);
    // No retained child: the exit has nothing to animate.
    expect(compileTree(view(false), false, "auto", [], scope).nodes.has("box")).toBe(false);
  });

  test("each render scope has its own presence state", () => {
    const a = {}, b = {};
    compileTree(view(true), false, "auto", [], a);
    expect(compileTree(view(false), false, "auto", [], b).nodes.has("box")).toBe(false);
    expect(compileTree(view(false), false, "auto", [], a).nodes.has("box")).toBe(true);
  });

  test("validates its id and single child", () => {
    expect(() => withRenderScope({}, () => AnimatePresence({ id: "", present: true, exit: {}, children: <View /> }))).toThrow(TypeError);
    expect(() => withRenderScope({}, () => AnimatePresence({ id: "x", present: true, exit: {}, children: [<View />, <View />] as never }))).toThrow(TypeError);
  });
});

describe("layout and timing functions", () => {
  const card = (layout: boolean, stiffness: number) => compileTree(
    <Window title="motion">
      <View id="card" layout={layout} style={{ transition: { layout: { easing: { type: "spring", stiffness, damping: 20 } }, width: { duration: 200, easing: "steps(4, jump-start)" }, opacity: { duration: 100, easing: "step-end" } } }} />
      <View id="plain" />
    </Window>,
  );

  test("the layout prop and spring and stepped easings reach the native node; a node without them carries none", () => {
    const tree = card(true, 300);
    expect(tree.nodes.get("card")!.layout).toBe(true);
    expect(tree.nodes.get("card")!.style.transition).toEqual({
      layout: { easing: { type: "spring", stiffness: 300, damping: 20 } },
      width: { duration: 200, easing: "steps(4, jump-start)" },
      opacity: { duration: 100, easing: "step-end" },
    });
    expect("layout" in tree.nodes.get("plain")!).toBe(false);
  });

  test("turning layout off or retuning its spring patches the node", () => {
    expect(diffTrees(card(true, 300), card(false, 300))!.map(node => node.id)).toEqual(["card"]);
    expect(diffTrees(card(true, 300), card(true, 400))!.map(node => node.id)).toEqual(["card"]);
    expect(diffTrees(card(true, 300), card(true, 300))).toEqual([]);
  });
});
