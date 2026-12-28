/** Renderer-independent, versioned messages crossing the C ABI as UTF-8 JSON. */
export const NATIVE_ABI_VERSION = 16;
export const PROTOCOL_VERSION = 75;
/** Bits of `NativeNode.pointerHandlers`. */
export const POINTER_HANDLERS = { press: 1, doubleClick: 2, wheel: 4, contextMenu: 8 } as const;
export * from "./values";
import type { STYLE_KEYS, STATE_STYLE_KEYS, RUN_STYLE_KEYS, STYLE_ENUMS, NUMERIC_MOTION_PROPERTIES, MOTION_PROPERTIES, MOTION_EASINGS } from "./generated/style-keys";
export type { StyleKey, StateStyleKey, RunStyleKey } from "./generated/style-keys";
import type { Length, NodeKind, Insets, Margins, Paddings, CornerRadius, OutlineStyle, BorderStyle, TextShadow, Transform, BoxShadow, Gradient, UserSelect, TextDecoration, SyntaxTheme, TextHighlight } from "./values";
import type { NativeScene3d } from "./values";
export type Renderer = "auto" | "gpu" | "cpu";
/** Numeric properties: usable in `motionFrom` and AnimatePresence enter/exit values. */
export type NumericMotionProperty = "width" | "height" | "top" | "right" | "bottom" | "left" | "opacity" | "radius";
/** Colour and shadow properties also transition on hover/active/focus/disabled changes. */
export type MotionProperty = NumericMotionProperty | "background" | "foreground" | "borderColor" | "boxShadow" | "textShadow" | "transform" | "glass" | "visibility";
/**
 * `spring`: a damped spring with one soft overshoot, settled at the end of the duration.
 * `step-start` and `step-end`: CSS's, `steps(1, jump-start)` and `steps(1, jump-end)`.
 */
export type NamedMotionEasing = "linear" | "ease" | "easeIn" | "easeOut" | "easeInOut" | "spring" | "step-start" | "step-end";
/**
 * A damped spring stepped natively: its run lasts until it comes to rest (the transition's
 * `duration` does not cut it short), and a retargeted one goes on at the velocity it has.
 * Physical when `stiffness`, `damping` or `mass` is set (Framer Motion's defaults 100, 10, 1);
 * else perceptual: `duration` (ms, the transition's by default) and `bounce` (-1 < bounce < 1,
 * 0 critically damped, above 0 overshoots) as SwiftUI's `.spring(duration:bounce:)`.
 */
export interface SpringEasing {
  type: "spring";
  stiffness?: number;
  damping?: number;
  mass?: number;
  /** Initial velocity in trips per second toward the target (SwiftUI's `initialVelocity`). */
  velocity?: number;
  duration?: number;
  bounce?: number;
}
/** A named curve, CSS `cubic-bezier(x1, y1, x2, y2)` or `steps(n, jump-start|jump-end|jump-none|jump-both)`, or a spring. */
export type MotionEasing = NamedMotionEasing | `cubic-bezier(${string})` | `steps(${string})` | SpringEasing;
export interface MotionTransition {
  /** Duration in milliseconds. Defaults to 200 when omitted. */
  duration?: number;
  /** Delay in milliseconds. Defaults to 0. */
  delay?: number;
  easing?: MotionEasing;
}
/** Values an animation moves between: numbers, colours/gradients, shadows and a transform. */
export type AnimationValues = MotionValues & Pick<StateStyle, "background" | "foreground" | "borderColor" | "boxShadow" | "textShadow">;
/**
 * CSS `animation` over two keyframes. `from` names the animated properties; `to` defaults to the
 * style's own value for each. `iterations` (1 by default) may be `"infinite"`; `direction:
 * "alternate"` plays every other run backwards. A changed animation starts over, an unchanged one
 * runs on through re-renders, removing it stops it (the style's own values show again).
 */
export interface StyleAnimation {
  from: AnimationValues;
  to?: AnimationValues;
  /** One run, in milliseconds (1000 by default). */
  duration?: number;
  delay?: number;
  easing?: MotionEasing;
  iterations?: number | "infinite";
  direction?: "normal" | "alternate";
}
/** `layout`: how a node with the `layout` prop moves to a new box (`all`, else 200 ms ease, by default). */
export type MotionTransitions = Partial<Record<MotionProperty | "all" | "layout", MotionTransition>>;
/** Starting (`motionFrom`, `enter`) or ending (`exit`) values: numbers, and a `transform` (object or CSS string). */
export type MotionValues = Partial<Record<NumericMotionProperty, number>> & { transform?: Transform | string };
/**
 * Liquid-glass material: what is behind the box shows through blurred and bent at the
 * edges, under the box's `background` colour as a tint. Every renderer paints it
 * (D3D11, Vello and the CPU renderer); with only `blur` it is a plain backdrop blur.
 */
export interface GlassMaterial {
  /** Blur radius in px of what is behind the box (CSS `backdrop-filter: blur()`), 0–64. */
  blur: number;
  /** Colour saturation of the blurred backdrop; 1 leaves it, iOS uses about 1.6. */
  saturate?: number;
  /** How far in px the backdrop bends along the rounded edge (the lens), 0 for none. */
  refraction?: number;
  /** Brightness 0–1 of the rim, the edge reflections and the sheen. */
  highlight?: number;
  /** How much the flat part enlarges the backdrop, as a thick lens does: 0–0.3 (0.06 is iOS-like). */
  magnify?: number;
  /**
   * Boxes painted in one frame with the same key fuse like drops of liquid: their
   * shapes join smoothly where they come within `blend` px of each other. Boxes under
   * different `maskImage`s do not fuse.
   */
  merge?: string;
  /** How far apart in px two merged boxes start bridging. Default 0 (touching). */
  blend?: number;
  /**
   * CSS `backdrop-filter` functions after `blur`, in order: the colour functions (after `saturate`)
   * and further blurs, which compose with `blur` into one whose variance is theirs added. With
   * `blur` 0, the colour functions before the list's first blur run before the blur. Each result
   * is clamped, as CSS does. `opacity()` shows that share of the filtered backdrop over the
   * unfiltered one.
   */
  filter?: BackdropFilterFunction[];
}
/** One CSS `backdrop-filter` function of a glass: a colour function or a blur (its radius in px). */
export type BackdropFilterFunction = ColorFilterFunction | { blur: number };
/**
 * A CSS filter colour function, as Filter Effects defines it (in sRGB, as Chrome applies them).
 * Amounts are fractions (1 is 100%; grayscale, invert, opacity and sepia stop at 1), `hueRotate`
 * is in degrees.
 */
export type ColorFilterFunction =
  | { grayscale: number } | { sepia: number } | { saturate: number } | { hueRotate: number }
  | { invert: number } | { brightness: number } | { contrast: number } | { opacity: number };
