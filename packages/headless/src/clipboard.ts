import type { NativeBridge } from "@tarve/core";

type NativeCommand = Parameters<NativeBridge["send"]>[0];
type NativeEvent = Parameters<Parameters<NativeBridge["start"]>[1]>[0];
type ClipboardCommand = Extract<NativeCommand, { type: "clipboard" }>;
type ClipboardAnswer = Extract<NativeEvent, { type: "clipboard" }>;

/** What the simulated clipboard holds: each format a copy put there. An image is straight RGBA. */
export interface ClipboardContents {
  text?: string;
  html?: string;
  image?: { width: number; height: number; rgba: Uint8Array };
  files?: string[];
}

/**
 * The system clipboard of a headless process, shared by every headless app as a system's is by
 * its windows: `app.clipboard` reads and writes it, and a text field's Copy, Cut and Paste (the
 * shortcuts, the edit menu, the touch toolbar) use its text. A test reads and fills it directly.
 */
export class SimulatedClipboard {
  private held: ClipboardContents = {};
  private readonly listeners = new Set<() => void>();

  /** A copy of what it holds. */
  read(): ClipboardContents {
    const { image, files, ...rest } = this.held;
    return { ...rest, ...(image ? { image: { ...image, rgba: image.rgba.slice() } } : {}), ...(files ? { files: [...files] } : {}) };
  }

  /** Replaces what it holds, as a copy does (`{}` empties it); watching apps hear the change. */
  write(contents: ClipboardContents): void {
    const { text, html, image, files } = contents;
    this.held = {
      ...(text !== undefined ? { text } : {}),
      ...(html !== undefined ? { html } : {}),
      ...(image ? { image: { width: image.width, height: image.height, rgba: image.rgba.slice() } } : {}),
      ...(files ? { files: [...files] } : {}),
    };
    for (const listener of [...this.listeners]) listener();
  }

  /** Empties it without telling anyone, as a fresh session starts (`@tarve/test`'s `cleanup`). */
  reset(): void {
    this.held = {};
  }

  /** Calls `listener` after every write; returns the function that stops it. */
  onChange(listener: () => void): () => void {
    this.listeners.add(listener);
    return () => { this.listeners.delete(listener); };
  }

  /** The text the WebAssembly runtime's Copy, Cut and Paste use (native/src/web.rs `setClipboard`). */
  text(): string | undefined {
    return this.held.text;
  }

  setText(text: string): void {
    this.write({ text });
  }

  /** Answers an app's `clipboard` request as the desktop runtime does. */
  answer(command: ClipboardCommand): ClipboardAnswer {
    const base = { type: "clipboard", requestId: command.requestId, supported: true } as const;
    const format = command.format ?? "text";
    if (command.action === "read") {
      const held = this.held;
      switch (format) {
        case "text":
          return held.text === undefined ? base : { ...base, text: held.text };
        case "html":
          return held.html === undefined ? base : { ...base, html: held.html };
        case "image":
          return held.image ? { ...base, image: { width: held.image.width, height: held.image.height, rgba: held.image.rgba.slice() } } : base;
        case "files":
          return held.files ? { ...base, files: [...held.files] } : base;
      }
    }
    switch (format) {
      case "text":
        this.write({ text: command.text ?? "" });
        return base;
      case "html":
        this.write({ html: command.html ?? "", ...(command.text !== undefined ? { text: command.text } : {}) });
        return base;
      case "files":
        this.write({ files: command.files ?? [] });
        return base;
      case "image": {
        const source = command.image;
        if (source?.kind !== "rgba") return { ...base, error: "the headless clipboard takes RGBA images only" };
        const rgba = bytesOf(source.data);
        this.write({ image: { width: source.width, height: source.height, rgba: source.premultiplied ? straight(rgba) : rgba } });
        return base;
      }
    }
  }
}

function bytesOf(data: string | { readonly bytes: Uint8Array }): Uint8Array {
  if (typeof data !== "string") return data.bytes.slice();
  const bytes = Buffer.from(data, "base64");
  return new Uint8Array(bytes.buffer, bytes.byteOffset, bytes.byteLength).slice();
}

/** Premultiplied RGBA as straight RGBA, which a clipboard read returns. */
function straight(rgba: Uint8Array): Uint8Array {
  const out = rgba.slice();
  for (let i = 0; i < out.length; i += 4) {
    const alpha = out[i + 3]!;
    if (alpha === 0 || alpha === 255) continue;
    for (let k = 0; k < 3; k++) out[i + k] = Math.min(255, Math.round((out[i + k]! * 255) / alpha));
  }
  return out;
}

/** The clipboard of this process's headless apps. */
export const headlessClipboard = new SimulatedClipboard();
