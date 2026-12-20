import { Column, Input, Row, ToggleGroup, View, component, createRef, logicalArrow, renderDirection, store, theme, type ElementPointerEvent, type Ref, type Style, type VNode } from "@tarve/core";
import { jsx } from "@tarve/core/jsx-runtime";
import { formatColor, formatHex, hsvToRgb, parseColor, rgbToHsl, rgbToHsv, hslToRgb, type ColorFormat, type Hsva, type Rgba } from "./color";
import { NumberInput } from "./number-input";
import { FOCUS_RING, RANGE_ACTIONS, TARGET, TOUCH_TARGET, clamp, rangeAction } from "./shared";

const c = theme.colors;
/** Light and dark stripes under a translucent colour. */
const CHECKER = "repeating-linear-gradient(45deg, #d4d4d8 0 4px, #ffffff 4px 8px)";
const HUES = "linear-gradient(to right, #ff0000, #ffff00, #00ff00, #00ffff, #0000ff, #ff00ff, #ff0000)";

interface Drag { width: number; height: number; dragging: boolean }

/** Pointer handlers that press, drag (the pointer captured) and release over a box, in fractions of its size. */
function dragHandlers(state: Drag, ref: Ref, enabled: boolean, onMove: (x: number, y: number) => void, focus: () => void) {
  const at = (event: { x: number; y: number }) => onMove(
    state.width > 0 ? clamp(event.x / state.width, 0, 1) : 0,
    state.height > 0 ? clamp(event.y / state.height, 0, 1) : 0,
  );
  const release = () => {
    if (!state.dragging) return;
    state.dragging = false;
    ref.current?.releasePointer();
  };
  return {
    onSize: ({ width, height }: { width: number; height: number }) => { state.width = width; state.height = height; },
    onPointerDown: (event: ElementPointerEvent) => {
      if (!enabled || event.button !== 0) return;
      state.dragging = true;
      ref.current?.capturePointer();
      focus();
      at(event);
    },
    onPointerMove: (point: { x: number; y: number }) => { if (state.dragging) at(point); },
    onPointerUp: release,
    onPointerCancel: release,
  };
}

/** A ring at a point of its box (fractions), centred on it. */
function marker(x: number, y: number | undefined, fill: string, physical: boolean): VNode {
  const across = physical ? { left: `${x * 100}%` } : { insetInlineStart: `${x * 100}%` };
  return jsx(View, {
    style: { position: "absolute", ...across, ...(y === undefined ? { top: 0, bottom: 0 } : { top: `${y * 100}%`, height: 0 }), width: 0,
      align: "center", justify: "center" },
    children: jsx(View, { style: { width: 16, height: 16, shrink: 0, radius: 8, borderWidth: 2, borderColor: "#ffffff", background: fill,
      boxShadow: [{ blur: 2, color: "#00000099" }, { y: 1, blur: 3, color: "#00000040" }] } }),
  });
}

interface AreaProps { id: string; hsv: Hsva; label: string; disabled?: boolean; onChange: (s: number, v: number) => void }