/** CSS `drop-shadow()`: offsets and blur radius in px; without `color` (or `"currentColor"`), the node's current colour. */
export interface FilterDropShadow { x: number; y: number; blur?: number; color?: string }
/** One CSS `filter` function: `blur` is the gaussian's standard deviation in px. */
export type FilterFunction = { blur: number } | { dropShadow: FilterDropShadow } | ColorFilterFunction;
/** The object form of `filter`: its functions run in the order its keys are written. */
export interface FilterObject {
  blur?: number; dropShadow?: FilterDropShadow;
  grayscale?: number; sepia?: number; saturate?: number; hueRotate?: number;
  invert?: number; brightness?: number; contrast?: number; opacity?: number;
}
export interface StateStyle {
  /** Liquid-glass material behind the box; `background` is its tint. */
  glass?: GlassMaterial;
  /** CSS `backdrop-filter: blur(n)`: what lies behind the box, blurred (a glass without lens or rim). */
  backdropBlur?: number;
  /**
   * CSS `backdrop-filter`: `blur()` and the colour functions of `filter` (`grayscale()`, `saturate()`,
   * `opacity()`, …) in the order written (`"brightness(2) blur(8px)"` brightens before blurring).
   */
  backdropFilter?: string;
  /**
   * CSS `filter`: `blur()`, `drop-shadow()`, `grayscale()`, `sepia()`, `saturate()`, `hue-rotate()`,
   * `invert()`, `brightness()`, `contrast()` and `opacity()` in any order (`"grayscale(1) blur(4px)"`),
   * the object form or a list of functions. A childless box whose paint the filter changes as it
   * would a layer's (a solid fill, or draws whose colours no colour function clamps) blurs and
   * recolours as it paints (`opacity()` fades it as one group, as `opacity` does); anything else
   * (children, which may overlap, text, images, gradients, a drop shadow) is rasterized on the CPU
   * through the filter and drawn as an image.
   */
  filter?: string | FilterObject | FilterFunction[];
  /**
   * CSS `mask-image` with a gradient (`"linear-gradient(to bottom, black 60%, transparent)"`):
   * the box and its content keep the gradient's alpha and nothing outside the box. The D3D11
   * renderer applies a linear gradient's first-to-last stop ramp (radial masks: Vello and CPU).
   * The box's own backdrop blur (`glass`, `backdropBlur`) fades with the mask on every renderer.
   */
  maskImage?: string | Gradient;
  /** CSS multiple backgrounds over `background`, the first on top. A comma list of gradients in `background` does the same. */
  backgroundLayers?: (string | Gradient)[];
  /** Colour, gradient object, or CSS `linear-gradient(…)` / `radial-gradient(…)` string. */
  background?: string | Gradient; foreground?: string | Gradient; borderColor?: string | Gradient; borderColors?: { top?: string; right?: string; bottom?: string; left?: string }; borderStyle?: BorderStyle; radius?: CornerRadius;
  opacity?: number;
  /** CSS `visibility`: a hidden box keeps its space but isn't painted, hit, focused or announced; a `visible` descendant still shows. */
  visibility?: "visible" | "hidden";
  outlineWidth?: number; outlineColor?: string; outlineOffset?: number; outlineRadius?: number; outlineStyle?: OutlineStyle;
  placeholderColor?: string; selectionColor?: string; caretColor?: string;
  scrollbarColor?: string; placeholderBackground?: string;
  /**
   * Slider (`<Slider>`, `<input type="range">`) parts, as CSS `::-webkit-slider-runnable-track` and
   * `::-webkit-slider-thumb`. `foreground` is the filled part (`accent-color`); it and `trackBackground` take a
   * colour or a gradient laid over the whole track, so the gradient stays put while the value moves. Every
   * key also works in `hover`, `active`, `focus` and `disabled`. Painted the same by D3D11, Vello and CPU.
   *
   * `trackBackground` is the track's paint: colour, gradient object or CSS gradient string. Default `borderColor`.
   */
  trackBackground?: string | Gradient;
  /** Track thickness across the slider in px (default 4), or `"fill"`: the whole box, an iOS-style brightness capsule. */
  trackThickness?: number | "fill";
  /** Track (and fill) corner radius; default half the thickness, the box's `radius` with `"fill"`. */
  trackRadius?: CornerRadius;
  /** Gap in px between the box's ends and the track's (default 8, 0 with `trackThickness: "fill"`). */
  trackInset?: number;
  /** The thumb's paint: colour, gradient object or CSS gradient string. Default white. */
  thumbColor?: string | Gradient;
  /** Thumb diameter in px (default 14); `0` hides the thumb and the fill reaches both ends. */
  thumbSize?: number;
  /** Thumb width / height in px, over `thumbSize` (a pill thumb). */
  thumbWidth?: number; thumbHeight?: number;
  /** Thumb corner radius in px; default round (half its shorter side). */
  thumbRadius?: number;
  /** Thumb ring width in px (default 1.5, `0` for none), centred on its edge. */
  thumbBorderWidth?: number;
  /** Thumb ring paint, colour or gradient; default the fill's (`foreground`). */
  thumbBorderColor?: string | Gradient;
  /** Thumb shadows, as `boxShadow` (object, list or CSS string; `inset` paints inside the thumb). */
  thumbShadow?: BoxShadow | readonly BoxShadow[] | string;
  textDecoration?: TextDecoration;
  /** CSS `text-decoration-color` of the box's `textDecoration` (and of a text run's); default the text colour. */
  textDecorationColor?: string;
  /** CSS `text-decoration-thickness` in px; `auto` (the default) follows the font size. */
  textDecorationThickness?: number | "auto";
  /** CSS `text-underline-offset`: the underline's top edge this many px below the baseline; `auto` (the default) is Tarve's own place. */
  textUnderlineOffset?: number | "auto";
  /** Text, button, Input and TextArea text. Offset copy, optionally blurred. */
  /** Object form, or CSS text-shadow syntax such as "1px 2px 4px #0006". */
  textShadow?: TextShadow | string;
  /** One shadow or up to 8; the first paints on top. Does not affect layout. */
  boxShadow?: BoxShadow | readonly BoxShadow[] | string;
  /** Object form, or CSS syntax such as "translateY(-2px) scale(1.02)" (translate/scale only). */
  transform?: Transform | string;
}
export interface Style extends StateStyle {
  width?: Length; height?: Length; minWidth?: Length; minHeight?: Length;
  maxWidth?: Length; maxHeight?: Length;
  /**
   * CSS `flex`: a number is the shorthand `N 1 0` (`flex: 1`), a string any CSS value
   * (`"1 1 176px"`, `"auto"`, `"none"`). Like CSS, items don't shrink below their content
   * unless `minWidth`/`minHeight` is 0.
   */
  flex?: number | string; grow?: number; basis?: Length | "auto"; shrink?: number; aspectRatio?: number;
  /** CSS `box-sizing`: `width`/`height` size the border box (Tarve's default) or the content box. */
  boxSizing?: "border-box" | "content-box";
  /**
   * `sticky` keeps the box in flow and, as it scrolls, holds it within its `top`/`right`/`bottom`/`left`
   * of the nearest scroll container while its containing block is in view (CSS `position: sticky`).
   */
  position?: "relative" | "absolute" | "sticky"; top?: Length; right?: Length; bottom?: Length; left?: Length;
  /** CSS `flex-wrap`: `true` is `wrap`, `"reverse"` is `wrap-reverse` (lines stack from the cross end). */
  direction?: "row" | "row-reverse" | "column" | "column-reverse"; wrap?: boolean | "reverse"; gap?: number;
  /** CSS `order` of a flex or grid item: lower first, ties in document order. */
  order?: number;
  /** CSS `row-gap` / `column-gap`; each falls back to `gap`. */
  rowGap?: number; columnGap?: number;
  padding?: Paddings; margin?: Margins; align?: "start" | "center" | "end" | "stretch" | "baseline" | "flex-start" | "flex-end";
  /** CSS `justify-content`: `around` and `evenly` are `space-around` / `space-evenly`. */
  justify?: "start" | "center" | "end" | "between" | "around" | "evenly" | "stretch" | "flex-start" | "flex-end";
  /** CSS `align-self`, `align-content`, `justify-items`, `justify-self`. */
  alignSelf?: "start" | "center" | "end" | "stretch" | "baseline" | "flex-start" | "flex-end";
  alignContent?: "start" | "center" | "end" | "stretch" | "between" | "around" | "evenly" | "flex-start" | "flex-end";
  justifyItems?: "start" | "center" | "end" | "stretch";
  justifySelf?: "start" | "center" | "end" | "stretch" | "flex-start" | "flex-end";
  /** `block` stacks children and collapses adjacent vertical margins, as CSS block flow does. */
  display?: "flex" | "grid" | "block" | "none";
  /**
   * Grid tracks: a count of equal columns, or a CSS track list such as `"repeat(auto-fill, minmax(176px, 1fr))"`.
   * Unset means 2 equal columns; `"none"` is CSS's initial value (one implicit auto column).
   */
  columns?: number | string;
  /** CSS `grid-column` / `grid-row` placement: `"span 2"`, `2`, `"1 / 3"`. */
  gridColumn?: number | string; gridRow?: number | string;
  /** CSS `cursor` keyword; inherited by descendants. `none` hides the pointer over the box. */
  cursor?: "auto" | "none" | "default" | "pointer" | "text" | "vertical-text" | "move" | "grab" | "grabbing" | "not-allowed" | "no-drop" | "wait" | "progress" | "help" | "crosshair" | "copy" | "alias" | "context-menu" | "cell" | "zoom-in" | "zoom-out" | "col-resize" | "row-resize" | "ew-resize" | "ns-resize" | "nesw-resize" | "nwse-resize" | "all-scroll";
  /** Grid row tracks as a CSS track list (`"auto 1fr"`); rows are implicit when omitted. */
  rows?: number | string;
  /** CSS `grid-auto-rows` / `grid-auto-columns`: the size of implicit tracks (`30`, `"30px"`, `"minmax(0, 1fr)"`, `"auto"`). */
  autoRows?: number | string; autoColumns?: number | string;
  /** CSS `grid-auto-flow`: fill rows (default) or columns; `dense` back-fills earlier holes. */
  autoFlow?: "row" | "column" | "dense" | "row dense" | "column dense";
  zIndex?: number;
  /**
   * CSS `position-try-fallbacks` for a `portal` root: `"none"` or a comma-separated list of options,
   * each `flip-block` and/or `flip-inline`. When the box doesn't fit the window, the first option that
   * fits mirrors it across its containing block (above ↔ below, left ↔ right); none fitting keeps it as laid out.
   * On the first child of a portal instead, that child's box is fitted and mirrored and the portal moves with it
   * (a wider positioning lane around a tooltip).
   */
  positionTryFallbacks?: string;
  borderWidth?: Insets;
  radius?: CornerRadius; fontSize?: number; fontWeight?: number; fontFamily?: string;
  /** Native retained transitions. Bun sends the target once; Rust owns interpolation. */
  transition?: MotionTransitions;
  /** Continuous rotation about the centre, one turn per `spin` milliseconds. Rust drives the frames. */
  spin?: number;
  /** CSS `animation` with `@keyframes { from {…} to {…} }`: looped shimmer, pulse, slow zoom. Rust drives the frames. */
  animation?: StyleAnimation;
  /** CSS text: `font-style`, `letter-spacing`, `word-spacing`, `text-transform`, `white-space`, `text-overflow` and `line-clamp`. */
  fontStyle?: "normal" | "italic" | "oblique"; letterSpacing?: number; wordSpacing?: number;
  /** Width of a tab in spaces (CSS `tab-size`); default 8. */
  tabSize?: number;
  /** CSS `font-variant-numeric` (e.g. `"tabular-nums"`, `"slashed-zero"`) and `font-feature-settings` (`'"ss01" 1, "cv11" 1'`). Inherited. */
  fontVariantNumeric?: string; fontFeatureSettings?: string;
  /** CSS `scrollbar-width` on scroll boxes and text areas: `none` hides the bar (still scrollable), `thin` narrows it. */
  scrollbarWidth?: "auto" | "thin" | "none";
  textTransform?: "none" | "uppercase" | "lowercase" | "capitalize";
  /** A `TextArea` with `nowrap` or `pre` keeps its lines whole and scrolls sideways (HTML `wrap="off"`). */
  whiteSpace?: "normal" | "nowrap" | "pre" | "pre-wrap" | "pre-line";
  /** CSS `word-break`: `break-all` breaks inside words anywhere, `keep-all` keeps CJK runs together. */
  wordBreak?: "normal" | "break-all" | "keep-all";
  /**
   * CSS `overflow-wrap`: a word wider than its line breaks inside (`anywhere` also narrows the box's
   * min-content width to one character, `break-word` does not).
   */
  overflowWrap?: "normal" | "anywhere" | "break-word";
  /** CSS `text-indent` in px: the first line starts this far in (negative hangs it out). */
  textIndent?: number;
  /**
   * `ellipsis` cuts the end, `ellipsis-start` the start and `ellipsis-middle` the middle of a line
   * that does not fit (a `nowrap` text with `overflow: hidden`, or an `Input` at rest); clamped
   * lines (`lineClamp`) end in an ellipsis.
   */
  textOverflow?: "clip" | "ellipsis" | "ellipsis-start" | "ellipsis-middle"; lineClamp?: number;
  /** CSS `transform: matrix(a, b, c, d, e, f)` with `transform-origin: 0 0`, inside `transform`. */
  transformMatrix?: [number, number, number, number, number, number];
  /** CSS `clip-path: path([nonzero | evenodd,] "<svg path>")` in the box's coordinates. */
  clipPath?: string;
  /** CSS `text-decoration-style`. */
  textDecorationStyle?: "solid" | "double" | "dotted" | "dashed" | "wavy";
  /** CSS `overflow`: `hidden`/`clip` clip children to the box and let it shrink below its content. */
  overflow?: "visible" | "hidden" | "clip";
  /** CSS `line-height`: a number is a multiple of the font size (unitless), `"20px"` a length. */
  lineHeight?: number | `${number}px`;
  /**
   * CSS `text-align`. `start`/`end` follow the text direction; `left`/`right` are physical and never flip
   * for right-to-left text; `match-parent` takes the parent's value with `start`/`end` resolved against the
   * parent's `textDirection`, so it computes to `left`/`right`.
   * A single-line `Input` aligns its one line (and its placeholder and caret) in its content box, where
   * `justify` is `start` as on any last line; a line wider than the box scrolls sideways to keep the caret in view.
   */
  textAlign?: "start" | "center" | "end" | "justify" | "left" | "right" | "match-parent";
  taskMarkerColor?: string; taskMarkerCheckColor?: string;
  markdownCodeBackground?: string; markdownQuoteBackground?: string; markdownQuoteAccent?: string;
  markdownTableHeaderBackground?: string; markdownTableRule?: string;
  /** Markdown surfaces. Each colour falls back to the active theme when unset. */
  markdownCodeColor?: string; markdownQuoteColor?: string;
  markdownLinkColor?: string; markdownInlineCodeColor?: string; markdownMutedColor?: string;
  /** Muted markdown text (quotes, muted runs) when `markdownQuoteColor` / `markdownMutedColor` are unset. */
  mutedForeground?: string;
  /** Diff row colours. Omit a background key to paint no layer at all. */
  diffHeaderBackground?: string; diffHeaderForeground?: string;
  diffNoticeBackground?: string; diffNoticeForeground?: string;
  diffHunkBackground?: string; diffHunkForeground?: string;
  diffAddedBackground?: string; diffAddedEmphasisBackground?: string; diffAddedForeground?: string; diffAddedAccent?: string;
  diffRemovedBackground?: string; diffRemovedEmphasisBackground?: string; diffRemovedForeground?: string; diffRemovedAccent?: string;
  /** Line-number gutter colour, for `diff` and for `code`. */
  diffGutterColor?: string; gutterColor?: string;
  hover?: StateStyle; focus?: StateStyle; focusVisible?: StateStyle; active?: StateStyle; disabled?: StateStyle;
  /**
   * Marks a `group`: descendants' `groupHover` applies while this box is hovered and their
   * `groupActive` while it or a node inside it shows `active` (Tailwind's `group`).
   */
  group?: boolean;
  /** Applied while an ancestor marked `group` is hovered (`group-hover:`). */
  groupHover?: StateStyle;
  /**
   * Applied while the node showing `active` (pressed, the pointer over it) is an ancestor marked
   * `group` or inside one (`group-active:`); `active` itself stays the pressed node's own. What
   * it shrinks or moves does not move where the pointer lands: hit tests take boxes as they rest.
   */
  groupActive?: StateStyle;
  /** Applied while this box or a descendant has focus (CSS `:focus-within`). */
  focusWithin?: StateStyle;
  /**
   * Applied while the window is not the active one (Tailwind `inactive:`). Native switches it on
   * focus changes without a layout. `inactive.selectionColor` colours selections then. Without
   * it an authored `selectionColor` stays, as in Chrome, and the default selection colour turns
   * to the window's `inactive.selectionColor`, else to the grey of its relative luminance, as
   * the systems draw it.
   */
  inactive?: StateStyle;
  /**
   * Position among the parent's element children: `first`, `last`, `odd`, `even` (1-based, as CSS
   * `:nth-child`). Folded by the reconciler; the native tree never sees these keys.
   */
  first?: Omit<Style, "dark">; last?: Omit<Style, "dark">; odd?: Omit<Style, "dark">; even?: Omit<Style, "dark">;
  /**
   * Window-width breakpoints (Tailwind's: 640, 768, 1024, 1280, 1536 CSS px, min-width), folded by the
   * reconciler against the window's current size; the app re-renders when the width crosses one.
   */
  sm?: Omit<Style, "dark">; md?: Omit<Style, "dark">; lg?: Omit<Style, "dark">; xl?: Omit<Style, "dark">; "2xl"?: Omit<Style, "dark">;
  /** The window's shape (height above width is `portrait`), as CSS `orientation`; folded by the reconciler. */
  portrait?: Omit<Style, "dark">; landscape?: Omit<Style, "dark">;
  /** A finger (`coarse`, Android) or a mouse (`fine`), as CSS `pointer`: `pointerCoarse: { minHeight: 48 }` grows touch targets. */
  pointerCoarse?: Omit<Style, "dark">; pointerFine?: Omit<Style, "dark">;
  /** The system asks for no animation (`motionReduce`) or allows it (`motionSafe`), as CSS `prefers-reduced-motion`. */
  motionReduce?: Omit<Style, "dark">; motionSafe?: Omit<Style, "dark">;
  /**
   * Overrides applied when the window theme is dark (its background luminance below 0.5),
   * like Tailwind's `dark:`. The reconciler folds them in; the native tree never sees the key.
   */
  dark?: Omit<Style, "dark">;
  /** The system asks for more contrast (CSS `prefers-contrast: more`, Tailwind `contrast-more:`); folded by the reconciler. */
  contrastMore?: Omit<Style, "dark">;
  /** The system forces its own palette (Windows high contrast themes: CSS `forced-colors: active`, Tailwind `forced-colors:`); folded by the reconciler. */
  forcedColors?: Omit<Style, "dark">;
  /** No palette is forced (CSS `not (forced-colors: active)`, Tailwind `not-forced-colors:`); folded by the reconciler. */
  notForcedColors?: Omit<Style, "dark">;
  /**
   * `none` lets the pointer fall through this box, as CSS `pointer-events: none`. It inherits:
   * children without their own value fall through too, a child with `auto` takes the pointer again.
   */
  strokeWidth?: number; pointerEvents?: "auto" | "block" | "delegate" | "none"; userSelect?: UserSelect;
  /**
   * `blur`: the windows behind this window, blurred by the system compositor (Windows 11, the
   * host backdrop of WinUI's Acrylic), under the box only, clipped to its corners (the largest
   * `radius`) with antialiased edges, also while the window is inactive. Its `background` tints it.
   * While Windows "Transparency effects" is off the box shows its background alone (the system
   * would draw the blur solid black). Needs a see-through window (`Window backdrop` other than `none`) drawn by D3D11; elsewhere the
   * box shows only its background.
   */
  windowBackdrop?: "none" | "blur";
  /**
   * CSS `direction` (HTML `dir`): `rtl` mirrors the box as a browser does: a row runs from the right,
   * `start`/`end` alignment, grid columns, `textAlign` `start`/`end`, logical properties, a scroll
   * area's vertical bar (on the left) and where it starts sideways (at the right), and the built-in
   * controls. Inherited: descendants without their own value take it. (`direction` is the flex direction.)
   */
  textDirection?: "ltr" | "rtl";
  /** Applied while the box's `textDirection` is right-to-left / left-to-right (Tailwind's `rtl:` / `ltr:`); folded by the reconciler. */
  rtl?: Omit<Style, "dark">; ltr?: Omit<Style, "dark">;
  /**
   * CSS logical properties, folded by the reconciler into the physical side `textDirection` maps them
   * to (inline start is the left, or the right under `rtl`; block start is the top). Each wins over the
   * physical side it lands on.
   */
  marginInlineStart?: Length; marginInlineEnd?: Length; marginBlockStart?: Length; marginBlockEnd?: Length;
  paddingInlineStart?: Length; paddingInlineEnd?: Length; paddingBlockStart?: Length; paddingBlockEnd?: Length;
  insetInlineStart?: Length; insetInlineEnd?: Length; insetBlockStart?: Length; insetBlockEnd?: Length;
  borderInlineStartWidth?: number; borderInlineEndWidth?: number; borderBlockStartWidth?: number; borderBlockEndWidth?: number;
  borderInlineStartColor?: string; borderInlineEndColor?: string; borderBlockStartColor?: string; borderBlockEndColor?: string;
  /** CSS logical corner radii: `borderStartStartRadius` is the top-left corner, or the top-right under `rtl`. */
  borderStartStartRadius?: number; borderStartEndRadius?: number; borderEndStartRadius?: number; borderEndEndRadius?: number;
}
type Same<A, B> = (<T>() => T extends A ? 1 : 2) extends (<T>() => T extends B ? 1 : 2) ? true : false;
type Holds<T extends true> = T;
type EnumKey = keyof typeof STYLE_ENUMS;
/**
 * Drift guard against native/src/protocol/schema.rs (through generated/style-keys.ts): this fails to
 * compile when `Style`, `StateStyle`, a text run's style, an enum key's values or the motion unions
 * differ from the Rust schema. Add a key to the schema, run `bun scripts/generate-protocol.ts`, then here.
 */
export type ProtocolSchemaInSync = [
  Holds<Same<keyof Style, (typeof STYLE_KEYS)[number]>>,
  Holds<Same<keyof StateStyle, (typeof STATE_STYLE_KEYS)[number]>>,
  Holds<Same<Exclude<keyof TextRun["style"], keyof Style>, (typeof RUN_STYLE_KEYS)[number]>>,
  Holds<{ [K in EnumKey]: Same<NonNullable<Style[K]>, (typeof STYLE_ENUMS)[K][number]> }[EnumKey]>,
  Holds<Same<NumericMotionProperty, (typeof NUMERIC_MOTION_PROPERTIES)[number]>>,
  Holds<Same<MotionProperty, (typeof MOTION_PROPERTIES)[number]>>,
  Holds<Same<NamedMotionEasing, (typeof MOTION_EASINGS)[number]>>,
];
export interface Control {
  role: "button" | "link" | "checkbox" | "switch" | "radio" | "radiogroup" | "tab" | "tablist" | "navigation" | "menuitem" | "tree" | "treeitem" | "grid" | "row" | "gridcell" | "columnheader" | "toggle" | "togglegroup" | "slider" | "progress" | "virtualList" | "select" | "group" | "field" | "alert" | "status" | "label" | "option" | "otpSlot";
  label?: string; checked?: boolean; selected?: boolean; expanded?: boolean; group?: string;
  orientation?: "horizontal" | "vertical";
  value?: number; min?: number; max?: number; step?: number;
  required?: boolean;
  description?: string;
  sortDirection?: "ascending" | "descending" | "other";
  /**
   * A tree, grid or list whose items can be selected together (`aria-multiselectable`): Shift
   * with an arrow, Home, End or a page key moves focus and sends the item it lands on that key;
   * Ctrl/Cmd+Space (`ModSpace`) and Select All go to the focused item.
   */
  multiselectable?: boolean;
}
export interface VirtualListLayout {
  estimatedItemHeight: number;
  itemCount: number;
  windowStart: number;
  windowEnd: number;
  renderedKeys: string[];
  retainedKey?: string;
  alignment: "top" | "bottom";
  followTail: boolean;
  scrollRequest?: { generation: number; offset: number; smooth?: boolean };
}
export interface VirtualListMeasurement { key: string; height: number }
export interface VirtualListAnchor { index: number; key: string; offset: number }
/**
 * Bytes a command or document carries: base64 text, or a payload object (`NativeBytes` in
 * packages/core/src/bridge/bytes.ts) that JSON writes as base64 and a frame as the byte handle
 * native holds a copy under (`tarve_bytes_put`).
 */
