// A store screen over @tarve/plugin-purchases: products with their localized prices and
// subscription offers, buying, pending purchases, restore, entitlements and a coin balance.
//
//   bun ../../packages/core/cli.ts run example/store.tsx           the platform's store (an MSIX
//                                                                   app from the Microsoft Store,
//                                                                   an APK from Google Play)
//   bun ../../packages/core/cli.ts run example/store.tsx --fake    the fake store: pick what the
//                                                                   next purchase does
//
// A purchase is delivered only once your server says it is genuine: set TARVE_PURCHASES_VERIFY_URL
// to an endpoint that takes the purchase's `verification` (POST, JSON) and answers { "valid": true }.
// The fake store's purchases are accepted without one; a real store's never are.
import { Badge, Button, Card, Column, Row, Scroll, Separator, Text, Window, createApp, store } from "@tarve/core";
import { createFakeStore, purchasesPlugin, type FakeOutcome, type Product, type Purchase, type PurchaseUpdate } from "../src/index";

const PRODUCTS = [
  { id: "coins_100", type: "consumable" },
  { id: "remove_ads", type: "non-consumable" },
  { id: "pro_monthly", type: "subscription" },
] as const;

const fake = process.argv.includes("--fake") || process.env.TARVE_PURCHASES_FAKE === "1"
  ? createFakeStore({
    products: [
      { id: "coins_100", type: "consumable", title: "100 coins", description: "Spend them on anything", price: "$0.99" },
      { id: "remove_ads", type: "non-consumable", title: "Remove ads", description: "For good", price: "$2.99" },
      {
        id: "pro_monthly", type: "subscription", title: "Pro", description: "Every feature, billed monthly",
        offers: [
          { token: "pro:trial", basePlanId: "monthly", offerId: "trial", tags: ["intro"], phases: [{ price: "Free", priceMicros: 0, period: "P1W", cycles: 1 }, { price: "$4.99", period: "P1M" }] },
          { token: "pro:monthly", basePlanId: "monthly", tags: [], phases: [{ price: "$4.99", period: "P1M" }] },
        ],
      },
    ],
  })
  : undefined;

const purchases = purchasesPlugin({ products: [...PRODUCTS], ...fake ? { backend: () => fake.backend() } : {} });

const ui = store({
  status: "Connecting to the store…",
  products: [] as Product[],
  owned: [] as Purchase[],
  pending: [] as Purchase[],
  coins: 0,
  log: [] as string[],
  next: "approve" as "approve" | "cancel" | "pending" | "network",
});

const log = (line: string) => { ui.log = [line, ...ui.log].slice(0, 8); };
const PERIODS: Record<string, string> = { P1W: "week", P1M: "month", P3M: "3 months", P6M: "6 months", P1Y: "year" };
const per = (period: string) => PERIODS[period] ?? period;

/** Your server checks the purchase with the store (Google Play Developer API, Microsoft Store collections). */
async function verifyOnServer(purchase: Purchase): Promise<boolean> {
  if (purchase.verification.store === "fake") return true;
  const url = process.env.TARVE_PURCHASES_VERIFY_URL;
  if (!url) {
    log(`Not delivered: set TARVE_PURCHASES_VERIFY_URL to verify ${purchase.productId} on your server`);
    return false;
  }
  const answer = await fetch(url, { method: "POST", headers: { "content-type": "application/json" }, body: JSON.stringify(purchase.verification) });
  return answer.ok && (await answer.json() as { valid?: boolean }).valid === true;
}

async function deliver(purchase: Purchase): Promise<void> {
  if (!await verifyOnServer(purchase)) return;
  if (purchase.productId === "coins_100") ui.coins += 100 * purchase.quantity;
  await client.finish(purchase);
  log(`Delivered ${purchase.productId}`);
  await refresh();
}

function onUpdate(update: PurchaseUpdate): void {
  log(update.status === "failed" ? `${update.productId ?? "store"}: failed (${update.error.code}) ${update.error.message}` : `${update.productId}: ${update.status}`);
  if (update.status === "purchased") void deliver(update.purchase).catch((error: Error) => log(`Delivery failed: ${error.message}`));
  if (update.status === "pending") ui.pending = [...ui.pending.filter(entry => entry.token !== update.purchase.token), update.purchase];
}

