import { Input, Row, Text, View, component, createRef, store, theme, type Ref, type Style, type TypeAheadEvent, type VNode } from "@tarve/core";
import { jsx } from "@tarve/core/jsx-runtime";
import { asciiDigits, dayPeriods, localeHourCycle, type HourCycle } from "./locale";
import { FOCUS_RING, RANGE_ACTIONS, TOUCH_TARGET, controlled, rangeAction } from "./shared";

const c = theme.colors;

type Segment = "hour" | "minute" | "second";

export interface TimeInputProps {
  /** The group's node id; the fields are `${id}-hour`, `${id}-minute`, `${id}-second` and `${id}-period`. */
  id: string;
  /** Controlled: `HH:mm` (or `HH:mm:ss` with `seconds`) on a 24-hour clock, or "" for none. */
  value?: string;
  defaultValue?: string;
  /** The clock shown; the locale's without it. */
  hourCycle?: HourCycle;
  /** BCP 47 tag whose clock (12 or 24 hours) and AM/PM names are used; the runtime's default without it. */
  locale?: string;
  seconds?: boolean;
  /** Minutes Arrow Up/Down move by (default 1). */
  minuteStep?: number;
  label?: string;
  disabled?: boolean;
  /** Each complete time typed or stepped, and "" once a part is cleared. */
  onValueChange?: (value: string) => void;
  style?: Style;
}

interface Parts { hour?: number; minute?: number; second?: number }
interface TimeState { own: string; drafts: Partial<Record<Segment, string>>; pm: boolean; partial: Parts }

function parseTime(value: string): Parts {
  const match = /^(\d{1,2}):(\d{2})(?::(\d{2}))?$/.exec(value);
  if (!match) return {};
  const hour = Number(match[1]), minute = Number(match[2]), second = match[3] === undefined ? 0 : Number(match[3]);
  if (hour > 23 || minute > 59 || second > 59) return {};
  return { hour, minute, second };
}

const pad = (value: number) => String(value).padStart(2, "0");

/** What an edit put into `before` to make `after`, wherever the caret was. */
function inserted(before: string, after: string): string {
  let start = 0;
  while (start < before.length && before[start] === after[start]) start++;
  let end = 0;
  while (end < before.length - start && before[before.length - 1 - end] === after[after.length - 1 - end]) end++;
  return after.slice(start, after.length - end);
}

/**
 * A time as separate hour, minute (and second) fields, each a WAI-ARIA spin button: typed (the
 * next field takes over once one is full), or stepped by Arrow Up/Down, wrapping round. The clock
 * is the locale's, 12-hour with an AM/PM spin button (Arrow Up/Down, or its first letter typed) or
 * 24-hour.
 */
