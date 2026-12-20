import {
  View, batch, closestProps, component, effect, isSignal, onCleanup, rerender, signal, viewport,
  type Child, type MotionTransition, type MotionTransitions, type Signal, type ViewProps,
} from "@tarve/core";
import { jsx } from "@tarve/core/jsx-runtime";
import { scopesAround, type Scope, type ScopeState } from "./scope";

/** A 400 ms spring without bounce: a reversed flight turns around at the speed it moves. */
export const SHARED_TIMING: MotionTransition = { duration: 400, easing: { type: "spring", bounce: 0 } };

/** What morphs: the box (its position and size, natively), its corners, opacity and colours. */
const MORPHED = ["layout", "radius", "opacity", "background", "foreground", "borderColor", "boxShadow"] as const;

export interface SharedElementProps extends Omit<ViewProps, "id"> {
  /**
   * The tag, unique in the app's window: as a view showing the element with this id gives way to
   * another showing one with the same id, the one shown morphs from the other's box, corners,
   * opacity and colours to its own. It is the native id of the one shown. Another app's elements
   * with the same id are apart.
   */
  id: string;
  /** The timing of every morphed property; `style.transition` overrides one. Default `SHARED_TIMING`. */
  transition?: MotionTransition;
}

/** One element instance: in the view shown (the holder of its id) or a copy in another. */
interface Instance {
  alive: boolean;
  /** A copy in a view going away, not one kept hidden: the holder flies while one is. */
  away: boolean;
}

/** The elements of one id: the one in the view shown, and those alive in the others. */
interface Tag {
  holder: Instance | undefined;
  copies: Set<Instance>;
  /** Counts the changes of `holder`, `copies` and their `away`: the elements of the id follow it. */
  changes: Signal<number>;
}

/** The app rendering (core's slot, as `@tarve/router` reaches it): ids are its own, apart from another app's. */
const ACTIVE_APP_KEY = Symbol.for("tarve.activeApp");
const appTags = new WeakMap<object, Map<string, Tag>>();
/**
 * Those of a tree compiled before any app set the slot. Closing an app does not clear it: a tree
 * compiled outside any app after that uses the ids of the app the slot last held.
 */
const looseTags = new Map<string, Tag>();

function tagsOfApp(): Map<string, Tag> {
  const app = (globalThis as Record<symbol, object | undefined>)[ACTIVE_APP_KEY];
  if (app === undefined) return looseTags;
  let tags = appTags.get(app);
  if (tags === undefined) appTags.set(app, tags = new Map());
  return tags;
}

type Children = ViewProps["children"];

/** What a shared element's children render in: whether it, or one around it, flies above every view (its portal carries them). */
const Flight = component<{ flying: Signal<boolean>; children?: Children }>(() => ({ children }) => (children ?? null) as Child);

/** What an element read as it rendered last. */
interface Read {
  tag: Tag;
  scopes: Scope[];
  /** The flight of the shared element around it. */
  carried: Signal<boolean> | undefined;
  /** Reduced motion: it lands at once. */
  still: boolean;
}

function stateOf(scopes: Scope[]): ScopeState {
  let state: ScopeState = "shown";
  for (const scope of scopes) {
    const own = scope.state.value;
    if (own === "hidden") return own;
    if (own === "away") state = own;
  }
  return state;
}

/** What `self` renders with what it read, its tag and its scopes as they are now. */
function look(self: Instance, read: Read): string {
  const { holder, copies } = read.tag;
  // The holder another element in a view shown: it hides as that one shows.
  const held = holder !== undefined && holder !== self && holder.alive;
  if (stateOf(read.scopes) !== "shown") return held ? "hidden" : "showing";
  if (read.still) return "still";
  // An element shown before it goes away as this one takes its id.
  let flies = held;
  for (const copy of copies) if (copy !== self && copy.away) flies = true;
  return flies && !read.carried?.value ? "flying" : "landed";
}

function sameRead(a: Read | undefined, b: Read): boolean {
  if (a === undefined || a.tag !== b.tag || a.carried !== b.carried || a.still !== b.still || a.scopes.length !== b.scopes.length) return false;
  for (let index = 0; index < b.scopes.length; index++) if (a.scopes[index] !== b.scopes[index]) return false;
  return true;
}

