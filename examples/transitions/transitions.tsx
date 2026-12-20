// Shared-element and content transitions with @tarve/transitions: a photo flies from its row
// into its page and back (Escape, Alt+Left or the mouse back button go back), and a stepper's
// pages slide, cross-fade or scale. Under reduced motion they change at once.
import { createApp } from "@tarve/core";
import { App, gallery } from "./transitions-view";

// pointerEvents: the mouse's back button reaches the router.
const app = createApp(App, { pointerEvents: true });
gallery.attach(app);
await app.ready;
await app.closed;