/** Saturation along, value (brightness) up: a two-dimensional `slider`. */
const ColorArea = component<AreaProps>(() => {
  const state = store<Drag>({ width: 0, height: 0, dragging: false });
  const ref = createRef();
  return ({ id, hsv, label, disabled, onChange }) => {
    const percent = (value: number) => Math.round(value * 100);
    const keys = (key: string) => {
      if (disabled) return;
      const s = percent(hsv.s), v = percent(hsv.v);
      switch (key) {
        case "ArrowRight": return onChange(clamp(s + 1, 0, 100) / 100, hsv.v);
        case "ArrowLeft": return onChange(clamp(s - 1, 0, 100) / 100, hsv.v);
        case "ArrowUp": return onChange(hsv.s, clamp(v + 1, 0, 100) / 100);
        case "ArrowDown": return onChange(hsv.s, clamp(v - 1, 0, 100) / 100);
        case "PageUp": return onChange(hsv.s, clamp(v + 10, 0, 100) / 100);
        case "PageDown": return onChange(hsv.s, clamp(v - 10, 0, 100) / 100);
        case "Home": return onChange(0, hsv.v);
        case "End": return onChange(1, hsv.v);
      }
    };
    return jsx(View, {
      id,
      ref,
      focusable: !disabled,
      role: "slider",
      "aria-label": label,
      aria: { valueNow: percent(hsv.s), valueMin: 0, valueMax: 100, valueText: `Saturation ${percent(hsv.s)}%, brightness ${percent(hsv.v)}%`,
        roleDescription: "2D slider", actions: disabled ? undefined : RANGE_ACTIONS },
      // A screen reader's steps and value are the saturation's, as its value is.
      onAccessibleAction: rangeAction(by => keys(by > 0 ? "ArrowRight" : "ArrowLeft"), s => { if (!disabled) onChange(clamp(Math.round(s), 0, 100) / 100, hsv.v); }),
      onKeyDown: keys,
      ...dragHandlers(state, ref, !disabled, (x, y) => onChange(x, 1 - y), () => ref.current?.focus()),
      // The area reads left to right whatever the text direction, as colour pickers draw it.
      style: { position: "relative", width: "100%", height: 160, radius: theme.radius.sm, background: `hsl(${Math.round(hsv.h)}, 100%, 50%)`,
        cursor: "crosshair", ...FOCUS_RING },
      children: [
        jsx(View, { key: "white", style: { position: "absolute", top: 0, left: 0, right: 0, bottom: 0, radius: theme.radius.sm,
          background: "linear-gradient(to right, #ffffff, #ffffff00)" } }),
        jsx(View, { key: "black", style: { position: "absolute", top: 0, left: 0, right: 0, bottom: 0, radius: theme.radius.sm,
          background: "linear-gradient(to top, #000000, #00000000)" } }),
        marker(hsv.s, 1 - hsv.v, formatHex(hsvToRgb({ ...hsv, a: 1 })), true),
      ],
    });
  };
});

interface ChannelProps {
  id: string; label: string; value: number; max: number; unit: string; track: string; under?: string; thumb: string;
  disabled?: boolean; onChange: (value: number) => void;
}

/** A hue or alpha `slider`: its track is the channel's gradient. */
const ChannelSlider = component<ChannelProps>(() => {
  const state = store<Drag>({ width: 0, height: 0, dragging: false });
  const ref = createRef();
  return ({ id, label, value, max, unit, track, under, thumb, disabled, onChange }) => {
    const direction = renderDirection();
    // Right to left, the track runs from the right as the thumb does.
    const gradient = direction === "rtl" ? track.replace("to right", "to left") : track;
    const set = (next: number) => { if (!disabled) onChange(clamp(Math.round(next), 0, max)); };
    return jsx(View, {
      id,
      ref,
      focusable: !disabled,
      role: "slider",
      "aria-label": label,
      aria: { valueNow: Math.round(value), valueMin: 0, valueMax: max, valueText: `${Math.round(value)}${unit}`, orientation: "horizontal",
        actions: disabled ? undefined : RANGE_ACTIONS },
      onAccessibleAction: rangeAction(by => set(value + by), set),
      onKeyDown: (key: string) => {
        switch (logicalArrow(key, direction)) {
          case "ArrowRight": case "ArrowUp": return set(value + 1);
          case "ArrowLeft": case "ArrowDown": return set(value - 1);
          case "PageUp": return set(value + max / 10);
          case "PageDown": return set(value - max / 10);
          case "Home": return set(0);
          case "End": return set(max);
        }
      },
      ...dragHandlers(state, ref, !disabled, x => set((direction === "rtl" ? 1 - x : x) * max), () => ref.current?.focus()),
      style: { position: "relative", width: "100%", height: 14, radius: 7, background: under ?? gradient, margin: { top: 5, bottom: 5 },
        pointerCoarse: { height: 24, radius: 12 }, ...FOCUS_RING },
      children: [
        under ? jsx(View, { key: "track", style: { position: "absolute", top: 0, left: 0, right: 0, bottom: 0, radius: 7, background: gradient } }) : null,
        marker(value / max, undefined, thumb, false),
      ],
    });
  };
});

