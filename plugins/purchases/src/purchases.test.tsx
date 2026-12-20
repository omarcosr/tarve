import { describe, expect, test } from "bun:test";
import { createApp, Text, Window, type NativeBridge, type PluginContext } from "@tarve/core";
import type { NativeCommand, NativeEvent } from "@tarve/core/protocol";
import { createFakeStore, createPurchases, platformBackend, purchasesPlugin, PurchasesError, type FakeStore, type ProductRequest, type Purchase, type PurchaseUpdate, type StoreBackend } from "./index";
import { nativeBackend, PURCHASES_ABI_VERSION, type NativeLibrary } from "./native";

class FakeBridge implements NativeBridge {
  private listener?: (event: NativeEvent) => void;
  start(_document: unknown, onEvent: (event: NativeEvent) => void): void {
    this.listener = onEvent;
    queueMicrotask(() => onEvent({ type: "ready" }));
  }
  send(command: NativeCommand): void {
    if (command.type === "close") queueMicrotask(() => this.listener?.({ type: "closed" }));
  }
  join(): void {}
}

const PRODUCTS: ProductRequest[] = [
  { id: "coins_100", type: "consumable" },
  { id: "remove_ads", type: "non-consumable" },
  { id: "pro_monthly", type: "subscription" },
];

const fakeStore = (model?: "google-play" | "microsoft-store") => createFakeStore({
  model,
  clock: () => 1_700_000_000_000,
  products: [
    { id: "coins_100", type: "consumable", title: "100 coins", price: "R$ 4,90", priceMicros: 4_900_000, currency: "BRL" },
    { id: "remove_ads", type: "non-consumable", title: "Remove ads", price: "R$ 9,90" },
    {
      id: "pro_monthly", type: "subscription", title: "Pro",
      offers: [
        { token: "pro:trial", basePlanId: "monthly", offerId: "trial", tags: ["intro"], phases: [{ price: "Free", priceMicros: 0, period: "P1W", cycles: 1 }, { price: "R$ 19,90", period: "P1M" }] },
        { token: "pro:monthly", basePlanId: "monthly", tags: [], phases: [{ price: "R$ 19,90", period: "P1M" }] },
      ],
    },
  ],
});

/** One run of an app selling PRODUCTS from `store`, with every update it receives. */
async function run(store: FakeStore) {
  const plugin = purchasesPlugin({ products: PRODUCTS, backend: () => store.backend() });
  const app = createApp(() => <Window title="store"><Text>store</Text></Window>, { bridge: new FakeBridge(), plugins: [plugin] });
  await app.ready;
  const client = plugin.client(app);
  const updates: PurchaseUpdate[] = [];
  let notify: (() => void) | undefined;
  await client.onUpdate(update => { updates.push(update); notify?.(); });
  /** Resolves once `count` updates arrived in all. */
  const updated = (count: number) => new Promise<void>(resolve => {
    if (updates.length >= count) return resolve();
    notify = () => { if (updates.length >= count) { notify = undefined; resolve(); } };
  });
  const close = async () => { app.close(); await app.closed; };
  return { app, client, updates, updated, close };
}

describe("products", () => {
  test("queries localized prices, types and subscription offers; unknown ids are left out", async () => {
    const store = fakeStore();
    const { client, close } = await run(store);
    const products = await client.products();
    expect(products.map(product => [product.id, product.type, product.price])).toEqual([
      ["coins_100", "consumable", "R$ 4,90"],
      ["remove_ads", "non-consumable", "R$ 9,90"],
      ["pro_monthly", "subscription", "$0.99"],
    ]);
    expect(products[0]).toMatchObject({ title: "100 coins", priceMicros: 4_900_000, currency: "BRL" });
    expect(products[2]!.offers!.map(offer => [offer.token, offer.offerId ?? null, offer.phases.map(phase => `${phase.price}/${phase.period}x${phase.cycles ?? "∞"}`)])).toEqual([
      ["pro:trial", "trial", ["Free/P1Wx1", "R$ 19,90/P1Mx∞"]],
      ["pro:monthly", null, ["R$ 19,90/P1Mx∞"]],
    ]);
    expect(await client.products([{ id: "nope", type: "consumable" }])).toEqual([]);
    await expect(client.products([{ id: "x", type: "gift" as never }])).rejects.toThrow(TypeError);
    await close();
  });
});

