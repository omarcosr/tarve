# @tarve/test

Testing Library-style tests for Tarve apps. `render` runs your view on
[`@tarve/headless`](../headless) — the WebAssembly build of Tarve's native tree, with no window,
GPU or native library — so tests run on any CI machine. Queries read the compiled scene tree
(what `compileTree` produced and the app sent to the native tree); input goes through native hit
testing, focus and the app's own event dispatch, exactly as in a window.

```sh
bun add -d @tarve/test @tarve/headless
```

```tsx
import { afterEach, expect, test } from "bun:test";
import { cleanup, fireEvent, render } from "@tarve/test";
import { App } from "./app";

afterEach(cleanup);

test("counts clicks", async () => {
  const view = await render(<App />);
  await fireEvent.click(view.getByRole("button", { name: "Increment" }));
  expect(view.getByTestId("count").text).toBe("Count: 1");
});
```

`render` is async (it loads the WebAssembly runtime once per process). A view that is not a
`Window` is wrapped in one, 640×480 unless `width`/`height` say otherwise; `theme` sets its theme.
Every other `createHeadlessApp` option works (`scale`, `clock`, `fonts`, `assetRoot`, `onError`…).

## Queries

Every query comes as `getBy*` (one element or throw), `getAllBy*`, `queryBy*` (one or `null`),
`queryAllBy*`, `findBy*` and `findAllBy*` (wait, like `waitFor`):

| Query | Matches |
|---|---|
| `ByText(text)` | The text a Text, Button, Markdown or Code shows |
| `ByRole(role, { name, checked, pressed, selected, expanded, disabled, hidden })` | The first known ARIA `role`, else `control.role`, else the implicit role: `button`, `textbox` (Input, TextArea), `searchbox` (Input type=search), `slider`, `img`, `window`. Elements screen readers skip (`aria-hidden`, `inert`, `display: none`) only with `hidden: true`; the window is always `window` |
| `ByLabel(text)` | A control named by `<label htmlFor>`, a `Field` label, a `Label` in a `Field`, or its own `control.label` (Checkbox, Switch, Slider…) |
| `ByPlaceholder(text)` | An Input or TextArea placeholder |
| `ByDisplayValue(text)` | The current value of an Input or TextArea |
| `ByTestId(id)` | The node id: Tarve has no `data-testid`, give the component an `id` |

`text` is a string (exact after collapsing whitespace), `{ exact: false }` for a case-insensitive
substring, a RegExp, or `(content, element) => boolean`. The accessible name is `control.label`,
then `labelledBy` labels, then a surrounding `Field` label (form controls), then the content of a
button, link, checkbox, tab… A failed query prints the tree. `within(element)` scopes queries to
a subtree; `view.debug()` returns the printed tree.

Elements (`TestElement`) are live and stable: one object per node id, whose `text`,
`textContent`, `value`, `name`, `role`, `checked`, `disabled`, `inert`, `parent`, `children` and `node` (the
compiled `NativeNode`) always read the current tree. `disabled` and `inert` are true when the element or a
container holding it has the prop (a disabled `Column` or `<fieldset>`), as screen readers read it. `isConnected` turns false when the node is gone.

## Events

Every call waits until the app has handled it and re-rendered.