export interface ColorPickerProps {
  /** The picker's node id; its parts are `${id}-area`, `${id}-hue`, `${id}-alpha`, `${id}-hex`, `${id}-red`… */
  id: string;
  /** Controlled: any CSS colour `parseColor` reads (hex, `rgb()`, `hsl()`). */
  value?: string;
  /** Uncontrolled: the first colour (default `#3b82f6`). */
  defaultValue?: string;
  /** What `onValueChange` hands back, and the fields shown first (default `hex`). */
  format?: ColorFormat;
  /** The alpha slider and field (default true); without it colours stay opaque. */
  alpha?: boolean;
  label?: string;
  disabled?: boolean;
  onValueChange?: (value: string) => void;
  style?: Style;
}

interface PickerState {
  own: Hsva;
  fields: ColorFormat | undefined;
  hexDraft: string | undefined;
  /** What the picker last handed `onValueChange`: that value given back is its own HSV, which the text may round. */
  emitted: string | undefined;
}

/** The hue kept when a colour has none (grey: no saturation; black: no value). */
function toHsv(color: Rgba, previous: Hsva): Hsva {
  const hsv = rgbToHsv(color);
  return hsv.s === 0 || hsv.v === 0 ? { ...hsv, h: previous.h, s: hsv.v === 0 ? previous.s : hsv.s } : hsv;
}

/**
 * A colour picker: a saturation/brightness area, hue and alpha sliders (each a WAI-ARIA slider on
 * the keyboard), and hex, RGB or HSL fields. There is no eyedropper: Tarve cannot read the
 * screen's pixels.
 */
