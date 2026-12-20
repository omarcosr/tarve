// Android smoke of @tarve/plugin-purchases: the APK carries the plugin's library, Java class and
// the Play Billing Library; on any device it logs one "tarve-purchases-smoke <json>" line
// (adb logcat -s tarve) with what the store answered, and which native libraries of the APK
// were loaded before the plugin's first call (not the plugin's) and after. On an image without the Play Store
// the whole path (JNI → BillingClient → tarve_plugin_emit) ends in billing-unavailable.
//   bun plugins/purchases/scripts/build-native.ts --target android-x64
//   bun packages/core/cli.ts build plugins/purchases/example/android-smoke.tsx --target android-x64 --name PurchasesSmoke --app-id dev.tarve.purchasessmoke --outfile dist/PurchasesSmoke.apk
//   adb install -r dist/PurchasesSmoke.apk && adb shell am start -n dev.tarve.purchasessmoke/dev.tarve.TarveActivity
import { readFileSync } from "node:fs";
import { Column, Text, Window, createApp, store } from "@tarve/core";
import { purchasesPlugin, type PurchaseUpdate } from "../src/index";

// Native libraries stay uncompressed in the APK (extractNativeLibs="false") and the linker maps
// them from base.apk, so /proc/self/maps names the APK, not the library: the offsets of its code
// mappings tell which lib/<abi>/ entries are loaded (the smoke script resolves them).
const nativeCode = () => [...new Set(readFileSync("/proc/self/maps", "utf8").split("\n").map(line => line.split(/\s+/))
  .filter(fields => fields[1]?.includes("x") && fields[5]?.endsWith(".apk")).map(fields => fields[2]))];

const purchases = purchasesPlugin({ products: [{ id: "remove_ads", type: "non-consumable" }, { id: "pro_monthly", type: "subscription" }] });
const ui = store({ shown: "Asking Google Play" });
const app = createApp(() => (
  <Window title="Purchases smoke">
    <Column style={{ padding: 24, gap: 8 }}><Text>{ui.shown}</Text></Column>
  </Window>
), { plugins: [purchases] });

await app.ready;
const atStart = nativeCode();
const client = purchases.client(app);
const describe = (error: unknown) => error instanceof Error ? { name: error.name, code: (error as { code?: string }).code, responseCode: (error as { responseCode?: number }).responseCode, message: error.message } : String(error);
const update = await new Promise<PurchaseUpdate>(resolve => { void client.onUpdate(resolve); });
const report = {
  apkCode: { atStart, afterFirstCall: nativeCode() },
  update: update.status === "failed" ? { status: update.status, error: describe(update.error) } : update.status,
  availability: await client.availability(),
  products: await client.products().then(list => list.map(product => product.id), describe),
  purchase: await client.purchase("remove_ads").then(outcome => outcome.status, describe),
};
console.log(`tarve-purchases-smoke ${JSON.stringify(report)}`);
ui.shown = JSON.stringify(report, null, 1);
