import { Column, Input, Pressable, Scroll, Text, View, component, createRef, store, theme, type Child, type Ref, type Style, type VNode } from "@tarve/core";
import { jsx } from "@tarve/core/jsx-runtime";
import { LiveRegion, TOUCH_TARGET, controlled } from "./shared";

const c = theme.colors;
const LIST_MAX_HEIGHT = 240;

export interface AutocompleteOption {
  value: string;
  label: string;
  /** A second, quieter line. */
  description?: string;
  disabled?: boolean;
}

/** Suggestions for the text typed: the options themselves, or a promise of them. */
export type AutocompleteLoader = (query: string, signal: AbortSignal) => readonly AutocompleteOption[] | Promise<readonly AutocompleteOption[]>;

export interface AutocompleteProps {
  /** The field's node id; the list is `${id}-listbox`, its options `${id}-option-<index>`. */
  id: string;
  /** Controlled: the text in the field. */
  value?: string;
  /** Uncontrolled: the first text. */
  defaultValue?: string;
  /** Fixed suggestions, filtered by `filter` as the text changes. */
  options?: readonly AutocompleteOption[];
  /** Suggestions loaded for each text (`options` is ignored): an older request is aborted when the text changes. */
  loadOptions?: AutocompleteLoader;
  /** Which `options` the text matches (default: the label holds it, ignoring case). */
  filter?: (option: AutocompleteOption, query: string) => boolean;
  /** Shows the suggestions as the field takes focus, before anything is typed. */
  openOnFocus?: boolean;
  label?: string;
  placeholder?: string;
  emptyText?: string;
  loadingText?: string;
  disabled?: boolean;
  onValueChange?: (text: string) => void;
  /** An option chosen (Enter, a press): the field takes its label. */
  onSelect?: (option: AutocompleteOption) => void;
  style?: Style;
}

interface AutocompleteState {
  own: string;
  open: boolean;
  active: number;
  loaded: readonly AutocompleteOption[];
  loading: boolean;
  /** The text the loaded options are for. */
  loadedFor: string | undefined;
}

const contains = (option: AutocompleteOption, query: string) => option.label.toLocaleLowerCase().includes(query.trim().toLocaleLowerCase());

/** The label with the first stretch matching `query` in bold. */
function highlighted(label: string, query: string, color: string): Child {
  const needle = query.trim().toLocaleLowerCase();
  const at = needle ? label.toLocaleLowerCase().indexOf(needle) : -1;
  if (at < 0) return jsx(Text, { size: 14, color, children: label });
  return jsx(Text, { size: 14, color, children: [
    label.slice(0, at),
    jsx(Text, { weight: 700, children: label.slice(at, at + needle.length) }),
    label.slice(at + needle.length),
  ] });
}

/**
 * A text field with a list of suggestions (WAI-ARIA combobox with list autocomplete): typing
 * filters or loads them (while newer ones load, the ones shown cannot be chosen), Arrow Down/Up
 * move through them while focus stays in the field (its active descendant), Enter chooses one,
 * Escape closes the list (or, closed, clears the text), and so does focus leaving the field. The
 * part of each suggestion that matches is bold, and how many there are is announced.
 */
