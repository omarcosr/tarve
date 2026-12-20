import type { Product, ProductRequest, ProductType, Purchase, PurchaseOptions, PurchasesError, StoreIdKeyOptions, StoreName } from "./types";

/**
 * A purchase as the store reports it. Google Play only knows one-time and subscription
 * products (`kind: "one-time"`); the app's declared type makes it consumable or not.
 */
export interface StorePurchase extends Omit<Purchase, "type"> {
  kind: ProductType | "one-time";
}

/** What a store pushes, or answers a purchase flow with. */
export type StoreUpdate =
  | { status: "purchased" | "pending"; purchases: StorePurchase[] }
  | { status: "deferred" | "cancelled"; productId?: string }
  | { status: "failed"; productId?: string; error: PurchasesError };

/** What a store pushes: an update, or that the user's purchases changed and are to be read again (the Microsoft Store's license changes). */
export type StoreEvent = StoreUpdate | { status: "changed" };

/**
 * One store: the raw operations the plugin's engine (engine.ts) builds purchases on.
 * Implemented over the native library (native.ts), by the fake store (fake.ts), or
 * rejecting everything where purchases are unsupported.
 */
export interface StoreBackend {
  /** Absent when no store answers here. */
  readonly store?: StoreName;
  /** Connects to the store; rejects with a PurchasesError when it cannot be used. */
  connect(): Promise<void>;
  /** The products the store sells among `requests`, in its order; unknown ids are left out. */
  products(requests: readonly ProductRequest[]): Promise<Product[]>;
  /** Runs the store's purchase flow for `product` and answers its outcome. */
  purchase(product: Product, options: PurchaseOptions): Promise<StoreUpdate>;
  /** Purchases the store holds for the user: pending ones, unfinished ones, owned products and active subscriptions. */
  owned(): Promise<StorePurchase[]>;
  acknowledge(purchase: Purchase): Promise<void>;
  /** Uses up a consumable (Google Play consumes it, the Microsoft Store reports it fulfilled). */
  consume(purchase: Purchase): Promise<void>;
  storeIdKey(options: StoreIdKeyOptions): Promise<string>;
  /** Changes the store reports outside a purchase flow (a pending purchase completing, licenses changing). */
  onUpdate(listener: (event: StoreEvent) => void): () => void;
  close(): void;
}

/** A backend whose every operation rejects with `error` (an unsupported platform, a library that failed to load). */
export function failingBackend(error: PurchasesError, store?: StoreName): StoreBackend & { readonly error: PurchasesError } {
  const fail = () => Promise.reject(error);
  return {
    error,
    ...store ? { store } : {},
    connect: fail,
    products: fail,
    purchase: fail,
    owned: fail,
    acknowledge: fail,
    consume: fail,
    storeIdKey: fail,
    onUpdate: () => () => {},
    close() {},
  };
}
