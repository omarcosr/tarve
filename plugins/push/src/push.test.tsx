import { describe, expect, test } from "bun:test";
import { existsSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { Text, Window, createApp, definePlugin, hostPluginTarget, readPluginManifest, type NativeBridge } from "@tarve/core";
import type { NativeCommand, NativeEvent } from "@tarve/core/protocol";
import { parseXml } from "../../../packages/core/android-libraries";
import { androidPluginManifest } from "../../../packages/core/plugins-build";
import push, { createFakePushTransport, createPushPlugin, type FakePushOptions, type PushMessage, type PushPluginOptions, type TransportCommand } from "./index";
import { parseEvent } from "./transport";

const GOOGLE_SERVICES = {
  project_info: { project_number: "123456789012", project_id: "tarve-push-test" },
  client: [
    { client_info: { mobilesdk_app_id: "1:123456789012:android:aaaa", android_client_info: { package_name: "dev.tarve.other" } }, api_key: [{ current_key: "key-other" }] },
    { client_info: { mobilesdk_app_id: "1:123456789012:android:bbbb", android_client_info: { package_name: "dev.tarve.pushsmoke" } }, api_key: [{ current_key: "key-smoke" }] },
  ],
};

/** An app over a bridge with no window: it answers permission requests and records what the app sends. */
function start(fake: FakePushOptions = {}, plugin: PushPluginOptions = {}, permission: "granted" | "denied" | "prompt" = "granted") {
  const transport = createFakePushTransport(fake);
  const errors: Error[] = [];
  const sent: NativeCommand[] = [];
  let emit!: (event: NativeEvent) => void;
  const bridge: NativeBridge = {
    start(_document, onEvent) { emit = onEvent; onEvent({ type: "ready" }); },
    send(command) {
      sent.push(command);
      if (command.type === "permissions") {
        queueMicrotask(() => emit({ type: "permissions", requestId: command.requestId, results: Object.fromEntries(command.permissions.map(name => [name, permission])) }));
      }
    },
    join() {},
  };
  const plugin_ = createPushPlugin({ transport, ...plugin });
  const app = createApp(() => <Window title="push"><Text>push</Text></Window>, { bridge, plugins: [plugin_], onError: event => { errors.push(event.error); } });
  const client = plugin_.client(app);
  const notified = () => sent.filter((command): command is Extract<NativeCommand, { type: "notify" }> => command.type === "notify");
  return { app, client, transport, errors, emit: (event: NativeEvent) => emit(event), notified };
}

const next = <T,>(subscribe: (listener: (value: T) => void) => unknown) => new Promise<T>(resolve => { subscribe(resolve); });

describe("@tarve/plugin-push with a fake service", () => {
  test("register sends the app's Firebase project and resolves with the device's token", async () => {
    const { app, client, transport } = start({ token: "token-a" });
    await app.ready;
    expect(await client.support()).toEqual({ supported: true, service: "fcm" });
    const tokens: string[] = [];
    await client.onToken(token => tokens.push(token));
    expect(await client.register({ firebase: GOOGLE_SERVICES })).toEqual({ supported: true, service: "fcm", token: "token-a" });
    expect(await client.token()).toBe("token-a");
    expect(tokens).toEqual(["token-a"]);
    expect(transport.commands).toEqual([{
      op: "register", seq: 1,
      firebase: {
        projectId: "tarve-push-test", senderId: "123456789012",
        clients: [{ packageName: "dev.tarve.other", appId: "1:123456789012:android:aaaa", apiKey: "key-other" }, { packageName: "dev.tarve.pushsmoke", appId: "1:123456789012:android:bbbb", apiKey: "key-smoke" }],
      },
    }]);
    expect(await client.register({ firebase: { projectId: "p", senderId: "42", appId: "1:42:android:cc", apiKey: "k" } })).toEqual({ supported: true, service: "fcm", token: "token-a" });
    expect(transport.commands[1]).toEqual({ op: "register", seq: 2, firebase: { projectId: "p", senderId: "42", clients: [{ appId: "1:42:android:cc", apiKey: "k" }] } });
    // The same token again is no change.
    expect(tokens).toEqual(["token-a"]);
  });

  test("Android registration needs the Firebase project; WNS needs none", async () => {
    const fcm = start();
    await expect(fcm.client.register()).rejects.toThrow("register needs options.firebase");
    await expect(fcm.client.register({ firebase: { project_info: { project_number: "1", project_id: "p" }, client: [] } })).rejects.toThrow("lists no Android app");
    await expect(fcm.client.register({ firebase: { projectId: "p", senderId: "abc", appId: "a", apiKey: "k" } })).rejects.toThrow("project number");
    expect(fcm.transport.commands).toEqual([]);
    const wns = start({ service: "wns", token: "https://wns2.notify.windows.com/?token=x" });
    expect(await wns.client.register()).toEqual({ supported: true, service: "wns", token: "https://wns2.notify.windows.com/?token=x" });
    expect(wns.transport.commands).toEqual([{ op: "register", seq: 1 }]);
  });

  test("a failed registration rejects with the service's reason and keeps no token", async () => {
    const { client, transport } = start();
    transport.failNextRegister("SERVICE_NOT_AVAILABLE");
    await expect(client.register({ firebase: GOOGLE_SERVICES })).rejects.toThrow("push: SERVICE_NOT_AVAILABLE");
    expect(await client.token()).toBeUndefined();
    expect((await client.register({ firebase: GOOGLE_SERVICES })).supported).toBe(true);
  });

  test("the service replacing the token reaches onToken and token()", async () => {
    const { client, transport } = start();
    await client.register({ firebase: GOOGLE_SERVICES });
    const refreshed = next<string>(listener => client.onToken(listener));
    transport.refreshToken("token-refreshed");
    expect(await refreshed).toBe("token-refreshed");
    expect(await client.token()).toBe("token-refreshed");
  });

  test("a new token kept from before anyone listened reaches the first onToken listener, once", async () => {
    const service = createFakePushTransport();
    service.refreshToken("kept-token");
    const { app, client } = start({}, { transport: service });
    await app.ready;
    expect(await client.token()).toBe("kept-token");
    const first: string[] = [];
    const second: string[] = [];
    await client.onToken(token => first.push(token));
    await client.onToken(token => second.push(token));
    expect([first, second]).toEqual([["kept-token"], []]);
  });

  test("unregister drops the token at the service", async () => {
    const { client, transport } = start();
    await client.register({ firebase: GOOGLE_SERVICES });
    expect(await client.unregister()).toEqual({ supported: true });
    expect(transport.commands.at(-1)).toEqual({ op: "unregister", seq: 2 });
    expect(transport.token).toBeUndefined();
    expect(await client.token()).toBeUndefined();
  });

  test("register right after unregister, not waiting for it: token() is the registration's", async () => {
    const { client } = start();
    await client.register({ firebase: GOOGLE_SERVICES });
    const unregistering = client.unregister();
    const registering = client.register({ firebase: GOOGLE_SERVICES });
    expect(await unregistering).toEqual({ supported: true });
    // The fake gives each registration after an unregister the next token.
    expect(await registering).toEqual({ supported: true, service: "fcm", token: "fake-token-2" });
    expect(await client.token()).toBe("fake-token-2");
  });

  test("register and unregister called at once take effect in call order, though the service answers the last sent first", async () => {
    // A service that carries out each command as it answers it, the last sent first (FCM's getToken and deleteToken run at once).
    const service = createFakePushTransport();
    const sent: TransportCommand[] = [];
    let heard = () => {};
    const { app, client } = start({}, { transport: { ...service, send(command) { sent.push(command); heard(); } } });
    await app.ready;
    const answer = async (count: number) => {
      for (let answered = 0; answered < count; answered++) {
        while (!sent.length) await new Promise<void>(done => { heard = done; });
        service.send(sent.pop()!);
      }
    };
    const registering = client.register({ firebase: GOOGLE_SERVICES });
    const unregistering = client.unregister();
    await answer(2);
    expect(await registering).toEqual({ supported: true, service: "fcm", token: "fake-token-1" });
    expect(await unregistering).toEqual({ supported: true });
    expect({ service: service.token, token: await client.token() }).toEqual({ service: undefined, token: undefined });
    const unregisteringAgain = client.unregister();
    const registeringAgain = client.register({ firebase: GOOGLE_SERVICES });
    await answer(2);
    expect(await unregisteringAgain).toEqual({ supported: true });
    expect(await registeringAgain).toEqual({ supported: true, service: "fcm", token: "fake-token-2" });
    expect({ service: service.token, token: await client.token() }).toEqual({ service: "fake-token-2", token: "fake-token-2" });
    // A failed one does not hold up the next.
    service.failNextRegister("SERVICE_NOT_AVAILABLE");
    const failing = client.register({ firebase: GOOGLE_SERVICES });
    const after = client.register({ firebase: GOOGLE_SERVICES });
    await answer(2);
    await expect(failing).rejects.toThrow("push: SERVICE_NOT_AVAILABLE");
    expect(await after).toEqual({ supported: true, service: "fcm", token: "fake-token-2" });
  });

  test("a message while the window is active reaches onMessage only", async () => {
    const { app, client, transport, emit, notified } = start();
    await app.ready;
    emit({ type: "windowFocus", focused: true });
    const received = next<PushMessage>(listener => client.onMessage(listener));
    transport.deliver({ id: "m1", data: { order: "42" }, notification: { title: "Order shipped", body: "On its way" }, from: "123456789012", sentAt: 1700000000000 });
    expect(await received).toEqual({ id: "m1", data: { order: "42" }, notification: { title: "Order shipped", body: "On its way" }, from: "123456789012", sentAt: 1700000000000, delivery: "foreground" });
    expect(notified()).toEqual([]);
  });

  test("a message in the background is shown with app.notify and its tap reaches onOpened", async () => {
    const { app, client, transport, emit, notified } = start();
    await app.ready;
    const received = next<PushMessage>(listener => client.onMessage(listener));
    transport.deliver({ id: "m2", data: { title: "Hi", body: "From data", room: "7" } });
    expect(await received).toEqual({ id: "m2", data: { title: "Hi", body: "From data", room: "7" }, notification: { title: "Hi", body: "From data" }, delivery: "background" });
    expect(notified()).toHaveLength(1);
    expect(notified()[0]).toMatchObject({ type: "notify", id: "push:m2", title: "Hi", body: "From data" });
    expect(JSON.parse(notified()[0]!.args!)).toEqual({ id: "m2", data: { title: "Hi", body: "From data", room: "7" } });
    const opened = next<PushMessage>(listener => client.onOpened(listener));
    emit({ type: "notificationClick", id: "push:m2" });
    expect(await opened).toEqual({ id: "m2", data: { title: "Hi", body: "From data", room: "7" }, notification: { title: "Hi", body: "From data" }, delivery: "background" });
    // Clicks on the app's own notifications are not push messages.
    let others = 0;
    await client.onOpened(() => others++);
    emit({ type: "notificationClick", id: "reminder" });
    await app.invoke("push.token");
    expect(others).toBe(0);
  });

  test("data-only messages and backgroundNotifications: false show nothing", async () => {
    const dataOnly = start();
    await dataOnly.app.ready;
    const received = next<PushMessage>(listener => dataOnly.client.onMessage(listener));
    dataOnly.transport.deliver({ id: "d1", data: { sync: "inbox" } });
    expect((await received).notification).toBeUndefined();
    expect(dataOnly.notified()).toEqual([]);
    const quiet = start({}, { backgroundNotifications: false });
    await quiet.app.ready;
    const titled = next<PushMessage>(listener => quiet.client.onMessage(listener));
    quiet.transport.deliver({ id: "t1", notification: { title: "Hidden" } });
    expect((await titled).delivery).toBe("background");
    expect(quiet.notified()).toEqual([]);
  });

  test("messages kept while the app was not running reach the first listener, marked queued", async () => {
    const transport = createFakePushTransport();
    transport.deliver({ id: "q1", data: { n: "1" } }, { queued: true });
    transport.deliver({ id: "q2", data: { n: "2" } }, { queued: true });
    const plugin = createPushPlugin({ transport });
    const app = createApp(() => <Window title="push"><Text>push</Text></Window>, { bridge: { start(_d, onEvent) { onEvent({ type: "ready" }); }, send() {}, join() {} }, plugins: [plugin] });
    await app.ready;
    // Listened late: the kept messages are waiting, in order.
    await plugin.client(app).token();
    const seen: PushMessage[] = [];
    const both = new Promise<void>(resolve => { void plugin.client(app).onMessage(message => { seen.push(message); if (seen.length === 2) resolve(); }); });
    await both;
    expect(seen.map(message => [message.id, message.delivery, message.data.n])).toEqual([["q1", "queued", "1"], ["q2", "queued", "2"]]);
  });

  test("a notification the device showed while the app was closed: its message is queued, its tap asks for it", async () => {
    const service = createFakePushTransport();
    const id = service.showWhileClosed({ id: "c1", data: { chat: "9" }, notification: { title: "New message", body: "Hello" } });
    const { app, client, emit } = start({}, { transport: service });
    const messages: PushMessage[] = [];
    await client.onMessage(message => messages.push(message));
    await app.ready;
    const opened = next<PushMessage>(listener => client.onOpened(listener));
    emit({ type: "notificationClick", id });
    const message: PushMessage = { id: "c1", data: { chat: "9" }, notification: { title: "New message", body: "Hello" }, delivery: "queued" };
    expect(await opened).toEqual(message);
    expect(messages).toEqual([message]);
    expect(service.commands).toEqual([{ op: "opened", id: "c1" }]);
  });

  test("a tap that started the app carries the message in its args (Windows)", async () => {
    const { app, client, transport, emit } = start({ service: "wns" });
    await app.ready;
    const opened = next<PushMessage>(listener => client.onOpened(listener));
    emit({ type: "notificationClick", id: "push:w1", args: JSON.stringify({ id: "w1", data: { doc: "3" }, notification: { title: "Shared" } }) });
    expect(await opened).toEqual({ id: "w1", data: { doc: "3" }, notification: { title: "Shared" }, delivery: "background" });
    expect(transport.commands).toEqual([]);
  });

  test("a listener that throws does not stop the others; its error goes back to the delivery", async () => {
    const { app, client, transport, emit, errors } = start();
    await app.ready;
    await client.onMessage(() => { throw new Error("listener failed"); });
    const received = next<PushMessage>(listener => client.onMessage(listener));
    transport.deliver({ id: "e1", notification: { title: "Still shown" } });
    expect((await received).id).toBe("e1");
    await new Promise<void>(resolve => setImmediate(resolve));
    expect(transport.errors.map(error => (error as Error).message)).toEqual(["listener failed"]);
    // A tap: the app reports what an onOpened listener threw.
    await client.onOpened(() => { throw new Error("opened failed"); });
    emit({ type: "notificationClick", id: "push:e1" });
    expect(errors.map(error => error.message)).toEqual(["opened failed"]);
  });

  test("the notification permission goes through the app's permission flow", async () => {
    const granted = start({}, {}, "granted");
    expect(await granted.client.requestPermission()).toBe("granted");
    const denied = start({}, {}, "denied");
    expect(await denied.client.permission()).toBe("denied");
  });

  test("closing the app stops the service and fails a registration still waiting", async () => {
    const service = createFakePushTransport();
    const sent: TransportCommand[] = [];
    // A service that never answers.
    const { app, client, emit } = start({}, { transport: { ...service, send(command) { sent.push(command); } } });
    await app.ready;
    const waiting = client.register({ firebase: GOOGLE_SERVICES });
    await app.invoke("push.token");
    expect(sent).toHaveLength(1);
    expect(service.started).toBe(true);
    emit({ type: "closed" });
    await expect(waiting).rejects.toThrow("the app closed");
    expect(service.started).toBe(false);
  });

  test("where push cannot work every call says why", async () => {
    const { client, transport } = start({ unsupported: "Linux has no system push service" });
    expect(await client.support()).toEqual({ supported: false, reason: "Linux has no system push service" });
    expect(await client.register({ firebase: GOOGLE_SERVICES })).toEqual({ supported: false, reason: "Linux has no system push service" });
    expect(await client.unregister()).toEqual({ supported: false, reason: "Linux has no system push service" });
    expect(transport.started).toBe(false);
  });

  test("native events are parsed, malformed ones refused", () => {
    const bytes = new TextEncoder().encode(JSON.stringify({ type: "message", message: { id: "n1", data: { a: "b" } }, queued: true }));
    expect(parseEvent(bytes)).toEqual({ type: "message", message: { id: "n1", data: { a: "b" } }, queued: true });
    expect(() => parseEvent(new TextEncoder().encode("[]"))).toThrow("malformed");
  });
});

const manifest = readPluginManifest(join(import.meta.dirname, ".."))!;
const target = hostPluginTarget();
const library = target ? manifest.native[target] : undefined;
const built = !!library && existsSync(library);

describe("@tarve/plugin-push on this host", () => {
  test("the plugin is the package's, at its version", () => {
    const pkg = JSON.parse(readFileSync(join(import.meta.dirname, "../package.json"), "utf8")) as { name: string; version: string };
    expect([push.name, push.version, push.namespace]).toEqual([pkg.name, pkg.version, "push"]);
    expect(manifest.name).toBe(pkg.name);
  });

  test.if(process.platform === "linux")("Linux answers that it has no system push service", async () => {
    const app = createApp(() => <Window title="push"><Text>push</Text></Window>, { bridge: { start(_d, onEvent) { onEvent({ type: "ready" }); }, send() {}, join() {} }, plugins: [push] });
    const support = await push.client(app).support();
    expect(support.supported).toBe(false);
    expect(!support.supported && support.reason).toContain("UnifiedPush");
  });

  test("Android apps get every message through the plugin: FCM's notification delegation is off", () => {
    // What `tarve build` puts in the APK's <application> for an app that depends on the plugin.
    const { application } = androidPluginManifest(join(import.meta.dirname, "../example/android-smoke.tsx"));
    const entries = application.map(entry => parseXml(entry));
    const delegation = entries.find(entry => entry.name === "meta-data" && entry.attributes.some(([name, value]) => name === "android:name" && value === "firebase_messaging_notification_delegation_enabled"));
    expect(delegation?.attributes).toContainEqual(["android:value", "false"]);
  });

  test.if(process.platform === "win32")("Windows without the native library built answers why instead of failing setup", async () => {
    // The package without its library: package.json only, in a directory of its own.
    const directory = mkdtempSync(join(tmpdir(), "tarve-push-"));
    try {
      writeFileSync(join(directory, "package.json"), readFileSync(join(import.meta.dirname, "../package.json")));
      const plugin = definePlugin({ name: push.name, version: push.version, namespace: "push", root: directory, setup: push.setup });
      const app = createApp(() => <Window title="push"><Text>push</Text></Window>, { bridge: { start(_d, onEvent) { onEvent({ type: "ready" }); }, send() {}, join() {} }, plugins: [plugin] });
      const support = await plugin.client(app).support();
      expect(support).toEqual({ supported: false, reason: expect.stringContaining("native library is missing") });
    } finally {
      rmSync(directory, { recursive: true, force: true });
    }
  });

  // An unpackaged process (bun test) has no package identity, which WNS needs.
  test.if(process.platform === "win32" && built)("Windows without package identity answers why through the native library", async () => {
    const app = createApp(() => <Window title="push"><Text>push</Text></Window>, { bridge: { start(_d, onEvent) { onEvent({ type: "ready" }); }, send() {}, join() {} }, plugins: [push] });
    const client = push.client(app);
    const support = await client.support();
    expect(support).toEqual({ supported: false, reason: expect.stringContaining("package identity") });
    expect(await client.register()).toEqual(support as Awaited<ReturnType<typeof client.register>>);
  });
});
