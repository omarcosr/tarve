---
name: tarve
description: Build, change and verify native desktop (and Android) apps written in TSX with Tarve (`@tarve/core`, CLI `tarve`). Use when a project imports `@tarve/core`, uses `jsxImportSource: "@tarve/core"`, runs `tarve run|dev|build|snapshot`, or when asked to create a native desktop app in TypeScript/TSX without Electron, a browser or React.
---

# Tarve: native desktop apps in TSX

Tarve turns a TSX tree into a retained native UI. There is no browser, no DOM, no CSS engine and no
React runtime: JSX compiles through `@tarve/core`'s own JSX runtime into native nodes, Rust lays them
out with Taffy (Flexbox/Grid), shapes and edits text with Parley, and renders with D3D11 (Windows),
Vello/WGPU or a CPU renderer. Targets: Windows x64, Linux x64, Android. Runtimes: Bun 1.4+ or
Node.js 26.10+ (`tarve build --runtime txiki` for small executables). macOS is not a supported target (the npm package
ships no macOS runtime; `--target darwin-*` needs one built from a source checkout on a Mac).

What this means for you:
- No `useState`, `useEffect`, `useRef`, context or hooks of any kind. Components are plain functions
  that run again on every render. State lives in module variables, `store()` or signals; a component
  that needs its own state or cleanup is made with `component(setup)` (see below).
- No HTML/CSS files, no `document`, no `window`. Styling is a typed `style` object (or Tailwind
  classes compiled at the call site). React component libraries do not work.
- Everything below is exported from `@tarve/core` unless another package is named.

## Setup

```sh
bun create tarve my-app                       # or: npm create tarve my-app
bun create tarve my-app --template tailwind --yes   # templates: basic, tailwind, svelte, tray
```

The project gets `package.json` scripts `dev` (`tarve dev app.tsx`), `start` (`tarve run`), `build`
(`tarve build`) and `typecheck` (`tsc --noEmit`). For an existing project: `bun add @tarve/core` and
`bun add -d typescript @types/bun`, then this `tsconfig.json`:

```json
{
  "compilerOptions": {
    "target": "ESNext", "module": "ESNext", "moduleResolution": "Bundler",
    "strict": true, "noEmit": true, "skipLibCheck": true,
    "jsx": "react-jsx", "jsxImportSource": "@tarve/core",
    "types": ["bun", "@tarve/core/assets"]
  }
}
```

```sh
bunx tarve run app.tsx        # run once (npx tarve … under Node.js)
bunx tarve dev app.tsx        # hot reload into the same window; --inspect opens the inspector
bunx tarve build app.tsx --outfile dist/App.exe   # standalone executable, no Rust needed
bunx tarve snapshot app.tsx   # run, save app.png, close (see "Verify your work")
bunx tarve doctor             # what is missing or misconfigured, with fixes; --target to add android etc.; exit 0 ok, 2 warnings, 3 errors (1: bad arguments)
```

Distribution: `tarve package` (`--format deb,rpm,tar,zip,msix,setup`; Windows signing from
`"tarve": { "windows": { "sign": { "certificate", "passwordEnv" } } }`, never a password in the file),
`tarve release` (signed `latest.json`, `--delta-from` for binary diffs) and, in the app,
`checkForUpdate` → `downloadUpdate` → `installUpdate(file, { rollback: true })` with `confirmUpdate()`
called once the new version works (else it is rolled back; only the process on trial confirms, and
`installUpdate` throws while another instance's update is on trial).

App name, icon and publisher go in `package.json` under `"tarve": { "name", "icon", "publisher", "appId" }`.

## App entry and the update model

```tsx
import { Button, Column, Row, Text, Window, createApp } from "@tarve/core";

// State is plain variables: Tarve re-renders after every event handler.
let count = 0;

function App() {
  return (
    <Window title="Counter" width={520} height={360}>
      <Column flex={1} align="center" justify="center" gap={16}>
        <Text size={42} weight={700}>{count}</Text>
        <Row gap={8}>
          <Button variant="outline" onClick={() => count--}>Decrease</Button>
          <Button onClick={() => count++}>Increase</Button>
        </Row>
      </Column>
    </Window>
  );
}

const app = createApp(App);   // or: await render(App), which also remounts under hot reload
await app.ready;
await app.closed;
```

- The view must return exactly one `<Window>` root (at most one `TitleBar` inside it).
- After a synchronous event handler (or hotkey) returns, the app renders again. Code that changes
  state **later** (after `await`, in `setTimeout`, a socket callback) must call `app.update()`, or
  keep that state in a `store()`.
- `createApp(App, { renderAfterHandlers: false })` (also `render`, and `openWindow`, whose windows
  take the opener's) drops that render: a handler, hotkey, menu, tray or notification click,
  thumbnail button, Escape or Back that ran renders nothing by itself, so a hover that changes
  nothing costs no render of the whole view. Renders come from `store()` writes, `app.update()`,
  `rerender()` and the other triggers, once per change; signals set their nodes as always. Keep
  state in stores and signals (or call `app.update()`): plain variables a handler changes show at
  the next render only. A text field's or value control's edit still renders (a controlled field
  shows what its handler kept), and so do the built-in controls' own state (an uncontrolled
  `Select`, `Tooltip`, `<details>`, the menu bar, `DataGrid` editing, `Image` `fallbackSrc`,
  `AnimatePresence`, `Overflow`, variable `VirtualList`) and focus a component asks for. A held
  click or key whose handlers changed nothing is answered at once, as before. `@tarve/transitions`,
  `@tarve/router`, `@tarve/update-ui`, `@tarve/documents` and `@tarve/svelte` render what they
  change; `@tarve/ui-extra`'s command components (`EditableText`, `FindBar`, `GridView`,
  `ShortcutRecorder`, `SplitButton`, `Toolbar`) keep their uncontrolled state in plain variables:
  control their values, or leave the option on.
