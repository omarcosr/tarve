import { Button, Calendar, Column, Icon, Row, Text, View, component, createRef, store, theme, type CalendarWeekStartsOn, type Style, type VNode } from "@tarve/core";
import { jsx } from "@tarve/core/jsx-runtime";
import { formatLocaleDate } from "./locale";
import { LiveRegion, TOUCH_TARGET, controlled } from "./shared";

const c = theme.colors;

/** Two dates, `YYYY-MM-DD`, start ≤ end. */
export interface DateRange { start: string; end: string }

export interface DateRangePickerProps {
  /** The picker's node id; the button is `${id}-trigger`, the calendar `${id}-calendar` (its days `${id}-calendar-day-<date>`). */
  id: string;
  /** Controlled: the range, or null for none. */
  value?: DateRange | null;
  defaultValue?: DateRange | null;
  /** Controlled: whether the calendar is open. */
  open?: boolean;
  /** Controlled: the month shown, `YYYY-MM`. */
  month?: string;
  min?: string;
  max?: string;
  weekStartsOn?: CalendarWeekStartsOn;
  isDateDisabled?: (date: string) => boolean;
  /** BCP 47 tag the dates are written in; the runtime's default without it. */
  locale?: string;
  label?: string;
  placeholder?: string;
  disabled?: boolean;
  onValueChange?: (range: DateRange) => void;
  onOpenChange?: (open: boolean) => void;
  onMonthChange?: (month: string) => void;
  style?: Style;
}

interface PickerState { own: DateRange | null; open: boolean; month: string | undefined; pending: string | undefined; focusIn: boolean; message: string }

function today(): string {
  const now = new Date();
  return `${String(now.getFullYear()).padStart(4, "0")}-${String(now.getMonth() + 1).padStart(2, "0")}-${String(now.getDate()).padStart(2, "0")}`;
}

/**
 * A button that opens the core `Calendar` in a dialog: the first date picked starts the range, the
 * second ends it (either way round) and closes the dialog. Focus goes to the range's start as it
 * opens and back to the button as it closes; Escape or a press outside closes it. What to pick next
 * is announced.
 */
export const DateRangePicker = component<DateRangePickerProps>(initial => {
  const state = store<PickerState>({ own: initial.defaultValue ?? null, open: false, month: undefined, pending: undefined, focusIn: false, message: "" });
  const trigger = createRef();
  return props => {
    const { id, min, max, weekStartsOn, isDateDisabled, locale, label = "Date range", placeholder = "Pick a date range", disabled,
      onValueChange, onOpenChange, onMonthChange, style } = props;
    const value = controlled(props.value, state.own);
    const open = controlled(props.open, state.open) && !disabled;
    const month = controlled(props.month, state.month ?? (value?.start ?? today()).slice(0, 7));
    const text = value ? `${formatLocaleDate(value.start, locale)} – ${formatLocaleDate(value.end, locale)}` : placeholder;

    const setOpen = (next: boolean) => {
      if (next === open) return;
      state.open = next;
      state.pending = undefined;
      state.focusIn = next;
      state.message = next ? "Choose the start date" : "";
      if (!next) {
        state.month = undefined;
        trigger.current?.focus();
      }
      onOpenChange?.(next);
    };
    const setMonth = (next: string) => {
      state.focusIn = false;
      state.month = next;
      onMonthChange?.(next);
    };
    const pick = (date: string) => {
      state.focusIn = false;
      if (state.pending === undefined) {
        state.pending = date;
        state.message = `Start ${formatLocaleDate(date, locale)}. Choose the end date`;
        return;
      }
      const range = date < state.pending ? { start: date, end: state.pending } : { start: state.pending, end: date };
      state.own = range;
      onValueChange?.(range);
      setOpen(false);
      state.message = `${formatLocaleDate(range.start, locale)} to ${formatLocaleDate(range.end, locale)} selected`;
    };
    const shown = state.pending !== undefined ? { start: state.pending, end: state.pending } : value;

    return jsx(View, {
      style: { position: "relative", width: 280, zIndex: open ? 1000 : 0, ...style },
      children: [
        jsx(Button, {
          id: `${id}-trigger`,
          ref: trigger,
          variant: "outline",
          disabled,
          "aria-label": value ? `${label}: ${text}` : label,
          aria: { hasPopup: "dialog", expanded: open, controls: open ? [`${id}-dialog`] : undefined },
          onClick: () => setOpen(!open),
          style: { width: "100%", justify: "between", pointerCoarse: { height: TOUCH_TARGET } },
          children: jsx(Row, { gap: 8, style: { flex: 1, justify: "between" }, children: [
            jsx(Text, { size: 14, color: value ? c.foreground : c.placeholder, children: text }),
            jsx(Icon, { name: "chevron-down", size: 14, color: c.mutedForeground }),
          ] }),
        }),
        open ? jsx(Column, {
          id: `${id}-dialog`,
          portal: true,
          role: "dialog",
          "aria-label": label,
          dismissOnOutside: true,
          onOutsideClick: () => setOpen(false),
          onEscape: () => setOpen(false),
          style: { position: "absolute", top: "100%", insetInlineStart: 0, margin: { top: 4 }, zIndex: 1001, pointerEvents: "block",
            boxShadow: { y: 4, blur: 12, color: "#0000001f" }, radius: theme.radius.md, positionTryFallbacks: "flip-block" },
          children: jsx(Calendar, {
            id: `${id}-calendar`,
            month,
            min,
            max,
            weekStartsOn,
            isDateDisabled,
            rangeStart: shown?.start,
            rangeEnd: shown?.end,
            autoFocus: state.focusIn,
            onValueChange: pick,
            onMonthChange: setMonth,
          }),
        }) : null,
        LiveRegion({ id: `${id}-status`, message: state.message }),
      ],
    });
  };
}) as (props: DateRangePickerProps) => VNode;
