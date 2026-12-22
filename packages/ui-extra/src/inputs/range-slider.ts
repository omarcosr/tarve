import { View, component, createRef, logicalArrow, renderDirection, store, theme, type ElementPointerEvent, type Style, type VNode } from "@tarve/core";
import { jsx } from "@tarve/core/jsx-runtime";
import { FOCUS_RING, RANGE_ACTIONS, TARGET, TOUCH_TARGET, clamp, controlled, decimals, exact, rangeAction, roundTo } from "./shared";

const c = theme.colors;

export type RangeValue = [start: number, end: number];

export interface RangeSliderProps {
  /** The group's node id; the thumbs are `${id}-start` and `${id}-end`. */
  id: string;
  /** Controlled: the two values, start ≤ end. */
  value?: readonly [number, number];
  /** Uncontrolled: where the thumbs start (`[min, max]` without it). */
  defaultValue?: readonly [number, number];
  min?: number;
  max?: number;
  step?: number;
  /** The least distance kept between the thumbs. */
  minDistance?: number;
  /** Names the group; the thumbs are "Minimum"/"Maximum" after it unless `thumbLabels` says. */
  label?: string;
  thumbLabels?: readonly [string, string];
  /** What screen readers read for a value (`aria-valuetext`): "€40". */
  formatValue?: (value: number) => string;
  disabled?: boolean;
  /** Each change: a key, a press or a drag step. */
  onValueChange?: (value: RangeValue) => void;
  /** A key's change, or the end of a press or drag. */
  onValueCommit?: (value: RangeValue) => void;
  style?: Style;
}

interface RangeState {
  own: RangeValue;
  width: number;
  dragging: 0 | 1 | undefined;
  /** Where a press on the two thumbs together came down, while the way it moves is not known. */
  tied: number | undefined;
}

/**
 * A slider with two thumbs (WAI-ARIA multi-thumb slider): each thumb is a `slider` bounded by the
 * other, stepped by the keyboard or by a screen reader's increment, decrement and set value.
 */
