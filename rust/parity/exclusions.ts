// What of @tarve/core's surface the Rust runtime does not provide, each with why. Everything else
// in rust/parity/inventory.json is required of it (rust/parity/coverage.ts). A key is a path in
// the inventory (`functions.definePlugin`, `appOptions.plugins`, `components.Button.props.x`); a
// trailing `*` matches any rest.
export const EXCLUSIONS: Record<string, string> = {
  // JavaScript plugins: objects of JS functions loaded into the JS runtime, calling native code
  // through the JS runtime's FFI. A Rust app links its plugins in as crates.
  "functions.definePlugin": "defines a JavaScript plugin; Rust plugins are crates linked into the app",
  "functions.isTarvePlugin": "tells JavaScript plugin objects apart",
  "functions.loadPlugins": "loads JavaScript plugin modules",
  "functions.discoverPlugins": "finds JavaScript plugin packages in node_modules",
  "functions.readPluginManifest": "reads a JavaScript plugin package's manifest",
  "functions.hostPluginTarget": "names the build target of a JavaScript plugin's native library",
  "functions.pluginTargetForBuild": "names the build target of a JavaScript plugin's native library",
  "values.PLUGIN_API_VERSION": "the JavaScript plugin API's version",
  "values.PLUGIN_TARGETS": "the JavaScript plugin native library targets",
  "appOptions.plugins": "JavaScript plugin objects (definePlugin)",
  "appHandle.invoke": "calls a JavaScript plugin's command (definePlugin); a Rust plugin is called as a crate",
  // The JS runtimes' FFI to native libraries and threads (Bun FFI, Node and txiki.js bindings).
  "functions.openPluginLibrary": "opens a native library through the JS runtime's FFI; Rust links or loads libraries itself",
  "functions.pointerFunction": "a C function pointer made from a JS function for FFI",
  "values.MAX_POINTER_BUFFERS": "a limit of JS pointer functions",
  "functions.threadsafeCallback": "a JS function native threads may call, through the JS runtime's FFI",
  "functions.threadsafeComObject": "a COM object backed by JS functions, through the JS runtime's FFI",
  "functions.releaseCom": "releases a COM object made by threadsafeComObject",
  "functions.guidBytes": "a GUID's bytes for threadsafeComObject",
  "values.THREADSAFE_MAX_ARGS": "a limit of threadsafeCallback",
  "values.THREADSAFE_MAX_CALLBACKS": "a limit of threadsafeCallback",
  "classes.PluginFfiUnsupportedError": "thrown when the JS runtime has no FFI",
  "classes.BunFfiBridge": "the bridge from Bun to the native library over FFI; Rust calls the library directly",
  "appOptions.bridge": "the JS runtime's bridge to the native library (BunFfiBridge or another NativeBridge)",
  // JavaScript component libraries adapted to Tarve (@tarve/react-icons).
  "appOptions.componentAdapters": "renders components of JavaScript libraries (React icon sets) as Tarve nodes",
  // The TypeScript test renderer: drives a JS app process; the Rust side tests through `tarve::testing`.
  "functions.createTestRenderer": "the TypeScript test renderer",
  "functions.launchTestProcess": "starts a TypeScript test app process",
  "functions.waitFor": "polls a JS promise-returning condition for the TypeScript test renderer",
  "classes.TestRenderer": "the TypeScript test renderer",
  "classes.Locator": "the TypeScript test renderer's node query",
  // Hints to the JS compiler of memoised renders: `view!` compiles markup to Rust ahead of time.
  "functions.markPure": "marks a JS component pure for the auto memo of the TS reconciler",
  "functions.template": "a JS template for the TS reconciler's memo of repeated markup",
  // The TS reconciler renders components again; a Rust component runs once and signals change
  // what depends on them.
  "functions.component": "a component whose setup runs once; every Rust component is one (it runs once)",
  "functions.rerender": "renders a component again; a Rust component runs once and signals update what changed",
  "functions.closestProps": "reads an enclosing component instance's props; Rust components keep none (provide_context/use_context)",
  "functions.memo": "skips re-rendering while props are equal; nothing re-renders in Rust",
  "functions.shallowEqual": "memo's prop comparison; Rust compares with PartialEq",
  // JavaScript's dynamic values.
  "functions.isSignal": "tells a signal from other JS values; a Rust value's type says whether it is a Signal",
  "functions.toRaw": "the plain data under a store's JS proxy; a Rust Store has no proxy (Store::get/with give the data)",
  "classes.LogicalCascade": "the TS reconciler's logical-side bookkeeping; tarve-style resolves logical keys while it compiles a style",
  "values.Style": "a TS namespace: create is an identity for typing, merge is the Style type's merge",
  "values.Theme": "a TS namespace whose create is create_theme (registered) with the Theme type",
};

/** The exclusion covering `path`, if any. */
export function exclusionFor(path: string): string | undefined {
  if (EXCLUSIONS[path] !== undefined) return EXCLUSIONS[path];
  for (const [key, reason] of Object.entries(EXCLUSIONS)) if (key.endsWith("*") && path.startsWith(key.slice(0, -1))) return reason;
  return undefined;
}
