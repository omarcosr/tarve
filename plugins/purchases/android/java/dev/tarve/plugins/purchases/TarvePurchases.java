package dev.tarve.plugins.purchases;

import android.app.Activity;
import android.content.Context;
import android.os.Handler;
import android.os.Looper;

import com.android.billingclient.api.AcknowledgePurchaseParams;
import com.android.billingclient.api.AcknowledgePurchaseResponseListener;
import com.android.billingclient.api.BillingClient;
import com.android.billingclient.api.BillingClientStateListener;
import com.android.billingclient.api.BillingFlowParams;
import com.android.billingclient.api.BillingResult;
import com.android.billingclient.api.ConsumeParams;
import com.android.billingclient.api.ConsumeResponseListener;
import com.android.billingclient.api.PendingPurchasesParams;
import com.android.billingclient.api.ProductDetails;
import com.android.billingclient.api.ProductDetailsResponseListener;
import com.android.billingclient.api.Purchase;
import com.android.billingclient.api.PurchasesResponseListener;
import com.android.billingclient.api.PurchasesUpdatedListener;
import com.android.billingclient.api.QueryProductDetailsParams;
import com.android.billingclient.api.QueryProductDetailsResult;
import com.android.billingclient.api.QueryPurchasesParams;

import org.json.JSONArray;
import org.json.JSONException;
import org.json.JSONObject;

import java.util.ArrayList;
import java.util.Collections;
import java.util.HashMap;
import java.util.List;
import java.util.Map;

/**
 * The Play Billing Library behind @tarve/plugin-purchases. The native library loads this class
 * on the app's first request ({@link #init}, nothing runs at the app's start) and registers
 * {@link #nativeEmit}. Requests come as JSON ({@link #request}), run on the main thread, and
 * every answer or store change goes back as JSON through nativeEmit: `{ id, ok, value }` / `{ id,
 * ok: false, code, message, responseCode }`, or `{ event: "update", update }` for purchases the
 * store reports outside a request (a pending purchase completing).
 */
public final class TarvePurchases {
    static native void nativeEmit(String message);

    /** The activity of the latest request: a purchase dialog's. */
    private static volatile Activity activity;
    private static Context context;
    private static final Handler MAIN = new Handler(Looper.getMainLooper());
    private static BillingClient client;
    private static boolean connecting;
    /** Billing setup answered OK; client.isReady() cannot tell, it is always true with auto service reconnection. */
    private static boolean ready;
    private static final List<Object[]> WAITING = new ArrayList<>();
    private static final Map<String, ProductDetails> DETAILS = new HashMap<>();
    /** The purchase flow in progress: its request id (-1: none) and product. */
    private static long flowId = -1;
    private static String flowProduct;

    private TarvePurchases() {}

    static void init(Context application) {
        context = application;
    }

    /** One JSON request, from the native library on the app's JS thread, with the app's current activity. */
    static void request(final String json, Activity current) {
        activity = current;
        MAIN.post(new Runnable() { @Override public void run() { handle(json); } });
    }

    private static void handle(String json) {
        long id = -1;
        try {
            final JSONObject request = new JSONObject(json);
            final long requestId = id = request.getLong("id");
            connected(requestId, new Runnable() {
                @Override public void run() {
                    try {
                        dispatch(requestId, request);
                    } catch (Throwable error) {
                        fail(requestId, "error", String.valueOf(error), null);
                    }
                }
            });
        } catch (Throwable error) {
            fail(id, "error", String.valueOf(error), null);
        }
    }

    /** Runs `then` once the billing client is connected, or fails request `id`. */
    private static void connected(long id, Runnable then) {
        if (client == null) {
            client = BillingClient.newBuilder(context)
                .setListener(new PurchasesUpdatedListener() {
                    @Override public void onPurchasesUpdated(BillingResult result, List<Purchase> purchases) { updated(result, purchases); }
                })
                .enablePendingPurchases(PendingPurchasesParams.newBuilder().enableOneTimeProducts().enablePrepaidPlans().build())
                .enableAutoServiceReconnection()
                .build();
        }
        if (ready) {
            then.run();
            return;
        }
        WAITING.add(new Object[] { id, then });
        if (connecting) return;
        connecting = true;
        client.startConnection(new BillingClientStateListener() {
            @Override
            public void onBillingSetupFinished(final BillingResult result) {
                MAIN.post(new Runnable() {
                    @Override public void run() {
                        connecting = false;
                        ready = result.getResponseCode() == BillingClient.BillingResponseCode.OK;
                        List<Object[]> waiting = new ArrayList<>(WAITING);
                        WAITING.clear();
                        for (Object[] entry : waiting) {
                            if (ready) ((Runnable) entry[1]).run();
                            else fail((Long) entry[0], result);
                        }
                    }
                });
            }

            @Override
            public void onBillingServiceDisconnected() {}
        });
    }