/**
 * A view tagged across views. The one in the view shown takes the id, so the native node moves
 * there and animates (`layout`) from where it showed, out of a scrolled or moving list too, to
 * its new box, as its corners, opacity and colours transition to their new values; an
 * interrupted change sends it back from where it is. While a view holding the other copy goes
 * away, it paints above every view, apart from their own motion (a portal), with the shared
 * elements it holds. The view going away keeps a hidden copy in its place, without the id; one
 * no view shown takes stays with its view, as it goes. Under reduced motion it lands at once.
 */
export const SharedElement = component<SharedElementProps>(() => {
  const self: Instance = { alive: true, away: false };
  const tags = tagsOfApp();
  const refresh = rerender();
  /** Whether its children fly with it, for the shared elements among them. */
  const flight = signal(false);
  let read: Read | undefined;
  /** The `read` its effect follows. */
  const following = signal<Read | undefined>(undefined);
  let id: string | undefined;
  let rendered = "";
  const held = new Map<Scope, () => void>();
  // Its id's elements, its views and the element it flies in change apart from its props: when
  // that changes what it renders, it renders again, in a reused memo or template too.
  effect(() => {
    const at = following.value;
    if (at === undefined) return;
    at.tag.changes.value;
    if (look(self, at) !== rendered) refresh();
  });
  const leave = () => {
    const tag = read?.tag;
    if (tag === undefined) return;
    let changed = false;
    if (tag.holder === self) {
      tag.holder = undefined;
      changed = true;
    }
    if (tag.copies.delete(self)) changed = true;
    if (tag.holder === undefined && tag.copies.size === 0) tags.delete(id!);
    if (changed) tag.changes.value++;
  };
  onCleanup(() => {
    self.alive = false;
    batch(leave);
    for (const release of held.values()) release();
  });
  return ({ id: tagId, transition = SHARED_TIMING, style, ref, children, ...props }) => {
    if (!tagId) throw new TypeError("SharedElement requires an id");
    const scopes = scopesAround();
    for (const scope of scopes) if (!held.has(scope)) held.set(scope, scope.hold?.() ?? (() => {}));
    for (const [scope, release] of held) {
      if (scopes.includes(scope)) continue;
      held.delete(scope);
      release();
    }
    const state = stateOf(scopes);
    const carried = closestProps(Flight)?.flying;
    const still = viewport().reducedMotion === true;
    let output!: string;
    batch(() => {
      if (id !== tagId) {
        leave();
        id = tagId;
      }
      let tag = tags.get(tagId);
      if (tag === undefined) tags.set(tagId, tag = { holder: undefined, copies: new Set(), changes: signal(0) });
      let changed = false;
      if (state === "shown") {
        if (tag.copies.delete(self)) changed = true;
        const previous = tag.holder;
        if (previous !== self) {
          // Still in a view shown: it goes away now, or gives its id up for good.
          if (previous !== undefined && previous.alive) {
            tag.copies.add(previous);
            previous.away = true;
          }
          tag.holder = self;
          changed = true;
        }
      } else {
        if (tag.holder === self) {
          tag.holder = undefined;
          changed = true;
        }
        if (!tag.copies.has(self)) {
          tag.copies.add(self);
          changed = true;
        }
        const away = state === "away";
        if (self.away !== away) {
          self.away = away;
          changed = true;
        }
      }
      const next: Read = { tag, scopes, carried, still };
      const now = read = sameRead(read, next) ? read! : next;
      output = rendered = look(self, now);
      flight.value = output === "flying" || (output === "landed" && carried?.value === true);
      if (changed) tag.changes.value++;
      following.value = now;
    });
    const inside = children === undefined ? undefined : jsx(Flight, { flying: flight, children });
    if (output === "showing" || output === "hidden") {
      return jsx(View, { ...props, style: output === "showing" ? style : { ...style, visibility: "hidden" }, children: inside });
    }
    if (output === "still") return jsx(View, { ...props, ref, id: tagId, style, children: inside });
    const own = style?.transition;
    const timing: MotionTransitions = {};
    for (const property of MORPHED) timing[property] = transition;
    return jsx(View, {
      ...props, ref, id: tagId, layout: true,
      ...(output === "flying" ? { portal: true } : {}),
      style: { ...style, transition: isSignal(own) ? own : { ...timing, ...own } },
      children: inside,
    });
  };
});
