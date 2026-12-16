import type { Control } from "../protocol";
import type { DraggableProps, ElementContextMenuEvent, ElementPointerEvent, VNode } from "../jsx-runtime";
import { theme } from "../theme";
import { container, type ViewProps } from "./layout";
import { markPure } from "../memo";

export interface PressableProps extends ViewProps, DraggableProps {
  disabled?: boolean;
  /** The press and release, or Enter/Space while focused; `event` says where and how (`clickCount` 0 from the keyboard). */
  onClick?: (event: ElementPointerEvent) => void;
  onContextMenu?: (event: ElementContextMenuEvent) => void;
  /** The press was held still for 500 ms (touch or mouse); its release sends no `onClick`. */
  onLongPress?: () => void;
  /** Two fingers pinching over this node (touch screen, macOS trackpad); `scale` is cumulative, 1 at "start". */
  onPinch?: (event: import("../jsx-runtime").PinchEvent) => void;
  onHover?: (hovered: boolean) => void;
  control?: Control;
  focusable?: boolean;
  onEscape?: () => void;
  onKeyDown?: (key: string) => void;
  onBlur?: () => void;
  /** It took keyboard focus. */
  onFocus?: () => void;
  modal?: boolean;
}

export function Pressable(props: PressableProps): VNode {
  return container("pressable", props, { radius: theme.radius.sm, userSelect: "none" });
}
// Its output is its props (see markPure).
markPure(Pressable);
