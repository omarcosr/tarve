import { AnimatePresence, Pressable, Row, Text, View, memo, theme, type MotionTransitions, type MotionValues, type PressableProps, type Style, type VNode, type ViewProps } from "@tarve/core";
import { Fragment, jsx, type Child } from "@tarve/core/jsx-runtime";
import { currentScope, enterScope, leaveScope, scopePath, type RouteScope } from "./context";
import { collides, keepAliveOf, type KeepAlive, type Screenful } from "./keep-alive";
import { frameId } from "./navigation";
import { resolvePath } from "./path";
import type { Screen, ScreenProps, StackRouter } from "./stack";
import type { TabRouter } from "./tabs";
import { resolveTransition, type Navigator, type ResolvedTransition, type Route, type RouterTransition, type TransitionSide } from "./types";

export interface RouterViewProps {
  router: StackRouter<any> | TabRouter<any>;
  /** Escape goes back while the router can (popups and dialogs keep their own Escape). Default true. */
  backOnEscape?: boolean;
  /** Overrides the router's transition. */
  transition?: RouterTransition;
  /** Shown while the router's first route waits on an async guard (`beforeEnter`, `beforeEach`). Default: nothing. */
  pending?: Child;
  id?: string;
  style?: Style;
}

interface ScopeMarkerProps {
  scope: RouteScope;
  depth: { value: number };
}

/** Empty: opens the screen's route scope before its subtree renders. */
function ScopeStart({ scope, depth }: ScopeMarkerProps): VNode {
  depth.value = enterScope(scope);
  return jsx(Fragment, {});
}

/** Empty: closes the scope after the screen's subtree, its last sibling. */
function ScopeEnd({ depth }: ScopeMarkerProps): VNode {
  leaveScope(depth.value);
  return jsx(Fragment, {});
}

const FRAME: Style = { position: "absolute", top: 0, left: 0, right: 0, bottom: 0, opacity: 1, direction: "column" };

/** What one StackView render shares with the `<Outlet>`s of its screens. */
export interface ViewState {
  navigator: Navigator;
  current: Screenful;
  /** The screen the last change hid, while its exit animates. */
  leaving: Screenful | undefined;
  /** Hidden screens kept mounted, the one shown least recently first. */
  kept: readonly Screenful[];
  keep: KeepAlive | undefined;
  motion: ResolvedTransition | undefined;
  side: TransitionSide | undefined;
  /** The last change brought `current` in: it enters from `side.enter`. */
  entering: boolean;
  back: boolean;
  /** The first level where the leaving and current screens differ: the frames that animate. */
  diff: number;
}

function frameNode(
  id: string, style: Style, inert: boolean, scope: RouteScope, screen: Screen, screenProps: ScreenProps<any>, key?: string,
  motionFrom?: MotionValues, onTransitionEnd?: ViewProps["onTransitionEnd"],
): VNode {
  const depth = { value: 0 };
  const props: ViewProps = {
    id,
    style,
    children: [
      jsx(ScopeStart, { scope, depth }),
      jsx(screen, screenProps),
      jsx(ScopeEnd, { scope, depth }),
    ],
  };
  if (inert) props.inert = true;
  if (motionFrom) props.motionFrom = motionFrom;
  if (onTransitionEnd) props.onTransitionEnd = onTransitionEnd;
  return jsx(View, props, key);
}

interface FrameProps {
  id: string;
  style: Style;
  scope: RouteScope;
  screen: Screen;
  screenProps: ScreenProps<any>;
  /** Set on a hidden frame: it renders again only when this changes (the screens kept under it, its exit). */
  hidden: string | undefined;
  /** Set by an AnimatePresence holding the frame, for its View. */
  motionFrom?: MotionValues;
  onTransitionEnd?: ViewProps["onTransitionEnd"];
}

/** Every frame of a keep-alive router: a hidden one is inert and skips rendering until it shows again. */
const KeptFrame = memo(
  ({ id, style, scope, screen, screenProps, hidden, motionFrom, onTransitionEnd }: FrameProps) =>
    frameNode(id, style, hidden !== undefined, scope, screen, screenProps, undefined, motionFrom, onTransitionEnd),
  (previous, next) => previous.hidden !== undefined && previous.hidden === next.hidden,
);

/** Changes older than the transition (plus slack for a busy frame) no longer animate. */
const SLACK_MS = 1000;

const presence = (stack: StackRouter<any>, key: string) => `${stack.id}:${key}`;