| | |
|---|---|
| `fireEvent.click(el, { via? })` | Pointer move/down/up at the element's centre, a single click (`clickCount` 1) whatever came before (a disabled or covered element gets nothing). `via: "event"` delivers a native `click` to the handler instead |
| `fireEvent.doubleClick(el)` | Two clicks at the element's centre: `onClick` with `clickCount` 1 then 2, then `onDoubleClick`; text under it selects a word |
| `fireEvent.type(el, text, { clear? })` | Focuses and types; `{Enter}`, `{Tab}`, `{Backspace}`, `{ArrowLeft}`… press keys |
| `fireEvent.clear(el)` | Select all, delete |
| `fireEvent.key(key, el?)` | Presses a key, on `el` when given (it gets focus first) |
| `fireEvent.scroll(el, deltaY \| { deltaX, deltaY })` | Mouse wheel over the element |
| `fireEvent.hover(el)` | Moves the pointer over it |
| `fireEvent.contextMenu(el, { via? })` | A secondary click at the element's centre (`via: "keyboard"`: the Menu key with it focused): `onContextMenu` runs, and a text field or selectable text opens its edit menu unless that called `preventDefault()` |
| `fireEvent.chooseMenuItem(action)` | Chooses `undo`, `redo`, `cut`, `copy`, `paste`, `delete` or `selectAll` in the open edit menu, as a click on it does; throws when it is disabled. `view.editMenu()` reads the open menu (items, enabled, where), or null |
| `fireEvent.dragOver(el, data, { offset?, effects? })` | A drag from another app carrying `data` (`{ text, urls, paths, image }`) moves over the element's centre (or `offset` from its top-left): data drop targets get `onDataDragEnter`/`onDataDragOver`, file drop targets their file events; a scroll area whose edge it rests at scrolls as `advance` moves the clock |
| `fireEvent.drop(el, data, { offset?, effects? })` | Drops it there: `onDataDrop` (unless the target's `dropEffect` is `none`), and `onFileDrop` for `paths` |
| `fireEvent.dragLeave(el)` | The drag leaves the window (`el` names the render) |
| `fireEvent.tap(el \| { x, y })` | A finger's tap at the element's centre or a window point: a click; in a text field the caret with its touch handle. On a handle it shows or hides the toolbar, on a toolbar item it runs it |
| `fireEvent.longPress(el \| { x, y })` | A finger held still, then lifted: on text it selects the word, with handles and the floating toolbar |
| `fireEvent.touchDrag(from, { x, y }, { longPress? })` | A finger pressed at `from` (an element's centre or a point) moved to the point before lifting: drags a selection handle; `longPress` holds first (selects a word, then extends by words). `view.touchSelection()` reads the handles and toolbar (items, where), or null |
| `fireEvent.pointerDown(el \| { x, y }, { button?, pointerType?, clickCount? })` | Moves the pointer there and presses `button` (0 primary, 1 middle, 2 secondary) of a `mouse`, `pen` or `touch` pointer |
| `fireEvent.pointerMove(el \| { x, y }, { button?, pointerType? })` | Moves it; with a button held past the 4 px drag threshold, a drag starts (`onDragStart`) |
| `fireEvent.pointerUp(el? \| { x, y }, { button?, pointerType? })` | Releases the button, where the pointer is or after moving there |
| `fireEvent.drag(from, to, { steps?, button?, pointerType? })` | Press at `from`, `steps` moves (default 8), release at `to` (elements' centres or points): past the threshold `onDragStart`, `onDragMove`, `onDrop` on the target under it, `onDragEnd`, a slider or splitter follows, text selects; within it, a click |
| `fireEvent.unhover()` | The pointer leaves the window: what it hovered gets `onHover(false)` |
| `fireEvent.scrollGesture(el, { deltaX?, deltaY? }, { steps? })` | A touchpad's precision scroll in pixels, with the gesture's start and end (overscroll springs back as it ends) |
| `fireEvent.pinch(el \| { x, y }, scale, { steps? })` | Two fingers pinch until the scale is `scale`: `onPinch` with each step |
| `fireEvent.press(chord, el?, { code?, latinLayout?, unmodified?, altGr?, text? })` | A key with modifiers (`"Ctrl+S"`, `"Shift+Tab"`, `"Meta+Z"`, `"A"`) as a desktop window gets it: app hotkeys and menu accelerators first (unless a focused field keeps the key, as Ctrl+C), then focus, the focused control or field, a character key types; `keyboardEvents` apps see `keydown`/`keyup` with `key` and `code`. `code` is the physical key: when the key is a letter of a non-Latin script (`Ctrl+С` at `KeyC`), shortcuts match the US key at that place too; Latin layouts keep their own keys (AZERTY's `Ctrl+A` at `KeyQ` is Ctrl+A). `latinLayout: false` says the layout types no Latin letters, as Windows and macOS tell Tarve: under those `platform`s a key typing punctuation or a digit then means the US key at its place (Hebrew's `/` at `KeyQ` is Ctrl+Q). The key's script is that of what it types with no modifier, `unmodified` (default: the key; Hebrew's `Ctrl+Shift+>` at `Comma` types `ת` unshifted, so it matches `>`, then the US `<`), and a character typed with `altGr` is its own shortcut (`€` at `KeyE`). Native decides all of it, through the WebAssembly runtime |
| `fireEvent.tab({ shift? })` | Tab or Shift+Tab: focus moves to the next or previous control. `view.focused()` reads the focused element |
| `fireEvent.compose(el, preedit, { commit? })` | An IME composition: each text of `preedit` shows composing in turn (no `onChange`), then the IME enters `commit` (default the last; `false` leaves it open) |
| `fireEvent.copy(el?)`, `cut(el?)`, `paste(el?, text?)` | Ctrl+C, Ctrl+X, Ctrl+V in the element (it gets focus) or the focused field, through the clipboard; `paste` with `text` copies it first |
| `fireEvent.native(event)` | Any native event (`{ type: "change", id, value }`…), dispatched like the native tree's |

`fireEvent` works with elements of any open render; `view.fireEvent` also takes node ids.
Pointer, key, scroll, pinch and IME input goes through the native tree as a window's does (hit
testing, drag threshold, focus order, field editing), so what a test sees is what a user gets.

`clipboard` (exported) is the system clipboard of every headless render: Copy, Cut and Paste in
fields, the edit menu (which offers Paste when it holds text) and `app.clipboard` use it.
`clipboard.write({ text, html, files, image })`, `clipboard.read()`; `cleanup()` empties it.

## The rest of the render

- `rerender(ui?)` re-renders (with `ui` in place of the view, keeping state held in your variables).
- `unmount()` closes the app; `cleanup()` closes every open render (use it in `afterEach`).
- `waitFor(callback, { timeout = 1000, interval = 10 })` retries until the callback stops throwing,
  settling every open render before each try. `waitForElementToBeRemoved(() => view.queryByText(…))`.
- `box(el)` the laid-out box from the native tree; `settle()`; `advance(ms)` moves the fake clock
  when one is installed, else the manual motion clock (transitions, spinners).
- `focused()` the element with keyboard focus, or null.
- `app` is the `HeadlessApp` (an `AppHandle`): `inspect()`, `update()`, `capture()`…

## Fake clock

`installClock({ date? })` puts time under the test's control: `setTimeout`, `setInterval`,
`setImmediate`, their `clear`, `Date` and `performance.now()` follow it, and nothing moves until the test moves it.
As in Node.js and Bun, a delay under 1 ms waits 1 ms, and an immediate is due at once: it runs after
the timers due with the one that set it, before those due later.
Renders made while it is installed run on it — transitions, springs, keyframe animations, the
caret, `requestAnimationFrame` and animated images step as it advances — so no test waits for
real time.

```tsx
import { afterEach, expect, test } from "bun:test";
import { cleanup, fireEvent, installClock, render } from "@tarve/test";

afterEach(cleanup); // also uninstalls the clock

test("searches once the user stops typing", async () => {
  const clock = installClock();
  const view = await render(<Search />);
  await fireEvent.type(view.getByRole("searchbox"), "tar");
  await clock.advance(299);
  expect(view.queryByText("Results for tar")).toBeNull();
  await clock.advance(1);
  expect(view.getByText("Results for tar")).toBeTruthy();
});
```

| | |
|---|---|
| `clock.advance(ms, { limit? })` | Moves time on, firing every timer due by then in time order (those due together in the order they were set), each followed by the microtasks it queued, and the animation frames (every 16 ms) on the way; then settles the renders |
| `clock.runAll({ limit? })` | Fires timers until none is left, including those they set; throws after `limit` timers (default 10000) rather than hang on an endless interval or animation |
| `clock.runToFrame()` | Moves time to the next animation frame |
| `clock.elapsed`, `clock.pending` | Time advanced since it was installed; timers waiting |
| `clock.uninstall()` | Puts the real timers back (`cleanup()` does it); pending fake timers are dropped, but open renders' frames and motion go on with the real ones |

`waitFor` and `findBy*` advance the clock by `interval` between tries when one is installed, and
time out on its time. `queueMicrotask` and promises are not faked: they run after each timer, as
in a real event loop. Install the clock before `render`; a render made before it keeps real time.

## Environment

`render(ui, { environment })` sets the system and window the render runs in; `view.setEnvironment(change)`
changes it live, with the events a window gets (`systemAppearance()`, `viewport()` and
`app.onLocaleChange` see the change and the view re-renders). Everything goes with the render, so
the next test starts from the defaults.

```tsx
const view = await render(<App />, { environment: { colorScheme: "dark", reducedMotion: true, locale: "ar-EG", direction: "rtl" } });
await view.setEnvironment({ highContrast: true, width: 320, height: 640, scale: 2 });
```

| Field | |
|---|---|
| `colorScheme` | `"light"` or `"dark"`: what the `"system"` theme, `dark` styles and `colorScheme()` follow |
| `accentColor`, `highContrast`, `forcedColors` | The system accent colour, more contrast (`contrastMore` styles), a forced-colours palette |
| `reducedMotion` | Native skips transitions and springs (they apply at once), `motionReduce` styles apply, `viewport().reducedMotion` reads it |
| `fontScale` | The system text size: native scales text by it |
| `pointer` | `"coarse"` (finger) or `"fine"` (mouse) |
| `locale` | What `app.locale()` reads: a BCP 47 tag (`"ar-EG"`) or `SystemLocale` fields |
| `direction` | The window's `textDirection` (`"rtl"` lays its content out from the right) |
| `theme` | The window's theme |
| `platform` | What `process.platform` says (`"darwin"`, `"linux"`, `"win32"`, `"android"`), for the app's code that branches on it. Process-wide until `cleanup()`. Tarve's own platform behaviour (the default pointer, the title bar, media sessions) reads the real platform as it loaded and does not follow it |
| `width`, `height`, `scale` (`setEnvironment` only; `render` takes them as options) | The window's size and its device pixel ratio |

## Accessibility tree

`view.accessibility` is what screen readers get from the native tree (`native/src/accessibility.rs`):
roles as native exposes them (an Input is `textbox`, a Switch `switch`, a Select `combobox`, a
Dialog `dialog`), plain layout boxes left out with their content in their place, and nothing that
`aria-hidden`, `inert`, `display: none` or an open modal hides.

```tsx
const save = view.accessibility.getByRole("button", { name: "Save", disabled: false });
view.accessibility.getByRole("checkbox", { name: "Remember me", checked: true });
view.accessibility.getByRole("slider", { value: { now: 30, min: 0, max: 100 } });
expect(await view.accessibility.print()).toContain('checkbox "Remember me" [checked]');
expect(view.announcements().map((each) => each.text)).toEqual(["Saved"]);
```

- `getByRole`, `getAllByRole`, `queryBy…`, `queryAllBy…`, `findBy…`, `findAllBy…` take `name`,
  `description`, `value` and the states screen readers read: `checked`, `pressed`, `selected`,
  `expanded`, `disabled`, `level`, `current`, `busy`, `required`, `invalid`, `readOnly`, `live`.
- `node(el)` the element's node (role, name, description, value, states, `focusable`, `live`,
  children), or undefined when screen readers skip it; `tree()` the whole tree with which node has
  focus; `print()` the tree as an outline, `role "name" = value [states]` a line.
