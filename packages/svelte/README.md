# @tarve/svelte

Svelte 5 components in native Tarve windows. `.svelte` files compile with Svelte's own
compiler (client output, runes, snippets, bindings, transitions' timing) and run on
Svelte's own runtime against a small retained DOM. Each element of that DOM is a
memoized Tarve subtree keyed by its identity and version, so a Svelte update re-renders
only the elements it touched and their ancestors. Every other compiled subtree is
reused without rendering or diffing, and native receives one `patch`/`mutate` per flush.

```svelte
<!-- App.svelte -->
<script lang="ts">
  let count = $state(0);
</script>

<svelte:head><title>Clicked {count}</title></svelte:head>
<div class="p-6 gap-3">
  <button onclick={() => count++}>Clicked {count}</button>
</div>
```

```ts
// main.ts
import { mount } from "@tarve/svelte";
import App from "./App.svelte";
mount(App, { window: { title: "Counter", width: 480, height: 320 } });
```

`tarve run|dev|build` (Bun, Node.js and txiki) compile `.svelte` imports when @tarve/svelte is installed.
Plain `bun main.ts` needs `preload = ["@tarve/svelte/bun-preload"]` in `bunfig.toml`.

- Other bundlers (esbuild, `Bun.build`): `sveltePlugin()` from `@tarve/svelte/plugin`.

Types: `drag-region`, `window-action` and Tarve's elements (`<row>`, `<column>`, `<view>`, `<scroll>`, `<markdown>`, `<titlebar>`) are declared for svelte-check and the Svelte language server (`src/elements.d.ts`, included through `@tarve/svelte`).

## What maps to what

| Svelte | Tarve |
| --- | --- |
| HTML elements | Tarve's HTML intrinsics (`div`, `p`, `button`, `input`, `select`, `form`, `ul`, `audio`…); unknown tags are `div` |
| `<row>`, `<column>`, `<view>`, `<scroll>`, `<text>`, `<markdown>`, `<code>` | the Tarve components of that name |
| `class="…"` | Tailwind utilities, except names the component's `<style>` selects |
| `<style>` | compound, descendant, child and sibling selectors, `:not/:is/:where/:has`, `:nth-child` (with `of S`), `:nth-last-child`, `:nth-(last-)of-type`, `:first/last/only-child`, `:first/last/only-of-type`, `:checked`, `:placeholder-shown`, `:indeterminate`, `:default`, `:read-only/:read-write`, `:valid/:invalid/:user-invalid`, `:in-range/:out-of-range`, `:open`, `:lang()`, `:dir()`, `:any-link/:link` (`:visited`, `:target` match nothing), `:hover/:focus/:focus-within/:active` (an ancestor's hover and press as native group states, its focus followed by script), `::before/::after` (`content` with strings and `attr()`, under their element's hover, press or focus), `::selection` (background), `::placeholder`, nested rules and `&`, `!important`, `@layer`, `@scope` (without `to`), `@supports`, `@property`, `@import` (files and packages, with `layer()`, `supports()` and a media query), `@media` (lists, `not/or`, ranges, size, orientation, `aspect-ratio`, `resolution`, `hover/pointer`, `prefers-*`, `forced-colors`, `display-mode`), `@keyframes` + `animation`, `var()`, `em/rem/vw/vh`, `ch/ex` (half an em), `lh/rlh`, `cm/mm/Q/in/pt/pc`, math (`calc/min/max/clamp`, `round/mod/rem`, `sin/cos/tan/asin/acos/atan/atan2`, `pow/sqrt/hypot/log/exp/abs/sign`, `pi/e/infinity`; a percentage and a length together only as `top/right/bottom/left` or, in `min()/max()/clamp()`, as `width`/`height`, and in `transform`; a grid track takes one of the two, any other declaration with both is ignored), `transform`, `translate/rotate/scale` and `transform-origin` (also animated and transitioned), per-corner and elliptical `border-radius` (corners are circular: each takes the smaller of its two radii), per-side `border-*-width/-style`, `transition-*` and `animation-*` longhands, `linear()` easing in animations, `width/height: fit-content/min-content/max-content`, `grid-row/column-start/-end`, numeric `grid-area`, `flex-flow`, `text-decoration-line`, `background-size`, `overflow-wrap/word-wrap`, `position: static`, `overflow-x/-y` on every block element, `oklch()`, `oklab()`, `lab()`, `lch()`, `hwb()`, `color()`, relative colours, `color-mix()`, `currentColor`, `light-dark()` with `color-scheme`. A colour, paint, shadow, filter or keyword Tarve cannot read is dropped, as CSS drops an invalid one, with a build warning when its value is known then |
| events | click, dblclick, auxclick, mousedown/up, pointerdown/up, mouse/pointer enter/leave/move, wheel, contextmenu, scroll, submit, input/change, focus/blur/focusin/focusout, keydown/keyup (every key), drag/dragstart/dragenter/dragover/dragleave/drop/dragend with `dataTransfer` — on elements, `<svelte:window>` and `<svelte:document>` |
| `contenteditable` | rich text: `<b>`, `<em>`, `<u>`, `<s>`, `<span style>`… style the text in a native text area; typing stays in the element it happened in; `window.getSelection()`, `document.execCommand` (`bold`, `italic`, `underline`, `strikeThrough`, `insertText`, `insertLineBreak`, `delete`, `forwardDelete`), `queryCommandState`, Ctrl+B/I/U |
| bindings | `value` (inputs, `<select>` with any values), `checked`, `group`, `textContent/innerHTML` (`contenteditable`), `clientWidth/Height`, `contentRect`, `innerWidth/innerHeight`, `<audio>`/`<video>` `paused/currentTime/duration/volume/muted`, `videoWidth/videoHeight` |
| layout reads | `getBoundingClientRect` (after ancestor scroll offsets), `offsetTop/Left/Width/Height`, `ResizeObserver`, `IntersectionObserver` (`root`, `rootMargin`, `threshold`; clipped by scroll ancestors and the window), `input.selectionStart/End`. Reads are synchronous like a browser's forced layout: after a change (or in `onMount`) native lays out and answers in ~1 ms |
| `transition:`, `in:`, `out:`, `animate()` | keyframes played at 60 fps, interpolated, with easing, iterations and direction |
| `querySelector(All)`, `matches`, `closest`, `MutationObserver` | over the Svelte DOM |
| `element.focus()`, `<svelte:head><title>` | native focus, the window title (updated live) |
| `<TitleBar>` (`import { TitleBar } from "@tarve/svelte"`) or `mount(App, { window: { titleBar: true } })` | Tarve's custom title bar instead of the native frame, showing the `<svelte:head><title>`; props `title`, `height`, `glass`, `appearance`, `showMinimize/Maximize/Close`, children replace the title. `window-action="minimize\|toggleMaximize\|close"` makes any element a window control, `drag-region` a drag handle |

`bun run smoke:svelte-input` drives a built app with real Windows input (cursor, clicks, wheel, keys)
and checks what the components saw; it moves the mouse while it runs.