/** The screen of a route with no layout, alone in its frame: all a router without keep-alive renders for one. */
function screenFrame(navigator: Navigator, stack: StackRouter<any>, route: Route): VNode {
  const scope: RouteScope = { navigator, stack, route, level: 0, frame: route.key };
  const depth = { value: 0 };
  return jsx(View, {
    id: `${stack.id}-screen-${route.key}`,
    style: { ...FRAME, background: theme.colors.background },
    children: [
      jsx(ScopeStart, { scope, depth }),
      jsx(stack.definition(route.name).screen, { route, params: route.params, router: stack }),
      jsx(ScopeEnd, { scope, depth }),
    ],
  }, route.key);
}

type Role = { kind: "shown" } | { kind: "leaving"; kept: boolean } | { kind: "kept"; signature: string };

function frame(view: ViewState, item: Screenful, level: number, role: Role): VNode {
  const { route, stack } = item;
  const leaf = level >= route.matches.length - 1;
  const match = route.matches[level]!;
  const key = frameId(stack.id, route, level);
  const id = `${stack.id}-screen-${leaf ? route.key : `${match.name}:${match.path}`}`;
  const style: Style = { ...FRAME, background: theme.colors.background };
  const scope: RouteScope = { navigator: view.navigator, stack, route, level, frame: key, view };
  const screen = stack.definition(match.name).screen;
  const screenProps: ScreenProps<any> = { route, params: leaf ? route.params : match.params, router: stack };
  const node = (frameStyle: Style, hidden?: string) => view.keep
    ? jsx(KeptFrame, { id, style: frameStyle, scope, screen, screenProps, hidden }, key)
    : frameNode(id, frameStyle, false, scope, screen, screenProps, key);
  const motion = view.motion;
  // Hidden by opacity, which nothing inside can undo (a child's `visibility: visible` shows
  // through `visibility: hidden`), and inert: no pointer, focus or assistive technology.
  if (role.kind === "kept") return node({ ...style, opacity: 0 }, role.signature);
  const exit = view.side?.exit;
  if (role.kind === "leaving") {
    if (role.kept) {
      // It stays mounted, so no AnimatePresence (which unmounts once the exit ends): its exit
      // ends at opacity 0, at once when the exit leaves opacity alone.
      const transition: MotionTransitions = exit!.opacity === undefined ? { ...motion!.transition, opacity: { duration: 0, delay: motion!.span } } : motion!.transition;
      return node({ ...style, ...exit, opacity: 0, transition }, `exit ${route.key}`);
    }
    return jsx(AnimatePresence, { id: presence(stack, key), present: false, exit: exit!, transition: motion!.transition, children: node(style) }, key);
  }
  if (!motion) return node(style);
  return jsx(AnimatePresence, {
    id: presence(stack, key),
    present: true,
    ...(view.entering && item === view.current && level === view.diff ? { enter: view.side!.enter } : {}),
    exit: exit!,
    transition: motion.transition,
    children: node(style),
  }, key);
}

/**
 * The frames of `level` under the frame `parent` (none at level 0): the shown and leaving ones,
 * then the kept ones, hidden (after them, so lookups in tree order meet what shows first).
 */
function levelFrames(view: ViewState, level: number, parent: string | undefined): VNode[] {
  const under = (item: Screenful | undefined): item is Screenful => item !== undefined && item.route.matches.length > level
    && (parent === undefined || frameId(item.stack.id, item.route, level - 1) === parent);
  const id = (item: Screenful) => frameId(item.stack.id, item.route, level);
  const shown = under(view.current) ? view.current : under(view.leaving) ? view.leaving : undefined;
  const shownId = shown && id(shown);
  const leaving = view.leaving !== shown && under(view.leaving) && id(view.leaving) !== shownId ? view.leaving : undefined;
  const leavingId = leaving && id(leaving);
  let groups: Map<string, Screenful[]> | undefined;
  for (const item of view.kept) {
    if (!under(item)) continue;
    const group = (groups ??= new Map()).get(id(item));
    if (group) group.push(item);
    else groups.set(id(item), [item]);
  }
  const frames: VNode[] = [];
  const shownFrame = shown && frame(view, shown, level, { kind: "shown" });
  if (leaving) {
    const exiting = frame(view, leaving, level, { kind: "leaving", kept: groups?.has(leavingId!) ?? false });
    // Lower in the stack first: a pop keeps the order the push rendered.
    frames.push(...(view.back ? [shownFrame!, exiting] : [exiting, shownFrame!]));
  } else if (shownFrame) {
    frames.push(shownFrame);
  }
  if (!groups) return frames;
  for (const [key, group] of groups) {
    if (key === shownId || key === leavingId) continue;
    frames.push(frame(view, group[group.length - 1]!, level, { kind: "kept", signature: group.map(item => item.route.key).join(" ") }));
  }
  return frames;
}

