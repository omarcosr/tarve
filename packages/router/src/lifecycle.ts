import { onCleanup } from "@tarve/core";
import { currentScope } from "./context";
import { keepAliveOf, type KeepAliveHook } from "./keep-alive";

function hook(kind: KeepAliveHook, callback: () => void): void {
  const scope = currentScope();
  if (scope?.frame === undefined) throw new Error(`${kind === "activated" ? "onActivated" : "onDeactivated"} must be called while a screen of a <RouterView> sets up (in component())`);
  const keep = keepAliveOf(scope.navigator);
  onCleanup(keep ? keep.register(scope.frame, kind, callback) : () => {});
}

/**
 * Runs `callback` each time the screen being set up shows again after keep-alive kept it hidden
 * (not when it first mounts: use `onMount`). Call it in a `component()`'s setup; it is removed with
 * the component. A layout's runs when a route under it shows after none did.
 */
export function onActivated(callback: () => void): void {
  hook("activated", callback);
}

/** Runs `callback` each time a navigation hides the screen being set up and keep-alive keeps it mounted. */
export function onDeactivated(callback: () => void): void {
  hook("deactivated", callback);
}