describe("purchase flows and their updates", () => {
  test("a consumable is bought, reported, consumed by finish, and can be bought again", async () => {
    const store = fakeStore();
    const { client, updates, close } = await run(store);
    const first = await client.purchase("coins_100");
    expect(first.status).toBe("purchased");
    const purchase = (first as Extract<PurchaseUpdate, { status: "purchased" }>).purchase;
    expect(purchase).toMatchObject({ productId: "coins_100", type: "consumable", state: "purchased", finished: false, quantity: 1, purchaseTime: 1_700_000_000_000 });
    expect(purchase.verification).toEqual({ store: "fake", token: purchase.token });
    expect(updates).toEqual([first]);
    // Unconsumed, the store refuses a second copy.
    const refused = await client.purchase("coins_100");
    expect(refused.status).toBe("failed");
    expect((refused as Extract<PurchaseUpdate, { status: "failed" }>).error.code).toBe("already-owned");
    const finished = await client.finish(purchase);
    expect(finished.finished).toBe(true);
    expect(store.calls).toContain(`consume:${purchase.token}`);
    expect(store.purchases).toEqual([]);
    expect((await client.purchase("coins_100")).status).toBe("purchased");
    expect(await client.entitlements()).toEqual([]);
    await close();
  });

  test("a non-consumable is acknowledged by finish and stays an entitlement", async () => {
    const store = fakeStore();
    const { client, close } = await run(store);
    const update = await client.purchase("remove_ads");
    const purchase = (update as Extract<PurchaseUpdate, { status: "purchased" }>).purchase;
    expect(purchase.type).toBe("non-consumable");
    await client.finish(purchase);
    expect(store.calls).toContain(`acknowledge:${purchase.token}`);
    expect(store.purchases[0]!.acknowledged).toBe(true);
    const owned = await client.entitlements();
    expect(owned.map(entry => [entry.productId, entry.finished])).toEqual([["remove_ads", true]]);
    const again = await client.purchase("remove_ads");
    expect(again.status === "failed" && again.error.code).toBe("already-owned");
    await close();
  });

  test("a subscription buys the chosen offer, with the account ids for the server", async () => {
    const store = fakeStore();
    const { client, close } = await run(store);
    const update = await client.purchase("pro_monthly", { offer: "pro:trial", accountId: "user-hash" });
    expect(update.status).toBe("purchased");
    expect(store.purchases[0]!.options).toEqual({ offer: "pro:trial", accountId: "user-hash" });
    const purchase = (update as Extract<PurchaseUpdate, { status: "purchased" }>).purchase;
    expect(purchase).toMatchObject({ type: "subscription", autoRenewing: true });
    await client.finish(purchase);
    expect((await client.entitlements()).map(entry => entry.productId)).toEqual(["pro_monthly"]);
    await close();
  });

  test("cancelled, failed and deferred flows are reported and record nothing", async () => {
    const store = fakeStore();
    const { client, updates, close } = await run(store);
    store.queue("cancel", { fail: "network", message: "offline" }, "deferred");
    expect(await client.purchase("remove_ads")).toEqual({ status: "cancelled", productId: "remove_ads" });
    const failed = await client.purchase("remove_ads");
    expect(failed.status).toBe("failed");
    const error = (failed as Extract<PurchaseUpdate, { status: "failed" }>).error;
    expect(error).toBeInstanceOf(PurchasesError);
    expect([error.code, error.message]).toEqual(["network", "offline"]);
    expect(await client.purchase("pro_monthly")).toEqual({ status: "deferred", productId: "pro_monthly" });
    expect(updates.map(update => update.status)).toEqual(["cancelled", "failed", "deferred"]);
    expect(store.purchases).toEqual([]);
    await close();
  });

  test("a product the app never declared cannot start a flow", async () => {
    const { client, close } = await run(fakeStore());
    await expect(client.purchase("gems_500")).rejects.toMatchObject({ code: "unknown-product" });
    await close();
  });
});

