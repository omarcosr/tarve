// @tarve/plugin-purchases: in-app purchases through the platform's store. Google Play Billing on
// Android, Windows.Services.Store (the Microsoft Store) for MSIX-packaged Windows apps; Linux,
// macOS and unpackaged Windows apps answer an explicit "unsupported". Nothing loads until the
// app first calls a command.
//
//   import { purchasesPlugin } from "@tarve/plugin-purchases";
//   const purchases = purchasesPlugin({ products: [{ id: "coins_100", type: "consumable" }] });
//   const app = createApp(View, { plugins: [purchases] });
//   const store = purchases.client(app);
//   await store.onUpdate(update => { if (update.status === "purchased") deliver(update.purchase); });
//   await store.purchase("coins_100");
import { definePlugin, type PluginContext, type TarvePlugin } from "@tarve/core";
import { failingBackend, type StoreBackend } from "./backend";
import { createPurchases, type PurchasesCommands, type PurchasesOptions } from "./engine";
import { nativeBackend, PURCHASES_CHANNEL, PURCHASES_SYMBOLS } from "./native";
import { PurchasesError } from "./types";

export * from "./types";
export type { StoreBackend, StoreEvent, StorePurchase, StoreUpdate } from "./backend";
export { failingBackend } from "./backend";
export { createPurchases, type FinishOptions, type PurchasesCommands, type PurchasesOptions } from "./engine";
export { createFakeStore, type FakeOutcome, type FakeProduct, type FakePurchaseRecord, type FakeStore, type FakeStoreOptions } from "./fake";
export { PURCHASES_ABI_VERSION, PURCHASES_SYMBOLS } from "./native";

export const PLUGIN_NAME = "@tarve/plugin-purchases";
const VERSION = "0.17.0";

export interface PurchasesPluginOptions extends PurchasesOptions {
  /** The store to use instead of the platform's (tests: `() => createFakeStore(…).backend()`); called once, on first use. */
  backend?: (ctx: PluginContext) => StoreBackend;
}

/** The platform's store, or a backend that answers why there is none. */
export function platformBackend(ctx: PluginContext): StoreBackend {
  const target = ctx.target ?? `${process.platform}-${process.arch}`;
  const unsupported = (reason: string, store?: "microsoft-store" | "google-play") => failingBackend(new PurchasesError("unsupported", reason), store);
  if (target.startsWith("linux-")) return unsupported("In-app purchases are not available on Linux: there is no store purchase API.");
  if (target.startsWith("darwin-")) return unsupported("In-app purchases are not available on macOS: it is not a target of @tarve/plugin-purchases (StoreKit is not implemented).");
  const store = target.startsWith("win32-") ? "microsoft-store" : target.startsWith("android-") ? "google-play" : undefined;
  if (!store) return unsupported(`In-app purchases are not available on ${target}.`);
  try {
    const library = ctx.loadLibrary(PURCHASES_SYMBOLS);
    return nativeBackend({
      store,
      library: library as unknown as Parameters<typeof nativeBackend>[0]["library"],
      emitAddress: ctx.emitAddress(),
      events: listener => ctx.events(PURCHASES_CHANNEL).on(listener),
      // The Store's purchase dialog is owned by the app's window.
      context: store === "microsoft-store" ? () => ({ window: ctx.app.nativeHandle() }) : undefined,
    });
  } catch (error) {
    const failure = error instanceof PurchasesError ? error : new PurchasesError("error", `@tarve/plugin-purchases could not load its native library: ${(error as Error).message}`);
    return failingBackend(failure, store);
  }
}

/** The purchases plugin, for `createApp(View, { plugins: [purchasesPlugin({ products })] })`. */
export function purchasesPlugin(options: PurchasesPluginOptions = {}): TarvePlugin<PurchasesCommands> {
  return definePlugin({
    name: PLUGIN_NAME,
    version: VERSION,
    namespace: "purchases",
    tarvePluginApi: 1,
    root: import.meta.dirname,
    setup(ctx) {
      const { close, ...commands } = createPurchases(() => (options.backend ?? platformBackend)(ctx), options);
      ctx.onClosed(close);
      return commands;
    },
  });
}

/** The plugin with no products declared up front (declare them with `products([{ id, type }])`). */
const purchases = purchasesPlugin();
export default purchases;
