import type { DesktopWidget, WindowActivation, WindowBackdrop, WindowBackdropOptions, WindowChrome, WindowLevel, WindowPosition } from "../protocol";
import type { VNode } from "../jsx-runtime";
import { theme, type ThemeChoice } from "../theme";
import { container, type ViewProps } from "./layout";

export interface WindowProps extends ViewProps {
  title?: string;
  width?: number;
  height?: number;
  minWidth?: number;
  minHeight?: number;
  resizable?: boolean;
  /** Opens maximized; `width`/`height`/`position` are the bounds it restores to. A remembered window state wins. */
  maximized?: boolean;
  position?: WindowPosition;
  /**
   * Stacking order; `alwaysOnBottom` keeps the window under every other one, even
   * when clicked or shown. Can change while the app runs.
   */
  level?: WindowLevel;
  /** Keep the window off the taskbar and out of Alt+Tab (Windows) or the task switcher and pager (Linux, X11). */
  skipTaskbar?: boolean;
  /**
   * How the window takes the foreground (Windows): `"normal"` (default) when shown or clicked;
   * `"never"`, for a dock, menu or overlay that must not take the keyboard from the app in use;
   * `"whileEditing"`, like `"never"` until a click focuses an editable `Input`/`TextArea`: the
   * window then activates to receive typing, and when that field blurs it stops being activatable
   * and hands the foreground back to the window that had it. Elsewhere the window only opens
   * without activating. Set when the window opens.
   */
  activation?: WindowActivation;
  /** No native frame or title bar, without needing a `TitleBar`. Pair with a `dragRegion` to move it. */
  frameless?: boolean;
  /**
   * What a `frameless` window keeps of the system frame on Windows 11: `"system"` (default) the
   * rounded corners and the 1 px border (the root's `borderColor`), `"roundSmall"` that border
   * with the small (4 px) corners of menus and flyouts, `"none"` square corners and no border,
   * for shapes the app draws itself (a dock, a pill, an overlay). A fully clear root
   * `borderColor` (`"#00000000"`) keeps the corners without the border. The system corners also
   * clip the backdrop; with `"none"` it fills the whole rectangle. Set when the window opens.
   */
  chrome?: WindowChrome;
  /**
   * `false` opens the window hidden (nothing flashes on screen); `app.show()` or `app.activate()`
   * shows it later. Default `true`.
   */
  visible?: boolean;
  /** The whole window's opacity, 0–1 (Windows and X11), applied by the system compositor. Can change while the app runs. */
  opacity?: number;
  /**
   * The largest client size the user can resize the window to (logical px), as `minWidth`/`minHeight`
   * are the smallest. Windows, X11, Wayland and macOS; an Android window fills the screen, so there
   * the app gets an "unsupported" `error`. Can change while the app runs.
   */
  maxWidth?: number;
  maxHeight?: number;
  /**
   * Client width over height (`16 / 9`), kept while the user resizes the window: the window opens
   * at `width` and the height that keeps it. Windows and X11 (a window manager hint the common ones
   * honour; a main window that sets it opens through XWayland on a Wayland session that has it);
   * on Wayland, where no protocol asks the compositor for a ratio, the app gets an `error` saying
   * so (an "unsupported" one on macOS and Android). Can change while the app runs.
   */
  aspectRatio?: number;
  /**
   * Pointer input goes through the window to whatever is below it (an overlay, a HUD): Windows
   * (a transparent layered window), X11, Wayland (an empty input region) and macOS. Keyboard focus
   * is unaffected. An Android window takes every touch: there the app gets an "unsupported"
   * `error`. Can change while the app runs.
   */
  clickThrough?: boolean;
  /**
   * Screen capture and recording leave the window out (Windows `SetWindowDisplayAffinity`: Windows
   * 10 2004 and later drop it from captures, earlier ones show it black). Linux has no way for a
   * window to ask this (neither X11 nor Wayland), so there the app gets an `error` saying so (an
   * "unsupported" one on macOS and Android). Can change while the app runs.
   */
  contentProtection?: boolean;
  /**
   * Show the window on every workspace: X11 makes it sticky; Windows puts a tool window (no taskbar
   * button, no Alt+Tab entry) on every virtual desktop, so it gets that look too (a window that is
   * already `skipTaskbar` is on every desktop). A main window that sets it opens through XWayland on
   * a Wayland session that has it. On Wayland, where the compositor decides, and for a `child` or
   * `modal` window (on its owner's desktop) the app gets an `error` (an "unsupported" one on macOS
   * and Android). Can change while the app runs.
   */
  allWorkspaces?: boolean;
  /**
   * Content zoom (0.25–5, default 1): layout and text are laid out and drawn this much larger, as a
   * browser's page zoom; the window keeps its size. `app.setZoom` changes it too, and
   * `app.onZoomChange` hears every change.
   */
  zoom?: number;
  /** Ctrl+= (or Ctrl++), Ctrl+- and Ctrl+0 zoom the content in, out and back to 1, as in browsers. Can change while the app runs. */
  zoomShortcuts?: boolean;
  /**
   * Make the window a desktop widget, `columns` × `rows` cells: frameless, below
   * every window (unless `level` says otherwise) and off the taskbar.
   * Windows: sized to the desktop icon grid; when dragged (give it a
   * `dragRegion`) it drops into the nearest cells free of icons, and icons that
   * land under it are moved out.
   * Linux (X11; XWayland on a Wayland session): cells of a typical icon,
   * 80 × 100, on every workspace; no icon grid to follow.
   * `width`/`height` are ignored; `position` is where it first looks for room.
   */
  desktopWidget?: DesktopWidget;
  /**
   * See through the window: `transparent` shows the desktop and windows behind it,
   * `blur` blurs them (Acrylic on Windows, the system blur on macOS and KDE), `mica`
   * and `acrylic` are the Windows 11 materials (`blur` elsewhere). The window
   * background defaults to transparent; give it (or any box) an alpha colour to tint.
   * Whether the window is see-through is set when it opens; between see-through backdrops
   * (`transparent`, `blur`, `mica`, `acrylic`) it can change while the app runs. Where the system or renderer has no alpha (Vello/DX12 on
   * Windows, X11 without a compositor, the CPU renderer on Wayland and macOS) the window
   * is opaque, its background drawn without alpha. Mica tints the desktop wallpaper, not
   * the windows behind; `blur` and `acrylic` blur those. As for the system's own
   * windows, Mica and Acrylic turn solid while the window is inactive (`blur` stays), and
   * all three are solid while Windows "Transparency effects" is off
   * (`app.inspect().transparencyEffects`; `app.onEvent` gets a `transparencyEffects` event
   * when it changes). The material is light or dark after the window background's
   * lightness (the app theme), not the system theme.
   *
   * The object form adds the Windows settings: `{ material: "acrylic", keepWhenInactive: true }`
   * keeps Acrylic translucent while inactive (a bar or dock with `activation="never"` is never
   * active, so plain `acrylic` or `mica` would stay solid), and `tint` tints that acrylic
   * (see `WindowBackdropOptions`).
   */
  backdrop?: WindowBackdrop | WindowBackdropOptions;
  /**
   * The theme its tokens resolve to. `"system"` takes the built-in light or dark theme as the
   * system's setting says, switching when it changes; `{ light, dark }` does the same with
   * two themes of the app's.
   */
  theme?: ThemeChoice;
  onCloseRequest?: (event: WindowCloseRequestEvent) => void;
}

export interface WindowCloseRequestEvent {
  readonly defaultPrevented: boolean;
  preventDefault(): void;
}

/**
 * A Window's colour without a background of its own, and under a gradient. A see-through window
 * starts clear, in the theme's background colour: where alpha cannot reach the compositor, the
 * renderer paints it opaque.
 */
export function windowColor(backdrop: WindowProps["backdrop"]): string {
  const material = typeof backdrop === "object" ? backdrop?.material : backdrop;
  return material && material !== "none" ? `${theme.colors.background}/0` : theme.colors.background;
}

export function Window(props: WindowProps): VNode {
  return container("window", { ...props, style: { background: windowColor(props.backdrop), ...props.style } });
}
