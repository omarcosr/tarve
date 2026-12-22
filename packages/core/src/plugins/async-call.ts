// `async: true` plugin symbols and library pointer functions: the call runs on a native worker thread and the JavaScript thread
// gets a Promise, the same way on Bun, Node.js, txiki.js and Android's QuickJS. Tarve's library
// opens the plugin library once more for a queue (tarve_ffi_queue_open, native/src/bridge/entry_points.rs:
// the same loaded copy, one more reference, released on close), reads each call's frame at once
// (tarve_ffi_call_async), runs the call on the queue's worker thread (its async calls run in order,
// one at a time) and posts the result to a threadsafe callback (native/src/threadsafe.rs), which
// wakes this thread.
import { ownLibraryPath } from "../bridge/binding";
import { threadsafeNative, threadsafeRecordCallback, type ThreadsafeCallback } from "../threadsafe";
import { callFrame, pointerFunction, toAddress, type FrameInvoke } from "./pointer";
import { registerAsyncCalls, type FfiSymbol } from "./ffi";

interface Pending {
  /** The buffers the call reads or writes: kept reachable until it ends. */
  readonly keep: readonly ArrayBufferView[];
  readonly settle: (status: bigint, bits: bigint) => void;
}

const pending = new Map<number, Pending>();
let nextCall = 1;
let completion: ThreadsafeCallback | undefined;

function completions(): ThreadsafeCallback {
  completion ??= threadsafeRecordCallback(([id, status, bits]) => {
    const call = pending.get(Number(id));
    if (!call) return;
    pending.delete(Number(id));
    call.settle(BigInt.asIntN(64, status!), bits!);
    releaseWhenIdle();
  });
  return completion;
}

/** Whether the completion callback is open (it keeps the process alive while it is). */
export function asyncCallbackOpen(): boolean {
  return completion !== undefined;
}

/** An open callback keeps the process alive: close it once nothing is in flight. */
function releaseWhenIdle(): void {
  if (pending.size) return;
  setTimeout(() => {
    if (pending.size || !completion) return;
    const idle = completion;
    // Forgotten first: closing runs the calls queued for other callbacks, and an async call one of
    // them makes needs a callback that stays open for its answer.
    completion = undefined;
    idle.close();
  }, 0);
}

const cString = (text: string) => new TextEncoder().encode(`${text}\0`);

/** One library's async calls: its worker queue, and the close that waits for calls in flight. */
export interface AsyncQueue {
  bind(name: string, symbol: FfiSymbol): (...args: unknown[]) => Promise<unknown>;
  /** Binds the function at `address` (as pointerFunction takes it) to this queue's worker. */
  bindAddress(address: number | bigint, symbol: FfiSymbol): (...args: unknown[]) => Promise<unknown>;
  /** Runs `closeLibrary` (and ends the worker) once no call is in flight; new calls reject from now on. */
  close(closeLibrary: () => void): void;
}

/** Opens a queue for the library at `path` (already open with the runtime's FFI). */
export function asyncQueue(path: string, owner: string): AsyncQueue {
  // Bun on Android: names this feature in the error, not the threadsafe callbacks it is built on.
  ownLibraryPath(`${owner}: async symbols`);
  const native = threadsafeNative();
  // Opened by the first binding that passes its checks, so a refused one leaves no worker open.
  let queue = 0;
  const open = (): number => {
    if (queue) return queue;
    // Native ids are process-wide: two copies of this module (two bundles, a Worker) never share a queue.
    queue = native.tarve_ffi_queue_open(cString(path));
    if (queue === 0) throw new Error(`${owner}: could not load native library ${path} for async calls`);
    return queue;
  };
  let inFlight = 0;
  let closing: (() => void) | undefined;
  const finish = () => {
    if (!closing || inFlight) return;
    if (queue) native.tarve_ffi_queue_close(queue);
    closing();
  };
  const bindAt = (address: bigint, symbol: FfiSymbol, label: string): ((...args: unknown[]) => Promise<unknown>) => {
    // The call being queued: `queued` registers it once its buffers are known.
    let current: { id: number; settle: Pending["settle"] } | undefined;
    const queued: FrameInvoke = (frame, buffer0, buffer1, buffer2, buffer3) => {
      const keep = [buffer0, buffer1, buffer2, buffer3];
      // V8 keeps small typed arrays inside its heap, where a collection may move them: reading
      // `.buffer` moves the bytes to a fixed backing store first (a no-op elsewhere).
      for (const buffer of keep) void buffer.buffer;
      pending.set(current!.id, { keep, settle: current!.settle });
      inFlight++;
      return native.tarve_ffi_call_async(frame, buffer0, buffer1, buffer2, buffer3);
    };
    const { view, trailer, call, read } = callFrame(address, symbol, label, native.tarve_ffi_check, queued, true);
    view.setUint32(trailer, open(), true);
    const result = new DataView(new ArrayBuffer(8));
    return (...values) => {
      if (closing) return Promise.reject(new Error(`${label}: the library is closed`));
      const id = nextCall++;
      if (nextCall > 0xffffffff) nextCall = 1;
      return new Promise((resolve, reject) => {
        const callback = completions();
        view.setUint32(trailer + 4, id, true);
        view.setBigUint64(trailer + 8, callback.pointer, true);
        const settle = (status: bigint, bits: bigint) => {
          inFlight--;
          if (status === 0n) {
            result.setBigUint64(0, bits, true);
            resolve(read(result, 0));
          } else reject(new Error(`${label}: the call failed on its worker thread (status ${status})`));
          finish();
        };
        current = { id, settle };
        let status: number;
        try {
          status = call(...values) as number;
        } catch (error) {
          // Thrown before `queued` (a bad argument) or by the native call itself after it.
          if (pending.delete(id)) {
            inFlight--;
            finish();
          }
          reject(error);
          releaseWhenIdle();
          return;
        }
        if (status !== 0) {
          pending.delete(id);
          inFlight--;
          reject(new Error(`${label}: tarve_ffi_call_async refused the call (status ${status})`));
          releaseWhenIdle();
          finish();
        }
      });
    };
  };
  return {
    bind(name, symbol) {
      const label = `${owner}: ${name}`;
      const address = BigInt(native.tarve_ffi_queue_symbol(open(), cString(name)));
      if (address === 0n) throw new Error(`${label}: symbol not found in ${path}`);
      return bindAt(address, symbol, label);
    },
    bindAddress(address, symbol) {
      const target = toAddress(address);
      return bindAt(target, symbol, `${owner}: pointerFunction(0x${target.toString(16)})`);
    },
    close(closeLibrary) {
      closing ??= closeLibrary;
      finish();
    },
  };
}

registerAsyncCalls(asyncQueue, pointerFunction);
