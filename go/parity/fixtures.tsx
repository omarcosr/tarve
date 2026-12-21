// Views exercising what the examples do not: variants, inline runs, HTML elements, glass, audio
// controls. go/tarve/fixtures_test.go builds the same views in Go.
import { Accordion, Alert, AlertDialog, AnimatePresence, AppMenuBar, AspectRatio, Attachment, Avatar, Badge, Breadcrumb, Bubble, Button, ButtonGroup, Calendar, Camera, Card, Carousel, Chart, Checkbox, Code, Collapsible, Column, Combobox, Command, CommandPalette, component, Compute, ContextMenu, createRef, darkTheme, DataGrid, DataTable, DatePicker, Dialog, Diff, Direction, Drawer, Empty, ErrorBoundary, Field, Flyout, Glass, GpuBuffer, GpuTexture, Group, HoverCard, Icon, ImageData, Input, InputGroup, InputOTP, Instances, Item, Kbd, Label, Light, Link, List, Markdown, Marker, Menubar, Mesh, Message, MessageScroller, Model, NativeSelect, NavigationMenu, Overflow, Pagination, Path2D, Popover, Portal, Pressable, Progress, Questionnaire, RadioGroup, Resizable, Row, Scene, Scroll, ScrollArea, Select, Separator, Sheet, Sidebar, Skeleton, Spinner, Surface, Svg, Switch, Table, Tabs, Text, TextArea, Theme, TitleBar, Toast, Toaster, Toggle, ToggleGroup, TreeView, Typography, View, Window, type CanvasRenderingContext2D } from "@tarve/core";

const dark = Theme.create(darkTheme, { colors: { primary: "#ff0033" } });

const Labeled = component((props: { label: string }) => () => <Text>{props.label}</Text>);
function Thrower(): never {
  throw new Error("boom");
}