describe("pending purchases", () => {
  test("pending, then purchased later: reported when the store completes it, finished only then", async () => {
    const store = fakeStore();
    store.queue("pending");
    const { client, updates, updated, close } = await run(store);
    const pending = await client.purchase("remove_ads");
    expect(pending.status).toBe("pending");
    const purchase = (pending as Extract<PurchaseUpdate, { status: "pending" }>).purchase;
    expect(purchase.state).toBe("pending");
    await expect(client.finish(purchase)).rejects.toMatchObject({ code: "pending" });
    expect(await client.entitlements()).toEqual([]);
    store.settlePending(purchase.token, "purchased");
    await updated(2);
    expect(updates.map(update => update.status)).toEqual(["pending", "purchased"]);
    const completed = (updates[1] as Extract<PurchaseUpdate, { status: "purchased" }>).purchase;
    expect(completed.token).toBe(purchase.token);
    await client.finish(completed);
    expect((await client.entitlements()).map(entry => entry.productId)).toEqual(["remove_ads"]);
    // Asking the store again reports nothing new.
    await client.restore();
    expect(updates).toHaveLength(2);
    await close();
  });

  test("a pending purchase the buyer never pays disappears and is reported cancelled", async () => {
    const store = fakeStore();
    store.queue("pending");
    const { client, updates, close } = await run(store);
    const pending = await client.purchase("coins_100");
    const token = (pending as Extract<PurchaseUpdate, { status: "pending" }>).purchase.token;
    store.settlePending(token, "cancelled");
    expect(await client.restore()).toEqual([]);
    expect(updates.map(update => [update.status, update.productId])).toEqual([["pending", "coins_100"], ["cancelled", "coins_100"]]);
    await close();
  });

  test("a pending purchase completed while the app was closed is reported on the next run", async () => {
    const store = fakeStore();
    store.queue("pending");
    const first = await run(store);
    const pending = await first.client.purchase("remove_ads");
    await first.close();
    store.settlePending((pending as Extract<PurchaseUpdate, { status: "pending" }>).purchase.token, "purchased");
    const second = await run(store);
    await second.updated(1);
    expect(second.updates.map(update => [update.status, update.productId])).toEqual([["purchased", "remove_ads"]]);
    await second.close();
  });
});

describe("interrupted purchases, restore and reinstall", () => {
  test("a purchase the app closed during is delivered, unfinished, on the next run", async () => {
    const store = fakeStore();
    store.queue("interrupt");
    const first = await run(store);
    const flow = first.client.purchase("remove_ads");
    await store.called("purchase:remove_ads");
    await first.close();
    await expect(flow).rejects.toMatchObject({ code: "service-unavailable" });
    expect(store.purchases.map(entry => [entry.productId, entry.acknowledged])).toEqual([["remove_ads", false]]);

    const second = await run(store);
    await second.updated(1);
    const update = second.updates[0] as Extract<PurchaseUpdate, { status: "purchased" }>;
    expect([update.status, update.purchase.productId, update.purchase.finished]).toEqual(["purchased", "remove_ads", false]);
    await second.client.finish(update.purchase);
    expect(store.purchases[0]!.acknowledged).toBe(true);
    await second.close();

    // Finished, it is not reported again.
    const third = await run(store);
    expect((await third.client.restore()).map(entry => [entry.productId, entry.finished])).toEqual([["remove_ads", true]]);
    expect(third.updates).toEqual([]);
    await third.close();
  });

  test("after a reinstall, restore returns what the user owns and entitlements leave out consumables", async () => {
    const store = fakeStore();
    const before = await run(store);
    for (const id of ["remove_ads", "pro_monthly"]) {
      const update = await before.client.purchase(id);
      await before.client.finish((update as Extract<PurchaseUpdate, { status: "purchased" }>).purchase);
    }
    await before.close();
    // Bought on another device, never delivered.
    store.grant("coins_100");

    const reinstalled = await run(store);
    await reinstalled.updated(1);
    expect(reinstalled.updates.map(update => [update.status, update.productId])).toEqual([["purchased", "coins_100"]]);
    const restored = await reinstalled.client.restore();
    expect(restored.map(entry => [entry.productId, entry.type, entry.finished])).toEqual([
      ["remove_ads", "non-consumable", true],
      ["pro_monthly", "subscription", true],
      ["coins_100", "consumable", false],
    ]);
    expect((await reinstalled.client.entitlements()).map(entry => entry.productId)).toEqual(["remove_ads", "pro_monthly"]);
    expect(reinstalled.updates).toHaveLength(1);
    // A refund: the store forgets it.
    store.revoke(restored[1]!.token);
    expect((await reinstalled.client.entitlements()).map(entry => entry.productId)).toEqual(["remove_ads"]);
    await reinstalled.close();
  });

  test("finish with consume: false acknowledges a consumable instead", async () => {
    const store = fakeStore();
    const { client, close } = await run(store);
    const purchase = ((await client.purchase("coins_100")) as Extract<PurchaseUpdate, { status: "purchased" }>).purchase;
    await client.finish(purchase, { consume: false });
    expect(store.calls.at(-1)).toBe(`acknowledge:${purchase.token}`);
    await client.consume({ ...purchase, finished: true } as Purchase);
    expect(store.purchases).toEqual([]);
    await close();
  });
});

