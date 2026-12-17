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

export function Window(props: WindowProps): VNode {
  const material = typeof props.backdrop === "object" ? props.backdrop?.material : props.backdrop;
  return container("window", {
    ...props,
    // A see-through window starts clear, in the theme's background colour: where alpha cannot
    // reach the compositor, the renderer paints it opaque.
    style: { background: material && material !== "none" ? `${theme.colors.background}/0` : theme.colors.background, ...props.style },
  });
}
