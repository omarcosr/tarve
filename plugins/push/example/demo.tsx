// Demo app of @tarve/plugin-push: asks for the notification permission, registers, shows the
// token to send to and every message and tap as they come.
// Android: fill FIREBASE with your Firebase project's Android app (or import its
// google-services.json), build the plugin's library (README) and
//   bun ../../../packages/core/cli.ts build demo.tsx --target android-arm64 --app-id <your package>
// Windows: WNS needs package identity (an MSIX build of the app); `tarve run demo.tsx` shows why
// it is unsupported unpackaged. Linux and macOS show why they have no push.
import { Button, Column, Text, Window, createApp, store } from "@tarve/core";
import push, { type FirebaseConfig, type PushMessage } from "../src/index.ts";

/** Firebase console → Project settings → your Android app (the package name must be the app's --app-id). */
const FIREBASE: FirebaseConfig = { projectId: "", senderId: "", appId: "", apiKey: "" };

const ui = store({ status: "", token: "", log: [] as string[] });
const describe = (message: PushMessage) => `${message.delivery} ${message.id}: ${message.notification?.title ?? ""} ${JSON.stringify(message.data)}`;
const add = (line: string) => { ui.log = [line, ...ui.log.slice(0, 19)]; };

const app = createApp(() => (
  <Window title="Push demo" width={560} height={640}>
    <Column padding={24} gap={12}>
      <Text size={15}>{ui.status}</Text>
      <Button onClick={() => void registerDevice()}>Register</Button>
      <Button variant="outline" onClick={() => void client.unregister().then(() => { ui.token = ""; add("unregistered"); }, (error: Error) => add(error.message))}>Unregister</Button>
      <Text size={12}>{ui.token ? `Token: ${ui.token}` : "No token"}</Text>
      {ui.log.map((line, index) => <Text key={index} size={12}>{line}</Text>)}
    </Column>
  </Window>
), { plugins: [push], onError: event => add(`error (${event.source}): ${event.error.message}`) });

const client = push.client(app);
await client.onMessage(message => add(`message ${describe(message)}`));
await client.onOpened(message => add(`opened ${describe(message)}`));
await client.onToken(token => { ui.token = token; });

async function registerDevice(): Promise<void> {
  try {
    add(`permission: ${await client.requestPermission()}`);
    const registration = await client.register(FIREBASE.projectId ? { firebase: FIREBASE } : {});
    if (!registration.supported) add(registration.reason);
    else ui.token = registration.token;
  } catch (error) {
    add((error as Error).message);
  }
}

await app.ready;
const support = await client.support();
ui.status = support.supported ? `Push through ${support.service.toUpperCase()}` : `Unsupported: ${support.reason}`;
await app.closed;