export type NativeByteData = string | { readonly bytes: Uint8Array; toJSON(): unknown };
/** Bytes an event carries: base64 for a host that takes no byte handles, else the bytes themselves. */
export type NativeEventBytes = string | Uint8Array;
export type NativeImageSource =
  | { kind: "encoded"; key: string; data: NativeByteData; mediaType?: string }
  | { kind: "rgba"; key: string; data: NativeByteData; width: number; height: number; premultiplied?: boolean };
/** A styled range of a text node, in UTF-8 byte offsets; `id` makes it a click target. */
export interface TextRun {
  start: number; end: number; id?: string;
  /**
   * Run overrides; `textDecoration` may combine lines ("underline line-through") as in CSS. A run's
   * `background` with `padding` or `radius` is a box of its own on each line it spans (CSS
   * `box-decoration-break: clone`): the glyphs' height grown by the padding, its left and right
   * padding kept clear at the run's two ends, in 1/16px steps up to 4095.9375px (a wider side
   * clamps there). Adjacent runs with the same three values are one box.
   */
  style: Partial<Omit<Style, "textDecoration">> & {
    textDecoration?: string;
    /** CSS `vertical-align: super | sub`: baseline shift in px, up. */
    baselineShift?: number;
  };
}
/**
 * What a canvas draws on its bitmap: `list`, the binary list of 2D calls, and the image sources
 * its image ops name by index (`{ path }` or `{ image }` as an image node carries them,
 * `{ canvas }`, a `<canvas>` id drawn from its bitmap, or `NativeCanvasBitmap`).
 */
export interface NativeCanvasList {
  list: NativeByteData;
  images?: ({ path: string } | { image: NativeImageSource } | { canvas: string } | NativeCanvasBitmap)[];
}
/**
 * Pixels native holds by handle: an `OffscreenCanvas` as it was when drawn, or an `ImageBitmap`
 * (native/src/tree/offscreen.rs). A JS object writes `{ bitmap }` for a tree that reads the store
 * holding them, else the pixels as an RGBA `{ image }` (packages/core/src/canvas-engine.ts).
 */
export type NativeCanvasBitmap = { bitmap: number } | { readonly handle: number; toJSON(): unknown };
export interface NativeNode {
  id: string; kind: NodeKind; style: Style; children: NativeNode[];
  text?: string; runs?: TextRun[]; source?: string; language?: string; path?: string; oldText?: string; newText?: string;
  showLineNumbers?: boolean; syntaxTheme?: Partial<SyntaxTheme>;
  wordDiff?: boolean; collapsedPaths?: string[]; maxLines?: number;
  highlight?: TextHighlight;
  src?: string; image?: NativeImageSource; fit?: "cover" | "contain"; disabled?: boolean;
  /** An animated `image` (GIF, APNG, WebP) holds the frame it shows instead of playing. */
  paused?: boolean;
  /** `<surface>`: a native view the producer draws into (an X11 child window) instead of frames the UI composes. */
  native?: boolean;
  /** `<surface>`: pictures the UI composes (`TarveFrames`) whatever the renderer, instead of a swap chain under the UI or GL images. */
  frames?: boolean;
  /** `scene` and its entities (`SceneNodeKind`): the scene's settings or the entity's transform and content. */
  scene3d?: NativeScene3d;
  /** `<canvas>`: what it draws on its bitmap (packages/core/src/canvas.ts writes it, native/src/canvas.rs draws it). */
  canvas?: NativeCanvasList;
  svg?: string;
  value?: string; placeholder?: string;
  /**
   * With `value`: the count of the user's edits of the field from the last `change` the app saw
   * (its `edits`). Native keeps what the user typed after that edit instead of `value`, and the
   * change of the latest edit takes it to the app. Left out, `value` shows as it comes (a value of
   * the app's own). Sent by name, so that a library older than it skips it.
   */
  seenEdits?: number;
  inputType?: "text" | "password" | "email" | "number" | "search" | "tel" | "url";
  submitOnEnter?: boolean;
  /** An `input`/`textarea` the user can focus, select and copy but not edit. */
  readOnly?: boolean;
  /** The most characters the user can bring an `input`/`textarea` to; a paste is cut to fit. */
  maxLength?: number;
  /** An `input`/`textarea`'s soft keyboard (HTML `inputmode`); `none` keeps it closed. */
  inputMode?: InputMode;
  /** What the soft keyboard's Enter key shows (HTML `enterkeyhint`). */
  enterKeyHint?: EnterKeyHint;
  /** HTML `autocapitalize` for the soft keyboard. */
  autoCapitalize?: AutoCapitalize;
  /** The soft keyboard corrects words as they are typed (HTML `autocorrect`). */
  autoCorrect?: boolean;
  /** The soft keyboard suggests spellings (HTML `spellcheck`). */
  spellCheck?: boolean;
  /** Emit `selectionChange` when the selection or caret of this focused `input`/`textarea` moves. */
  reportSelection?: boolean;
  /**
   * An `input`/`textarea` takes nothing from a paste of text (its shortcut, the edit menu, the
   * touch toolbar, a Linux middle press's PRIMARY selection): native sends `paste` with the
   * clipboard's `text` as it is, line breaks and
   * tabs kept, and the app puts in what it wants.
   */
  reportPaste?: boolean;
  scrollSpeed?: number;
  scrollOrientation?: ScrollOrientation;
  /** A scroll area (or a `textarea`) keeps its end in view while content grows, while it is at the end. */
  followTail?: boolean;
  virtualList?: VirtualListLayout;
  control?: Control | null;
  modal?: boolean; focusable?: boolean;
  rovingGroup?: string;
  portal?: boolean;
  dismissOnOutside?: boolean;
  labelledBy?: string[];
  closeIntercept?: boolean;
  dragRegion?: boolean;
  /** Interactive nodes only: a press past 4px becomes a pointer drag. */
  draggable?: boolean;
  dropTarget?: boolean;
  /** Takes files dragged in from the system (`onFileDrop`). */
  fileDropTarget?: boolean;
  /** Takes text, URLs, files and images dragged in from other apps (`dataDrag*` events). */
  dataDropTarget?: boolean;
  /** What a drop on this data drop target does (`copy` by default); `none` refuses it. */
  dropEffect?: DropEffect;
  /** Native sends a `size` event with the content-box size on first layout and on every change. */
  reportSize?: boolean;
  /** Emit `longPress` when a press is held still for 500 ms; that press's release does not click. */
  longPress?: boolean;
  /** Emit `pinch` events for two-finger pinches over this node. */
  pinch?: boolean;
  /** Native sends `pointerMove` events with the pointer's position inside the node while it is over it. */
  reportPointer?: boolean;
  /** An `image` node: native sends `imageLoad` the first time it draws the pixels of each source it shows. */
  reportLoad?: boolean;
  /**
   * The element pointer events native sends for this node, while the pointer is over it or
   * anything in it, as bits (`POINTER_HANDLERS`): `pointerDown`/`pointerUp`/`pointerCancel`,
   * `doubleClick`, and `wheel`, whose scroll waits for the app's `wheelResult`; and `context`
   * (`contextMenu`), whose built-in edit menu waits for the app's `contextResult`.
   */
  pointerHandlers?: number;
  /** A press on it (or inside it, on what cannot take focus) leaves keyboard focus where it is. */
  keepFocus?: boolean;
  /** A non-control node (surface, view) that takes keyboard focus without click activation. */
  focusTarget?: boolean;
  /** Emit `key` events for every key handled while it has focus. */
  reportKeys?: boolean;
  /** It and its subtree take no pointer, focus or activation and are hidden from assistive technology, search and copy, looking the same (HTML `inert`). */
  inert?: boolean;
  /** On a disabled node: what it holds keeps its own look instead of taking its `disabled` style. */
  disableAutoDimming?: boolean;
  /** Emit `focusEnter`/`focusLeave` when keyboard focus comes into or leaves its subtree. */
  reportFocusWithin?: boolean;
  /** Emit `typeAhead` with the text typed while it or a control in its subtree (no text field) has focus. */
  reportTypeAhead?: boolean;
  windowAction?: "minimize" | "toggleMaximize" | "toggleFullscreen" | "close";
  /** Optional initial numeric values used only when the native node is first mounted. */
  motionFrom?: MotionValues;
  /** Asks for one `motionSettled` with this `key` once none of `properties` runs a transition, at once when none does (reduced motion). */
  motionWait?: { key: number; properties: string[] };
  /**
   * Animate moves between layouts (FLIP, natively): when a layout puts the node in another box
   * (siblings inserted or removed, a keyed reorder, a size change) it is laid out there at once
   * and painted and hit-tested from where it was, moving with `transition.layout`. Its box
   * paints at the animated size; what it holds keeps its new layout and is not scaled.
   */
  layout?: boolean;
  /** WAI-ARIA role, states, relations and live region, and the virtual accessible nodes of a custom-drawn node. */
  aria?: NativeAria;
  /** An editor the app draws: typing, the IME, editing keys and the clipboard reach it as `textInput`, `composition` and `textCommand` events. */
  textClient?: NativeTextClient;
}
/**
 * A text client's state (`NativeNode.textClient`): an editor the app draws (a code or rich text
 * editor), which Tarve types into with events instead of editing a value itself.
 */
export interface NativeTextClient {
  /** The caret's box in the node's border box: where the IME puts its candidate window. */
  caret?: { x: number; y: number; width: number; height: number };
  /** Tab and Shift+Tab are commands (`insertTab`, `insertBacktab`) instead of moving focus. */
  tab?: boolean;
  /** It holds lines: assistive technology reads it as a multi-line text box. */
  multiline?: boolean;
  /** It takes no typing, composition, paste, cut or deletion: moves, selection and copy only. */
  readOnly?: boolean;
  /** The text assistive technology reads (for a large document, the lines around the caret). */
  value?: string;
  /** Where `value` starts in the document, UTF-16 (default 0). */
  valueOffset?: number;
  /** How long the document is, UTF-16 (default: `value`'s length). */
  documentLength?: number;
  /** The selection, in the document's UTF-16 offsets: where it started and where its caret is. */
  selection?: { anchor: number; focus: number };
  /**
   * `value`'s lines (split at `\n`) as they show, in order: the text layout each is drawn from
   * (its handle) placed at `x`, `y` in the node, `null` for one that does not show. Assistive
   * technology finds each character there (a magnifier follows the caret).
   */
  lines?: ({ layout: number; x: number; y: number } | null)[];
  /**
   * `raw`: while it has focus, its keys reach it as they come (`textKey`, presses and releases) instead of
   * commands. Tarve keeps the IME, open menus, Ctrl+Tab and Ctrl+Shift+Tab (focus moves on), the Menu key,
   * the app's hotkeys and menu accelerators, and the system's keys.
   */
  keys?: "raw";
}
/**
 * What a key, the edit menu or assistive technology asks of a text client. `extend` (Shift) moves
 * the selection's end instead of the caret. Platform keys map to them (Ctrl+Left on Windows and
 * Linux and Option+Left on macOS are `moveWordLeft`).
 */
export type TextCommand =
  | "moveLeft" | "moveRight" | "moveUp" | "moveDown" | "moveWordLeft" | "moveWordRight"
  | "moveLineStart" | "moveLineEnd" | "moveDocumentStart" | "moveDocumentEnd" | "movePageUp" | "movePageDown"
  | "deleteBackward" | "deleteForward" | "deleteWordBackward" | "deleteWordForward" | "deleteToLineStart" | "deleteToLineEnd"
  | "insertParagraph" | "insertLineBreak" | "insertTab" | "insertBacktab" | "submit"
  | "selectAll" | "undo" | "redo" | "copy" | "cut" | "paste" | "setSelection";
/** WAI-ARIA roles a node may take (`NativeAria.role`). */
export type AriaRole =
  | "alert" | "alertdialog" | "application" | "article" | "banner" | "blockquote" | "button" | "caption" | "cell" | "checkbox"
  | "code" | "columnheader" | "combobox" | "comment" | "complementary" | "contentinfo" | "definition" | "deletion" | "dialog"
  | "document" | "emphasis" | "feed" | "figure" | "form" | "generic" | "grid" | "gridcell" | "group" | "heading" | "img" | "image"
  | "insertion" | "link" | "list" | "listbox" | "listitem" | "log" | "main" | "mark" | "marquee" | "math" | "menu" | "menubar"
  | "menuitem" | "menuitemcheckbox" | "menuitemradio" | "meter" | "navigation" | "none" | "note" | "option" | "paragraph"
  | "presentation" | "progressbar" | "radio" | "radiogroup" | "region" | "row" | "rowgroup" | "rowheader" | "scrollbar"
  | "search" | "searchbox" | "separator" | "slider" | "spinbutton" | "status" | "strong" | "switch" | "tab" | "table"
  | "tablist" | "tabpanel" | "term" | "textbox" | "time" | "timer" | "toolbar" | "tooltip" | "tree" | "treegrid" | "treeitem";
/**
 * `up`, `down`, `left`, `right`: an open menu or Select takes it as its arrow key; a focused
 * control moves with it only along its own axis and up to its end (a slider a step, a text caret
 * a character); in a group (radio buttons, tabs, a toggle group, a date grid, a tree, a
 * navigation menu's triggers and open links) focus goes to the nearest member that way on screen,
 * without wrapping; a tree item opens on right and closes on left; `onKeyDown` never gets it.
 * Otherwise focus moves to the nearest node that takes focus that way on screen, from the focused
 * one (from the window's top left or bottom right when none has focus), leaving out what the
 * window or a scroll area or clipping box it is not in hides; a scroll area around it showing
 * none that way yet scrolls that way as the arrow key scrolls it, and focus rests on a scroll
 * area showing no control (the theme's focus ring inside it, focusable to assistive technology)
 * and on the area that scrolled the focused node out of view. `next`,
 * `previous`: along the Tab order, as Tab and Shift+Tab. `activate`: as Enter (it opens a Select
 * or a menu button); `cancel`: as Escape (an open modal, menu or popup closes). The focus ring
 * shows, as for keyboard moves.
 */
export type FocusNavigation = "up" | "down" | "left" | "right" | "next" | "previous" | "activate" | "cancel";
/** What assistive technology may ask of a virtual accessible node, or of a node by its `aria.actions`; each reaches the app as an `accessibleAction` event. */
export type AccessibleAction = "focus" | "click" | "increment" | "decrement" | "setValue" | "scrollIntoView";
/**
 * WAI-ARIA semantics of a node, as the `role` and `aria-*` attributes give them. They change only
 * what assistive technology reads: a built-in control keeps its behaviour. Relations name node ids.
 */
