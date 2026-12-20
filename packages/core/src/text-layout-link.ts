import type { NativeTextClient } from "./protocol";
import type { TextClientState, TextLayout } from "./text-layout";

/** What createApp and the reconciler need of text-layout.ts, which only an app that lays text out loads. */

/** The app's fonts (`createApp`'s `fontFaces`) before its window registered them: the first layout does. */
let appFonts: readonly Uint8Array[] | undefined;
/** Registers fonts with the layouts' native side, once the first layout reached it. */
let registerFonts: ((fonts: readonly Uint8Array[]) => void) | undefined;
let layoutHandle: ((layout: TextLayout) => number) | undefined;

/**
 * @internal `createApp`: the app's fonts, which layouts made before its window registered them
 * use too (`undefined` once the window has them).
 */
export function setAppFonts(fonts: readonly Uint8Array[] | undefined): void {
  if (registerFonts && fonts) registerFonts(fonts);
  else appFonts = fonts;
}

/** @internal text-layout.ts, as its first layout reaches native: registers fonts from now on, and answers the app's so far. */
export function takeAppFonts(register: (fonts: readonly Uint8Array[]) => void): readonly Uint8Array[] | undefined {
  registerFonts = register;
  const fonts = appFonts;
  appFonts = undefined;
  return fonts;
}

/** @internal text-layout.ts: how a layout's native handle is read. */
export function setLayoutHandle(read: (layout: TextLayout) => number): void {
  layoutHandle = read;
}

/** @internal The `textClient` a node carries: its lines' layouts as their handles. */
export function nativeTextClient(client: TextClientState): NativeTextClient {
  if (!client.lines) return client as NativeTextClient;
  return { ...client, lines: client.lines.map(line => line && { layout: layoutHandle!(line.layout), x: line.x, y: line.y }) };
}
