import { describe, expect, test } from "bun:test";
import { join, resolve } from "node:path";
import { adbDeviceArgs, devPaths, devTarget, goBuildInputs, goReload, goWatchRoot, goWatchRoots, isGoBuildInput, isSourceChange, logcatArgs, packageUid, pushFile, pushReplacing, reloadDevice, watchRoot, watchSaves } from "./android-dev";

describe("tarve dev --target android", () => {
  test("--device wins over ANDROID_SERIAL; neither leaves the choice to adb", () => {
    expect(adbDeviceArgs("emulator-5554", { ANDROID_SERIAL: "R5CW" })).toEqual(["-s", "emulator-5554"]);
    expect(adbDeviceArgs(undefined, { ANDROID_SERIAL: "R5CW" })).toEqual(["-s", "R5CW"]);
    expect(adbDeviceArgs(" ", { ANDROID_SERIAL: "" })).toEqual([]);
    expect(adbDeviceArgs(undefined, {})).toEqual([]);
  });

  test("--target android builds only the device's ABI; an explicit ABI target is kept", () => {
    expect(devTarget(undefined, "x86_64\r\n")).toBe("android-x64");
    expect(devTarget("android", "arm64-v8a\n")).toBe("android-arm64");
    expect(devTarget("android", "armeabi-v7a")).toBe("android");
    expect(devTarget("android-arm64", "x86_64")).toBe("android-arm64");
  });

  test("the bundle is pushed to the app's external files directory, where the dev APK looks", () => {
    expect(devPaths("dev.tarve.devloop")).toEqual({
      directory: "/sdcard/Android/data/dev.tarve.devloop/files/dev",
      bundle: "/sdcard/Android/data/dev.tarve.devloop/files/dev/app.js",
      files: "/sdcard/Android/data/dev.tarve.devloop/files/dev/files",
      library: "/sdcard/Android/data/dev.tarve.devloop/files/dev/libtarveapp.so",
    });
  });

  test("logcat follows only the app's uid when pm reports it", () => {
    const output = "package:dev.tarve.devloop2 uid:10300\r\npackage:dev.tarve.devloop uid:10227\r\n";
    expect(packageUid(output, "dev.tarve.devloop")).toBe("10227");
    expect(packageUid(output, "dev.tarve.other")).toBeUndefined();
    expect(logcatArgs("10227")).toEqual(["--uid=10227", "-v", "tag", "-s", "tarve:*", "AndroidRuntime:E", "libc:F"]);
    expect(logcatArgs(undefined)[0]).toBe("-v");
  });

  test("saves under node_modules, dist, target, .git and editor temp files are ignored", () => {
    expect(isSourceChange("app.tsx")).toBe(true);
    expect(isSourceChange(join("src", "components", "List.tsx"))).toBe(true);
    expect(isSourceChange("targets.ts")).toBe(true);
    expect(isSourceChange(join("node_modules", "x", "index.js"))).toBe(false);
    expect(isSourceChange(join("dist", "App.apk"))).toBe(false);
    expect(isSourceChange("native/target/debug/x.rs")).toBe(false);
    expect(isSourceChange(".git/index")).toBe(false);
    expect(isSourceChange(join(".cache", "x.json"))).toBe(false);
    expect(isSourceChange("app.tsx~")).toBe(false);
    expect(isSourceChange("work/run.log")).toBe(false);
    expect(isSourceChange("native/src/lib.rs")).toBe(false);
    expect(isSourceChange("assets/logo.png")).toBe(true);
  });

  test("watches the app's package directory, else the entry's directory", () => {
    const app = resolve("/work/apps/todo/src/app.tsx");
    expect(watchRoot(app, path => path === resolve("/work/apps/todo/package.json"))).toBe(resolve("/work/apps/todo"));
    expect(watchRoot(app, () => false)).toBe(resolve("/work/apps/todo/src"));
  });

  // The go command's GO_LIST_PACKAGES and GO_LIST_MODULES output (JSON objects one after another,
  // tab-indented) for go/examples/counter, android/arm64, in the module go/ (the watched root).
  // go.mod replaces example.com/lib with ../lib (a cgo package) and example.com/later with
  // ../later, not created yet; the main package embeds `static` and `all:conf/*.json`.
  const root = resolve("/work/go");
  const counter = resolve("/work/go/examples/counter");
  const lib = resolve("/work/lib");
  const later = resolve("/work/later");
  const main = { Path: "example.com/go", Main: true, Dir: root };
  const stream = (values: object[]) => values.map(value => JSON.stringify(value, null, "\t")).join("\n") + "\n";
  const standard = { Dir: resolve("/go/src/embed"), Standard: true, GoFiles: ["embed.go"] };
  const cached = { Path: "golang.org/x/text", Version: "v0.1.0", Dir: resolve("/gomodcache/golang.org/x/text@v0.1.0") };
  const libModule = { Path: "example.com/lib", Version: "v0.0.0", Replace: { Path: "../lib", Dir: lib }, Dir: lib };
  const packages = [
    standard,
    { Dir: join(cached.Dir, "language"), Module: cached, GoFiles: ["language.go"] },
    { Dir: lib, Module: libModule, GoFiles: ["lib.go"], CgoFiles: ["codec.go"], CFiles: ["codec.c"], HFiles: ["codec.h"], IgnoredOtherFiles: ["codec_windows.c"] },
    { Dir: join(root, "tarve"), Module: main, GoFiles: ["app.go"], SFiles: ["asm_arm64.s"], SysoFiles: ["rsrc.syso"], IgnoredGoFiles: ["dl_windows.go"], TestGoFiles: ["app_test.go"] },
    { Dir: counter, Module: main, GoFiles: ["main.go"], IgnoredGoFiles: ["gen.go", "x_windows.go"], TestGoFiles: ["main_test.go"], EmbedPatterns: ["all:conf/*.json", "static"], EmbedFiles: ["conf/app.json", "static/logo.png"] },
  ];
  const modules = stream([main, cached, libModule, { Path: "example.com/later", Version: "v0.0.0", Replace: { Path: "../later", Dir: later }, Dir: later }]);
  const inputs = goBuildInputs(stream(packages), modules);

  test("a Go app rebuilds on the files its listed packages build from, sources new in their directories and go.mod, go.sum and go.work, nothing else", () => {
    for (const input of [join("examples", "counter", "main.go"), join("tarve", "app.go"), join("tarve", "asm_arm64.s"), join("tarve", "rsrc.syso"), "go.mod", "go.sum", "go.work", "go.work.sum",
      join("examples", "counter", "conf", "app.json"), join("examples", "counter", "static", "logo.png"), join("examples", "counter", "static", "css", "site.css"), join("examples", "counter", "conf", ".hidden.json"),
      join("examples", "counter", "view.go"), join("tarve", "new_arm64.s"), join("examples", "counter", "go.mod")]) {
      expect(isGoBuildInput(root, input, inputs)).toBe(true);
    }
    for (const other of [join("examples", "bench", "main.go"), join("examples", "bench", "go.mod"), join("examples", "counter", "x_windows.go"), join("examples", "counter", "gen.go"), join("tarve", "dl_windows.go"),
      join("examples", "counter", "main_test.go"), join("examples", "counter", "view_test.go"), join("node_modules", "zlib", "zlib.h"), join("examples", "counter", ".#main.go"), join("examples", "counter", "_draft.go"),
      join("examples", "counter", "main.go~"), join("examples", "counter", "4913"), join("examples", "counter", ".main.go.swp"), join("bin", "libtarveapp.so"), "run.log", "README.md",
      join("examples", "counter", "static", ".DS_Store"), join("examples", "counter", "static", "_draft.html"), join("examples", "counter", "conf", "notes.txt")]) {
      expect(isGoBuildInput(root, other, inputs)).toBe(false);
    }
    for (const input of ["lib.go", "codec.go", "codec.c", "codec.h", "go.mod"]) expect(isGoBuildInput(lib, input, inputs)).toBe(true);
    expect(isGoBuildInput(lib, "codec_windows.c", inputs)).toBe(false);
  });

  test("an import the go command did not find (`{}` in its listing) makes any Go source in the app's modules an input until it is found", () => {
    const unresolved = goBuildInputs(stream([...packages.slice(0, 3), {}, ...packages.slice(3), {}]), modules);
    expect(isGoBuildInput(root, join("examples", "counter", "main.go"), unresolved)).toBe(true);
    expect(isGoBuildInput(root, join("examples", "newpkg", "newpkg.go"), unresolved)).toBe(true);
    expect(isGoBuildInput(later, "later.go", unresolved)).toBe(true);
    for (const other of [join("examples", "newpkg", "newpkg_test.go"), join("testdata", "x.go"), join(".git", "x.go"), join("_old", "x.go"), "run.log"]) {
      expect(isGoBuildInput(root, other, unresolved)).toBe(false);
    }
    expect(() => goBuildInputs(stream(packages).slice(0, -3), modules)).toThrow();
  });

  test("a Go app's modules outside its watched root are watched too, created or not", () => {
    expect(goWatchRoots(root, inputs)).toEqual([root, lib, later]);
    expect(goWatchRoots(resolve("/work"), inputs)).toEqual([resolve("/work")]);
  });

  test("a watched root not created yet is watched from its nearest existing ancestor, and its creation is a save", () => {
    const existing = new Set([resolve("/"), resolve("/work"), root]);
    const watchers: { directory: string; recursive: boolean; changed: (file: string) => void; failed: () => void; closed: boolean }[] = [];
    const fs = {
      exists: (path: string) => existing.has(path),
      watch: (directory: string, recursive: boolean, changed: (file: string) => void, failed: () => void) => {
        const watcher = { directory, recursive, changed, failed, closed: false };
        watchers.push(watcher);
        return { close: () => { watcher.closed = true; } };
      },
    };
    const open = () => watchers.filter(watcher => !watcher.closed).map(({ directory, recursive }) => [directory, recursive]);
    let roots = [root, later];
    let saved = 0;
    const saves = watchSaves(() => roots, (directory, file) => directory === root ? file === "main.go" : true, () => saved++, fs);
    expect(open()).toEqual([[root, true], [resolve("/work"), false]]);
    watchers[0]!.changed("run.log");
    watchers[0]!.changed("main.go");
    expect(saved).toBe(1);
    existing.add(later);
    watchers[1]!.changed("later");
    expect(open()).toEqual([[root, true], [later, true]]);
    expect(saved).toBe(2);
    existing.delete(later);
    watchers[2]!.failed();
    expect(open()).toEqual([[root, true], [resolve("/work"), false]]);
    roots = [root];
    saves.update();
    expect(open()).toEqual([[root, true]]);
    saves.close();
    expect(open()).toEqual([]);
  });

  test("a Go app watches its workspace or module", () => {
    const module = (path: string) => path === resolve("/work/apps/notes/go.mod");
    expect(goWatchRoot(resolve("/work/apps/notes/cmd/notes"), module, {})).toBe(resolve("/work/apps/notes"));
    expect(goWatchRoot(resolve("/work/apps/notes/cmd/notes/main.go"), module, {})).toBe(resolve("/work/apps/notes"));
    expect(goWatchRoot(resolve("/work/apps/notes/cmd/notes"), () => false, {})).toBe(resolve("/work/apps/notes/cmd/notes"));
    const workspace = (path: string) => module(path) || path === resolve("/work/go.work");
    expect(goWatchRoot(resolve("/work/apps/notes/cmd/notes"), workspace, {})).toBe(resolve("/work"));
    expect(goWatchRoot(resolve("/work/apps/notes/cmd/notes"), workspace, { GOWORK: "off" })).toBe(resolve("/work/apps/notes"));
    expect(goWatchRoot(resolve("/work/apps/notes/cmd/notes"), workspace, { GOWORK: resolve("/elsewhere/dev.work") })).toBe(resolve("/elsewhere"));
  });

  describe("a save reloads the device only for a new, fully delivered build", () => {
    const steps = (hashes: (string | Error)[], fail: { push?: Error; restart?: Error } = {}) => {
      const calls: string[] = [];
      return {
        calls,
        build: async () => {
          const next = hashes.shift()!;
          calls.push("build");
          if (next instanceof Error) throw next;
          return next;
        },
        push: async () => {
          calls.push("push");
          if (fail.push) throw fail.push;
        },
        restart: async () => {
          calls.push("restart");
          if (fail.restart) throw fail.restart;
        },
      };
    };

    test("a failed build or an unchanged output neither pushes nor restarts", async () => {
      const device = { running: "a" };
      const failed = steps([new Error("syntax error")]);
      await expect(reloadDevice(device, failed)).rejects.toThrow("syntax error");
      const unchanged = steps(["a"]);
      expect(await reloadDevice(device, unchanged)).toBe(false);
      expect([...failed.calls, ...unchanged.calls]).toEqual(["build", "build"]);
      expect(device.running).toBe("a");
    });

    test("a new output is pushed, then the app restarted, and becomes the running one", async () => {
      const device = { running: "a" };
      const changed = steps(["b", "b"]);
      expect(await reloadDevice(device, changed)).toBe(true);
      expect(await reloadDevice(device, changed)).toBe(false);
      expect(changed.calls).toEqual(["build", "push", "restart", "build"]);
    });

    test("a failed push or restart is retried by the next save of the same output", async () => {
      const device = { running: "a" };
      await expect(reloadDevice(device, steps(["b"], { push: new Error("device offline") }))).rejects.toThrow("device offline");
      const pushAgain = steps(["b"]);
      expect(await reloadDevice(device, pushAgain)).toBe(true);
      expect(pushAgain.calls).toEqual(["build", "push", "restart"]);
      await expect(reloadDevice(device, steps(["c"], { restart: new Error("am start failed") }))).rejects.toThrow("am start failed");
      const restartAgain = steps(["c"]);
      expect(await reloadDevice(device, restartAgain)).toBe(true);
      expect(restartAgain.calls).toEqual(["build", "push", "restart"]);
    });

    test("a Go build goes beside the dev APK's library path, then over it, before the process restarts; its inputs are listed again only after", async () => {
      const calls: string[][] = [];
      const adb = async (...args: string[]) => { calls.push(args); return ""; };
      const paths = devPaths("dev.tarve.counter");
      let restarting = 0;
      const relist = () => { calls.push(["go", "list"]); };
      const reload = goReload(adb, "/tmp/dev/libtarveapp.so", paths, "dev.tarve.counter/dev.tarve.TarveActivity", async () => "b", () => restarting++, relist);
      expect(await reloadDevice({ running: "a" }, reload)).toBe(true);
      expect(calls).toEqual([
        ["shell", "mkdir", "-p", paths.directory],
        ["push", "/tmp/dev/libtarveapp.so", `${paths.library}.part`],
        ["shell", "mv", `${paths.library}.part`, paths.library],
        ["shell", "am", "start", "-S", "-n", "dev.tarve.counter/dev.tarve.TarveActivity"],
        ["go", "list"],
      ]);
      expect(restarting).toBe(1);
      calls.length = 0;
      const failed = goReload(adb, "/tmp/dev/libtarveapp.so", paths, "dev.tarve.counter/dev.tarve.TarveActivity", async () => { throw new Error("undefined: lib.Run"); }, () => restarting++, relist);
      await expect(reloadDevice({ running: "b" }, failed)).rejects.toThrow("undefined: lib.Run");
      expect(calls).toEqual([["go", "list"]]);
    });

    test("a push cut short leaves the file the app runs as it was", async () => {
      const calls: string[][] = [];
      const adb = async (...args: string[]) => {
        calls.push(args);
        if (args[0] === "push") throw new Error("adb push: device offline");
        return "";
      };
      await expect(pushReplacing(adb, "app.js", "/sdcard/dev/app.js")).rejects.toThrow("device offline");
      expect(calls).toEqual([["shell", "mkdir", "-p", "/sdcard/dev"], ["push", "app.js", "/sdcard/dev/app.js.part"]]);
    });

    test("the first push of a session lands in the dev folder the session removed, though adbd cannot make it (Android 14)", async () => {
      const paths = devPaths("dev.tarve.counter");
      // A device whose adbd fails a push into a missing folder, as Android 14's does under Android/data.
      const folders = new Set(["/sdcard/Android/data/dev.tarve.counter/files"]);
      const files = new Set<string>();
      const adb = async (...args: string[]) => {
        if (args[0] === "push") {
          const folder = args[2]!.slice(0, args[2]!.lastIndexOf("/"));
          if (!folders.has(folder)) throw new Error("adb push: remote secure_mkdirs failed: Operation not permitted");
          files.add(args[2]!);
        } else if (args[1] === "mkdir") {
          for (let folder = args[3]!; folder.startsWith("/sdcard/"); folder = folder.slice(0, folder.lastIndexOf("/"))) folders.add(folder);
        } else if (args[1] === "mv") {
          files.delete(args[2]!);
          files.add(args[3]!);
        }
        return "";
      };
      await pushReplacing(adb, "libtarveapp.so", paths.library);
      await pushFile(adb, "0a1b2c-logo.png", `${paths.files}/0a1b2c-logo.png`);
      expect([...files].sort()).toEqual([`${paths.files}/0a1b2c-logo.png`, paths.library]);
    });

    test("a save that reverts to the running output after a pushed but not restarted build still reloads", async () => {
      const device = { running: "a" };
      await expect(reloadDevice(device, steps(["b"], { restart: new Error("am start failed") }))).rejects.toThrow();
      const revert = steps(["a"]);
      expect(await reloadDevice(device, revert)).toBe(true);
      expect(revert.calls).toEqual(["build", "push", "restart"]);
    });
  });
});
