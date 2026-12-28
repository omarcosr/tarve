import { expect, test } from "bun:test";
import { join } from "node:path";
import { androidLinkFlags, buildRustAndroid, ndkEnv } from "./rust-android";

const tools = { clang: "/ndk/bin/clang", clangxx: "/ndk/bin/clang++", ar: "/ndk/bin/llvm-ar" };
const wrapper = (triple: string) => join("/ndk/bin", `${triple}26-clang${process.platform === "win32" ? ".cmd" : ""}`);

test("Cargo's build for an Android ABI gets the NDK's C compilers and linker at the lowest API level, unless the user set them", () => {
  expect(ndkEnv("aarch64-linux-android", tools, {})).toEqual({
    CC_aarch64_linux_android: "/ndk/bin/clang", CXX_aarch64_linux_android: "/ndk/bin/clang++", AR_aarch64_linux_android: "/ndk/bin/llvm-ar",
    CFLAGS_aarch64_linux_android: "--target=aarch64-linux-android26", CXXFLAGS_aarch64_linux_android: "--target=aarch64-linux-android26",
    CARGO_TARGET_AARCH64_LINUX_ANDROID_LINKER: wrapper("aarch64-linux-android"),
  });
  expect(ndkEnv("x86_64-linux-android", tools, { CC_x86_64_linux_android: "/my/clang", CFLAGS_x86_64_linux_android: "-O2", CARGO_TARGET_X86_64_LINUX_ANDROID_LINKER: "/my/ld" })).toEqual({
    CXX_x86_64_linux_android: "/ndk/bin/clang++", AR_x86_64_linux_android: "/ndk/bin/llvm-ar", CXXFLAGS_x86_64_linux_android: "--target=x86_64-linux-android26",
  });
});

test("the app's binary links as the activity's library, exporting what NativeActivity calls, on 16 KB pages", () => {
  expect(androidLinkFlags("/t/exports.map")).toEqual([
    "-C", "link-arg=-shared", "-C", "link-arg=-Wl,-soname,libtarve_native.so",
    "-C", "link-arg=-Wl,--version-script=/t/exports.map", "-C", "link-arg=-Wl,-z,max-page-size=16384", "-C", "link-arg=-Wno-unused-command-line-argument",
  ]);
});

test("a release keystore without its password fails before Cargo's build", async () => {
  const saved = { keystore: process.env.TARVE_ANDROID_KEYSTORE, password: process.env.TARVE_ANDROID_KEYSTORE_PASSWORD };
  process.env.TARVE_ANDROID_KEYSTORE = "/keys/release.jks";
  delete process.env.TARVE_ANDROID_KEYSTORE_PASSWORD;
  try {
    // No crate there: the crate is not even read.
    await expect(buildRustAndroid({ entrypoint: "/no/such/crate", target: "android-arm64" })).rejects.toThrow("TARVE_ANDROID_KEYSTORE_PASSWORD is required with a release keystore.");
  } finally {
    if (saved.keystore === undefined) delete process.env.TARVE_ANDROID_KEYSTORE;
    else process.env.TARVE_ANDROID_KEYSTORE = saved.keystore;
    if (saved.password !== undefined) process.env.TARVE_ANDROID_KEYSTORE_PASSWORD = saved.password;
  }
});