    private static void dispatch(long id, JSONObject request) throws JSONException {
        switch (request.getString("op")) {
            case "connect": answer(id, JSONObject.NULL); break;
            case "products": products(id, request.getJSONArray("products")); break;
            case "purchase": purchase(id, request.getJSONObject("product"), request.optJSONObject("options")); break;
            case "owned": owned(id); break;
            case "acknowledge": acknowledge(id, request.getJSONObject("purchase").getString("token")); break;
            case "consume": consume(id, request.getJSONObject("purchase").getString("token")); break;
            case "storeIdKey": fail(id, "feature-not-supported", "Store ID keys are a Microsoft Store feature", null); break;
            default: fail(id, "developer-error", "Unknown request " + request.getString("op"), null);
        }
    }

    // ---- Products --------------------------------------------------------------------------

    private interface DetailsDone { void done(BillingResult result, List<ProductDetails> details); }

    /** Product details for `ids` of one type (Play queries one type at a time). */
    private static void details(List<String> ids, String type, final DetailsDone done) {
        if (ids.isEmpty()) {
            done.done(BillingResult.newBuilder().setResponseCode(BillingClient.BillingResponseCode.OK).build(), Collections.<ProductDetails>emptyList());
            return;
        }
        List<QueryProductDetailsParams.Product> products = new ArrayList<>();
        for (String id : ids) products.add(QueryProductDetailsParams.Product.newBuilder().setProductId(id).setProductType(type).build());
        client.queryProductDetailsAsync(QueryProductDetailsParams.newBuilder().setProductList(products).build(), new ProductDetailsResponseListener() {
            @Override public void onProductDetailsResponse(final BillingResult result, final QueryProductDetailsResult found) {
                MAIN.post(new Runnable() {
                    @Override public void run() {
                        List<ProductDetails> list = found == null ? Collections.<ProductDetails>emptyList() : found.getProductDetailsList();
                        for (ProductDetails item : list) DETAILS.put(item.getProductId(), item);
                        done.done(result, list);
                    }
                });
            }
        });
    }

    private static void products(final long id, final JSONArray requests) throws JSONException {
        final List<String> inapp = new ArrayList<>();
        final List<String> subs = new ArrayList<>();
        final Map<String, String> declared = new HashMap<>();
        for (int index = 0; index < requests.length(); index++) {
            JSONObject request = requests.getJSONObject(index);
            String type = request.getString("type");
            declared.put(request.getString("id"), type);
            ("subscription".equals(type) ? subs : inapp).add(request.getString("id"));
        }
        details(inapp, BillingClient.ProductType.INAPP, new DetailsDone() {
            @Override public void done(BillingResult first, final List<ProductDetails> oneTime) {
                if (first.getResponseCode() != BillingClient.BillingResponseCode.OK) { fail(id, first); return; }
                details(subs, BillingClient.ProductType.SUBS, new DetailsDone() {
                    @Override public void done(BillingResult second, List<ProductDetails> subscriptions) {
                        if (second.getResponseCode() != BillingClient.BillingResponseCode.OK) { fail(id, second); return; }
                        try {
                            Map<String, ProductDetails> found = new HashMap<>();
                            for (ProductDetails item : oneTime) found.put(item.getProductId(), item);
                            for (ProductDetails item : subscriptions) found.put(item.getProductId(), item);
                            JSONArray list = new JSONArray();
                            for (int index = 0; index < requests.length(); index++) {
                                String productId = requests.getJSONObject(index).getString("id");
                                ProductDetails item = found.get(productId);
                                if (item != null) list.put(product(item, declared.get(productId)));
                            }
                            answer(id, list);
                        } catch (JSONException error) {
                            fail(id, "error", String.valueOf(error), null);
                        }
                    }
                });
            }
        });
    }

