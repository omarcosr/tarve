import { Column, Pressable, Row, Text, View, component, onCleanup, store, theme, type Style } from "@tarve/core";
import { jsx } from "@tarve/core/jsx-runtime";
import {
  chosenShortcut, formatShortcut, isBareShortcut, isFunctionKey, listenForShortcut, modifierNames, readChord, shortcutConflicts, shortcutKeys,
  shortcutRecordersAttached, type KeyPress, type RecordedShortcut, type ShortcutEntry,
} from "./shortcut";
import { Controllable, controlHeight, hostPlatform, type ShortcutPlatform } from "./state";

const c = theme.colors;

export interface ShortcutChange {
  /** The press that made it, both ways (undefined when cleared). */
  recorded?: RecordedShortcut;
  /** The entries of `shortcuts` that also take it (only with `allowConflicts`). */
  conflicts: ShortcutEntry[];
}

export interface ShortcutRecorderProps {
  /** The recorder's node id; while recording, keys go to `${id}-capture`. */
  id: string;
  /** What the shortcut does ("Save"), for screen readers. */
  label: string;
  /** The shortcut (`normalizeHotkey`'s form) or null: controlled with `onValueChange`, else kept inside from `defaultValue`. */
  value?: string | null;
  defaultValue?: string | null;
  onValueChange?: (value: string | null, change: ShortcutChange) => void;
  /** `logical` (default): the key as the layout types it; `physical`: the US key where hotkeys match by place (`chosenShortcut`). */
  keys?: "logical" | "physical";
  /** Shortcuts already taken, checked for conflicts. */
  shortcuts?: readonly ShortcutEntry[];
  /** The entry of `shortcuts` this recorder edits: no conflict with itself. */
  entryId?: string;
  /** Keep a shortcut other entries take (reported in `change.conflicts`); by default it is refused. */
  allowConflicts?: boolean;
  /** A key alone (or with Shift) may be a shortcut; by default only F1–F24 may. */
  allowBareKeys?: boolean;
  /** Recording started or ended: pause the app's own hotkeys meanwhile, which a press would otherwise run too. */
  onRecordingChange?: (recording: boolean) => void;
  /** Which platform's names it shows. Default: the host's. */
  platform?: ShortcutPlatform;
  /** Shown while no shortcut is set. Default `Not set`. */
  placeholder?: string;
  disabled?: boolean;
  style?: Style;
}

const MODIFIER_HINT: Record<ShortcutPlatform, string> = { windows: "Ctrl, Alt or Win", linux: "Ctrl, Alt or Super", mac: "⌃, ⌥ or ⌘" };

function keyCaps(parts: readonly string[]) {
  return parts.map((part, index) => jsx(Text, {
    size: 12,
    style: { padding: { left: 6, right: 6, top: 1, bottom: 1 }, radius: 4, borderWidth: 1, borderColor: c.border, background: c.muted, fontFamily: "monospace" },
    children: part,
  }, index));
}

/**
 * Records a key chord for a shortcut. A press, Enter or Space starts recording; the next chord
 * with a command modifier (or an F-key) is kept, Backspace or Delete clears it, Escape or leaving
 * cancels. It shows the shortcut as the platform writes it and refuses one that another entry of
 * `shortcuts` takes, as app hotkeys would match it. Needs `attachShortcutRecorders(app)` on an app
 * made with `keyboardEvents: true`.
 */
