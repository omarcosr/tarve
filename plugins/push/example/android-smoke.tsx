// The app plugins/push/scripts/android-smoke.ts installs on an emulator: it records what the
// plugin hands it, one logcat line each (`tarve-push-smoke <json>`, adb logcat -s tarve), while
// the script delivers simulated FCM messages through TarvePushDebugReceiver (a dev APK only).
// It registers with a Firebase project whose API key Firebase refuses, so the answer comes back
// from Firebase's own checks without a network or a real project.
import { Column, Text, Window, createApp, store } from "@tarve/core";
import push from "../src/index.ts";

const ui = store({ lines: [] as string[] });
const log = (kind: string, value: Record<string, unknown> = {}) => {
  const line = JSON.stringify({ kind, ...value });
  console.log(`tarve-push-smoke ${line}`);
  ui.lines = [...ui.lines.slice(-11), line];
};

const app = createApp(() => (
  <Window title="Push smoke">
    <Column style={{ padding: 24, gap: 8 }}>
      <Text>@tarve/plugin-push smoke</Text>
      {ui.lines.map((line, index) => <Text key={index} size={11}>{line}</Text>)}
    </Column>
  </Window>
), { plugins: [push], onError: event => log("error", { source: event.source, event: event.event, message: event.error.message }) });
// Every notification tap the app hears (a cold start's included), and links: the smoke sends one
// after an intent that must not pass for a tap.
app.onNotificationClick(click => log("click", { id: click.id }));
app.onOpenUrl(url => log("url", { url }));

const client = push.client(app);
await client.onMessage(message => log("message", { message }));
await client.onOpened(message => log("opened", { message }));
await client.onToken(token => log("token", { token }));
await app.ready;
log("support", { support: await client.support() });
log("permission", { state: await client.requestPermission() });
const answer = <T,>(promise: Promise<T>) => promise.then(value => ({ value }), (error: Error) => ({ error: error.message }));
log("register", await answer(client.register({ firebase: { projectId: "tarve-push-smoke", senderId: "1234567890", appId: "1:1234567890:android:0123456789abcdef", apiKey: "not-a-firebase-api-key" } })));
log("unregister", await answer(client.unregister()));
log("listening");