export const RangeSlider = component<RangeSliderProps>(initial => {
  const min = exact(initial.min ?? 0), max = exact(initial.max ?? 100);
  const state = store<RangeState>({ own: [...(initial.defaultValue ?? [min, max])] as RangeValue, width: 0, dragging: undefined, tied: undefined });
  const root = createRef();
  const thumbs = [createRef(), createRef()] as const;

  return props => {
    const { id, step = 1, minDistance = 0, label, formatValue, disabled, onValueChange, onValueCommit, style } = props;
    const min = exact(props.min ?? 0), max = exact(props.max ?? 100);
    if (![min, max, step, minDistance].every(Number.isFinite) || max <= min || step <= 0 || minDistance < 0) {
      throw new RangeError("RangeSlider requires finite values, max > min, step > 0 and minDistance ≥ 0");
    }
    const value = controlled(props.value as RangeValue | undefined, state.own);
    const start = clamp(value[0], min, max), end = clamp(value[1], start, max);
    const direction = renderDirection(style?.textDirection);
    const labels = props.thumbLabels ?? [label ? `${label} minimum` : "Minimum", label ? `${label} maximum` : "Maximum"];
    const big = Math.max(step, Math.round((max - min) / 10 / step) * step);
    const places = Math.max(decimals(step), decimals(min), decimals(max), decimals(minDistance));
    const gridPoint = (index: number) => roundTo(min + index * step, places);
    const tolerance = step * 1e-9;

    /** `next` on the step grid from `min`, within `[low, high]`: a bound off the grid gives the grid point inside it. */
    const onGrid = (next: number, low: number, high: number) => {
      let index = Math.round((next - min) / step);
      if (gridPoint(index) < low - tolerance) index = Math.ceil((low - min) / step - 1e-9);
      if (gridPoint(index) > high + tolerance) index = Math.floor((high - min) / step + 1e-9);
      const snapped = gridPoint(index);
      // No grid point between the bounds: the nearer bound.
      return snapped >= low - tolerance && snapped <= high + tolerance ? snapped : roundTo(clamp(next, low, high), places);
    };
    const set = (index: 0 | 1, next: number, commit: boolean) => {
      const bounded = index === 0
        ? onGrid(next, min, Math.max(min, end - minDistance))
        : onGrid(next, Math.min(max, start + minDistance), max);
      const pair: RangeValue = index === 0 ? [bounded, end] : [start, bounded];
      if (pair[0] !== start || pair[1] !== end) {
        state.own = pair;
        onValueChange?.(pair);
      }
      if (commit) onValueCommit?.(pair);
    };
    const accessibleAction = (index: 0 | 1, now: number) => rangeAction(by => set(index, now + by * step, true), value => set(index, value, true));
    const ratioOf = (value: number) => (value - min) / (max - min);
    const fromPointer = (x: number) => {
      const ratio = state.width > 0 ? clamp(x / state.width, 0, 1) : 0;
      return min + (direction === "rtl" ? 1 - ratio : ratio) * (max - min);
    };
    const grab = (index: 0 | 1, at: number) => {
      state.dragging = index;
      thumbs[index].current?.focus();
      set(index, at, false);
    };
    /** The nearer thumb; between two thumbs together, the one on the side pressed. */
    const nearer = (at: number): 0 | 1 => Math.abs(at - start) < Math.abs(at - end) ? 0 : Math.abs(at - start) > Math.abs(at - end) ? 1 : at < start ? 0 : 1;
    const press = (event: ElementPointerEvent) => {
      if (disabled || event.button !== 0) return;
      root.current?.capturePointer();
      const thumbX = (direction === "rtl" ? 1 - ratioOf(start) : ratioOf(start)) * state.width;
      if (start === end && Math.abs(event.x - thumbX) <= TOUCH_TARGET / 2) {
        // On the two thumbs together: the way the pointer moves picks the one it carries.
        state.tied = event.x;
        return;
      }
      grab(nearer(fromPointer(event.x)), fromPointer(event.x));
    };
    const move = ({ x }: { x: number }) => {
      if (state.tied !== undefined) {
        const from = fromPointer(state.tied), to = fromPointer(x);
        if (to === from) return;
        state.tied = undefined;
        grab(to < from ? 0 : 1, to);
      } else if (state.dragging !== undefined) {
        set(state.dragging, fromPointer(x), false);
      }
    };
    const release = () => {
      if (state.tied !== undefined) {
        // Released where it came down: the thumb on the side pressed, else the one that can move.
        const at = fromPointer(state.tied);
        state.tied = undefined;
        root.current?.releasePointer();
        const index: 0 | 1 = at !== start ? nearer(at) : end >= max ? 0 : 1;
        thumbs[index].current?.focus();
        set(index, at, true);
        return;
      }
      if (state.dragging === undefined) return;
      state.dragging = undefined;
      root.current?.releasePointer();
      onValueCommit?.([start, end]);
    };
    const cancel = () => {
      if (state.tied === undefined) return release();
      state.tied = undefined;
      root.current?.releasePointer();
    };
    const percent = (at: number) => `${((at - min) / (max - min)) * 100}%`;

    const thumb = (index: 0 | 1) => {
      const now = index === 0 ? start : end;
      return jsx(View, {
        key: index,
        style: { position: "absolute", top: 0, bottom: 0, insetInlineStart: percent(now), width: 0, align: "center", justify: "center",
          zIndex: state.dragging === index ? 2 : 1 },
        children: jsx(View, {
          id: `${id}-${index === 0 ? "start" : "end"}`,
          ref: thumbs[index],
          role: "slider",
          focusable: !disabled,
          "aria-label": labels[index],
          aria: { valueNow: now, valueMin: index === 0 ? min : start, valueMax: index === 0 ? end : max,
            valueText: formatValue?.(now), orientation: "horizontal", disabled: disabled === true, actions: disabled ? undefined : RANGE_ACTIONS },
          onAccessibleAction: accessibleAction(index, now),
          onKeyDown: (key: string) => {
            if (disabled) return;
            switch (logicalArrow(key, direction)) {
              case "ArrowRight": case "ArrowUp": set(index, now + step, true); break;
              case "ArrowLeft": case "ArrowDown": set(index, now - step, true); break;
              case "PageUp": set(index, now + big, true); break;
              case "PageDown": set(index, now - big, true); break;
              case "Home": set(index, index === 0 ? min : start + minDistance, true); break;
              case "End": set(index, index === 0 ? end - minDistance : max, true); break;
            }
          },
          style: {
            width: TARGET, height: TARGET, shrink: 0, align: "center", justify: "center", radius: TARGET / 2,
            pointerCoarse: { width: TOUCH_TARGET, height: TOUCH_TARGET, radius: TOUCH_TARGET / 2 },
            ...FOCUS_RING,
          },
          children: jsx(View, {
            style: { width: 18, height: 18, radius: 9, borderWidth: 2, borderColor: disabled ? c.disabledForeground : c.primary,
              background: c.sliderThumb, boxShadow: { y: 1, blur: 3, color: "#00000033" },
              pointerCoarse: { width: 24, height: 24, radius: 12 } },
          }),
        }),
      });
    };

    return jsx(View, {
      id,
      ref: root,
      role: "group",
      "aria-label": label,
      disabled,
      onSize: ({ width }: { width: number }) => { state.width = width; },
      onPointerDown: press,
      onPointerMove: move,
      onPointerUp: release,
      onPointerCancel: cancel,
      style: { position: "relative", width: 240, height: TARGET + 4, shrink: 0, justify: "center",
        pointerCoarse: { height: TOUCH_TARGET }, ...style },
      children: [
        jsx(View, { key: "track", style: { position: "absolute", left: 0, right: 0, height: 4, radius: 2,
          background: disabled ? c.disabled : c.secondary } }),
        jsx(View, { key: "fill", id: `${id}-range`, style: { position: "absolute", insetInlineStart: percent(start), width: percent(min + end - start), height: 4,
          radius: 2, background: disabled ? c.disabledForeground : c.primary } }),
        thumb(0),
        thumb(1),
      ],
    });
  };
}) as (props: RangeSliderProps) => VNode;
