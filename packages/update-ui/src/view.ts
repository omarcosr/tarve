import { Button, Column, Markdown, Progress, Row, Scroll, Select, Spinner, Switch, Text, View, Window, component, onCleanup, rerender, theme, type ButtonVariant, type ThemeChoice, type VNode } from "@tarve/core";
import { jsx, type Child } from "@tarve/core/jsx-runtime";
import { DAY, HOUR } from "./settings";
import type { Updater, UpdaterState } from "./updater";

export interface UpdateViewProps {
  updater: Updater;
  /** Prefix of the ids of its buttons and texts (`<id>-install`, `<id>-relaunch`…). Default "update". */
  id?: string;
}

/** Bytes as people read download sizes: 834 KB, 12.4 MB. */
export function formatBytes(bytes: number): string {
  if (bytes < 1000) return `${bytes} B`;
  const units = ["KB", "MB", "GB", "TB"];
  let value = bytes / 1000;
  let unit = 0;
  while (value >= 1000 && unit < units.length - 1) {
    value /= 1000;
    unit++;
  }
  return `${value < 10 ? value.toFixed(1) : Math.round(value)} ${units[unit]}`;
}

interface Action {
  id: string;
  label: string;
  onClick: () => void;
  variant?: ButtonVariant;
}

function action(id: string, label: string, onClick: () => void, variant: ButtonVariant = "outline"): Action {
  return { id, label, onClick, variant };
}

const muted = (text: string, id?: string): VNode => jsx(Text, { ...(id ? { id } : {}), color: theme.colors.mutedForeground, children: text });

function notesBox(id: string, notes: string): VNode {
  return jsx(Scroll, {
    id,
    flex: 1,
    style: { minHeight: 72, padding: 12, radius: 8, borderWidth: 1, borderColor: theme.colors.border, background: theme.colors.card },
    children: jsx(Markdown, { source: notes }),
  });
}

/** The page: a heading, what it says, then its buttons at the bottom right (`leading` at the bottom left). */
function page(id: string, title: string, body: Child[], actions: Action[], leading?: Action): VNode {
  const button = (item: Action) => jsx(Button, { id: item.id, variant: item.variant, onClick: item.onClick, children: item.label });
  return jsx(Column, {
    id,
    gap: 12,
    padding: 20,
    style: { width: "100%", height: "100%" },
    children: [
      jsx(Text, { id: `${id}-title`, size: 17, weight: 600, children: title }),
      ...body,
      jsx(View, { flex: 1 }),
      jsx(Row, {
        gap: 8,
        align: "center",
        children: [
          ...(leading ? [button(leading)] : []),
          jsx(View, { flex: 1 }),
          ...actions.map(button),
        ],
      }),
    ],
  });
}

function pageOf(updater: Updater, state: UpdaterState, id: string): VNode {
  const app = updater.appName;
  const close = action(`${id}-close`, "Close", () => updater.dismiss());
  switch (state.phase) {
    case "idle":
      return page(id, "Software Update", [muted(`Check whether a newer version of ${app} is available.`)], [
        close, action(`${id}-check`, "Check for Updates", () => void updater.checkForUpdates(), "default"),
      ]);
    case "checking":
      return page(id, "Checking for Updates…", [
        jsx(Row, { gap: 10, align: "center", children: [jsx(Spinner, { size: 18, label: "Checking for updates" }), muted(`Looking for a newer version of ${app}.`)] }),
      ], [action(`${id}-cancel`, "Cancel", () => updater.cancel())]);
    case "upToDate":
      return page(id, "You're up to date!", [muted(`${app} ${state.version} is the newest version available.`, `${id}-message`)], [
        action(`${id}-ok`, "OK", () => updater.dismiss(), "default"),
      ]);
    case "available": {
      const { update } = state;
      const body: Child[] = [
        jsx(Text, { id: `${id}-message`, children: `${app} ${update.version} is now available. You have ${update.currentVersion}.` }),
        muted(`Download size: ${formatBytes(update.size)}`, `${id}-size`),
      ];
      if (update.notes) body.push(notesBox(`${id}-notes`, update.notes));
      if (!state.installable) {
        body.push(jsx(Text, { id: `${id}-not-installable`, color: theme.colors.destructiveText, children: `This copy of ${app} cannot update itself. Update it the way you installed it.` }));
      }
      return page(id, `A new version of ${app} is available!`, body, [
        action(`${id}-remind`, "Remind Me Later", () => updater.remindLater()),
        ...(state.installable ? [action(`${id}-install`, "Install Update", () => void updater.install(), "default")] : []),
      ], action(`${id}-skip`, "Skip This Version", () => updater.skipVersion(), "ghost"));
    }
    case "downloading":
      return page(id, `Downloading ${app} ${state.update.version}…`, [
        jsx(Progress, { id: `${id}-progress`, value: state.received, max: state.total, label: "Download progress" }),
        muted(`${formatBytes(state.received)} of ${formatBytes(state.total)}`, `${id}-received`),
      ], [action(`${id}-cancel`, "Cancel", () => updater.cancel())]);
    case "ready":
      return page(id, "Ready to Install", [
        jsx(Text, { id: `${id}-message`, children: `${app} ${state.update.version} has been downloaded. Relaunch now to start using it, or it installs when you quit ${app}.` }),
        ...(state.error ? [jsx(Text, { id: `${id}-error`, color: theme.colors.destructiveText, children: state.error.message })] : []),
      ], [
        action(`${id}-later`, "Install on Quit", () => updater.installOnQuit()),
        action(`${id}-relaunch`, "Relaunch Now", () => updater.relaunch(), "default"),
      ]);
    case "installing":
      return page(id, `Installing ${app} ${state.update.version}…`, [muted(`${app} relaunches in a moment.`)], []);
    case "error": {
      const title = state.offline ? "Can't reach the update server"
        : state.stage === "download" ? "The update could not be downloaded"
          : state.stage === "install" ? "The update could not be installed"
            : "Update check failed";
      return page(id, title, [
        ...(state.offline ? [jsx(Text, { id: `${id}-message`, children: "You may be offline. Check your internet connection and try again." })] : []),
        muted(state.error.message, `${id}-error`),
      ], [close, action(`${id}-retry`, "Try Again", () => void updater.retry(), "default")]);
    }
    case "updated":
      return page(id, `${app} was updated to ${state.version}`, [
        muted(`You were running ${state.from}.`, `${id}-message`),
        ...(state.notes ? [jsx(Text, { weight: 600, children: "What's new" }), notesBox(`${id}-notes`, state.notes)] : []),
      ], [action(`${id}-ok`, "OK", () => updater.dismiss(), "default")]);
    case "rolledBack":
      return page(id, `${app} ${state.failed} could not start`, [
        jsx(Text, { id: `${id}-message`, children: `${app} was rolled back to ${state.version}, the version that ran before.` }),
      ], [action(`${id}-ok`, "OK", () => updater.dismiss(), "default")]);
  }
}