export const ColorPicker = component<ColorPickerProps>(initial => {
  const first = parseColor(initial.value ?? initial.defaultValue ?? "#3b82f6") ?? { r: 59, g: 130, b: 246, a: 1 };
  const state = store<PickerState>({ own: rgbToHsv(first), fields: undefined, hexDraft: undefined, emitted: undefined });
  return props => {
    const { id, format = "hex", alpha = true, label = "Colour", disabled, onValueChange, style } = props;
    const parsed = props.value === undefined || props.value === state.emitted ? undefined : parseColor(props.value);
    // A controlled colour the picker's own HSV no longer writes (set from outside): read it, keeping the hue.
    const hsv = parsed && formatHex(hsvToRgb(state.own)) !== formatHex(parsed) ? toHsv(parsed, state.own) : state.own;
    const color = hsvToRgb(alpha ? hsv : { ...hsv, a: 1 });
    const fields = state.fields ?? format;
    const set = (next: Hsva) => {
      if (disabled) return;
      state.own = next;
      state.hexDraft = undefined;
      state.emitted = formatColor(hsvToRgb(alpha ? next : { ...next, a: 1 }), format, alpha);
      onValueChange?.(state.emitted);
    };
    const setRgb = (next: Rgba) => set(toHsv(next, hsv));
    const hex = formatHex(color, alpha);
    const opaque = formatHex({ ...color, a: 1 }, false);
    const hsl = rgbToHsl(color);
    const channel = (key: string, name: string, value: number, max: number, apply: (value: number) => void) => jsx(NumberInput, {
      key,
      id: `${id}-${key}`,
      label: name,
      value: Math.round(value),
      min: 0,
      max,
      stepper: false,
      useGrouping: false,
      disabled,
      onValueChange: (next: number | null) => { if (next !== null) apply(next); },
      style: { width: "auto", flex: 1, minWidth: 0, height: 32 },
    });
    const alphaField = alpha ? [channel("alpha-field", "Alpha", hsv.a * 100, 100, a => set({ ...hsv, a: a / 100 }))] : [];
    const fieldRow = fields === "hex"
      ? [jsx(Input, {
        key: "hex",
        id: `${id}-hex`,
        "aria-label": "Hex",
        value: state.hexDraft ?? hex,
        disabled,
        autoCorrect: false,
        onChange: (text: string) => { state.hexDraft = text; },
        onBlur: () => { const next = state.hexDraft === undefined ? undefined : parseColor(state.hexDraft); if (next) setRgb(alpha ? next : { ...next, a: 1 }); else state.hexDraft = undefined; },
        onSubmit: (text: string) => { const next = parseColor(text); if (next) setRgb(alpha ? next : { ...next, a: 1 }); else state.hexDraft = undefined; },
        style: { flex: 1, minWidth: 0, height: 32 },
      })]
      : fields === "rgb"
        ? [
          channel("red", "Red", color.r, 255, r => setRgb({ ...color, r })),
          channel("green", "Green", color.g, 255, g => setRgb({ ...color, g })),
          channel("blue", "Blue", color.b, 255, b => setRgb({ ...color, b })),
          ...alphaField,
        ]
        : [
          channel("hue-field", "Hue", hsl.h, 360, h => setRgb(hslToRgb({ ...hsl, h }))),
          channel("saturation", "Saturation", hsl.s, 100, s => setRgb(hslToRgb({ ...hsl, s }))),
          channel("lightness", "Lightness", hsl.l, 100, l => setRgb(hslToRgb({ ...hsl, l }))),
          ...alphaField,
        ];

    return jsx(Column, {
      id,
      role: "group",
      "aria-label": label,
      disabled,
      gap: 10,
      style: { width: 260, padding: 12, background: c.card, borderWidth: 1, borderColor: c.border, radius: theme.radius.md, ...style },
      children: [
        jsx(ColorArea, { key: "area", id: `${id}-area`, hsv, label: "Saturation and brightness", disabled, onChange: (s: number, v: number) => set({ ...hsv, s, v }) }),
        jsx(Row, { key: "sliders", gap: 10, children: [
          jsx(View, {
            key: "swatch",
            role: "img",
            "aria-label": `Selected colour ${hex}`,
            style: { width: 36, height: 36, shrink: 0, radius: theme.radius.sm, background: CHECKER, borderWidth: 1, borderColor: c.border,
              pointerCoarse: { width: TOUCH_TARGET, height: TOUCH_TARGET } },
            children: jsx(View, { style: { width: "100%", height: "100%", radius: theme.radius.sm, background: formatColor(color, "rgb") } }),
          }),
          jsx(Column, { key: "channels", flex: 1, style: { minWidth: 0, justify: "center" }, children: [
            jsx(ChannelSlider, { key: "hue", id: `${id}-hue`, label: "Hue", value: hsv.h, max: 360, unit: "°", track: HUES,
              thumb: `hsl(${Math.round(hsv.h)}, 100%, 50%)`, disabled, onChange: (h: number) => set({ ...hsv, h }) }),
            alpha ? jsx(ChannelSlider, { key: "alpha", id: `${id}-alpha`, label: "Alpha", value: hsv.a * 100, max: 100, unit: "%",
              under: CHECKER, track: `linear-gradient(to right, ${opaque}00, ${opaque})`, thumb: formatColor(color, "rgb"), disabled,
              onChange: (a: number) => set({ ...hsv, a: a / 100 }) }) : null,
          ] }),
        ] }),
        jsx(Row, { key: "fields", gap: 6, style: { align: "center", minHeight: TARGET }, children: [
          jsx(ToggleGroup, {
            key: "mode",
            id: `${id}-format`,
            "aria-label": "Colour format",
            type: "single",
            value: fields,
            disabled,
            items: [{ value: "hex", label: "HEX" }, { value: "rgb", label: "RGB" }, { value: "hsl", label: "HSL" }],
            onValueChange: (next: string | string[]) => { if (next) state.fields = next as ColorFormat; },
            style: { shrink: 0 },
          }),
          ...fieldRow,
        ] }),
      ],
    });
  };
}) as (props: ColorPickerProps) => VNode;
