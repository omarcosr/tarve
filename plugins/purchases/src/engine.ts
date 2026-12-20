// The purchase logic every store shares, over a StoreBackend: a lazy connection, the app's
// product types, purchase outcomes and store changes as updates (each state of a purchase
// once per run), purchases left unfinished by an earlier run, finish/acknowledge/consume,
// restore and entitlements.
import type { StoreBackend, StorePurchase, StoreUpdate } from "./backend";
import { PurchasesError, type Availability, type Product, type ProductRequest, type ProductType, type Purchase, type PurchaseOptions, type PurchaseUpdate, type StoreIdKeyOptions } from "./types";

export interface PurchasesOptions {
  /**
   * The products the app sells. Their types decide what `finish` does (Google Play cannot tell
   * a consumable from a non-consumable), and `products()` without arguments queries them.
   * Products passed to `products(list)` are added.
   */
  products?: readonly ProductRequest[];
}

export interface FinishOptions {
  /** Consume (true) or acknowledge (false) regardless of the product's declared type. */
  consume?: boolean;
}

/** The plugin's commands (`purchases.client(app)` calls them through the app). */
export type PurchasesCommands = {
  /** Whether purchases work here and, when not, why. Connects to the store. */
  availability(): Promise<Availability>;
  /** The store's details of `requests` (default: the products the plugin was given); unknown ids are left out. */
  products(requests?: readonly ProductRequest[]): Promise<Product[]>;
  /**
   * Starts the store's purchase flow and resolves with its outcome, which `onUpdate` listeners
   * also receive. Rejects when the flow cannot start (no store, a product the store does not sell).
   */
  purchase(productId: string, options?: PurchaseOptions): Promise<PurchaseUpdate>;
  /**
   * Every purchase update: purchase outcomes, and changes the store reports (a pending purchase
   * completing). Adding the first listener connects and reports, once, the purchases an earlier
   * run left unfinished (the app closed mid-purchase, a pending purchase completed meanwhile).
   * Returns the listener's removal.
   */
  onUpdate(listener: (update: PurchaseUpdate) => void): () => void;
  /**
   * Tells the store the app delivered the purchase: consumes a consumable, acknowledges the rest
   * (Google Play refunds purchases left unacknowledged for three days). Verify the purchase on
   * your server before delivering it.
   */
  finish(purchase: Purchase, options?: FinishOptions): Promise<Purchase>;
  acknowledge(purchase: Purchase): Promise<Purchase>;
  consume(purchase: Purchase): Promise<Purchase>;
  /** Asks the store again for the user's purchases (after a reinstall, on another device) and reports unfinished ones as updates. */
  restore(): Promise<Purchase[]>;
  /** What the user owns now: purchased non-consumables and active subscriptions. */
  entitlements(): Promise<Purchase[]>;
  /** Microsoft Store: a Microsoft Store ID key for your server (the collection and purchase services). */
  storeIdKey(options: StoreIdKeyOptions): Promise<string>;
};

const TYPES: readonly ProductType[] = ["consumable", "non-consumable", "subscription"];

