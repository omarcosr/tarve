// The StoreBackend over the plugin's native library (native/src): Windows.Services.Store on
// Windows, the Play Billing Library (through the plugin's Java class) on Android. Requests go
// down as JSON (`purchases_request`); answers and store changes come back on the
// "purchases" event channel, from the library's threads.
import type { StoreBackend, StoreEvent, StorePurchase, StoreUpdate } from "./backend";
import { PurchasesError, type Product, type PurchasesErrorCode, type StoreName } from "./types";

/** C ABI of native/src/lib.rs. */
export const PURCHASES_SYMBOLS = {
  purchases_abi_version: { args: [], returns: "u32" },
  /** Hands over `tarve_plugin_emit`; 0, or a negative error (see `openError`). */
  purchases_open: { args: ["ptr"], returns: "i32" },
  /** One JSON request (UTF-8, `len` bytes); 0 when accepted, its answer arrives as an event. */
  purchases_request: { args: ["buffer", "u32"], returns: "i32" },
} as const;

export const PURCHASES_ABI_VERSION = 1;
export const PURCHASES_CHANNEL = "purchases";

/** What the library sends on the channel. */
export type NativeMessage =
  | { id: number; ok: true; value: unknown }
  | { id: number; ok: false; code: PurchasesErrorCode; message: string; responseCode?: number }
  | { event: "update"; update: NativeUpdate }
  /** Windows: the user's licenses changed (OfflineLicensesChanged): the engine reads the purchases again. */
  | { event: "changed" };

type NativeUpdate =
  | { status: "purchased" | "pending"; purchases: StorePurchase[] }
  | { status: "deferred" | "cancelled"; productId?: string }
  | { status: "failed"; productId?: string; code: PurchasesErrorCode; message: string; responseCode?: number };

export interface NativeLibrary {
  symbols: {
    purchases_abi_version(): number;
    purchases_open(emit: bigint): number;
    purchases_request(json: Uint8Array, length: number): number;
  };
}

export interface NativeBackendOptions {
  store: StoreName;
  library: NativeLibrary;
  emitAddress: bigint;
  /** Subscribes to the event channel. */
  events(listener: (data: Uint8Array) => void): () => void;
  /** Request fields the store needs (Windows: the window its purchase dialog belongs to). */
  context?(): Record<string, unknown>;
}

const OPEN_ERRORS: Record<number, string> = {
  [-1]: "the emit address is null",
  [-2]: "Java is not reachable here (the plugin needs the Tarve runtime's own process, after its activity started)",
  [-3]: "the plugin's Java class could not start (was the APK built with tarve build, with the plugin's package.json tarve.android?)",
};

export function nativeBackend(options: NativeBackendOptions): StoreBackend {
  const { library } = options;
  const abi = library.symbols.purchases_abi_version();
  if (abi !== PURCHASES_ABI_VERSION) throw new PurchasesError("error", `@tarve/plugin-purchases: native ABI ${abi}, expected ${PURCHASES_ABI_VERSION}`);
  const replies = new Map<number, { resolve(value: unknown): void; reject(error: PurchasesError): void }>();
  const listeners = new Set<(event: StoreEvent) => void>();
  const decoder = new TextDecoder();
  const encoder = new TextEncoder();
  let serial = 0;
  let closed = false;

  const toUpdate = (update: NativeUpdate): StoreUpdate => update.status === "failed"
    ? { status: "failed", ...update.productId !== undefined ? { productId: update.productId } : {}, error: new PurchasesError(update.code, update.message, update.responseCode) }
    : update;
  const report = (event: StoreEvent) => { for (const listener of [...listeners]) listener(event); };

  const request = <T>(op: string, fields: Record<string, unknown> = {}): Promise<T> => {
    if (closed) return Promise.reject(new PurchasesError("service-unavailable", "The purchases connection is closed", -1));
    const id = ++serial;
    const json = encoder.encode(JSON.stringify({ ...options.context?.(), ...fields, id, op }));
    return new Promise<T>((resolve, reject) => {
      replies.set(id, { resolve: resolve as (value: unknown) => void, reject });
      const status = library.symbols.purchases_request(json, json.byteLength);
      if (status !== 0) {
        replies.delete(id);
        reject(new PurchasesError("error", `purchases_request(${op}) failed: ${status}`));
      }
    });
  };

  const off = options.events(data => {
    const message = JSON.parse(decoder.decode(data)) as NativeMessage;
    if ("id" in message) {
      const reply = replies.get(message.id);
      if (!reply) return;
      replies.delete(message.id);
      if (message.ok) reply.resolve(message.value);
      else reply.reject(new PurchasesError(message.code, message.message, message.responseCode));
    } else if (message.event === "update") {
      report(toUpdate(message.update));
    } else if (message.event === "changed") {
      report({ status: "changed" });
    }
  });
  const opened = library.symbols.purchases_open(options.emitAddress);
  if (opened !== 0) {
    off();
    throw new PurchasesError("error", `@tarve/plugin-purchases: ${OPEN_ERRORS[opened] ?? `purchases_open failed (${opened})`}`);
  }

  return {
    store: options.store,
    connect: () => request<void>("connect"),
    products: requests => request<Product[]>("products", { products: requests }),
    purchase: async (product, purchaseOptions) => toUpdate(await request<NativeUpdate>("purchase", { product, options: purchaseOptions })),
    owned: () => request<StorePurchase[]>("owned"),
    acknowledge: purchase => request<void>("acknowledge", { purchase }),
    consume: purchase => request<void>("consume", { purchase }),
    storeIdKey: keyOptions => request<string>("storeIdKey", { ...keyOptions }),
    onUpdate(listener) {
      listeners.add(listener);
      return () => { listeners.delete(listener); };
    },
    close() {
      if (closed) return;
      closed = true;
      off();
      for (const reply of replies.values()) reply.reject(new PurchasesError("service-unavailable", "The app closed before the store answered", -1));
      replies.clear();
      listeners.clear();
    },
  };
}
