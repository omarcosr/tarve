import { Icon, Input, Pressable, Row, Column, Text, component, expose, onCleanup, onMount, renderDirection, store, textField, theme, type ElementHandle, type RefProp, type Style } from "@tarve/core";
import { jsx, type Child } from "@tarve/core/jsx-runtime";
import type { FindProvider, FindQuery, FindStatus } from "./find";
import { Controllable, Handles, controlHeight } from "./state";

const c = theme.colors;

/** What a find bar's `ref` gets: for the app's own shortcuts (Ctrl+F, F3, Shift+F3). */
export interface FindBarHandle {
  /** Focuses the search field and selects its text. */
  focus(): void;
  next(): void;
  previous(): void;
  /** Searches again: the content changed. */
  search(): void;
}

export interface FindBarProps {
  /** The bar's node id; its parts are `${id}-query`, `${id}-replace`, `${id}-next`… */
  id: string;
  /** The host's search: a text view, a list, a document (`createTextFindProvider`, `createListFindProvider`). */
  provider: FindProvider;
  /** The search: controlled with `onQueryChange`, else kept inside from `defaultQuery`. */
  query?: FindQuery;
  defaultQuery?: Partial<FindQuery>;
  onQueryChange?: (query: FindQuery) => void;
  /** The replacement text: controlled with `onReplacementChange`, else kept inside. */
  replacement?: string;
  defaultReplacement?: string;
  onReplacementChange?: (replacement: string) => void;
  /** Whether the replace row shows (a provider with `replace` only): controlled with `onShowReplaceChange`, else kept inside. */
  showReplace?: boolean;
  defaultShowReplace?: boolean;
  onShowReplaceChange?: (show: boolean) => void;
  /** Bump on every change of the searched content (a version counter): the bar searches again. */
  revision?: number;
  /** Escape in a field, or the close button (shown only with it). */
  onClose?: () => void;
  /** Focus the search field (its text selected) when the bar appears. Default true. */
  autoFocus?: boolean;
  /** Its accessible name. Default `Find`. */
  label?: string;
  ref?: RefProp<FindBarHandle>;
  style?: Style;
}

const sameQuery = (a: FindQuery, b: FindQuery) => a.text === b.text && a.caseSensitive === b.caseSensitive && a.wholeWord === b.wholeWord && a.regex === b.regex;

function statusText(text: string, status: { count: number; active: number; error: string }): string {
  if (status.error) return status.error;
  if (!text) return "";
  if (status.count === 0) return "No results";
  return `${status.active + 1} of ${status.count}`;
}

/**
 * Find and replace over a host's content: a search field with the match count ("3 of 12", read
 * politely by screen readers), next and previous (Enter, Shift+Enter, the buttons), case, whole
 * word and regular expression toggles, and a replace row (Enter replaces the current match,
 * Ctrl+Enter all of them) when the provider can replace. Escape closes it.
 */