export const ShortcutRecorder = component<ShortcutRecorderProps>(initial => {
  const value = new Controllable<string | null>(initial.defaultValue ?? null);
  // A store: key presses reach it through an `onEvent` listener, after which nothing renders by itself.
  const state = store({ recording: false, held: [] as string[], message: "", error: false });
  let props = initial;
  /** The button takes focus back as recording ends (not when focus left on its own). */
  let restore = false;
  const captureId = () => `${props.id}-capture`;
  const stop = (giveBack: boolean) => {
    if (!state.recording) return;
    listenForShortcut(captureId(), undefined);
    state.recording = false;
    state.held = [];
    restore = giveBack;
    props.onRecordingChange?.(false);
  };
  const commit = (next: string | null, change: ShortcutChange) => {
    value.set(props.value, next);
    props.onValueChange?.(next, change);
  };
  const hear = (press: KeyPress & { phase: "down" | "up"; repeat: boolean }) => {
    if (press.repeat) return;
    const platform = props.platform ?? hostPlatform();
    const reading = readChord(press);
    if (!reading) return;
    if (reading.kind === "modifiers") {
      state.held = reading.modifiers;
      return;
    }
    if (press.phase === "up") return;
    if (reading.kind === "unsupported") {
      state.message = `${press.key} cannot be part of a shortcut`;
      state.error = true;
      return;
    }
    const bare = isBareShortcut(reading.modifiers);
    if (bare && (reading.key === "Tab" || reading.key === "Escape")) return;
    if (bare && reading.modifiers.length === 0 && (reading.key === "Backspace" || reading.key === "Delete")) {
      state.message = "Shortcut cleared";
      state.error = false;
      commit(null, { conflicts: [] });
      stop(true);
      return;
    }
    if (bare && !props.allowBareKeys && !isFunctionKey(reading.key)) {
      state.held = [];
      state.message = `Hold ${MODIFIER_HINT[platform]} with the key`;
      state.error = true;
      return;
    }
    const keys = chosenShortcut(reading.shortcut, props.keys ?? "logical");
    const conflicts = shortcutConflicts(reading.shortcut, props.shortcuts ?? [], props.entryId);
    const taken = conflicts.map(entry => entry.label).join(", ");
    if (conflicts.length > 0 && !props.allowConflicts) {
      state.held = [];
      state.message = `${formatShortcut(keys, platform)} is already used by ${taken}`;
      state.error = true;
      return;
    }
    state.message = conflicts.length > 0 ? `Also used by ${taken}` : `Recorded ${formatShortcut(keys, platform)}`;
    state.error = false;
    commit(keys, { recorded: reading.shortcut, conflicts });
    stop(true);
  };
  onCleanup(() => stop(false));
  return next => {
    props = next;
    const platform = props.platform ?? hostPlatform();
    const current = value.get(props.value);
    const recording = state.recording && !props.disabled;
    const messageId = `${props.id}-message`;
    const shown = current ? formatShortcut(current, platform) : props.placeholder ?? "Not set";
    const message = state.message
      ? jsx(Text, { id: messageId, role: state.error ? "alert" : "status", size: 12, color: state.error ? c.destructiveText : c.mutedForeground, children: state.message })
      : null;
    const box: Style = {
      ...controlHeight("default"),
      minWidth: 140,
      direction: "row",
      align: "center",
      gap: 4,
      padding: { left: 8, right: 8 },
      radius: theme.radius.sm,
      borderWidth: 1,
      borderColor: recording ? c.ring : c.border,
      background: c.input,
    };
    if (recording) {
      listenForShortcut(captureId(), hear);
      const held = state.held;
      return jsx(Column, {
        gap: 4,
        style: props.style,
        children: [
          jsx(View, {
            id: captureId(),
            focusable: true,
            autoFocus: true,
            role: "button",
            "aria-label": `${props.label}: press the new shortcut`,
            ...(state.message ? { "aria-describedby": messageId } : {}),
            onKeyDown: () => {},
            onEscape: () => stop(true),
            onBlur: () => stop(false),
            style: { ...box, focus: { outlineWidth: 2, outlineColor: c.ring, outlineOffset: 1 } },
            children: jsx(Text, {
              size: 13,
              "aria-live": "polite",
              color: c.mutedForeground,
              children: held.length ? `${modifierNames(held, platform).join(platform === "mac" ? "" : "+")}${platform === "mac" ? "" : "+"}…` : "Press the shortcut…",
            }),
          }),
          message,
        ],
      });
    }
    const focusBack = restore;
    restore = false;
    return jsx(Column, {
      gap: 4,
      style: props.style,
      children: [
        jsx(Row, {
          gap: 4,
          children: [
            jsx(Pressable, {
              id: props.id,
              disabled: props.disabled,
              autoFocus: focusBack,
              control: { role: "button", label: `${props.label}: ${shown}` },
              "aria-description": "Press Enter to record a new shortcut",
              ...(state.message ? { "aria-describedby": messageId } : {}),
              onClick: () => {
                if (!shortcutRecordersAttached()) {
                  throw new Error("ShortcutRecorder hears keys through attachShortcutRecorders(app), on an app created with { keyboardEvents: true }");
                }
                state.recording = true;
                state.held = [];
                state.message = "";
                state.error = false;
                props.onRecordingChange?.(true);
              },
              style: { ...box, hover: { borderColor: c.ring } },
              children: current
                ? keyCaps(shortcutKeys(current, platform))
                : jsx(Text, { size: 13, color: c.mutedForeground, children: shown }),
            }),
            current && !props.disabled
              ? jsx(Pressable, {
                  id: `${props.id}-clear`,
                  control: { role: "button", label: `Clear ${props.label}` },
                  onClick: () => {
                    state.message = "Shortcut cleared";
                    state.error = false;
                    commit(null, { conflicts: [] });
                  },
                  style: { ...controlHeight("default"), align: "center", justify: "center", radius: theme.radius.sm, background: "#00000000", hover: { background: c.muted } },
                  children: jsx(Text, { size: 13, color: c.mutedForeground, children: "✕" }),
                })
              : null,
          ],
        }),
        message,
      ],
    });
  };
});
