// A fake store for tests and demos, modelled on Google Play Billing or the Microsoft Store: a
// catalog, purchase flows whose outcome the test picks, pending purchases the test completes or
// drops later, acknowledgement and consumption, and purchases kept by the store across app runs
// (each run a `backend()`), so restores, reinstalls and interrupted purchases can be played out.
// Everything settles in microtasks: no timers.
import type { StoreBackend, StoreEvent, StorePurchase, StoreUpdate } from "./backend";
import { PurchasesError, type Product, type ProductRequest, type ProductType, type PurchaseOptions, type PurchasesErrorCode, type SubscriptionOffer } from "./types";

export interface FakeProduct {
  id: string;
  type: ProductType;
  title?: string;
  description?: string;
  /** Formatted price; default "$0.99". Subscriptions: their regular price, unless `offers` says otherwise. */
  price?: string;
  priceMicros?: number;
  currency?: string;
  offers?: SubscriptionOffer[];
}

/**
 * What the next purchase flow does: the buyer pays ("approve"), backs out ("cancel"), starts a
 * payment that completes later ("pending"), a subscription change takes effect at renewal
 * ("deferred"), the store refuses (`{ fail: code }`), or the app's process dies mid-flow after
 * the store took the payment ("interrupt": recorded, never answered in this run).
 */
export type FakeOutcome = "approve" | "cancel" | "pending" | "deferred" | "interrupt" | { fail: PurchasesErrorCode; message?: string };

export interface FakePurchaseRecord {
  token: string;
  orderId: string;
  productId: string;
  type: ProductType;
  state: "pending" | "purchased";
  purchaseTime: number;
  quantity: number;
  acknowledged: boolean;
  options: PurchaseOptions;
}

export interface FakeStoreOptions {
  products: readonly FakeProduct[];
  /** The purchases' time; default Date.now. */
  clock?: () => number;
  /**
   * The store it behaves as. "google-play" (the default): one-time products the app declares
   * consumable or not, every purchase acknowledged by the app. "microsoft-store": the Store knows
   * consumables from durables, licenses durables and subscriptions as they are paid (they arrive
   * finished) and reports license changes, upon which the purchases are read again.
   */
  model?: "google-play" | "microsoft-store";
}

export interface FakeStore {
  /** A new connection to the store, as one run of the app makes (`purchasesPlugin({ backend: () => store.backend() })`). */
  backend(): StoreBackend;
  /** Sets the outcome of the next purchase flows, in order; once used up, flows are approved. */
  queue(...outcomes: FakeOutcome[]): void;
  /** Completes a pending purchase: paid ("purchased", reported to every open run) or abandoned ("cancelled", dropped silently, as Google Play does). */
  settlePending(token: string, outcome: "purchased" | "cancelled"): void;
  /** A purchase completed outside the app (another device, the store's page): unacknowledged on Google Play, a license change on the Microsoft Store. */
  grant(productId: string): FakePurchaseRecord;
  /** A refund, an expired subscription: the store forgets the purchase. */
  revoke(token: string): void;
  /** Makes connecting fail (the store app missing, signed out) until called again without an error. */
  setUnavailable(error?: PurchasesError): void;
  /** The store's records, as its server sees them. */
  readonly purchases: readonly FakePurchaseRecord[];
  /** Calls each run made: "connect", "products", "purchase:<id>", "owned", "acknowledge:<token>", "consume:<token>". */
  readonly calls: readonly string[];
  /** Settles once a run made `call` (right away when one already did). */
  called(call: string): Promise<void>;
}

