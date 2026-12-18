import type { FileDialogOptions, NativeCommand, NativeEvent, PermissionState } from "../protocol";
import type { MessageBoxOptions, MessageBoxResult } from "./types";

const MESSAGE_BOX_KINDS = ["none", "info", "warning", "error", "question"];

/** The `messageBox` command for `options`, validated. */
export function messageBoxCommand(options: MessageBoxOptions, requestId: string): Extract<NativeCommand, { type: "messageBox" }> {
  const { title, message, detail, buttons = ["OK"], defaultId, cancelId, kind, checkbox } = options;
  if (typeof message !== "string" || !message) throw new TypeError("messageBox requires a message");
  if (!Array.isArray(buttons) || buttons.length < 1 || buttons.length > 16 || buttons.some(label => typeof label !== "string" || !label)) {
    throw new TypeError("messageBox buttons must be 1-16 non-empty labels");
  }
  for (const [name, index] of [["defaultId", defaultId], ["cancelId", cancelId]] as const) {
    if (index !== undefined && !(Number.isInteger(index) && index >= 0 && index < buttons.length)) throw new RangeError(`messageBox ${name} must be the index of a button`);
  }
  if (kind !== undefined && !MESSAGE_BOX_KINDS.includes(kind)) throw new RangeError(`messageBox kind must be one of ${MESSAGE_BOX_KINDS.join(", ")}`);
  if (checkbox !== undefined && (typeof checkbox.label !== "string" || !checkbox.label)) throw new TypeError("messageBox checkbox needs a label");
  return {
    type: "messageBox", requestId, message, buttons: [...buttons],
    ...title ? { title } : {},
    ...detail ? { detail } : {},
    ...defaultId !== undefined ? { defaultId } : {},
    ...cancelId !== undefined ? { cancelId } : {},
    ...kind !== undefined ? { kind } : {},
    ...checkbox ? { checkbox: { label: checkbox.label, checked: !!checkbox.checked } } : {},
  };
}

export type RequestSource = "request" | "file-dialog";
export type FileDialogMode = "openFile" | "openFiles" | "openFolder" | "saveFile";

export interface NativeRequests {
  /** Sends a command and resolves with the native event that answers its `requestId`. `null` timeout waits forever. */
  request(command: NativeCommand & { requestId: string }, timeoutMs?: number | null, source?: RequestSource): Promise<NativeEvent>;
  fileDialog(mode: FileDialogMode, options?: FileDialogOptions): Promise<string[]>;
  messageBox(options: MessageBoxOptions): Promise<MessageBoxResult>;
  /**
   * Android: opens `url` (a Google or OAuth sign-in page) in the system WebView inside the app,
   * from an empty cookie jar, and resolves with the `Cookie` header of `cookieUrl` once one of
   * `cookies` is set there; `undefined` when the user backs out. Other platforms reject.
   */
  webSignIn(options: WebSignInOptions): Promise<string | undefined>;
  /**
   * Runtime permissions by name (`CAMERA`, `POST_NOTIFICATIONS`, or a full
   * `android.permission.*` name). "check" reads their state; "request" shows Android's prompt
   * for the missing ones. Desktops have no per-app prompt: every name is "granted".
   */
  permissions(action: "check" | "request", names: readonly string[]): Promise<Record<string, PermissionState>>;
  /** Settles the pending request a native response answers, if any. */
  settle(event: NativeEvent): void;
  /** Rejects every pending request (the window closed or failed to start). */
  rejectAll(error: Error): void;
}

export interface WebSignInOptions {
  /** The sign-in page. */
  url: string;
  /** Whose cookies to return, e.g. `https://music.youtube.com`. */
  cookieUrl: string;
  /** Signed in once any of these cookies exists for `cookieUrl`. */
  cookies: readonly string[];
}

export interface NativeRequestsOptions {
  send(command: NativeCommand): void;
  reportError(error: unknown, context: { source: RequestSource; event: string }): Error;
  /** The error a new request fails with once the app has ended; undefined while it runs. */
  closedError(): Error | undefined;
}

