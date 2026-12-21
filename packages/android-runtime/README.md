# @tarve/android-runtime

The Tarve runtime for Android, `<abi>/libtarve_native.so` for `arm64-v8a` and `x86_64`, which
`tarve build --target android` packs into an APK or App Bundle beside the app. It is a dependency
of [`@tarve/core`](https://www.npmjs.com/package/@tarve/core) at the same version, so
`npm install @tarve/core` (or `bun add @tarve/core`) brings it: nothing to install or import
yourself. It ships apart from `@tarve/core` only because the npm registry refuses a package as
large as both together.

`TARVE_ANDROID_NATIVE` (a directory with `<abi>/libtarve_native.so`) overrides it. In a source
checkout of Tarve, `bun run build:native:android` builds the runtimes into `native/android`, which
`tarve build` uses instead.
