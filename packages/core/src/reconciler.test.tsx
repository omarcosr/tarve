import { describe, expect, test } from "bun:test";
import { Window, View, Column, Row, Text, Button, Link, Icon, Svg, Path, Circle, Image, Input, TextArea, TitleBar, Modal, Pressable } from "./components";
import { compileTree, diffTreeMutations, diffTrees } from "./reconciler";
import { createTheme, darkTheme, lightTheme, Theme, theme } from "./theme";
import type { ComponentAdapter } from "./component-adapter";
import { jsx, type VNode } from "./jsx-runtime";
import { PROTOCOL_VERSION } from "./protocol";
import { AnimatePresence } from "./motion";
import { editShadowNode, nativeShadow, reconciliationCommand } from "./app/shadow";
import { isSignal, signal } from "./signal";

describe("native TSX protocol", () => {
  test("custom-chrome window border follows a background darker or lighter than the theme", () => {
    const border = (background: string, selected = lightTheme) => compileTree(
      <Window theme={selected} style={{ background }}><TitleBar title="x" /></Window>,
    ).document.root.style.borderColor;
    expect(border("#030303")).toBe("#ffffff1f");
    expect(border("#ffffff")).toBe(lightTheme.colors.border);
    expect(border("#fafafa", darkTheme)).toBe("#0000001f");
    expect(border("#09090b", darkTheme)).toBe(darkTheme.colors.border);
  });
  test("serializes native motion targets and retains exit content until completion", () => {
    const scope = {};
    let present = true;
    const scene = () => (
      <Window>
        <AnimatePresence
          id="panel-presence"
          present={present}
          enter={{ opacity: 0 }}
          exit={{ opacity: 0 }}
          transition={{ opacity: { duration: 180, easing: "easeOut" } }}
        >
          <View id="motion-panel" style={{ opacity: 1, width: 120, height: 40 }} />
        </AnimatePresence>
      </Window>
    );

    const entered = compileTree(scene(), false, "auto", [], scope);
    expect(entered.nodes.get("motion-panel")?.motionFrom).toEqual({ opacity: 0 });
    expect(entered.nodes.get("motion-panel")?.style.transition).toEqual({
      opacity: { duration: 180, easing: "easeOut" },
    });

    present = false;
    const exiting = compileTree(scene(), false, "auto", [], scope);
    expect(exiting.nodes.get("motion-panel")?.style.opacity).toBe(0);
    exiting.handlers.get("motion-panel")?.onMotionSettled?.({ key: exiting.nodes.get("motion-panel")!.motionWait!.key });

    const removed = compileTree(scene(), false, "auto", [], scope);
    expect(removed.nodes.has("motion-panel")).toBe(false);
  });

  test("compiles function components, flattens children, and keeps callbacks outside JSON", () => {
    let clicked = false;
    const tree = compileTree(<Window title="Test"><Column>{null}<Text>Hello {2}</Text><Button id="button" onClick={() => { clicked = true; }}>Click</Button><Input id="input" value="Olá"/></Column></Window>);
    expect(tree.document.root.kind).toBe("window");
    expect(tree.document.root.children[0].children[0].text).toBe("Hello 2");
    expect(tree.nodes.get("input")?.inputType).toBe("text");
    expect(JSON.stringify(tree.document)).not.toContain("onClick");
    tree.handlers.get("button")?.onClick?.();
    expect(clicked).toBe(true);
  });
  test("renderer preference is serialized at document scope", () => {
    expect(compileTree(<Window />).document.renderer).toBe("auto");
    expect(compileTree(<Window />, false, "cpu").document.renderer).toBe("cpu");
    expect(compileTree(<Window />, false, "gpu").document.renderer).toBe("gpu");
  });
  test("userSelect serializes as a native style and interactive text defaults stay unselectable", () => {
    const tree = compileTree(
      <Window>
        <Text id="selectable" style={{ userSelect: "all" }}>Selectable</Text>
        <Button id="button">Button</Button>
        <Pressable id="pressable"><Text>Pressable</Text></Pressable>
        <Pressable id="editor-shell"><Input id="input" value="Editable" /><TextArea id="textarea" value="Editable" /></Pressable>
      </Window>,
    );
    expect(tree.nodes.get("selectable")?.style.userSelect).toBe("all");
    expect(tree.nodes.get("button")?.style.userSelect).toBe("none");
    expect(tree.nodes.get("pressable")?.style.userSelect).toBe("none");
    expect(tree.nodes.get("editor-shell")?.style.userSelect).toBe("none");
    expect(tree.nodes.get("input")?.style.userSelect).toBe("text");
    expect(tree.nodes.get("textarea")?.style.userSelect).toBe("text");
  });
  test("Text accepts CSS-like color aliases in base and visual states", () => {
    const tree = compileTree(
      <Window>
        <Text id="colored-text" style={{ color: "#2563eb", hover: { color: "#dc2626" } }}>
          Colored
        </Text>
      </Window>,
    );
    const text = tree.nodes.get("colored-text")!;
    expect(text.style.foreground).toBe("#2563eb");
    expect(text.style.hover?.foreground).toBe("#dc2626");
    expect((text.style as Record<string, unknown>).color).toBeUndefined();
    expect((text.style.hover as Record<string, unknown>).color).toBeUndefined();
  });
  test("intrinsic div compiles to a native view with CSS-like aliases", () => {
    let entered = 0;
    let left = 0;
    let hovered: boolean | undefined;
    let clicks = 0;
    const tree = compileTree(
      <Window>
        <div
          id="intrinsic-div"
          gap={4}
          padding={6}
          align="center"
          justify="between"
          style={{
            display: "flex",
            flexDirection: "row",
            backgroundColor: "#123456",
            color: "#abcdef",
            gap: 9,
          }}
          onClick={() => { clicks++; }}
          onHover={(value) => { hovered = value; }}
          onMouseEnter={() => { entered++; }}
          onMouseLeave={() => { left++; }}
        >
          <Text id="inside-div">Hello</Text>
        </div>
      </Window>,
    );
    const div = tree.nodes.get("intrinsic-div")!;
    // A div with onClick is a native pressable (the only kinds that receive clicks), out of the tab order as in HTML.
    expect(div.kind).toBe("pressable");
    expect(div.focusable).toBe(false);
    expect(compileTree(<Window><div id="plain" /></Window>).nodes.get("plain")!.kind).toBe("view");
    expect(div.style.direction).toBe("row");
    expect(div.style.background).toBe("#123456");
    expect(div.style.foreground).toBe("#abcdef");
    expect(div.style.gap).toBe(9);
    expect(div.style.padding).toBe(6);
    expect(div.style.align).toBe("center");
    expect(div.style.justify).toBe("between");
    expect((div.style as Record<string, unknown>).flexDirection).toBeUndefined();
    expect((div.style as Record<string, unknown>).backgroundColor).toBeUndefined();
    expect((div.style as Record<string, unknown>).color).toBeUndefined();
    expect(div.children.map(child => child.id)).toEqual(["inside-div"]);
    tree.handlers.get("intrinsic-div")?.onClick?.();
    tree.handlers.get("intrinsic-div")?.onHover?.(true);
    expect({ clicks, hovered, entered, left }).toEqual({ clicks: 1, hovered: true, entered: 1, left: 0 });
    tree.handlers.get("intrinsic-div")?.onHover?.(false);
    expect({ hovered, entered, left }).toEqual({ hovered: false, entered: 1, left: 1 });
  });
  test("intrinsic div canonicalizes to the same native shape as View and preserves Tarve style precedence", () => {
    const intrinsic = compileTree(
      <Window>
        <div
          id="box"
          gap={4}
          style={{
            gap: 8,
            flexDirection: "row",
            direction: "column",
            backgroundColor: "#ff0000",
            background: "#00ff00",
            color: "#111111",
            foreground: "#222222",
          }}
        />
      </Window>,
    );
    const explicit = compileTree(
      <Window>
        <View id="box" style={{ gap: 8, direction: "column", background: "#00ff00", foreground: "#222222" }} />
      </Window>,
    );
    expect(diffTrees(intrinsic, explicit)).toEqual([]);
    expect(intrinsic.nodes.get("box")?.style).toEqual(explicit.nodes.get("box")?.style);
  });
  test("intrinsic div alias changes produce ordinary view patches instead of structural replacements", () => {
    const before = compileTree(<Window><div id="box" style={{ backgroundColor: "#111111" }} /></Window>);
    const after = compileTree(<Window><div id="box" style={{ backgroundColor: "#222222" }} /></Window>);
    expect(diffTrees(before, after)?.map(node => node.id)).toEqual(["box"]);
    expect(diffTrees(before, after)?.[0].kind).toBe("view");
  });
  test("intrinsic a compiles to a semantic native link with text decoration", () => {
    const tree = compileTree(
      <Window>
        <a
          id="docs-link"
          href="https://example.com/docs"
          style={{ color: "#2563eb", hover: { color: "#dc2626" }, textDecoration: "line-through" }}
        >
          Documentation
        </a>
      </Window>,
    );
    const link = tree.nodes.get("docs-link")!;
    expect(link.kind).toBe("pressable");
    expect(link.control).toMatchObject({ role: "link", label: "Documentation" });
    expect(link.style.userSelect).toBe("none");
    expect(link.style.textDecoration).toBe("line-through");
    expect(link.style.foreground).toBe("#2563eb");
    expect(link.style.hover?.foreground).toBe("#dc2626");
    expect((link.style as Record<string, unknown>).color).toBeUndefined();
    expect((link.style.hover as Record<string, unknown>).color).toBeUndefined();
    expect(link.children).toHaveLength(1);
    expect(link.children[0].kind).toBe("text");
    expect(link.children[0].style.foreground).toBe("#2563eb");
    expect(tree.handlers.get("docs-link")?.onClick).toBeFunction();

    const defaultLink = compileTree(<Window><a id="default-link" href="mailto:hello@example.com">Email us</a></Window>);
    expect(defaultLink.nodes.get("default-link")?.style.textDecoration).toBe("underline");

    const component = compileTree(
      <Window>
        <Link
          id="docs-link"
          href="https://example.com/docs"
          style={{ color: "#2563eb", hover: { color: "#dc2626" }, textDecoration: "line-through" }}
        >
          Documentation
        </Link>
      </Window>,
    );
    expect(diffTrees(tree, component)).toEqual([]);

    const composed = compileTree(
      <Window>
        <Link id="composed-link" href="https://example.com" style={{ color: "#2563eb", hover: { color: "#dc2626" } }}>
          <Row><Text>Nested documentation</Text></Row>
        </Link>
      </Window>,
    );
    expect(composed.nodes.get("composed-link")?.control).toMatchObject({ role: "link", label: "Nested documentation" });
    expect(composed.nodes.get("composed-link")?.style.foreground).toBe("#2563eb");
    expect(composed.nodes.get("composed-link")?.style.hover?.foreground).toBe("#dc2626");
  });
  test("span, img and input intrinsics reuse the existing native component semantics", () => {
    let changed = "";
    const intrinsic = compileTree(
      <Window>
        <div>
          <span id="label" style={{ color: "#abcdef" }}>Hello</span>
          <img id="picture" src="./fixtures/pixel.png" width={40} height={24} fit="contain" style={{ backgroundColor: "#101010" }} />
          <input
            id="field"
            type="email"
            value="hello@example.com"
            placeholder="Email"
            style={{ color: "#eeeeee", backgroundColor: "#222222" }}
            onChange={(value) => { changed = value; }}
          />
        </div>
      </Window>,
    );
    const explicit = compileTree(
      <Window>
        <View>
          <Text id="label" style={{ foreground: "#abcdef" }}>Hello</Text>
          <Image id="picture" src="./fixtures/pixel.png" width={40} height={24} fit="contain" style={{ background: "#101010" }} />
          <Input
            id="field"
            type="email"
            value="hello@example.com"
            placeholder="Email"
            style={{ foreground: "#eeeeee", background: "#222222" }}
          />
        </View>
      </Window>,
    );
    expect(diffTrees(intrinsic, explicit)).toEqual([]);
    expect(intrinsic.nodes.get("label")?.kind).toBe("text");
    expect(intrinsic.nodes.get("picture")?.kind).toBe("image");
    expect(intrinsic.nodes.get("field")?.kind).toBe("input");
    expect(intrinsic.nodes.get("field")?.inputType).toBe("email");
    expect((intrinsic.nodes.get("label")?.style as Record<string, unknown>).color).toBeUndefined();
    expect((intrinsic.nodes.get("picture")?.style as Record<string, unknown>).backgroundColor).toBeUndefined();
    expect((intrinsic.nodes.get("field")?.style as Record<string, unknown>).color).toBeUndefined();
    intrinsic.handlers.get("field")?.onChange?.("next@example.com");
    expect(changed).toBe("next@example.com");
  });
  test("intrinsic input keeps Input validation and defaults", () => {
    const tree = compileTree(<Window><input id="field" placeholder="Value" /></Window>);
    const field = tree.nodes.get("field")!;
    expect(field.kind).toBe("input");
    expect(field.inputType).toBe("text");
    expect(field.style.height).toBe(38);
    expect(field.style.minWidth).toBe(120);
    expect(() => compileTree(<Window><input type="number" value="12x" /></Window>)).toThrow("valid numeric edit value");
  });
  test("p, button, textarea and svg intrinsics reuse their Tarve components", () => {
    let clicked = 0;
    let changed = "";
    const intrinsic = compileTree(
      <Window>
        <div>
          <p id="paragraph" style={{ color: "#345678" }}>Paragraph</p>
          <button id="action" variant="secondary" onClick={() => { clicked++; }} style={{ backgroundColor: "#123456" }}>Save</button>
          <textarea id="notes" value="Hello" placeholder="Notes" onChange={(value) => { changed = value; }} style={{ color: "#eeeeee" }} />
          <svg id="vector-intrinsic" size={32} viewBox="0 0 24 24" color="#abcdef">
            <circle cx={12} cy={12} r={10} />
            <path d="M6 12h12" />
          </svg>
        </div>
      </Window>,
    );
    const explicit = compileTree(
      <Window>
        <View>
          {/* <p> adds the user-agent 1em vertical margin. */}
          <Text id="paragraph" style={{ foreground: "#345678", margin: { top: 14, bottom: 14, left: 0, right: 0 } }}>Paragraph</Text>
          <Button id="action" variant="secondary" style={{ background: "#123456" }}>Save</Button>
          <TextArea id="notes" value="Hello" placeholder="Notes" style={{ foreground: "#eeeeee" }} />
          <Svg id="vector-intrinsic" size={32} viewBox="0 0 24 24" color="#abcdef">
            <Circle cx={12} cy={12} r={10} />
            <Path d="M6 12h12" />
          </Svg>
        </View>
      </Window>,
    );
    expect(diffTrees(intrinsic, explicit)).toEqual([]);
    expect(intrinsic.nodes.get("paragraph")?.kind).toBe("text");
    expect(intrinsic.nodes.get("action")?.kind).toBe("button");
    expect(intrinsic.nodes.get("notes")?.kind).toBe("textarea");
    expect(intrinsic.nodes.get("vector-intrinsic")?.kind).toBe("svg");
    expect(intrinsic.nodes.get("vector-intrinsic")?.svg).toContain('<circle cx="12" cy="12" r="10"/>');
    intrinsic.handlers.get("action")?.onClick?.();
    intrinsic.handlers.get("notes")?.onChange?.("Updated");
    expect(clicked).toBe(1);
    expect(changed).toBe("Updated");
  });
  test("intrinsic input and textarea defaultValue keep the user's text across renders", () => {
    const scope = {};
    const view = () => (
      <Window>
        <input id="name" defaultValue="Ada" />
        <textarea id="bio" defaultValue="Hello" />
      </Window>
    );
    const first = compileTree(view(), false, "auto", [], scope);
    expect(first.nodes.get("name")?.value).toBe("Ada");
    expect(first.nodes.get("bio")?.value).toBe("Hello");
    const shadow = nativeShadow(first);
    // Native typing: the shadow takes the text, then the field's change handler runs.
    editShadowNode(shadow, "name", { value: "Grace" });
    first.handlers.get("name")?.onChange?.("Grace");
    editShadowNode(shadow, "bio", { value: "Hello there" });
    first.handlers.get("bio")?.onChange?.("Hello there");
    const second = compileTree(view(), false, "auto", [], scope);
    expect(reconciliationCommand(shadow, second)).toBeUndefined();
    expect(second.nodes.get("name")?.value).toBe("Grace");
    expect(second.nodes.get("bio")?.value).toBe("Hello there");
  });
  test("a removed defaultValue field remounts at its new defaultValue", () => {
    const scope = {};
    const dialog = (title?: string) => <Window>{title !== undefined && <input id="title" defaultValue={title} />}</Window>;
    const opened = compileTree(dialog("First"), false, "auto", [], scope);
    opened.handlers.get("title")?.onChange?.("typed for first");
    expect(compileTree(dialog("First"), false, "auto", [], scope).nodes.get("title")?.value).toBe("typed for first");
    compileTree(dialog(), false, "auto", [], scope);
    expect(compileTree(dialog("Second"), false, "auto", [], scope).nodes.get("title")?.value).toBe("Second");
  });
  test("intrinsic svg accepts HTML-like lowercase geometry and nested groups", () => {
    const tree = compileTree(
      <Window>
        <svg id="html-svg" width={64} height={40} viewBox="0 0 64 40" fill="none" stroke="#123456">
          <g transform="translate(2 2)" opacity={0.8}>
            <rect x={0} y={0} width={20} height={16} rx={3} />
            <circle cx={32} cy={8} r={7} fill="#abcdef" />
            <ellipse cx={48} cy={8} rx={8} ry={5} />
            <line x1={0} y1={24} x2={18} y2={36} />
            <polyline points="22,36 30,24 38,36" />
            <polygon points="42,36 50,24 58,36" />
            <path d="M4 20h52" strokeWidth={3} strokeLinecap="round" />
          </g>
        </svg>
      </Window>,
    );
    const svg = tree.nodes.get("html-svg")!;
    expect(svg.kind).toBe("svg");
    expect(svg.svg).toContain('<g transform="translate(2 2)" opacity="0.8">');
    expect(svg.svg).toContain('<rect x="0" y="0" width="20" height="16" rx="3"/>');
    expect(svg.svg).toContain('<circle cx="32" cy="8" r="7" fill="#abcdef"/>');
    expect(svg.svg).toContain('<ellipse cx="48" cy="8" rx="8" ry="5"/>');
    expect(svg.svg).toContain('<line x1="0" y1="24" x2="18" y2="36"/>');
    expect(svg.svg).toContain('<polyline points="22,36 30,24 38,36"/>');
    expect(svg.svg).toContain('<polygon points="42,36 50,24 58,36"/>');
    expect(svg.svg).toContain('<path d="M4 20h52" stroke-width="3" stroke-linecap="round"/>');
    expect(() => compileTree(<Window><path d="M0 0" /></Window>)).toThrow("must be a child of <svg>");
  });
  test("intrinsic svg text keeps its characters, spans and SVG attribute spellings", () => {
    const Label = ({ value }: { value: string }) => <tspan fontWeight={700}>{value}</tspan>;
    const tree = compileTree(
      <Window>
        <svg id="label-svg" width={120} height={40} viewBox="0 0 120 40" fill="black" stroke="none">
          <path id="curve" d="M10 30 Q60 0 110 30" />
          <text x={60} y={24} textAnchor="middle" fontFamily="Arial" letterSpacing={2} textLength={90} lengthAdjust="spacing">
            R&amp;D {"<"}{3}{" "}<Label value="now" />
          </text>
          <text fontSize={10}><textPath href="#curve" startOffset="50%">along</textPath></text>
        </svg>
      </Window>,
    );
    const svg = tree.nodes.get("label-svg")!.svg!;
    expect(svg).toContain('<text x="60" y="24" text-anchor="middle" font-family="Arial" letter-spacing="2" textLength="90" lengthAdjust="spacing">R&amp;D &lt;3 <tspan font-weight="700">now</tspan></text>');
    expect(svg).toContain('<text font-size="10"><textPath href="#curve" startOffset="50%">along</textPath></text>');
    expect(() => compileTree(<Window><svg>loose</svg></Window>)).toThrow("outside <text>");
    expect(() => compileTree(<Window><svg><tspan>a</tspan></svg></Window>)).toThrow("<tspan> must be inside <text>");
    expect(() => compileTree(<Window><svg><text><path d="M0 0" /></text></svg></Window>)).toThrow("<path> cannot be inside <text>");
    expect(() => compileTree(<Window><svg><text><text>a</text></text></svg></Window>)).toThrow("<text> cannot be inside <text>");
    expect(() => compileTree(<Window><tspan>a</tspan></Window>)).toThrow("must be a child of <svg>");
  });
  test("intrinsic button preserves composed Button semantics", () => {
    const tree = compileTree(
      <Window>
        <button id="composed-intrinsic">
          <Icon id="button-icon" name="plus" />
          <span id="button-label">Create</span>
        </button>
      </Window>,
    );
    const button = tree.nodes.get("composed-intrinsic")!;
    expect(button.kind).toBe("pressable");
    expect(button.control?.role).toBe("button");
    expect(button.control?.label).toBe("Create");
    expect(button.children.map(child => child.id)).toEqual(["button-icon", "button-label"]);
  });
  test("heading, hr and progress intrinsics preserve native Tarve semantics", () => {
    const tree = compileTree(
      <Window>
        <div>
          <h1 id="heading-1">Title</h1>
          <h3 id="heading-3" size={22} style={{ color: "#123456" }}>Section</h3>
          <hr id="separator" />
          <progress id="upload" value={75} max={200} label="Upload progress" />
        </div>
      </Window>,
    );
    expect(tree.nodes.get("heading-1")?.kind).toBe("text");
    expect(tree.nodes.get("heading-1")?.style.fontSize).toBe(32);
    expect(tree.nodes.get("heading-1")?.style.fontWeight).toBe(700);
    expect(tree.nodes.get("heading-3")?.style.fontSize).toBe(22);
    expect(tree.nodes.get("heading-3")?.style.fontWeight).toBe(600);
    expect(tree.nodes.get("heading-3")?.style.foreground).toBe("#123456");
    expect(tree.nodes.get("separator")?.style.height).toBe(1);
    expect(tree.nodes.get("separator")?.style.width).toBe("100%");
    expect(tree.nodes.get("upload")?.control).toEqual({
      role: "progress", label: "Upload progress", value: 75, min: 0, max: 200,
    });
    expect(tree.nodes.get("upload")?.children[0]?.style.width).toBe("37.5%");
  });
  test("select and option intrinsics build the existing Select control and dispatch onChange", () => {
    let changed = "";
    const tree = compileTree(
      <Window>
        <select id="country" value="br" open onChange={(value) => { changed = value; }}>
          <option value="br">Brazil</option>
          <option value="jp">Japan</option>
          <option value="us" disabled>United States</option>
        </select>
      </Window>,
    );
    expect(tree.nodes.get("country-trigger")?.control).toEqual({ role: "select", label: "Brazil", expanded: true });
    expect(tree.nodes.get("country-option-br")?.control).toEqual({ role: "option", label: "Brazil", selected: true });
    expect(tree.nodes.get("country-option-us")?.disabled).toBe(true);
    tree.handlers.get("country-option-jp")?.onClick?.();
    expect(changed).toBe("jp");
    expect(() => compileTree(<Window><option value="x">X</option></Window>)).toThrow("option must be a direct child of select");
    expect(() => compileTree(<Window><select><span>Invalid</span></select></Window>)).toThrow("select children must be option elements");
  });
  test("label htmlFor creates an explicit accessible labelledBy relation", () => {
    const tree = compileTree(
      <Window>
        <div>
          <label id="email-label" htmlFor="email">Email address</label>
          <input id="email" type="email" />
          <label id="country-label" htmlFor="country">Country</label>
          <select id="country" value="br">
            <option value="br">Brazil</option>
          </select>
        </div>
      </Window>,
    );
    expect(tree.nodes.get("email-label")?.control).toEqual({ role: "label", label: "Email address" });
    expect(tree.nodes.get("email")?.labelledBy).toEqual(["email-label"]);
    expect(tree.nodes.get("country-trigger")?.labelledBy).toEqual(["country-label"]);
    expect(() => compileTree(<Window><label htmlFor="missing">Missing</label></Window>))
      .toThrow("label htmlFor references unknown or unsupported target: missing");
  });
  test("Svg serializes TSX geometry and Icon accepts external SVG node data", () => {
    type ExternalIconNode = ["circle" | "ellipse" | "g" | "line" | "path" | "polygon" | "polyline" | "rect", Record<string, string>][];
    const iconNode: ExternalIconNode = [
      ["circle", { cx: "12", cy: "12", r: "9" }],
      ["path", { d: "M8 12.5 10.7 15 16 9" }],
    ];
    const tree = compileTree(
      <Window>
        <Svg id="vector" size={32} viewBox="0 0 24 24">
          <Circle cx={12} cy={12} r={10} />
          <Path d="M6 12h12" />
        </Svg>
        <Icon id="external-icon" iconNode={iconNode} size={20} />
      </Window>,
    );
    const vector = tree.nodes.get("vector")!;
    expect(vector.kind).toBe("svg");
    expect(vector.children).toEqual([]);
    expect(vector.svg).toContain('viewBox="0 0 24 24"');
    expect(vector.svg).toContain('data-tarve-current-color="1"');
    expect(vector.svg).toContain('<circle cx="12" cy="12" r="10"/>');
    expect(vector.svg).toContain('<path d="M6 12h12"/>');
    expect(tree.nodes.get("external-icon")?.kind).toBe("svg");
    expect(tree.nodes.get("external-icon")?.svg).toContain('<circle cx="12" cy="12" r="9"/>');
    expect(tree.nodes.get("external-icon")?.svg).toContain('<path d="M8 12.5 10.7 15 16 9"/>');
  });
  test("component adapters translate foreign component types before normal component execution", () => {
    const ForeignComponent = () => { throw new Error("foreign component executed directly"); };
    const foreignNode: VNode = { type: ForeignComponent, props: { id: "foreign", size: 18 } };
    const adapter: ComponentAdapter = ({ type, props }) => type === ForeignComponent
      ? Svg({ id: String(props.id), size: Number(props.size), nodes: [["circle", { cx: 12, cy: 12, r: 10 }]] })
      : undefined;
    const tree = compileTree(Window({ children: foreignNode }), false, "auto", [adapter]);
    expect(tree.nodes.get("foreign")?.kind).toBe("svg");
    expect(tree.nodes.get("foreign")?.style.width).toBe(18);
    expect(() => compileTree(Window({ children: foreignNode }))).toThrow("foreign component executed directly");
  });
  test("component adapters can return raw native svg nodes without intrinsic svg rewriting", () => {
    const ForeignIcon = () => { throw new Error("foreign icon executed directly"); };
    const foreignNode: VNode = { type: ForeignIcon, props: { id: "foreign-icon" } };
    const svg = '<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24" color="#000000" data-tarve-current-color="1" fill="none" stroke="currentColor"><path d="M2 12h20"/></svg>';
    const adapter: ComponentAdapter = ({ type, props }) => type === ForeignIcon
      ? {
          type: "svg",
          props: {
            id: String(props.id),
            style: { width: 24, height: 24, foreground: theme.colors.foreground },
            svg,
          },
        }
      : undefined;
    const tree = compileTree(Window({ children: foreignNode }), false, "auto", [adapter]);
    const icon = tree.nodes.get("foreign-icon");
    expect(icon?.kind).toBe("svg");
    expect(icon?.style.width).toBe(24);
    expect(icon?.style.foreground).toBe(lightTheme.colors.foreground);
    expect(icon?.svg).toBe(svg);
    expect(icon?.svg).toContain('<path d="M2 12h20"/>');
  });
  test("Button keeps text buttons native and compiles composed children into one semantic pressable", () => {
    const tree = compileTree(
      <Window theme={darkTheme}>
        <Button id="text-button">Save</Button>
        <Button id="composed-button" variant="destructive">
          <Icon id="composed-icon" name="x" />
          <Text id="composed-label">Delete</Text>
          <Row id="composed-detail"><Text id="composed-item">item</Text></Row>
        </Button>
        <Button id="explicit-button" variant="default">
          <Icon id="explicit-icon" name="plus" color="#123456" />
          <Text id="explicit-label" color="#abcdef">Create</Text>
        </Button>
        <Button id="disabled-composed" disabled>
          <Text id="disabled-label">Disabled</Text>
        </Button>
      </Window>,
    );

    expect(tree.nodes.get("text-button")?.kind).toBe("button");
    expect(tree.nodes.get("text-button")?.text).toBe("Save");
    expect(tree.nodes.get("text-button")?.children).toEqual([]);

    const composed = tree.nodes.get("composed-button")!;
    expect(composed.kind).toBe("pressable");
    expect(composed.children.map(child => child.id)).toEqual(["composed-icon", "composed-label", "composed-detail"]);
    expect(composed.control).toEqual({ role: "button", label: "Delete item" });
    expect(composed.style.direction).toBe("row");
    expect(composed.style.gap).toBe(8);
    expect(tree.nodes.get("composed-icon")?.style.foreground).toBe(darkTheme.colors.destructiveForeground);
    expect(tree.nodes.get("composed-label")?.style.foreground).toBe(darkTheme.colors.destructiveForeground);
    expect(tree.nodes.get("composed-item")?.style.foreground).toBe(darkTheme.colors.destructiveForeground);
    expect(tree.nodes.get("explicit-icon")?.style.foreground).toBe("#123456");
    expect(tree.nodes.get("explicit-label")?.style.foreground).toBe("#abcdef");
    expect(tree.nodes.get("disabled-label")?.style.foreground).toBe(darkTheme.colors.disabledForeground);
  });
  test("Input serializes native input types and validates number values", () => {
    const password = compileTree(<Window><Input id="password" type="password" value="secret" /></Window>);
    expect(password.nodes.get("password")?.inputType).toBe("password");
    const number = compileTree(<Window><Input id="number" type="number" value="-12.5e2" /></Window>);
    expect(number.nodes.get("number")?.inputType).toBe("number");
    expect(() => compileTree(<Window><Input type="number" value="12x" /></Window>)).toThrow("valid numeric edit value");
  });
  test("keyed identities survive reordering", () => {
    const build = (values: string[]) => compileTree(<Window><Column>{values.map(v => <Text key={v}>{v}</Text>)}</Column></Window>);
    const a = build(["a", "b"]).document.root.children[0].children;
    const b = build(["b", "a"]).document.root.children[0].children;
    expect(a[0].id).toBe(b[1].id);
  });
  test("rejects duplicate IDs and invalid roots", () => {
    expect(() => compileTree(<Window><Text id="same">a</Text><Text id="same">b</Text></Window>)).toThrow("Duplicate");
    expect(() => compileTree(<Column/>)).toThrow("Window root");
  });
  test("a repeated key warns once and keeps both children apart", () => {
    const warnings: unknown[] = [];
    const warn = console.warn;
    console.warn = (...args: unknown[]) => { warnings.push(args[0]); };
    try {
      const view = () => compileTree(<Window>{["a", "b"].map(text => <Text key="same">{text}</Text>)}</Window>);
      const ids = (tree: ReturnType<typeof view>) => tree.document.root.children!.map(node => node.id);
      const first = ids(view());
      expect(first).toHaveLength(2);
      expect(new Set(first).size).toBe(2);
      expect(ids(view())).toEqual(first);
      expect(warnings.filter(message => String(message).includes('Duplicate key "same"'))).toHaveLength(1);
    } finally {
      console.warn = warn;
    }
  });
  test("sends property patches and encodes structural changes as retained mutations", () => {
    const view = (value: string) => compileTree(<Window><Column><Text id="label">{value}</Text><Button id="button">Save</Button></Column></Window>);
    const a = view("Before");
    expect(diffTrees(a, view("Before"))).toEqual([]);
    const changes = diffTrees(a, view("After"))!;
    expect(changes.map(node => node.id)).toEqual(["label"]);
    expect(changes[0].children).toEqual([]);
    expect(changes[0].text).toBe("After");
    expect(diffTrees(a, compileTree(<Window><Text id="label">After</Text></Window>))).toBeNull();

    const before = compileTree(
      <Window><Column id="parent"><Text id="a">A</Text><Text id="b">B</Text></Column></Window>,
    );
    const after = compileTree(
      <Window><Column id="parent"><Text id="b">B</Text><Text id="c">C</Text></Column></Window>,
    );
    expect(diffTreeMutations(before, after)).toEqual([
      expect.objectContaining({ type: "create", node: expect.objectContaining({ id: "c", children: [] }) }),
      { type: "children", id: "parent", children: ["b", "c"] },
      { type: "remove", id: "a" },
    ]);

    const reordered = compileTree(
      <Window><Column id="parent"><Text id="b">B</Text><Text id="a">A</Text></Column></Window>,
    );
    expect(diffTreeMutations(before, reordered)).toEqual([
      { type: "children", id: "parent", children: ["b", "a"] },
    ]);
  });
  test("keys holding slashes and hashes never give two nodes one id", () => {
    const rows = ["fruits", "fruits/c", "fruits/0", "a", "a", "a#1", "50%"];
    const tree = compileTree(<Window><Column id="list">{rows.map(key => <Row key={key}><Text>{key}</Text></Row>)}</Column></Window>);
    const texts = [...tree.nodes.values()].filter(node => node.kind === "text").map(node => node.text);
    expect(texts).toEqual(rows);
  });
  test("anonymous text on an id another node holds fails as a duplicate, with or without adapters", () => {
    const count = signal(1);
    for (const adapters of [[], [() => undefined]] as ComponentAdapter[][]) {
      const compile = (view: VNode) => () => compileTree(view, false, "auto", adapters);
      expect(compile(<Window><Text id="x/c">y</Text><Column id="x">t</Column></Window>)).toThrow("Duplicate node id: x/c");
      expect(compile(<Window><View id="y/0" /><Column id="y">{["a", count]}</Column></Window>)).toThrow("Duplicate node id: y/0");
      expect(compile(<Window><View id="z/c" /><Column id="z">{count}</Column></Window>)).toThrow("Duplicate node id: z/c");
    }
  });
  test("props that are not enumerable still set what the reconciler reads by name", () => {
    const props = { id: "t", children: "x" };
    Object.defineProperty(props, "maxLines", { value: 2 });
    Object.defineProperty(props, "onDrop", { value: () => {} });
    const node = compileTree(<Window>{jsx("text", props)}</Window>).nodes.get("t")!;
    expect(node.maxLines).toBe(2);
    expect(node.dropTarget).toBe(true);
  });
  test("an app's style objects are read, never written, on the paths that add to a node's style", () => {
    const color = signal("#ff0000");
    const deepFreeze = (value: unknown): unknown => {
      if (value && typeof value === "object" && !isSignal(value)) {
        for (const key in value) deepFreeze((value as Record<string, unknown>)[key]);
        Object.freeze(value);
      }
      return value;
    };
    const styles = (): object[] => [
      { padding: { top: 2, left: 3 }, background: "#336699" },
      { radius: 4, focus: { outlineColor: "#00ff00" }, focusVisible: { outlineWidth: 3 } },
      { margin: { top: 1 }, focus: { outlineWidth: 1 } },
      { background: color, padding: { top: 1 } },
      { padding: 4, md: { padding: 8 }, width: "50vw" },
      { opacity: NaN, hover: { background: "red" }, margin: { left: 2 } },
    ];
    const view = (style: object[]) => <Window title="s">
      {jsx("pressable", { id: "press", style: style[0] })}
      {jsx("pressable", { id: "ring", style: style[1] })}
      {jsx("view", { id: "otp", control: { role: "otpSlot", group: "g", value: 0, max: 1 }, style: style[2] })}
      {jsx("view", { id: "bound", style: style[3] })}
      {jsx("view", { id: "folds", style: style[4] })}
      {jsx("view", { id: "uncached", style: style[5] })}
    </Window>;
    const compile = (style: object[]) => compileTree(view(style), false, "auto", [], undefined, true, { width: 900, height: 600 });
    const plain = compile(styles());
    const frozen = compile(styles().map(deepFreeze) as object[]);
    expect(frozen.document).toEqual(plain.document);
    expect(frozen.nodes.get("otp")!.style.focus).toBeDefined();
  });
  test("style keys that are not enumerable are not read, as in a copy of the style", () => {
    const hidden = { padding: 4, sm: { padding: 6 }, background: "#ff0000" };
    Object.defineProperty(hidden, "md", { value: { padding: 8 } });
    Object.defineProperty(hidden, "toJSON", { value: () => ({ background: "#0000ff" }) });
    const compile = (style: object) => compileTree(<Window>{jsx("view", { id: "v", style })}</Window>, false, "auto", [], undefined, true, { width: 900, height: 600 });
    expect(compile(hidden).document).toEqual(compile({ padding: 4, sm: { padding: 6 }, background: "#ff0000" }).document);
  });
  test("a getter in a style or in the props runs as often as before, and its last value is the one compiled", () => {
    let reads = 0;
    const counted = <T,>(target: Record<string, unknown>, key: string, value: (read: number) => T) => {
      Object.defineProperty(target, key, { get: () => value(++reads), enumerable: true });
      return target;
    };
    const compile = (child: VNode) => compileTree(<Window>{child}</Window>, false, "auto", [], undefined, true, { width: 900, height: 600 });
    const run = (child: () => VNode, id: string) => {
      reads = 0;
      const style = compile(child()).nodes.get(id)!.style;
      return { reads, width: style.width };
    };
    // A div reads its style once to look for overflow and once to canonicalize it.
    expect(run(() => jsx("div", { id: "d", style: counted({}, "width", read => read * 10) }), "d")).toEqual({ reads: 2, width: 20 });
    expect(run(() => jsx("view", { id: "v", style: counted({}, "width", read => read * 10) }), "v")).toEqual({ reads: 1, width: 10 });
    // `userAgentStyles` is read for every type, expanded or not.
    reads = 0;
    compile(jsx("view", counted({ id: "p" }, "userAgentStyles", () => true)));
    expect(reads).toBe(1);
  });
  test("a single child and the first item of a list that replaces it are different nodes", () => {
    const view = (items: string[]) => compileTree(<Window><Column id="results">
      {items.length ? items.map(item => <Row><Text>{item}</Text></Row>) : <Text>No results</Text>}
    </Column></Window>);
    const empty = view([]);
    const mutations = diffTreeMutations(empty, view(["one", "two"]));
    expect(mutations).not.toBeNull();
    expect(mutations!.filter(m => m.type === "remove").map(m => (m as { id: string }).id)).toEqual([empty.nodes.get("results")!.children[0]!.id]);
    // Each new row goes as one create carrying its text.
    const creates = mutations!.filter(m => m.type === "create").map(m => (m as { node: { children: unknown[] } }).node);
    expect(creates.map(node => node.children.length)).toEqual([1, 1]);
  });
  test("a node moved out of a removed subtree is moved, not removed, next to reused rows", () => {
    const scope = {};
    const rows = () => Array.from({ length: 20 }, (_, i) => <Row key={i}><Text>{`row ${i}`}</Text></Row>);
    const view = (moved: boolean) => compileTree(<Window>
      <Column id="list">{rows()}</Column>
      {moved ? <Column id="right"><Text id="item">I</Text></Column> : <Column id="left"><Column id="box"><Text id="item">I</Text></Column></Column>}
    </Window>, false, "auto", [], scope);
    const before = view(false);
    const mutations = diffTreeMutations(before, view(true))!;
    expect(mutations.map(m => m.type === "children" ? [m.type, m.id, m.children] : [m.type, m.type === "remove" ? m.id : m.node.id])).toEqual([
      ["create", "right"],
      ["children", "root", ["list", "right"]],
      ["children", "right", ["item"]],
      // Native takes `box` with `left`; `item`, which a children list moves, stays.
      ["remove", "left"],
    ]);
  });
  test("style snapshots detect mutations to shared inset objects", () => {
    const padding = { left: 8 };
    const view = () => compileTree(<Window><Column id="column" padding={padding}/></Window>);
    const before = view();
    padding.left = 20;
    expect(diffTrees(before, view())?.map(node => node.id)).toEqual(["column"]);
  });
  test("modal compiles as an absolute focus scope with dismiss handlers", () => {
    let open = true;
    const tree = compileTree(
      <Window>
        <Button id="behind">Behind</Button>
        <Modal id="dialog" open={open} title="Dialog" onOpenChange={(value) => { open = value; }}>
          <Input id="dialog-input" />
        </Modal>
      </Window>,
    );
    const dialog = tree.nodes.get("dialog")!;
    const dialogContent = tree.nodes.get("dialog-content")!;
    expect(dialog.kind).toBe("pressable");
    expect(dialog.modal).toBeUndefined();
    expect(dialogContent.modal).toBe(true);
    expect(dialogContent.control).toEqual({ role: "group", label: "Dialog", description: "" });
    expect(dialog.focusable).toBe(false);
    expect(dialog.style.position).toBe("absolute");
    expect(dialog.style.top).toBe(0);
    expect(dialog.style.right).toBe(0);
    expect(dialog.style.bottom).toBe(0);
    expect(dialog.style.left).toBe(0);
    tree.handlers.get("dialog")?.onEscape?.();
    expect(open).toBe(false);
  });
  test("TitleBar automatically selects custom chrome and emits native window actions", () => {
    const tree = compileTree(
      <Window title="App" resizable>
        <TitleBar id="titlebar" title="App" />
      </Window>,
    );
    expect(tree.document.window.decorations).toBe(false);
    expect(tree.document.window.resizable).toBe(true);
    expect(tree.document.root.style.borderWidth).toBe(1);
    expect(tree.document.root.style.borderColor).toBe("#e4e4e7");
    expect(tree.document.root.style.radius).toBe(8);
    expect(tree.nodes.get("titlebar")?.dragRegion).toBe(true);
    expect(tree.nodes.get("titlebar")?.style.borderWidth).toEqual({ bottom: 1 });
    const actions = [...tree.nodes.values()].map(node => node.windowAction).filter(Boolean);
    expect(actions).toEqual(["minimize", "toggleMaximize", "close"]);
    const actionLabels = [...tree.nodes.values()]
      .filter(node => Boolean(node.windowAction))
      .map(node => node.control?.label);
    expect(actionLabels).toEqual(["Minimize window", "Maximize or restore window", "Close window"]);
  });
  test("Window keeps native chrome when no TitleBar is present", () => {
    const tree = compileTree(<Window title="Native"><Text>Hello</Text></Window>);
    expect(tree.document.window.decorations).toBe(true);
    expect(tree.document.window.position).toBe("center");
    expect(tree.document.root.closeIntercept).toBeUndefined();
    expect(tree.document.root.style.borderWidth).toBeUndefined();
    expect(tree.document.root.style.radius).toBeUndefined();
  });
  test("Window can be a frameless desktop widget below other windows and off the taskbar", () => {
    const widget = compileTree(<Window frameless resizable={false} level="alwaysOnBottom" skipTaskbar><Text>12:00</Text></Window>);
    expect(widget.document.window).toMatchObject({ decorations: false, resizable: false, level: "alwaysOnBottom", skipTaskbar: true });
    const grid = compileTree(<Window desktopWidget={{ columns: 3, rows: 2 }}><Text>12:00</Text></Window>);
    expect(grid.document.window).toMatchObject({ desktopWidget: { columns: 3, rows: 2 }, decorations: false, resizable: false, level: "alwaysOnBottom", skipTaskbar: true });
    expect(() => compileTree(<Window desktopWidget={{ columns: 0, rows: 2 }}><Text>x</Text></Window>)).toThrow(RangeError);
    // The system edge of a frameless window follows its background, like a TitleBar window's.
    const dark = compileTree(<Window frameless style={{ background: "#111111" }}><Text>x</Text></Window>).document.root.style;
    expect(dark.borderColor).toBeDefined();
    expect(dark.borderColor).not.toBe("#e4e4e7");
    expect(dark.borderWidth).toBeUndefined();
    const small = compileTree(<Window width={280} height={190}><Text>Small</Text></Window>).document.window;
    expect([small.minWidth, small.minHeight]).toEqual([280, 190]);
    const plain = compileTree(<Window><Text>App</Text></Window>).document.window;
    expect("level" in plain || "skipTaskbar" in plain || "desktopWidget" in plain || "backdrop" in plain || "activation" in plain).toBe(false);
  });
  test("Window backdrop options keep acrylic while inactive, tint the accent material and pick small corners", () => {
    const bar = compileTree(<Window frameless chrome="roundSmall" backdrop={{ material: "acrylic", keepWhenInactive: true, tint: "rgba(32, 32, 32, 0.5)" }}><Text>x</Text></Window>).document;
    expect(bar.window).toMatchObject({ chrome: "roundSmall", backdrop: "acrylic", backdropKeepInactive: true, backdropTint: "#20202080" });
    expect(bar.root.style.background).toMatch(/00$/);
    expect(() => compileTree(<Window backdrop={{ material: "blur", tint: "#ff000033" }}><Text>x</Text></Window>)).toThrow(RangeError);
    expect(() => compileTree(<Window backdrop={{ material: "mica", keepWhenInactive: true }}><Text>x</Text></Window>)).toThrow(RangeError);
    expect(() => compileTree(<Window backdrop={{ material: "acrylic", tint: "#000" }}><Text>x</Text></Window>)).toThrow(RangeError);
  });
  test("Window activation reaches the native window only when it is not normal", () => {
    expect(compileTree(<Window activation="whileEditing"><Text>x</Text></Window>).document.window.activation).toBe("whileEditing");
    expect(compileTree(<Window activation="never"><Text>x</Text></Window>).document.window.activation).toBe("never");
    expect("activation" in compileTree(<Window activation="normal"><Text>x</Text></Window>).document.window).toBe(false);
  });
  test("Window backdrop reaches the native window with a transparent default background", () => {
    const mica = compileTree(<Window backdrop="mica"><Text>x</Text></Window>).document;
    expect(mica.window.backdrop).toBe("mica");
    // Clear, in the theme background's colour: an opaque fallback paints the theme background.
    expect(mica.window.background).toMatch(/^#[0-9a-f]{6}00$/i);
    expect(mica.window.background.slice(0, 7)).toBe(compileTree(<Window><Text>x</Text></Window>).document.window.background.slice(0, 7));
    const tinted = compileTree(<Window backdrop="blur" style={{ background: "#11111180" }}><Text>x</Text></Window>).document;
    expect(tinted.window.background).toBe("#11111180");
    expect("backdrop" in compileTree(<Window backdrop="none"><Text>x</Text></Window>).document.window).toBe(false);
  });
  test("Window close requests stay in JS handlers while native receives an intercept flag", () => {
    let requested = false;
    const tree = compileTree(<Window onCloseRequest={() => { requested = true; }}><Text>Hello</Text></Window>);
    expect(tree.document.version).toBe(PROTOCOL_VERSION);
    expect(tree.document.root.closeIntercept).toBe(true);
    expect(JSON.stringify(tree.document)).not.toContain("onCloseRequest");
    tree.handlers.get(tree.document.root.id)?.onCloseRequest?.({ defaultPrevented: false, preventDefault() {} });
    expect(requested).toBe(true);
  });
  test("Window serializes explicit coordinates and initial position presets", () => {
    const explicit = compileTree(<Window position={{ x: 120, y: -40 }}><Text>Hello</Text></Window>);
    expect(explicit.document.window.position).toEqual({ x: 120, y: -40 });

    for (const position of ["top-left", "top", "top-right", "left", "center", "right", "bottom-left", "bottom", "bottom-right"] as const) {
      const tree = compileTree(<Window position={position}><Text>Hello</Text></Window>);
      expect(tree.document.window.position).toBe(position);
    }
  });
  test("TitleBar is detected through component composition", () => {
    const Shell = () => <Column><TitleBar title="Nested" /><Text>Body</Text></Column>;
    const tree = compileTree(<Window><Shell /></Window>);
    expect(tree.document.window.decorations).toBe(false);
    expect([...tree.nodes.values()].filter(node => node.kind === "titlebar")).toHaveLength(1);
  });
  test("dark theme resolves semantic component colors without changing component code", () => {
    const light = compileTree(
      <Window theme={lightTheme}>
        <Column>
          <Text id="label">Hello</Text>
          <Input id="input" placeholder="Name" />
          <Button id="button">Save</Button>
        </Column>
      </Window>,
    );
    const dark = compileTree(
      <Window theme={darkTheme}>
        <Column>
          <Text id="label">Hello</Text>
          <Input id="input" placeholder="Name" />
          <Button id="button">Save</Button>
        </Column>
      </Window>,
    );
    expect(light.document.root.style.background).toBe("#fafafa");
    expect(dark.document.root.style.background).toBe("#09090b");
    expect(dark.nodes.get("label")?.style.foreground).toBe("#fafafa");
    expect(dark.nodes.get("input")?.style.background).toBe("#18181b");
    expect(dark.nodes.get("input")?.style.placeholderColor).toBe("#71717a");
    expect(dark.nodes.get("button")?.style.background).toBe("#fafafa");
    expect(diffTrees(light, dark)?.length).toBeGreaterThan(0);
  });
  test("custom themes inherit a base palette and resolve theme tokens in user styles", () => {
    const midnight = createTheme({ colors: { primary: "#8b5cf6", border: "#3f3f46" } }, darkTheme);
    const tree = compileTree(
      <Window theme={midnight}>
        <TitleBar />
        <Button id="accent">Accent</Button>
        <Column id="panel" style={{ background: theme.colors.card, borderColor: theme.colors.border }} />
      </Window>,
    );
    expect(tree.nodes.get("accent")?.style.background).toBe("#8b5cf6");
    expect(tree.nodes.get("panel")?.style.background).toBe(darkTheme.colors.card);
    expect(tree.nodes.get("panel")?.style.borderColor).toBe("#3f3f46");
    expect(tree.document.root.style.borderColor).toBe("#3f3f46");
  });
  test("Theme.create composes a conditional base theme without spreading ThemeDefinition", () => {
    const noOutlineDark = Theme.create(darkTheme, {
      focusOutline: { outlineWidth: 0, outlineStyle: "none" },
    });
    const tree = compileTree(
      <Window theme={noOutlineDark}>
        <Button id="button">Save</Button>
      </Window>,
    );
    expect(tree.document.root.style.background).toBe(darkTheme.colors.background);
    expect(tree.nodes.get("button")?.style.focusVisible?.outlineWidth).toBe(0);
    expect(tree.nodes.get("button")?.style.focusVisible?.outlineStyle).toBe("none");
  });
  test("literal colors remain literal when a theme is active", () => {
    const tree = compileTree(
      <Window theme={darkTheme}>
        <Column id="literal" style={{ background: "#123456" }} />
      </Window>,
    );
    expect(tree.nodes.get("literal")?.style.background).toBe("#123456");
  });
  test("focus outline defaults are configurable per theme and merge with local focus styles", () => {
    const custom = createTheme({ focusOutline: {
      outlineWidth: 1,
      outlineColor: "#8b5cf6",
      outlineOffset: 0,
      outlineRadius: 4,
      outlineStyle: "dashed",
    } });
    const tree = compileTree(
      <Window theme={custom}>
        <Button id="themed-focus">Save</Button>
        <Input id="local-focus" style={{ focus: { background: "#123456", outlineWidth: 3 } }} />
        <Pressable id="not-focusable" focusable={false}>No focus</Pressable>
      </Window>,
    );
    expect(tree.nodes.get("themed-focus")?.style.focusVisible).toEqual({
      outlineWidth: 1,
      outlineColor: "#8b5cf6",
      outlineOffset: 0,
      outlineRadius: 4,
      outlineStyle: "dashed",
    });
    expect(tree.nodes.get("local-focus")?.style.focus).toEqual({
      background: "#123456",
      outlineWidth: 3,
    });
    expect(tree.nodes.get("local-focus")?.style.focusVisible).toEqual({
      outlineWidth: 3,
      outlineColor: "#8b5cf6",
      outlineOffset: 0,
      outlineRadius: 4,
      outlineStyle: "dashed",
    });
    expect(tree.nodes.get("not-focusable")?.style.focusVisible).toBeUndefined();
  });
  test("focus outline can be disabled globally by the theme", () => {
    const noOutline = createTheme({ focusOutline: { outlineWidth: 0, outlineStyle: "none" } });
    const tree = compileTree(<Window theme={noOutline}><Button id="button">Save</Button></Window>);
    expect(tree.nodes.get("button")?.style.focusVisible?.outlineWidth).toBe(0);
    expect(tree.nodes.get("button")?.style.focusVisible?.outlineStyle).toBe("none");
  });
  test("borderWidth supports independent widths on all four sides", () => {
    const tree = compileTree(
      <Window>
        <Column id="panel" style={{ borderWidth: { top: 1, right: 2, bottom: 3, left: 4 } }} />
      </Window>,
    );
    expect(tree.nodes.get("panel")?.style.borderWidth).toEqual({ top: 1, right: 2, bottom: 3, left: 4 });
  });
  test("nested states are stylable and resolve theme colors", () => {
    const tree = compileTree(
      <Window theme={darkTheme}>
        <Column
          id="panel"
          style={{
            outlineWidth: 3,
            outlineColor: theme.colors.ring,
            outlineOffset: 4,
            outlineRadius: 12,
            outlineStyle: "dashed",
            hover: { background: theme.colors.muted, borderColor: theme.colors.border },
            active: { background: theme.colors.secondaryActive },
            focus: {
              outlineWidth: 2,
              outlineColor: theme.colors.primary,
              outlineOffset: 2,
              outlineRadius: 10,
              outlineStyle: "dotted",
            },
            disabled: { background: theme.colors.disabled, foreground: theme.colors.disabledForeground },
          }}
        />
      </Window>,
    );
    const style = tree.nodes.get("panel")?.style;
    expect(style?.outlineWidth).toBe(3);
    expect(style?.outlineColor).toBe(darkTheme.colors.ring);
    expect(style?.outlineOffset).toBe(4);
    expect(style?.outlineRadius).toBe(12);
    expect(style?.outlineStyle).toBe("dashed");
    expect(style?.hover).toEqual({ background: darkTheme.colors.muted, borderColor: darkTheme.colors.border });
    expect(style?.active).toEqual({ background: darkTheme.colors.secondaryActive });
    expect(style?.focus).toEqual({
      outlineWidth: 2,
      outlineColor: darkTheme.colors.primary,
      outlineOffset: 2,
      outlineRadius: 10,
      outlineStyle: "dotted",
    });
    expect(style?.disabled).toEqual({
      background: darkTheme.colors.disabled,
      foreground: darkTheme.colors.disabledForeground,
    });
  });
  test("nested state objects compare deeply and do not create spurious patches", () => {
    const view = () => compileTree(
      <Window>
        <Button id="button" style={{ hover: { background: theme.colors.muted }, focus: { outlineWidth: 2 } }}>
          Save
        </Button>
      </Window>,
    );
    expect(diffTrees(view(), view())).toEqual([]);
  });
  test("roving group changes are emitted as native patches", () => {
    const view = () => compileTree(
      <Window>
        <Pressable focusable={false} control={{ role: "navigation" }}>
          <Pressable id="item" rovingGroup control={{ role: "button", label: "Item" }}>Item</Pressable>
        </Pressable>
      </Window>,
    );
    const before = view();
    const after = view();
    expect(before.nodes.get("item")?.rovingGroup).toBeDefined();
    after.nodes.get("item")!.rovingGroup = "changed-group";
    expect(diffTrees(before, after)?.map(node => node.id)).toEqual(["item"]);
  });
  test("supports every outlineStyle value", () => {
    const styles = ["dotted", "dashed", "solid", "double", "groove", "ridge", "inset", "outset", "none", "hidden"] as const;
    const tree = compileTree(
      <Window>
        <Column>
          {styles.map((outlineStyle) => (
            <Column key={outlineStyle} id={`outline-${outlineStyle}`} style={{ outlineWidth: 3, outlineStyle }} />
          ))}
        </Column>
      </Window>,
    );
    for (const outlineStyle of styles) {
      expect(tree.nodes.get(`outline-${outlineStyle}`)?.style.outlineStyle).toBe(outlineStyle);
    }
  });
});