- `view.announcements()` lists what screen readers were asked to say, in order: `app.announce`
  texts and each new content of a live region (`aria-live`, `role="alert"`, `status` or `log`, an
  Alert), as `{ text, politeness, id? }`.

The queries of the `Queries` section (`view.getByRole`) keep matching roles as before, hidden
elements included with `hidden: true`.

## Go apps

The harness is not exposed to Go: `@tarve/test` and `@tarve/headless` run the TypeScript host on
the WebAssembly build of the native tree, and the Go host (`go/tarve`) has no headless runtime to
run a view on. The fake clock, input simulation, environment and accessibility queries are for
TypeScript apps only. What a Go app can use is the scripted input underneath: run with
`Options.Debug`, `App.Debug(tarve.S{"type": "input", "action": "scroll", "deltaY": 120, "phase": "start"})`
sends the window the same `input` commands (`scroll`, `pinch`, `imePreedit`/`imeCommit`/`imeCancel`,
`key` with `Copy`/`Cut`/`Paste`) as `app.debug` in TypeScript.

## Image snapshots

`view.snapshot()` returns the current frame as PNG bytes, `view.pixels()` as RGBA.

```tsx
import { toMatchImageSnapshot } from "@tarve/test";

await toMatchImageSnapshot(view, `${import.meta.dirname}/__snapshots__/app.png`, { threshold: 8, maxDifferenceRatio: 0.001 });
```

