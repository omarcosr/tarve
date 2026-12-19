# @tarve/router

Stack and tab navigation for [Tarve](https://github.com/omarcosr/tarve) apps.

Typed params, guards, back and forward history, keep-alive screens and nested layouts. `examples/router` shows them together.

```tsx
import { Button, Text, Window, createApp } from "@tarve/core";
import { RouterView, Link, createStackRouter, route } from "@tarve/router";

const router = createStackRouter({
  transition: "slide", // "none" (default) | "fade" | "slide" | { push, pop?, transition? }
  routes: {
    home: route("/", () => <Link to="/users/42">User 42</Link>),
    user: route("/users/:id", ({ params, router }) => (   // params: { id: string }
      <Button onClick={() => router.pop()}>Back from {params.id}</Button>
    )),
    notFound: route("*", () => <Text>Not found</Text>),
  },
});

const app = createApp(() => (
  <Window title="App" onCloseRequest={router.onCloseRequest}>  {/* Android back key pops */}
    <RouterView router={router} />                             {/* Escape pops */}
  </Window>
), { pointerEvents: true });                                   // mouse back button
router.attach(app);                                            // Alt+Left (Cmd+[ on macOS), mouse back, renders after async navigations
```

## Stack router

`createStackRouter({ routes, initial?, transition?, beforeEach?, keepAlive?, backOnCloseRequest?, onChange?, onError?, id? })`

- `push(name, params?, { state?, query? })`, `replace(...)`: params typed from the path (`:id` required, `:tab?` optional, `*` splat).
- `pop(count = 1)`, `popToRoot()`, `back()`, `canGoBack()`, `reset(path?)`. At the root, `back()` cancels a navigation waiting on a guard (so does Android's back key, which then stays in the app).
- `forward(count = 1)`, `go(n)` (`go(-2)` back two, `go(1)` forward), `canGoForward()`, `forwardStack`: a pop keeps what it removed for `forward()`, a push clears it, a replace keeps it.
- `navigate("/users/42?tab=posts", { replace? })`: the most specific matching route (static > `:param` > `:param?`, `*` last); `undefined` when nothing matches. Navigating to the screen already on top changes nothing.
- `route` (top, a union discriminated by `name`), `stack`, `lastChange`, `href(name, params)`, `match(path)`, `title(route?)`, `subscribe(listener)`.

## Navigation events

`subscribe(change => …)` hears every committed change, before the next render: `{ action, direction, from, to, removed, at }`, `action` one of `push`, `replace`, `pop`, `forward`, `reset`, `tab` and `direction` one of `forward` (push, forward, a later tab), `back` (pop, an earlier tab), `none` (replace, reset). Transition adapters hook this (`NavigationEvent`) without touching the router.

## Guards

```tsx
const router = createStackRouter({
  routes: {
    home: route("/", Home),
    login: route("/login", Login),
    account: route("/account", Account, { beforeEnter: () => session.signedIn || "/login" }),
    editor: route("/editor", Editor, { beforeLeave: () => !draft.dirty || askToDiscard() }), // a Promise<boolean>
  },
});
const stop = router.beforeEach((to, from, navigation) => { /* navigation.signal aborts if superseded */ });
```

A guard returns nothing or `true` to go on, `false` to cancel, or a path (or `{ to, replace?, state? }`) to go there instead; it may return a promise. They run in this order: `beforeLeave` of the routes and layouts the navigation leaves (innermost first), `beforeEach` (a tab router's, then the stack's), `beforeEnter` of those it enters (outermost first); a layout both routes share runs neither. A navigation that waits is `router.pending`; starting another supersedes it (its late answer is ignored), so the newest one always wins. `await router.settled()` gives the outcome of the last navigation that ended (`done`, `cancelled`, `redirected` when its redirect matched nothing new, `failed`); after a redirect that navigation is the redirect's. A guard that throws fails the navigation and goes to `onError` (default `console.error`). Tab switches (`select`, `back` to a tab, `navigate` into another tab) run guards too. A redirect replaces the screen being left when the navigation was a pop or a replace (popping `/editor` to `/saved` leaves `/`, `/saved`), and is pushed otherwise.

The first route runs its guards too, with `from` undefined: the routes' `beforeEnter` and the `beforeEach` option (`beforeEach()` comes after the router is created). Guards that answer at once decide before `createStackRouter` returns; a redirect starts the stack at its target. While an async one waits, the stack is empty, `router.route` is `undefined` and `<RouterView pending={<Spinner />}>` shows `pending` (default: nothing). If it cancels or fails, nothing shows until the next navigation. A tab router does the same for its initial tab.

## Keep-alive

`keepAlive: true` (or `{ include?, exclude?, max? }`) on a stack or tab router keeps hidden screens mounted while back, forward or another tab can show them again: their component state, scroll positions and inputs survive. Hidden screens have `opacity: 0` and are `inert`, so nothing in them is painted, hit, focused or announced (not even a child with `visibility: "visible"`, nor an open `Modal`, popover or `Select` list, which paint in layers of their own). They stay laid out, so scroll offsets hold, and are not re-rendered until they show again. What a hidden screen binds to a signal still updates while hidden (about 1.3 ms per tick for a 200-node screen, measured headless; a re-render of the app skips hidden screens): stop live sources (timers, streams, subscriptions) in `onDeactivated` and resume them in `onActivated`. `include`/`exclude` take route names (a layout's name covers the routes under it), regular expressions, lists of them or a function. `max` (default 10) bounds the hidden screens, the one shown least recently dropped first. In a screen's `component()` setup, `onActivated(fn)` runs each time it shows again from hiding and `onDeactivated(fn)` each time it is hidden. Without `keepAlive`, only the shown screen is mounted, as before.

Node ids are global to a window, so a screen (or layout) component is mounted once at a time: two mounts of it would render the same ids. Showing it for another entry drops the one kept for the first, which mounts afresh when back shows it again, and a transition does not animate the old one out under the new one (with or without `keepAlive`). That is another entry of the same route (`/users/2` over `/users/1`), and also another route with the same component (`compose: route("/compose", Editor)` over `edit: route("/posts/:id/edit", Editor)`). Different components that use the same node ids clash the same way while both are mounted: give them different ids, or `exclude` one.

## Nested routes

```tsx
const router = createStackRouter({
  routes: {
    home: route("/", Home),
    user: route("/users/:id", UserLayout, {
      children: {
        overview: route("", Overview),                 // index: /users/42
        post: route("posts/:postId", Post),            // /users/42/posts/7, params { id, postId }
        missing: route("*", UserNotFound),             // /users/42/anything-else
      },
    }),
    notFound: route("*", NotFound),
  },
});

function UserLayout({ params }: ScreenProps<{ id: string }>) {
  return (
    <Column style={{ flex: 1 }}>                       {/* the outlet fills what is left */}
      <Text>User {params.id}</Text>
      <Link to="./posts/7">Post 7</Link>               {/* relative to /users/42 */}
      <Outlet />
    </Column>
  );
}
```

A route's `children` show in its screen's `<Outlet />`, their paths joined to its path. Child names join with a dot (`push("user.post", { id, postId })`); a layout's name stands for its index route (`push("user", { id })` opens `user.overview`). The layout stays mounted while navigations change only its child, and the child's frame animates inside the outlet. Children get their layouts' params; `useParams()` in a layout gives its own, `useRoute()` gives the route shown, whose `matches` lists every level (`name`, `pattern`, `path`, `params`). A child without a `title` takes its layout's. A `<Link to>` starting with `.` resolves against the path of the screen it is in, a segment at a time (`"./posts/1"`, `"."`, `".."`, `"../8"`; `resolvePath(to, base)` does the same); other paths start at the root, as before.

## Tab router

`createTabRouter({ tabs: { feed: { title, icon?, routes, initial? }, … }, initialTab?, backBehavior?, reselectToRoot?, transition?, beforeEach?, keepAlive?, onError? })`

Every tab keeps its own stack (`stack(name)`, typed per tab; `current` is the active one). `select(tab)` switches (selecting the active tab pops it to its root); `navigate(path)` finds the tab owning the path, active tab first; `back()` pops the active stack, then returns to the initial tab (`backBehavior: "history"` walks visited tabs, `"none"` stops); `forward()` and `go(n)` move in the active tab's history. Its `beforeEach` guards run for every navigation of every tab; with `keepAlive`, the screens of the tabs not shown stay mounted too, and `keepsAlive` is true: a view of its own that renders the tabs (a transition, say) must not mount a kept screen a second time. Render it with `<TabRouterView router={tabs} placement="bottom" />`, or `<RouterView router={tabs} />` plus your own `<TabBar router={tabs} />`.

## Reading the route

Screens get `{ route, params, router }`. Deeper components call `useRoute()`, `useParams()`, `useRouter()` (the router given to `RouterView`) or `useStack()` while rendering. Tarve has no component context: `RouterView` brackets each screen's subtree with empty marker components, so these read the screen being rendered; outside a `RouterView` they read the router created last.

## Rendering

Navigation inside an event handler renders like any other state change. Outside handlers (a timer, a fetch), `router.attach(app)` makes the router call `app.update()`; without it the router updates the app that last handled an event.

## Back

| Input | How |
| --- | --- |
| Escape | `RouterView` (`backOnEscape`, default on) while the router can go back; popups keep their own Escape. |
| Alt+Left (Cmd+[ on macOS, where Option+Left moves by word) | `router.attach(app)` (`hotkeys` option). |
| Alt+Right (Cmd+] on macOS) | `router.attach(app, { forwardHotkeys: true })`, or a list of shortcuts; off by default. |
| Mouse back button | `router.attach(app)` with `createApp(view, { pointerEvents: true })`; the forward button only with `forwardHotkeys`. |
| Android back key | `<Window onCloseRequest={router.onCloseRequest}>`: native turns it into a close request. |

On Node.js, run apps with `tarve run --runtime node`, which bundles the sources.