export interface NativeAria {
  role?: AriaRole;
  /** `aria-label`: the accessible name, before a control's label or the node's text. */
  label?: string;
  description?: string;
  roleDescription?: string;
  keyShortcuts?: string;
  placeholder?: string;
  checked?: boolean | "mixed";
  pressed?: boolean | "mixed";
  selected?: boolean;
  expanded?: boolean;
  current?: boolean | "page" | "step" | "location" | "date" | "time";
  busy?: boolean;
  invalid?: boolean | "grammar" | "spelling";
  required?: boolean;
  readOnly?: boolean;
  /** Read as disabled, it and what it holds: assistive technology may focus them, not operate them (pointer and keyboard still do: set `disabled` for that). */
  disabled?: boolean;
  /** `aria-hidden`: it and what it holds are left out of the accessibility tree. */
  hidden?: boolean;
  modal?: boolean;
  multiselectable?: boolean;
  multiline?: boolean;
  orientation?: "horizontal" | "vertical";
  hasPopup?: boolean | "menu" | "listbox" | "tree" | "grid" | "dialog";
  sort?: "ascending" | "descending" | "other" | "none";
  /** One-based, as in ARIA. */
  level?: number;
  posInSet?: number;
  setSize?: number;
  rowIndex?: number;
  colIndex?: number;
  rowCount?: number;
  colCount?: number;
  rowSpan?: number;
  colSpan?: number;
  valueNow?: number;
  valueMin?: number;
  valueMax?: number;
  valueText?: string;
  /** `aria-labelledby`: names it before `label` or a `<label>`. */
  labelledBy?: string[];
  describedBy?: string[];
  controls?: string[];
  owns?: string[];
  flowTo?: string[];
  details?: string[];
  errorMessage?: string;
  activeDescendant?: string;
  live?: "off" | "polite" | "assertive";
  atomic?: boolean;
  relevant?: string;
  /**
   * What assistive technology may ask of the node that the app carries out instead of native:
   * each reaches the node's `accessibleAction` event with `node` its own id (a hand-drawn
   * slider's `increment`, `decrement` and `setValue`). A disabled node takes none; an
   * `aria-disabled` one only `focus` and `scrollIntoView`.
   */
  actions?: AccessibleAction[];
  /** Accessible children of a custom-drawn node (a canvas, a surface), in its box. */
  nodes?: NativeAccessibleNode[];
}
/** A virtual accessible node: what a custom-drawn widget shows assistive technology of one part of it. */
export interface NativeAccessibleNode extends Omit<NativeAria, "nodes" | "role"> {
  /** Unique among the node's virtual nodes; actions on it name it. */
  id: string;
  role: AriaRole;
  /** Its text value (a text field's text); `valueNow` for a range. */
  value?: string;
  /** Its box in the node's border box, logical px. */
  x: number; y: number; width: number; height: number;
  actions?: AccessibleAction[];
  children?: NativeAccessibleNode[];
}
export type ScrollOrientation = "vertical" | "horizontal" | "both";
/** HTML `inputmode`: the soft keyboard a text field asks for. */
export type InputMode = "none" | "text" | "decimal" | "numeric" | "tel" | "search" | "email" | "url";
/** HTML `enterkeyhint`: the label of the soft keyboard's Enter key. */
export type EnterKeyHint = "enter" | "done" | "go" | "next" | "previous" | "search" | "send";
/** HTML `autocapitalize` (`off` is `none`, `on` is `sentences`). */
export type AutoCapitalize = "off" | "none" | "on" | "sentences" | "words" | "characters";
/** DOM `selectionDirection`. */
export type SelectionDirection = "forward" | "backward" | "none";
/** DOM `setRangeText`'s `selectMode`. */
export type SelectMode = "select" | "start" | "end" | "preserve";
/** What a drop does, as the system's drag and drop names it. */
export type DropEffect = "copy" | "move" | "link" | "none";
/** What a drag between apps carries before it is dropped. */
export type DragDataType = "text" | "urls" | "files" | "image";
/** A kind of content the `clipboard` command reads or writes. */
export type ClipboardFormat = "text" | "html" | "image" | "files";
/** What a drag between apps carries: text, URLs, file paths and an image. */
export interface NativeDragData {
  text?: string;
  urls?: string[];
  paths?: string[];
  image?: NativeImageSource;
}
/**
 * What moved a scroll container: input (wheel, scrollbar, keyboard, assistive
 * technology), the app (scrollToItem, including each step of a smooth one), or
 * layout (rows above the anchor changed height).
 */
export type ScrollSource = "user" | "program" | "layout";
export interface ScrollInfo { source: ScrollSource }
/** `x` is CSS `scrollLeft`: from the start edge, so `0` to `-maxX` in a right-to-left area. */
export interface ScrollPosition { x: number; y: number; maxX: number; maxY: number; source: ScrollSource }
export type WindowPositionPreset =
  | "top-left" | "top" | "top-right"
  | "left" | "center" | "right"
  | "bottom-left" | "bottom" | "bottom-right";
/** Logical px, or physical screen px with `physical` (a remembered position). */
export type WindowPosition = WindowPositionPreset | { x: number; y: number; physical?: boolean };
export interface WindowOptions {
  title: string; width: number; height: number; minWidth: number; minHeight: number;
  background: string; decorations: boolean; resizable: boolean; position?: WindowPosition; debug?: boolean;
  /** `false` creates the window hidden; `app.show()` shows it later. */
  visible?: boolean;
  level?: WindowLevel;
  /** Frameless windows: keep the system corners and border (`system`, default) or drop them (`none`). */
  chrome?: WindowChrome;
  /** Whole-window opacity, 0–1 (default 1). */
  opacity?: number;
  /** The theme's scheme, which `prefers-color-scheme` in SVGs reads; omitted for `light`. */
  colorScheme?: "light" | "dark";
  /** No taskbar button or task switcher entry (Windows; Linux on X11). */
  skipTaskbar?: boolean;
  /** Whether showing or clicking the window activates it; omitted for `normal`. */
  activation?: WindowActivation;
  /** A desktop widget `columns` × `rows` cells (the icon grid on Windows; 80 × 100 cells on Linux). */
  desktopWidget?: DesktopWidget;
  /** What shows through where the window is translucent; omitted for an opaque window. */
  backdrop?: WindowBackdrop;
  /** Windows: `#rrggbbaa` tint of `acrylic` with `backdropKeepInactive`. */
  backdropTint?: string;
  /** Windows: `acrylic` stays translucent while the window is inactive. */
  backdropKeepInactive?: boolean;
  /** Opens maximized; `width`/`height`/`position` are then the bounds it restores to. */
  maximized?: boolean;
  /** Report the restored bounds and maximized state as `windowState` events. */
  reportWindowState?: boolean;
  /** The largest client size the user can resize the window to (logical px); absent: none. */
  maxWidth?: number;
  maxHeight?: number;
  /** Client width over height, kept while the user resizes the window (Windows, X11). */
  aspectRatio?: number;
  /** Pointer input goes through the window to whatever is below it. */
  clickThrough?: boolean;
  /** Screen capture and recording leave the window out (Windows). */
  contentProtection?: boolean;
  /** Shown on every workspace (X11) or virtual desktop (Windows, as a tool window). */
  allWorkspaces?: boolean;
  /** Content zoom: layout and text are scaled by it on top of the display scale (0.25–5). */
  zoom?: number;
  /** Ctrl+= / Ctrl++, Ctrl+- and Ctrl+0 zoom in, out and back to 1. */
  zoomShortcuts?: boolean;
  /** `openWindow`: the window that owns this one (`"main"` or an `openWindow` id). */
  owner?: string;
  /** With `owner`: no input reaches the owner until this window closes. */
  modal?: boolean;
  /** `openWindow`: an OS popup, placed next to `anchor` and closed when it loses the focus. */
  popup?: WindowPopup;
}
/**
 * Where a popup window opens: next to the app's tray icon (`"tray"`: where the system shows it,
 * else the pointer that clicked it), or a screen point or rectangle (logical px of the primary
 * monitor, physical screen px with `physical`). Below the anchor, or above it where there is no
 * room below, inside the work area of the anchor's monitor.
 */
export interface WindowPopup {
  anchor: "tray" | { x: number; y: number; width?: number; height?: number; physical?: boolean };
}
/**
 * What a window shows behind its translucent pixels (its background and anything drawn with alpha):
 * `transparent` the desktop and windows behind as they are; `blur` them blurred by the system
 * (the Windows accent blur, macOS, KDE on Linux); `mica` (the wallpaper, tinted) and `acrylic` the
 * Windows 11 materials, solid while the window is inactive (blur on other systems and Windows 10).
 * Opaque where the compositor or renderer has no alpha; on Windows mica, acrylic and blur are solid
 * while "Transparency effects" is off.
 */
export type WindowBackdrop = "none" | "transparent" | "blur" | "mica" | "acrylic";
/**
 * A backdrop with its Windows settings. `keepWhenInactive` keeps `acrylic` translucent while the
 * window is inactive (the accent acrylic the taskbar uses), as a bar, dock or overlay that never
 * activates needs: the system material would stay solid there. `tint` (any colour, alpha
 * included) tints that acrylic under the window's own pixels; `blur` is tinted by an alpha window
 * background, and the system Mica and Acrylic choose their own tint. The radius of the blur is
 * the system's.
 */
export interface WindowBackdropOptions {
  material: WindowBackdrop;
  tint?: string;
  keepWhenInactive?: boolean;
}
export interface DesktopWidget { columns: number; rows: number }
/** Stacking: `alwaysOnBottom` keeps the window under every other one, like a desktop widget. */
export type WindowLevel = "normal" | "alwaysOnTop" | "alwaysOnBottom";
/**
 * The frame a frameless window keeps from the system: `system` (default) the Windows 11 rounded
 * corners and 1 px border (in the root's `borderColor`), `roundSmall` the same border with the
 * small (4 px) corners of menus and flyouts, `none` square corners and no border. A fully clear
 * `borderColor` keeps the corners without the border.
 */
export type WindowChrome = "system" | "roundSmall" | "none";
/**
 * How a window takes the foreground: `normal` on show and click; `never` never (a dock, a menu,
 * an overlay: the app the user works in keeps the keyboard); `whileEditing` like `never`, but a
 * click that focuses an editable Input or TextArea activates the window so it receives typing,
 * and blurring it hands the foreground back. Windows; elsewhere only showing skips activation.
 */
export type WindowActivation = "normal" | "never" | "whileEditing";
export type AppBarEdge = "top" | "bottom" | "left" | "right";
/**
 * What the shell tells an AppBar (`appBarChange`): a full-screen app opened or closed
 * (`ABN_FULLSCREENAPP`); the taskbar's auto-hide or always-on-top state changed (`ABN_STATECHANGE`);
 * the taskbar or another AppBar moved, which may move this one (`ABN_POSCHANGED`); the user is
 * about to cascade, tile or minimize every window, or did (`ABN_WINDOWARRANGE`).
 */
export type AppBarChangeKind = "fullscreenOpen" | "fullscreenClose" | "taskbarState" | "position" | "arrangeStart" | "arrangeEnd";
export type TaskbarProgressState = "normal" | "indeterminate" | "error" | "paused";
export type AttentionKind = "informational" | "critical";
export type MessageBoxKind = "none" | "info" | "warning" | "error" | "question";
/** A jump list link (the app's command line plus `args`), or a separator between tasks. */
export interface NativeJumpListItem { separator?: boolean; title?: string; args?: string[]; description?: string; /** `.ico`, `.exe` or `.dll` path. */ icon?: string; iconIndex?: number }
export interface NativeThumbnailButton { id: string; tooltip?: string; /** PNG/JPEG/WebP/ICO bytes. */ iconData?: NativeByteData; disabled?: boolean; hidden?: boolean; dismissOnClick?: boolean; noBackground?: boolean }
/** A monitor, in physical screen px; `workArea` leaves out the taskbar and docked AppBars. */
export interface ScreenInfo {
  name?: string; x: number; y: number; width: number; height: number;
  workArea: { x: number; y: number; width: number; height: number };
  /** Device pixels per logical px (DPI / 96 on Windows). */
  scale: number; primary: boolean;
}
export type TextRendering = "grayscale" | "cleartype";
export interface SceneDocument {
  version: number; renderer: Renderer; window: WindowOptions; root: NativeNode;
  /** D3D11 MSAA samples: 0 (default) uses a coverage fringe instead; 2, 4 or 8. */
  msaa?: number;
  /** D3D11 text: "grayscale" (default) or "cleartype" (DirectWrite subpixel glyphs on opaque windows). */
  textRendering?: TextRendering;
  /** Idle ms after the last frame before the working set is trimmed (Windows); unset or negative: never. */
  memoryTrimDelay?: number;
  /** `AppOptions.lowPower`: a minimized window gives its renderer back. */
  lowPower?: boolean;
  /**
   * `AppOptions.keepRunning` (Windows, Linux): closing the main window does not end the app, which
   * runs until `quit`; `lastWindowClosed` tells when no window is left open.
   */
  keepRunning?: boolean;
  /** App font files (CSS `@font-face`), usable by their family name. */
  fonts?: NativeByteData[];
  /** Windows app identity (AppUserModelID): names the app in media controls and notifications. */
  appIdentity?: { id: string; name: string; icon?: string };
  /** The app's command (`launchCommand()`, Windows): an app without `appIdentity` takes its AppUserModelID from it. */
  launch?: string[];
  /** How the app names itself in the User-Agent of the runtime's remote image and media requests, which adds `(tarve/<version>)` after it. */
  userAgent?: string;
  /** Window and taskbar icon: PNG, ICO, JPEG or WebP bytes. */
  windowIcon?: NativeByteData;
  /** The host takes the bytes of events (a pasted image, secureStore data) by handle (`tarve_bytes_take`), not as base64. */
  byteHandles?: boolean;
  /** Report every key press and release as a `keyboard` event (DOM `key`/`code` names), before Tarve's own key handling. */
  keyboardEvents?: boolean;
  /** Report every mouse button press/release and wheel turn as a `pointer` event on the deepest node under the pointer. */
  pointerEvents?: boolean;
  /** The host reads the frequent events as binary records (bridge/events.ts), not JSON. */
  binaryEvents?: boolean;
}
export type TreeMutation =
  | { type: "create"; node: NativeNode }
  | { type: "patch"; node: NativeNode }
  | { type: "children"; id: string; children: string[] }
  | { type: "remove"; id: string };
export interface FileDialogFilter { name: string; extensions: string[] }
export interface FileDialogOptions {
  title?: string;
  directory?: string;
  fileName?: string;
  filters?: FileDialogFilter[];
}
export type FileDialogMode = "openFile" | "openFiles" | "openFolder" | "saveFile";
/**
 * Why media failed, as HTMLMediaElement `MediaError.code`: `network` (the download: an HTTP
 * status, host, timeout), `format` (a format or codec the system does not play), `decode`
 * (anything else), `aborted`.
 */