/** The frames of the stack's shown route, the one a recent change hid while it animates out, and the kept ones. */
function stackFrames(stack: StackRouter<any>, navigator: Navigator, keep: KeepAlive | undefined, transition: RouterTransition | undefined, current: Route): VNode[] {
  const motion = transition !== undefined
    ? resolveTransition(transition)
    : resolveTransition(stack.definition(current.name).transition) ?? stack.transition;
  if (!motion && !keep && current.matches.length === 1) return [screenFrame(navigator, stack, current)];
  const change = stack.lastChange;
  const from = motion && change && change.from && change.to.key === current.key && Date.now() - change.at < motion.span + SLACK_MS ? change.from : undefined;
  // Not when the shown route mounts its screen again (`/users/2` over `/users/1`): their node ids would clash.
  const leaving = from && from.key !== current.key && !collides({ route: from, stack }, { route: current, stack }) ? from : undefined;
  const back = change?.direction === "back";
  if (motion && !keep && current.matches.length === 1 && (!leaving || leaving.matches.length === 1)) {
    const side = back ? motion.pop : motion.push;
    const shown = jsx(AnimatePresence, {
      id: presence(stack, current.key),
      present: true,
      ...(from ? { enter: side.enter } : {}),
      exit: side.exit,
      transition: motion.transition,
      children: screenFrame(navigator, stack, current),
    }, current.key);
    if (!leaving) return [shown];
    const exiting = jsx(AnimatePresence, {
      id: presence(stack, leaving.key),
      present: false,
      exit: side.exit,
      transition: motion.transition,
      children: screenFrame(navigator, stack, leaving),
    }, leaving.key);
    // Lower in the stack first: a pop keeps the order the push rendered.
    return back ? [shown, exiting] : [exiting, shown];
  }
  let diff = 0;
  if (leaving) while (frameId(stack.id, leaving, diff) === frameId(stack.id, current, diff)) diff++;
  return levelFrames({
    navigator,
    current: { route: current, stack },
    leaving: leaving && { route: leaving, stack },
    kept: keep?.kept ?? [],
    keep,
    motion,
    side: motion && (back ? motion.pop : motion.push),
    entering: from !== undefined,
    back,
    diff,
  }, 0, undefined);
}

function StackView({ stack, navigator, keep, backOnEscape, transition, pending, id, style }: {
  stack: StackRouter<any>;
  navigator: Navigator;
  keep: KeepAlive | undefined;
  backOnEscape: boolean;
  transition: RouterTransition | undefined;
  pending: Child;
  id: string | undefined;
  style: Style | undefined;
}): VNode {
  const current = stack.route as Route | undefined;
  const props: ViewProps & { onEscape?: () => void } = {
    ...(id ? { id } : {}),
    style: { flex: 1, position: "relative", overflow: "hidden", minWidth: 0, minHeight: 0, ...style },
    children: current ? stackFrames(stack, navigator, keep, transition, current) : pending,
  };
  if (backOnEscape && navigator.canGoBack()) props.onEscape = () => { navigator.back(); };
  return jsx(View, props);
}

/** Renders the router's current screen; pushes and pops animate when the router has a transition. */
export function RouterView({ router, backOnEscape = true, transition, pending, id, style }: RouterViewProps): VNode {
  const stack = router.kind === "tabs" ? router.current : router;
  const keep = keepAliveOf(router);
  return jsx(StackView, {
    stack,
    navigator: router,
    keep,
    backOnEscape,
    transition,
    pending,
    id,
    style,
    // Kept screens of every tab live under one view: a tab switch must not remount it.
  }, router.kind === "tabs" && !keep ? `${router.id}-${router.active}` : router.id);
}

export interface OutletProps {
  id?: string;
  /** Default: fills its parent (`flex: 1`); the child screens fill it. */
  style?: Style;
}

