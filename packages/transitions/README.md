# @tarve/transitions

Shared-element and content transitions for [Tarve](https://github.com/omarcosr/tarve) apps, on
the core's own motion: the native `layout` move (FLIP), spring and bezier style transitions,
colour interpolation and `motionFrom`. Nothing in it runs until a component of it renders: an
app that does not import it pays nothing.

```tsx
import { Column, Pressable, Scroll, Text, Window, createApp } from "@tarve/core";
import { createStackRouter, route } from "@tarve/router";
import { SharedElement } from "@tarve/transitions";
import { TransitionRouterView } from "@tarve/transitions/router";

const colours = ["#ef4444", "#22c55e", "#3b82f6", "#eab308"];

const router = createStackRouter({
  routes: {
    list: route("/", ({ router }) => (
      <Scroll style={{ flex: 1 }}>
        <Column gap={8} padding={16}>
          {colours.map((colour, index) => (
            <Pressable key={colour} onClick={() => { router.push("photo", { id: String(index) }); }}>
              <SharedElement id={`photo-${index}`} style={{ width: 56, height: 56, radius: 12, background: colour }} />
            </Pressable>
          ))}
        </Column>
      </Scroll>
    )),
    photo: route("/photos/:id", ({ params }) => (
      <Column>
        {/* The same id: the square flies here from its row, growing and losing its corners. */}
        <SharedElement id={`photo-${params.id}`} style={{ height: 240, radius: 0, background: colours[Number(params.id)] }} />
        <Text>Photo {params.id}</Text>
      </Column>
    )),
  },
});

const app = createApp(() => (
  <Window>
    <TransitionRouterView router={router} type="crossfade" />
  </Window>
));
router.attach(app);
```

The example in [`examples/transitions`](../../examples/transitions) (`bun run --cwd examples transitions`)
has both kinds.

## Shared elements

`<SharedElement id>` takes a `View`'s props. As the view showing one with an id gives way to a
view showing another with the same id, the one shown morphs from the other's place to its own:

- its box (position and size) moves with the native `layout` move, from where the other showed:
  out of a scrolled list or one moving away (scrolls and transforms around it), as from a list
  row to a detail page's header;
- its corners, opacity, background, foreground, border colour and shadow transition to its own
  values (colours interpolate);
- interrupted (going back mid-flight), it turns around from where it is, at the speed it moves.

`transition` sets the timing of all of them (default `SHARED_TIMING`, a 400 ms spring without
bounce); `style.transition` overrides one property. While the view going away still shows, the
element flies above every view as a portal, so neither page's own fade or slide moves it; shared
elements inside it (an avatar in a card) fly with it, each morphing in it. The view going away
keeps a hidden copy of it in its place, without the id, so its layout does not jump. A shared
element of the view going away whose id the view shown does not have stays visible and goes with
its view. The id is the native node's id: unique in the window, among the views shown. Each app
has its own ids: another app's element with the same id is apart.

Which view is the one shown:

- in a `<ContentTransition>`, the child for the current value;
- in a `@tarve/router` screen, the top of its stack, once `routeTransitions(router)` has run
  (`<TransitionRouterView>` runs it);
- elsewhere, `<SharedScope active>` marks a subtree as the view shown (`true`) or going away.
  Scopes nest (a subtree is shown when every scope around it is) and are read through the
  render tree (`closestProps`), so an error thrown inside one leaves nothing behind.

A shared element inside a `memo` or template subtree (a list row) renders again on its own
(`rerender`), the rest of the subtree as it is, when its view changes from shown to going away or
hidden and when another element takes its id or its copies come or go. A subtree reused as it is
keeps the scopes it rendered in: a `<SharedScope>` put around it or taken away at its place is
not seen, so keep the `<SharedScope>` rendered and change `active`.

## Content transitions

```tsx
<ContentTransition value={step} type="slide" direction={forward ? "forward" : "backward"} style={{ height: 160 }}>
  <StepPage step={step} />
</ContentTransition>
```

When `value` changes, the new `children` enter as what showed for the previous value leaves. The
two overlap in one grid cell (the `style` box). The leaving child stays mounted and inert (no
pointer, focus or keys) until every property its exit moves has ended (`onTransitionEnd`), then
it goes, with its shared elements: one changed away from before it moved (two changes in one
frame) ends where it is at the next frame. Changing back to a value whose child is still leaving
turns that child around from where it is, keeping its state.

| `type` | Enter / exit |
| --- | --- |
| `"crossfade"` (default) | fades in / fades out |
| `"slide"` | the new child pushes the old one out: from the end going `forward`, from the start going `backward`; `axis: "vertical"` slides down/up. Horizontal slides mirror right to left (the inherited `textDirection`, `<Direction dir="rtl">`). Clips to its box. |
| `"scale"` | grows in from 92 % and fades in / grows to 108 % and fades out (`backward` reverses) |
| `"none"` | swaps at once |
| `{ forward: { enter, exit }, backward? }` | your own `opacity`, `transform` and `top`/`right`/`bottom`/`left` values (`backward` defaults to `forward` reversed) |

`transition` is the timing (default `DEFAULT_TIMING`, a 300 ms spring without bounce; a
`MotionTransition` such as `{ duration: 200, easing: "ease-out" }`). `transitionSide(type,
direction, { axis, rtl })` gives a type's enter and exit values for your own use.

## @tarve/router

`@tarve/transitions/router` needs `@tarve/router` (an optional peer):

- `routeTransitions(router)` follows a stack or tab router (`router.subscribe`), one follower per
  router: `direction` is the change's own `RouteChange.direction` where the router gives one
  (`"back"` is `"backward"`, `"none"` undefined); else `"forward"` after a push, a `forward` or a
  switch to a later tab, `"backward"` after a pop or a switch to an earlier tab, undefined after a
  replace or a reset, which is not a way back (both cross-fade). `routerTransition({ type, axis, transition })` is the
  `<RouterView transition>` for the last change. It also tells shared elements in the screens
  which screen is the one shown. `dispose()` stops following.
- `<TransitionRouterView router type? axis? transition?>` is a `<RouterView>` whose screens move
  by `type` (default `"slide"`) in the direction of each change. Given a tab router, a tab switch
  moves the same way: the tab going away (its stack's view, inert) stays until it is out, and
  shared elements fly between the two tabs. A tab router that keeps its hidden tabs mounted
  (`keepAlive`, which it tells with `keepsAlive: true`) switches at once: its own view keeps the
  tab going away, hidden, and a second copy would mount its screens twice.

It codes against the router's public API (`subscribe`, `RouteChange`, a tab router's
`stack(name)` and `keepsAlive`). The router's navigation event (a change announced before its screens render,
with its source and target routes) would let the adapter pick the direction and pair the shared
elements of the two routes without reading the stacks while rendering.

## Reduced motion

Under the system's reduced-motion setting (`viewport().reducedMotion`) a shared element lands at
once and content and route changes swap at once: nothing slides, scales or flies.

## Runtimes

TypeScript only; Bun, Node.js and txiki.js run it the same. Its tests use `@tarve/headless`
with a controlled clock (`advanceMotion`): `bun test packages/transitions`.
`bun run bench:transitions` times a window's frames while a shared element flies.
