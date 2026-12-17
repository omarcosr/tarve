// Views exercising what the examples do not: variants, inline runs, HTML elements, glass, audio
// controls. go/tarve/fixtures_test.go builds the same views in Go.
import { Accordion, Badge, Button, Card, Checkbox, Code, Column, component, createRef, darkTheme, Diff, ErrorBoundary, Glass, Input, Link, Markdown, Pressable, Progress, RadioGroup, Row, Scroll, Separator, Svg, Switch, Tabs, Text, TextArea, Theme, TitleBar, View, Window } from "@tarve/core";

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
};
