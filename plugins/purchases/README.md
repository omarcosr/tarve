# @tarve/plugin-purchases

In-app purchases for [Tarve](https://github.com/omarcosr/tarve) apps, through the platform's own store:

| Platform | Store | API |
| --- | --- | --- |
| Android | Google Play | Play Billing Library 8.3.0, through the plugin's Java class |
| Windows | Microsoft Store | `Windows.Services.Store` (`StoreContext`), MSIX-packaged apps only |
| Windows, unpackaged | — | `unsupported`: the Store serves only apps with package identity |
| Linux | — | `unsupported`: no store purchase API |
| macOS | — | `unsupported`: not a target of this plugin (StoreKit is not implemented) |

Nothing loads until the app calls a command: an app that installs the plugin and never buys anything opens no library and starts no billing connection. On Android nothing of the plugin runs as the app starts either: it declares no component, and its library and Java class load on the first call.

```sh
bun add @tarve/plugin-purchases
```

## Use

```tsx
import { createApp } from "@tarve/core";
import { purchasesPlugin } from "@tarve/plugin-purchases";

const purchases = purchasesPlugin({
  products: [
    { id: "coins_100", type: "consumable" },
    { id: "remove_ads", type: "non-consumable" },
    { id: "pro_monthly", type: "subscription" },
  ],
});
const app = createApp(Store, { plugins: [purchases] });
const store = purchases.client(app);

// Every outcome and every change the store reports, including purchases an earlier run left
// unfinished (the app closed mid-purchase, a pending purchase was paid meanwhile).
await store.onUpdate(async update => {
  if (update.status === "purchased") {
    if (await myServer.verify(update.purchase.verification)) {   // see "Verify on your server"
      grant(update.purchase.productId);
      await store.finish(update.purchase);                       // consume or acknowledge
    }
  }
  if (update.status === "pending") showWaitingForPayment(update.productId);
});

const { supported, reason } = await store.availability();
const products = await store.products();      // localized prices, subscription offers
await store.purchase("remove_ads");           // resolves with the flow's outcome too
await store.restore();                        // after a reinstall, on another device
const owned = await store.entitlements();     // non-consumables and active subscriptions
```

The commands (also `app.invoke("purchases.<command>", …)`):

| Command | What |
| --- | --- |
| `availability()` | `{ supported, store?, reason?, code? }`; connects to the store |
| `products(list?)` | `Product[]` for `[{ id, type }]` (default: the products the plugin was given): `title`, `description`, `price` (localized and formatted), `priceMicros`, `currency`, and for subscriptions `offers` (`token`, `basePlanId`, `offerId`, `tags`, `phases`: price, ISO 8601 `period`, `cycles`). Ids the store does not sell are left out |
| `purchase(id, { offer?, accountId?, profileId? })` | runs the store's flow; resolves with an update: `purchased`, `pending`, `cancelled`, `deferred` (a subscription change at the next renewal) or `failed` (`error.code`) |
| `onUpdate(listener)` | every update: outcomes of flows and changes outside them (a pending purchase completing or abandoned, a Microsoft Store license appearing). Purchase updates that came while no listener was registered go to the next one, each purchase in its latest state |
| `finish(purchase, { consume? })` | consumes a consumable, acknowledges the rest; refuses a pending purchase. Finishing a purchase again in the same run does not reach the store again |
| `acknowledge(purchase)`, `consume(purchase)` | the two halves of `finish`, explicitly |
| `restore()` | every purchase the store holds for the user; unfinished ones are reported as updates |
| `entitlements()` | what the user owns now: purchased non-consumables and active subscriptions |
| `storeIdKey({ kind, serviceTicket, publisherUserId? })` | Microsoft Store: a Microsoft Store ID key for your server |

A `Purchase` has `productId`, `type`, `state` (`pending` or `purchased`), `token`, `orderId`, `purchaseTime`, `quantity`, `finished`, `autoRenewing`, `expiresAt` (Microsoft Store subscriptions) and `verification`. Errors are `PurchasesError` with a `code` (`unsupported`, `billing-unavailable`, `service-unavailable`, `network`, `item-unavailable`, `already-owned`, `not-owned`, `developer-error`, `feature-not-supported`, `unknown-product`, `pending`, `error`) and the store's own `responseCode` (Google Play's `BillingResponseCode`, a Windows HRESULT).

