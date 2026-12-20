/**
 * Which view a shared element belongs to: the one shown, one going away, or one kept hidden. A
 * view is a scope: an object fixed for its lifetime, whose `state` signal changes. `<SharedScope>`
 * renders its children inside an instance holding its scope, which a shared element finds with
 * `closestProps` while it renders; the router adapter gives `<RouterView>` screens theirs.
 */
import { closestProps, component, signal, type Child, type Signal } from "@tarve/core";
import { jsx } from "@tarve/core/jsx-runtime";

/** `away`: going away (its shared elements may fly from it); `hidden`: kept out of sight (a keep-alive router's hidden tab). */
export type ScopeState = "shown" | "away" | "hidden";

export interface Scope {
  readonly state: Signal<ScopeState>;
  /** The scope around it, when it was made. */
  readonly parent?: Scope;
  /** A shared element uses it from now on; the function returned, when it stops. */
  hold?(): () => void;
}

/** What `<SharedScope>` renders its children in: its scope, the same object for its whole life. */
const Provider = component<{ scope: Scope; children?: Child }>(() => ({ children }) => children ?? null);

let outer: (() => Scope | undefined) | undefined;

/** The scopes of the view being rendered, innermost first (none outside any). */
export function scopesAround(): Scope[] {
  const scopes: Scope[] = [];
  for (let scope = closestProps(Provider)?.scope; scope !== undefined; scope = scope.parent) scopes.push(scope);
  const screen = outer?.();
  if (screen !== undefined) scopes.push(screen);
  return scopes;
}

/** The scope `scopesAround` asks for beyond the `<SharedScope>`s around (the router adapter: the screen rendering's). */
export function setOuterScope(scope: () => Scope | undefined): void {
  outer = scope;
}

export interface SharedScopeProps {
  /** The view shown (true) or one going away (false): its shared elements give their ids to the shown view's. */
  active: boolean;
  children?: Child;
}

/**
 * Marks its children as the view shown or one going away, for the shared elements they hold. A
 * `memo` or template subtree reused as it is keeps the scopes it rendered in: one put around it
 * or taken away at its place is not seen, so keep it rendered and change `active`.
 */
export const SharedScope = component<SharedScopeProps>(() => {
  const scope: Scope = { state: signal<ScopeState>("shown"), parent: closestProps(Provider)?.scope };
  return ({ active, children }) => {
    // Shared elements follow it (their effects), in a reused memo too.
    scope.state.value = active ? "shown" : "away";
    return jsx(Provider, { scope, children });
  };
});
