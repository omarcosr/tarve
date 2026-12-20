import type * as Kit from "./kit";

/*
 * The core the devtools use (kit.ts), set by load.ts. Devtools import it from here, never from the
 * core's modules: a bundler that loads the devtools on first use would also make every module they
 * import, most of the core, initialize lazily.
 */
export let connect: typeof Kit.connect;
export let settle: typeof Kit.settle;
export let STYLE_KEYS: typeof Kit.STYLE_KEYS;
export let Button: typeof Kit.Button;
export let Input: typeof Kit.Input;
export let Column: typeof Kit.Column;
export let Row: typeof Kit.Row;
export let Pressable: typeof Kit.Pressable;
export let Scroll: typeof Kit.Scroll;
export let Text: typeof Kit.Text;
export let Window: typeof Kit.Window;
export let GRADIENT: typeof Kit.GRADIENT;
export let runtimeHost: typeof Kit.runtimeHost;
export let MEMO: typeof Kit.MEMO;
export let setComponentTrace: typeof Kit.setComponentTrace;
export let foldsAt: typeof Kit.foldsAt;
export let foldVariants: typeof Kit.foldVariants;
export let logicalSide: typeof Kit.logicalSide;
export let STATE_KEYS: typeof Kit.STATE_KEYS;
export let cssBackgroundLayers: typeof Kit.cssBackgroundLayers;
export let darkTheme: typeof Kit.darkTheme;
export let lightTheme: typeof Kit.lightTheme;
export let resolveThemeStyle: typeof Kit.resolveThemeStyle;
export let currentTheme: typeof Kit.currentTheme;

export function provideCore(kit: typeof Kit): void {
  ({
    connect, settle, STYLE_KEYS, Button, Input, Column, Row, Pressable, Scroll, Text, Window, GRADIENT, runtimeHost, MEMO,
    setComponentTrace, foldsAt, foldVariants, logicalSide, STATE_KEYS, cssBackgroundLayers, darkTheme, lightTheme, resolveThemeStyle, currentTheme,
  } = kit);
}
