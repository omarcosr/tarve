import { describe, expect, mock, test } from "bun:test";
import { existsSync, mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import * as os from "node:os";
import { tmpdir } from "node:os";
import { basename, join, resolve } from "node:path";
import { createDeviceRequests } from "./app/device";
import { appConfigDirectory, useAppIdentity, WindowStateStore } from "./window-state";
import type { NativeCommand, NativeEvent, SceneDocument } from "./protocol";
import { createApp, type AppOptions } from "./app";
import type { NativeBridge } from "./bridge";
import { Window } from "./components";
import { fileIcon, moveToTrash, showInFolder, standardDirectories } from "./files";

/** Records commands; the test answers them. */
class FilesBridge implements NativeBridge {
  commands: NativeCommand[] = [];
  private listener?: (event: NativeEvent) => void;
  start(_document: SceneDocument, onEvent: (event: NativeEvent) => void): void {
    this.listener = onEvent;
    onEvent({ type: "ready" });
  }
  send(command: NativeCommand): void { this.commands.push(command); }
  join(): void {}
  emit(event: NativeEvent): void { this.listener?.(event); }
  last<T extends NativeCommand["type"]>(type: T): Extract<NativeCommand, { type: T }> {
    const command = this.commands.findLast(item => item.type === type);
    if (!command) throw new Error(`no ${type} command`);
    return command as Extract<NativeCommand, { type: T }>;
  }
}

async function running(options: Omit<AppOptions, "bridge"> = {}) {
  const bridge = new FilesBridge();
  const app = createApp(() => <Window />, { ...options, bridge });
  await app.ready;
  return { bridge, app };
}

describe("file services", () => {
  test("showInFolder and moveToTrash send absolute paths and resolve with the platform's answer", async () => {
    const { bridge, app } = await running();
    const shown = showInFolder("notes/a.txt");
    const show = bridge.last("showInFolder");
    expect(show).toEqual({ type: "showInFolder", requestId: show.requestId, path: resolve("notes/a.txt") });
    bridge.emit({ type: "showInFolder", requestId: show.requestId, supported: true });
    expect(await shown).toEqual({ supported: true });

    const trashed = app.moveToTrash(resolve("old.log"));
    const trash = bridge.last("moveToTrash");
    expect(trash.path).toBe(resolve("old.log"));
    bridge.emit({ type: "moveToTrash", requestId: trash.requestId, supported: true, error: "the file is in use" });
    expect(await trashed).toEqual({ supported: true, error: "the file is in use" });

    // macOS: the same call, `supported: false`, no exception.
    const mac = moveToTrash("x");
    bridge.emit({ type: "moveToTrash", requestId: bridge.last("moveToTrash").requestId, supported: false, error: "moveToTrash is not available on this platform" });
    expect(await mac).toEqual({ supported: false, error: "moveToTrash is not available on this platform" });
    await expect(app.showInFolder("")).rejects.toThrow(TypeError);
    app.close();
  });

  test("an absolute path goes as written, for native to spell the system's way; a relative one is resolved here", async () => {
    const { bridge, app } = await running();
    const long = `/home/ana/${"a".repeat(200)}/${"b".repeat(200)}/notes.txt`;
    const written = process.platform === "win32"
      ? ["C:/Users/ana/old/../notes.txt", "\\\\?\\C:\\Users\\ana\\notes.txt", "/x/notes.txt", "C:\\Músicas\\ä ☃.txt", long]
      : ["/home/ana/old/../notes.txt", "/home/ana/Músicas/ä ☃.txt", long];
    for (const path of [...written, "notes/../a.txt"]) {
      void app.moveToTrash(path);
      const trash = bridge.last("moveToTrash");
      bridge.emit({ type: "moveToTrash", requestId: trash.requestId, supported: true });
    }
    const sent = bridge.commands.filter(command => command.type === "moveToTrash").map(command => (command as { path: string }).path);
    expect(sent).toEqual([...written, join(process.cwd(), "a.txt")]);
    app.close();
  });

  test("fileIcon asks for a path's or a type's icon at a size and gives pixels an Image takes", async () => {
    const { bridge, app } = await running();
    const rgba = Uint8Array.from({ length: 16 }, (_, index) => index);
    const typed = fileIcon({ extension: ".pdf", size: 2 });
    const command = bridge.last("fileIcon");
    expect(command).toEqual({ type: "fileIcon", requestId: command.requestId, size: 2, extension: ".pdf" });
    // A JSON host answers base64; a host with byte handles, the bytes.
    bridge.emit({ type: "fileIcon", requestId: command.requestId, supported: true, width: 2, height: 2, rgba: Buffer.from(rgba).toString("base64") });
    expect(await typed).toEqual({ supported: true, icon: { rgba, width: 2, height: 2, premultiplied: true } });

    const own = app.fileIcon({ path: "a.txt" });
    const byPath = bridge.last("fileIcon");
    expect([byPath.path, byPath.size, byPath.extension]).toEqual([resolve("a.txt"), 32, undefined]);
    bridge.emit({ type: "fileIcon", requestId: byPath.requestId, supported: true, width: 2, height: 2, rgba });
    expect((await own).icon?.rgba).toEqual(rgba);

    const missing = app.fileIcon({ extension: "zzz" });
    bridge.emit({ type: "fileIcon", requestId: bridge.last("fileIcon").requestId, supported: true, error: "no icon" });
    expect(await missing).toEqual({ supported: true, error: "no icon" });

    const before = bridge.commands.length;
    await expect(app.fileIcon({})).rejects.toThrow(TypeError);
    await expect(app.fileIcon({ path: "a", extension: "b" })).rejects.toThrow(TypeError);
    await expect(app.fileIcon({ extension: "." })).rejects.toThrow(TypeError);
    await expect(app.fileIcon({ extension: "pdf", size: 0 })).rejects.toThrow(RangeError);
    await expect(app.fileIcon({ extension: "pdf", size: 1.5 })).rejects.toThrow(RangeError);
    expect(bridge.commands.length).toBe(before);
    app.close();
  });

  test("standardDirectories adds the app's own folders, named by its identity, under the system's", async () => {
    const { bridge, app } = await running({ appIdentity: { id: "dev.tarve:Notes", name: "Notes" } });
    const directories = { home: "/home/ana", temp: "/tmp", documents: "/home/ana/Documentos", config: "/home/ana/.config", data: "/home/ana/.local/share", cache: "/home/ana/.cache" };
    const asked = standardDirectories();
    bridge.emit({ type: "standardDirectories", requestId: bridge.last("standardDirectories").requestId, supported: true, directories });
    expect(await asked).toEqual({
      supported: true,
      directories: {
        ...directories,
        appConfig: join("/home/ana/.config", "dev.tarve_Notes"),
        appData: join("/home/ana/.local/share", "dev.tarve_Notes"),
        appCache: join("/home/ana/.cache", "dev.tarve_Notes"),
      },
    });
    const unsupported = app.standardDirectories();
    bridge.emit({ type: "standardDirectories", requestId: bridge.last("standardDirectories").requestId, supported: false, error: "standardDirectories is not available on this platform" });
    expect(await unsupported).toEqual({ supported: false, error: "standardDirectories is not available on this platform" });
    app.close();
  });

  test("the app's identity names its config folder and Tarve's files in it, which move there from the package's folder that stays", async () => {
    const base = mkdtempSync(join(tmpdir(), "tarve-config-"));
    const saved = { APPDATA: process.env.APPDATA, XDG_CONFIG_HOME: process.env.XDG_CONFIG_HOME };
    process.env.APPDATA = base;
    process.env.XDG_CONFIG_HOME = base;
    const realOs = { ...os };
    // Bun's os.homedir() keeps the home the process started with, whatever HOME says later.
    if (process.platform === "darwin") mock.module("node:os", () => ({ ...realOs, homedir: () => base }));
    const config = process.platform === "darwin" ? join(base, "Library", "Application Support") : base;
    const notes = join(config, "dev.tarve_Notes");
    const old = join(config, "notes");
    try {
      // The package "notes" kept Tarve's files in a folder of that name, which may be another
      // program's too: Tarve's files move, the rest stays.
      mkdirSync(join(old, "secure-store"), { recursive: true });
      mkdirSync(join(old, "User"), { recursive: true });
      writeFileSync(join(old, "window-state.json"), "{}");
      writeFileSync(join(old, "secure-store", "vault.sealed"), "sealed");
      writeFileSync(join(old, "User", "settings.json"), "another program's");
      useAppIdentity("dev.tarve:Notes", { name: "notes" });
      expect(readFileSync(join(notes, "window-state.json"), "utf8")).toBe("{}");
      expect(readFileSync(join(notes, "secure-store", "vault.sealed"), "utf8")).toBe("sealed");
      expect(readFileSync(join(old, "User", "settings.json"), "utf8")).toBe("another program's");
      expect(existsSync(join(notes, "User"))).toBe(false);
      expect(existsSync(join(old, "window-state.json"))).toBe(false);

      // Both there: the new folder's newer state, the app's own files and logs (crash logs, or
      // another program's) stay.
      mkdirSync(join(old, "logs"), { recursive: true });
      writeFileSync(join(old, "window-state.json"), "older");
      writeFileSync(join(old, "other.json"), "own");
      useAppIdentity("dev.tarve:Notes", { name: "notes" });
      expect(readFileSync(join(notes, "window-state.json"), "utf8")).toBe("{}");
      expect(existsSync(join(old, "logs"))).toBe(true);
      expect(existsSync(join(notes, "logs"))).toBe(false);
      expect(readFileSync(join(old, "other.json"), "utf8")).toBe("own");

      // Files of Tarve's names that are another program's (package "code", as VS Code's folder) stay.
      const code = join(config, "code");
      mkdirSync(join(code, "secure-store"), { recursive: true });
      writeFileSync(join(code, "window-state.json"), JSON.stringify({ windowsState: { lastActiveWindow: {} } }));
      writeFileSync(join(code, "secure-store", "keys.db"), "theirs");
      useAppIdentity("dev.x:Code", { name: "code" });
      expect(existsSync(join(code, "window-state.json"))).toBe(true);
      expect(existsSync(join(code, "secure-store", "keys.db"))).toBe(true);
      expect(existsSync(join(config, "dev.x_Code"))).toBe(false);

      // A folder named after the script is no app's own: nothing moves from it.
      const script = join(config, basename(process.argv[1] ?? process.execPath).replace(/\.[^.]+$/, ""));
      mkdirSync(script, { recursive: true });
      writeFileSync(join(script, "window-state.json"), "{}");
      useAppIdentity("dev.tarve:Other", {});
      expect(existsSync(join(script, "window-state.json"))).toBe(true);
      expect(existsSync(join(config, "dev.tarve_Other"))).toBe(false);

      // A file that cannot move (here a file has the new folder's name) is used where it is,
      // never made anew in the new folder, and moves on a later launch.
      const kept = join(config, "kept");
      const keptNow = join(config, "dev.tarve_Kept");
      const state = { x: 10, y: 20, width: 300, height: 200, maximized: false };
      mkdirSync(kept, { recursive: true });
      writeFileSync(join(kept, "window-state.json"), JSON.stringify({ main: state }));
      writeFileSync(keptNow, "in the way");
      useAppIdentity("dev.tarve:Kept", { name: "kept" });
      rmSync(keptNow);
      const store = new WindowStateStore();
      expect(store.get("main")).toEqual(state);
      store.set("main", { ...state, x: 50 });
      store.flush();
      expect(existsSync(join(keptNow, "window-state.json"))).toBe(false);
      useAppIdentity("dev.tarve:Kept", { name: "kept" });
      expect(new WindowStateStore().get("main")).toEqual({ ...state, x: 50 });
      expect(existsSync(join(keptNow, "window-state.json"))).toBe(true);
      expect(existsSync(join(kept, "window-state.json"))).toBe(false);

      // One folder for all of them: appConfigDirectory, secureStore's and standardDirectories' appConfig.
      const { bridge, app } = await running({ appIdentity: { id: "dev.tarve:Notes", name: "Notes" } });
      expect(appConfigDirectory()).toBe(notes);
      expect(app.secureStore.has("vault")).toBe(true);
      const asked = app.standardDirectories();
      bridge.emit({ type: "standardDirectories", requestId: bridge.last("standardDirectories").requestId, supported: true, directories: { home: base, temp: base, config, data: config, cache: config } });
      expect((await asked).directories?.appConfig).toBe(notes);
      app.close();
    } finally {
      useAppIdentity(undefined);
      if (process.platform === "darwin") mock.module("node:os", () => realOs);
      for (const [name, value] of Object.entries(saved)) {
        if (value === undefined) delete process.env[name];
        else process.env[name] = value;
      }
      rmSync(base, { recursive: true, force: true });
    }
  });

  test("secureStore tells native on Linux where it keeps the sealed bytes, which the keyring files its item under", async () => {
    const { bridge, app } = await running();
    const sealed = app.secureStore.seal("vault", "secret");
    await new Promise(resolve => setTimeout(resolve, 0));
    const command = bridge.last("secureStore");
    // Windows and Android seal the bytes themselves and need no path.
    if (process.platform === "linux") expect(command.file).toEndWith("/secure-store/vault.sealed");
    else expect(command.file).toBeUndefined();
    bridge.emit({ type: "secureStore", requestId: command.requestId, supported: false, error: "no Secret Service on the session bus (GNOME Keyring, KWallet or KeePassXC)" });
    expect(await sealed).toEqual({ supported: false, error: "no Secret Service on the session bus (GNOME Keyring, KWallet or KeePassXC)" });
    app.close();
  });

  test("opens and seals of an alias take turns: open opens what a running seal sealed, a seal waits for a running open", async () => {
    const directory = mkdtempSync(join(tmpdir(), "tarve-secure-"));
    type Asked = { action: string; data?: string; answer: (event: NativeEvent) => void };
    const asked: Asked[] = [];
    let arrived = () => {};
    const device = createDeviceRequests({
      request: command => new Promise(answer => {
        const { action, data } = JSON.parse(JSON.stringify(command)) as { action: string; data?: string };
        asked.push({ action, ...data === undefined ? {} : { data: Buffer.from(data, "base64").toString() }, answer });
        arrived();
      }),
      permissions: async () => ({}),
      send() {},
      report() {},
      secureDirectory: directory,
    });
    const nth = async (index: number): Promise<Asked> => {
      while (asked.length <= index) await new Promise<void>(resolve => { arrived = resolve; });
      return asked[index]!;
    };
    const reply = (item: Asked, data?: string) => item.answer({ type: "secureStore", requestId: "", supported: true, ...data === undefined ? {} : { data: Buffer.from(data).toString("base64") } } as NativeEvent);
    try {
      writeFileSync(join(directory, "vault.sealed"), "earlier");
      const sealing = device.secureStore.seal("vault", "new");
      const opening = device.secureStore.open("vault");
      await Promise.resolve();
      expect(asked.map(item => item.action)).toEqual(["seal"]);
      reply(asked[0]!, "sealed new");
      if (process.platform === "linux") {
        const keep = await nth(1);
        expect(keep).toMatchObject({ action: "keep", data: "sealed new" });
        reply(keep);
      }
      expect(await sealing).toEqual({ supported: true });
      const open = await nth(process.platform === "linux" ? 2 : 1);
      expect(open).toMatchObject({ action: "open", data: "sealed new" });
      reply(open, "new");
      expect(new TextDecoder().decode((await opening).data)).toBe("new");

      // On Linux the seal's keep would remove the item the open is reading.
      const first = asked.length;
      const reading = device.secureStore.open("vault");
      const read = await nth(first);
      expect(read).toMatchObject({ action: "open", data: "sealed new" });
      const resealing = device.secureStore.seal("vault", "newer");
      await Promise.resolve();
      expect(asked.length).toBe(first + 1);
      reply(read, "new");
      expect(new TextDecoder().decode((await reading).data)).toBe("new");
      const reseal = await nth(first + 1);
      expect(reseal).toMatchObject({ action: "seal", data: "newer" });
      reply(reseal, "sealed newer");
      if (process.platform === "linux") reply(await nth(first + 2));
      expect(await resealing).toEqual({ supported: true });
    } finally {
      rmSync(directory, { recursive: true, force: true });
    }
  });

  test.skipIf(process.platform !== "linux")("on Linux the keyring drops a seal's earlier item only once the file names the new one, one seal of an alias at a time", async () => {
    const directory = mkdtempSync(join(tmpdir(), "tarve-secure-"));
    const sent: { action: string; data?: string }[] = [];
    let sealing = 0;
    const device = createDeviceRequests({
      request: async command => {
        const { action, data } = JSON.parse(JSON.stringify(command)) as { action: string; data?: string };
        sent.push({ action, ...data === undefined ? {} : { data: Buffer.from(data, "base64").toString() } });
        // Answered on a later turn, so overlapping seals would interleave.
        await new Promise(resolve => setTimeout(resolve, 0));
        const sealed = action === "seal" ? { data: Buffer.from(`tarve-secret-service:1:${++sealing}`).toString("base64") } : {};
        return { type: "secureStore", requestId: (command as { requestId: string }).requestId, supported: true, ...sealed } as NativeEvent;
      },
      permissions: async () => ({}),
      send() {},
      report() {},
      secureDirectory: directory,
    });
    try {
      const [first, second] = await Promise.all([device.secureStore.seal("vault", "a"), device.secureStore.seal("vault", "b")]);
      expect([first, second]).toEqual([{ supported: true }, { supported: true }]);
      expect(sent).toEqual([
        { action: "seal", data: "a" }, { action: "keep", data: "tarve-secret-service:1:1" },
        { action: "seal", data: "b" }, { action: "keep", data: "tarve-secret-service:1:2" },
      ]);
      expect(readFileSync(join(directory, "vault.sealed"), "utf8")).toBe("tarve-secret-service:1:2");

      // The file cannot be written (its folder is a file): the keyring keeps what the file named.
      sent.length = 0;
      writeFileSync(join(directory, "blocked"), "");
      const blocked = createDeviceRequests({
        request: async command => {
          const { action } = JSON.parse(JSON.stringify(command)) as { action: string };
          sent.push({ action });
          return { type: "secureStore", requestId: (command as { requestId: string }).requestId, supported: true, ...action === "seal" ? { data: Buffer.from("tarve-secret-service:1:9").toString("base64") } : {} } as NativeEvent;
        },
        permissions: async () => ({}),
        send() {},
        report() {},
        secureDirectory: join(directory, "blocked", "store"),
      });
      await expect(blocked.secureStore.seal("vault", "c")).rejects.toThrow();
      expect(sent).toEqual([{ action: "seal" }, { action: "keep" }]);

      sent.length = 0;
      expect(await device.secureStore.delete("vault")).toEqual({ supported: true });
      expect(sent).toEqual([{ action: "delete", data: "tarve-secret-service:1:2" }]);
      expect(existsSync(join(directory, "vault.sealed"))).toBe(false);
    } finally {
      rmSync(directory, { recursive: true, force: true });
    }
  });
});