/**
 * `view` as a component that renders again when its updater's state or settings change, in any
 * window showing it (an app with `renderAfterHandlers: false` included).
 */
function followingUpdater<P extends { updater: Updater }>(view: (props: P) => VNode): (props: P) => VNode {
  return component<P>(first => {
    const renderAgain = rerender();
    let followed = first.updater;
    let unsubscribe = followed.subscribe(renderAgain);
    onCleanup(() => unsubscribe());
    return props => {
      if (props.updater !== followed) {
        unsubscribe();
        followed = props.updater;
        unsubscribe = followed.subscribe(renderAgain);
      }
      return view(props);
    };
  });
}

/** What the updater shows: checking, a new version with its notes, progress, ready to install, errors, the launch outcome. */
export const UpdateView = followingUpdater<UpdateViewProps>(({ updater, id = "update" }) => pageOf(updater, updater.state, id));

/** The update window's view (`app.openWindow`). */
export function updateWindow(updater: Updater, options: { title?: string; width?: number; height?: number; theme?: ThemeChoice }): () => VNode {
  return () => jsx(Window, {
    title: options.title ?? "Software Update",
    width: options.width ?? 520,
    height: options.height ?? 420,
    minWidth: 380,
    minHeight: 220,
    ...(options.theme ? { theme: options.theme } : {}),
    children: jsx(UpdateView, { updater }),
  });
}

export interface CheckInterval {
  label: string;
  ms: number;
}

export const CHECK_INTERVALS: readonly CheckInterval[] = [
  { label: "Hourly", ms: HOUR },
  { label: "Daily", ms: DAY },
  { label: "Weekly", ms: 7 * DAY },
  { label: "Monthly", ms: 30 * DAY },
];

export interface UpdateSettingsProps {
  updater: Updater;
  /** Prefix of its controls' ids. Default "update-settings". */
  id?: string;
  intervals?: readonly CheckInterval[];
}

/** The user's update settings: automatic checks, how often, and Check Now with the last check's time. */
export const UpdateSettings = followingUpdater<UpdateSettingsProps>(({ updater, id = "update-settings", intervals = CHECK_INTERVALS }) => {
  const settings = updater.settings;
  const options = intervals.map(interval => ({ value: String(interval.ms), label: interval.label }));
  if (!intervals.some(interval => interval.ms === settings.checkInterval)) {
    const hours = settings.checkInterval / HOUR;
    options.push({ value: String(settings.checkInterval), label: `Every ${Number.isInteger(hours) ? hours : hours.toFixed(1)} hours` });
  }
  const checking = updater.state.phase === "checking";
  return jsx(Column, {
    id,
    gap: 10,
    children: [
      jsx(Switch, {
        id: `${id}-automatic`,
        label: "Automatically check for updates",
        checked: settings.automaticChecks,
        onCheckedChange: (checked: boolean) => updater.setAutomaticChecks(checked),
      }),
      jsx(Row, {
        gap: 8,
        align: "center",
        children: [
          jsx(Text, { children: "Check" }),
          jsx(Select, {
            id: `${id}-interval`,
            value: String(settings.checkInterval),
            options,
            disabled: !settings.automaticChecks,
            onValueChange: (value: string) => updater.setCheckInterval(Number(value)),
            style: { width: 160 },
          }),
        ],
      }),
      jsx(Row, {
        gap: 10,
        align: "center",
        children: [
          jsx(Button, { id: `${id}-check`, variant: "outline", disabled: checking, onClick: () => void updater.checkForUpdates(), children: checking ? "Checking…" : "Check Now" }),
          muted(`Last checked: ${settings.lastCheck === undefined ? "never" : new Date(settings.lastCheck).toLocaleString()}`, `${id}-last`),
        ],
      }),
    ],
  });
});