describe("what the store reports late, finished or twice", () => {
  const purchased = (update: PurchaseUpdate) => (update as Extract<PurchaseUpdate, { status: "purchased" }>).purchase;

  test("Microsoft Store durables arrive finished and still reach the listeners, from the flow and from a license change", async () => {
    const store = fakeStore("microsoft-store");
    const first = await run(store);
    const flow = await first.client.purchase("remove_ads");
    expect([flow.status, purchased(flow).finished]).toEqual(["purchased", true]);
    // Bought in the Store's own page while the app runs: the licenses change, and the fake
    // store answers within microtasks, all run before the next turn of the event loop.
    store.grant("pro_monthly");
    await new Promise(resolve => setImmediate(resolve));
    expect(first.updates.map(update => [update.status, update.productId, purchased(update).finished])).toEqual([
      ["purchased", "remove_ads", true],
      ["purchased", "pro_monthly", true],
    ]);
    await first.close();
    // Owned before the run started: restored, not reported as new.
    const second = await run(store);
    expect((await second.client.restore()).map(purchase => purchase.productId)).toEqual(["remove_ads", "pro_monthly"]);
    expect(second.updates).toEqual([]);
    await second.close();
  });

  test("updates before the first listener wait for it, the latest state of each purchase", async () => {
    const store = fakeStore();
    store.queue("pending");
    const purchases = createPurchases(() => store.backend(), { products: PRODUCTS });
    const pending = await purchases.purchase("remove_ads");
    store.settlePending((pending as Extract<PurchaseUpdate, { status: "pending" }>).purchase.token, "purchased");
    await purchases.purchase("coins_100");
    const seen: PurchaseUpdate[] = [];
    purchases.onUpdate(update => seen.push(update));
    expect(seen.map(update => [update.status, update.productId])).toEqual([["purchased", "remove_ads"], ["purchased", "coins_100"]]);
    await purchases.restore();
    expect(seen).toHaveLength(2);
    purchases.close();
  });

  test("finishing a purchase twice reaches the store once; a Microsoft Store consumable bought again is finished again", async () => {
    const store = fakeStore();
    const { client, close } = await run(store);
    const purchase = purchased(await client.purchase("coins_100"));
    const twice = await Promise.all([client.finish(purchase), client.finish(purchase)]);
    expect(await client.finish(purchase)).toMatchObject({ finished: true });
    expect(twice.map(entry => entry.finished)).toEqual([true, true]);
    expect(store.calls.filter(call => call === `consume:${purchase.token}`)).toHaveLength(1);
    await close();

    const microsoft = fakeStore("microsoft-store");
    const windows = await run(microsoft);
    for (const round of [1, 2]) {
      const coins = purchased(await windows.client.purchase("coins_100"));
      expect([round, coins.token, coins.finished]).toEqual([round, "coins_100", false]);
      await windows.client.finish(coins);
      expect(microsoft.purchases).toEqual([]);
    }
    expect(microsoft.calls.filter(call => call === "consume:coins_100")).toHaveLength(2);
    await windows.close();
  });

  test("a store that took the payment but answered no purchase: its list decides, never a cancellation", async () => {
    const store = fakeStore();
    let listed = true;
    const terse = (): StoreBackend => {
      const base = store.backend();
      return {
        ...base,
        async purchase(product, options) {
          const answer = await base.purchase(product, options);
          return answer.status === "purchased" ? { status: "purchased", purchases: [] } : answer;
        },
        owned: async () => listed ? await base.owned() : [],
      };
    };
    const purchases = createPurchases(terse, { products: PRODUCTS });
    const seen: PurchaseUpdate[] = [];
    purchases.onUpdate(update => seen.push(update));
    const found = await purchases.purchase("remove_ads");
    expect([found.status, purchased(found).productId]).toEqual(["purchased", "remove_ads"]);
    expect(seen.map(update => update.status)).toEqual(["purchased"]);
    listed = false;
    const unlisted = await purchases.purchase("pro_monthly");
    expect(unlisted.status === "failed" && [unlisted.productId, unlisted.error.code]).toEqual(["pro_monthly", "error"]);
    purchases.close();
  });
});