Declare each product's type: Google Play cannot tell a consumable from a non-consumable, and the type decides whether `finish` consumes it (it can be bought again) or acknowledges it. An undeclared one-time product is acknowledged, never consumed.

Finish every purchase you delivered. Google Play refunds a purchase left unacknowledged for three days; the plugin reports unfinished purchases again on every run until they are finished. Microsoft Store durables and subscriptions arrive already finished (the Store licenses them as they are paid): they are reported as `purchased` all the same, once, and `finish` on them does nothing. Purchases already finished before the run started are not reported again; `restore()` and `entitlements()` list them.

## Verify on your server

**The client never decides that a purchase is genuine.** Anything on the device can be altered, and so can the app, so the plugin does not check signatures or receipts on the device and never claims a purchase is valid. Send `purchase.verification` to your server, have it ask the store, and deliver what the server confirms:

- **Google Play** (`{ store: "google-play", packageName, productId, purchaseToken, signedData, signature }`): call the [Google Play Developer API](https://developers.google.com/android-publisher) with a service account, `purchases.products.get` for one-time products or `purchases.subscriptionsv2.get` for subscriptions, with `packageName`, `productId` and `purchaseToken`. Check the purchase state, that the token was not used before, and for subscriptions the expiry. `signedData`/`signature` can also be checked against the app's license key (Play Console → Monetization setup), on the server. Listen to [Real-time developer notifications](https://developer.android.com/google/play/billing/rtdn-reference) for renewals, cancellations and refunds.
- **Microsoft Store** (`{ store: "microsoft-store", storeId, skuStoreId?, trackingId? }`): your server queries the [Microsoft Store collection API](https://learn.microsoft.com/windows/uwp/monetize/query-for-products) (and the purchase API for subscriptions) with an Azure AD token. The user's Microsoft Store ID key comes from `storeIdKey({ kind: "collections", serviceTicket })`, where `serviceTicket` is an Azure AD access token your server issued for `https://onestore.microsoft.com`.
- The fake store's purchases are `{ store: "fake", token }`; tests accept them, production must not.

## Configure the stores

What an app developer has to set up; none of it can be done by the plugin.

**Google Play**

1. A Play Console developer account and the app created in it, with the same application id as the APK (`tarve build --app-id com.example.app` or package.json `tarve.appId`).
2. Upload a release build signed with your key (`TARVE_ANDROID_KEYSTORE`) to a testing track at least once: Play serves products only to apps it knows, signed as it knows them.
3. Create the products (Monetize → Products → In-app products, Subscriptions with base plans and offers) with the ids the app declares, and activate them.
4. Add license testers (Settings → License testing) to buy without being charged; testers can also simulate pending payments ("slow test card").
5. Test on a device or an emulator image **with the Play Store** (not plain `google_apis`), signed in with a tester account, and with the app installed from the testing track (or sideloaded with the same signature and version code).
6. A server with a Google Cloud service account linked to the Play Console (API access) to verify purchases.

The plugin's package.json declares what the APK needs and `tarve build --target android` packs it: the plugin's Java class, and the Play Billing Library with its dependencies (32 pinned Maven artifacts, downloaded once into the Tarve cache from Google's Maven repository and Maven Central, or the mirrors in `TARVE_MAVEN_REPOSITORIES`, and checked against their sha256), whose manifests the build merges into the app's: the `com.android.vending.BILLING` permission, the billing activities, the `<queries>` for the Play Store's billing service. The plugin itself declares no component: nothing of it runs as the app starts.

**Microsoft Store**

1. A Partner Center developer account, the app reserved in it, and its add-ons (durable, consumable — developer- or Store-managed — and subscriptions). The ids the app passes are each add-on's *product ID* (`InAppOfferToken`) or its Store ID.
2. Package the app as MSIX (`tarve package --format msix`) with the identity Partner Center gives (package name, publisher), and submit it, or a package flight. The Store answers only a package it associated with the app: install it from the Store (or the flight) to test; a sideloaded MSIX has identity but no Store association, so product queries fail.
3. Test with an account in the flight, or with the add-ons priced free to the testers.
4. A server with an Azure AD application associated in Partner Center, to issue service tickets and verify purchases through the Microsoft Store services.

On Windows the purchase dialog belongs to the app's window (`IInitializeWithWindow`, one store context per window) and is requested from that window's UI thread, as the Store requires: posted to the thread and run as its message loop reads it, never inside a message another thread sent, where COM refuses the Store's calls. Without an open window, or when the window closes or its thread ends before taking the request, `purchase` fails with `developer-error` (the Store's `0x80070578`, invalid window handle); a UI thread that reads no message for 10 seconds fails it with `error`. License changes (a purchase on the Store's own page, a subscription renewing, a refund) make the plugin read the purchases again and report what is new. A purchase the Store answers *Succeeded* is reported `purchased`, never cancelled: with its license once the Store lists it (the plugin waits up to 10 seconds for the license change), else with the add-on and SKU the flow bought, the token its license will carry. A consumable's fulfillment keeps the purchase's tracking id, so retrying a failed `finish` does not fulfill twice.

## What was and was not verified

Verified (no developer accounts were available, by decision):

- Every state transition against the fake store (`createFakeStore`, a model of Google Play Billing, or with `model: "microsoft-store"` of the Microsoft Store) in `src/purchases.test.tsx`: purchased, pending → purchased later, pending → abandoned, cancelled, failed, deferred; consume and acknowledge; a second copy refused until consumed; an interrupted purchase (the app closing mid-flow after the store took the payment) delivered on the next run; a pending purchase completed while the app was closed; restore after a reinstall, a purchase made on another device, a refund; an unavailable store; Linux and macOS unsupported. Microsoft Store durables arriving finished, from a flow and from a license change; updates before the first listener; finishing twice; a consumable bought again after it was fulfilled; a store that answers a paid purchase without listing it. The JSON protocol between the plugin and its native library (requests, answers, store updates, Windows license changes, closing).
- Windows: the native library builds and passes clippy and its tests (`cargo test`): the purchase request runs on the owner window's UI thread (a window pumping messages on a thread of its own, in a single-threaded apartment) from its message loop, where a COM call into another apartment succeeds; a missing window, one closed or a thread ended before taking the request are the explicit `0x80070578` error, a thread that does not take it in time never runs it, and a posted message runs only the request it names; each window gets its own store context, a *Succeeded* purchase waits for its license change and is never reported without a purchase, a retried fulfillment keeps its tracking id. In an unpackaged process every request answers `unsupported` with the reason, through each runtime's FFI and `tarve_plugin_emit` from the library's own thread (runtime parity scenario `plugin-purchases`: Bun, and Node.js and txiki.js executables that embed the library).
- Android: the Java class compiles against Play Billing 8.3.0; `tarve build --target android-x64` packs the plugin (library, Java, the Billing Library's dex, resources, and the manifest entries merged from the library manifests: the `BILLING` permission, `ProxyBillingActivity`, no component of the plugin's own) and the APK installs and runs on an x86_64 emulator, where the whole path (first call → library and Java class loaded → JNI → BillingClient → answer through `tarve_plugin_emit`) reports that Google Play billing is unavailable, as it is on an image without the Play Store: `availability()` answers `{ supported: false, store: "google-play", code: "billing-unavailable" }` and `products()` and `purchase()` reject with `billing-unavailable` (response code 3). The plugin's library is not mapped into the process when the app starts and is after its first call (read from `/proc/self/maps` against the APK's entries), and an app without plugins builds an APK byte-identical to one built by the build tooling without plugin support.

Not verified, and why:

- Real purchases on either store: they need a Play Console app and a Partner Center app with products, test accounts, and for Play a device or image with the Play Store signed in. Play Billing's old static test product ids (`android.test.purchased`) are not answered by Play Billing Library 8 and work only through the Play Store app anyway; the Play Billing Lab app also needs the Play Store and a Console app. So product queries, the purchase dialogs, acknowledgement, consumption and the store's answers are implemented against the documented APIs but never exercised.
- Windows with package identity (an MSIX installed from the Store or a flight): not run; installing packages on the test machines was out of bounds.
- `storeIdKey` and server-side verification: need an Azure AD application and a server.