export const FindBar = component<FindBarProps>(initial => {
  const query = new Controllable<FindQuery>({ text: "", caseSensitive: false, wholeWord: false, regex: false, ...initial.defaultQuery });
  const replacement = new Controllable(initial.defaultReplacement ?? "");
  const showReplace = new Controllable(initial.defaultShowReplace ?? false);
  const status = store({ count: 0, active: -1, error: "", note: "" });
  const handles = new Handles();
  let props = initial;
  let searched: { query: FindQuery; revision: number | undefined; provider: FindProvider } | undefined;
  let sequence = 0;
  let scheduled = false;
  /** A replace's note ("Replaced 3 matches") outlives the search again its change of the content brings. */
  let keepNote = false;

  const current = () => query.get(props.query);
  const apply = (result: FindStatus, ticket: number, select: boolean) => {
    if (ticket !== sequence) return;
    status.count = result.count;
    status.active = result.count === 0 ? -1 : Math.min(Math.max(result.active ?? 0, 0), result.count - 1);
    status.error = result.error ?? "";
    if (select && status.active >= 0) props.provider.select(status.active, current());
  };
  /** Runs a provider call; what it throws, at once or later, is its answer's error. */
  const settle = (run: () => FindStatus | Promise<FindStatus>, select: boolean) => {
    const ticket = ++sequence;
    const failed = (error: unknown) => apply({ count: 0, error: error instanceof Error ? error.message : String(error) }, ticket, false);
    let result: FindStatus | Promise<FindStatus>;
    try {
      result = run();
    } catch (error) {
      failed(error);
      return;
    }
    if (result instanceof Promise) result.then(answer => apply(answer, ticket, select), failed);
    else apply(result, ticket, select);
  };
  const search = () => {
    scheduled = false;
    const now = current();
    const again = searched !== undefined && sameQuery(searched.query, now) && searched.provider === props.provider;
    searched = { query: now, revision: props.revision, provider: props.provider };
    if (!(keepNote && again)) status.note = "";
    keepNote = false;
    if (!now.text) {
      sequence++;
      status.count = 0;
      status.active = -1;
      status.error = "";
      props.provider.clear?.();
      return;
    }
    settle(() => props.provider.find(now), true);
  };
  /** Searches after this render when the query, the content or the provider changed. */
  const searchIfChanged = () => {
    const now = current();
    if (searched && sameQuery(searched.query, now) && searched.revision === props.revision && searched.provider === props.provider) return;
    if (scheduled) return;
    scheduled = true;
    queueMicrotask(search);
  };
  const step = (by: 1 | -1) => {
    if (status.count === 0) return;
    status.active = (status.active + by + status.count) % status.count;
    status.note = "";
    keepNote = false;
    props.provider.select(status.active, current());
  };
  const setQuery = (next: Partial<FindQuery>) => {
    const value = { ...current(), ...next };
    query.set(props.query, value);
    props.onQueryChange?.(value);
  };
  const replaceOne = () => {
    const replace = props.provider.replace;
    if (!replace || status.active < 0) return;
    const text = replacement.get(props.replacement);
    status.note = "Replaced 1 match";
    keepNote = true;
    settle(() => replace.call(props.provider, status.active, text, current()), true);
    searched = { query: current(), revision: props.revision, provider: props.provider };
  };
  const replaceAll = () => {
    const all = props.provider.replaceAll;
    if (!all || status.count === 0) return;
    const count = status.count;
    status.note = `Replaced ${count} ${count === 1 ? "match" : "matches"}`;
    keepNote = true;
    settle(() => all.call(props.provider, replacement.get(props.replacement), current()), false);
    searched = { query: current(), revision: props.revision, provider: props.provider };
  };
  const focusQuery = () => {
    handles.focus("query");
    const field = handles.get("query");
    if (field) textField(field.id).select();
  };
  expose(initial.ref, { focus: focusQuery, next: () => step(1), previous: () => step(-1), search });
  onMount(() => { if (props.autoFocus !== false) focusQuery(); });
  onCleanup(() => {
    sequence++;
    props.provider.clear?.();
  });

  return next => {
    props = next;
    searchIfChanged();
    const { id } = props;
    const now = current();
    const label = props.label ?? "Find";
    const canReplace = props.provider.replace !== undefined;
    const replacing = canReplace && showReplace.get(props.showReplace);
    const rtl = renderDirection(props.style?.textDirection) === "rtl";
    const statusId = `${id}-status`;
    const message = status.note || statusText(now.text, status);
    const icon = (child: Child, buttonLabel: string, buttonId: string, onClick: () => void, extra: Record<string, unknown> = {}) => jsx(Pressable, {
      id: buttonId,
      control: { role: "button", label: buttonLabel },
      onClick,
      ...extra,
      style: {
        ...controlHeight("sm"),
        align: "center",
        justify: "center",
        padding: { left: 4, right: 4 },
        radius: theme.radius.sm,
        background: extra["aria-pressed"] === true ? c.secondaryActive : "#00000000",
        foreground: c.foreground,
        hover: { background: c.muted },
        disabled: { foreground: c.disabledForeground },
      },
      children: child,
    });
    const glyph = (text: string) => jsx(Text, { size: 12, weight: 600, style: { fontFamily: "monospace" }, children: text });
    const toggle = (key: "caseSensitive" | "wholeWord" | "regex", text: string, toggleLabel: string) =>
      icon(glyph(text), toggleLabel, `${id}-${key}`, () => setQuery({ [key]: !now[key] }), { "aria-pressed": now[key] });
    const field = (fieldId: string, value: string, fieldLabel: string, placeholder: string, onChange: (value: string) => void, onKeyDown: (key: string) => void, ref?: (handle: ElementHandle | null) => void) => jsx(Input, {
      id: fieldId,
      ...(ref ? { ref } : {}),
      type: "search",
      value,
      placeholder,
      "aria-label": fieldLabel,
      "aria-describedby": statusId,
      enterKeyHint: "search",
      onChange,
      onKeyDown,
      onEscape: () => props.onClose?.(),
      style: { flex: 1, minWidth: 80, height: 30, pointerCoarse: { height: 44 }, fontSize: 13 },
    });
    const findRow = jsx(Row, {
      gap: 2,
      children: [
        canReplace
          ? icon(jsx(Icon, { name: replacing ? "chevron-down" : rtl ? "chevron-left" : "chevron-right", size: 14 }), "Toggle replace", `${id}-toggle-replace`, () => {
              const value = !replacing;
              showReplace.set(props.showReplace, value);
              props.onShowReplaceChange?.(value);
            }, { "aria-expanded": replacing, "aria-controls": `${id}-replace` })
          : null,
        field(`${id}-query`, now.text, label, label, text => setQuery({ text }), key => {
          if (key === "Enter") step(1);
          else if (key === "ShiftEnter") step(-1);
        }, handles.ref("query")),
        toggle("caseSensitive", "Aa", "Match case"),
        toggle("wholeWord", "ab", "Match whole word"),
        toggle("regex", ".*", "Use regular expression"),
        jsx(Text, {
          id: statusId,
          role: status.error ? "alert" : "status",
          "aria-live": "polite",
          size: 12,
          color: status.error || (now.text && status.count === 0) ? c.destructiveText : c.mutedForeground,
          style: { minWidth: 72, textAlign: "center", padding: { left: 4, right: 4 } },
          children: message,
        }),
        icon(jsx(Icon, { name: "chevron-up", size: 14 }), "Previous match", `${id}-previous`, () => step(-1), { disabled: status.count === 0, "aria-keyshortcuts": "Shift+Enter" }),
        icon(jsx(Icon, { name: "chevron-down", size: 14 }), "Next match", `${id}-next`, () => step(1), { disabled: status.count === 0, "aria-keyshortcuts": "Enter" }),
        props.onClose ? icon(jsx(Icon, { name: "x", size: 14 }), "Close", `${id}-close`, () => props.onClose?.(), { "aria-keyshortcuts": "Escape" }) : null,
      ],
    });
    const button = (buttonId: string, text: string, onClick: () => void, disabled: boolean) => jsx(Pressable, {
      id: buttonId,
      disabled,
      control: { role: "button", label: text },
      onClick,
      style: { ...controlHeight("sm"), align: "center", justify: "center", padding: { left: 8, right: 8 }, radius: theme.radius.sm, background: c.secondary, foreground: c.secondaryForeground, hover: { background: c.secondaryHover }, disabled: { foreground: c.disabledForeground } },
      children: jsx(Text, { size: 12, children: text }),
    });
    const replaceRow = replacing
      ? jsx(Row, {
          gap: 2,
          // Its field lines up with the search field, past the toggle at the inline start.
          style: { paddingInlineStart: 28, pointerCoarse: { paddingInlineStart: 48 } },
          children: [
            field(`${id}-replace`, replacement.get(props.replacement), "Replace", "Replace", text => {
              replacement.set(props.replacement, text);
              props.onReplacementChange?.(text);
              // The user moved on: the last replace's note goes, as a new query or step drops it.
              status.note = "";
              keepNote = false;
            }, key => {
              if (key === "Enter") replaceOne();
              else if (key === "ModEnter") replaceAll();
            }),
            button(`${id}-replace-one`, "Replace", replaceOne, status.active < 0),
            button(`${id}-replace-all`, "Replace all", replaceAll, status.count === 0),
          ],
        })
      : null;
    return jsx(Column, {
      id,
      role: "search",
      "aria-label": label,
      gap: 4,
      style: {
        padding: 4,
        radius: theme.radius.md,
        background: c.card,
        borderWidth: 1,
        borderColor: c.border,
        boxShadow: { y: 4, blur: 12, color: "#0f172a1f" },
        ...props.style,
      },
      children: [findRow, replaceRow],
    });
  };
});