export function createFakeStore(options: FakeStoreOptions): FakeStore {
  const clock = options.clock ?? Date.now;
  const microsoft = options.model === "microsoft-store";
  const catalog = new Map(options.products.map(product => [product.id, product]));
  const records: FakePurchaseRecord[] = [];
  const outcomes: FakeOutcome[] = [];
  const runs = new Set<{ listeners: Set<(event: StoreEvent) => void>; flows: Set<(error: PurchasesError) => void> }>();
  const calls: string[] = [];
  const waiters: { call: string; resolve: () => void }[] = [];
  const called = (call: string) => {
    calls.push(call);
    for (const waiter of waiters.filter(entry => entry.call === call)) {
      waiters.splice(waiters.indexOf(waiter), 1);
      waiter.resolve();
    }
  };
  let unavailable: PurchasesError | undefined;
  let serial = 0;

  // The Microsoft Store tells an unfulfilled consumable by its add-on alone, purchase after purchase.
  const tokenOf = (record: FakePurchaseRecord) => microsoft && record.type === "consumable" ? record.productId : record.token;
  const view = (record: FakePurchaseRecord): StorePurchase => ({
    productId: record.productId,
    // Google Play only knows one-time products and subscriptions.
    kind: microsoft || record.type === "subscription" ? record.type : "one-time",
    state: record.state,
    token: tokenOf(record),
    orderId: record.orderId,
    purchaseTime: record.purchaseTime,
    quantity: record.quantity,
    finished: record.acknowledged,
    ...record.type === "subscription" ? { autoRenewing: true } : {},
    verification: { store: "fake", token: tokenOf(record) },
  });
  const record = (productId: string, state: "pending" | "purchased", purchaseOptions: PurchaseOptions = {}): FakePurchaseRecord => {
    const product = catalog.get(productId);
    if (!product) throw new Error(`The fake store does not sell ${productId}`);
    serial++;
    const entry: FakePurchaseRecord = {
      token: `fake-token-${serial}`, orderId: `GPA.0000-${String(serial).padStart(4, "0")}`, productId, type: product.type,
      state, purchaseTime: clock(), quantity: 1, acknowledged: microsoft && product.type !== "consumable" && state === "purchased", options: purchaseOptions,
    };
    records.push(entry);
    return entry;
  };
  const find = (token: string) => {
    const index = records.findIndex(entry => tokenOf(entry) === token);
    if (index < 0) throw new PurchasesError("not-owned", `The fake store has no purchase ${token}`, 8);
    return { index, entry: records[index]! };
  };
  const product = (entry: FakeProduct): Product => {
    const price = entry.price ?? "$0.99";
    const offers = entry.type === "subscription"
      ? entry.offers ?? [{ token: `${entry.id}:base`, basePlanId: "base", tags: [], phases: [{ price, ...entry.priceMicros !== undefined ? { priceMicros: entry.priceMicros } : {}, ...entry.currency ? { currency: entry.currency } : {}, period: "P1M" }] }]
      : undefined;
    return {
      id: entry.id, type: entry.type, title: entry.title ?? entry.id, description: entry.description ?? "", price,
      ...entry.priceMicros !== undefined ? { priceMicros: entry.priceMicros } : {}, ...entry.currency ? { currency: entry.currency } : {},
      ...offers ? { offers } : {},
    };
  };
  const broadcast = (event: StoreEvent) => {
    for (const run of runs) for (const listener of [...run.listeners]) listener(event);
  };

  return {
    backend(): StoreBackend {
      const run = { listeners: new Set<(event: StoreEvent) => void>(), flows: new Set<(error: PurchasesError) => void>() };
      let open = true;
      runs.add(run);
      const live = async () => {
        if (!open) throw new PurchasesError("service-unavailable", "The fake store connection is closed", -1);
      };
      return {
        store: "fake",
        async connect() {
          await live();
          called("connect");
          if (unavailable) throw unavailable;
        },
        async products(requests: readonly ProductRequest[]) {
          await live();
          called("products");
          return requests.flatMap(request => {
            const entry = catalog.get(request.id);
            return entry ? [product(entry)] : [];
          });
        },
        async purchase(item: Product, purchaseOptions: PurchaseOptions) {
          await live();
          called(`purchase:${item.id}`);
          const outcome = outcomes.shift() ?? "approve";
          const type = catalog.get(item.id)?.type;
          if (!type) return { status: "failed", productId: item.id, error: new PurchasesError("item-unavailable", `The fake store does not sell ${item.id}`, 4) };
          // Google Play refuses a second copy of a product still owned (a consumable until it is consumed).
          if (typeof outcome === "string" && outcome !== "cancel" && records.some(entry => entry.productId === item.id && entry.state === "purchased")) {
            return { status: "failed", productId: item.id, error: new PurchasesError("already-owned", `${item.id} is already owned`, 7) };
          }
          if (outcome === "approve") return { status: "purchased", purchases: [view(record(item.id, "purchased", purchaseOptions))] };
          if (outcome === "pending") return { status: "pending", purchases: [view(record(item.id, "pending", purchaseOptions))] };
          if (outcome === "cancel") return { status: "cancelled", productId: item.id };
          if (outcome === "deferred") return { status: "deferred", productId: item.id };
          if (outcome === "interrupt") {
            record(item.id, "purchased", purchaseOptions);
            return await new Promise<StoreUpdate>((_, reject) => { run.flows.add(reject); });
          }
          return { status: "failed", productId: item.id, error: new PurchasesError(outcome.fail, outcome.message ?? `The purchase of ${item.id} failed (${outcome.fail})`) };
        },
        async owned() {
          await live();
          called("owned");
          return records.map(view);
        },
        async acknowledge(purchase) {
          await live();
          called(`acknowledge:${purchase.token}`);
          const { entry } = find(purchase.token);
          if (entry.state !== "purchased") throw new PurchasesError("developer-error", `${purchase.token} is pending`, 5);
          entry.acknowledged = true;
        },
        async consume(purchase) {
          await live();
          called(`consume:${purchase.token}`);
          const { index, entry } = find(purchase.token);
          if (entry.state !== "purchased") throw new PurchasesError("developer-error", `${purchase.token} is pending`, 5);
          records.splice(index, 1);
        },
        async storeIdKey() {
          throw new PurchasesError("feature-not-supported", "Store ID keys are a Microsoft Store feature", -2);
        },
        onUpdate(listener) {
          run.listeners.add(listener);
          return () => { run.listeners.delete(listener); };
        },
        close() {
          open = false;
          runs.delete(run);
          for (const reject of run.flows) reject(new PurchasesError("service-unavailable", "The app closed during the purchase flow", -1));
          run.flows.clear();
          run.listeners.clear();
        },
      };
    },
    queue(...next) {
      outcomes.push(...next);
    },
    settlePending(token, outcome) {
      const { index, entry } = find(token);
      if (entry.state !== "pending") throw new Error(`${token} is not pending`);
      if (outcome === "cancelled") {
        records.splice(index, 1);
        return;
      }
      entry.state = "purchased";
      entry.acknowledged = microsoft && entry.type !== "consumable";
      entry.purchaseTime = clock();
      broadcast({ status: "purchased", purchases: [view(entry)] });
    },
    grant(productId) {
      const granted = record(productId, "purchased");
      if (microsoft) broadcast({ status: "changed" });
      return granted;
    },
    revoke(token) {
      records.splice(find(token).index, 1);
    },
    setUnavailable(error) {
      unavailable = error;
    },
    get purchases() {
      return records.map(entry => ({ ...entry }));
    },
    get calls() {
      return [...calls];
    },
    called(call) {
      return calls.includes(call) ? Promise.resolve() : new Promise<void>(resolve => { waiters.push({ call, resolve }); });
    },
  };
}
