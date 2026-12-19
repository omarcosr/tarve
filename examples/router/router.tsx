// Stack + tab navigation with @tarve/router: typed params, <Link to>, slide transitions,
// Escape / Alt+Left (Cmd+[ on macOS) / mouse back on desktops and the hardware back key on Android,
// Alt+Right (Cmd+]) / mouse forward opted in.
import { createApp } from "@tarve/core";
import { App, tabs } from "./router-view";

// pointerEvents: the mouse's back and forward buttons reach the router.
const app = createApp(App, { pointerEvents: true });
tabs.attach(app, { forwardHotkeys: true });
await app.ready;
await app.closed;
