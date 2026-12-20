# @tarve/plugin-push

Remote push notifications for [Tarve](https://github.com/omarcosr/tarve) apps: Firebase Cloud Messaging (FCM) on Android, the Windows Push Notification Service (WNS) for packaged Windows apps.

```tsx
import { createApp } from "@tarve/core";
import push from "@tarve/plugin-push";
import googleServices from "./google-services.json";

const app = createApp(View, { plugins: [push] });
const client = push.client(app);

await client.onMessage(message => console.log(message.delivery, message.data));  // every message
await client.onOpened(message => openThread(message.data.thread));               // a tap on one
await client.onToken(token => sendToMyServer(token));                            // first registration and refreshes

await client.requestPermission();                       // Android 13+ asks; "granted" elsewhere
const registration = await client.register({ firebase: googleServices });
if (registration.supported) sendToMyServer(registration.token);
else console.log(registration.reason);                  // why push cannot work here
```

| Platform | Service | Status |
| --- | --- | --- |
| Android | FCM (needs Google Play services on the device) | supported |
| Windows, packaged (MSIX) | WNS (`Windows.Networking.PushNotifications`) | supported |
| Windows, unpackaged | — | `{ supported: false, reason }`: WNS channels need package identity |
| Linux | — | `{ supported: false, reason }`: there is no system push service |
| macOS | — | `{ supported: false, reason }`: not a target of this plugin (it would need APNs) |

Unsupported platforms never pretend: `support()` and `register()` answer `{ supported: false, reason }`, `unregister()` the same.

## API

`push.client(app)` (or `app.invoke("push.<command>", …)`):

- `support()`: `{ supported: true, service: "fcm" | "wns" }` or `{ supported: false, reason }`.
- `permission()`, `requestPermission()`: the notification permission through the app's permission flow (`app.checkPermissions` / `app.requestPermissions` with `POST_NOTIFICATIONS`): Android 13+ shows the system prompt; earlier Android versions and desktops answer `"granted"`. Messages still arrive without it; Android just does not show their notifications.
- `register({ firebase? })`: registers the device and resolves with `{ supported: true, service, token }`. The token (FCM registration token, WNS channel URI) is what the app's server sends to. Android needs `firebase`: the app's `google-services.json` (parsed; the client whose package name is the app's id is used) or `{ projectId, senderId, appId, apiKey }`. Rejects with the service's reason when registration fails. Call it at every start: FCM keeps the token, WNS may hand out a new channel URI.
- `unregister()`: deletes the token at the service (FCM `deleteToken`, closes the WNS channel); nothing arrives until `register` again. Closing the app does not: on Windows it only stops listening on the channel, whose URI stays valid for the app's server.
- `token()`: the token of the last registration or refresh.
- `onMessage(listener)`: every message, `{ id, data, notification?, from?, sentAt?, delivery }`. `delivery` is `"foreground"` (the app's window was active), `"background"` (the app ran without an active window) or `"queued"` (it arrived while the app was not running and was kept for this run). Messages that arrived before the first listener are handed to it first.
- `onOpened(listener)`: a tap on a push message's notification, with the message.
- `onToken(listener)`: the token changed (first registration, FCM `onNewToken`, a new WNS channel). A new token no listener heard (one FCM issued while the app was not running) reaches the first listener added after it.

Each `on…` returns a function that removes the listener. A listener that throws does not stop the others; the error reaches the app's `onError`.

`createPushPlugin({ backgroundNotifications?, transport? })` makes a configured plugin: `backgroundNotifications: false` stops it from showing background messages itself; `transport` replaces the platform's service (tests: `createFakePushTransport()`, below).

### What happens to a message

- **App in front**: `onMessage` with `delivery: "foreground"`; nothing is shown. Show it yourself if you want to.
- **App running in the background** (Android: the activity is stopped but the process and the app's JavaScript run; Windows: no active window): `onMessage` with `delivery: "background"`, and a message with a title is shown with `app.notify` (id `push:<message id>`, the message in its `args`). Its tap reaches `onOpened`, through the core's notification activation (on Windows also when the tap starts the app again: the message travels in the toast's arguments).
- **App not running** (Android): FCM starts the app's process for the message; the plugin's Java keeps it and, when it has a title (FCM's notification, or `title`/`body` data keys), shows it with Tarve's notifications (id `push:<message id>`). Its tap starts the app, and `onOpened` gets the message; every kept message, data-only ones included, reaches `onMessage` with `delivery: "queued"` at the next start (at most 100 are kept). The plugin turns off FCM's notification delegation (manifest meta-data `firebase_messaging_notification_delegation_enabled` = false), so Google Play services never shows a notification message in the app's place, bypassing the plugin. What it keeps lives in the app's `no_backup` directory: Android backups and device transfers leave it out, so a restored app gets no token or message of another device.
- **Data-only messages** wake the app's handler where the platform allows: on Android a high-priority data message reaches `onMessage` at once while the app's JavaScript runs (in front or in the background); while the app is not running the process is started, but a Tarve app's JavaScript runs with its activity, so the message is kept for the next start. On Windows a raw notification reaches `onMessage` while the app runs; while it does not, Windows would need a background task, which a Tarve app does not declare, so raw notifications sent then are lost.
- **Windows toasts** sent through WNS: while the app runs, the plugin cancels Windows' own toast and handles it as above. While it does not run, Windows shows the toast itself; its tap starts the app, but the message does not reach `onOpened` (Tarve's MSIX declares no toast activator).

## What an app developer must configure

### Android (FCM)

1. Create a Firebase project and add an Android app whose package name is your app's id (`tarve build --app-id` / package.json `tarve.appId`).
2. Download `google-services.json` and pass it (or its four values) to `register({ firebase })`. Tarve does not run the Gradle Google Services plugin: the configuration reaches Firebase at run time, so `register` must run before FCM can deliver (the plugin remembers the project for later starts).
3. Your server sends with the FCM HTTP v1 API (a service account of the project) to the token `register` returned. Send `notification` messages (title, body) for what should be shown while the app is not running, data for the rest, `android.priority: "high"` for data that must arrive at once.
4. Build the plugin's library for the APK's ABIs (`bun run build:native:android` here, or `bun run build:native --target android-arm64 --target android-x64`: cargo-ndk and the Android NDK) and add `@tarve/plugin-push` to the app's dependencies; `tarve build --target android*` packs its Java, the Firebase Messaging 24.1.2 libraries (downloaded from Google Maven / Maven Central once into the Tarve cache, each checked against its pinned SHA-256) and its manifest entries.

The device needs Google Play services (phones with the Play Store, emulator images "Google APIs"/"Google Play"); without them `support()` answers why. `--runtime bun` on Android runs the app's JavaScript in another process and cannot reach FCM (`support()` says so).

### Windows (WNS)

1. Package the app as an MSIX (`tarve package --format msix`) or register a package with external location: WNS channels need package identity. Unpackaged, `support()` answers why.
2. Associate the app with a Microsoft Store / Partner Center app reservation (its package identity name and publisher must be the reservation's) or configure WNS through Microsoft Entra ID; your server gets an access token for that identity and POSTs to the channel URI `register` returned (`X-WNS-Type: wns/raw` for data, `wns/toast` for a toast).

The Windows App SDK's `PushNotificationManager` also works unpackaged, but needs the Windows App SDK runtime installed beside the app and an Entra app id; this plugin does not use it.

### Linux

No system push service exists. [UnifiedPush](https://unifiedpush.org/) (a distributor app such as ntfy relays messages over D-Bus) is the likely way to add one later; it is not implemented.

## Tests and verification

`createFakePushTransport()` stands in for the service: `deliver(message)`, `refreshToken(token)`, `failNextRegister(reason)`, `showWhileClosed(message)` and the recorded `commands`, so an app's own push handling can be tested without a device.

What was verified, without any Firebase project or WNS registration:

- `bun test plugins/push` on Windows and Linux: every flow of the plugin against the fake transport (register with google-services.json or the four values, failures, token refresh, unregister, foreground, background with `app.notify` and its tap, data-only, messages kept while closed, a cold-start tap, Windows activation arguments, listener errors, the permission flow, closing the app), the native event parser, a new token replayed to a late `onToken` listener, and per host: Linux's answer, the manifest entry that turns off FCM's notification delegation, and on Windows the answer without the native library built and the native library's answer for an unpackaged process.
- `cargo test` in `native/` on Windows and Linux: the C ABI (buffer answers, refused commands, payloads to data), on Windows also the unpackaged answer and the WNS channel's lifetime against a fake service (closing the app only stops listening; an `unregister` or close while a channel is still being created leaves none registered; with two registrations and an `unregister` between them, whichever open finishes first, nothing closes the URI the later registration returned: one worker thread runs every channel operation in the order the app asked); clippy `-D warnings` clean on both; the arm64-v8a and x86_64 Android builds compile without warnings.
- `bun run smoke:android-push` on an Android 15 emulator (Google APIs image): simulated FCM deliveries through `TarvePushDebugReceiver`, which hands FCM's intent extras to the same `TarvePush.handle` that `TarvePushService` calls for real messages, proving end to end: a foreground message (onMessage only, nothing shown), an intent any app could send naming the old tap action reporting no tap, a new token (onToken), a background message (onMessage, shown with `app.notify`, a real tap in the notification shade reaching onOpened), and with the app's process killed a titled and a data-only message (shown and kept by the Java side in `no_backup`; the tap starts the app and both arrive as `queued`, the tapped one through onOpened exactly once), and a notification shown by a later process leaving the one an earlier process showed. Registration reaches Firebase, whose own checks refuse the smoke's fake API key.
- `bun run smoke:runtime-parity plugin-push`: the native library's answer is the same on Bun, Node.js and txiki.js executables.

Not verified (no developer accounts): a real FCM token and delivery from Google's servers, the SDK's own hand-over of a real message to `TarvePushService` (Firebase's `FirebaseInstanceIdReceiver` starting the `MESSAGING_EVENT` service, which the smoke's receiver stands in for), WNS channel creation and delivery (raw and toast) in a packaged app, toast taps after Windows showed a WNS toast itself, and macOS (not a target).

`TarvePushDebugReceiver` only acts in a debuggable APK (`tarve dev`'s builds) and only takes broadcasts from adb (it requires the `DUMP` permission, which no app holds):

```sh
adb shell am broadcast -n <app id>/dev.tarve.push.TarvePushDebugReceiver \
  --es google.message_id m1 --es gcm.n.e 1 --es gcm.notification.title Hello --es key value
adb shell am broadcast -n <app id>/dev.tarve.push.TarvePushDebugReceiver \
  --es action com.google.firebase.messaging.NEW_TOKEN --es token t1
```

## Example

`example/demo.tsx` registers and lists messages and taps; `example/android-smoke.tsx` is the app the Android smoke drives (`scripts/android-smoke.ts`).

## Native library

`native/` is a standalone cdylib (its own `[workspace]`): `bun run build:native [--target win32-x64|android-arm64|android-x64 …]` builds it where `tarve.native` points (win32-x64 by default on Windows; the Android targets need cargo-ndk and the NDK, as `bun run build:native:android` does for both). Its C ABI (`push_abi_version`, `push_support`, `push_start`, `push_command`, `push_stop`) takes JSON commands and answers with JSON events on the plugin channel `push` (`tarve_plugin_emit`). On Android it bridges to the plugin's Java (`android/java`) through JNI; the Java side loads the library at process start (`TarvePushInit`) so FCM deliveries reach it with or without the app's JavaScript.