export function createPurchases(backend: () => StoreBackend, options: PurchasesOptions = {}): PurchasesCommands & { close(): void } {
  const types = new Map<string, ProductType>();
  const details = new Map<string, Product>();
  /**
   * The last state each purchase was seen in, by token, when (a counter of changes), and whether
   * that state was reported (a purchase finished before this run is seen without a report).
   */
  const known = new Map<string, { state: "pending" | "purchased" | "finished"; productId: string; version: number; reported: boolean }>();
  let version = 0;
  /** The store's purchases were read once: what was finished then belonged to the user before this run. */
  let baselined = false;
  const listeners = new Set<(update: PurchaseUpdate) => void>();
  /** Purchase updates while no listener was registered, the latest of each purchase, for the next listener. */
  const unreported = new Map<string, PurchaseUpdate>();
  /** What finish did to each purchase in this run, so a second finish does not reach the store again. */
  const settled = new Map<string, { consumed: boolean; done: Promise<void> }>();
  let store: StoreBackend | undefined;
  let offUpdates: (() => void) | undefined;
  let connection: Promise<void> | undefined;
  let started = false;

  const declare = (requests: readonly ProductRequest[]) => {
    for (const request of requests) {
      if (!request || typeof request.id !== "string" || !request.id || !TYPES.includes(request.type)) {
        throw new TypeError(`A product is { id: string, type: "consumable" | "non-consumable" | "subscription" }, got ${JSON.stringify(request)}`);
      }
      types.set(request.id, request.type);
    }
  };
  declare(options.products ?? []);

  const backendOf = (): StoreBackend => {
    if (!store) {
      store = backend();
      offUpdates = store.onUpdate(update => {
        if (update.status === "changed") sync().catch(failed);
        else for (const each of updates(update)) deliver(each);
      });
    }
    return store;
  };
  const connected = async (): Promise<StoreBackend> => {
    const current = backendOf();
    connection ??= current.connect().catch(error => {
      connection = undefined;
      throw error;
    });
    await connection;
    return current;
  };

  const toPurchase = ({ kind, ...purchase }: StorePurchase): Purchase => ({
    ...purchase,
    // An undeclared one-time product is acknowledged, never consumed: it stays owned rather than lost.
    type: kind === "one-time" ? types.get(purchase.productId) ?? "non-consumable" : kind,
  });

  const updates = (update: StoreUpdate, productId?: string): PurchaseUpdate[] => {
    if ("purchases" in update) {
      return update.purchases.map(purchase => ({ status: update.status, productId: purchase.productId, purchase: toPurchase(purchase) }) as PurchaseUpdate);
    }
    const id = update.productId ?? productId;
    if (update.status === "failed") return [{ status: "failed", ...id !== undefined ? { productId: id } : {}, error: update.error }];
    return [{ status: update.status, productId: id ?? "" }];
  };

  const notify = (targets: Iterable<(update: PurchaseUpdate) => void>, update: PurchaseUpdate): void => {
    for (const listener of [...targets]) {
      try {
        listener(update);
      } catch (error) {
        // A listener's own failure is the app's: it surfaces as an uncaught error, after the others ran.
        queueMicrotask(() => { throw error; });
      }
    }
  };

  /**
   * Reports an update to the listeners, unless it is a purchase state already reported. `snapshot`:
   * the update comes from a list of purchases asked for at that version, which a purchase that
   * changed since then is newer than; a purchase already finished in the first such list is the
   * user's from before this run, and only recorded. Without listeners, purchase updates wait for
   * the next one.
   */
  const deliver = (update: PurchaseUpdate, snapshot = Infinity): void => {
    if (update.status === "purchased" || update.status === "pending") {
      const { token } = update.purchase;
      const state = update.purchase.finished ? "finished" : update.purchase.state;
      const fresh = snapshot === Infinity;
      const entry = known.get(token);
      if (entry && (entry.version > snapshot || (entry.state === state && (entry.reported || !fresh)))) return;
      // The Microsoft Store lists a consumable by its add-on: unfinished again, it was bought again.
      if (entry?.state === "finished" && state !== "finished") settled.delete(token);
      const reported = fresh || state !== "finished" || baselined;
      known.set(token, { state, productId: update.productId, version: ++version, reported });
      if (!reported) return;
      if (!listeners.size) {
        unreported.set(token, update);
        return;
      }
    } else if (!listeners.size) {
      return;
    }
    notify(listeners, update);
  };
  const failed = (error: unknown) => deliver({ status: "failed", error: error instanceof PurchasesError ? error : new PurchasesError("error", String((error as Error)?.message ?? error)) });

  /**
   * The store's purchases; the ones not yet reported in their state are reported, and a pending
   * purchase that is gone (the buyer never paid) as cancelled.
   */
  const sync = async (): Promise<Purchase[]> => {
    const current = await connected();
    const snapshot = version;
    const owned = (await current.owned()).map(toPurchase);
    const tokens = new Set(owned.map(purchase => purchase.token));
    for (const [token, entry] of known) {
      if (entry.state !== "pending" || entry.version > snapshot || tokens.has(token)) continue;
      known.delete(token);
      if (unreported.delete(token)) continue;
      deliver({ status: "cancelled", productId: entry.productId });
    }
    for (const purchase of owned) deliver({ status: purchase.state, productId: purchase.productId, purchase } as PurchaseUpdate, snapshot);
    baselined = true;
    return owned;
  };

  const finish = async (purchase: Purchase, consume: boolean): Promise<Purchase> => {
    if (!purchase || typeof purchase.token !== "string") throw new TypeError("finish takes a Purchase from an update, restore() or entitlements()");
    if (purchase.state === "pending") throw new PurchasesError("pending", `The purchase of ${purchase.productId} is pending: finish it once it is purchased.`);
    const { token } = purchase;
    const previous = settled.get(token);
    if (previous && (previous.consumed || !consume)) {
      await previous.done;
      return { ...purchase, finished: true };
    }
    const done = (async () => {
      const current = await connected();
      if (consume) await current.consume(purchase);
      else if (!purchase.finished) await current.acknowledge(purchase);
    })();
    settled.set(token, { consumed: consume, done });
    try {
      await done;
    } catch (error) {
      if (settled.get(token)?.done === done) settled.delete(token);
      throw error;
    }
    known.set(token, { state: "finished", productId: purchase.productId, version: ++version, reported: true });
    unreported.delete(token);
    return { ...purchase, finished: true };
  };

  return {
    async availability() {
      try {
        const current = await connected();
        return { supported: true, ...current.store ? { store: current.store } : {} };
      } catch (error) {
        const current = backendOf();
        return { supported: false, ...current.store ? { store: current.store } : {}, reason: (error as Error).message, ...error instanceof PurchasesError ? { code: error.code } : {} };
      }
    },
    async products(requests) {
      if (requests !== undefined && !Array.isArray(requests)) throw new TypeError("products takes an array of { id, type }");
      if (requests) declare(requests);
      const list = requests ?? [...types].map(([id, type]) => ({ id, type }));
      if (!list.length) return [];
      const found = await (await connected()).products(list);
      for (const product of found) details.set(product.id, product);
      return found;
    },
    async purchase(productId, purchaseOptions = {}) {
      if (typeof productId !== "string" || !productId) throw new TypeError("purchase takes a product id");
      const current = await connected();
      let product = details.get(productId);
      if (!product) {
        const type = types.get(productId);
        if (!type) throw new PurchasesError("unknown-product", `Unknown product ${productId}: declare its type (purchasesPlugin({ products }) or products([{ id, type }])) first.`);
        [product] = await current.products([{ id: productId, type }]);
        if (!product) throw new PurchasesError("unknown-product", `The store does not sell ${productId}.`);
        details.set(productId, product);
      }
      const answer = await current.purchase(product, purchaseOptions);
      const outcome = updates(answer, productId);
      for (const update of outcome) deliver(update);
      const result = outcome.find(update => update.productId === productId) ?? outcome[0];
      if (result) return result;
      // The store took the payment but listed no purchase: its own list may have it.
      const listed = (await sync()).find(purchase => purchase.productId === productId);
      if (listed) {
        const update = { status: listed.state, productId, purchase: listed } as PurchaseUpdate;
        deliver(update);
        return update;
      }
      return { status: "failed", productId, error: new PurchasesError("error", `The store reported the purchase of ${productId} as ${answer.status} but does not list it yet: restore() asks again.`) };
    },
    onUpdate(listener) {
      if (typeof listener !== "function") throw new TypeError("onUpdate takes a function");
      listeners.add(listener);
      if (unreported.size) {
        const waiting = [...unreported.values()];
        unreported.clear();
        for (const update of waiting) notify([listener], update);
      }
      if (!started) {
        started = true;
        sync().catch(failed);
      }
      return () => { listeners.delete(listener); };
    },
    finish: (purchase, finishOptions = {}) => finish(purchase, finishOptions.consume ?? purchase?.type === "consumable"),
    acknowledge: purchase => finish(purchase, false),
    consume: purchase => finish(purchase, true),
    restore: () => sync(),
    async entitlements() {
      return (await sync()).filter(purchase => purchase.state === "purchased" && purchase.type !== "consumable");
    },
    async storeIdKey(keyOptions) {
      return await (await connected()).storeIdKey(keyOptions);
    },
    close() {
      offUpdates?.();
      listeners.clear();
      store?.close();
    },
  };
}