A missing snapshot is written (on CI, where `CI` is set, it fails). A mismatch writes
`app.actual.png` next to it and throws. `threshold` is the per-channel delta ignored as noise and
`maxDifferenceRatio` the share of pixels allowed to differ; both default to 0 because captures are
deterministic (bundled fonts, frozen clock). `TARVE_UPDATE_SNAPSHOTS=1` rewrites stored images.
As a matcher:

```tsx
import { tarveMatchers } from "@tarve/test";
expect.extend(tarveMatchers);
await expect(view).toMatchImageSnapshot("__snapshots__/app.png");
```

## Test runners and runtimes

The package depends on no test runner: queries and events throw plain `Error`s, `waitFor` retries
on its own timer, and `toMatchImageSnapshot` is a function that throws on a mismatch. Use any
assertion library; `tarveMatchers` is only an adapter for `expect.extend` (Bun, Jest, Vitest).

`node:test` runs unchanged under `bun test` and Node.js, so one file serves both:

```tsx
import { afterEach, test } from "node:test";
import assert from "node:assert/strict";
import { cleanup, fireEvent, render } from "@tarve/test";

afterEach(cleanup);
test("counts", async () => {
  const view = await render(<App />);
  await fireEvent.click(view.getByRole("button", { name: "Increment" }));
  assert.equal(view.getByTestId("count").text, "Count: 1");
});
```

