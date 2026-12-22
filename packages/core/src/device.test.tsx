import { describe, expect, test } from "bun:test";
import { resolve } from "node:path";
import type { AppLifecycleState, NativeCommand, NativeEvent, PermissionState, SceneDocument } from "./protocol";
import { createApp } from "./app";
import type { NativeBridge } from "./bridge";
import { View, Window } from "./components";
import { activeApp, authenticate, clipboard, getCurrentPosition, hapticFeedback, keepAlive, lockOrientation, moveToBackground, onShareReceived, pickMedia, readContent, secureStore, setSystemBars, share, unlockOrientation, vibrate, watchPosition, type SharedContent, type SpeechResult } from "./device";
import type { OpenEvent } from "./app/open-requests";
import { NativeBytes, rawBytePayloads } from "./bridge/bytes";
import { viewport } from "./viewport";

/** Answers `permissions` with `permission`; everything else waits for the test. */
class DeviceBridge implements NativeBridge {
  commands: NativeCommand[] = [];
  permission: PermissionState = "granted";
  private listener?: (event: NativeEvent) => void;
  start(_document: SceneDocument, onEvent: (event: NativeEvent) => void): void {
    this.listener = onEvent;
    onEvent({ type: "ready" });
  }
  send(command: NativeCommand): void {
    this.commands.push(command);
    if (command.type === "permissions") {
      const results = Object.fromEntries(command.permissions.map(name => [name, this.permission]));
      queueMicrotask(() => this.emit({ type: "permissions", requestId: command.requestId, results }));
    }
  }
  join(): void {}
  emit(event: NativeEvent): void { this.listener?.(event); }
  last<T extends NativeCommand["type"]>(type: T): Extract<NativeCommand, { type: T }> {
    const command = this.commands.findLast(item => item.type === type);
    if (!command) throw new Error(`no ${type} command`);
    return command as Extract<NativeCommand, { type: T }>;
  }
}

const tick = () => new Promise(resolve => setTimeout(resolve, 0));