    private static JSONObject product(ProductDetails item, String declared) throws JSONException {
        JSONObject product = new JSONObject();
        boolean subscription = BillingClient.ProductType.SUBS.equals(item.getProductType());
        product.put("id", item.getProductId());
        product.put("type", subscription ? "subscription" : "consumable".equals(declared) ? "consumable" : "non-consumable");
        product.put("title", item.getName());
        product.put("description", item.getDescription());
        ProductDetails.OneTimePurchaseOfferDetails oneTime = item.getOneTimePurchaseOfferDetails();
        if (oneTime != null) {
            product.put("price", oneTime.getFormattedPrice());
            product.put("priceMicros", oneTime.getPriceAmountMicros());
            product.put("currency", oneTime.getPriceCurrencyCode());
        }
        List<ProductDetails.SubscriptionOfferDetails> offers = item.getSubscriptionOfferDetails();
        if (offers != null) {
            JSONArray list = new JSONArray();
            JSONObject regular = null;
            for (ProductDetails.SubscriptionOfferDetails offer : offers) {
                JSONObject entry = new JSONObject();
                entry.put("token", offer.getOfferToken());
                entry.put("basePlanId", offer.getBasePlanId());
                if (offer.getOfferId() != null) entry.put("offerId", offer.getOfferId());
                entry.put("tags", new JSONArray(offer.getOfferTags()));
                JSONArray phases = new JSONArray();
                for (ProductDetails.PricingPhase phase : offer.getPricingPhases().getPricingPhaseList()) {
                    JSONObject json = new JSONObject();
                    json.put("price", phase.getFormattedPrice());
                    json.put("priceMicros", phase.getPriceAmountMicros());
                    json.put("currency", phase.getPriceCurrencyCode());
                    json.put("period", phase.getBillingPeriod());
                    if (phase.getRecurrenceMode() == ProductDetails.RecurrenceMode.FINITE_RECURRING) json.put("cycles", phase.getBillingCycleCount());
                    else if (phase.getRecurrenceMode() == ProductDetails.RecurrenceMode.NON_RECURRING) json.put("cycles", 1);
                    phases.put(json);
                    // The base plan's (no offer id) last phase is the regular price.
                    if (offer.getOfferId() == null || regular == null) regular = json;
                }
                entry.put("phases", phases);
                list.put(entry);
            }
            product.put("offers", list);
            if (regular != null && !product.has("price")) {
                product.put("price", regular.getString("price"));
                product.put("priceMicros", regular.getLong("priceMicros"));
                product.put("currency", regular.getString("currency"));
            }
        }
        if (!product.has("price")) product.put("price", "");
        return product;
    }

    // ---- Purchase flow ---------------------------------------------------------------------

    private static void purchase(final long id, final JSONObject product, final JSONObject options) throws JSONException {
        final String productId = product.getString("id");
        ProductDetails known = DETAILS.get(productId);
        if (known != null) {
            launch(id, known, options);
            return;
        }
        String type = "subscription".equals(product.optString("type")) ? BillingClient.ProductType.SUBS : BillingClient.ProductType.INAPP;
        details(Collections.singletonList(productId), type, new DetailsDone() {
            @Override public void done(BillingResult result, List<ProductDetails> found) {
                if (result.getResponseCode() != BillingClient.BillingResponseCode.OK) { fail(id, result); return; }
                if (found.isEmpty()) { fail(id, "item-unavailable", "Google Play does not sell " + productId, (long) BillingClient.BillingResponseCode.ITEM_UNAVAILABLE); return; }
                launch(id, found.get(0), options);
            }
        });
    }

    private static void launch(long id, ProductDetails details, JSONObject options) {
        String productId = details.getProductId();
        Activity current = activity;
        if (current == null) {
            fail(id, "developer-error", "No activity is in the foreground to show the purchase dialog", null);
            return;
        }
        if (flowId >= 0) {
            fail(id, "developer-error", "Another purchase flow is in progress", null);
            return;
        }
        BillingFlowParams.ProductDetailsParams.Builder item = BillingFlowParams.ProductDetailsParams.newBuilder().setProductDetails(details);
        List<ProductDetails.SubscriptionOfferDetails> offers = details.getSubscriptionOfferDetails();
        if (offers != null && !offers.isEmpty()) {
            String token = options == null ? "" : options.optString("offer", "");
            item.setOfferToken(token.isEmpty() ? offers.get(0).getOfferToken() : token);
        }
        BillingFlowParams.Builder params = BillingFlowParams.newBuilder().setProductDetailsParamsList(Collections.singletonList(item.build()));
        if (options != null && !options.optString("accountId", "").isEmpty()) params.setObfuscatedAccountId(options.optString("accountId"));
        if (options != null && !options.optString("profileId", "").isEmpty()) params.setObfuscatedProfileId(options.optString("profileId"));
        flowId = id;
        flowProduct = productId;
        BillingResult launched = client.launchBillingFlow(current, params.build());
        if (launched.getResponseCode() != BillingClient.BillingResponseCode.OK) {
            flowId = -1;
            try {
                answer(id, outcome(launched, null, productId).get(0));
            } catch (JSONException error) {
                fail(id, "error", String.valueOf(error), null);
            }
        }
    }

