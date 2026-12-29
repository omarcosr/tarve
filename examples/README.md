# Tarve examples

This directory is a standalone Bun consumer project for the `@tarve/core` npm package. The examples import only public package APIs and local media assets; their `tsconfig.json` does not inherit repository configuration.

From the repository root, build the local package and install its tarball into this consumer project:

```powershell
bun run pack
bun run setup:examples
cd examples
bun run check
```

Each example lives in its own folder (`basic/`, `pulse/`, `studio/`, …): the entry file has the folder's name (`pulse/pulse.tsx`) and its views and helpers sit beside it. Shared media are in `assets/`.

Run an example with one of the package scripts:

```powershell
bun run counter
bun run basic
bun run components
bun run forms
bun run intrinsics
bun run large-list
bun run motion
bun run rich-content
bun run diff
bun run studio
bun run performance
bun run bounce
bun run canvas-live
bun run fox
bun run instancing
bun run scene-ui
bun run showcase
bun run editor-minimal
```

The examples cover:

- `counter`: a minimal native app plus global hotkeys, file/folder dialogs, save dialogs, and cancellable `Window.onCloseRequest`.
- `rust-counter`: a pure Rust app on the `tarve` crate, no JavaScript. It needs only Rust, and neither the steps above nor Bun: `cd rust-counter`, then `cargo run`.
- `basic`: core layout, text, buttons, images, scrolling, and common controls.
- `components`: the broader component set, including `TreeView` and `DataGrid`.
- `forms`: input and form controls, including native undo/redo, editor submit handling, and rich file/image clipboard paste payloads.
- `intrinsics`: Tarve JSX intrinsics such as `div`, `span`, `p`, `img`, `input`, `textarea`, `button`, `label`, `select`, `progress`, headings, and lowercase SVG elements.
- `large-list`: virtualized list behavior.
- `motion`: native retained transitions with `motionFrom`, numeric size/opacity/radius animation, easing curves, mid-flight retargeting, `onTransitionEnd`, and `AnimatePresence` enter/exit lifetime handling.
- `rich-content`: GFM Markdown, syntax-highlighted TypeScript, native code line numbers, and generated diffs.
- `studio`: the Tarve Studio app from the launch film. A searchable, sortable `DataGrid`, an **Actions** `DropdownMenu` (open a source file into the `Code` tab, a **Build executable…** `Dialog` that compiles the example with `tarve/build`, a runtime dark/light theme switch), a `Sidebar`, a `Resizable` inspector with `Switch`, `Slider` and `Progress`, and `Tabs` holding `Code`, `Markdown` and `Diff`.
- `performance`: the performance sequence from the launch film. A 100,000-row `VirtualList` whose **Fly to row** button animates the controlled offset to any row, and a card grid that reflows live as you resize the window.
- `bounce`: a stress test. Coloured balls bounce around the window, each one a retained view whose position JS recomputes every frame (`app.requestAnimationFrame`, so up to the display's refresh rate: 120 Hz on such phones) and sets through `left`/`top` signals (no render, compile or diff); **−100 / −10 / +10 / +100** change the count while the meter shows the presented frame rate and the updates JS delivers per second (`js N/s`), so you can push the count until either drops. Each reading also goes to the console (`adb logcat -s tarve` on Android), with the median milliseconds of the native frame phases (`apply`, `layout`, `paint`, `present`, from `app.stats()`). `bun bounce/bounce.tsx 1000` starts with 1,000 balls.
- `canvas-live`: a live dashboard on Canvas 2D. A streaming line chart (four series, a gradient fill, `fillText` axis labels and a `measureText`-sized tooltip at the pointer) and a field of 2,000 particles that flow and scatter from the pointer, each canvas drawn through `app.canvas(id).getContext("2d")` in `app.requestAnimationFrame`, so a frame sends one list of calls per canvas, drawn once on its bitmap, and nothing renders. Each bitmap is its CSS size times the window's device pixel ratio (`app.inspect()`'s `scale`), drawn under that scale, so it stays sharp at any display scale. The header shows the presented frame rate, the JS drawing time and the native paint and present medians (`app.stats()`); **Pause** stops drawing (an idle canvas asks for no frames) and **−500 / +500** change the particle count. `bun canvas-live/canvas-live.tsx 5000` starts with 5,000 particles.
- `fox`: a glTF model viewer on the native 3D renderer. The Khronos sample fox (`assets/models/Fox.glb`, [credits](assets/models/CREDITS.md)) on a ground plane under a shadow-casting directional light, an orbit camera (drag, wheel, right-drag), and controls that switch its animation clip (the names `onLoad` reports), speed and play/pause, with a loading state and the `onError` message. **Fire fox** turns it into a fox of fire with the scene's GPU compute and shaders, in the example's own WGSL (`fox/fire.tsx`, after three.js's `webgpu_volume_fire`): `<model vertices indices>` gives a fluid simulation on 3D `<texture>`s its animated skin, whose triangles heat every cell they pass through; `<compute>` passes carry the heat, lift it, swirl it with noise and keep the flow divergence-free (Jacobi pressure), and a box's `material.shader` ray-marches the result additively under `bloom`. A flickering point light goes with it, the flames stream back as it walks or runs, and they die out when extinguished. **Ice fox** turns it to ice, solid or clear (`fox/frost.tsx`): its body a `material.shader` of frost, cracks, bright edges and glints, and the same simulation breathing a freezing mist off its skin that sinks down its legs and spreads over the ground, alpha-blended by a box drawn by its back faces so the fox hides what lies behind it.
- `instancing`: a 3D stress test. 10,000 cubes in one GPU-instanced `<instances>` grid turned natively by `spin`; hovering highlights a cube and clicking reports its index, **−5000 / −1000 / +1000 / +5000** change the count while the meter shows the presented frame rate and the median native frame phases. `bun instancing/instancing.tsx 50000` starts with 50,000 cubes.
- `scene-ui`: 3D inside ordinary UI, as a product configurator. A rounded, clipped `<scene>` in a layout beside sidebar controls (shape `Select`, colour swatches, metallic and roughness `Slider`s, a turntable `Switch`) that restyle its mesh, and view and size buttons drawn over the scene box that turn and resize it with a native `transition`.
- `glass`: Liquid Glass as in iOS 26. `<Glass>` tab bar, toolbar, search field and settings sheet over a scrolling wallpaper, the `regular`/`clear`/`tinted` variants, dark appearance, and `<TitleBar glass>` as a full bar or a capsule. Windows (D3D11) only; other renderers paint the tints.
- `liquid`: glass that flows. `<Glass merge>` drops fall onto a dock and fuse with it, a lens and an orbiting bead bend the wallpaper, and the pointer carries a drop of its own. Windows (D3D11) only. After the Liquid Glass study by [@v1vendi](https://x.com/v1vendi/status/2109652346481312087).
- `tailwind`: Tailwind utility classes on native views. `className` on `div`/`span`/`p`/headings and `tw("…")` on components, the full colour palette with `/opacity` modifiers, theme tokens (`bg-primary`, `text-muted-foreground`), `hover:`/`active:`/`dark:` variants with a runtime theme switch, gradients (`bg-gradient-to-r from-… via-… to-…`), per-corner radii (`rounded-t-lg`), `gap-x`/`gap-y`, `justify-around`/`justify-evenly`, shadows, rings and typography. No CSS or DOM: classes compile to native styles at the JSX call site.
- `ui-extra`: the `@tarve/ui-extra` gallery, on two pages. Inputs: a range slider, a number input and a stepper, a token field, autocompletes (one loading as you type), a colour picker, a date range picker and a time input, with a locale switch. Commands: a toolbar that moves what does not fit into a More menu as the window narrows, a split button, an editable title, a find bar over the document (Ctrl+F, F3, Shift+F3), a grid view of 100,000 tiles with multiple selection by keyboard, pointer and drag, and shortcut recorders that refuse a shortcut another command takes. Dark and right-to-left switches.
- `editor-minimal`: an editor the app draws, built only on the text client (`textClient`, `onTextInput`, `onComposition`, `onTextCommand`) and text layout (`layoutText`) APIs, as a code or rich text editor package would be. Typing, the IME's composition shown in place with its candidate window at the caret, editing keys as commands (moves by character, word, line, page and document; deletes; undo and redo by typing run), Copy/Cut/Paste, mouse and Shift selection, right-to-left lines that move as they show, words and graphemes as the layout cuts them (double click, Backspace), and what screen readers read (the lines around the caret, at their place in the document, with the visible lines' character boxes). A 100,000-line document by default, laid out a visible line at a time: each line's layout is kept until its text changes and freed once it scrolls out, so a keystroke lays out one line. `bun editor-minimal/editor-minimal.tsx 1000000` opens a million lines; `bun run test:editor-minimal` (repository root) runs its tests and `bun run smoke:editor-minimal` its Windows IME smoke.
- `diff`: an interactive patch review with file sections, search, word-level changes, selectable text, collapsible files, and visible-line limits. **Open .patch / .diff** accepts Git patches and unified diffs up to 8 MB.

Build any example as a standalone Windows executable with the package CLI:

```powershell
bun run tarve build counter/counter.tsx --outfile dist/Counter.exe
bun run tarve build rich-content/rich-content.tsx --outfile dist/RichContent.exe
```

To run the examples against the published package instead of the local build, replace the staged copy with:

```powershell
bun add @tarve/core
```
