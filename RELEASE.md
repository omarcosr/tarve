# Tarve release policy

Tarve currently ships for **Windows x64 and Linux x64**. The release process is intentionally fail-closed: a release tag must match the product version, and the complete verification gate must pass. The npm package stages both native runtimes so `tarve build --target windows-x64|linux-x64` can cross-compile application executables.

The npm artifact is universal across those two targets: Linux CI builds `libtarve_native.so`, Windows CI builds `tarve_native.dll`, and packaging only proceeds after both are staged. Each runtime includes compatibility metadata with its target, protocol/ABI versions, source fingerprint, and binary hash. Packaging rejects missing, stale, mismatched, or modified runtimes before publishing.

The Android runtimes (`arm64-v8a` and `x86_64`) that `tarve build --target android` packs ship in a package of their own, `@tarve/android-runtime` (`packages/android-runtime`, `<abi>/libtarve_native.so`), which `@tarve/core` lists as a dependency at exactly its version, so `npm install @tarve/core` still brings them. They are apart because npm refuses a tarball that large (0.17.0's `@tarve/core` with them, 213.0 MB, got `E413 Payload Too Large`): no package may reach npm's publish limit, `NPM_TARBALL_LIMIT` in `scripts/npm-tarball-limit.ts` with its basis. `bun run release:build` fails on any tarball it packs at or over it, before the GitHub release is created, and CI's package size budget (`bun scripts/size-budget.ts --package`) on the tarballs it packs, which for `@tarve/core` are the very files the release publishes, and on every package budget in `.github/size-budget.json`.

## License and distribution

- Tarve is licensed under the **Apache License 2.0**. The canonical license text is in `LICENSE`, and package manifests use the SPDX identifier `Apache-2.0`.
- `@tarve/core-internal` and `@tarve/protocol` are private workspace packages for repository organization, but inherit the same Apache-2.0 license.
- The native Rust crate declares `license = "Apache-2.0"` and remains `publish = false`; it is distributed as part of Tarve rather than as an independent crates.io package.
- The automated release-policy gate rejects license drift between the root package, workspace packages, native crate, and the canonical `LICENSE` file.
- The release workflow publishes GitHub release artifacts and then publishes the same verified npm tarball to the npm registry (see *npm publishing* below).

## Version policy

There are three independent version domains:

1. **Product SemVer** — one version (one release train) shared by the root npm package (`@tarve/core`), every package under `packages/` and every official plugin under `plugins/` (each a workspace), their workspace entries in `bun.lock` and their `^<version>` ranges on the Tarve packages they peer on, `@tarve/core`'s exact `<version>` dependency on `@tarve/android-runtime` (in `package.json` and in `bun.lock`), `native/Cargo.toml` and the `tarve_native` entry in `Cargo.lock`, and for each plugin its native crate (`native/Cargo.toml` and its `Cargo.lock` entry) and the version its sources hand `definePlugin`.
2. **JSON protocol version** — a monotonically increasing integer used by serialized TS/Rust messages. It is currently **v75** and is independent from package SemVer.
3. **Native C ABI version** — a monotonically increasing integer for exported FFI function compatibility. It is currently **v16** and is independent from both product SemVer and the JSON protocol.

`bun run release:policy` prints the current protocol and ABI versions; update the two numbers above when it changes them.

Use the version tool rather than editing manifests independently:

```powershell
bun run version:check
bun run version:set -- 0.2.0
```

`bun run release:policy` rejects product-version drift, license-policy drift, protocol mismatches and ABI mismatches.

## Code signing

Tarve is a framework, not an end-user application, so the Tarve release does **not** Authenticode-sign its native runtimes. Signing is the responsibility of each application author: sign the executable produced by `tarve build` with your own certificate (for example `signtool sign /fd SHA256 /tr <timestamp-url> /td SHA256 dist/App.exe`). The published npm tarball is instead protected by npm provenance and by the SHA-256 hashes in `dist/release-manifest.json`.

## Release procedure

1. `bun run version:set -- <semver>` and rename the `## Unreleased` section of `CHANGELOG.md` to `## <semver> — <date>` (`release:policy` rejects a version without its own section). On Windows x64, `bun scripts/link-order.ts` makes the link-order keys again (`native/link-order.keys`, `packages/core/rust-app-link-order.keys`: the functions an app runs up to its first frame, which the Windows x64 release library and `tarve build` of Rust apps put first through rust-lld; Linux, macOS and Windows arm64 link as before); `bun run package:native` warns when under 70% of them still match. Commit and push to `main`; wait for CI to pass. Run the checks CI fails fastest on before pushing: `cargo fmt --manifest-path native/Cargo.toml -- --check`, `bun run check` and `bun run lint`.
2. Tag that commit with exactly `v<semver>` and push the tag: `git tag v0.2.0 && git push origin v0.2.0`.
3. `.github/workflows/release.yml` then, without further input:
   - checks that the tag matches the product version and points to a commit on `main`;
   - requires a successful CI run for the tagged commit (CI runs the full gate on both platforms), waiting for it if it is still running;
   - takes the Windows and Linux runtimes that CI run built and tested (its native jobs keep them for 14 days; re-run CI on an older commit before tagging it) and checks them against the tagged sources before packaging (`TARVE_NATIVE_PREBUILT=1`); builds the Android runtimes from the tag;
   - builds every official plugin's native libraries from the tag, for each target its `package.json` `tarve.native` lists, with `bun scripts/plugin-natives.ts --target <target>` (each plugin's `build:native --target <target>`): Windows in the release job, Linux and Android in jobs of their own that stage them for it; the Linux ones are tested in their job and the Windows ones after packing, before anything is published (`bun run test:plugins`: each plugin's native and Bun tests with its library);
   - packs the universal tarball and verifies it contains exactly the staged Windows and Linux runtimes, no `native/android`, the tagged version and the dependency on `@tarve/android-runtime` at that version; packs `@tarve/android-runtime` with the Android runtimes built from the tag and verifies them; fails when any tarball it packs reaches npm's publish limit (`scripts/npm-tarball-limit.ts`); verifies that every Windows library in the universal tarball (the full one and each variant) has, in the symbol store CI kept beside it (`native/symbols/win32-x64`, `<pdb>/<GUID><age>/<pdb>`), the PDB whose GUID and age its CodeView entry names; packs every other package (each `packages/<name>` that is not private, and each `plugins/<name>`) and checks its name and version, its `^<version>` Tarve peers (a plugin peers on `@tarve/core`), its bins and the very native libraries built for it; writes SHA-256 hashes of all of them to `dist/release-manifest.json`, the packages in publish order;
   - creates the GitHub release with those artifacts and `tarve_native-win32-x64-symbols.zip`, that symbol store: extract it and add `srv*<folder>` to a debugger's symbol path to symbolize crash dumps of any published Windows runtime;
   - publishes to npm from those same tarballs (never repacked), with provenance: every package `dist/release-manifest.json` lists, each after the Tarve packages it depends or peers on (`@tarve/android-runtime`, then `@tarve/core`, then the rest); stable versions as `latest`, prereleases (`v0.2.0-beta.1`) as `next` and as GitHub prereleases. A re-run skips the versions already published. `scripts/npm-publish.ts` publishes a version again, up to 3 attempts in all, only after npm's `TLOG_CREATE_ENTRY_ERROR` "(409) an equivalent entry already exists in the transparency log" ([npm/cli#10078](https://github.com/npm/cli/issues/10078): nothing was published) and only while npm does not show that version; it counts `E409 Cannot publish over previously staged version` as uploaded (npm accepted it and is still processing it) and `E403 You cannot publish over the previously published versions` for that version as published (npm began to show it meanwhile); any other npm error fails the job at once, with npm's output. It then waits, up to 30 minutes after the last upload, until npm shows every version the manifest lists, so the site deploy only starts once they install, and fails naming the versions npm does not show;
   - starts the site deploy (tarve.dev, Cloudflare Workers) in [omarcosr/tarve-website](https://github.com/omarcosr/tarve-website): a `repository_dispatch` (`tarve-release`) runs its `deploy.yml` against the tag. Needs a `WEBSITE_DISPATCH_TOKEN` secret here (fine-grained token, Contents: write on `tarve-website`) and, in `tarve-website`, the `site` environment with the `CLOUDFLARE_API_TOKEN` secret and `CLOUDFLARE_ACCOUNT_ID` variable. Without the token the job warns; then run `deploy.yml` there by hand with `core-ref` = the tag.
4. Check the result: `npm view @tarve/core dist-tags` and `npm view @tarve/android-runtime dist-tags` show the new `latest`, and https://tarve.dev shows the version.

A published npm version cannot be reused: if a release fails after publishing, fix forward with a new patch version.