    /** PurchasesUpdatedListener: the flow's outcome, or purchases changing outside one. */
    private static void updated(final BillingResult result, final List<Purchase> purchases) {
        MAIN.post(new Runnable() {
            @Override public void run() {
                try {
                    long id = flowId;
                    String product = flowProduct;
                    List<JSONObject> updates = outcome(result, purchases, product);
                    boolean answered = id < 0;
                    for (JSONObject update : updates) {
                        if (!answered && concerns(update, product)) {
                            flowId = -1;
                            answered = true;
                            answer(id, update);
                        } else {
                            nativeEmit(new JSONObject().put("event", "update").put("update", update).toString());
                        }
                    }
                } catch (JSONException error) {
                    nativeEmit("{\"event\":\"update\",\"update\":{\"status\":\"failed\",\"code\":\"error\",\"message\":" + JSONObject.quote(String.valueOf(error)) + "}}");
                }
            }
        });
    }

    /** Whether an update answers the flow for `product`. */
    private static boolean concerns(JSONObject update, String product) throws JSONException {
        if (!update.has("purchases")) return true;
        JSONArray list = update.getJSONArray("purchases");
        for (int index = 0; index < list.length(); index++) if (list.getJSONObject(index).getString("productId").equals(product)) return true;
        return false;
    }

    /** A BillingResult and its purchases as updates: one per purchase state, or the flow's failure. */
    private static List<JSONObject> outcome(BillingResult result, List<Purchase> purchases, String product) throws JSONException {
        List<JSONObject> updates = new ArrayList<>();
        int code = result.getResponseCode();
        if (code == BillingClient.BillingResponseCode.OK) {
            JSONArray purchased = new JSONArray();
            JSONArray pending = new JSONArray();
            if (purchases != null) {
                for (Purchase purchase : purchases) {
                    JSONObject json = purchase(purchase, null);
                    if (json == null) continue;
                    ("pending".equals(json.getString("state")) ? pending : purchased).put(json);
                }
            }
            if (purchased.length() > 0) updates.add(new JSONObject().put("status", "purchased").put("purchases", purchased));
            if (pending.length() > 0) updates.add(new JSONObject().put("status", "pending").put("purchases", pending));
            // OK with no purchase: a subscription change that applies at the next renewal.
            if (updates.isEmpty()) updates.add(withProduct(new JSONObject().put("status", "deferred"), product));
        } else if (code == BillingClient.BillingResponseCode.USER_CANCELED) {
            updates.add(withProduct(new JSONObject().put("status", "cancelled"), product));
        } else {
            JSONObject failed = withProduct(new JSONObject().put("status", "failed"), product);
            failed.put("code", code(code)).put("message", message(result)).put("responseCode", code);
            updates.add(failed);
        }
        return updates;
    }

    private static JSONObject withProduct(JSONObject update, String product) throws JSONException {
        return product == null ? update : update.put("productId", product);
    }

    // ---- Purchases -------------------------------------------------------------------------

    /** A Play purchase as the plugin's StorePurchase; null for one in no known state. */
    private static JSONObject purchase(Purchase purchase, String productType) throws JSONException {
        int state = purchase.getPurchaseState();
        if (state != Purchase.PurchaseState.PURCHASED && state != Purchase.PurchaseState.PENDING) return null;
        String productId = purchase.getProducts().isEmpty() ? "" : purchase.getProducts().get(0);
        if (productType == null) {
            ProductDetails details = DETAILS.get(productId);
            productType = details == null ? BillingClient.ProductType.INAPP : details.getProductType();
        }
        boolean subscription = BillingClient.ProductType.SUBS.equals(productType);
        JSONObject json = new JSONObject();
        json.put("productId", productId);
        json.put("kind", subscription ? "subscription" : "one-time");
        json.put("state", state == Purchase.PurchaseState.PENDING ? "pending" : "purchased");
        json.put("token", purchase.getPurchaseToken());
        if (purchase.getOrderId() != null) json.put("orderId", purchase.getOrderId());
        json.put("purchaseTime", purchase.getPurchaseTime());
        json.put("quantity", purchase.getQuantity());
        json.put("finished", purchase.isAcknowledged());
        if (subscription) json.put("autoRenewing", purchase.isAutoRenewing());
        JSONObject verification = new JSONObject();
        verification.put("store", "google-play");
        verification.put("packageName", purchase.getPackageName());
        verification.put("productId", productId);
        verification.put("purchaseToken", purchase.getPurchaseToken());
        verification.put("signedData", purchase.getOriginalJson());
        verification.put("signature", purchase.getSignature());
        json.put("verification", verification);
        return json;
    }