export type MediaErrorCode = "aborted" | "network" | "decode" | "format";
/** Why the OS ends the session (`sessionEnd`). */
export type SessionEndReason = "logoff" | "shutdown" | "close";
export type WindowAction = "show" | "hide" | "minimize" | "focus" | "activate" | "maximize" | "unmaximize" | "fullscreen" | "exitFullscreen" | "toggleFullscreen";
/** What a `windowChange` event reports: `restore` is from minimized, `unmaximize` from maximized. */
export type WindowChangeKind = "minimize" | "restore" | "maximize" | "unmaximize" | "show" | "hide" | "move";
export interface NativeTrayMenuItem {
  id?: string; label?: string; /** Shown next to the label (`Ctrl+S`). */ accelerator?: string; separator?: boolean; checked?: boolean; disabled?: boolean; items?: NativeTrayMenuItem[];
  /** A radio item of this group: consecutive items of one group, `checked` the chosen one. */
  radio?: string;
  /** An edit action on the focused text field (system label and shortcut unless given), or `edit`: an Edit submenu of them all. */
  role?: EditMenuAction | "edit";
}
export interface NativeTrayOptions { /** PNG/JPEG/WebP bytes. */ iconData?: NativeByteData; tooltip?: string; menu: NativeTrayMenuItem[] }
/** New values for an existing node: style keys merged into its style, and its text. */
export interface NativeNodeSet { id: string; style?: Record<string, unknown>; text?: string }
export type NativeCommand =
  /** A command for another window of the app (`app.openWindow`). */
  | { type: "toWindow"; window: string; command: NativeCommand; requestId?: string }
  /** Opens another window of the app from its own document. */
  | { type: "openWindow"; window: string; document: SceneDocument }
  | { type: "patch"; nodes: NativeNode[] }
  /** Signal updates: new values of a few fields of existing nodes (their other fields stay). */
  | { type: "setNodes"; nodes: NativeNodeSet[] }
  | { type: "mutate"; mutations: TreeMutation[] }
  /**
   * The whole tree. `seenEditsById`: the `NativeNode.seenEdits` of fields in it, by id, beside the
   * tree instead of in copies of their paths; only a library that counts edits gets it.
   */
  | { type: "update"; root: NativeNode; seenEditsById?: Record<string, number> }
  | { type: "close" }
  /** Ends the app and closes every window, also under `keepRunning`. */
  | { type: "quit" }
  /** Follows the OS session's end (`watch`), or stops: `sessionEnd` events, held until `sessionEndReady` (Windows, Linux). */
  | { type: "sessionEnd"; watch: boolean }
  /** The app saved after `sessionEnd`: the session may end, and the app quits. */
  | { type: "sessionEndReady" }
  /** Starts this program again with the arguments it was started with, from `cwd`, on its own (Windows, Linux); sent once the app finished. */
  | { type: "relaunch"; cwd: string }
  /** Answers `background` once the JS heap is collected: native gives the freed pages back. */
  | { type: "releaseMemory" }
  | { type: "cancelCloseRequest" }
  /** `activate: false` (`show` only) shows the window without taking the foreground. */
  | { type: "window"; action: WindowAction; activate?: boolean }
  | { type: "windowLevel"; level: WindowLevel }
  | { type: "windowTitle"; title: string }
  /**
   * Moves and/or resizes the window: `x`/`y` its outer top-left, `width`/`height` its client size,
   * in logical px (physical screen px with `physical`). A missing field keeps its value.
   */
  | { type: "windowBounds"; x?: number; y?: number; width?: number; height?: number; physical?: boolean }
  /** The whole window's opacity, 0–1 (Windows: a layered window; Linux X11: _NET_WM_WINDOW_OPACITY). */
  | { type: "windowOpacity"; opacity: number }
  /** The client area's largest size and kept aspect ratio from now on; each absent: none. */
  | { type: "windowLimits"; maxWidth?: number; maxHeight?: number; aspectRatio?: number }
  /** Pointer pass-through, capture protection, every workspace and the zoom keys, all of them at once. */
  | { type: "windowFeatures"; clickThrough: boolean; contentProtection: boolean; allWorkspaces: boolean; zoomShortcuts: boolean }
  /** The content zoom (0.25–5); answered by a `zoom` event when it changes. */
  | { type: "windowZoom"; zoom: number }
  /** The window's own icon (PNG, ICO, JPEG or WebP bytes); `null` takes it off. */
  | { type: "windowIcon"; icon: NativeByteData | null }
  /** `windowChange` events while `enabled`. */
  | { type: "windowEvents"; enabled: boolean }
  /** The theme turned light or dark: SVGs using `prefers-color-scheme` follow. */
  | { type: "windowColorScheme"; colorScheme: "light" | "dark" }
  /** Another see-through backdrop for the open window; an opaque window cannot become see-through, nor the reverse. */
  | { type: "windowBackdrop"; backdrop: WindowBackdrop; tint?: string; keepInactive?: boolean }
  /**
   * Windows: makes the window an application desktop toolbar (AppBar) docked to `edge`, `size` logical px
   * thick, with the screen space reserved so maximized windows stop at it; `edge: null` gives the space back and
   * releases it, unless `appBarEvents` is enabled: then it stays registered with the shell, reserving nothing.
   */
  | { type: "appBar"; edge: AppBarEdge | null; size?: number; overlap?: number }
  /**
   * Windows: `appBarChange` events (the shell's AppBar notifications) while `enabled`; a window that is no docked
   * AppBar registers with the shell as one that reserves no space meanwhile.
   */
  | { type: "appBarEvents"; enabled: boolean }
  /** Windows: the taskbar's auto-hide and always-on-top state, set first where given; answered by `taskbarState`. */
  | { type: "taskbarState"; requestId: string; autoHide?: boolean; alwaysOnTop?: boolean }
  /** The monitors and the pointer's screen position; answered by `screens`. */
  | { type: "screens"; requestId: string }
  /** Shows, updates or (null) removes tray icon `id` (default `tray`); icons of other ids stay. */
  | { type: "tray"; id?: string; tray: NativeTrayOptions | null }
  /** Where tray icon `id` is on the screen; answered by `trayRect`. */
  | { type: "trayRect"; requestId: string; id?: string }
  /** The window's native menu bar (Windows); null removes it. */
  | { type: "menuBar"; menu: NativeTrayMenuItem[] | null }
  /**
   * A context menu at `x`, `y` (logical window px; absent: at the pointer): Windows' own popup menu, drawn by the
   * window on Linux. Answered by `popupMenu` once it closes.
   */
  | { type: "popupMenu"; requestId: string; menu: NativeTrayMenuItem[]; x?: number; y?: number }
  /**
   * Runs `action` on the focused text field as its shortcut does; while no field has focus, on the field focus last
   * left (for another node or window), with the selection it had: the menu or button that ran it took the focus.
   */
  | { type: "editAction"; action: EditMenuAction }
  /**
   * The app's first hotkey for `shortcut` (`registered`), or its last one gone, and again as `whileModal`
   * or `menuKey` changes: a key press that runs one does nothing else (no scroll, no click). `whileModal`:
   * one also runs while a modal is open (then Escape no longer closes it). `menuKey`: they all open the
   * menu bar (F10, the drawn bar's Alt access keys), so a text client taking raw keys gets the key instead.
   */
  | { type: "hotkey"; shortcut: string; registered: boolean; whileModal?: boolean; menuKey?: boolean }
  | { type: "systemMedia"; session: NativeSystemMediaSession | null }
  /**
   * A system notification; its `notificationClick` carries the same `id` and `args`. `image` is an absolute path,
   * `tag` (and `group`, Windows) replaces a notification still shown, `launch` (Windows) is the app's command line,
   * which starts it for a click after it exited.
   */
  | { type: "notify"; title: string; body: string; id?: string; image?: string; silent?: boolean; tag?: string; group?: string; args?: string; launch?: string[] }
  /** The taskbar button's progress: `value` 0–1 (`normal`, `error`, `paused`); `none` removes it. */
  | { type: "taskbarProgress"; state: "none" | TaskbarProgressState; value?: number }
  /** A count on the taskbar button (Windows overlay icon, Linux LauncherEntry); null or 0 removes it. */
  | { type: "taskbarBadge"; count: number | null; description?: string }
  /** Flashes the taskbar button (Windows) or sets the urgency hint (X11, Wayland activation) until the window is focused; null stops. */
  | { type: "requestAttention"; kind: AttentionKind | null }
  /** A native message box modal to the window; answered by `messageBox`. */
  | { type: "messageBox"; requestId: string; title?: string; message: string; detail?: string; buttons: string[]; defaultId?: number; cancelId?: number; kind?: MessageBoxKind; checkbox?: { label: string; checked?: boolean } }
  /**
   * The app's jump list (Windows), replacing the last one; nothing in it removes it. Each item starts `launch` (the
   * app's command line) with its `args`. Answered by `jumpList`.
   */
  | { type: "jumpList"; requestId: string; launch: string[]; tasks?: NativeJumpListItem[]; categories?: { title: string; items: NativeJumpListItem[] }[]; known?: ("recent" | "frequent")[] }
  /** The window's thumbnail toolbar (Windows, at most 7 buttons); a click raises `thumbnailButton`. */
  | { type: "thumbnailButtons"; buttons: NativeThumbnailButton[] }
  | { type: "media"; id: string; action: "load" | "unload" | "play" | "pause" | "seek" | "set" | "rate" | "audioTrack" | "textTrack"; /** The `audioTracks` id with the `audioTrack` action. */ track?: number; src?: string; time?: number; volume?: number; muted?: boolean; loop?: boolean; /** `playbackRate` with the `rate` action: the sound keeps its pitch. */ rate?: number; /** `"video"` on a load: the platform video decoder plays it. */ kind?: "video" }
  /** `<surface>`: show (`attach`) a composition `IDXGISwapChain*` of this process (decimal or 0x hex) in it, or stop (`detach`). */
  | { type: "surface"; id: string; action: "attach"; swapChain: string }
  | { type: "surface"; id: string; action: "detach" }
  /** `app.canvas(id)`: calls the `<canvas>` `id` draws on its bitmap, without a render. */
  | { type: "canvas"; id: string; canvas: NativeCanvasList }
  /** `getImageData`: the `<canvas>` `id`'s pixels in a rect (answered synchronously, `canvasPixels`). */
  | { type: "canvasRead"; requestId: string; id: string; x: number; y: number; width: number; height: number }
  | { type: "frameOverlay"; enabled: boolean }
  | { type: "frameRate"; maxFps: number | null }
  /** `requestAnimationFrame` callbacks wait (`enabled`): every frame emits `frame`, and frames keep coming at the display's rate. */
  | { type: "frameCallbacks"; enabled: boolean }
  /** `preventScroll`: no scroll area moves to show it (DOM `focus({ preventScroll })`). */
  | { type: "focus"; id: string; preventScroll?: boolean }
  /** Clears keyboard focus; with `id`, only when that node has it. */
  | { type: "blur"; id?: string }
  /** Ends the IME's composition: `commit` types what it shows where it shows, else it is dropped. */
  | { type: "endComposition"; commit: boolean }
  /** Keyboard focus driven without a keyboard (a gamepad, a remote): see `FocusNavigation`. */
  | { type: "navigateFocus"; action: FocusNavigation }
  /** Screen readers speak `text` (a live region of the window), after what they are saying (`polite`, default) or at once (`assertive`). */
  | { type: "announce"; text: string; politeness?: "polite" | "assertive" }
  | { type: "capturePointer"; id: string | null }
  | { type: "scrollToItem"; id: string; index: number; offset?: number; smooth?: boolean }
  /** A scroll area's offsets, applied after the next layout; a missing axis stays, offsets clamp to the end. */
  /** `x` is CSS `scrollLeft` (negative leftwards in a right-to-left area); `"end"` its far end in the area's direction. */
  | { type: "scrollTo"; id: string; x?: number | "end"; y?: number; smooth?: boolean }
  | { type: "inspect"; requestId: string }
  /**
   * The focused text field and its selection, as UTF-8 offsets and as UTF-16 `start`/`end`
   * (answered synchronously). With `id`, only while that field has focus.
   */
  | { type: "selection"; requestId: string; id?: string }
  /** DOM `setSelectionRange` (UTF-16 offsets into the value, clamped): the field takes focus first. */
  | { type: "setSelection"; id: string; start: number; end: number; direction?: SelectionDirection }
  /**
   * DOM `setRangeText`: `text` replaces `start..end` (UTF-16 offsets) or, without them, the
   * selection; one undoable edit that sends `change` as typing does.
   */
  | { type: "replaceText"; id: string; text: string; start?: number; end?: number; selectMode?: SelectMode }
  /** Lay the window out now and answer with these nodes' boxes (a synchronous layout read); `detail` adds `LayoutBox.detail`. */
  | { type: "layout"; requestId: string; ids: string[]; detail?: boolean }
  | { type: "stats"; requestId: string; reset?: boolean }
  | { type: "resize"; width: number; height: number }
  | { type: "capture"; path: string; requestId: string }
  | { type: "motionAdvance"; milliseconds: number; requestId: string }
  | { type: "fileDialog"; mode: FileDialogMode; options: FileDialogOptions; requestId: string }
  | { type: "webSignIn"; url: string; cookieUrl: string; cookies: string[]; requestId: string }
  /** Runtime permissions: Android asks the user; desktops grant every name. */
  | { type: "permissions"; action: "check" | "request"; permissions: string[]; requestId: string }
  /** The system share sheet (Android chooser, Windows share UI); answered by a `share` event once it is shown. */
  | { type: "share"; requestId: string; title?: string; text?: string; url?: string; files?: string[] }
  /**
   * Device location. "get" answers one `location` event; "watch" starts `position` events whose
   * `watchId` is this `requestId`; "clear" stops the watch with that `requestId` (no answer).
   */
  | { type: "location"; action: "get" | "watch" | "clear"; requestId: string; highAccuracy?: boolean; timeoutMs?: number; maximumAgeMs?: number }
  | { type: "speech"; action: "start" | "stop" | "cancel"; sessionId: string; language?: string; partialResults?: boolean }
  /** Android: arm (`set`) or drop (`cancel`) a notification that fires at `at` (epoch ms) or on entering/leaving `place`, with the app closed too. */
  | { type: "scheduleNotification"; action: "set" | "cancel"; id: string; title?: string; body?: string; at?: number; place?: { latitude: number; longitude: number; radius: number; leave?: boolean } }
  /** Biometric or device-credential check (Android BiometricPrompt, Windows Hello); answered by `authenticate`. */
  | { type: "authenticate"; requestId: string; reason: string }
  /** Android: keep the process running in the background (a foreground service and its notification) while `active`; answered by `keepAlive`. */
  | { type: "keepAlive"; requestId: string; active: boolean; title?: string; text?: string }
  /**
   * Seal `data` with a key only this app and device can use, open what was sealed, or delete the key; answered by `secureStore`.
   * `file` (Linux only): where the app keeps the sealed bytes (absolute), which the keyring files its item under. `keep`
   * (Linux, once a seal's bytes are written or failed to be): the keyring keeps only the item `data` (the bytes the file
   * holds now; none: no file) names; `delete` takes those bytes too, for the item they name.
   */
  | { type: "secureStore"; requestId: string; action: "seal" | "open" | "keep" | "delete"; alias: string; data?: NativeByteData; file?: string }
  /**
   * The system clipboard: `read` one `format` (`text` when absent), or `write` it in place of what
   * the clipboard held: `text`; `html` with `text` as its plain-text alternative; `image`; `files`
   * (paths of existing files and folders). `sensitive` keeps the write out of clipboard history,
   * cloud sync and clipboard managers. Answered by `clipboard`.
   */
  | { type: "clipboard"; requestId: string; action: "read"; format?: ClipboardFormat }
  | { type: "clipboard"; requestId: string; action: "write"; format?: ClipboardFormat; text?: string; html?: string; image?: NativeImageSource; files?: string[]; sensitive?: boolean }
  /** Starts (`watching`) or stops this window's `clipboardChange` events. */
  | { type: "clipboardWatch"; watching: boolean }
  /**
   * System-wide hotkeys: `register` `accelerator` (`normalizeHotkey`'s canonical form), `unregister` it, or
   * `unregisterAll`; answered by `globalHotkey`. `description` says what it does, in the Wayland portal's dialog.
   */
  | { type: "globalHotkey"; requestId: string; action: "register" | "unregister" | "unregisterAll"; accelerator?: string; description?: string }
  /**
   * Whether the system starts the app at sign-in (no `enabled`), or turn it on or off: the Run value `id` under HKCU (the
   * Windows setup's), a packaged app's StartupTask, a Linux XDG autostart entry `<id>.desktop` running `command`. Answered by `startAtLogin`.
   */
  | { type: "startAtLogin"; requestId: string; id: string; name?: string; command?: string[]; enabled?: boolean }
  /** Keep the system (`system`) and the screen (`display`, which keeps the system too) awake while set; both false releases it. Answered by `keepAwake`. */
  | { type: "keepAwake"; requestId: string; system?: boolean; display?: boolean; name?: string; reason?: string }
  /** The system topics this window's app follows now: a newly listed one reports its state at once and on every change; one left out stops (no watch runs for it). */
  | { type: "systemWatch"; topics: SystemTopic[] }
  /** One topic's state now, answered by that topic's event with the same `requestId`. */
  | { type: "systemState"; requestId: string; topic: Exclude<SystemTopic, "memory" | "screens"> }
  /** Opens the file manager on the folder holding `path` (absolute), `path` selected; answered by `showInFolder`. */
  | { type: "showInFolder"; requestId: string; path: string }
  /** Moves `path` (absolute) to the trash (the Recycle Bin, undoable from Explorer; never deleted for good: a drive without a bin is an `error`); answered by `moveToTrash`. */
  | { type: "moveToTrash"; requestId: string; path: string }
  /** The icon of the file at `path` (absolute) or of files of type `extension`, `size` px square (1-256, default 32); answered by `fileIcon`. */
  | { type: "fileIcon"; requestId: string; path?: string; extension?: string; size?: number }
  /** The user's standard directories; answered by `standardDirectories`. */
  | { type: "standardDirectories"; requestId: string }
  /** Android: the vibrator plays `pattern` (ms, vibrating and pausing in turn; empty stops it); answered by `vibrate`. */
  | { type: "vibrate"; requestId: string; pattern: number[] }
  /** Android: a system haptic (`HapticFeedbackConstants`) as the user's settings allow; answered by `hapticFeedback`. */
  | { type: "hapticFeedback"; requestId: string; feedback: HapticFeedbackKind }
  /** Android: lock the screen to `lock`, or (no `lock`) let it rotate again; answered by `orientation`. */
  | { type: "orientation"; requestId: string; lock?: OrientationLock }
  /** Android: show or hide the status and navigation bars, their behavior and icons, and lay the UI out under them (`edgeToEdge`); absent fields stay. Answered by `systemBars`. */
  | { type: "systemBars"; requestId: string; statusBar?: boolean; navigationBar?: boolean; behavior?: "default" | "immersiveSticky"; icons?: "auto" | "light" | "dark"; edgeToEdge?: boolean }
  /** Android: the system photo picker; answered by `pickMedia` with the `content://` URIs picked. */
  | { type: "pickMedia"; requestId: string; media: "image" | "video" | "imageAndVideo"; mimeType?: string; multiple: boolean; max?: number }
  /** Android: a `content://` URI's bytes; answered by `readContent`. */
  | { type: "readContent"; requestId: string; uri: string }
  /** The app's answer to each `wheel` event: `consumed` when its handler called `preventDefault()`. The turn scrolls once all its events are answered and none consumed it. */
  | { type: "wheelResult"; seq: number; consumed: boolean }
  /** The app's answer to a `context` event with a `seq`: `prevented` when its handler called `preventDefault()`, which keeps the built-in edit menu shut. */
  | { type: "contextResult"; seq: number; prevented: boolean }
  /**
   * `button`: the button `down`/`up` press (DOM `button`, 0 by default); a secondary `down` asks for a context menu, as a real one does. `clickCount`: a `down`'s place in its run of clicks as the script means it (1 starts a run); without it the press counts by time and place like a real one.
   * `key` `ContextMenu` is the Menu key (Shift+F10). `menu` chooses the item `text` (an `EditMenuAction`) of the open edit menu, as a click on it would.
   * `dragOver`/`drop`/`dragLeave`: a drag from another app carrying `data` at `x`, `y`, whose source allows `effects` (all when absent).
   * `pointerType` (`mouse` by default, `touch`, `pen`): what moves and presses, as a finger's or a pen's input reaches the tree after the touch gestures (a tap is a move, a `down` and an `up`); `longPress` on a touch `down`: the finger was held still first (on text it selects the word).
   * `windowFocus`/`windowBlur`: the window becomes or stops being the active one, as when the system activates another (`windowFocus` events, `inactive` styles).
   * `wheel` is a plain delta; `scroll` a touchpad's pixels at the pointer, `phase` `start` beginning the gesture and `end` lifting it (overscroll springs back). `pinch`: a two-finger pinch step at the pointer, `delta` the scale change since the last one, `phase` `start`, `move` (by default), `end` or `cancel`.
   * `key` `Copy`, `Cut` or `Paste` runs the clipboard as Ctrl+C, Ctrl+X or Ctrl+V does.
   * `imeEnable`, `imePreedit`, `imeCommit`, `imeCancel`, `imeDisable`: the IME's steps, as they reach the focused field or text client: `imePreedit` shows `text` composing (an empty one ends the composition) with the IME's caret or selection at `cursor` (UTF-8 bytes of `text`; at its end without one), `imeCommit` enters `text`, `imeCancel` drops the composition; `imeEnable` and `imeDisable` are the platform IME turning on and off for it.
   */
  | { type: "input"; action: "move" | "down" | "up" | "wheel" | "scroll" | "pinch" | "text" | "key" | "imeEnable" | "imePreedit" | "imeCommit" | "imeCancel" | "imeDisable" | "menu" | "dragOver" | "drop" | "dragLeave" | "windowFocus" | "windowBlur"; x?: number; y?: number; delta?: number; deltaX?: number; deltaY?: number; text?: string; button?: number; clickCount?: number; data?: NativeDragData; effects?: Exclude<DropEffect, "none">[]; pointerType?: "mouse" | "touch" | "pen"; longPress?: boolean; phase?: "start" | "move" | "end" | "cancel"; cursor?: [number, number] }
  /** Drags `id`'s data out to other apps while the press that started it is held; the picture under the pointer is `dragImage`, else `id` as it shows. Answered by `dragOut`. */
  | { type: "startDrag"; requestId: string; id: string; data: NativeDragData; dragImage?: NativeImageSource; effects?: Exclude<DropEffect, "none">[] };