describe("device services", () => {
  test("share sends text, url and absolute file paths and resolves with the platform's answer", async () => {
    const bridge = new DeviceBridge();
    const app = createApp(() => <Window />, { bridge });
    await app.ready;
    const shown = app.share({ title: "Hi", text: "Look", url: "https://tarve.dev", files: ["notes/a.txt"] });
    const command = bridge.last("share");
    expect(command).toEqual({ type: "share", requestId: command.requestId, title: "Hi", text: "Look", url: "https://tarve.dev", files: [resolve("notes/a.txt")] });
    bridge.emit({ type: "share", requestId: command.requestId, supported: true });
    expect(await shown).toEqual({ supported: true });
    // Linux: the same call, `supported: false`, no exception.
    const linux = share({ text: "x" });
    await tick();
    bridge.emit({ type: "share", requestId: bridge.last("share").requestId, supported: false });
    expect(await linux).toEqual({ supported: false });
    await expect(app.share({})).rejects.toThrow(TypeError);
    app.close();
  });

  test("getCurrentPosition asks for the location permission, then for a fix", async () => {
    const bridge = new DeviceBridge();
    const app = createApp(() => <Window />, { bridge });
    await app.ready;
    const position = { latitude: -23.5, longitude: -46.6, accuracy: 12, altitude: null, altitudeAccuracy: null, heading: null, speed: null, timestamp: 1 };
    const fix = app.getCurrentPosition({ highAccuracy: true, timeoutMs: 5000 });
    await tick();
    expect(bridge.last("permissions").permissions).toEqual(["ACCESS_FINE_LOCATION", "ACCESS_COARSE_LOCATION"]);
    const command = bridge.last("location");
    expect(command).toEqual({ type: "location", action: "get", requestId: command.requestId, highAccuracy: true, timeoutMs: 5000, maximumAgeMs: 0 });
    bridge.emit({ type: "location", requestId: command.requestId, supported: true, position });
    expect(await fix).toEqual({ supported: true, position });

    const timedOut = getCurrentPosition();
    await tick();
    bridge.emit({ type: "location", requestId: bridge.last("location").requestId, supported: true, code: "timeout", error: "No fix" });
    expect(await timedOut).toEqual({ supported: true, code: "timeout", error: "No fix" });

    // Denied: no location command at all.
    bridge.permission = "denied";
    const before = bridge.commands.filter(item => item.type === "location").length;
    const denied = await app.getCurrentPosition();
    expect(denied.code).toBe("denied");
    expect(denied.supported).toBe(true);
    expect(bridge.commands.filter(item => item.type === "location").length).toBe(before);
    await expect(app.getCurrentPosition({ timeoutMs: -1 })).rejects.toThrow(RangeError);
    app.close();
  });

  test("watchPosition streams position events until stopped", async () => {
    const bridge = new DeviceBridge();
    const app = createApp(() => <Window />, { bridge });
    await app.ready;
    const seen: unknown[] = [];
    const stop = watchPosition(result => seen.push(result.position?.latitude ?? result.code));
    await tick();
    const command = bridge.last("location");
    expect([command.action, command.highAccuracy]).toEqual(["watch", false]);
    const at = (latitude: number) => ({ latitude, longitude: 0, accuracy: 5, altitude: null, altitudeAccuracy: null, heading: null, speed: null, timestamp: 0 });
    bridge.emit({ type: "position", watchId: command.requestId, supported: true, position: at(1) });
    bridge.emit({ type: "position", watchId: "someone-else", supported: true, position: at(9) });
    bridge.emit({ type: "position", watchId: command.requestId, supported: true, position: at(2) });
    stop();
    expect(bridge.commands.at(-1)).toEqual({ type: "location", action: "clear", requestId: command.requestId });
    bridge.emit({ type: "position", watchId: command.requestId, supported: true, position: at(3) });
    expect(seen).toEqual([1, 2]);

    // Unsupported (Linux) ends the watch with one answer.
    const unsupported: unknown[] = [];
    app.watchPosition(result => unsupported.push(result));
    await tick();
    const id = bridge.last("location").requestId;
    bridge.emit({ type: "position", watchId: id, supported: false, code: "unsupported" });
    bridge.emit({ type: "position", watchId: id, supported: false, code: "unsupported" });
    expect(unsupported).toEqual([{ supported: false, code: "unsupported" }]);
    app.close();
  });

  test("authenticate passes the reason and reports success or why not", async () => {
    const bridge = new DeviceBridge();
    const app = createApp(() => <Window />, { bridge });
    await app.ready;
    const verified = authenticate({ reason: "Unlock notes" });
    const command = bridge.last("authenticate");
    expect(command.reason).toBe("Unlock notes");
    bridge.emit({ type: "authenticate", requestId: command.requestId, supported: true, success: true });
    expect(await verified).toEqual({ supported: true, success: true });
    const canceled = app.authenticate({ reason: "Again" });
    bridge.emit({ type: "authenticate", requestId: bridge.last("authenticate").requestId, supported: true, success: false, code: "canceled", error: "Canceled" });
    expect(await canceled).toEqual({ supported: true, success: false, code: "canceled", error: "Canceled" });
    await expect(app.authenticate({ reason: " " })).rejects.toThrow(TypeError);
    app.close();
  });

  test("keepAlive, moveToBackground and secureStore reach the runtime through the running app", async () => {
    const bridge = new DeviceBridge();
    const app = createApp(() => <Window />, { bridge });
    await app.ready;
    const hold = keepAlive({ title: "Termio", text: "2 sessions" });
    await tick();
    const started = bridge.last("keepAlive");
    expect([started.active, started.title, started.text]).toEqual([true, "Termio", "2 sessions"]);
    bridge.emit({ type: "keepAlive", requestId: started.requestId, supported: true });
    expect(await hold.result).toEqual({ supported: true });
    moveToBackground();
    expect(bridge.commands.at(-1)).toMatchObject({ type: "window", action: "minimize" });
    const sealed = secureStore.seal("vault", "secret");
    await tick();
    const command = bridge.last("secureStore");
    // What a JSON host reads; the FFI bridge sends the bytes by handle (bridge/bytes.test.ts).
    expect([command.action, command.alias, JSON.parse(JSON.stringify(command)).data]).toEqual(["seal", "vault", Buffer.from("secret").toString("base64")]);
    bridge.emit({ type: "secureStore", requestId: command.requestId, supported: false });
    expect(await sealed).toMatchObject({ supported: false });
    expect(() => app.secureStore.has("bad alias!")).toThrow(TypeError);
    app.close();
  });

  test("keepAlive holds changed while the notification permission is asked for leave the service as the holds left are", async () => {
    for (const [change, expected] of [
      [(first: ReturnType<typeof keepAlive>) => void first.release(), { active: false, title: "" }],
      [() => void keepAlive({ title: "Second" }), { active: true, title: "Second" }],
    ] as const) {
      const bridge = new DeviceBridge();
      let asked: Extract<NativeCommand, { type: "permissions" }> | undefined;
      const send = bridge.send.bind(bridge);
      bridge.send = command => {
        if (command.type === "permissions") {
          asked = command;
          return;
        }
        send(command);
        if (command.type === "keepAlive") queueMicrotask(() => bridge.emit({ type: "keepAlive", requestId: command.requestId, supported: true }));
      };
      const app = createApp(() => <Window />, { bridge });
      await app.ready;
      change(keepAlive({ title: "First" }));
      await tick();
      bridge.emit({ type: "permissions", requestId: asked!.requestId, results: { POST_NOTIFICATIONS: "granted" } });
      await tick();
      expect(bridge.last("keepAlive")).toMatchObject(expected);
      app.close();
    }
  });

  test("dictation stopped while the microphone permission is asked for: Android ends it without the microphone, desktops answer as their recogniser does", async () => {
    // How native answers (native/src/device/speech.rs, fake.rs): a desktop's start says unsupported;
    // the fake recogniser's stop of a started session answers what it heard.
    for (const [platform, provider, expected] of [
      ["android", "system", { supported: true, code: "no-speech" }],
      ["linux", "system", { supported: false, code: "unsupported" }],
      ["linux", "fake", { supported: true, text: "comprar pão amanhã" }],
    ] as const) {
      const bridge = new DeviceBridge();
      let asked: Extract<NativeCommand, { type: "permissions" }> | undefined;
      let listening = false;
      const send = bridge.send.bind(bridge);
      bridge.send = command => {
        if (command.type === "permissions") asked = command;
        else send(command);
        if (command.type !== "speech") return;
        const answer = (event: Omit<Extract<NativeEvent, { type: "speech" }>, "type" | "sessionId">) => queueMicrotask(() => bridge.emit({ type: "speech", sessionId: command.sessionId, ...event }));
        if (provider === "system" && command.action === "start") answer({ phase: "result", supported: false, code: "unsupported", error: "speech recognition is not available on this platform" });
        if (provider === "fake" && command.action === "start") listening = true;
        if (provider === "fake" && command.action === "stop" && listening) answer({ phase: "result", supported: true, text: "comprar pão amanhã" });
      };
      const app = createApp(() => <Window />, { bridge });
      await app.ready;
      const host = process.platform;
      Object.defineProperty(process, "platform", { value: platform, configurable: true });
      try {
        const session = app.recognizeSpeech();
        await tick();
        session.stop();
        bridge.emit({ type: "permissions", requestId: asked!.requestId, results: { RECORD_AUDIO: "granted" } });
        await tick();
        if (platform === "android") expect(bridge.commands.filter(command => command.type === "speech")).toEqual([]);
        const { supported, text, code } = await session.result;
        expect<SpeechResult>({ supported, text, code }).toEqual(expected);
      } finally {
        Object.defineProperty(process, "platform", { value: host, configurable: true });
      }
      app.close();
    }
  });

  test("clipboard reads and writes text, and rejects when the system clipboard is out of reach", async () => {
    const bridge = new DeviceBridge();
    const app = createApp(() => <Window />, { bridge });
    await app.ready;
    const written = clipboard.writeText("ls -la");
    await tick();
    const write = bridge.last("clipboard");
    expect(write).toEqual({ type: "clipboard", requestId: write.requestId, action: "write", format: "text", text: "ls -la" });
    bridge.emit({ type: "clipboard", requestId: write.requestId, supported: true });
    await written;
    const read = app.clipboard.readText();
    await tick();
    bridge.emit({ type: "clipboard", requestId: bridge.last("clipboard").requestId, supported: true, text: "ls -la" });
    expect(await read).toBe("ls -la");
    const empty = app.clipboard.readText();
    await tick();
    bridge.emit({ type: "clipboard", requestId: bridge.last("clipboard").requestId, supported: true });
    expect(await empty).toBeUndefined();
    const failed = app.clipboard.readText();
    await tick();
    bridge.emit({ type: "clipboard", requestId: bridge.last("clipboard").requestId, supported: false, error: "no display" });
    await expect(failed).rejects.toThrow("no display");
    await expect(app.clipboard.writeText(1 as never)).rejects.toThrow(TypeError);
    app.close();
  });

  test("clipboard writes and reads HTML, images and files, and marks sensitive writes", async () => {
    const bridge = new DeviceBridge();
    const app = createApp(() => <Window />, { bridge });
    await app.ready;
    /** Runs `call`, answers its `clipboard` request with `answer`, and resolves with what it resolved. */
    const answered = async <T,>(call: () => Promise<T>, answer: Omit<Extract<NativeEvent, { type: "clipboard" }>, "type" | "requestId" | "supported"> = {}) => {
      const done = call();
      await tick();
      const command = bridge.last("clipboard");
      bridge.emit({ type: "clipboard", requestId: command.requestId, supported: true, ...answer });
      return { command, result: await done };
    };
    const html = await answered(() => app.clipboard.writeHtml("<b>hi</b>", { text: "hi", sensitive: true }));
    expect(html.command).toEqual({ type: "clipboard", requestId: html.command.requestId, action: "write", format: "html", html: "<b>hi</b>", text: "hi", sensitive: true });
    // No plain-text alternative, and not sensitive: neither field is sent.
    const bare = await answered(() => clipboard.writeHtml("<i>x</i>", { text: "" }));
    expect(bare.command).toEqual({ type: "clipboard", requestId: bare.command.requestId, action: "write", format: "html", html: "<i>x</i>" });
    const readHtml = await answered(() => app.clipboard.readHtml(), { html: "<b>hi</b>" });
    expect(readHtml.command).toEqual({ type: "clipboard", requestId: readHtml.command.requestId, action: "read", format: "html" });
    expect(readHtml.result).toBe("<b>hi</b>");
    expect((await answered(() => app.clipboard.readHtml())).result).toBeUndefined();

    const pixels = new Uint8Array([1, 2, 3, 4]);
    const image = await answered(() => app.clipboard.writeImage({ width: 1, height: 1, rgba: pixels }));
    const sentImage = (image.command as Extract<NativeCommand, { type: "clipboard"; action: "write" }>).image;
    expect([image.command.format, sentImage?.kind, sentImage?.kind === "rgba" && [sentImage.width, sentImage.height]]).toEqual(["image", "rgba", [1, 1]]);
    await expect(app.clipboard.writeImage("photo.png" as never)).rejects.toThrow(TypeError);
    // Pixels changed in place after a write are written as they are at the next one.
    const changing = { width: 1, height: 1, rgba: new Uint8Array([1, 2, 3, 4]) };
    const sentPixels = (write: { command: NativeCommand }) => {
      const data = (write.command as Extract<NativeCommand, { type: "clipboard"; action: "write" }>).image?.data;
      return data instanceof NativeBytes ? [...data.bytes] : data;
    };
    const before = sentPixels(await answered(() => app.clipboard.writeImage(changing)));
    changing.rgba[0] = 9;
    const after = sentPixels(await answered(() => app.clipboard.writeImage(changing)));
    expect([before, after]).toEqual(rawBytePayloads() ? [[1, 2, 3, 4], [9, 2, 3, 4]] : ["AQIDBA==", "CQIDBA=="]);
    const readImage = await answered(() => clipboard.readImage(), { image: { width: 1, height: 1, rgba: "AQIDBA==" } });
    expect(readImage.result).toEqual({ width: 1, height: 1, rgba: pixels });

    const files = await answered(() => app.clipboard.writeFiles(["/a/one.txt", "/a/two"], { sensitive: true }));
    expect(files.command).toEqual({ type: "clipboard", requestId: files.command.requestId, action: "write", format: "files", files: ["/a/one.txt", "/a/two"], sensitive: true });
    await expect(app.clipboard.writeFiles([])).rejects.toThrow(TypeError);
    expect((await answered(() => app.clipboard.readFiles(), { files: ["/a/one.txt"] })).result).toEqual(["/a/one.txt"]);
    expect((await answered(() => app.clipboard.readFiles())).result).toBeUndefined();

    const secret = await answered(() => app.clipboard.writeText("hunter2", { sensitive: true }));
    expect(secret.command).toEqual({ type: "clipboard", requestId: secret.command.requestId, action: "write", format: "text", text: "hunter2", sensitive: true });
    // macOS and Android: the platform refuses, and the call rejects with its reason.
    const refused = app.clipboard.readImage();
    await tick();
    bridge.emit({ type: "clipboard", requestId: bridge.last("clipboard").requestId, supported: false, error: "the image clipboard is not supported on macOS" });
    await expect(refused).rejects.toThrow("the image clipboard is not supported on macOS");
    const failed = app.clipboard.writeFiles(["/gone"]);
    await tick();
    bridge.emit({ type: "clipboard", requestId: bridge.last("clipboard").requestId, supported: true, error: "cannot copy /gone: not found" });
    await expect(failed).rejects.toThrow("cannot copy /gone");
    app.close();
  });

  test("clipboard.onChange watches only while a listener is added, and reports when watching cannot start", async () => {
    const bridge = new DeviceBridge();
    const errors: string[] = [];
    const app = createApp(() => <Window />, { bridge, onError: event => errors.push(`${event.source}:${event.error.message}`) });
    await app.ready;
    const watches = () => bridge.commands.filter(command => command.type === "clipboardWatch");
    expect(watches()).toEqual([]);
    const heard: string[] = [];
    const stopFirst = app.clipboard.onChange(change => heard.push(`first ${change.supported}`));
    const stopSecond = clipboard.onChange(() => { heard.push("second"); throw new Error("listener failed"); });
    expect(watches()).toEqual([{ type: "clipboardWatch", watching: true }]);
    bridge.emit({ type: "clipboardChange", supported: true });
    expect(heard).toEqual(["first true", "second"]);
    expect(errors).toEqual(["listener:listener failed"]);
    stopFirst();
    expect(watches()).toHaveLength(1);
    stopSecond();
    stopSecond();
    expect(watches()).toEqual([{ type: "clipboardWatch", watching: true }, { type: "clipboardWatch", watching: false }]);
    bridge.emit({ type: "clipboardChange", supported: true });
    expect(heard).toHaveLength(2);

    // The same listener added twice is two listeners, as Go's OnChange: each removal takes one.
    const twice: string[] = [];
    const listener = () => twice.push("change");
    const stopOne = app.clipboard.onChange(listener);
    const stopTwo = app.clipboard.onChange(listener);
    bridge.emit({ type: "clipboardChange", supported: true });
    expect(twice).toEqual(["change", "change"]);
    stopOne();
    expect(watches()).toHaveLength(3);
    bridge.emit({ type: "clipboardChange", supported: true });
    expect(twice).toHaveLength(3);
    stopTwo();
    expect(watches().at(-1)).toEqual({ type: "clipboardWatch", watching: false });

    // Watching cannot start (macOS, Android, no display): the listener hears why once, and is gone.
    const changes: unknown[] = [];
    const stop = app.clipboard.onChange(change => changes.push(change));
    expect(watches()).toHaveLength(5);
    bridge.emit({ type: "clipboardChange", supported: false, error: "watching the clipboard is not supported on macOS" });
    bridge.emit({ type: "clipboardChange", supported: true });
    expect(changes).toEqual([{ supported: false, error: "watching the clipboard is not supported on macOS" }]);
    stop();
    expect(watches()).toHaveLength(5);
    // The next listener asks again.
    app.clipboard.onChange(() => {});
    expect(watches().at(-1)).toEqual({ type: "clipboardWatch", watching: true });
    expect(() => app.clipboard.onChange(1 as never)).toThrow(TypeError);
    app.close();
  });

  test("vibrate, hapticFeedback, orientation and system bars send their requests and resolve with the answer", async () => {
    const bridge = new DeviceBridge();
    const app = createApp(() => <Window />, { bridge });
    await app.ready;
    const answer = <T extends NativeCommand["type"]>(type: T, extra: Record<string, unknown> = {}) =>
      bridge.emit({ type, requestId: (bridge.last(type) as { requestId: string }).requestId, supported: true, ...extra } as NativeEvent);

    const buzzed = vibrate([200, 100, 200]);
    await tick();
    expect(bridge.last("vibrate").pattern).toEqual([200, 100, 200]);
    answer("vibrate");
    expect(await buzzed).toEqual({ supported: true });
    const single = app.vibrate(50);
    await tick();
    expect(bridge.last("vibrate").pattern).toEqual([50]);
    // A desktop: no vibrator to drive, said so.
    bridge.emit({ type: "vibrate", requestId: bridge.last("vibrate").requestId, supported: false, error: "vibrate is available on Android only" });
    expect(await single).toEqual({ supported: false, error: "vibrate is available on Android only" });
    await expect(app.vibrate([-1])).rejects.toThrow(RangeError);

    const felt = hapticFeedback("confirm");
    await tick();
    expect(bridge.last("hapticFeedback").feedback).toBe("confirm");
    answer("hapticFeedback", { performed: true });
    expect(await felt).toEqual({ supported: true, performed: true });
    await expect(app.hapticFeedback("buzz" as never)).rejects.toThrow(TypeError);

    const locked = lockOrientation("landscape");
    await tick();
    expect(bridge.last("orientation").lock).toBe("landscape");
    answer("orientation");
    expect(await locked).toEqual({ supported: true });
    const unlocked = unlockOrientation();
    await tick();
    expect("lock" in bridge.last("orientation")).toBe(false);
    answer("orientation");
    expect(await unlocked).toEqual({ supported: true });
    await expect(app.lockOrientation("sideways" as never)).rejects.toThrow(TypeError);

    const bars = setSystemBars({ statusBar: false, navigationBar: false, behavior: "immersiveSticky", icons: "light", edgeToEdge: true });
    await tick();
    const command = bridge.last("systemBars");
    expect(command).toEqual({ type: "systemBars", requestId: command.requestId, statusBar: false, navigationBar: false, behavior: "immersiveSticky", icons: "light", edgeToEdge: true });
    answer("systemBars");
    expect(await bars).toEqual({ supported: true });
    await expect(app.setSystemBars({ icons: "blue" as never })).rejects.toThrow(TypeError);
    app.close();
  });

  test("pickMedia resolves with the picked content URIs, which readContent reads", async () => {
    const bridge = new DeviceBridge();
    const app = createApp(() => <Window />, { bridge });
    await app.ready;
    const picked = pickMedia({ media: "image", multiple: true, max: 3 });
    await tick();
    const command = bridge.last("pickMedia");
    expect(command).toEqual({ type: "pickMedia", requestId: command.requestId, media: "image", multiple: true, max: 3 });
    const uris = ["content://media/picker/0/com.android.providers.media.photopicker/media/31"];
    bridge.emit({ type: "pickMedia", requestId: command.requestId, supported: true, uris });
    expect(await picked).toEqual({ supported: true, uris });
    const dismissed = app.pickMedia();
    await tick();
    expect(bridge.last("pickMedia")).toMatchObject({ media: "imageAndVideo", multiple: false });
    bridge.emit({ type: "pickMedia", requestId: bridge.last("pickMedia").requestId, supported: true, uris: [] });
    expect(await dismissed).toEqual({ supported: true, uris: [] });
    await expect(app.pickMedia({ mimeType: "application/pdf" })).rejects.toThrow(TypeError);
    await expect(app.pickMedia({ max: 0 })).rejects.toThrow(RangeError);

    const read = readContent(uris[0]!);
    await tick();
    expect(bridge.last("readContent").uri).toBe(uris[0]);
    bridge.emit({ type: "readContent", requestId: bridge.last("readContent").requestId, supported: true, data: Buffer.from("JPEG").toString("base64") });
    const content = await read;
    expect([content.supported, new TextDecoder().decode(content.data)]).toEqual([true, "JPEG"]);
    await expect(app.readContent("/sdcard/a.jpg")).rejects.toThrow(TypeError);
    app.close();
  });

  test("content shared to the app reaches onShareReceived, the launch's own replayed to later listeners", async () => {
    const bridge = new DeviceBridge();
    const app = createApp(() => <Window />, { bridge });
    await app.ready;
    const early: [SharedContent, boolean][] = [];
    app.onShareReceived((content, event) => early.push([content, event.initial]));
    await tick();
    bridge.emit({ type: "shareReceived", mimeType: "text/plain", text: "https://tarve.dev", subject: "Look", files: [], initial: true });
    expect(early).toEqual([[{ mimeType: "text/plain", text: "https://tarve.dev", subject: "Look", files: [] }, true]]);
    const late: SharedContent[] = [];
    onShareReceived(content => late.push(content));
    await tick();
    expect(late).toEqual([{ mimeType: "text/plain", text: "https://tarve.dev", subject: "Look", files: [] }]);
    bridge.emit({ type: "shareReceived", mimeType: "image/*", files: ["/data/cache/opened/1/a.jpg", "/data/cache/opened/2/b.png"], initial: false });
    expect(early.at(-1)).toEqual([{ mimeType: "image/*", files: ["/data/cache/opened/1/a.jpg", "/data/cache/opened/2/b.png"] }, false]);
    expect(late).toHaveLength(2);
    app.close();
  });

  test("onLifecycleChange hears the current state at once, then each change of the activity once", async () => {
    const bridge = new DeviceBridge();
    const errors: string[] = [];
    const app = createApp(() => <Window />, { bridge, onError: event => errors.push(`${event.source}:${event.error.message}`) });
    await app.ready;
    expect(app.lifecycle()).toBe("active");
    const heard: string[] = [];
    app.onLifecycleChange(() => { throw new Error("a listener that fails"); });
    const stop = app.onLifecycleChange(state => heard.push(`${state} (now ${app.lifecycle()})`));
    app.onLifecycleChange(state => heard.push(`removed before the first: ${state}`))();
    expect(heard).toEqual([]);
    await tick();
    expect(heard).toEqual(["active (now active)"]);
    // Home: pause, then stop; back: start, then resume.
    for (const state of ["inactive", "inactive", "background", "inactive", "active"] as const) bridge.emit({ type: "lifecycle", state });
    expect(heard).toEqual(["active (now active)", "inactive (now inactive)", "background (now background)", "inactive (now inactive)", "active (now active)"]);
    expect(errors).toEqual(Array(5).fill("listener:a listener that fails"));
    // A change before the first call: the listener hears the state once, never the one before it.
    const late: string[] = [];
    app.onLifecycleChange(state => late.push(state));
    bridge.emit({ type: "lifecycle", state: "inactive" });
    await tick();
    expect(late).toEqual(["inactive"]);
    stop();
    bridge.emit({ type: "lifecycle", state: "background" });
    expect(heard).toHaveLength(6);
    expect(app.lifecycle()).toBe("background");
    app.close();
  });

  test("an app started behind another one renders and first hears the activity's state, not active", async () => {
    // Home during the app's boot: the activity is stopped when the first view compiles.
    class StartedBehind extends DeviceBridge {
      lifecycle(): AppLifecycleState { return "background"; }
    }
    const bridge = new StartedBehind();
    const rendered: AppLifecycleState[] = [];
    const app = createApp(() => {
      rendered.push(activeApp().lifecycle());
      return <Window />;
    }, { bridge });
    await app.ready;
    expect(rendered[0]).toBe("background");
    const heard: AppLifecycleState[] = [];
    app.onLifecycleChange(state => heard.push(state));
    await tick();
    expect(heard).toEqual(["background"]);
    // Native sends the state again once the app started: no change. Then back in front.
    bridge.emit({ type: "lifecycle", state: "background" });
    bridge.emit({ type: "lifecycle", state: "active" });
    expect(heard).toEqual(["background", "active"]);
    app.close();
  });

  test("a safeArea event re-renders the views that read viewport().safeArea", async () => {
    const bridge = new DeviceBridge();
    let renders = 0;
    const app = createApp(() => {
      renders++;
      const { safeArea } = viewport();
      return <Window><View id="content" style={{ padding: { top: safeArea.top, bottom: safeArea.bottom } }} /></Window>;
    }, { bridge });
    await app.ready;
    await tick();
    const before = renders;
    const edges = (top: number, bottom: number) => ({ top, right: 0, bottom, left: 0 });
    try {
      bridge.emit({ type: "safeArea", safeArea: edges(24, 320), systemBars: edges(24, 16), displayCutout: edges(0, 0), keyboard: edges(0, 320) });
      await tick();
      expect(renders).toBe(before + 1);
      expect(viewport().insets.keyboard.bottom).toBe(320);
      // The same insets again change nothing.
      bridge.emit({ type: "safeArea", safeArea: edges(24, 320), systemBars: edges(24, 16), displayCutout: edges(0, 0), keyboard: edges(0, 320) });
      await tick();
      expect(renders).toBe(before + 1);
    } finally {
      bridge.emit({ type: "safeArea", safeArea: edges(0, 0), systemBars: edges(0, 0), displayCutout: edges(0, 0), keyboard: edges(0, 0) });
      app.close();
    }
  });

  test("Android open events reach onOpenUrl / onOpenFiles, the launch's own replayed to later listeners", async () => {
    const bridge = new DeviceBridge();
    const app = createApp(() => <Window />, { bridge, protocols: ["myapp"], fileTypes: [{ ext: "note", name: "Note" }] });
    await app.ready;
    const early: [string, OpenEvent][] = [];
    app.onOpenUrl((url, event) => early.push([url, event]));
    await tick();
    bridge.emit({ type: "open", urls: ["myapp://first"], files: [], initial: true });
    expect(early.map(([url, event]) => [url, event.initial])).toEqual([["myapp://first", true]]);

    // Registered after the launch's link arrived: it still gets it, once.
    const late: string[] = [];
    app.onOpenUrl(url => late.push(url));
    await tick();
    expect(late).toEqual(["myapp://first"]);

    const files: string[][] = [];
    app.onOpenFiles(paths => files.push(paths));
    await tick();
    bridge.emit({ type: "open", urls: ["myapp://second"], files: ["/data/cache/opened/1/a.note"], initial: false });
    expect(early.map(([url, event]) => [url, event.initial])).toEqual([["myapp://first", true], ["myapp://second", false]]);
    expect(late).toEqual(["myapp://first", "myapp://second"]);
    expect(files).toEqual([["/data/cache/opened/1/a.note"]]);
    app.close();
  });

  test("a listener removed and added again in one turn hears the launch's link, files and share once", async () => {
    const bridge = new DeviceBridge();
    const app = createApp(() => <Window />, { bridge, protocols: ["myapp"], fileTypes: [{ ext: "note", name: "Note" }] });
    await app.ready;
    bridge.emit({ type: "open", urls: ["myapp://first"], files: ["/data/cache/opened/1/a.note"], initial: true });
    bridge.emit({ type: "shareReceived", mimeType: "text/plain", text: "hi", files: [], initial: true });
    const heard: string[] = [];
    const url = (link: string) => heard.push(link);
    const files = (paths: string[]) => heard.push(...paths);
    const shared = (content: SharedContent) => heard.push(content.text!);
    app.onOpenUrl(url)();
    app.onOpenFiles(files)();
    app.onShareReceived(shared)();
    app.onOpenUrl(url);
    app.onOpenFiles(files);
    app.onShareReceived(shared);
    await tick();
    expect(heard.sort()).toEqual(["/data/cache/opened/1/a.note", "hi", "myapp://first"]);
    app.close();
  });
});