/** Where a layout shows its child route (the route under it that matched). */
export function Outlet({ id, style }: OutletProps): VNode {
  const scope = currentScope();
  if (!scope || scope.frame === undefined || scope.level === undefined) {
    throw new Error("<Outlet> shows a layout's child route: render it in a route's screen, inside <RouterView>");
  }
  return jsx(View, {
    ...(id ? { id } : {}),
    style: { flex: 1, position: "relative", overflow: "hidden", minWidth: 0, minHeight: 0, ...style },
    // A route with no layout has no child to show (it renders without a ViewState).
    children: scope.view ? levelFrames(scope.view, scope.level + 1, scope.frame) : [],
  });
}

export interface TabBarProps {
  router: TabRouter<any>;
  id?: string;
  style?: Style;
}

/** The buttons of a tab router: one per tab, the active one selected. */
export function TabBar({ router, id, style }: TabBarProps): VNode {
  const c = theme.colors;
  return jsx(Row, {
    id: id ?? `${router.id}-bar`,
    gap: 4,
    control: { role: "tablist" },
    style: { padding: 4, background: c.muted, ...style },
    children: router.tabs.map((name: string) => {
      const selected = name === router.active;
      const icon = router.definitions[name]?.icon as Child;
      return jsx(Pressable, {
        id: `${router.id}-tab-${name}`,
        control: { role: "tab", label: router.title(name), selected },
        onClick: () => router.select(name),
        flex: 1,
        style: {
          height: 40, gap: 6, direction: "row", align: "center", justify: "center", radius: theme.radius.md,
          background: selected ? c.card : "#00000000",
          hover: { background: selected ? c.card : c.secondaryHover },
        },
        children: [
          icon ?? null,
          jsx(Text, { size: 13, weight: selected ? 600 : 500, color: selected ? c.foreground : c.mutedForeground, children: router.title(name) }),
        ],
      }, name);
    }),
  });
}

export interface TabRouterViewProps extends Omit<RouterViewProps, "router"> {
  router: TabRouter<any>;
  /** Default `"bottom"`. */
  placement?: "top" | "bottom";
}

/** The active tab's stack with a tab bar. */
export function TabRouterView({ router, placement = "bottom", id, style, ...rest }: TabRouterViewProps): VNode {
  const bar = jsx(TabBar, { router }, "bar");
  const content = jsx(RouterView, { router, ...rest }, "content");
  return jsx(View, {
    ...(id ? { id } : {}),
    style: { flex: 1, direction: "column", minHeight: 0, ...style },
    children: placement === "top" ? [bar, content] : [content, bar],
  });
}

export interface LinkProps extends Omit<PressableProps, "onClick" | "control" | "children"> {
  children?: Child;
  /** A path: `/users/42?tab=posts`. Starting with `.`, relative to the path of the screen it is in: `"./posts"`, `"../settings"`, `"."`. */
  to: string;
  replace?: boolean;
  state?: unknown;
  /** Default: the router of the screen being rendered, else the last router created. */
  router?: Navigator;
  /** Accessible label; default: the text of the children. */
  label?: string;
  onClick?: () => void;
}

function textOf(child: Child): string {
  if (Array.isArray(child)) return child.map(textOf).join("");
  if (child == null || typeof child === "boolean") return "";
  if (typeof child === "string" || typeof child === "number") return String(child);
  return textOf(child.props.children);
}

function plainText(child: Child): boolean {
  if (child == null || typeof child === "boolean" || typeof child === "string" || typeof child === "number") return true;
  return Array.isArray(child) && child.every(plainText);
}

/** An in-app link: navigates the router instead of opening a URL. */
export function Link({ to: link, replace, state, router, label, children, style, disabled, onClick, ...props }: LinkProps): VNode {
  const scope = currentScope();
  const target = router ?? scope?.navigator;
  if (!target) throw new Error("<Link> needs a router: render it inside <RouterView> or pass router");
  const to = scope && link.startsWith(".") ? resolvePath(link, scopePath(scope)) : link;
  const accessible = (label ?? textOf(children)).trim();
  const foreground = disabled ? theme.colors.disabledForeground : theme.colors.primary;
  return jsx(Pressable, {
    ...props,
    disabled,
    control: accessible ? { role: "link", label: accessible } : { role: "link" },
    style: { foreground, ...style },
    children: plainText(children) ? jsx(Text, { style: { textDecoration: "underline" }, color: foreground, children }) : children,
    onClick: () => {
      if (disabled) return;
      onClick?.();
      target.navigate(to, { ...(replace ? { replace } : {}), ...(state !== undefined ? { state } : {}) });
    },
  });
}

/** Same as `Link`, for files that also use core's (external) `Link`. */
export const RouterLink = Link;