describe("availability", () => {
  test("a store that cannot connect says why; once back, flows work", async () => {
    const store = fakeStore();
    store.setUnavailable(new PurchasesError("billing-unavailable", "Google Play is not signed in", 3));
    const plugin = purchasesPlugin({ products: PRODUCTS, backend: () => store.backend() });
    const app = createApp(() => <Window title="store"><Text>store</Text></Window>, { bridge: new FakeBridge(), plugins: [plugin] });
    const client = plugin.client(app);
    expect(await client.availability()).toEqual({ supported: false, store: "fake", reason: "Google Play is not signed in", code: "billing-unavailable" });
    await expect(client.purchase("remove_ads")).rejects.toMatchObject({ code: "billing-unavailable", responseCode: 3 });
    store.setUnavailable();
    expect(await client.availability()).toEqual({ supported: true, store: "fake" });
    expect((await client.purchase("remove_ads")).status).toBe("purchased");
    app.close();
    await app.closed;
  });

  const context = (target: string, loadLibrary: () => never = () => { throw new Error("not built"); }) => ({ target, loadLibrary, app: { nativeHandle: () => undefined } }) as unknown as PluginContext;

  test("Linux and macOS answer unsupported with the reason; so does a Windows or Android build without its library", async () => {
    const answers: unknown[] = [];
    for (const target of ["linux-x64", "darwin-arm64", "win32-x64", "android-arm64"]) {
      const store = platformBackend(context(target));
      answers.push(await store.connect().then(() => "connected", (error: PurchasesError) => [store.store ?? null, error.code, error.message]));
    }
    expect(answers).toEqual([
      [null, "unsupported", "In-app purchases are not available on Linux: there is no store purchase API."],
      [null, "unsupported", "In-app purchases are not available on macOS: it is not a target of @tarve/plugin-purchases (StoreKit is not implemented)."],
      ["microsoft-store", "error", "@tarve/plugin-purchases could not load its native library: not built"],
      ["google-play", "error", "@tarve/plugin-purchases could not load its native library: not built"],
    ]);
  });

  test("updates of an unsupported platform report the failure once", async () => {
    const plugin = purchasesPlugin({ backend: ctx => platformBackend({ ...ctx, target: "linux-x64" } as PluginContext) });
    const app = createApp(() => <Window title="store"><Text>store</Text></Window>, { bridge: new FakeBridge(), plugins: [plugin] });
    const client = plugin.client(app);
    const failure = new Promise<PurchaseUpdate>(resolve => { void client.onUpdate(resolve); });
    const update = await failure;
    expect(update.status === "failed" && [update.error.code, update.error.message]).toEqual(["unsupported", "In-app purchases are not available on Linux: there is no store purchase API."]);
    expect(await client.availability()).toMatchObject({ supported: false, code: "unsupported" });
    app.close();
    await app.closed;
  });
});

