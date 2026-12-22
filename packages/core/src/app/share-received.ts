// `app.onShareReceived`: what other apps share with this one through Android's share sheet
// (SEND and SEND_MULTIPLE intents, as package.json `tarve.android.shareTargets` declares). The
// share the app was launched with also reaches listeners added later, once, like `onOpenUrl`.
import type { NativeEvent } from "../protocol";

/** Shared text (a link is text too), its subject, and the shared files copied into the app's cache. */
export interface SharedContent {
  /** The intent's MIME type (`text/plain`, `image/*`, …). */
  mimeType: string;
  text?: string;
  subject?: string;
  /** Absolute paths of the shared images and files, copied into the app's cache. */
  files: string[];
}
/** `initial`: the app was launched with this share; false while it was running. */
export interface ShareReceivedEvent { initial: boolean }
export type ShareReceivedListener = (content: SharedContent, event: ShareReceivedEvent) => void;

export interface ShareReceiver {
  onShareReceived(listener: ShareReceivedListener): () => void;
  deliver(event: Extract<NativeEvent, { type: "shareReceived" }>): void;
  dispose(): void;
}

export function createShareReceiver(report: (error: unknown) => void): ShareReceiver {
  // Each listener's latest subscription: only its replay of the launch's shares runs.
  const listeners = new Map<ShareReceivedListener, object>();
  /** The launch's shares, replayed to listeners added after they came. */
  const launched: SharedContent[] = [];
  let disposed = false;
  const call = (listener: ShareReceivedListener, content: SharedContent, initial: boolean) => {
    try { listener({ ...content, files: [...content.files] }, { initial }); } catch (error) { report(error); }
  };
  return {
    onShareReceived(listener) {
      if (typeof listener !== "function") throw new TypeError("onShareReceived: listener must be a function");
      const subscription = {};
      listeners.set(listener, subscription);
      const replay = [...launched];
      queueMicrotask(() => {
        for (const content of replay) if (!disposed && listeners.get(listener) === subscription) call(listener, content, true);
      });
      return () => { listeners.delete(listener); };
    },
    deliver(event) {
      if (disposed) return;
      const content: SharedContent = {
        mimeType: event.mimeType, files: [...event.files],
        ...event.text !== undefined ? { text: event.text } : {}, ...event.subject !== undefined ? { subject: event.subject } : {},
      };
      if (event.initial) launched.push(content);
      for (const listener of [...listeners.keys()]) call(listener, content, event.initial);
    },
    dispose() {
      disposed = true;
      listeners.clear();
    },
  };
}
