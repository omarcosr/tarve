// @tarve/ui-extra's input widgets: range slider, number input and stepper, token field,
// autocomplete, colour picker, date range picker and time input.
import { createApp } from "@tarve/core";
import { App } from "./ui-extra-view";

const app = createApp(App);
await app.ready;
await app.closed;
