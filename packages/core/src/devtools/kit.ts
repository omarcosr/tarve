import { renderedTheme, type ThemeDefinition } from "../theme";

/**
 * What the devtools use of the core and of Node.js, handed to them by load.ts (core.ts). Values a
 * snapshot can hold: a variable is read through a function.
 */
export { connect } from "node:net";
export { settle } from "../app/automation";
export { STYLE_KEYS } from "../bridge/wire-keys";
export { Button } from "../components/button";
export { Input } from "../components/input";
export { Column, Row } from "../components/layout";
export { Pressable } from "../components/pressable";
export { Scroll } from "../components/scroll";
export { Text } from "../components/text";
export { Window } from "../components/window";
export { GRADIENT } from "../css-shadow";
export { runtimeHost } from "../host";
export { MEMO } from "../memo";
export { setComponentTrace } from "../reconciler";
export { foldsAt, foldVariants, logicalSide } from "../reconciler/variants";
export { STATE_KEYS, cssBackgroundLayers, darkTheme, lightTheme, resolveThemeStyle } from "../theme";

/** The theme of the window compiled last (theme.ts `renderedTheme`). */
export const currentTheme = (): ThemeDefinition => renderedTheme;
