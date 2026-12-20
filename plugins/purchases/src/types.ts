/** The store behind the plugin: Google Play on Android, the Microsoft Store on Windows, or the fake store of tests. */
export type StoreName = "google-play" | "microsoft-store" | "fake";

/**
 * Consumables are bought again and again (coins), non-consumables once (an unlock),
 * subscriptions renew. Google Play does not know which one-time products are consumable:
 * the app's declared type decides whether `finish` consumes or acknowledges.
 */
export type ProductType = "consumable" | "non-consumable" | "subscription";

/** A product the app sells: its store id and type. */
export interface ProductRequest {
  id: string;
  type: ProductType;
}

export interface PricingPhase {
  /** The store's localized, formatted price ("R$ 9,90", "Free"). */
  price: string;
  /** The price in millionths of the currency unit, when the store gives one (Google Play). */
  priceMicros?: number;
  /** ISO 4217 currency code. */
  currency?: string;
  /** One billing period, as an ISO 8601 duration ("P1W", "P1M", "P1Y"). */
  period: string;
  /** Billing periods this phase lasts; absent: it repeats until the subscription ends. */
  cycles?: number;
}

/** One way to buy a subscription: a base plan or a discounted/trial offer (Google Play), a SKU (Microsoft Store). */
export interface SubscriptionOffer {
  /** What `purchase(id, { offer })` takes. */
  token: string;
  basePlanId?: string;
  offerId?: string;
  tags: string[];
  /** In order: a free trial or introductory price first, the regular price last. */
  phases: PricingPhase[];
}

export interface Product {
  id: string;
  type: ProductType;
  title: string;
  description: string;
  /** Localized, formatted price: a one-time product's, or a subscription's regular price in its first offer. */
  price: string;
  priceMicros?: number;
  currency?: string;
  /** Subscriptions: every offer the store gives this user. */
  offers?: SubscriptionOffer[];
  /** Microsoft Store: the add-on's Store ID. */
  storeId?: string;
}

/** A pending purchase waits on the buyer (cash, a bank transfer); it becomes purchased later or disappears. */
export type PurchaseState = "pending" | "purchased";

/**
 * What a server needs to check a purchase with the store. A client never verifies its own
 * purchases: anything on the device can be forged, so unlock content on the server's word.
 */
export type PurchaseVerification =
  | {
    store: "google-play";
    packageName: string;
    productId: string;
    /** For the Google Play Developer API (purchases.products / purchases.subscriptionsv2). */
    purchaseToken: string;
    /** The purchase's signed JSON and its RSA signature (the app's Play Console license key verifies it). */
    signedData: string;
    signature: string;
  }
  | {
    store: "microsoft-store";
    /** The add-on's Store ID, for the Microsoft Store collection and purchase services. */
    storeId: string;
    skuStoreId?: string;
    /** A consumable's fulfillment tracking id. */
    trackingId?: string;
  }
  | { store: "fake"; token: string };

export interface Purchase {
  productId: string;
  type: ProductType;
  state: PurchaseState;
  /** The store's id of this purchase (Google Play's purchase token); stable across runs. */
  token: string;
  orderId?: string;
  /** Milliseconds since the epoch; absent when the store does not tell (the Microsoft Store). */
  purchaseTime?: number;
  quantity: number;
  /**
   * The app finished it: acknowledged (Google Play refunds a purchase left unacknowledged for
   * three days) or, for a consumable, consumed or fulfilled.
   */
  finished: boolean;
  autoRenewing?: boolean;
  /** Microsoft Store: when the license ends (a subscription), in milliseconds since the epoch. */
  expiresAt?: number;
  verification: PurchaseVerification;
}

/** A purchase flow's outcome, and what `onUpdate` listeners receive. */
export type PurchaseUpdate =
  | { status: "purchased"; productId: string; purchase: Purchase }
  | { status: "pending"; productId: string; purchase: Purchase }
  /** Google Play: a subscription change that takes effect at the next renewal (a deferred replacement). */
  | { status: "deferred"; productId: string }
  | { status: "cancelled"; productId: string }
  | { status: "failed"; productId?: string; error: PurchasesError };

export interface PurchaseOptions {
  /** Subscriptions: the offer's `token` (default: the first offer). */
  offer?: string;
  /** Google Play: an obfuscated id of the app's user account, for fraud checks and the server. */
  accountId?: string;
  /** Google Play: an obfuscated id of the user's profile inside the account. */
  profileId?: string;
}

export interface Availability {
  supported: boolean;
  store?: StoreName;
  /** Why purchases are unsupported here. */
  reason?: string;
  code?: PurchasesErrorCode;
}

export type PurchasesErrorCode =
  | "unsupported"
  | "service-unavailable"
  | "billing-unavailable"
  | "network"
  | "item-unavailable"
  | "already-owned"
  | "not-owned"
  | "developer-error"
  | "feature-not-supported"
  | "unknown-product"
  | "pending"
  | "error";

export class PurchasesError extends Error {
  override readonly name = "PurchasesError";
  readonly code: PurchasesErrorCode;
  /** The store's own code (Google Play's BillingResponseCode, a Windows HRESULT). */
  readonly responseCode?: number;

  constructor(code: PurchasesErrorCode, message: string, responseCode?: number) {
    super(message);
    this.code = code;
    if (responseCode !== undefined) this.responseCode = responseCode;
  }
}

/** Google Play's BillingResponseCode → the plugin's error code. */
export function playErrorCode(responseCode: number): PurchasesErrorCode {
  switch (responseCode) {
    case 2: case -1: case -3: return "service-unavailable";
    case 3: return "billing-unavailable";
    case 4: return "item-unavailable";
    case 5: return "developer-error";
    case 7: return "already-owned";
    case 8: return "not-owned";
    case 12: return "network";
    case -2: return "feature-not-supported";
    default: return "error";
  }
}

/** Microsoft Store: options of `storeIdKey`, the key a server uses with the Microsoft Store services. */
export interface StoreIdKeyOptions {
  /** "collections" (GetCustomerCollectionsIdAsync) or "purchase" (GetCustomerPurchaseIdAsync). */
  kind: "collections" | "purchase";
  /** An Azure AD access token for https://onestore.microsoft.com, issued to your server. */
  serviceTicket: string;
  /** Your id of the user, echoed in the key. */
  publisherUserId?: string;
}
