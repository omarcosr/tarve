/**
 * Public primitive-component barrel.
 *
 * Implementations live under ./components/ so unrelated primitives can evolve
 * independently while existing imports from "./components" remain stable.
 */
export { View, Row, Column, Portal } from "./components/layout";
export type { ViewProps, PortalProps } from "./components/layout";
export { Glass, glassChrome, glassControl, glassInk, glassLens, glassPopup, hoverLens, glassSurface, glassWash, over, resolveGlass } from "./components/glass";
export type { GlassAppearance, GlassOptions, GlassProp, GlassProps, GlassVariant, ResolvedGlass } from "./components/glass";
export { Window } from "./components/window";
export type { WindowProps, WindowCloseRequestEvent } from "./components/window";
export { Pressable } from "./components/pressable";
export type { PressableProps } from "./components/pressable";
export { Link } from "./components/link";
export type { LinkProps } from "./components/link";
export { Icon } from "./components/icon";
export type { IconName, IconProps } from "./components/icon";
export { Svg, Path, Circle, Ellipse, Line, Polyline, Polygon, SvgRect } from "./components/svg";
export type {
  SvgProps, PathProps, CircleProps, EllipseProps, LineProps, PolylineProps, PolygonProps, RectProps,
  SvgAttributes, SvgNode,
} from "./components/svg";
export { Text } from "./components/text";
export type { TextProps } from "./components/text";
export { Markdown, Code, Diff } from "./components/rich-content";
export type { MarkdownProps, CodeProps, DiffProps } from "./components/rich-content";
export { Button } from "./components/button";
export type { ButtonProps } from "./components/button";
export { Image, clearImageSourceCache, loadImageSource } from "./components/image";
export type { ImageBytesSource, ImageErrorEvent, ImageLoadEvent, ImageHttpCacheMode, ImageProps, ImageRgbaSource, ImageSource, LoadImageSourceOptions } from "./components/image";
export { Scroll, ScrollArea } from "./components/scroll";
export type { ScrollProps, ScrollAreaProps } from "./components/scroll";
export { Input, TextArea } from "./components/input";
export type { InputType, InputProps, TextAreaProps, TextEditingProps, TextSelectionRange } from "./components/input";
export { TitleBar } from "./components/titlebar";
export type { TitleBarProps } from "./components/titlebar";
export { Modal, Dialog } from "./components/modal";
export type { ModalProps, DialogProps } from "./components/modal";
export { Overflow, overflowVisibleCount } from "./components/overflow";
export type { OverflowProps } from "./components/overflow";