/**
 * The colours a system forcing its palette asks for (Windows high contrast themes), by their CSS
 * system colour names: `canvas` (Window), `canvasText` (WindowText), `highlight`/`highlightText`
 * (selected items), `buttonFace`/`buttonText`, `grayText` (disabled) and `linkText` (HotTrack).
 */
export interface SystemColors {
  canvas: string; canvasText: string; highlight: string; highlightText: string;
  buttonFace: string; buttonText: string; grayText: string; linkText: string;
}
/** What `systemWatch` follows: power, battery, network, memory pressure, the locale and the monitors (`screensChange`). */
export type SystemTopic = "power" | "battery" | "network" | "memory" | "locale" | "screens";
/** `supported: false` (with `error`) where the platform, or this system, has no such source. */
export interface NativeSystemSupport { supported: boolean; error?: string }
/** On battery (DC power) or on AC; null where the system does not tell. */
export interface NativePowerState extends NativeSystemSupport { onBattery?: boolean | null }
/**
 * The battery as the DOM Battery Status API has it: `level` 0–1, `charging` (on external power), `chargingTime`
 * (seconds to full, 0 when full) and `dischargingTime` (seconds to empty), null where unknown; `present: false` without one.
 */
export interface NativeBatteryStatus extends NativeSystemSupport {
  present?: boolean; level?: number | null; charging?: boolean; chargingTime?: number | null; dischargingTime?: number | null;
}
/** `online`: the system reports internet access; `metered`: the connection costs by use (null where the system does not tell). */
export interface NativeNetworkStatus extends NativeSystemSupport { online?: boolean; metered?: boolean | null }
/**
 * The user's languages (preferred first) and regional formats, BCP 47 tags: `formatLocale` is the locale the formats
 * follow, `region` the user's country. Patterns in Unicode (CLDR) date pattern syntax, with the user's own changes to
 * them; `longDate` null where the system has none (Linux). `firstDayOfWeek` 1 Monday … 7 Sunday; `currency` ISO 4217.
 */
export interface NativeSystemLocale extends NativeSystemSupport {
  languages?: string[]; formatLocale?: string; region?: string | null;
  shortDate?: string; longDate?: string | null; shortTime?: string; longTime?: string; hour12?: boolean; firstDayOfWeek?: number;
  decimalSeparator?: string; groupSeparator?: string; currency?: string | null; currencySymbol?: string;
}
/** The OS colour scheme and accent colour (`systemAppearance` event, `tarve_system_appearance`). */
export interface NativeSystemAppearance {
  colorScheme: "light" | "dark";
  /** `#rrggbb`; absent where the system has none. */
  accentColor?: string;
}
/** An item of the built-in edit menu of text fields and selectable text. */
export type EditMenuAction = "undo" | "redo" | "cut" | "copy" | "paste" | "delete" | "selectAll";
/** The open built-in edit menu (drawn by the tree; Windows shows its own popup menu for real input instead): its box and items in window coordinates. */
export interface EditMenuSnapshot {
  /** The text field or selectable text it edits. */
  target: string;
  x: number; y: number; width: number; height: number;
  items: { action: EditMenuAction; label: string; enabled: boolean; highlighted: boolean; x: number; y: number; width: number; height: number }[];
}
/** The app's popup menu as the window draws it (`popupMenu` on Linux): each open level (the menu, then each submenu open from it), in window coordinates. */
export interface PopupMenuSnapshot {
  levels: {
    x: number; y: number; width: number; height: number;
    items: { id: string | null; label: string | null; separator: boolean; enabled: boolean; checked: boolean; radio: string | null; submenu: boolean; highlighted: boolean; x: number; y: number; width: number; height: number }[];
  }[];
}
/**
 * The handles and floating toolbar of text a finger pressed (a field or selectable text), in window coordinates: a handle
 * at each end of a selection (`start`, `end`) or one under a lone caret (`caret`), as far as they show, and the toolbar
 * with the edit menu's items that can run (null while hidden: a finger drags or scrolls, or it was not asked for).
 */
export interface TouchSelectionSnapshot {
  /** The text field, or the selectable text the selection ends in. */
  target: string;
  handles: { handle: "start" | "end" | "caret"; x: number; y: number; width: number; height: number }[];
  toolbar: { x: number; y: number; width: number; height: number; items: { action: EditMenuAction; label: string; x: number; y: number; width: number; height: number }[] } | null;
}
/** A node's laid-out box, like its `size` event: the content size, and the border box in the window. */
export interface LayoutBox {
  width: number; height: number; x: number; y: number; borderWidth: number; borderHeight: number;
  /** A scroll area's offsets and how far each axis scrolls (DOM scrollTop, scrollHeight − clientHeight). */
  scrollX?: number; scrollY?: number; scrollMaxX?: number; scrollMaxY?: number;
  /** With a `detail` layout request: what the devtools overlays draw. */
  detail?: LayoutDetail;
}
export interface LayoutSides { top: number; right: number; bottom: number; left: number }
/** A node's margin, border and padding as laid out, in px; a grid container's tracks and items' areas from the top-left corner of its border box. */
export interface LayoutDetail {
  margin: LayoutSides; border: LayoutSides; padding: LayoutSides;
  grid?: {
    /** Each column's left and right edge, in logical order. */
    columns: [number, number][];
    /** Each row's top and bottom edge. */
    rows: [number, number][];
    /** Each in-flow item's grid area: the tracks it spans, without the gaps around them. */
    items: { id: string; x: number; y: number; width: number; height: number }[];
  };
}
export interface NodeSnapshot {
  id: string; kind: NodeKind; x: number; y: number; width: number; height: number;
  scroll: number; scrollMax: number; text: string;
  scrollX?: number; scrollY?: number; scrollMaxX?: number; scrollMaxY?: number;
  control?: Control | null;
  virtualListAnchor?: VirtualListAnchor | null;
  /** While a `layout` move runs (its own or an ancestor's): the box as painted and hit-tested, in the coordinates of `x`/`y`. */
  animatedBox?: { x: number; y: number; width: number; height: number };
}
export interface Snapshot {
  layoutNodes: number; layoutNodesCreated: number; measureCalls: number; paintedNodes: number;
  frames: number; layouts: number; shapes: number; paints: number;
  /** Frames presented in the last second. */
  fps: number;
  activeMotions: number;
  /** Glyphs rasterized so far on renderers with their own glyph atlas (D3D11); null elsewhere. */
  glyphRasterizations?: number | null;
  /** The window composes alpha: its translucent pixels show what is behind it (`backdrop`). */
  windowAlpha?: boolean;
  /** Windows "Transparency effects" (Settings > Personalization > Colors); while off, mica, acrylic and blur are solid. Always true elsewhere. */
  transparencyEffects?: boolean;
  hovered: string | null; focused: string | null; nodes: NodeSnapshot[];
  /** The content's size in layout px, and device px per layout px: the display scale times `zoom`. */
  width: number; height: number; scale: number;
  /** The content zoom (`setZoom`, the zoom keys); 1 for none. */
  zoom?: number;
  /** The open built-in edit menu, or null. */
  editMenu?: EditMenuSnapshot | null;
  /** The app's popup menu while the window draws it (Linux), or null. */
  popupMenu?: PopupMenuSnapshot | null;
  /** The selection handles and toolbar of text a finger pressed, or null. */
  touchSelection?: TouchSelectionSnapshot | null;
  /** The field or text client the IME composes in, whether the platform turned it on, and where its candidate window goes (window px); null with none. */
  ime?: { target: string; enabled: boolean; cursorArea: { x: number; y: number; width: number; height: number } | null } | null;
}
/** Milliseconds of one phase over its recent samples (the last 600 frames or updates). */
export interface PhaseSummary { count: number; p50: number; p95: number; p99: number; max: number }
/** Process memory: resident (Task Manager "Memory", Linux VmRSS) and private (Windows commit, Linux anonymous RSS). */
export interface MemoryReading { workingSetMb: number; privateMb: number }
export interface NativeStats {
  /**
   * apply: a JS update applied to the retained tree; layout: layout and text measurement;
   * scene: bringing `<scene>`s up to date and rendering them (count 0 without one);
   * paint: recording the frame; present: rasterize and present (includes vsync waits);
   * frame: motion, layout, scenes and paint together; gpu: GPU execution of a frame (D3D11 only,
   * count 0 elsewhere); eventWait: how long native events (input, IME text) waited in the
   * queue before JS took them, which grows while the JS thread is busy. Null in the browser build.
   */
  phases: Record<"apply" | "layout" | "scene" | "paint" | "present" | "frame" | "gpu" | "eventWait", PhaseSummary> | null;
  /** Memory after each startup stage (start, tree, window, graphics, firstFrame) and now. */
  memory: { stages: (MemoryReading & { label: string })[]; current: MemoryReading | null } | null;
  /** Image pixels held decoded (not those only a GPU texture holds) and encoded image bytes kept for a sharper decode; absent in the browser build. */
  images?: { decodedMb: number; encodedMb: number };
  /** The clicks and keys the app answered (`held` events); absent in the browser build. */
  input?: NativeInputStats;
}
/**
 * Phases of a held input's answer, from when native took the input: wake (JS takes its first
 * event), js (handlers, render and send, until the answer reaches the window's thread), apply,
 * toFrame (the frame starts), frame (until present returns), toVblank (the next vblank as the
 * Windows compositor reports it; 0 elsewhere) and total. updates: app updates applied before
 * the answering frame. earlyFrames: frames presented between an input and its answer;
 * unframed: answers that left nothing to draw.
 */