async function refresh(): Promise<void> {
  const restored = await client.restore();
  ui.owned = restored.filter(purchase => purchase.state === "purchased" && purchase.type !== "consumable");
  ui.pending = restored.filter(purchase => purchase.state === "pending");
}

async function buy(product: Product, offer?: string): Promise<void> {
  if (fake) fake.queue(ui.next === "network" ? { fail: "network", message: "The store could not be reached" } : ui.next as FakeOutcome);
  try {
    await client.purchase(product.id, offer ? { offer } : {});
  } catch (error) {
    log(`${product.id}: ${(error as Error).message}`);
  }
}

function ProductCard({ product }: { product: Product }) {
  const owned = ui.owned.some(purchase => purchase.productId === product.id);
  const pending = ui.pending.some(purchase => purchase.productId === product.id);
  return (
    <Card title={product.title} description={product.description}>
      <Row gap={8} align="center">
        <Badge variant="secondary">{product.type}</Badge>
        {owned ? <Badge>owned</Badge> : null}
        {pending ? <Badge variant="outline">pending</Badge> : null}
      </Row>
      {product.offers
        ? product.offers.map(offer => (
          <Row key={offer.token} gap={10} align="center" justify="between">
            <Text size={13}>{offer.phases.map(phase => `${phase.price}/${per(phase.period)}${phase.cycles ? ` × ${phase.cycles}` : ""}`).join(", then ")}</Text>
            <Button size="sm" disabled={owned} onClick={() => buy(product, offer.token)}>{offer.offerId ? "Start trial" : "Subscribe"}</Button>
          </Row>
        ))
        : (
          <Row gap={10} align="center" justify="between">
            <Text size={15} weight={600}>{product.price}</Text>
            <Button size="sm" disabled={owned || pending} onClick={() => buy(product)}>Buy</Button>
          </Row>
        )}
    </Card>
  );
}

function Store() {
  return (
    <Window title="Store" width={520} height={760}>
      <Scroll flex={1}>
        <Column padding={20} gap={14}>
          <Row justify="between" align="center">
            <Text size={22} weight={700}>Store</Text>
            <Text size={15}>{`${ui.coins} coins`}</Text>
          </Row>
          <Text size={13}>{ui.status}</Text>
          {ui.products.map(product => <ProductCard key={product.id} product={product} />)}
          <Row gap={8}>
            <Button variant="outline" onClick={() => refresh().then(() => log("Restored"), (error: Error) => log(error.message))}>Restore purchases</Button>
          </Row>
          {fake ? (
            <Column gap={8}>
              <Separator />
              <Text size={13} weight={600}>Fake store: the next purchase…</Text>
              <Row gap={6}>
                {(["approve", "cancel", "pending", "network"] as const).map(outcome => (
                  <Button key={outcome} size="sm" variant={ui.next === outcome ? "default" : "outline"} onClick={() => { ui.next = outcome; }}>{outcome}</Button>
                ))}
              </Row>
              {ui.pending.map(purchase => (
                <Row key={purchase.token} gap={6} align="center">
                  <Text size={13}>{`${purchase.productId} is pending:`}</Text>
                  <Button size="sm" onClick={() => fake.settlePending(purchase.token, "purchased")}>Pay</Button>
                  <Button size="sm" variant="outline" onClick={() => { fake.settlePending(purchase.token, "cancelled"); void refresh(); }}>Abandon</Button>
                </Row>
              ))}
            </Column>
          ) : null}
          <Separator />
          {ui.log.map((line, index) => <Text key={index} size={12}>{line}</Text>)}
        </Column>
      </Scroll>
    </Window>
  );
}

const app = createApp(Store, { plugins: [purchases] });
const client = purchases.client(app);
await app.ready;
await client.onUpdate(onUpdate);
const availability = await client.availability();
if (availability.supported) {
  ui.status = `Connected to ${availability.store}`;
  ui.products = await client.products().catch((error: Error) => { ui.status = error.message; return []; });
  await refresh().catch((error: Error) => log(error.message));
} else {
  ui.status = `Purchases unavailable: ${availability.reason}`;
}
await app.closed;
