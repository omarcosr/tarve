import type { ClipboardFormat, NativeCommand, NativeEvent } from "../protocol";
import { eventBytes } from "../bridge/bytes";
import { serializeImageSourceNow } from "../components/image";
import { imageOnly } from "./drag-data";
import type { AppClipboard, ClipboardChange, ClipboardWriteOptions } from "./types";

type ClipboardCommand = Extract<NativeCommand, { type: "clipboard" }>;
type ClipboardAnswer = Extract<NativeEvent, { type: "clipboard" }>;

export interface ClipboardHost {
  /** Sends a `clipboard` request; resolves with native's answer. */
  request(command: ClipboardCommand): Promise<NativeEvent>;
  /** Sends `clipboardWatch` (unanswered). */
  send(command: Extract<NativeCommand, { type: "clipboardWatch" }>): void;
  /** An `onChange` listener threw. */
  report(error: unknown): void;
  /** Native answered with another event: the error to throw, reported. */
  unexpected(): Error;
}

export interface ClipboardController {
  /** `app.clipboard`. */
  api: AppClipboard;
  /** This window's `clipboardChange` event. */
  changed(event: Extract<NativeEvent, { type: "clipboardChange" }>): void;
}

/**
 * The system clipboard (native/src/runtime/clipboard.rs): each call is one `clipboard` request,
 * and `onChange` keeps native's `clipboardWatch` on while it has a listener.
 */
export function createClipboard(host: ClipboardHost): ClipboardController {
  // One entry per onChange call, as Go's OnChange: the same listener added twice hears each change
  // twice until both are removed.
  const listeners = new Set<{ listen: (change: ClipboardChange) => void }>();

  async function request(action: "read" | "write", format: ClipboardFormat, fields: Partial<ClipboardCommand> = {}): Promise<ClipboardAnswer> {
    const event = await host.request({ ...fields, type: "clipboard", requestId: crypto.randomUUID(), action, format } as ClipboardCommand);
    if (event.type !== "clipboard") throw host.unexpected();
    if (!event.supported || event.error) throw new Error(`clipboard ${action} ${format}: ${event.error ?? "not supported"}`);
    return event;
  }

  function sensitive(options: ClipboardWriteOptions | undefined, name: string): { sensitive?: true } {
    if (options === undefined) return {};
    if (options === null || typeof options !== "object") throw new TypeError(`${name} options must be an object`);
    if (options.sensitive !== undefined && typeof options.sensitive !== "boolean") throw new TypeError(`${name} sensitive must be a boolean`);
    return options.sensitive ? { sensitive: true } : {};
  }

  const api: AppClipboard = {
    async readText() {
      return (await request("read", "text")).text;
    },
    async writeText(text, options) {
      if (typeof text !== "string") throw new TypeError("clipboard.writeText takes a string");
      await request("write", "text", { text, ...sensitive(options, "clipboard.writeText") });
    },
    async readHtml() {
      return (await request("read", "html")).html;
    },
    async writeHtml(html, options) {
      if (typeof html !== "string") throw new TypeError("clipboard.writeHtml takes a string");
      const marks = sensitive(options, "clipboard.writeHtml");
      const text = options?.text;
      if (text !== undefined && typeof text !== "string") throw new TypeError("clipboard.writeHtml text must be a string");
      await request("write", "html", { html, ...(text ? { text } : {}), ...marks });
    },
    async readImage() {
      const image = (await request("read", "image")).image;
      return image && { width: image.width, height: image.height, rgba: eventBytes(image.rgba) };
    },
    async writeImage(image, options) {
      // The pixels as they are at the call, though the same object was written before.
      const source = imageOnly(image, "clipboard.writeImage", serializeImageSourceNow);
      await request("write", "image", { image: source, ...sensitive(options, "clipboard.writeImage") });
    },
    async readFiles() {
      return (await request("read", "files")).files;
    },
    async writeFiles(paths, options) {
      if (!Array.isArray(paths) || paths.length === 0 || paths.some(path => typeof path !== "string" || !path)) {
        throw new TypeError("clipboard.writeFiles takes a non-empty array of paths");
      }
      await request("write", "files", { files: [...paths], ...sensitive(options, "clipboard.writeFiles") });
    },
    onChange(listener) {
      if (typeof listener !== "function") throw new TypeError("clipboard.onChange needs a listener");
      const first = listeners.size === 0;
      const entry = { listen: listener };
      listeners.add(entry);
      if (first) host.send({ type: "clipboardWatch", watching: true });
      return () => {
        if (listeners.delete(entry) && listeners.size === 0) host.send({ type: "clipboardWatch", watching: false });
      };
    },
  };

  return {
    api,
    changed(event) {
      const change: ClipboardChange = event.supported ? { supported: true } : { supported: false, error: event.error ?? "watching the clipboard is not supported" };
      const current = [...listeners];
      // Watching could not start, or stopped: native watches nothing, and the next onChange asks again.
      if (!event.supported) listeners.clear();
      for (const { listen } of current) {
        try { listen(change); } catch (error) { host.report(error); }
      }
    },
  };
}