export interface NativeInputStats {
  wake: PhaseSummary; js: PhaseSummary; apply: PhaseSummary; toFrame: PhaseSummary; frame: PhaseSummary;
  toVblank: PhaseSummary; total: PhaseSummary; updates: PhaseSummary;
  earlyFrames: number; unframed: number;
}
/** A `model` node's glTF loaded (`clips`: its animation names, `vertices`: its meshes' vertex count, `triangles`: the triangles `indices` writes) or failed (`message`), a `mesh`'s or `instances`' material (texture, shader) failed, a `buffer`, `texture` or `compute` failed, or the `scene` cannot render. */
export interface NativeSceneEvent { type: "scene"; id: string; event: "loaded" | "error"; clips?: string[]; vertices?: number; triangles?: number; message?: string }
export interface NativeSurfaceEvent { type: "surface"; id: string; event: "ready" | "resize" | "destroyed" | "unsupported" | "frame"; width: number; height: number; scale: number; handle?: string; handleType?: "ISwapChainPanelNative" | "TarveGL" | "TarveFrames" | "X11Window"; /** Why an `unsupported` surface could not be made. */ message?: string }
/**
 * The pointer's details on an element event: `x`/`y` in the node (as `pointerMove`'s),
 * `windowX`/`windowY` in the window; `button` as DOM (0 primary, 1 middle, 2 secondary, 3 back,
 * 4 forward); `clickCount` the presses in a row within the system's double-click time and
 * distance; `pressure` 0–1 on a press (0.5 for a mouse button), 0 otherwise; a pen's tilt and
 * twist in degrees where the platform reports them, else 0.
 */
export interface NativePointerDetail {
  x: number; y: number; windowX: number; windowY: number;
  button: number; clickCount: number;
  pointerType: "mouse" | "touch" | "pen";
  pressure: number; tiltX: number; tiltY: number; twist: number;
  ctrlKey: boolean; altKey: boolean; shiftKey: boolean; metaKey: boolean;
}
/**
 * `held`: on the last event of a click's release or a key: native holds its next frame until the
 * app answers with an update, or an empty patch when nothing changed. `heldAt`: when native took
 * that input, in milliseconds since the Unix epoch (`Date.now()`'s clock).
 */
export type NativeEvent = NativeEventBody & { held?: true; heldAt?: number };
type NativeEventBody =
  /** The first frame is on screen; `handle` is the native window (HWND on Windows, XID on X11) as a decimal string. */
  | { type: "ready"; handle?: string }
  | { type: "closed" }
  /** The window gained or lost the keyboard focus (became or stopped being the active window). */
  | {
    type: "windowFocus"; focused: boolean;
    /**
     * On blur (Windows): the app's window that took the focus, `"main"` for the first window or
     * its `openWindow` id; absent when another app took it.
     */
    to?: string;
    /** On blur, with `to`: the node of that window a press under the pointer reaches (the click that took the focus). */
    pointerTarget?: string;
  }
  /** `windowScreen`: index in `screens` of the monitor the window is on (`null` where unknown). */
  | { type: "screens"; requestId: string; screens: ScreenInfo[]; cursor: { x: number; y: number } | null; windowScreen?: number | null }
  /**
   * The monitors changed: one added or removed, resolution, scale, work area (Windows, always); Linux while the app
   * follows `screens` (RandR on X11, the compositor's outputs on Wayland).
   */
  | { type: "screensChange"; screens: ScreenInfo[] }
  | { type: "closeRequest" }
  /** Under `keepRunning`: the app's last open window closed; the app keeps running. */
  | { type: "lastWindowClosed" }
  /**
   * The OS ends the session (`sessionEnd` watched): `logoff`, `shutdown` (also a reboot) or `close` (Windows' Restart Manager, an
   * installer, closes the app). The session waits for `sessionEndReady`, up to the OS's own deadline; then the app quits.
   */
  | { type: "sessionEnd"; reason: SessionEndReason }
  /** The session stopped waiting for `sessionEndReady` (its hold ran out): the app quits now. */
  | { type: "sessionEndExpired" }
  /**
   * No window of the app can be seen any more (each hidden, minimized or never shown), and one was hidden or minimized
   * since the last `background` (once per minimize; the renderer is given back only when hidden or under `lowPower`):
   * the app collects its JS garbage, then sends `releaseMemory`. Hiding or minimizing a window while another still
   * shows asks for nothing. Comes from the window that went last (the main one when the last shown window closed).
   */
  | { type: "background" }
  /**
   * A press on tray icon `tray` (absent: `tray`). `x`, `y`: the screen point (physical px) where the system tells it
   * (Windows: every press; Linux: the host's point for `click`). Linux reports `rightClick` when the host opens the menu.
   */
  | { type: "tray"; action: "click" | "doubleClick" | "rightClick"; tray?: string; x?: number; y?: number }
  | { type: "systemMedia"; action: "play" | "pause" | "next" | "previous" | "seek"; time?: number }
  | { type: "trayMenu"; id: string; tray?: string }
  /** Whether tray icon `tray` can be seen: after its first `tray` command and on every change (a tray host starting or stopping). */
  | { type: "trayAvailability"; tray?: string; supported: boolean; available: boolean; reason?: string }
  /** Tray icon `tray`'s screen rectangle in physical px, or `error` (`supported: false` where the system never tells it). */
  | { type: "trayRect"; requestId: string; tray: string; supported: boolean; x?: number; y?: number; width?: number; height?: number; error?: string }
  /** The popup menu closed: `id` of the item chosen, null when dismissed (or an Edit role item, which ran natively). */
  | { type: "popupMenu"; requestId: string; id: string | null; supported: boolean; error?: string }
  | { type: "notificationClick"; id?: string; args?: string }
  /** A click on the thumbnail toolbar button `button` (its id). */
  | { type: "thumbnailButton"; id: string }
  /** Windows "Transparency effects" changed while the window has a `mica`, `acrylic` or `blur` backdrop. */
  | { type: "transparencyEffects"; enabled: boolean }
  | { type: "media"; id: string; event: "loadedmetadata" | "canplay" | "waiting" | "progress" | "audiotracks" | "texttracks" | "cuechange" | "play" | "pause" | "timeupdate" | "seeking" | "seeked" | "ended" | "error"; time?: number; duration?: number | null; paused?: boolean; message?: string; code?: MediaErrorCode; /** End (s) of the buffered range holding the current time. */ buffered?: number; /** `loadedmetadata`: the served file's name (after redirects). */ filename?: string; /** `audiotracks`: the media's audio streams; `playable: false` has no decoder here. */ audioTracks?: { id: number; label: string; language: string; enabled: boolean; codec?: string; playable?: boolean }[]; /** `texttracks`: subtitle streams in the file. */ textTracks?: { id: number; label: string; language: string; enabled: boolean }[]; /** `cuechange`: the subtitle text shown now. */ cueText?: string; videoWidth?: number; videoHeight?: number }
  /** Escape Tarve did not use; `target` is the focused node. */
  | { type: "escape"; target?: string | null }
  /** `index`: the copy of an `instances` node that was hit. A click of the pointer carries the press's details; one from the keyboard or assistive technology does not. */
  | ({ type: "click"; id: string; index?: number } & Partial<NativePointerDetail>)
  /** A press, release or lost press (another window took the pointer) over a node with `pointerHandlers` press bit, or a double click over one with the doubleClick bit. */
  | ({ type: "pointerDown" | "pointerUp" | "pointerCancel" | "doubleClick"; id: string } & NativePointerDetail)
  /** A wheel turn over a node with the wheel bit: answer each with `wheelResult` (`seq`); `deltaX`/`deltaY` in px, positive right and down. */
  | ({ type: "wheel"; id: string; seq: number; deltaX: number; deltaY: number } & NativePointerDetail)
  /**
   * A context menu asked for on a node: the secondary button (`x`, `y` the pointer), or the Menu key or Shift+F10 on the
   * focused node (`x`, `y` under a text field's caret, else the node's centre) or, with nothing focused, on the text the
   * page's selection ends in (`x`, `y` under its end), in window coordinates. Asking for no built-in menu, it goes to the
   * nearest node with the contextMenu bit that takes input, from the deepest node under the pointer (or the focused node,
   * or the one an accessibility action names) out to those holding it in its layer and the active modal; else to the
   * control under the pointer or that node. `seq`: the built-in edit menu of the text field or selectable text waits for
   * the app's `contextResult` (the node has the contextMenu bit).
   */
  | { type: "context"; id: string; x: number; y: number; seq?: number }
  | { type: "longPress"; id: string }
  /** A two-finger pinch: `scale` is cumulative (1 at "start"); `x`, `y` the fingers' midpoint. */
  | { type: "pinch"; id: string; phase: "start" | "move" | "end"; scale: number; x: number; y: number }
  | { type: "outside"; id: string }
  /** `edits`: the user's edits of the field so far, this one counted (`NativeNode.seenEdits`); absent from older libraries. */
  | { type: "change"; id: string; value: string; edits?: number }
  | { type: "submit"; id: string; value: string }
  /** Files or a bitmap pasted into the focused node; or text pasted into a `reportPaste` field, which took none of it. */
  | { type: "paste"; id: string; files?: string[]; image?: { width: number; height: number; rgba: NativeEventBytes }; text?: string }
  | { type: "valueChange"; id: string; value: number }
  /**
   * Assistive technology asked an action of a virtual accessible node (`NativeAria.nodes`) of node
   * `id`, or of `id` itself (`NativeAria.actions`): `node` is the virtual node's id, or `id`;
   * `value` the number or text of `setValue`.
   */
  | { type: "accessibleAction"; id: string; node: string; action: AccessibleAction; value?: number | string }
  | { type: "scroll"; id: string; offset: number; max: number; offsetX?: number; offsetY?: number; maxX?: number; maxY?: number; source?: ScrollSource }
  | { type: "virtualListLayout"; id: string; items: VirtualListMeasurement[] }
  | { type: "size"; id: string; width: number; height: number; x?: number; y?: number; borderWidth?: number; borderHeight?: number }
  /**
   * A `<surface>`: `ready` once laid out and again when its way of presenting changes (`handle`, a decimal string:
   * on Windows with the D3D11 renderer the id `tarve_surface_target` turns into the producer's own reference to the
   * `ISwapChainPanelNative`, a `tarve_surface_present` frames handle, or a native child's XID on X11), `resize`,
   * `destroyed`, and `frame` for the frame its producer asked for with `tarve_surface_request_frame`. `width`/`height`
   * in device pixels.
   */
  | NativeSurfaceEvent
  | NativeSceneEvent
  /**
   * The system text size, motion preference, pointer and contrast: when the window opens and when
   * they change. `highContrast`: the system asks for more contrast; `forcedColors`: the palette a
   * Windows high contrast theme forces, while one is on. On Linux `highContrast` comes from the XDG
   * desktop portal, followed only once the app asked for the system's look (`tarve_system_appearance`).
   */
  | { type: "environment"; fontScale: number; reducedMotion: boolean; pointer: "coarse" | "fine"; highContrast?: boolean; forcedColors?: SystemColors }
  /** The OS colour scheme or accent colour changed, once the app asked for them (`tarve_system_appearance`). */
  | ({ type: "systemAppearance" } & NativeSystemAppearance)
  | { type: "pointerMove"; id: string; x: number; y: number }
  | { type: "pointerLeave"; id: string }
  | { type: "virtualListScrollToItem"; id: string; index: number; offset: number; smooth?: boolean }
  | { type: "virtualListFocus"; id: string; key: string | null }
  | { type: "markdownLink"; id: string; href: string }
  | { type: "diffToggleFile"; id: string; path: string }
  | { type: "diffShowMore"; id: string; hidden: number; path?: string | null }
  | { type: "diffLineClick"; id: string; text: string; path?: string | null; oldLine?: number | null; newLine?: number | null }
  | { type: "highlight"; id: string; matchCount: number; query?: string; caseSensitive?: boolean; wholeWord?: boolean }
  /** `index`: the copy of an `instances` node the pointer entered or left. */
  | { type: "hover"; id: string; entered: boolean; index?: number }
  | { type: "dragStart"; id: string; x: number; y: number }
  | { type: "dragMove"; id: string; x: number; y: number; over: string | null }
  | { type: "drop"; id: string; target: string | null; x: number; y: number }
  | { type: "dragCancel"; id: string }
  /** Files dragged in from the system entered a file drop target. */
  | { type: "fileDragEnter"; id: string; paths: string[] }
  | { type: "fileDragLeave"; id: string }
  /** An item of the window's menu bar was chosen. */
  | { type: "menu"; id: string }
  /** The window entered or left full screen, by the app, the user or the system. Always sent. */
  | { type: "fullscreen"; fullscreen: boolean }
  /** The window's restored bounds (logical outer position, client size) and state changed (`reportWindowState`). */
  | { type: "windowState"; x: number; y: number; physical?: boolean; width: number; height: number; maximized: boolean; fullscreen: boolean }
  /**
   * While `windowEvents` is on: the window was minimized, restored (from minimized), maximized,
   * unmaximized, shown, hidden or moved (`x`, `y`: its outer top-left in physical screen px).
   * Wayland tells no minimize, restore or move (an `error` says so when they are asked for).
   */
  | { type: "windowChange"; change: WindowChangeKind; x?: number; y?: number }
  /** While `appBarEvents` is on (Windows): what the shell told the window's AppBar. */
  | { type: "appBarChange"; change: AppBarChangeKind }
  /** The taskbar's state (`supported: false` off Windows); `error` when the shell did not answer, the state then `false`. */
  | { type: "taskbarState"; requestId: string; supported: boolean; autoHide: boolean; alwaysOnTop: boolean; error?: string }
  /** The content zoom changed (`windowZoom`, or the zoom keys with `zoomShortcuts`). */
  | { type: "zoom"; zoom: number }
  /** Files dropped from the system on the file drop target under the pointer. */
  | { type: "fileDrop"; id: string; paths: string[]; x: number; y: number }
  /** Files dropped from the system outside every file drop target. */
  | { type: "fileDrop"; paths: string[]; x: number; y: number }
  /** A drag from another app entered the data drop target `id`: what it carries and the effects its source allows. */
  | { type: "dataDragEnter"; id: string; x: number; y: number; types: DragDataType[]; effects: Exclude<DropEffect, "none">[] }
  /** It moved over the target (or the target moved under it). */
  | { type: "dataDragOver"; id: string; x: number; y: number }
  | { type: "dataDragLeave"; id: string }
  /** Dropped on the target, which took it with `effect`; `image` is straight RGBA. */
  | { type: "dataDrop"; id: string; x: number; y: number; effect: Exclude<DropEffect, "none">; text?: string; urls?: string[]; paths?: string[]; image?: { width: number; height: number; rgba: NativeEventBytes } }
  /** A drag out (`startDrag`) ended: the effect the target took (`none`: dropped nowhere, refused or cancelled). */
  | { type: "dragOut"; requestId: string; effect: DropEffect; supported: boolean; error?: string }
  | { type: "key"; id: string; key: string }
  /** A focused `reportSelection` field's selection or caret moved (UTF-16 offsets). */
  | { type: "selectionChange"; id: string; start: number; end: number; direction: SelectionDirection }
  /**
   * Text typed into a text client, or committed by the IME: it replaces `range` (document UTF-16
   * offsets) when it has one, else the open composition, else the selection.
   */
  | { type: "textInput"; id: string; text: string; range?: [number, number] }
  /**
   * The IME's composition in a text client (`text` empty: it ended); `cursor` its caret or
   * selection in `text` (UTF-16), null when it shows none; `range` (document UTF-16 offsets), when
   * it has one, the text it composes over.
   */
  | { type: "composition"; id: string; text: string; cursor: [number, number] | null; range?: [number, number] }
  /** An editing command for a text client: `text` for `paste` (the clipboard's), `anchor` and `focus` for `setSelection` (UTF-16 offsets of its `value`). */
  | { type: "textCommand"; id: string; command: TextCommand; extend: boolean; text?: string; anchor?: number; focus?: number }
  /**
   * A key going down or up in a text client taking raw keys (`keys: "raw"`), named as `keyboard` events name it;
   * `text`: what a key going down types (none with Ctrl or Meta held, or for a key that types no character).
   */
  | { type: "textKey"; id: string; phase: "down" | "up"; key: string; code: string; text?: string; repeat: boolean; ctrlKey: boolean; altKey: boolean; shiftKey: boolean; metaKey: boolean }
  | { type: "pointer"; phase: "down" | "up" | "wheel"; id: string | null; x: number; y: number; button?: number; deltaX?: number; deltaY?: number; ctrlKey: boolean; altKey: boolean; shiftKey: boolean; metaKey: boolean }
  /**
   * `shortcut` names the press as app hotkeys match it (`Ctrl+/` for a Russian layout's `.` on the
   * US slash key), `shortcutFallback` the US key's name they match next (`Ctrl+C` for `Ctrl+С`);
   * no `shortcut` for a key no hotkey names (a modifier, a media key).
   */
  | { type: "keyboard"; phase: "down" | "up"; id: string | null; key: string; code: string; repeat: boolean; ctrlKey: boolean; altKey: boolean; shiftKey: boolean; metaKey: boolean; shortcut?: string; shortcutFallback?: string }
  | { type: "blur"; id: string }
  | { type: "focus"; id: string }
  /**
   * Keyboard focus came into (`focusEnter`) or left (`focusLeave`) the subtree of `id` (a node with
   * `reportFocusWithin`), not moving inside it: `target` took or lost focus, `relatedTarget` lost or took it.
   */
  | { type: "focusEnter" | "focusLeave"; id: string; target: string; relatedTarget: string | null }
  /**
   * Text typed while `target` (no text field) had focus, reaching its nearest node with
   * `reportTypeAhead` (`id`): `query` is everything typed with no pause over 500 ms, a space
   * inside it included (WAI-ARIA type-ahead).
   */
  | { type: "typeAhead"; id: string; query: string; target: string }
  /** An `image` node's source failed to load or decode. */
  | { type: "imageError"; id: string; src: string; message: string }
  /** An `image` node with `reportLoad` drew its source's pixels for the first time; `width`, `height`: its natural size. */
  | { type: "imageLoad"; id: string; src: string; width: number; height: number }
  /**
   * `fallback`: the US key's name, matched when `shortcut` (the layout's own) has no hotkey. `modal`: a modal is open.
   * `rawKeys`: a text client taking raw keys has focus (the menu bar's F10 and Alt access keys run nothing).
   */
  | { type: "shortcut"; shortcut: string; fallback?: string; modal?: boolean; rawKeys?: boolean }
  /** `fatal: false`: the app stays usable (window finish such as corners); `ready` does not fail. `fatal: true`: it ended the window (`closed` follows). */
  | { type: "error"; message: string; fatal?: boolean }
  | { type: "inspect"; requestId: string; snapshot: Snapshot }
  | { type: "layout"; requestId: string; boxes: Record<string, LayoutBox> }
  | { type: "selection"; requestId: string; target: string | null; anchor: number; focus: number; start?: number; end?: number; direction?: SelectionDirection }
  /** A `canvasRead`'s pixels: straight-alpha RGBA rows (base64 where the host takes no byte handles), or why there are none. */
  | { type: "canvasPixels"; requestId: string; rgba?: Uint8Array | string; error?: string }
  | { type: "stats"; requestId: string; stats: NativeStats }
  | { type: "captured"; requestId: string; path: string; error?: string }
  | { type: "motionComplete"; id: string; property: MotionProperty }
  | { type: "motionSettled"; id: string; key: number }
  | { type: "motionAdvanced"; requestId: string; milliseconds: number; activeMotions: number; error?: string }
  | { type: "fileDialog"; requestId: string; paths: string[]; error?: string }
  /** The button pressed (its index; the cancel button's, or -1, when dismissed) and the checkbox's state; `supported: false` where there is no message box. */
  | { type: "messageBox"; requestId: string; supported: boolean; button: number; checked: boolean; error?: string }
  /**
   * The jump list was written (`supported: false` where there is none); `removed` lists the category items the user removed, left out.
   * `categoriesHidden`: the categories were left out because the user turned off recently opened items (Windows hides them all then).
   */
  | { type: "jumpList"; requestId: string; supported: boolean; removed?: { title: string; args: string[] }[]; categoriesHidden?: boolean; error?: string }
  | { type: "webSignIn"; requestId: string; cookie?: string | null; error?: string }
  | { type: "permissions"; requestId: string; results: Record<string, PermissionState>; error?: string }
  | { type: "share"; requestId: string; supported: boolean; error?: string }
  | { type: "location"; requestId: string; supported: boolean; position?: GeoPosition; code?: GeoErrorCode; error?: string }
  /** A fix (or an error) of the watch started by the `location` command with `requestId` = `watchId`. */
  | { type: "position"; watchId: string; supported: boolean; position?: GeoPosition; code?: GeoErrorCode; error?: string }
  /** A dictation session's progress; `phase: "result"` is the last one (`text`, or `code`). */
  | { type: "speech"; sessionId: string; phase: "ready" | "partial" | "level" | "end" | "result"; supported?: boolean; text?: string; level?: number; code?: SpeechErrorCode; error?: string }
  | { type: "authenticate"; requestId: string; supported: boolean; success: boolean; code?: AuthErrorCode; error?: string }
  | { type: "keepAlive"; requestId: string; supported: boolean; error?: string }
  /** `data`: the sealed bytes for "seal", the plain ones for "open". */
  | { type: "secureStore"; requestId: string; supported: boolean; data?: NativeEventBytes; error?: string }
  /** What `read` found, in the field of its format (absent when the clipboard holds none); `image` is straight RGBA. */
  | { type: "clipboard"; requestId: string; supported: boolean; text?: string; html?: string; image?: { width: number; height: number; rgba: NativeEventBytes }; files?: string[]; error?: string }
  /** The system clipboard changed (a copy in this app or another), while `clipboardWatch` is on; `supported: false` with `error` once when watching could not start. */
  | { type: "clipboardChange"; supported: boolean; error?: string }
  /**
   * A `globalHotkey` command's answer: `registered` once a `register` holds its keys, else `code` and `error`
   * say why (`supported: false` where there are no system-wide hotkeys). `trigger`: the keys a Wayland
   * desktop bound it to, as the desktop names them.
   */
  | { type: "globalHotkey"; requestId: string; supported: boolean; registered: boolean; code?: GlobalHotkeyErrorCode; error?: string; trigger?: string }
  /** A registered global hotkey was pressed, whichever app had focus. */
  | { type: "globalHotkeyPress"; accelerator: string }
  /** Whether the system starts the app at sign-in, after the change asked for (`error` when it could not be made). */
  | { type: "startAtLogin"; requestId: string; supported: boolean; enabled: boolean; error?: string }
  | { type: "keepAwake"; requestId: string; supported: boolean; error?: string }
  /** Power, followed (`systemWatch`) or answering `systemState`; `event` when the system is about to suspend or has resumed. */
  | ({ type: "power"; requestId?: string; event?: "suspend" | "resume" } & NativePowerState)
  | ({ type: "battery"; requestId?: string } & NativeBatteryStatus)
  | ({ type: "network"; requestId?: string } & NativeNetworkStatus)
  /** Memory is low (`low`), or no longer is: Windows' memory resource notifications, Linux's memory pressure (PSI) or available memory. */
  | ({ type: "memoryPressure"; low: boolean } & NativeSystemSupport)
  | ({ type: "locale"; requestId?: string } & NativeSystemLocale)
  | { type: "showInFolder"; requestId: string; supported: boolean; error?: string }
  | { type: "moveToTrash"; requestId: string; supported: boolean; error?: string }
  /** `rgba`: premultiplied RGBA pixels, `width` x `height` (the `size` asked for). */
  | { type: "fileIcon"; requestId: string; supported: boolean; rgba?: NativeEventBytes; width?: number; height?: number; error?: string }
  | { type: "standardDirectories"; requestId: string; supported: boolean; directories?: NativeStandardDirectories; error?: string }
  /** A plugin's native library called `tarve_plugin_emit` (`data`: base64). */
  | { type: "pluginEvent"; channel: string; data: string }
  /** Links and files the OS asked the app to open (Android VIEW intents); `initial` for the launch's own. */
  | { type: "open"; urls: string[]; files: string[]; initial: boolean }
  /** Android: content another app shared (SEND, SEND_MULTIPLE): its text and subject, and its streams copied into the cache (`files`); `initial` for the launch's own. */
  | { type: "shareReceived"; mimeType: string; text?: string; subject?: string; files: string[]; initial: boolean }
  /** Android: the activity resumed (`active`), paused or started without focus (`inactive`) or stopped (`background`); also its state once the app started, which may have changed since its first view read it (`tarve_lifecycle`). */
  | { type: "lifecycle"; state: AppLifecycleState }
  /** Android: what covers the window (CSS px): the system bars, the display cutout and the keyboard, and each side's largest (`safeArea`). Sent when they change. */
  | { type: "safeArea"; safeArea: EdgeInsets; systemBars: EdgeInsets; displayCutout: EdgeInsets; keyboard: EdgeInsets }
  | { type: "vibrate"; requestId: string; supported: boolean; error?: string }
  /** `performed`: false when the user's settings (or the device) left it out. */
  | { type: "hapticFeedback"; requestId: string; supported: boolean; performed: boolean; error?: string }
  | { type: "orientation"; requestId: string; supported: boolean; error?: string }
  | { type: "systemBars"; requestId: string; supported: boolean; error?: string }
  /** `uris`: what was picked, none when the picker was dismissed. */
  | { type: "pickMedia"; requestId: string; supported: boolean; uris: string[]; error?: string }
  | { type: "readContent"; requestId: string; supported: boolean; data?: NativeEventBytes; error?: string }
  /**
   * `time`: the frame's time (ms) on the clock that steps it, when that is not the process's own
   * (a headless app's stepped clock); `requestAnimationFrame` callbacks get it instead of `performance.now()`.
   */
  | { type: "frame"; frames: number; time?: number };