export const Autocomplete = component<AutocompleteProps>(initial => {
  const state = store<AutocompleteState>({ own: initial.defaultValue ?? "", open: false, active: -1, loaded: [], loading: false, loadedFor: undefined });
  const field = createRef();
  const rows = new Map<number, Ref>();
  const rowRef = (index: number) => {
    let ref = rows.get(index);
    if (!ref) rows.set(index, ref = createRef());
    return ref;
  };
  let request: AbortController | undefined;

  const load = (loader: AutocompleteLoader, query: string) => {
    request?.abort();
    const controller = request = new AbortController();
    const result = loader(query, controller.signal);
    if (!(result instanceof Promise)) {
      Object.assign(state, { loaded: result, loading: false, loadedFor: query, active: -1 });
      return;
    }
    // Until the answer comes, what is shown is for an older text: none of it can be chosen.
    Object.assign(state, { loading: true, active: -1 });
    result.then(options => {
      if (controller.signal.aborted) return;
      Object.assign(state, { loaded: options, loading: false, loadedFor: query, active: -1 });
    }, () => {
      if (!controller.signal.aborted) Object.assign(state, { loaded: [], loading: false, loadedFor: query });
    });
  };

  return props => {
    const { id, options = [], loadOptions, filter = contains, openOnFocus, label, placeholder, emptyText = "No results", loadingText = "Loading…",
      disabled, onValueChange, onSelect, style } = props;
    const text = controlled(props.value, state.own);
    const results = loadOptions ? state.loaded : options.filter(option => filter(option, text));
    const open = state.open && !disabled;
    const stale = loadOptions !== undefined && state.loading;
    const active = !stale && state.active < results.length ? state.active : -1;
    const optionId = (index: number) => `${id}-option-${index}`;

    const setOpen = (next: boolean) => {
      state.open = next;
      if (!next) state.active = -1;
      else if (loadOptions && state.loadedFor !== text) load(loadOptions, text);
    };
    const move = (from: number, delta: 1 | -1) => {
      if (stale) return;
      for (let step = 1; step <= results.length; step++) {
        const index = (((from + delta * step) % results.length) + results.length) % results.length;
        if (!results[index]!.disabled) {
          state.active = index;
          rowRef(index).current?.scrollIntoView({ block: "nearest" });
          return;
        }
      }
    };
    const setText = (next: string) => {
      state.own = next;
      onValueChange?.(next);
    };
    const choose = (index: number) => {
      const option = results[index];
      if (!option || option.disabled || stale) return;
      setText(option.label);
      state.open = false;
      state.active = -1;
      onSelect?.(option);
      field.current?.focus();
    };
    const status = !open ? "" : state.loading ? loadingText
      : results.length === 0 ? emptyText
      : `${results.length} ${results.length === 1 ? "suggestion" : "suggestions"}`;

    return jsx(View, {
      style: { position: "relative", width: 280, zIndex: open ? 1000 : 0, ...style },
      children: [
        jsx(Input, {
          id,
          ref: field,
          value: text,
          placeholder,
          disabled,
          role: "combobox",
          "aria-label": label,
          aria: {
            expanded: open,
            hasPopup: "listbox",
            controls: open ? [`${id}-listbox`] : undefined,
            activeDescendant: open && active >= 0 ? optionId(active) : undefined,
          },
          autoCorrect: false,
          onChange: (next: string) => {
            setText(next);
            state.active = -1;
            state.open = true;
            if (loadOptions) load(loadOptions, next);
          },
          onFocus: () => { if (openOnFocus) setOpen(true); },
          onBlur: () => setOpen(false),
          onEscape: () => {
            if (open) setOpen(false);
            else if (text !== "") setText("");
          },
          onKeyDown: (key: string) => {
            if (disabled) return;
            if (key === "ArrowDown" || key === "ArrowUp") {
              if (!open) { setOpen(true); if (!loadOptions) move(key === "ArrowDown" ? -1 : 0, key === "ArrowDown" ? 1 : -1); }
              else if (results.length > 0) move(active < 0 && key === "ArrowUp" ? 0 : active, key === "ArrowDown" ? 1 : -1);
            } else if (key === "Enter" && open && active >= 0) {
              choose(active);
            }
          },
          style: { width: "100%", pointerCoarse: { height: TOUCH_TARGET } },
        }),
        // No light dismiss: a press on the field keeps the list, one anywhere else takes focus
        // from the field, which closes it.
        open ? jsx(Column, {
          id: `${id}-listbox`,
          portal: true,
          // A press on the list leaves focus in the field.
          keepFocus: true,
          role: "listbox",
          "aria-label": label,
          aria: { busy: stale },
          style: { position: "absolute", top: "100%", insetInlineStart: 0, width: "100%", margin: { top: 4 }, padding: 4, zIndex: 1001,
            background: c.card, borderWidth: 1, borderColor: c.border, radius: theme.radius.md, pointerEvents: "block",
            boxShadow: { y: 4, blur: 12, color: "#0000001f" }, positionTryFallbacks: "flip-block" },
          children: results.length === 0
            ? jsx(Text, { id: `${id}-empty`, size: 13, color: c.mutedForeground, style: { padding: 8 }, children: state.loading ? loadingText : emptyText })
            : jsx(Scroll, {
              id: `${id}-results`,
              gap: 2,
              style: { maxHeight: LIST_MAX_HEIGHT },
              children: results.map((option, index) => jsx(Pressable, {
                key: option.value,
                id: optionId(index),
                ref: rowRef(index),
                focusable: false,
                disabled: option.disabled || stale,
                role: "option",
                "aria-label": option.label,
                aria: { selected: index === active, posInSet: index + 1, setSize: results.length },
                onClick: () => choose(index),
                onHover: (hovered: boolean) => { if (hovered && !option.disabled && !stale) state.active = index; },
                style: { minHeight: 34, padding: { left: 8, right: 8, top: 4, bottom: 4 }, justify: "center", radius: theme.radius.sm,
                  background: index === active ? c.muted : "#00000000", pointerCoarse: { minHeight: TOUCH_TARGET } },
                children: [
                  highlighted(option.label, text, option.disabled || stale ? c.disabledForeground : c.foreground),
                  option.description ? jsx(Text, { size: 12, color: c.mutedForeground, children: option.description }) : null,
                ],
              })),
            }),
        }) : null,
        LiveRegion({ id: `${id}-status`, message: status }),
      ],
    });
  };
}) as (props: AutocompleteProps) => VNode;