    private static void owned(final long id) {
        final JSONArray all = new JSONArray();
        query(BillingClient.ProductType.INAPP, all, id, new Runnable() {
            @Override public void run() {
                query(BillingClient.ProductType.SUBS, all, id, new Runnable() {
                    @Override public void run() { answer(id, all); }
                });
            }
        });
    }

    private static void query(final String type, final JSONArray into, final long id, final Runnable then) {
        client.queryPurchasesAsync(QueryPurchasesParams.newBuilder().setProductType(type).build(), new PurchasesResponseListener() {
            @Override public void onQueryPurchasesResponse(final BillingResult result, final List<Purchase> purchases) {
                MAIN.post(new Runnable() {
                    @Override public void run() {
                        if (result.getResponseCode() != BillingClient.BillingResponseCode.OK) { fail(id, result); return; }
                        try {
                            for (Purchase purchase : purchases) {
                                JSONObject json = purchase(purchase, type);
                                if (json != null) into.put(json);
                            }
                            then.run();
                        } catch (JSONException error) {
                            fail(id, "error", String.valueOf(error), null);
                        }
                    }
                });
            }
        });
    }

    private static void acknowledge(final long id, String token) {
        client.acknowledgePurchase(AcknowledgePurchaseParams.newBuilder().setPurchaseToken(token).build(), new AcknowledgePurchaseResponseListener() {
            @Override public void onAcknowledgePurchaseResponse(BillingResult result) { done(id, result); }
        });
    }

    private static void consume(final long id, String token) {
        client.consumeAsync(ConsumeParams.newBuilder().setPurchaseToken(token).build(), new ConsumeResponseListener() {
            @Override public void onConsumeResponse(BillingResult result, String consumed) { done(id, result); }
        });
    }

    /** Answers request `id` with the result of a call that returns nothing. Runs on any thread. */
    private static void done(final long id, final BillingResult result) {
        MAIN.post(new Runnable() {
            @Override public void run() {
                if (result.getResponseCode() == BillingClient.BillingResponseCode.OK) answer(id, JSONObject.NULL);
                else fail(id, result);
            }
        });
    }

    // ---- Answers ---------------------------------------------------------------------------

    /** BillingResponseCode → the plugin's error code (src/types.ts PurchasesErrorCode). */
    static String code(int responseCode) {
        switch (responseCode) {
            case BillingClient.BillingResponseCode.SERVICE_UNAVAILABLE:
            case BillingClient.BillingResponseCode.SERVICE_DISCONNECTED:
                return "service-unavailable";
            case BillingClient.BillingResponseCode.BILLING_UNAVAILABLE: return "billing-unavailable";
            case BillingClient.BillingResponseCode.ITEM_UNAVAILABLE: return "item-unavailable";
            case BillingClient.BillingResponseCode.DEVELOPER_ERROR: return "developer-error";
            case BillingClient.BillingResponseCode.ITEM_ALREADY_OWNED: return "already-owned";
            case BillingClient.BillingResponseCode.ITEM_NOT_OWNED: return "not-owned";
            case BillingClient.BillingResponseCode.NETWORK_ERROR: return "network";
            case BillingClient.BillingResponseCode.FEATURE_NOT_SUPPORTED: return "feature-not-supported";
            default: return "error";
        }
    }

    private static String message(BillingResult result) {
        String message = result.getDebugMessage();
        return message == null || message.isEmpty() ? "Google Play Billing answered " + result.getResponseCode() : message;
    }

    private static void answer(long id, Object value) {
        try {
            nativeEmit(new JSONObject().put("id", id).put("ok", true).put("value", value).toString());
        } catch (JSONException error) {
            fail(id, "error", String.valueOf(error), null);
        }
    }

    private static void fail(long id, BillingResult result) {
        fail(id, code(result.getResponseCode()), message(result), (long) result.getResponseCode());
    }

    private static void fail(long id, String code, String message, Long responseCode) {
        try {
            JSONObject json = new JSONObject().put("id", id).put("ok", false).put("code", code).put("message", message);
            if (responseCode != null) json.put("responseCode", responseCode);
            nativeEmit(json.toString());
        } catch (JSONException ignored) {
            // put() throws only for NaN numbers or a null key.
        }
    }
}