| Runtime | Run | |
|---|---|---|
| Bun 1.4+ | `bun test` | Everything |
| Node.js 26.10+ | `tarve run --runtime node app.test.tsx` (bundles the TSX and the WebAssembly/font files, then runs `node`, which runs the `node:test` tests and exits non-zero on a failure) | Everything |
| txiki.js 26.11 | `tarve build --runtime txiki app.test.tsx`, run the executable | Everything, but no test runner and no `node:assert`: call your tests from a plain script and throw on failure |

See [@tarve/headless](../headless#runtimes). In this repository `bun run smoke:headless-runtimes`
runs the scenarios in `smoke/scenarios.tsx` on all three runtimes (`node --test` for Node.js).

## Limits

- No window: dialogs, tray, notifications and the OS accessibility tree are desktop-only. The
  accessibility tree is built by native's rules from the compiled tree, not read from a platform
  accessibility API; the clipboard is the simulated `clipboard`.
- Queries see the whole compiled tree, including nodes scrolled out of view or clipped; use
  `box(el)` to check what is laid out. Pointer events need the element laid out with a size.
- `onKeyDown` only receives the keys the native tree reports (menus, selects, tree items);
  editing keys go to the focused field.
- `render` is async and `rerender` returns a promise, unlike React Testing Library.