- `store(obj)` returns a tracking proxy: assigning to it (also nested arrays, Maps, Sets) from
  anywhere re-renders the views that read it, batched per microtask. Mutate what `store()` returns,
  not the original object. Compare identities with `toRaw(a) === toRaw(b)`.
- `signal(v)` binds one value to a node's text or style without any render: pass the signal itself
  as a child or style value (`<Text>{seconds}</Text>`), then set `seconds.value`. Reading `.value`
  inside a component does not subscribe.
- `memo(Component)` reuses a subtree while its props are shallow-equal; it must render only from
  props (module state read inside a memo shows stale values).
- `computed(() => …)` derives a value from signals (lazy, cached until one it read changes, bindable
  like a signal); `effect(() => …)` runs again when a signal it read changes (glitch-free, once per
  `batch`) and returns its dispose; a function it returns, or `onCleanup`, runs before each rerun.
  An effect that writes a signal it read runs again right after (until it holds still, at most 100
  runs); effects made inside a computed end when it computes again.
- `component(props => { …setup…; return props => <View/> })` gives a component an instance, made
  where it first renders (keyed list items by key): setup runs once (signals, effects, `onMount`,
  `onCleanup`), the returned render on every render. Instances mount children first after the
  render that shows them is on screen, and clean up children first when removed or replaced, and
  when the window closes; effects made in setup end with them. Not hooks: no call-order rules.
  `closestProps(Theme)`, read while rendering, gives the props of the nearest `Theme` instance
  around (a context: `const Theme = component(() => props => props.children)`) as they are then:
  a plain read, which a reused `memo` does not read again, so a value that changes goes in a
  signal, and a provider put around it or taken away is not seen (keep it rendered, a prop
  turning it off). `const refresh = rerender()` in setup renders that instance again in the next
  render, in a reused `memo` or template too (only the memos holding it compile); calls before
  the render render once, and do nothing once it is removed: an effect calls it when what its
  render reads changes. A render that throws past every boundary leaves the call for the next.
- `ref={createRef()}` (or `ref={handle => …}`) on any element hands over its node once mounted
  (`focus`, `blur`, `measure`, `scrollIntoView`, `scrollTo`, `media()`…) and null once removed. A
  render passing another callback re-attaches (old one gets null, new one the handle, as in React):
  make callback refs once in setup or outside the render, not inline. A component forwards
  `props.ref` to an element or hands its own handle with `expose(props.ref, handle)`.
- `<ErrorBoundary fallback={(error, reset) => …}>` shows the fallback for children that throw while
  rendering, or whose effects, `onMount` or ref callbacks throw later; the failing subtree's later
  errors are absorbed and it mounts no more, the rest of the app keeps running and `reset()` renders
  the children again. Errors in event handlers are not caught (they reach `onError`).

```tsx
import { Button, Checkbox, Column, Empty, Input, Row, Text, Window, createApp, signal, store } from "@tarve/core";

const state = store({ todos: [] as { id: number; title: string; done: boolean }[], draft: "", loading: false });
const seconds = signal(0);
setInterval(() => { seconds.value++; }, 1000);          // updates the bound Text only

async function reload() {
  state.loading = true;
  const response = await fetch("https://example.com/todos.json");
  state.todos = await response.json() as typeof state.todos;   // store: no app.update() needed
  state.loading = false;
}

function App() {
  return (
    <Window title="Todos" width={480} height={600}>
      <Column flex={1} padding={16} gap={12}>
        <Row gap={8}>
          <Input id="draft" style={{ flex: 1 }} placeholder="What needs doing?" value={state.draft}
            onChange={value => { state.draft = value; }}
            onSubmit={title => { state.todos.push({ id: Date.now(), title, done: false }); state.draft = ""; }} />
          <Button onClick={() => void reload()} disabled={state.loading}>Reload</Button>
        </Row>
        <Text>Open for {seconds}s</Text>
        {state.todos.length === 0
          ? <Empty title="Nothing to do" description="Add a task above." />
          : state.todos.map(todo => (
            <Checkbox key={todo.id} id={`todo-${todo.id}`} label={todo.title} checked={todo.done}
              onCheckedChange={checked => { todo.done = checked; }} />
          ))}
      </Column>
    </Window>
  );
}

createApp(App);
```

## Layout

`View`, `Row` (`direction: "row"`, `align: "center"` by default) and `Column` (`direction: "column"`)
are flex boxes. Shorthand props: `gap`, `padding`, `flex`, `align`, `justify`; everything else goes in
`style`. `Scroll` (and `ScrollArea`, `List`, `VirtualList`) are the only boxes that scroll.

```tsx
<Window title="Notes" width={960} height={640} minWidth={640} minHeight={400}>
  <TitleBar title="Notes" />                     {/* optional: Tarve-drawn title bar */}
  <Row flex={1} align="stretch">
    <Column gap={4} padding={12} style={{ width: 220, background: theme.colors.muted,
      borderWidth: { right: 1 }, borderColor: theme.colors.border }}>
      <Text weight={600}>Folders</Text>
    </Column>
    <Scroll flex={1} padding={24} gap={12}>
      <Text size={20} weight={600}>Title</Text>
      <Text color={theme.colors.mutedForeground} style={{ lineClamp: 2, textOverflow: "ellipsis" }}>Body</Text>
    </Scroll>
  </Row>
</Window>
```

Main `style` keys (numbers are logical px; lengths also take `"50%"` and viewport units such as `"100vh"`):
- Box: `width height minWidth minHeight maxWidth maxHeight flex grow shrink basis aspectRatio padding margin`
  (`padding`/`margin`/`borderWidth` take a number or `{ top, right, bottom, left }`; margin sides take `"auto"`).
