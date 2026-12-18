/**
 * Device services as plain functions: they act through the running app (the one rendering or
 * handling an event, else the last created), like `app.share(...)` and the others on
 * `AppHandle`. The same call and result shape on every OS: `{ supported: false }` where the
 * platform has none (Linux: all three; location and biometrics need a fix source / Hello).
 *
 * Tests and CI: start the app with `TARVE_DEVICE=fake` in its environment and the native
 * library answers every request deterministically (same on Bun, Node and txiki) instead of
 * opening the share UI, a location source or a biometric prompt: `share` is shown (a missing
 * file is an error); fixes at -23.5505, -46.6333 (accuracy 5 m with `highAccuracy`, else 50 m),
 * a watch sends three fixes 50 ms apart; `timeoutMs: 0` times out; `authenticate` succeeds
 * unless the reason contains `[fake:<code>]` (e.g. `[fake:canceled]`); `recognizeSpeech` hears
 * "comprar pão amanhã" (partials word by word) and answers once stopped. See native/src/device/fake.rs.
 */
import type { AppHandle } from "./app";
import type { AppClipboard } from "./app/types";
import type { KeepAlive, KeepAliveOptions, SecureStore, AuthenticateOptions, AuthenticateResult, PositionOptions, PositionResult, ShareOptions, ShareResult, SpeechOptions, SpeechSession, DeviceResult, HapticFeedbackKind, HapticFeedbackResult, OrientationLock, PickMediaOptions, PickMediaResult, ReadContentResult, SystemBarsOptions } from "./app/device";
import type { ShareReceivedListener } from "./app/share-received";

export type { KeepAlive, KeepAliveOptions, KeepAliveResult, SecureStore, SecureStoreResult, SecureStoreOpenResult, AuthenticateOptions, AuthenticateResult, AuthErrorCode, GeoErrorCode, GeoPosition, PositionOptions, PositionResult, ShareOptions, ShareResult, SpeechErrorCode, SpeechOptions, SpeechResult, SpeechSession, DeviceResult, HapticFeedbackKind, HapticFeedbackResult, OrientationLock, PickMediaOptions, PickMediaResult, ReadContentResult, SystemBarsOptions } from "./app/device";
export type { SharedContent, ShareReceivedEvent, ShareReceivedListener } from "./app/share-received";

const ACTIVE_APP_KEY = Symbol.for("tarve.activeApp");

/** The app rendering or handling an event, else the last created. */
export function activeApp(): AppHandle {
  const app = (globalThis as Record<symbol, AppHandle | undefined>)[ACTIVE_APP_KEY];
  if (!app) throw new Error("No Tarve app is running: create one with createApp before calling device APIs");
  return app;
}

/** The system share sheet: Android's chooser (files through a private content provider), the Windows share UI. */
export async function share(options: ShareOptions): Promise<ShareResult> {
  return activeApp().share(options);
}

/** One location fix; asks for the location permission first (Android). */
export async function getCurrentPosition(options?: PositionOptions): Promise<PositionResult> {
  return activeApp().getCurrentPosition(options);
}

/** Location fixes about every second until the returned function is called. */
export function watchPosition(callback: (result: PositionResult) => void, options?: Pick<PositionOptions, "highAccuracy">): () => void {
  return activeApp().watchPosition(callback, options);
}

/** Dictation: Android's SpeechRecognizer, with partial results and the microphone level. */
export function recognizeSpeech(options?: SpeechOptions): SpeechSession {
  return activeApp().recognizeSpeech(options);
}

/** A biometric (or device credential) check: Android BiometricPrompt, Windows Hello. */
export async function authenticate(options: AuthenticateOptions): Promise<AuthenticateResult> {
  return activeApp().authenticate(options);
}

/** Keeps the app running in the background while held (Android: a foreground service and its notification). */
export function keepAlive(options?: KeepAliveOptions): KeepAlive {
  return activeApp().keepAlive(options);
}

/** Content other apps share with this one (Android's share sheet), through the running app. */
export function onShareReceived(listener: ShareReceivedListener): () => void {
  return activeApp().onShareReceived(listener);
}

/** Android's vibrator plays `pattern` (ms, vibrating and pausing in turn). */
export async function vibrate(pattern: number | readonly number[]): Promise<DeviceResult> {
  return activeApp().vibrate(pattern);
}

/** A system haptic (Android `HapticFeedbackConstants`). */
export async function hapticFeedback(feedback: HapticFeedbackKind): Promise<HapticFeedbackResult> {
  return activeApp().hapticFeedback(feedback);
}

/** Locks the screen to an orientation (Android). */
export async function lockOrientation(lock: OrientationLock): Promise<DeviceResult> {
  return activeApp().lockOrientation(lock);
}

/** Lets the screen rotate with the device again (Android). */
export async function unlockOrientation(): Promise<DeviceResult> {
  return activeApp().unlockOrientation();
}

/** The status and navigation bars: shown, hidden, immersive sticky, their icons, and edge-to-edge layout (Android). */
export async function setSystemBars(options: SystemBarsOptions): Promise<DeviceResult> {
  return activeApp().setSystemBars(options);
}

/** The system photo picker (Android): the `content://` URIs picked. */
export async function pickMedia(options?: PickMediaOptions): Promise<PickMediaResult> {
  return activeApp().pickMedia(options);
}

/** A `content://` URI's bytes (Android). */
export async function readContent(uri: string): Promise<ReadContentResult> {
  return activeApp().readContent(uri);
}

/** Sends the app to the background (Android), else minimizes its window. */
export function moveToBackground(): void {
  activeApp().moveToBackground();
}

/** The system clipboard, through the running app (`app.clipboard`). */
export const clipboard: AppClipboard = {
  readText: () => activeApp().clipboard.readText(),
  writeText: (text, options) => activeApp().clipboard.writeText(text, options),
  readHtml: () => activeApp().clipboard.readHtml(),
  writeHtml: (html, options) => activeApp().clipboard.writeHtml(html, options),
  readImage: () => activeApp().clipboard.readImage(),
  writeImage: (image, options) => activeApp().clipboard.writeImage(image, options),
  readFiles: () => activeApp().clipboard.readFiles(),
  writeFiles: (paths, options) => activeApp().clipboard.writeFiles(paths, options),
  onChange: listener => activeApp().clipboard.onChange(listener),
};

/** Secrets only this app on this device can open: Android Keystore, Windows DPAPI, the Linux keyring (Secret Service). */
export const secureStore: SecureStore = {
  seal: (alias, data) => activeApp().secureStore.seal(alias, data),
  open: alias => activeApp().secureStore.open(alias),
  has: alias => activeApp().secureStore.has(alias),
  delete: alias => activeApp().secureStore.delete(alias),
};