describe("the native library's JSON protocol", () => {
  /** A stand-in for native/src: records requests and lets the test answer on the event channel. */
  function library(open = 0) {
    const requests: Record<string, unknown>[] = [];
    let listener: ((data: Uint8Array) => void) | undefined;
    const lib: NativeLibrary = {
      symbols: {
        purchases_abi_version: () => PURCHASES_ABI_VERSION,
        purchases_open: emit => { expect(emit).toBe(0xbeefn); return open; },
        purchases_request: (json, length) => { requests.push(JSON.parse(new TextDecoder().decode(json.subarray(0, length)))); return 0; },
      },
    };
    const send = (message: unknown) => listener!(new TextEncoder().encode(JSON.stringify(message)));
    const backend = () => nativeBackend({ store: "google-play", library: lib, emitAddress: 0xbeefn, events: on => { listener = on; return () => { listener = undefined; }; }, context: () => ({ window: "42" }) });
    return { lib, requests, send, backend, listening: () => listener !== undefined };
  }

  test("requests carry an id, the op and the context; answers resolve or reject by id", async () => {
    const { requests, send, backend } = library();
    const store = backend();
    const products = store.products([{ id: "coins_100", type: "consumable" }]);
    const owned = store.owned();
    expect(requests).toEqual([
      { window: "42", products: [{ id: "coins_100", type: "consumable" }], id: 1, op: "products" },
      { window: "42", id: 2, op: "owned" },
    ]);
    send({ id: 2, ok: false, code: "network", message: "offline", responseCode: 12 });
    send({ id: 1, ok: true, value: [{ id: "coins_100", type: "consumable", title: "Coins", description: "", price: "$1" }] });
    expect((await products).map(product => product.title)).toEqual(["Coins"]);
    const error = await owned.then(() => undefined, (reason: unknown) => reason as PurchasesError);
    expect(error).toBeInstanceOf(PurchasesError);
    expect([error!.code, error!.message, error!.responseCode]).toEqual(["network", "offline", 12]);
  });

  test("a purchase answer becomes an update; the store's own updates reach the listeners", async () => {
    const { send, backend } = library();
    const store = backend();
    const seen: unknown[] = [];
    store.onUpdate(update => seen.push(update));
    const flow = store.purchase({ id: "remove_ads", type: "non-consumable", title: "", description: "", price: "" }, {});
    send({ id: 1, ok: true, value: { status: "failed", productId: "remove_ads", code: "already-owned", message: "owned", responseCode: 7 } });
    const outcome = await flow;
    expect(outcome.status === "failed" && [outcome.productId, outcome.error.code, outcome.error.responseCode]).toEqual(["remove_ads", "already-owned", 7]);
    const purchase = { productId: "remove_ads", kind: "one-time", state: "purchased", token: "t", purchaseTime: 1, quantity: 1, finished: false, verification: { store: "fake", token: "t" } };
    send({ event: "update", update: { status: "purchased", purchases: [purchase] } });
    expect(seen).toEqual([{ status: "purchased", purchases: [purchase] }]);
  });

  test("licenses changing (Windows) is reported as a change, for the engine to read the purchases again", async () => {
    const { requests, send, backend } = library();
    const store = backend();
    const seen: unknown[] = [];
    store.onUpdate(event => seen.push(event));
    send({ event: "changed" });
    expect(seen).toEqual([{ status: "changed" }]);
    expect(requests).toEqual([]);
  });

  test("closing rejects what is still waiting and stops listening; open failures say why", async () => {
    const { backend, listening } = library();
    const store = backend();
    const waiting = store.owned();
    store.close();
    await expect(waiting).rejects.toMatchObject({ code: "service-unavailable" });
    expect(listening()).toBe(false);
    await expect(store.owned()).rejects.toMatchObject({ code: "service-unavailable" });
    expect(() => library(-3).backend()).toThrow("the plugin's Java class could not start");
    const wrongAbi = library();
    wrongAbi.lib.symbols.purchases_abi_version = () => 99;
    expect(() => wrongAbi.backend()).toThrow("native ABI 99, expected 1");
  });
});
