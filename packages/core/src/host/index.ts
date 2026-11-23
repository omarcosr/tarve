// The runtime host of this process, selected once: the first adapter whose runtime is present.
import { createBunHost, type BunGlobal } from "./bun.ts";
import { createNodeHost } from "./node.ts";
import { createTxikiHost, type TxikiFfi } from "./txiki.ts";
import type { RuntimeHost } from "./types.ts";

export type { BlockingFd, FfiBackend, HostFfi, HostLibrary, RawDefinitions, RuntimeHost, RuntimeKind } from "./types.ts";
export { HostFfiUnavailableError } from "./types.ts";
export { createBunHost, createNodeHost, createTxikiHost };

interface HostGlobals {
  __tarveTxikiFfi?: TxikiFfi;
  tjs?: { version?: unknown };
  Bun?: BunGlobal;
  process?: { versions?: Partial<Record<string, string>> };
}

/**
 * The adapter for the runtime `scope` belongs to. A QuickJS prelude's FFI comes first: it is
 * defined before any app module runs. Node.js is the fallback, whose FFI reports when it has none.
 */
export function selectRuntimeHost(scope: object = globalThis): RuntimeHost {
  const globals = scope as HostGlobals;
  if (globals.__tarveTxikiFfi) return createTxikiHost(globals.__tarveTxikiFfi, globals.tjs);
  const versions = globals.process?.versions ?? {};
  if (versions.bun && globals.Bun) return createBunHost(globals.Bun, versions.bun);
  return createNodeHost(versions);
}

let selected: RuntimeHost | undefined;

export function runtimeHost(): RuntimeHost {
  return selected ??= selectRuntimeHost();
}

/** Tests: puts `host` in place of the selected adapter (undefined selects again); returns the one replaced. */
export function replaceRuntimeHost(host: RuntimeHost | undefined): RuntimeHost | undefined {
  const previous = selected;
  selected = host;
  return previous;
}