export const TimeInput = component<TimeInputProps>(initial => {
  const state = store<TimeState>({ own: initial.defaultValue ?? "", drafts: {}, pm: false, partial: {} });
  const refs: Record<Segment | "period", Ref> = { hour: createRef(), minute: createRef(), second: createRef(), period: createRef() };
  return props => {
    const { id, locale, seconds = false, minuteStep = 1, label = "Time", disabled, onValueChange, style } = props;
    const cycle = props.hourCycle ?? localeHourCycle(locale);
    const twelve = cycle === "h12";
    const value = controlled(props.value, state.own);
    // An incomplete time is "": its parts typed so far are the picker's own.
    const parts = value === "" ? state.partial : parseTime(value);
    const pm = parts.hour === undefined ? state.pm : parts.hour >= 12;
    const order: (Segment | "period")[] = ["hour", "minute", ...(seconds ? ["second" as const] : []), ...(twelve ? ["period" as const] : [])];

    const emit = (next: Parts) => {
      const complete = next.hour !== undefined && next.minute !== undefined && (!seconds || next.second !== undefined);
      state.partial = complete ? {} : next;
      const text = complete ? `${pad(next.hour!)}:${pad(next.minute!)}${seconds ? `:${pad(next.second ?? 0)}` : ""}` : "";
      if (text === value) return;
      state.own = text;
      onValueChange?.(text);
    };
    /** The hour shown on the clock for a 24-hour one, and back. */
    const shownHour = (hour: number) => twelve ? hour % 12 || 12 : hour;
    const fromShown = (hour: number, afternoon: boolean) => twelve ? (hour % 12) + (afternoon ? 12 : 0) : hour;
    const range: Record<Segment, [number, number]> = { hour: twelve ? [1, 12] : [0, 23], minute: [0, 59], second: [0, 59] };
    const shown = (segment: Segment) => {
      const raw = parts[segment];
      return raw === undefined ? undefined : segment === "hour" ? shownHour(raw) : raw;
    };
    const next = (segment: Segment | "period") => order[order.indexOf(segment) + 1];
    const setSegment = (segment: Segment, number: number | undefined) => {
      const updated: Parts = { ...parts };
      if (number === undefined) delete updated[segment];
      else updated[segment] = segment === "hour" ? fromShown(number, pm) : number;
      emit(updated);
    };
    const commit = (segment: Segment) => {
      const draft = state.drafts[segment];
      if (draft === undefined) return;
      state.drafts = { ...state.drafts, [segment]: undefined };
      if (draft === "") return setSegment(segment, undefined);
      const number = Number(draft);
      const [low, high] = range[segment];
      if (number >= low && number <= high) setSegment(segment, number);
    };
    const step = (segment: Segment, delta: number) => {
      const [low, high] = range[segment];
      const span = high - low + 1;
      const current = shown(segment);
      const by = segment === "minute" ? minuteStep : 1;
      const target = current === undefined ? (delta > 0 ? low : high) : low + ((((current - low + delta * by) % span) + span) % span);
      state.drafts = { ...state.drafts, [segment]: undefined };
      setSegment(segment, target);
    };
    const setPeriod = (afternoon: boolean) => {
      state.pm = afternoon;
      if (parts.hour !== undefined && afternoon !== pm) emit({ ...parts, hour: (parts.hour + 12) % 24 });
    };

    const field = (segment: Segment, name: string) => {
      const [low, high] = range[segment];
      const now = shown(segment);
      return jsx(Input, {
        key: segment,
        id: `${id}-${segment}`,
        ref: refs[segment],
        value: state.drafts[segment] ?? (now === undefined ? "" : pad(now)),
        placeholder: "––",
        disabled,
        role: "spinbutton",
        "aria-label": name,
        aria: { valueNow: now, valueMin: low, valueMax: high, valueText: now === undefined ? "Empty" : pad(now) },
        inputMode: "numeric",
        onChange: (text: string) => {
          const draft = state.drafts[segment];
          const before = draft ?? (now === undefined ? "" : pad(now));
          // As in a native time field, the first digits typed into a segment replace the ones
          // it shows, wherever the caret is; a draft goes on from there.
          const typed = draft === undefined && text.length > before.length ? inserted(before, text) : text;
          const digits = asciiDigits(typed, locale).replace(/\D/g, "").slice(0, 2);
          if (digits === "" && typed !== text) return;
          state.drafts = { ...state.drafts, [segment]: digits };
          // Full: two digits, or one no second digit can follow (7 hours, 6 tens of minutes).
          const full = digits.length >= 2 || (digits.length === 1 && Number(digits) * 10 > high);
          if (full) {
            commit(segment);
            const following = next(segment);
            if (following) refs[following].current?.focus();
          }
        },
        onBlur: () => commit(segment),
        onSubmit: () => commit(segment),
        onKeyDown: (key: string) => {
          if (key === "ArrowUp") step(segment, 1);
          else if (key === "ArrowDown") step(segment, -1);
        },
        style: { width: 36, height: "100%", padding: { left: 2, right: 2 }, borderWidth: 0, background: "#00000000", textAlign: "center",
          radius: 4, focus: { outlineWidth: 0, background: c.selection }, focusVisible: { outlineWidth: 0 },
          pointerCoarse: { width: TOUCH_TARGET } },
      });
    };
    const colon = (key: string) => jsx(Text, { key, "aria-hidden": "true", color: c.mutedForeground, children: ":" });
    const [am, pmName] = dayPeriods(locale);

    return jsx(Row, {
      id,
      role: "group",
      "aria-label": label,
      disabled,
      style: { height: 38, padding: { left: 8, right: 8 }, align: "center", alignSelf: "start", radius: theme.radius.sm, borderWidth: 1,
        borderColor: c.border, background: disabled ? c.disabled : c.input, focusWithin: { borderColor: c.ring },
        // Hours before minutes, whatever the text direction around it.
        textDirection: "ltr", pointerCoarse: { height: TOUCH_TARGET }, ...style },
      children: [
        field("hour", "Hours"),
        colon("colon-1"),
        field("minute", "Minutes"),
        ...(seconds ? [colon("colon-2"), field("second", "Seconds")] : []),
        twelve ? jsx(View, {
          key: "period",
          id: `${id}-period`,
          ref: refs.period,
          focusable: !disabled,
          role: "spinbutton",
          "aria-label": "AM/PM",
          aria: { valueNow: pm ? 1 : 0, valueMin: 0, valueMax: 1, valueText: pm ? pmName : am, actions: disabled ? undefined : RANGE_ACTIONS },
          onAccessibleAction: rangeAction(by => setPeriod(by > 0), value => setPeriod(value >= 1)),
          onKeyDown: (key: string) => {
            if (key === "ArrowUp" || key === "ArrowDown") setPeriod(!pm);
          },
          onTypeAhead: ({ query }: TypeAheadEvent) => {
            const letter = query.slice(-1).toLocaleLowerCase();
            if (am.toLocaleLowerCase().startsWith(letter)) setPeriod(false);
            else if (pmName.toLocaleLowerCase().startsWith(letter)) setPeriod(true);
          },
          onPointerDown: () => { if (!disabled) setPeriod(!pm); },
          style: { height: 28, margin: { left: 6 }, padding: { left: 6, right: 6 }, align: "center", justify: "center", radius: 4,
            focus: { background: c.selection }, pointerCoarse: { height: 36, minWidth: TOUCH_TARGET }, ...FOCUS_RING },
          children: jsx(Text, { size: 14, children: pm ? pmName : am }),
        }) : null,
      ],
    });
  };
}) as (props: TimeInputProps) => VNode;