- Flex/grid: `direction wrap gap rowGap columnGap align justify alignSelf display` (`"flex" | "grid" | "block" | "none"`),
  `columns rows gridColumn gridRow`; `position: "absolute"` with `top right bottom left zIndex`; `overflow: "hidden"`.
  `align`: `start center end stretch baseline flex-start flex-end`; `justify`: `start center end between around evenly flex-start flex-end` (`align`'s `flex-start`/`flex-end` flip with `wrap: "reverse"`, its `start`/`end` do not).
- Paint: `background` (colour or gradient string/object), `foreground` (text colour), `borderColor`,
  `radius`, `opacity`, `boxShadow`, `textShadow`, `transform`, `cursor`, `pointerEvents`, `userSelect`.
- Filters: `filter` takes a CSS string (`"sepia(60%) blur(2px) hue-rotate(90deg)"`) or a list
  (`[{ grayscale: 1 }, { blur: 2 }]`) of `blur drop-shadow grayscale sepia saturate hue-rotate invert brightness
  contrast opacity`, run in written order (also in `hover`/`focus` state styles; a colourless `drop-shadow()` is
  `currentColor`); `backdropFilter` takes `blur()` and the same colour functions in written order. A childless box
  of plain fills is recoloured per draw; children, drop-shadow, text, images, gradients or clamped overlapping
  colours cost one offscreen layer.
- Text: `fontSize fontWeight fontFamily fontStyle lineHeight` (a multiple, or `"20px"`) `letterSpacing textAlign
  whiteSpace wordBreak overflowWrap textIndent textOverflow` (`clip ellipsis ellipsis-start ellipsis-middle`)
  `lineClamp textTransform textDecoration textDecorationStyle textDecorationColor textDecorationThickness
  textUnderlineOffset`. A run inside text with `background` plus `padding`/`radius` gets a rounded box per
  line it wraps onto (inline code chips). `<TextArea wrap="off">` keeps lines whole and scrolls sideways.
- States and variants: `hover focus focusVisible active disabled groupHover groupActive` (with `group: true`
  on an ancestor) `focusWithin dark first last odd even sm md lg xl 2xl portrait landscape motionReduce`.

`Window` props: `title width height minWidth minHeight maxWidth maxHeight aspectRatio resizable maximized
position frameless backdrop theme visible clickThrough contentProtection allWorkspaces zoom zoomShortcuts
onCloseRequest` (call `event.preventDefault()` to cancel a close). `contentProtection` is Windows-only
(Linux reports an `error`); `aspectRatio` and `allWorkspaces` are Windows and X11. Window state:
`app.onWindowChange(({ change }) => …)` (minimize, restore, maximize, unmaximize, show, hide, move),
`app.setIcon(path)`, `app.setZoom(z)`/`app.zoom()`/`app.onZoomChange`; `app.show({ activate: false })` shows
(and restores) the window without taking the foreground (Windows; macOS still makes it key, X11
activates a restored one; Go: `app.ShowWith`). Windows AppBars: `app.appBar(edge, { size,
overlap })`, `app.onAppBarChange(({ change }) => …)` (`fullscreenOpen fullscreenClose taskbarState position
arrangeStart arrangeEnd`; registers a window that is not docked without reserving space),
`app.taskbarState()`/`app.setTaskbarState({ autoHide })` (Explorer's taskbar, off-thread). More windows:
`app.openWindow(view, { child: true })`, `{ modal: true }` (blocks the first window's input until it
closes) or `{ popup: { anchor: "tray" | { x, y, width?, height? } } }` (frameless, topmost, closes on blur).

App lifecycle: `app.quit()` asks every `app.onQuitRequest(request => …)` (`request.reason`: `app signal
relaunch`; `request.preventDefault()` keeps the app; Ctrl+C/SIGTERM come here, a second signal exits at
once) and returns whether it quits; `app.close()` closes the window without asking. Windows and Linux only
(macOS and Android report them unsupported): `createApp(view, { keepRunning: true })` keeps the app running
when its window closes (`app.show()` opens it again, `app.onLastWindowClosed` hears it);
`app.onSessionEnd(async ({ reason }) => save())` (`logoff shutdown close`) holds the OS session's end until
it settles (Windows: 4 s at most; native requests answer meanwhile; `event.expired` turns true when the hold
ran out), then the app quits; a Linux logout is no session end (SIGTERM only with logind's
KillUserProcesses=yes). `app.relaunch({ cleanup })` quits, starts the program again with the same arguments
from the directory it started in, and exits (`tarve run`/`tarve dev` start it again themselves); `app.closed`
settles after the start (a plugin's `onClosed` or the `cleanup` awaiting it waits forever); a stop signal or an
app error during it runs `cleanup` and starts nothing, and after a stop signal that quit the app it returns false.

## Text and components

`Text` takes `size`, `weight`, `color` and `style`. Controls are controlled: pass the value and
update your state in the callback.

| Component | Key props |
| --- | --- |
| `Button` | `variant` (`default secondary outline ghost destructive`), `size` (`sm default lg`), `disabled`, `onClick` |
| `Pressable` | any clickable box: `onClick onDoubleClick onPointerDown onPointerUp onContextMenu onLongPress onHover disabled focusable` |
| `Input` | `value onChange onSubmit placeholder type` (`text password email number search tel url`) `readOnly maxLength autoFocus onContextMenu`, soft keyboard `inputMode enterKeyHint autoCapitalize autoCorrect spellCheck`, `onSelectionChange` |
| `TextArea` | `value onChange onSubmit submitOnEnter placeholder readOnly followTail autoFocus wrap onContextMenu`, the same keyboard hints and `onSelectionChange` |
| `Checkbox`, `Switch` | `checked label onCheckedChange disabled` (`label` is required) |
| `Select` | `id` (required) `value options={[{ value, label }]} onValueChange placeholder` |
| `RadioGroup` | `value options onValueChange orientation` |
| `Slider` | `value min max step onValueChange label` |
| `Tabs` | `value items={[{ value, label, content }]} onValueChange` |
| `Accordion` | `value items={[{ value, title, content }]} onValueChange` |
| `Modal` / `Dialog` | `open onOpenChange title description footer width`; children are the body |
| `Card` | `title description footer` + layout props |
| `Field` | `label description error required`; wraps one input |
| `Badge`, `Alert`, `Empty`, `Progress`, `Spinner`, `Skeleton`, `Separator` | display |
| `Tooltip`, `Popover`, `DropdownMenu`, `ContextMenu`, `CommandPalette` | popups; `Tooltip`/`DropdownMenu` need an `id` |
| `Table`, `DataTable`, `DataGrid`, `TreeView`, `Sidebar`, `Breadcrumb`, `Pagination` | data and navigation |
| `Icon` | `name` (`check x plus minus search info settings user bell star trash-2 folder …`), `size`, `color` |

Notifications in the window: call `toast("Saved", { tone: "ok", description })` from anywhere; the
app draws and re-renders the toasts itself. Plain HTML-like intrinsics (`<div>`, `<span>`, `<p>`,
`<button>`, `<input>`, `<ul>`, `<table>`…) also work and accept Tailwind classes.

```tsx
let tab = "general", dark = false, size = "m", open = false;

<Window title="Settings" theme={dark ? darkTheme : lightTheme}>
  <Column padding={24} gap={16}>
    <Tabs value={tab} onValueChange={value => { tab = value; }} items={[
      { value: "general", label: "General", content: (
        <Card title="Appearance" description="How the app looks">
          <Switch label="Dark mode" checked={dark} onCheckedChange={value => { dark = value; }} />
          <Field label="Size">
            <Select id="size" value={size} onValueChange={value => { size = value; }}
              options={[{ value: "s", label: "Small" }, { value: "m", label: "Medium" }]} />
          </Field>
        </Card>
      ) },
      { value: "about", label: "About", content: <Badge variant="secondary">v1.0</Badge> },
    ]} />
    <Row gap={8} justify="end">
      <Button variant="ghost" onClick={() => toast("Saved", { tone: "ok" })}><Icon name="check" size={16} />Save</Button>
      <Button variant="destructive" onClick={() => { open = true; }}>Delete…</Button>
    </Row>
    <Modal open={open} onOpenChange={value => { open = value; }} title="Delete project?"
      footer={<Button variant="destructive" onClick={() => { open = false; }}>Delete</Button>}>
      <Text>All files will be removed.</Text>
    </Modal>
  </Column>
</Window>
```

## Events

- Context menu: `Input`, `TextArea` and selectable text open a built-in edit menu (Undo, Redo, Cut, Copy, Paste,
  Delete, Select All; Copy and Select All on text) on a secondary click, the Menu key or Shift+F10; its items do
  what their shortcuts do. `onContextMenu({ x, y, preventDefault })` runs first (window coordinates; from the
  keyboard on any focused element, at a field's caret or the element's centre, or with nothing focused on the
  selected text, under the selection's end): `preventDefault()` keeps the
  built-in menu shut, to show your own (`ContextMenu` does) or none.
- Touch selection (built in, nothing to wire): a finger's long press on a word of an `Input`, `TextArea` or
  selectable text selects it (Android haptic), a tap places the caret; draggable start/end (or caret) handles and
  a floating toolbar with the edit menu's Cut, Copy, Paste and Select All follow the selection. They hide while
  dragging or scrolling and go on blur, typing or a mouse. Test with `fireEvent.tap/longPress/touchDrag` and
  `view.touchSelection()`.
- Pointer: `onClick(event)` (Button, Pressable, intrinsics), `onHover`, `onContextMenu(event)`, `onLongPress`,
  `onPointerMove({ x, y })`, `onPointerLeave`; drag and drop with `draggable onDragStart onDragMove onDragEnd`
  and `onDrop`; files from the OS with `onFileDrop({ paths })`; text, URLs, files and images from other apps with
  `onDataDragEnter({ types, effects }) onDataDragOver onDataDragLeave onDataDrop({ text, urls, paths, image, effect })`
  and `dropEffect` (`copy`/`move`/`link`/`none` refuses); the topmost element under the pointer decides the target
  (nothing behind a non-target overlay or an open modal takes drops or auto-scrolls); drag out to other apps with
  `await app.startDrag(id, { text, urls, paths, image }, { dragImage, effects })` from `onDragStart` → `{ effect }`
  (Windows, macOS). Any drag near a scroll area's edge auto-scrolls it. Tests: `fireEvent.dragOver/drop/dragLeave`.
- Press details on any element: `onPointerDown`, `onPointerUp`, `onPointerCancel`, `onDoubleClick` and `onClick` get
  `{ x, y, windowX, windowY, button, clickCount, detail, pointerType, pressure, tiltX, tiltY, twist, ctrlKey,
  altKey, shiftKey, metaKey }` (`clickCount` counts presses within the system double-click time and distance; 0
  from the keyboard). `onWheel({ deltaX, deltaY, …, preventDefault })`: `preventDefault()` stops the scroll areas
  under the pointer from scrolling by that turn. Double click selects a word, triple click a paragraph, in
  `Input`, `TextArea` and selectable text.
- Values: `onChange`/`onSubmit` (Input, TextArea), `onCheckedChange`, `onValueChange`, `onOpenChange`.
- Text fields from code, as the DOM's `<input>`: `const field = app.textField("name")` (or `textField(id)` inside a
  handler) gives `selectionStart`/`selectionEnd`/`selectionDirection` (read from native; `null` unless the field has
  focus), `setSelectionRange(start, end, direction?)` (focuses it; `(n, n)` places the caret), `select()`,
  `setRangeText(text, start?, end?, selectMode?)` and `insertText(text)`: one undo step and `onChange`, as a paste.
  Offsets are UTF-16, as in JavaScript strings. `onSelectionChange({ start, end, direction })` reports the caret and
  selection moving while the field has focus.
- Soft keyboard: `inputMode` (`text numeric decimal tel email url search none`; `none` keeps Android's closed),
  `enterKeyHint` (`enter done go next previous search send`; the key still sends Enter), `autoCapitalize`,
  `autoCorrect`, `spellCheck`: Android's keyboard and Windows' touch keyboard (`inputMode` only); a field without them
  keeps the default keyboard.
- Keyboard: `onKeyDown(key)` and `onEscape` on fields and on boxes with `focusable`; `onFocus`/`onBlur`;
  `onFocusEnter`/`onFocusLeave({ target, relatedTarget })` on containers (focus came into or left the subtree);
  type-ahead (typing moves to the next item whose name starts with the text, 500 ms to add a character) is built
  into `Select`, menus, `TreeView`, `DataGrid` and `VirtualList` (`typeAheadLabel` + `itemFocusId`), and a container's
  `onTypeAhead({ query, target })` with `typeAheadMatch(query, count, label, from)` adds it to your own list;
  `TreeView`/`DataGrid` `selectionMode="multiple"` take Shift+click/arrows (range), Ctrl/Cmd+click or Ctrl/Cmd+Space
  (toggle) and Ctrl/Cmd+A, reporting the whole selection once per gesture; `DataGrid` columns opt into
  `resizable` (`onColumnResize`), `frozen: "start" | "end"`, `reorderable` (`onColumnReorder`) and `editable`
  (`onCommit`, `validate` — a nonempty message refuses, `undefined` or `""` takes —, `editor`), all controlled:
  keep the widths, order and values and pass them back;
  `app.focus(id, { preventScroll? })`, `app.blur()`; app shortcuts with `app.registerHotkey("Ctrl+S", fn)` (returns the unregister; they fire
  only while a window of the app has focus, never system-wide). A hotkey matches the layout's own key first, then the
  US key at the same place (Russian `Ctrl+С` runs `"Ctrl+С"`, else `"Ctrl+C"`; Hebrew's `/` on Q runs `"Ctrl+Q"`);
  Latin layouts and AltGr characters keep their own keys. While a modal is open, hotkeys wait for it to close unless
  registered with `{ whileModal: true }` (a palette's own toggle: `registerHotkey("Ctrl+K", toggle, { whileModal: true })`).
  A key with a hotkey runs it instead of its own action (a `Space` hotkey does not also scroll or click), as
  `preventDefault` on a browser's keydown; Escape still closes an open modal unless its hotkey is `whileModal`.
  System-wide hotkeys: `await app.registerGlobalHotkey("Ctrl+Alt+K", fn, { description? })` fires whichever app has
  focus and while the app's windows are hidden; it resolves `{ accelerator, supported, registered, code?, error?, trigger? }`
  (`code: "conflict"` when another app holds the keys or this app registered them already, under any accelerator
  meaning the same keys; `"unsupported"` on macOS, Android and a Wayland desktop whose portal lacks GlobalShortcuts;
  `"denied"` when the Wayland dialog is turned down). `app.unregisterGlobalHotkey(accelerator)`,
  `app.unregisterAllGlobalHotkeys()`, which never wait for an open Wayland dialog. Windows `RegisterHotKey`, X11
  `XGrabKey` on every screen, Wayland the XDG GlobalShortcuts portal (the user confirms the keys; `trigger` is what it
  bound; the desktop closing its session or a portal restart unregisters it). Keys resolve through the active layout
  as app hotkeys do; on X11 they follow keyboard mapping changes.
- Interactivity: `disabled` on a `View`/`Row`/`Column`/`<div>`/`<fieldset>` disables every control inside
  (no presses, hover, Tab or activation; read as disabled; dimmed unless `disableAutoDimming`); `inert` on any
  element also hides it from screen readers, search and copy without changing its look.
- Keyboard scrolling, as in a browser: the arrows (a line), Page Up/Down and Space/Shift+Space (a page),
  Home/End and Ctrl/Cmd+Home/End (start/end) scroll the nearest `Scroll`/`VirtualList` around the focused
  node, or with nothing focused the one under the pointer (else around the last focused node, or its
  nearest remaining ancestor once it is gone). It eases like the wheel (at once with reduced motion); End
  follows a variable `VirtualList` to its last row as rows measure taller than the estimate. An area keeps
  the keys until it reaches its edge; only a key pressed there moves the area around it. Fields, tabs,
  grids and buttons keep their keys (a link takes Enter, Space scrolls); a slider takes the arrows,
  Home/End and Page Up/Down (a tenth of its range, at least a step) and leaves Space to scrolling; a
  TextArea moves its caret a page on Page Up/Down and to its start/end on Ctrl/Cmd+Home/End. `focusable` on
  a `Scroll` or `VirtualList` lets the area itself take focus; a focusable box with `onKeyDown` keeps its
  keys from scrolling.
- Layout: `onSize({ width, height })`, `Scroll` `onScroll(offset, max)`; `app.layout(ids)` reads boxes.
- Desktop (`AppHandle`): `openFileDialog({ title, filters })`, `openFilesDialog`, `openFolderDialog`,
  `saveFileDialog({ fileName })`, `notify({ title, body, onClick, image, silent, tag, args })`,
  `onNotificationClick(({ id, args }) => …)` (Windows: also for a click after a restart), `clipboard`, `tray`, `close()`.
- Taskbar and dialogs (Windows, Linux; `{ supported: false }` elsewhere): `setTaskbarProgress(0.4, { state })`,
  `setBadge(3)`, `requestAttention()`, `await messageBox({ message, detail, buttons, defaultId, cancelId, kind, checkbox })`
  → `{ button, checked, supported }`. Linux taskbar calls need `appIdentity`; Linux message boxes use zenity.
- Jump list and thumbnail buttons (Windows; `{ supported: false }` elsewhere): `await setJumpList({ tasks: [{ title, args }],
  categories: [{ title, items }], recent })` → `{ supported, removed, categoriesHidden? }` (categories hidden when the user turned off recent items; items restart the app with `args`; `null` removes it);
  `setThumbnailButtons([{ id, tooltip, icon, onClick }])` (≤ 7), `onThumbnailButton(id => …)`. Linux: package.json
  `tarve.jumpList.tasks` become the `.desktop` actions of `tarve package` (deb, tar).
- Menus: `app.tray({ id, icon, tooltip, menu, onClick, onDoubleClick, onClickAt, onDoubleClickAt, onRightClick, onMenu })`
  (one icon per `id`; `onClickAt`, `onDoubleClickAt` and `onRightClick` get `{ tray, x, y }` in screen px; `handle.rect()` gives the icon's screen
  rectangle on Windows, `supported: false` on Linux). `await app.popupMenu(items, { x, y }?)` opens a
  context menu (at the pointer without a point) and resolves with the chosen id or `null`: Windows' own
  menu, drawn in the window on Linux, rejected on macOS/Android, and while another popup menu of the
  window is open. Items in tray, popup and menu bar menus:
  `{ id, label, accelerator, checked, disabled, onSelect, items }`, `{ type: "radio", group, checked }`,
  `{ type: "separator" }`, and roles `{ role: "edit" }` (a whole Edit submenu) or `{ role: "copy" }`
  etc. that run on the focused field (a tray menu's: in the app's first window); `app.editAction("paste")`
  does the same from a button. `&` in a label marks the access key; `&&` is a literal `&`. Don't change the
  tray menu's items in `onRightClick` (Linux hosts showing it lose the click); labels and `checked` may change.
- Clipboard (`app.clipboard`): `readText`/`writeText`, `readHtml`/`writeHtml(html, { text })`,
  `readImage` (`{ width, height, rgba }`)/`writeImage(bytes | { width, height, rgba })`, `readFiles`/`writeFiles(paths)`;
  writes take `{ sensitive: true }` (kept out of clipboard history, cloud sync and clipboard managers), reads resolve
  `undefined` when the clipboard holds none of that kind, and reject past a paste's limits (16384 px a side, 64 MiB,
  4096 files) or on a path that is not valid Unicode. `onChange(listener)` returns its remover, adds a listener per
  call, and watches only while a listener is added. HTML, images, files, `sensitive` and `onChange` work on Windows and
  Linux (Wayland through XWayland); on macOS and Android they reject, and `onChange` reports
  `{ supported: false, error }` (also when watching stops; listeners are then removed).
- System state (Windows, Linux; macOS answers `{ supported: false, error }`): `setStartAtLogin(enabled, { args })`
  and `startAtLogin()` → `{ supported, enabled, error? }`; `const hold = keepAwake({ display, reason })`, then
  `hold.release()` (Windows Modern Standby: only `display: true` reliably keeps the system out of standby once
  the display would turn off; Linux: logind plus GNOME's session manager, `org.freedesktop.PowerManagement`
  on KDE/Xfce or `org.freedesktop.ScreenSaver`; logind alone holds a desktop's own suspend only from systemd 257); `onPowerChange` (`onBattery`, `event: "suspend" | "resume"`), `onBatteryChange`
  (`level`, `charging`, `chargingTime`, `dischargingTime`; on Windows only on a power source or percentage
  change), `onNetworkChange` (`online`, `metered`), `onMemoryPressure`
  (`low`), `onLocaleChange` (`languages`, `formatLocale`, `region`, CLDR `shortDate`/`shortTime`/…, `hour12`,
  `firstDayOfWeek` 1 Mon…7 Sun, separators, `currency`), `onScreensChange(screens)`. Each listener gets the
  state now, then changes; check `state.supported` first. Nothing is watched while no one listens. One-off
  reads: `powerState()`, `battery()`, `network()`, `locale()`. `Intl` is not changed: pass
  `locale.formatLocale` / `hour12` to `Intl` where the user's formats matter.
- Files (Windows and Linux; `{ supported: false }` on macOS, Android and headless, a failure is
  `error`): `showInFolder(path)`, `moveToTrash(path)` (Recycle Bin / FreeDesktop trash; never
  deletes for good: a drive without a bin answers `error`),
  `fileIcon({ path } | { extension, size })` → `icon` for `<Image src={icon}>`,
  `standardDirectories()` → home, temp, documents, downloads, desktop, pictures, music, videos,
  config, data, cache, appConfig, appData, appCache. Also on `AppHandle`.
- `secureStore` keeps secrets in the Linux keyring (Secret Service) as well; `systemMedia` is an
  MPRIS player on Linux, and `systemMediaSessions()` lists the MPRIS players there.
- Android (`AppHandle`; each resolves `{ supported: false, error }` on Windows, Linux and macOS):
  `vibrate([ms…])`, `hapticFeedback("confirm")` (`{ performed }`), `lockOrientation("portrait")` /
  `unlockOrientation()`, `setSystemBars({ statusBar, navigationBar, behavior: "immersiveSticky", icons,
  edgeToEdge })` (the bars show the app's own pixels on every Android version: pick `icons` that read
  on them, `"light"` over a light app does not), `pickMedia({ media, multiple, max })` → `content://` URIs readable while the app runs
  (`readFileSync` reads them on the QuickJS engine only, not `--runtime bun`; `readContent(uri)` on every
  engine), `onShareReceived((content, { initial }) => …)` (package.json `tarve.android.shareTargets`; none
  declared, shares are ignored; files are cache copies of `content://` streams), `onOpenUrl` for
  `tarve.android.appLinks`; `onOpenFiles` gets cache copies of `content://` documents (`file://` ones
  are refused). The APK declares `VIBRATE` only when the app's code (a Go app's module) names
  `vibrate`/`hapticFeedback`; add `VIBRATE` to package.json `tarve.android.permissions` when a plugin
  or another Go module vibrates (without it `vibrate` answers `{ supported: false }`). `viewport().safeArea` /
  `.insets` (system bars, cutout, keyboard) re-render the views that read them. Package.json
  `tarve.android.adaptiveIcon` / `splash` set the launcher icon and splash screen. On the QuickJS engine
  `WebSocket` and `fs.watch` behave as in Bun/Node, except that `WebSocket` follows no redirects, uses
  no proxy, offers no `permessage-deflate`, trusts only the bundled webpki roots for `wss:` (not user or
  enterprise CAs), fails a message over 100 MiB with close code 1009 and stops reading while unhandled
  messages hold more than that; a `Host` header replaces the URL's, `Sec-WebSocket-*` headers throw.
- Errors: `createApp(App, { onError(event) {} })` receives render/handler/listener failures.

## Theming

Use semantic tokens instead of hard-coded colours so light and dark both work:
`theme.colors.{background card foreground muted mutedForeground border input primary primaryForeground
secondary destructive ring …}`, `theme.space.{xs sm md lg xl xxl}`, `theme.radius.{sm md lg}`.
Pick a theme per window with `<Window theme={darkTheme}>`; derive one with
`createTheme({ colors: { primary: "#2563eb" } }, lightTheme)`. Colours accept hex, `rgb()`, `hsl()`,
a few names and tokens; anything else throws when the view compiles.

```tsx
<View style={{
  background: theme.colors.card, radius: theme.radius.lg, padding: theme.space.lg,
  boxShadow: { y: 2, blur: 6, color: "#0f172a22" },
  hover: { background: theme.colors.muted },
  dark: { borderColor: theme.colors.border, borderWidth: 1 },
  transition: { all: { duration: 160, easing: "easeOut" } },
}} />
<div class="flex flex-col gap-2 p-4 rounded-xl bg-card border border-border hover:shadow-lg">
  <span class="text-sm font-semibold text-foreground">Tailwind classes compile to style</span>
  <Text style={tw("text-xs text-muted-foreground")}>tw() gives a Style for component props</Text>
</div>
```

## Motion

Rust animates; JS sends the new target once. `style.transition` animates `width height top right
bottom left opacity radius` and paint properties (`background`, `foreground`, `borderColor`,
`boxShadow`, `textShadow`, `transform`) on updates and hover/active changes. `motionFrom` gives the
initial numeric values at mount. For exits, keep an `AnimatePresence` rendered and toggle `present`:

```tsx
<View id="panel" motionFrom={{ opacity: 0 }} style={{ width: expanded ? 420 : 280, opacity: 1,
  transition: { width: { duration: 220, easing: "easeOut" }, opacity: { duration: 160 } } }} />
<AnimatePresence id="details" present={detailsOpen} enter={{ opacity: 0 }} exit={{ opacity: 0 }}
  transition={{ opacity: { duration: 180, easing: "easeOut" } }}>
  <Card id="details-card" style={{ opacity: 1 }}><Text>Details</Text></Card>
</AnimatePresence>
```

Easings: `linear ease easeIn easeOut easeInOut spring`, CSS `"cubic-bezier(x1, y1, x2, y2)"` and
`"steps(n, jump-end)"` (Tailwind `ease-[...]`), or a spring that runs until it rests:
`{ type: "spring", stiffness, damping, mass, velocity }` or `{ type: "spring", duration, bounce }`.
`layout` on a node animates its moves between layouts (inserts, removals, reorders, resizes) with
`transition.layout`; text inside is not stretched. `style.spin` rotates continuously (spinners).

## Large lists

`List` mounts every item. `VirtualList` mounts only visible rows; its scroll `offset` is controlled:

```tsx
let offset = 0;
const RowView = memo(({ label }: { label: string }) =>
  <Row padding={{ left: 12 }} style={{ height: 32 }}><Text>{label}</Text></Row>);

<VirtualList id="rows" items={rows} itemHeight={32} offset={offset}
  onScroll={next => { offset = next; }} keyForItem={row => row.id}
  renderItem={row => <RowView label={row.label} />} />

// Variable-height rows (chat, logs): id + estimatedItemHeight + keyForItem are required.
<VirtualList id="messages" items={messages} estimatedItemHeight={52} height={420} offset={chatOffset}
  keyForItem={message => message.id} alignment="bottom" followTail
  onScroll={next => { chatOffset = next; }} renderItem={message => <Text>{message.body}</Text>} />
```

Omit `height` (with an `id`) to fill the parent like `flex: 1`. `app.scrollToItem` scrolls to a row.

## Rich content

`Markdown`, `Code` and `Diff` are native leaves (no children) that stay fast on large documents:

```tsx
<Markdown source={"# Hello\n\n- [x] done"} onLinkClick={href => console.log(href)} />
<Code code={source} language="tsx" showLineNumbers />
<Diff source={unifiedPatch} wordDiff maxLines={80} />
<Diff oldText={before} newText={after} />
```

Markdown is GFM (tables, task lists, fenced code); embedded HTML shows as text. A parent's
`highlight={{ query, activeIndex }}` with `onHighlight` highlights matches inside them.

## Images and assets

```tsx
import logo from "./logo.png" with { type: "file" };   // typed by "@tarve/core/assets"; embedded by tarve build

<Image src={logo} width={64} height={64} fit="contain" />
<Image src="https://example.com/cover.webp" width={152} height={152} fit="cover" fallbackSrc={logo} />
```

`Image` also takes data URLs, encoded bytes and raw RGBA (`{ rgba, width, height, cacheKey }`). URLs load
lazily off the UI thread and show `placeholderBackground` until decoded. Image and media downloads go
through the system proxy (env `HTTPS_PROXY`/`NO_PROXY` first; Windows WPAD/PAC/manual settings; Linux
the desktop portal's resolver) and trust the system's certificate store besides the bundled roots;
macOS and Android: environment proxy and bundled roots only (system proxy and store unsupported). Animated GIF, APNG and WebP
play (frame delays, loop count) while on screen and their window can be seen (not hidden, minimized
or, on Windows, macOS and X11, covered), resuming where they stopped; `paused` holds the frame shown,
and reduced motion shows the first animation frame. SVG (an `Image` or `<Svg>` with
`<text>`/`<tspan>`/`<textPath>`) draws text in the app's fonts (`<Svg>`'s icon stroke applies to it too:
pass `stroke="none"` for plain text), applies `@media (prefers-color-scheme: dark)`
when the window's theme is dark, and takes `currentColor` from the node's `color`. Fonts: `createApp(App,
{ fontFaces: [fontPath] })`, then use the family in `fontFamily`. `<video>`/`<audio>` play media.

## Verify your work

Type-check first (`bunx tsc --noEmit`), then look at the real window. `tarve snapshot` runs the app
without code changes, optionally plays a script after the first frame, saves the last frame as a PNG
and closes the app:

```sh
tarve snapshot <app.tsx> [--outfile app.png] [--script "click:Save;type:Hi;key:Enter;wait:200;capture:mid.png"] [--tree tree.json] [--keep]
```

- Default outfile: the entry's base name with `.png`, in the current directory (`app.tsx` → `./app.png`).
- `--tree tree.json` writes the node tree as JSON: `nodes` lists each node's `id`, `kind`,
  `x y width height`, `text` and `control` (role, label, value); the top-level `focused` and `hovered` hold
  node ids, and `width height scale` describe the window. Use it to check text and geometry exactly.
- `--keep` leaves the window open afterwards; otherwise the app closes.
- Script steps, separated by `;`, each wait until the frame settles:
  `click:<text>` / `hover:<text>` target the node whose text or control label matches (exact first, then
  substring; the smallest box wins); `move:<x>,<y>` moves the pointer to a window point (logical px);
  `down` / `up` press and release (a drag: `move`, `down`, `move`, `up`); `wheel:<px>` scrolls under the
  pointer (positive is down); `type:<text>` types into the **focused** field; `key:<name>` presses a key
  (`Enter Tab Esc Space Backspace Delete Home End PageUp PageDown Up Down Left Right`); `wait:<ms>`
  sleeps; `capture:<path>` saves a PNG mid-script.
- A failing step prints the error (e.g. `tarve-script: no node shows "Save"`), exits with code 1 and
  writes no final PNG. Fix the text or the app, then rerun.
- `type:` needs focus first: give the field `autoFocus`, press `key:Tab`, or click it with
  `move:<x>,<y>;down;up` using coordinates from `--tree`.

The loop after every visible change:
1. `bunx tarve snapshot app.tsx --outfile check.png` (add `--script` to reach other screens, dialogs and
   states; `capture:` each one).
2. Open every PNG and actually look at it: clipped or truncated text, overlapping boxes, content outside
   the window, unreadable contrast (check `dark` too), empty or loading states, misaligned rows,
   unwanted scrollbars, nothing where content should be.
3. Fix, rerun, compare. When done, delete the temporary PNGs and tree JSON files you created.

Built executables accept the same automation: `App.exe --tarve-script="click:Tasks" --tarve-snapshot=shot.png`.

**Automated tests.** Keep the view in its own module (no `createApp` at import) so tests can render it.
`createTestRenderer` drives the real renderer; `@tarve/headless` runs the same tree in WebAssembly with no
window or GPU (`createHeadlessTestRenderer`, `renderToPng`, `matchImageSnapshot`); `@tarve/test` adds
Testing Library-style queries.

```tsx
import { createTestRenderer } from "@tarve/core";

const test = await createTestRenderer(App, { renderer: "cpu", headless: true });
await test.getById("draft").fill("Buy milk");
await test.getById("draft").press("Enter");
await test.getByText("Buy milk").waitFor();
await test.getByRole("button", { name: "Reload" }).click();
await test.capture("todo.png");
test.close();
```

`test.advanceMotion(ms)` steps animations deterministically; `test.waitForIdle()` waits for them to end.

**MCP.** `@tarve/mcp` lets an MCP client see and drive the running app (tree, screenshots, clicks,
typing, logs, metrics, reload). Config: `{ "mcpServers": { "tarve": { "command": "bunx", "args":
["tarve-mcp", "app.tsx"] } } }`. Prefer it over repeated snapshots when it is configured.

## Pitfalls

- No hooks and no React: do not import `react`, do not write `useState`. Module variables, `store()`,
  `signal()`/`computed()`/`effect()`, `component(setup)` and `app.update()` are the whole state model.
  Create effects in a component's setup (or at module level), never in a render: one made in a
  render is made again by every render.
- State changed after an `await` or in a timer does not show until `app.update()` (or use `store()`).
- One `<Window>` root per view; node `id`s must be unique (a duplicate throws). `Select`, `Tooltip`,
  `DropdownMenu`, `AnimatePresence` and variable-height `VirtualList` require an `id`.
- Style keys are Tarve's: text colour is `foreground` (or `Text`'s `color` prop), corners are `radius`,
  `justify: "between"` not `"space-between"`, `lineHeight` is a multiple or `"Npx"`. No `em`, `rem`, `calc()`.
  Intrinsic HTML elements also accept `color`, `backgroundColor`, `borderRadius`, `alignItems`.
- Flex items do not shrink below their content unless `minWidth: 0` / `minHeight: 0`: long text in a
  `Row` overflows otherwise. Give text a width, `flex: 1` plus `minWidth: 0`, or `lineClamp`.
- Only scroll containers scroll. Content taller than the window is cut off unless wrapped in `Scroll`.
- `Row` centres its children vertically by default; pass `align="stretch"` for full-height columns.
- Inputs are controlled: store the value in `onChange`. `type="number"` requires a valid numeric string.
- `Markdown`, `Code` and `Diff` take no children. `VirtualList` needs `offset` updated in `onScroll`.
- `AnimatePresence` must stay rendered; removing the boundary itself skips the exit animation.
- `memo` components must not read module state. Lists need a stable `key`.
- Users resize windows: set `minWidth`/`minHeight`, snapshot at small sizes, and adapt with the
  `sm`/`md`/`lg` style variants or `viewport()` (a view that reads it re-renders on size changes).
