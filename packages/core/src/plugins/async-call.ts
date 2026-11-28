// `async: true` plugin symbols: the call runs on a native worker thread and the JavaScript thread
// gets a Promise, the same way on Bun, Node.js, txiki.js and Android's QuickJS. Tarve's library
// reads the frame at once (tarve_ffi_call_async, native/src/bridge/entry_points.rs), runs the call on
// the library's own worker thread (its async calls run in order, one at a time) and posts the result
// to a threadsafe callback (native/src/threadsafe.rs), which wakes this thread.
import { threadsafeNative, threadsafeRecordCallback, type ThreadsafeCallback } from "../threadsafe";
import { callFrame } from "./pointer";
import { registerAsyncCalls, type FfiSymbol } from "./ffi";

interface Pending {
  /** The buffers the call reads or writes: kept reachable until it ends. */
  readonly keep: readonly ArrayBufferView[];
  readonly settle: (bits: bigint) => void;
}

const pending = new Map<number, Pending>();
let nextCall = 1;
let nextQueue = 1;
let completion: ThreadsafeCallback | undefined;

function completions(): ThreadsafeCallback {
  completion ??= threadsafeRecordCallback(([id, , bits]) => {
    const call = pending.get(Number(id));
    if (!call) return;
    pending.delete(Number(id));
    call.settle(bits!);
    // An open callback keeps the process alive: close it once nothing is in flight.
    if (!pending.size) setTimeout(() => {
      if (pending.size || !completion) return;
      completion.close();
      completion = undefined;
    }, 0);
  });
  return completion;
}

const cString = (text: string) => new TextEncoder().encode(`${text}\0`);

/** One library's async calls: its worker queue, and the close that waits for calls in flight. */
export interface AsyncQueue {
  bind(path: string, name: string, symbol: FfiSymbol, owner: string): (...args: unknown[]) => Promise<unknown>;
  /** Runs `closeLibrary` (and ends the worker) once no call is in flight; new calls reject from now on. */
  close(closeLibrary: () => void): void;
}

export function asyncQueue(): AsyncQueue {
  const native = threadsafeNative();
  const queue = nextQueue++;
  let inFlight = 0;
  let closing: (() => void) | undefined;
  const finish = () => {
    if (!closing || inFlight) return;
    native.tarve_ffi_queue_close(queue);
    closing();
  };
  return {
    bind(path, name, symbol, owner) {
      const label = `${owner}: ${name}`;
      const address = BigInt(native.tarve_ffi_symbol(cString(path), cString(name)));
      if (address === 0n) throw new Error(`${label}: symbol not found in ${path}`);
      const call = callFrame(address, symbol, label, native.tarve_ffi_check);
      return (...values) => {
        if (closing) return Promise.reject(new Error(`${label}: the library is closed`));
        let passed: ArrayBufferView[];
        try { passed = call.write(values); } catch (error) { return Promise.reject(error); }
        // V8 keeps small typed arrays inside its heap, where a collection may move them: reading
        // `.buffer` moves the bytes to a fixed backing store first (a no-op elsewhere).
        for (const buffer of passed) void buffer.buffer;
        const id = nextCall++;
        if (nextCall > 0xffffffff) nextCall = 1;
        return new Promise((resolve, reject) => {
          const callback = completions();
          pending.set(id, { keep: passed, settle: bits => { inFlight--; resolve(call.read(bits)); finish(); } });
          inFlight++;
          const status = native.tarve_ffi_call_async(call.frame, passed[0]!, passed[1]!, passed[2]!, passed[3]!, queue, callback.pointer, id);
          if (status !== 0) {
            pending.delete(id);
            inFlight--;
            reject(new Error(`${label}: tarve_ffi_call_async refused the call (status ${status})`));
          }
        });
      };
    },
    close(closeLibrary) {
      closing ??= closeLibrary;
      finish();
    },
  };
}

registerAsyncCalls(asyncQueue);
