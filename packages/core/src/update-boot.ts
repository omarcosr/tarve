// The first module of an executable tarve build makes for Windows and Linux when the app uses the
// update API (bun-prebundle.ts, bundleWithUpdateBoot): before the app's own code runs, it keeps
// TARVE_UPDATE_TRIAL from the app's children, hands a start made while an update's watchdog runs to
// that watchdog and exits with 0 (the watchdog starts it once the trial is decided, with its own
// environment, no console or standard streams, not elevated), and resumes or ends an update trial
// whose watchdog is gone (update-trial.ts).
import { resumeUpdateTrial, trialMarker } from "./update-trial";

trialMarker();
resumeUpdateTrial();