/** A runtime permission's state: "prompt" until the user has answered Android's dialog; always "granted" on desktops. */
export type PermissionState = "granted" | "prompt" | "denied";
/** Whether the app is in front of the user (`app.lifecycle()`): `inactive` while visible without having the user, `background` while not visible. */
export type AppLifecycleState = "active" | "inactive" | "background";
/** A location fix, like the DOM `GeolocationCoordinates` plus its time (ms since the epoch); null when the source does not know. */
export interface GeoPosition {
  latitude: number; longitude: number; /** Metres. */ accuracy: number;
  altitude: number | null; altitudeAccuracy: number | null; /** Degrees from north. */ heading: number | null; /** Metres per second. */ speed: number | null;
  timestamp: number;
}
export type GeoErrorCode = "unsupported" | "denied" | "unavailable" | "timeout";
export type AuthErrorCode = "unsupported" | "not-enrolled" | "canceled" | "failed" | "lockout" | "busy";
/**
 * Why a global hotkey is not registered: no system-wide hotkeys here (macOS, Android, no display, a Wayland portal
 * without GlobalShortcuts), another app holds its keys or this app registered it already, the user turned it down
 * in the Wayland portal's dialog, its key is on no key of this keyboard, or another failure.
 */
export type GlobalHotkeyErrorCode = "unsupported" | "conflict" | "denied" | "invalid" | "failed";
/** Why a dictation ended without text: no recogniser here, no microphone permission, silence, no connection to the service, it is busy, a microphone fault, or none available. */
export type SpeechErrorCode = "unsupported" | "denied" | "no-speech" | "network" | "busy" | "audio" | "unavailable";
/**
 * The user's directories as the system names them: the user folders (KNOWNFOLDERID on Windows,
 * xdg-user-dirs on Linux; absent where none is set, but for `desktop` on Linux, which is
 * `~/Desktop` then) and the bases of settings (`config`), data and
 * caches (%APPDATA% and %LOCALAPPDATA%; `$XDG_CONFIG_HOME`, `$XDG_DATA_HOME`, `$XDG_CACHE_HOME`).
 */
export interface NativeStandardDirectories {
  home: string; temp: string;
  documents?: string; downloads?: string; desktop?: string; pictures?: string; music?: string; videos?: string;
  config: string; data: string; cache: string;
}
/** How far something covers each edge of the window, in CSS px. */
export interface EdgeInsets { top: number; right: number; bottom: number; left: number }
/** Android's `HapticFeedbackConstants`, by name; those newer than the device play nothing (`performed: false`). */
export type HapticFeedbackKind =
  | "longPress" | "virtualKey" | "keyboardTap" | "clockTick" | "contextClick" | "keyboardRelease" | "virtualKeyRelease" | "textHandleMove"
  | "gestureStart" | "gestureEnd" | "confirm" | "reject" | "toggleOn" | "toggleOff" | "gestureThresholdActivate" | "gestureThresholdDeactivate"
  | "dragStart" | "segmentTick" | "segmentFrequentTick";
/** The Screen Orientation API's lock types: `portrait`/`landscape` follow the sensor within the orientation, the `-primary`/`-secondary` ones are fixed, `natural` is the device's own and `any` every one. */
export type OrientationLock = "any" | "natural" | "portrait" | "landscape" | "portrait-primary" | "portrait-secondary" | "landscape-primary" | "landscape-secondary";
export interface NativeSystemMediaSession { title: string; artist?: string; album?: string; artwork?: string; playing: boolean; duration?: number; position?: number; canSeek?: boolean; canNext?: boolean; canPrevious?: boolean; }