export const fixtures: Record<string, () => unknown> = {
  variants: () => (
    <Window title="variants" width={900} height={600} theme={dark}>
      <Column gap={4}>
        {[0, 1, 2, 3].map(i => (
          <div key={i} style={{ padding: 8, background: "#111111", first: { padding: { top: 20 } }, last: { background: "#222222" }, odd: { radius: 4 }, even: { radius: { topLeft: 9 } } }}>
            <Text style={{ fontSize: 12, md: { fontSize: 16 }, lg: { fontSize: 20 }, dark: { foreground: "#eeeeee", hover: { foreground: "#ffffff" } } }}>Row {i}</Text>
          </div>
        ))}
      </Column>
    </Window>
  ),
  inline: () => (
    <Window title="inline" width={800} height={600}>
      <Text size={15}>Plain <strong>bold <em>both</em></strong> and <a href="https://example.com">a link</a>, <code>code()</code>, x<sup>2</sup>, <mark>marked</mark>.<br />Next   line <span style={{ color: "#ff0000" }} onClick={() => {}}>clickable</span> <small>small</small> <del>gone</del> <u>under</u> <abbr title="t">abbr</abbr></Text>
      <Text style={{ whiteSpace: "pre-line" }}>{"keep\n  lines   here\nsecond"}</Text>
      <Text style={{ textTransform: "uppercase" }}>shout this</Text>
      <Text style={{ textTransform: "capitalize" }}>every word here <strong>bold one</strong></Text>
      <Text style={{ whiteSpace: "pre" }}>{"  pre  kept "}</Text>
      <View style={{ wordBreak: "keep-all", overflowWrap: "break-word", textIndent: 12 }}>
        <Text>inherits <code style={{ background: "#eeeeee", padding: { left: 4, right: 4 }, radius: 4, textDecoration: "underline", textDecorationColor: "#ff0000", textDecorationThickness: 2, textUnderlineOffset: 3 }}>chip</code></Text>
      </View>
    </Window>
  ),
  html: () => (
    <Window title="html" width={800} height={600}>
      <h1>Title</h1>
      <h3 style={{ color: "#333333" }}>Sub</h3>
      <p>Paragraph text</p>
      <span>a span</span>
      <strong>loose strong</strong>
      <img src="https://example.com/a.png" style={{ width: 40, height: 40, objectFit: "contain" }} />
      <img src="https://example.com/spinner.gif" paused style={{ width: 24, height: 24 }} />
    </Window>
  ),
  glass: () => (
    <Window title="glass" width={800} height={600} backdrop="blur">
      <TitleBar title="Glass" glass appearance="dark" style={{ radius: 12 }} />
      <Glass variant="tinted" tint="#3366ff40" radius={18} style={{ padding: 12 }}><Text>inside</Text></Glass>
      <Glass variant="clear" appearance="dark" merge="bar" shadow={false}><View style={{ width: 10, height: 10 }} /></Glass>
    </Window>
  ),
  filters: () => (
    <Window title="filters" width={800} height={600}>
      <View id="order" style={{ filter: "sepia(50%) blur(4px) hue-rotate(0.25turn) drop-shadow(1px 2px 3px rgba(255, 0, 0, 0.5)) opacity(.5)" }} />
      <View id="colours" style={{ filter: "grayscale() invert(1) brightness(120%) contrast(0.8) saturate(2) hue-rotate(-90deg)", hover: { filter: "grayscale(0)" } }} />
      <View id="legacy" style={{ filter: "drop-shadow(0 2px 6px #00000080) blur(2px)" }} />
      <View id="none" style={{ filter: "blur(0) " }} />
      <View id="backdrop" style={{ backdropFilter: "blur(10px) grayscale(1) brightness(80%)" }} />
      <View id="saturate" style={{ backdropFilter: "saturate(1.5)" }} />
      <View id="current" style={{ filter: "drop-shadow(1px 2px) drop-shadow(0 1px 2px CurrentColor)", focus: { filter: "drop-shadow(0 0 4px)" } }} />
      <View id="ordered" style={{ backdropFilter: "brightness(2) blur(8px) sepia(1)", hover: { backdropFilter: "blur(6px) blur(8px) invert(1)" } }} />
      <View id="beforeBlur" style={{ backdropFilter: "saturate(2) blur(4px)" }} />
    </Window>
  ),
  biglist: () => (
    <Window title="big" width={800} height={600}>
      <Column>
        {Array.from({ length: 700 }, (_, i) => i % 7 === 3 ? `loose ${i}` : (
          <div key={i} style={{ height: 30, first: { background: "#ff0000" }, last: { background: "#00ff00" }, even: { padding: { left: i % 50 } } }}>
            <Text style={{ fontSize: 10 + (i % 5), color: i % 3 ? "#111111" : "#222222" }}>Row {i} <strong onClick={() => {}}>go</strong></Text>
            <Text>{i % 11 === 0 ? <em>em {i}</em> : "plain"}</Text>
          </div>
        ))}
      </Column>
    </Window>
  ),
  controls: () => (
    <Window title="controls" width={900} height={700}>
      <Checkbox checked label="Check" onCheckedChange={() => {}} />
      <Checkbox checked={false} label="Off" disabled />
      <Switch checked label="On" />
      <Switch checked={false} label="Off" style={{ foreground: "#123456" }} />
      <RadioGroup value="b" orientation="horizontal" options={[{ value: "a", label: "A" }, { value: "b", label: "B" }, { value: "c", label: "C", disabled: true }]} />
      <Card title="Card" description="desc" footer={<Text>foot</Text>}><Text>body</Text></Card>
      <Badge variant="outline">new</Badge>
      <Separator orientation="vertical" />
      <Progress value={30} max={120} label="Load" style={{ foreground: "#00ff00", radius: 2 }} />
      <Tabs value="two" items={[{ value: "one", label: "One", content: <Text>1</Text> }, { value: "two", label: "Two", content: <Text>2</Text> }]} />
      <Accordion value="x" items={[{ value: "x", title: "X", content: <Text>open</Text> }, { value: "y", title: "Y", content: <Text>closed</Text>, disabled: true }]} />
      <Markdown source={"# Hi\n\n- a"} />
      <Code code="let a = 1" language="ts" showLineNumbers />
      <Diff oldText={"a\nb"} newText={"a\nc"} />
      <TextArea value={"line\r\nnext"} placeholder="type" submitOnEnter />
      <TextArea value="a long line kept whole" wrap="off" />
      <Link href="https://example.com" style={{ fontSize: 18 }}>Docs</Link>
    </Window>
  ),
  bar: () => (
    <Window title="bar" width={800} height={48} frameless chrome="roundSmall" backdrop={{ material: "acrylic", keepWhenInactive: true, tint: "#20202080" }}>
      <Text>bar</Text>
    </Window>
  ),
  keys: () => (
    <Window title="keys" width={800} height={600}>
      <Column>{["fruits", "fruits/c", "fruits/0", "a#1", "50%", 7].map(key => <Row key={key}><Text>{String(key)}</Text></Row>)}</Column>
      <Column><Text>single</Text></Column>
    </Window>
  ),
  interactivity: () => (
    <Window title="interactivity" width={800} height={600}>
      <Column id="form" disabled disableAutoDimming onFocusEnter={() => {}} onFocusLeave={() => {}}>
        <Button id="save">Save</Button>
        <View id="aside" inert><Text>hidden</Text></View>
      </Column>
    </Window>
  ),
  aria: () => (
    <Window title="aria" width={800} height={600}>
      <View id="nav" role="navigation" aria-label="Main">
        <Button id="menu" aria-expanded="false" aria-haspopup="menu" aria-controls="menu-list">Menu</Button>
      </View>
      <div id="status" role="status" aria-live="polite" aria-atomic aria-busy={false}><Text>Saved</Text></div>
      <View id="chart" role="img" aria={{ label: "Sales", nodes: [{ id: "bar-1", role: "button", label: "January", x: 0, y: 0, width: 10, height: 40, actions: ["click"] }] }}
        aria-describedby="status nav" aria-level="2" onAccessibleAction={() => {}} />
    </Window>
  ),
  pointer: () => (
    <Window title="pointer" width={800} height={600}>
      <Pressable id="pad" onClick={() => {}} onPointerDown={() => {}} onDoubleClick={() => {}}><Text>pad</Text></Pressable>
      <View id="canvas" onWheel={() => {}} onPointerCancel={() => {}} />
      <View id="up" onPointerUp={() => {}} />
    </Window>
  ),
  rtl: () => (
    <Window title="rtl" width={800} height={600}>
      <View style={{ textDirection: "rtl", textAlign: "start", padding: 4, paddingInlineStart: 12, borderInlineEndWidth: 2, borderStartStartRadius: 6,
        rtl: { background: "#eeeeee" }, ltr: { background: "#111111" } }}>
        <Text style={{ textAlign: "match-parent", marginInlineEnd: 8 }}>שלום</Text>
        <Switch checked label="On" />
        <Checkbox checked label="Check" />
        <RadioGroup value="a" orientation="horizontal" options={[{ value: "a", label: "A" }, { value: "b", label: "B" }]} />
        <View style={{ textDirection: "ltr", insetInlineStart: 3 }}><Text>ltr</Text></View>
        <Text>a <span style={{ rtl: { fontWeight: 700 }, ltr: { fontStyle: "italic" }, paddingInlineStart: 6 }}>b</span></Text>
        <View style={{ width: 10, height: 10, hover: { marginInlineEnd: 3, borderEndEndRadius: 4 } }} />
        <View style={{ width: 10, height: 10, groupActive: { marginInlineEnd: 3, borderEndEndRadius: 4 } }} />
      </View>
      <div dir="rtl" style={{ display: "flex" }}><span>html</span></div>
      <View style={{ marginInlineStart: 5, ltr: { opacity: 0.5 } }} />
    </Window>
  ),
  audio: () => (
    <Window title="audio" width={800} height={600}>
      <audio id="player" src="https://example.com/a.mp3" controls muted ariaLabel="Song" style={{ width: 400 }} />
      <audio id="silent" src="https://example.com/b.mp3" />
    </Window>
  ),
  editing: () => (
    <Window title="editing" width={800} height={600}>
      <Input id="code" type="tel" inputMode="numeric" enterKeyHint="done" autoCapitalize="off" autoCorrect="off" spellCheck={false} onSelectionChange={() => {}} />
      <Input id="plain" placeholder="plain" />
      <TextArea id="note" enterKeyHint="send" autoCapitalize="sentences" autoCorrect spellCheck="true" onSelectionChange={() => {}} />
    </Window>
  ),
  textclient: () => (
    <Window title="textclient" width={800} height={600}>
      <Column id="editor" textClient={{ caret: { x: 12, y: 20, width: 1, height: 18 }, tab: true, multiline: true, value: "one\ntwo", valueOffset: 30, documentLength: 120, selection: { anchor: 34, focus: 37 } }}
        onTextInput={() => {}} onComposition={() => {}} onTextCommand={() => {}} style={{ width: 400, height: 200 }}>
        <Text style={{ whiteSpace: "pre", fontFamily: "monospace" }}>one</Text>
        <Text style={{ whiteSpace: "pre", fontFamily: "monospace" }}>two</Text>
      </Column>
      <View id="viewer" textClient={{ readOnly: true }} />
    </Window>
  ),
  svgtext: () => (
    <Window title="svgtext" width={800} height={600} theme={darkTheme}>
      <Svg id="label" size={40} viewBox="0 0 40 20" fill="currentColor" stroke="none">
        <path d="M0 18 L40 18" id="p" />
        <text x={20} y={15} textAnchor="middle" fontFamily="Arial" letterSpacing={1}>{"A&B<"}<tspan fontWeight={700}>!</tspan></text>
        <text fontSize={6}><textPath href="#p" startOffset="50%">x</textPath></text>
      </Svg>
    </Window>
  ),
  motion: () => (
    <Window title="motion" width={800} height={600}>
      <Column>
        {["a", "b"].map(key => (
          <View key={key} id={`tile-${key}`} layout style={{ height: 40, transition: { layout: { easing: { type: "spring", stiffness: 300, damping: 20 } } } }}>
            <Text>{key}</Text>
          </View>
        ))}
        <View id="eased" style={{ transition: { width: { duration: 300, easing: "cubic-bezier(0.34, 1.56, 0.64, 1)" }, opacity: { duration: 200, easing: "steps(4, jump-end)" }, transform: { easing: { type: "spring", duration: 400, bounce: 0.2 } } } }} />
      </Column>
    </Window>
  ),
  components: () => (
    <Window title="components" width={800} height={600}>
      <Labeled label="first" />
      <ErrorBoundary fallback={error => <Text>failed: {(error as Error).message}</Text>}>
        <Text>before</Text>
        <Thrower />
      </ErrorBoundary>
      <ErrorBoundary fallback={<Text>unused</Text>}><Text ref={createRef()}>kept</Text></ErrorBoundary>
    </Window>
  ),
  layout: () => (
    <Window title="layout" width={800} height={600}>
      <Scroll id="pane" style={{ height: 120 }}>
        <View id="head" style={{ position: "sticky", top: 0, background: "#111111" }}><Text>Head</Text></View>
        <View id="cells" style={{ display: "grid", columns: 3, autoFlow: "column dense" }}>
          <View id="late" style={{ order: 2, visibility: "hidden", transition: { visibility: { duration: 200 } } }} />
          <View id="shown" style={{ order: -1, visibility: "visible" }} />
        </View>
        <View id="foot" style={{ position: "sticky", bottom: 4, left: 2 }} />
      </Scroll>
      <div id="lines" style={{ display: "flex", flexWrap: "wrap-reverse" }} />
      <div id="wrapped" style={{ display: "flex", flexWrap: "wrap" }} />
      <div id="flow" style={{ display: "grid", gridAutoFlow: "row dense" }} />
      <View id="native" style={{ wrap: "reverse" }} />
    </Window>
  ),
  forms: () => (
    <Window title="forms" width={800} height={600}>
      <Alert title="Saved" description="All good" variant="success" icon={<Icon name="check" />}>more</Alert>
      <Alert description="Broken" variant="destructive" />
      <AspectRatio ratio={16 / 9} width={200}><Text>wide</Text></AspectRatio>
      <ButtonGroup orientation="vertical" gap={2}><Button>A</Button><Button>B</Button></ButtonGroup>
      <Empty title="Nothing" description="Add one" action={<Button>Add</Button>} />
      <Label required>Name</Label>
      <Label onClick={() => {}} disabled>Click</Label>
      <Field id="email" label="Email" description="We never share it" error="Required" required disabled>
        <Input id="email-input" placeholder="you@example.com" />
        <Checkbox checked label="Remember" />
      </Field>
      <InputGroup prefix={<Text>@</Text>} suffix={<Text>.com</Text>}><Input id="handle" /></InputGroup>
      <InputOTP id="otp" value="12" length={4} mask onValueChange={() => {}} />
      <Item title="Row" description="Detail" selected onClick={() => {}} />
      <Item title="Static" leading={<Text>L</Text>} />
      <Kbd>Ctrl</Kbd>
      <Toggle pressed label="Bold" variant="outline" size="sm">B</Toggle>
      <Toggle pressed={false} label="Glass" glass={{ variant: "clear", appearance: "dark" }}>G</Toggle>
      <ToggleGroup id="align" value="left" items={[{ value: "left", label: "Left" }, { value: "right", label: "Right", disabled: true }]} />
      <ToggleGroup id="styles" type="multiple" value={["b"]} items={[{ value: "b", label: "Bold" }, { value: "i", label: "Italic" }]} />
      <ToggleGroup id="tabs" value="two" glass items={[{ value: "one", label: "One" }, { value: "two", label: "Two" }]} />
      <Typography variant="h2">Heading</Typography>
      <Typography variant="code">x()</Typography>
      <Typography variant="lead">Lead</Typography>
      <Direction dir="rtl" orientation="vertical"><Text>rtl</Text></Direction>
      <Select id="fruit" value="b" open options={[{ value: "a", label: "Apple" }, { value: "b", label: "Banana", disabled: true }]} aria-describedby="hint" />
      <Select id="glassy" open glass="clear" options={[{ value: "a", label: "Apple" }]} />
      <NativeSelect id="plain" options={[{ value: "a", label: "Apple" }]} disabled />
      <Button id="gb" glass>Go</Button>
      <Button glass={{ appearance: "dark" }} variant="destructive" size="sm">Delete <Text>now</Text></Button>
      <Button glass variant="ghost" style={{ fontWeight: 700 }}>Ghost</Button>
      <Input id="gi" glass={{ tint: "#ff000080" }} placeholder="Search" />
      <Switch id="gs" checked glass label="Wi-Fi" />
      <Switch glass="clear" label="Off" style={{ textDirection: "rtl" }} />
    </Window>
  ),
  menus: () => (
    <Window title="menus" width={800} height={600}>
      <AppMenuBar id="bar" items={[{ label: "&File", items: [{ id: "new", label: "&New", accelerator: "Ctrl+N" }, { type: "separator" }, { label: "Recent", items: [{ label: "a.txt" }] }] }, { label: "&Help", disabled: true }, { label: "About" }]} />
      <Toaster id="toasts" position="top-left" onDismiss={() => {}} toasts={[{ id: "t1", title: "Hello", description: "World", variant: "success", action: { label: "Undo", onClick: () => {} } }, { id: "t2", title: "Plain" }]} />
      <Toast id="lone" title="Lone" variant="destructive" />
    </Window>
  ),
  canvas: () => (
    <Window title="canvas" width={800} height={600}>
      <canvas id="paint" width={64} height={32} ariaLabel="Chart" aria-describedby="d" style={{ width: 128 }} onDraw={(ctx: CanvasRenderingContext2D) => {
        ctx.fillStyle = "#ff0000";
        ctx.fillRect(2, 2, 10, 10);
        ctx.strokeStyle = "rgba(0, 0, 255, 0.5)";
        ctx.lineWidth = 3;
        ctx.setLineDash([4, 2, 1]);
        ctx.beginPath();
        ctx.moveTo(1, 1);
        ctx.quadraticCurveTo(10, 30, 20, 4);
        ctx.bezierCurveTo(30, 0, 40, 30, 50, 10);
        ctx.arc(40, 16, 6, 0, Math.PI * 1.5, true);
        ctx.closePath();
        ctx.stroke();
        const gradient = ctx.createLinearGradient(0, 0, 64, 0);
        gradient.addColorStop(1, "white");
        gradient.addColorStop(0, "#00ff0080");
        ctx.fillStyle = gradient;
        ctx.save();
        ctx.translate(5, 5);
        ctx.rotate(0.5);
        ctx.globalAlpha = 0.5;
        ctx.globalCompositeOperation = "multiply";
        ctx.shadowColor = "black";
        ctx.shadowBlur = 4;
        ctx.filter = "blur(2px) drop-shadow(1px 2px 3px red) opacity(50%)";
        ctx.roundRect(0, 0, 20, 10, [4, { x: 2, y: 3 }]);
        ctx.fill("evenodd");
        ctx.restore();
        ctx.rect(30, 2, 8, 8);
        ctx.clip();
        ctx.font = "italic bold 12px Georgia, serif";
        ctx.textAlign = "center";
        ctx.textBaseline = "middle";
        ctx.letterSpacing = "2px";
        ctx.direction = "rtl";
        ctx.fillText("Hi\tthere", 32, 16, 40);
        ctx.clearRect(60, 0, 2, 2);
        ctx.fill(new Path2D("M0 0 h10 v10 Z m20 20 a5 5 0 1 1 10 0"));
        ctx.drawImage("https://example.com/a.png", 1, 2, 3, 4);
        ctx.putImageData(new ImageData(1, 1, new Uint8ClampedArray([1, 2, 3, 4])), 0, 0);
      }} />
      <canvas id="paint2" width={48} height={24} onDraw={(ctx: CanvasRenderingContext2D) => {
        ctx.reset();
        ctx.lineCap = "round";
        ctx.lineJoin = "bevel";
        ctx.miterLimit = 4;
        ctx.lineDashOffset = 1.5;
        ctx.setLineDash([3, 1]);
        ctx.shadowOffsetX = 2;
        ctx.shadowOffsetY = -1;
        ctx.shadowColor = "#00000080";
        ctx.imageSmoothingEnabled = false;
        ctx.imageSmoothingQuality = "high";
        ctx.setTransform(2, 0, 0, 2, 1, 1);
        ctx.transform(1, 0.5, 0, 1, 0, 0);
        const radial = ctx.createRadialGradient(10, 10, 1, 12, 12, 8);
        radial.addColorStop(0, "red");
        radial.addColorStop(1, "blue");
        ctx.strokeStyle = radial;
        ctx.strokeRect(1, 1, 8, 6);
        ctx.resetTransform();
        ctx.beginPath();
        ctx.moveTo(2, 2);
        ctx.arcTo(20, 2, 20, 20, 5);
        ctx.ellipse(30, 12, 6, 3, 0.3, 0, Math.PI, false);
        ctx.stroke();
        ctx.scrollPathIntoView();
        const conic = ctx.createConicGradient(0.5, 24, 12);
        conic.addColorStop(0, "yellow");
        conic.addColorStop(1, "green");
        ctx.fillStyle = conic;
        const shape = new Path2D();
        shape.rect(0, 0, 4, 4);
        const moved = new Path2D();
        moved.addPath(shape, { a: 1, b: 0, c: 0, d: 1, e: 10, f: 10 });
        ctx.fill(moved);
        const pattern = ctx.createPattern("https://example.com/tile.png", "repeat-x")!;
        pattern.setTransform({ a: 0.5, b: 0, c: 0, d: 0.5, e: 0, f: 0 });
        ctx.fillStyle = pattern;
        ctx.fillRect(0, 16, 48, 8);
        ctx.clip(shape, "evenodd");
        ctx.font = "16px serif";
        ctx.wordSpacing = "3px";
        ctx.fontKerning = "none";
        ctx.fontStretch = "condensed";
        ctx.fontVariantCaps = "small-caps";
        ctx.textRendering = "geometricPrecision";
        ctx.strokeText("a b", 4, 20);
        ctx.putImageData(ctx.createImageData(2, 1), 40, 0);
      }} />
      <canvas />
    </Window>
  ),
  scene: () => (
    <Window title="scene" width={800} height={600}>
      <Scene id="world" background="#101010" style={{ width: 300, height: 200 }}>
        <Camera position={[0, 1, 5]} fov={50} />
        <Light type="directional" rotation={[-45, 0, 0]} intensity={2} />
        <Group id="g" position={[1, 0, 0]}>
          <Mesh id="box" geometry={{ type: "box" }} material={{ color: "#ff0000" }} onClick={() => {}} />
        </Group>
        <Model id="duck" src="https://example.com/duck.glb" position={[0, 0, -1]} vertices="verts" onLoad={() => {}} />
        <Instances id="stars" geometry={{ type: "box" }} instances={[0, 0, 0, 0, 0, 0, 1, 1, 1, 1, 0, 0, 0, 0.5]} billboard onClick={() => {}} />
        <GpuBuffer name="verts" data={new Uint32Array([1, 2, 3])} />
        <GpuTexture name="field" size={[8, 8]} format="r32float" />
        <Compute code="@compute @workgroup_size(1) fn main() {}" workgroups={[1, 1, 1]} />
      </Scene>
      <Surface id="frames" frames style={{ width: 100, height: 100 }} />
    </Window>
  ),
  display: () => (
    <Window title="display" width={800} height={600}>
      <Skeleton width={120} />
      <Spinner size={24} label="Busy" />
      <Avatar id="ava" fallback="AB" size={30} />
      <Avatar src="https://example.com/a.png" />
      <Breadcrumb id="crumbs" separator="›" items={[{ label: "Home", onClick: () => {} }, { label: "Docs", disabled: true, onClick: () => {} }, { label: "Page" }]} />
      <Breadcrumb items={[{ label: "A" }, { label: "B" }]} separator={<Icon name="chevron-right" />} style={{ textDirection: "rtl" }} />
      <Pagination id="pages" page={5} pageCount={10} onPageChange={() => {}} />
      <Calendar id="cal" month="2024-02" value="2024-02-29" min="2024-02-03" weekStartsOn={1} isDateDisabled={date => date.endsWith("10")} />
      <Calendar id="span" month="2024-04" rangeStart="2024-03-28" rangeEnd="2024-04-03" min="2024-04-02" autoFocus />
      <DatePicker id="picker" open month="2024-03" value="2024-03-05" />
      <Collapsible id="more" open trigger={<Text>More</Text>}><Text>Hidden</Text></Collapsible>
      <Table id="people" columns={[{ key: "name", header: "Name", accessor: "name" }, { key: "age", header: "Age", accessor: "age", width: 60, align: "end" }]} data={[{ name: "Ann", age: 31 }, { name: "Bo", age: 0 }]} rowKey={row => row.name} onRowClick={() => {}} />
      <DataTable columns={[{ key: "x", header: "X" }]} data={[]} />
    </Window>
  ),
  advanced: () => (
    <Window title="advanced" width={800} height={600}>
      <Carousel id="slides" index={1} loop items={[{ value: "a", content: <Text>A</Text> }, { value: "b", content: <Text>B</Text>, label: "Second" }]} />
      <Chart id="bars" data={[{ label: "Mon", value: 3 }, { label: "Tue", value: 0, color: "#ff0000" }]} max={4} />
      <NavigationMenu id="nav" value="docs" openValue="learn" items={[{ value: "home", label: "Home" }, { value: "learn", label: "Learn", links: [{ value: "docs", label: "Docs", description: "Read" }, { value: "api", label: "API", disabled: true }] }]} />
      <Resizable id="split" size={30} first={<Text>Left</Text>} second={<Text>Right</Text>} onSizeChange={() => {}} />
      <Sidebar id="side" value="inbox" header={<Text>Mail</Text>} items={[{ value: "inbox", label: "Inbox", icon: "check", badge: <Text>3</Text> }, { value: "sent", label: "sent" }]} />
      <Sidebar id="narrow" collapsed items={[{ value: "inbox", label: "Inbox" }]} />
      <Questionnaire id="quiz" current={1} values={{ name: "Ann", color: ["red"] }} questions={[{ id: "name", title: "Name", type: "text" }, { id: "color", title: "Colors", description: "Pick", type: "multiple", required: true, options: [{ value: "red", label: "Red" }, { value: "blue", label: "Blue" }] }]} />
      <Questionnaire id="pick" current={0} values={{}} questions={[{ id: "one", title: "One", type: "single", options: [{ value: "a", label: "A" }] }]} />
    </Window>
  ),
  chat: () => (
    <Window title="chat" width={800} height={600}>
      <Attachment id="file" name="a.pdf" size="2 MB" status="uploading" progress={40} onRemove={() => {}} />
      <Attachment name="b.pdf" status="error" />
      <Bubble side="outgoing">Hi <Text color="#ff0000">red</Text></Bubble>
      <Marker label="Today" />
      <Message id="m1" side="outgoing" author="ann lee" timestamp="9:00" actions={<Button>Reply</Button>}>Hello</Message>
      <Message avatarSrc="https://example.com/a.png" bubbleVariant="secondary"><Column><Text>Nested</Text></Column></Message>
      <MessageScroller height={200} gap={4}><Text>Line</Text></MessageScroller>
    </Window>
  ),
  desktop: () => (
    <Window title="desktop" width={800} height={600}>
      <TreeView id="tree" expandedIds={["root"]} selectedId="leaf" nodes={[{ id: "root", label: "Root", icon: "check", children: [{ id: "leaf", label: "Leaf" }, { id: "off", label: "Off", disabled: true }] }, { id: "closed", label: "Closed", children: [{ id: "inner", label: "Inner" }] }]} />
      <TreeView id="multi" selectionMode="multiple" selectedIds={["a"]} nodes={[{ id: "a", label: "A" }]} style={{ textDirection: "rtl" }} />
      <DataGrid id="grid" height={200} rowHeight={30} sort={{ column: "name", direction: "desc" }} selectionMode="multiple" selectedKeys={[2]} rowKey={row => row.id}
        columns={[{ key: "name", header: "Name", sortable: true }, { key: "size", header: "Size", align: "end", width: 80 }]}
        rows={[{ id: 1, name: "alpha", size: 3 }, { id: 2, name: "beta", size: 10 }, { id: 3, name: "Gamma", size: 2 }]} filter="a" />
      <DataGrid columns={[{ key: "x", header: "X" }]} rows={[]} rowKey={(_, index) => index} />
    </Window>
  ),
  dataGrid: () => {
    const rows = [{ id: 1, name: "alpha", size: 3 }, { id: 2, name: "beta", size: 10 }, { id: 3, name: "Gamma", size: 2 }];
    return (
      <Window title="data grid" width={800} height={600}>
        <DataGrid id="wide" height={160} rowHeight={30} rowKey={row => row.id} rows={rows} selectionMode="single" selectedKeys={[2]}
          sort={{ column: "name", direction: "asc" }}
          columns={[
            { key: "size", header: "Size", width: 70, frozen: "end", align: "end" },
            { key: "name", header: "Name", width: 120, frozen: "start", sortable: true, resizable: true, minWidth: 60, maxWidth: 300 },
            { key: "id", header: "Id", reorderable: true },
            { key: "note", header: "Note", width: 200, resizable: true, reorderable: true },
          ]} />
        <DataGrid id="edit" height={160} rowHeight={30} rowKey={row => row.id} rows={rows} selectionMode="multiple" selectedKeys={[1]}
          style={{ textDirection: "rtl" }}
          columns={[{ key: "name", header: "Name", editable: true, frozen: "start", width: 100 }, { key: "size", header: "Size", sortable: true }]} />
        <DataGrid height={120} rowKey={(row: { id: number }) => row.id} rows={[]} columns={[{ key: "name", header: "Name", width: 90, resizable: true }]} />
      </Window>
    );
  },
  misc: () => (
    <Window title="misc" width={800} height={600}>
      <Portal id="layer"><Text>Over</Text></Portal>
      <ScrollArea id="area" style={{ height: 50 }}><Text>Scrolled</Text></ScrollArea>
      <List id="list" gap={3} items={["x", "y"]} renderItem={item => <Text>{item}</Text>} keyForItem={item => item} />
      <Overflow id="tools" items={["a", "b"]} gap={4} max={300} renderItem={item => <Text>{item}</Text>} renderOverflow={hidden => <Text>{hidden.length}</Text>} />
      <AnimatePresence id="fade" present enter={{ opacity: 0 }} exit={{ opacity: 0 }}><View id="fading" style={{ opacity: 1 }} /></AnimatePresence>
    </Window>
  ),
  overlays: () => (
    <Window title="overlays" width={800} height={600}>
      <Popover id="pop" open trigger={<Button>Open</Button>} side="top"><Text>Body</Text></Popover>
      <ContextMenu id="ctx" open trigger={<Text>Area</Text>} items={[{ value: "copy", label: "Copy", shortcut: "Ctrl+C" }, { value: "cut", label: "Cut", disabled: true }]} />
      <Combobox id="combo" open query="ap" options={[{ value: "apple", label: "Apple" }, { value: "pear", label: "Pear", keywords: ["fruit"] }]} />
      <Command id="cmd" query="" items={[{ value: "new", label: "New", group: "File", shortcut: "Ctrl+N" }, { value: "quit", label: "Quit" }]} />
      <Flyout id="fly" open placement="right-end" anchor={<Button>Anchor</Button>}><Text>Flown</Text></Flyout>
      <AlertDialog open title="Delete?" description="It goes for good" />
      <Sheet open side="left" title="Panel" description="Side"><Text>Sheet body</Text></Sheet>
      <Dialog open title="Rename" description="New name"><Text>Dialog body</Text></Dialog>
      <Drawer open title="Drawer"><Text>Drawer body</Text></Drawer>
      <CommandPalette id="palette" open query="n" items={[{ value: "new", label: "New" }, { value: "near", label: "Near", group: "Go" }]} />
      <HoverCard id="hover" open trigger={<Text>Name</Text>}><Text>Card</Text></HoverCard>
      <Menubar id="mb" openMenu="edit" menus={[{ value: "file", label: "File", items: [{ value: "open", label: "Open" }] }, { value: "edit", label: "Edit", items: [{ value: "undo", label: "Undo", shortcut: "Ctrl+Z", checked: true }] }]} />
    </Window>
  ),
};
