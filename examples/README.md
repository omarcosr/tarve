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
```

The examples cover:

- `counter`: a minimal native app plus global hotkeys, file/folder dialogs, save dialogs, and cancellable `Window.onCloseRequest`.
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
- `glass`: Liquid Glass as in iOS 26. `<Glass>` tab bar, toolbar, search field and settings sheet over a scrolling wallpaper, the `regular`/`clear`/`tinted` variants, dark appearance, and `<TitleBar glass>` as a full bar or a capsule. Windows (D3D11) only; other renderers paint the tints.
- `liquid`: glass that flows. `<Glass merge>` drops fall onto a dock and fuse with it, a lens and an orbiting bead bend the wallpaper, and the pointer carries a drop of its own. Windows (D3D11) only. After the Liquid Glass study by [@v1vendi](https://x.com/v1vendi/status/2109652346481312087).
- `tailwind`: Tailwind utility classes on native views. `className` on `div`/`span`/`p`/headings and `tw("…")` on components, the full colour palette with `/opacity` modifiers, theme tokens (`bg-primary`, `text-muted-foreground`), `hover:`/`active:`/`dark:` variants with a runtime theme switch, gradients (`bg-gradient-to-r from-… via-… to-…`), per-corner radii (`rounded-t-lg`), `gap-x`/`gap-y`, `justify-around`/`justify-evenly`, shadows, rings and typography. No CSS or DOM: classes compile to native styles at the JSX call site.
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