export function validateFileDialogOptions(options: FileDialogOptions): void {
  if ((options.title?.length ?? 0) > 4096 || (options.fileName?.length ?? 0) > 4096 || (options.directory?.length ?? 0) > 32_768) {
    throw new RangeError("File dialog text exceeds length limit");
  }
  const filters = options.filters ?? [];
  if (filters.length > 64) throw new RangeError("File dialog filter limit exceeded");
  for (const filter of filters) {
    if (!filter.name || filter.name.length > 256 || filter.extensions.length === 0 || filter.extensions.length > 64) {
      throw new TypeError("File dialog filters require a name and 1-64 extensions");
    }
    if (filter.extensions.some(extension => {
      const value = extension.trim().replace(/^\./, "");
      return !value || value.length > 32 || /[\\/*?]/.test(value);
    })) throw new TypeError("Invalid file dialog extension");
  }
}

export function createNativeRequests({ send, reportError, closedError }: NativeRequestsOptions): NativeRequests {
  const pending = new Map<string, {
    resolve: (event: NativeEvent) => void;
    reject: (error: Error) => void;
    timer?: ReturnType<typeof setTimeout>;
  }>();

  function request(command: NativeCommand & { requestId: string }, timeoutMs: number | null = 10_000, source: RequestSource = "request"): Promise<NativeEvent> {
    const closed = closedError();
    if (closed) return Promise.reject(closed);
    return new Promise((resolve, reject) => {
      const timer = timeoutMs === null ? undefined : setTimeout(() => {
        pending.delete(command.requestId);
        reject(reportError(new Error(`Native request timed out: ${command.type}`), { source, event: command.type }));
      }, timeoutMs);
      pending.set(command.requestId, { resolve, reject, timer });
      try {
        send(command);
      } catch (value) {
        if (timer) clearTimeout(timer);
        pending.delete(command.requestId);
        reject(reportError(value, { source, event: command.type }));
      }
    });
  }

  async function fileDialog(mode: FileDialogMode, options: FileDialogOptions = {}): Promise<string[]> {
    validateFileDialogOptions(options);
    // A dialog waits for the user: no timeout.
    const event = await request({ type: "fileDialog", mode, options, requestId: crypto.randomUUID() }, null, "file-dialog");
    if (event.type !== "fileDialog") throw reportError(new Error("Unexpected native file dialog response"), { source: "file-dialog", event: mode });
    if (event.error) throw reportError(new Error(event.error), { source: "file-dialog", event: mode });
    return event.paths;
  }

  /** Invalid options throw at the call; the answer comes once the box closes. */
  function messageBox(options: MessageBoxOptions): Promise<MessageBoxResult> {
    const command = messageBoxCommand(options, crypto.randomUUID());
    // The user answers at their own pace: no timeout.
    return request(command, null).then(event => {
      if (event.type !== "messageBox") throw reportError(new Error("Unexpected native message box response"), { source: "request", event: "messageBox" });
      if (event.error) throw reportError(new Error(event.error), { source: "request", event: "messageBox" });
      return { button: event.button, checked: event.checked, supported: event.supported };
    });
  }

  async function webSignIn({ url, cookieUrl, cookies }: WebSignInOptions): Promise<string | undefined> {
    if (!url.startsWith("https://") || !cookieUrl.startsWith("https://") || !cookies.length) {
      throw new TypeError("webSignIn needs https url and cookieUrl and at least one cookie name");
    }
    // The user signs in at their own pace: no timeout.
    const event = await request({ type: "webSignIn", url, cookieUrl, cookies: [...cookies], requestId: crypto.randomUUID() }, null);
    if (event.type !== "webSignIn") throw new Error("Unexpected native sign-in response");
    if (event.error) throw new Error(event.error);
    return event.cookie ?? undefined;
  }

  async function permissions(action: "check" | "request", names: readonly string[]): Promise<Record<string, PermissionState>> {
    if (!Array.isArray(names) || names.some(name => typeof name !== "string" || !/^[A-Za-z_][A-Za-z0-9_.]*$/.test(name))) {
      throw new TypeError("permissions need names like CAMERA or android.permission.CAMERA");
    }
    if (!names.length) return {};
    // The user answers the prompt at their own pace: no timeout.
    const event = await request({ type: "permissions", action, permissions: [...names], requestId: crypto.randomUUID() }, action === "request" ? null : undefined);
    if (event.type !== "permissions") throw new Error("Unexpected native permissions response");
    if (event.error) throw new Error(event.error);
    return event.results;
  }

  return {
    request,
    fileDialog,
    messageBox,
    webSignIn,
    permissions,
    settle(event) {
      // A followed topic's events (`power`, `locale`, …) carry none: only answers to reads do.
      if (!("requestId" in event) || event.requestId === undefined) return;
      const item = pending.get(event.requestId);
      if (!item) return;
      if (item.timer) clearTimeout(item.timer);
      pending.delete(event.requestId);
      item.resolve(event);
    },
    rejectAll(error) {
      for (const item of pending.values()) {
        if (item.timer) clearTimeout(item.timer);
        item.reject(error);
      }
      pending.clear();
    },
  };
}
