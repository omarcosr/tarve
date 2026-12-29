# create-tarve

Scaffold a new [Tarve](https://github.com/omarcosr/tarve) app.

```sh
bun create tarve my-app
npm create tarve@latest my-app
# or: bunx create-tarve my-app / npx create-tarve my-app
```

Missing answers are prompted for (directory, template, runtime). Flags skip the prompts:

```sh
bun create tarve my-app --template tailwind --runtime bun --yes
npm create tarve@latest my-app -- --template svelte --runtime node --yes
```

| Option | |
| --- | --- |
| `-t, --template <name>` | `basic`, `tailwind`, `svelte`, `tray`, `rust` |
| `-r, --runtime bun\|node` | scripts, `@types/*` and `engines` for Bun 1.4+ or Node.js 26.10+ (default: the runtime running create-tarve) |
| `--title <title>` | display name (default: from the directory name) |
| `--tarve-path <dir>` | `rust` template: take the tarve crate from a Tarve checkout by path (default: git, this release's tag; releases up to 0.17.3 have no Rust crates, so with them it is required) |
| `-y, --yes` | never prompt; defaults are `basic` and the launching runtime |
| `-f, --force` | write into a non-empty directory (existing files with the same names are overwritten) |

## Templates

- **basic**: a counter with `Window`, `Column`, `Text` and `Button`.
- **tailwind**: the counter styled with Tailwind CSS 4 classes (compiled natively by `@tarve/core`) and a light/dark switch.
- **svelte**: a Svelte 5 counter through `@tarve/svelte` (`app.ts` + `App.svelte`; Bun projects get a `bunfig.toml` preload).
- **tray**: a system tray app with a menu, notifications and hide-on-close.
- **rust**: the counter in Rust (`src/main.rs`, the tarve crate's `view!`): one executable with Tarve's native runtime linked in, no JavaScript and no package.json. `cargo run` works at once and needs only Rust; `tarve dev .`, `tarve build .` and `tarve package .` (the `tarve` command of the `@tarve/core` npm package, on Node.js 26.10+ or Bun 1.4+: `npm install -g @tarve/core` or `bun add -g @tarve/core` once, or `npx @tarve/core dev .` / `bunx @tarve/core dev .` without installing) read the app's name, icon and appId from `[package.metadata.tarve]` in `Cargo.toml`. `tarve dev .` applies edits of `view!` markup to the running app and rebuilds and restarts it on any other save; `--target android` builds, runs or develops the same crate on Android (the NDK and `rustup target add aarch64-linux-android` needed). In `view!` markup, text holding `//` (a URL) goes in braces, `{"https://…"}`: Rust reads `//` as a comment. Data that changes under the same key just works, as in TSX: the items of a `List`, `<For>` or `Table` are of a type that derives `Clone` and `PartialEq`, and a row whose item changed renders again with it, keeping focus, typed text and its components' state. In `view!`, build a part where the markup shows it (`<Row>{on.then(|| field("a"))}{field("b")}</Row>`) or as a component, not in a `let` before the markup: a region or list row built again tells parts built before the markup apart by the order they were built in, so a part left out hands its nodes and state to the next (TSX tells them apart by their place in the markup). The `Cargo.toml` carries the `[patch.crates-io]` entries of Tarve's runtime (Cargo reads patches only from the app's own workspace) and the release profile (fat LTO, stripped), whose commented `panic = "abort"` line makes the executable about 4 MB smaller at the cost of any panic ending the app (no `<ErrorBoundary>`, `on_error` or runtime guard then catches one; the Tarve README's Rust runtime section lists them); `.cargo/config.toml` links the C runtime statically on Windows. On Windows x64, `tarve build .` and `tarve package .` link the executable with the toolchain's rust-lld, the functions an app runs up to its first frame first, so that a cold start reads fewer of its pages from the disk (without rust-lld, or with a linker of your own in Cargo's configuration, Cargo's link stays); Windows on arm64, Linux, macOS, `cargo run` and `tarve dev` link as Cargo does. `tarve package . --format setup` needs a `[package.metadata.tarve.installer]` table in `Cargo.toml` (the template's is commented out) and refuses without it: with it, every Windows `tarve build .` makes the app's own executable its installer (the tarve crate's `installer` feature, no JavaScript runtime), and the setup is that executable under the setup's name. The `.deb` and `.rpm` declare the system libraries the executable links to, read from its ELF (`libc6 (>= <its newest GLIBC_ version>)`, `libfontconfig1`, ...).

Every JavaScript project gets a `package.json` with `@tarve/core` and the scripts `dev` (`tarve dev`), `start` (`tarve run`), `build` (`tarve build`) and `typecheck`, the README's `tsconfig.json`, a `.gitignore` and a `README.md`.

No dependencies: the CLI is one ESM file using `node:readline`, so it runs on Node.js 26.10+ and Bun.
