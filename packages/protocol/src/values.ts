/** Value types of the protocol: lengths, SVG nodes, insets, shadows, gradients, highlights. */
/** px, a percentage, `auto`, or a CSS viewport unit (`50vh`, `100vw`, `10vmin`, `10vmax`, `100dvh`): resolved to px for the window, again on resize. */
export type Length = number | `${number}%` | "auto" | ViewportLength;
/** A CSS viewport unit: resolved to px for the window when the tree compiles, again on resize. */
export type ViewportLength = `${number}${"vh" | "vw" | "vmin" | "vmax" | "dvh" | "svh" | "lvh" | "dvw" | "svw" | "lvw"}`;

export type NodeKind = "window" | "titlebar" | "view" | "row" | "column" | "text" | "markdown" | "code" | "diff" | "button" | "image" | "svg" | "scroll" | "input" | "textarea" | "pressable" | "slider" | "splitter" | "video" | "surface" | "canvas" | SceneNodeKind;
export type SvgElementName = "path" | "circle" | "ellipse" | "g" | "line" | "polygon" | "polyline" | "rect";
export type SvgAttributeValue = string | number;
export type SvgAttributes = Record<string, SvgAttributeValue>;
export type SvgNode =
  | readonly [SvgElementName, SvgAttributes]
  | readonly [SvgElementName, SvgAttributes, readonly SvgNode[]];
export type Insets = number | { top?: number; right?: number; bottom?: number; left?: number };
/** A margin side: px, a percentage of the container, or `"auto"` (CSS auto margins centre a box or push it aside). */
export type MarginSide = number | `${number}%` | "auto" | ViewportLength;
export type Margins = MarginSide | { top?: MarginSide; right?: MarginSide; bottom?: MarginSide; left?: MarginSide };
/** Corner radii: a number rounds every corner; an object names each (missing corners are square). */
export type CornerRadius = number | { topLeft?: number; topRight?: number; bottomRight?: number; bottomLeft?: number };
export type OutlineStyle = "dotted" | "dashed" | "solid" | "double" | "groove" | "ridge" | "inset" | "outset" | "none" | "hidden";
/** Same values as OutlineStyle. Non-solid styles apply when all four border widths are equal. */
export type BorderStyle = OutlineStyle;
/** Offset copy of the text; `blur` is the CSS blur radius (sigma = blur / 2, max 200), 0 for a solid copy. */
export interface TextShadow { x?: number; y?: number; blur?: number; color: string }
/** CSS-like box shadow. `blur` is the CSS blur radius (sigma = blur / 2); `inset` paints inside the padding box. */
/** Paint-time translate/scale about the box centre. Hit testing follows it; layout does not. */
/**
 * Paint-time transform about the box's origin (its centre unless `originX`/`originY`, fractions
 * of the box, say otherwise): translate, scale, `rotate` and `skewX`/`skewY` in degrees.
 * `xPercent`/`yPercent` translate by percents of the box's own width/height (CSS `translateX(100%)`),
 * added to `x`/`y`.
 */
export interface Transform {
  x?: number; y?: number; xPercent?: number; yPercent?: number; scale?: number; scaleX?: number; scaleY?: number;
  rotate?: number; skewX?: number; skewY?: number; originX?: number; originY?: number;
}
export interface BoxShadow { x?: number; y?: number; blur?: number; spread?: number; color: string; inset?: boolean }
/** Gradient length: a number is px; strings take `px` or `%`. */
export type GradientLength = number | `${number}px` | `${number}%`;
/**
 * A colour stop. A number `offset` is a fraction 0..1 of the gradient line (or radial ray);
 * strings take `px` or `%`. Omitted offsets are spread evenly and positions never go back, as in CSS.
 */
export interface GradientStop { color: string; offset?: number | `${number}px` | `${number}%` }
export type GradientSide = "top" | "bottom" | "left" | "right" | "top left" | "top right" | "bottom left" | "bottom right";
/** CSS `linear-gradient`: `angle` in CSS degrees (0 = to top, 90 = to right, default 180), or `to` a side/corner. */
export interface LinearGradient { type: "linear"; angle?: number; to?: GradientSide; repeating?: boolean; stops: readonly (GradientStop | string)[] }
/**
 * Radial centre. A number is a fraction of the box; strings take `px` or `%`.
 * `xEdge: "right"` / `yEdge: "bottom"` measure from the far edge (CSS `right 10px bottom 20%`).
 */
export interface GradientCentre {
  x?: number | `${number}px` | `${number}%`; y?: number | `${number}px` | `${number}%`;
  xEdge?: "left" | "right"; yEdge?: "top" | "bottom";
}
export type RadialExtent = "closest-side" | "closest-corner" | "farthest-side" | "farthest-corner";
/**
 * CSS `radial-gradient`. `at` is the centre as fractions of the box (default 0.5, 0.5).
 * `size` is an extent keyword (default `farthest-corner`), one length (circle radius) or two (ellipse radii).
 */
export interface RadialGradient {
  type: "radial"; shape?: "ellipse" | "circle"; at?: GradientCentre;
  size?: RadialExtent | GradientLength | readonly [GradientLength, GradientLength];
  repeating?: boolean; stops: readonly (GradientStop | string)[];
}
/** A conic colour stop: a number is a fraction of a turn; strings take `%`, `deg`, `turn`, `rad` or `grad`. */
export interface ConicGradientStop { color: string; offset?: number | `${number}%` | `${number}deg` | `${number}turn` | `${number}rad` | `${number}grad` }
/**
 * CSS `conic-gradient`: `from` in CSS degrees (0 points up, clockwise; default 0) and `at` the centre
 * (default the box centre). Stops sweep one turn clockwise from `from`.
 */
export interface ConicGradient {
  type: "conic"; from?: number; at?: GradientCentre;
  repeating?: boolean; stops: readonly (ConicGradientStop | string)[];
}
export type Gradient = LinearGradient | RadialGradient | ConicGradient;
export type UserSelect = "auto" | "text" | "none" | "all";
export type TextDecoration = "none" | "underline" | "overline" | "line-through";
export interface SyntaxTheme {
  comment: string; keyword: string; string: string; stringSpecial: string; escape: string;
  number: string; boolean: string; typeName: string; typeBuiltin: string; constructor: string;
  function: string; functionBuiltin: string; macro: string; property: string; constant: string;
  variable: string; variableSpecial: string; parameter: string; operator: string; punctuation: string;
  tag: string; attribute: string; label: string; embedded: string; invalid: string;
}
export interface TextHighlightRange { start: number; end: number }
export interface TextHighlight {
  query?: string;
  ranges?: TextHighlightRange[];
  activeIndex?: number;
  caseSensitive?: boolean;
  wholeWord?: boolean;
  color?: string;
  activeColor?: string;
}

/**
 * Native 3D (`scene3d` node field). `scene` is a laid-out box; the entities inside it are not laid
 * out: each composes its transform with its parent's. Bevy conventions: right-handed, Y up, metres;
 * colours are CSS colours.
 */
export type SceneNodeKind = "scene" | SceneEntityKind;
/** Valid only inside a `scene`, at any depth. */
export type SceneEntityKind = "group" | "camera" | "light" | "mesh" | "model" | "instances";
export type Vec3 = readonly [number, number, number];
export type Scene3dEasing = "linear" | "ease" | "ease-in" | "ease-out" | "ease-in-out";
/** Native interpolation when `position`, `rotation` or `scale` change; `duration` in milliseconds. */
export interface Scene3dTransition { duration: number; easing?: Scene3dEasing }
export interface Scene3dMaterial {
  color?: string; metallic?: number; roughness?: number;
  emissive?: string; emissiveIntensity?: number;
  opacity?: number; unlit?: boolean;
  /** An image file path. */
  texture?: string;
}
export type Scene3dGeometry =
  | { type: "box"; size?: Vec3 }
  | { type: "sphere"; radius?: number; segments?: number }
  | { type: "plane"; size?: readonly [number, number] }
  | { type: "cylinder"; radius?: number; height?: number }
  | { type: "torus"; radius?: number; tube?: number }
  | { type: "capsule"; radius?: number; length?: number };
/** The `scene` node's own settings. */
export interface Scene3dSettings {
  /** Clear colour; transparent by default. */
  background?: string;
  ambient?: { color?: string; intensity?: number };
  /** Default 4. */
  msaa?: 1 | 4;
  /** Default true. */
  tonemapping?: boolean;
  bloom?: boolean;
}
/** Every entity's transform. `rotation` is Euler radians (XYZ order); `spin` radians per second, turned natively. */
export interface Scene3dTransform {
  position?: Vec3; rotation?: Vec3; scale?: number | Vec3; visible?: boolean;
  spin?: Vec3; transition?: Scene3dTransition;
}
/** Native mouse orbit: drag rotates, wheel zooms, right-drag pans inside the scene box. `autoRotate` in radians per second. */
export interface Scene3dOrbit { target?: Vec3; minDistance?: number; maxDistance?: number; autoRotate?: number }
/** The first camera in document order is the active one. `fov` in degrees (default 50). */
export interface Scene3dCamera extends Scene3dTransform {
  projection?: "perspective" | "orthographic";
  fov?: number; near?: number; far?: number;
  lookAt?: Vec3;
  orbit?: boolean | Scene3dOrbit;
}
/** `intensity` in Bevy units: lux for directional lights, lumens for point and spot. `angle` in radians (spot). */
export interface Scene3dLight extends Scene3dTransform {
  type: "directional" | "point" | "spot";
  color?: string; intensity?: number; range?: number; angle?: number; shadows?: boolean;
}
export interface Scene3dMesh extends Scene3dTransform { geometry: Scene3dGeometry; material?: Scene3dMaterial }
export interface Scene3dAnimation {
  /** A clip name or index. */
  clip?: string | number;
  /** Default true. */
  loop?: boolean;
  /** Default 1. */
  speed?: number;
  /** Default true. */
  playing?: boolean;
}
/** A `model` node's glTF file is its `src`. */
export interface Scene3dModel extends Scene3dTransform { animation?: Scene3dAnimation }
/** GPU-instanced copies: `instances` holds 7 numbers per copy, `x, y, z, rx, ry, rz, uniformScale`. */
export interface Scene3dInstances extends Scene3dTransform { geometry: Scene3dGeometry; material?: Scene3dMaterial; instances: number[] }
export type NativeScene3d = Scene3dSettings | Scene3dTransform | Scene3dCamera | Scene3dLight | Scene3dMesh | Scene3dModel | Scene3dInstances;
