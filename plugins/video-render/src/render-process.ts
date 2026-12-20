// A render process: a video program renderVideo started, with the render it asked for in its
// environment. Imported before anything else of the plugin (and so before the core and the view):
// there the video's clock takes over the timers, Date and performance.now. Anywhere else it reads one
// environment variable and does nothing.
import { installVirtualClock, type VirtualClock } from "./virtual-clock";
import type { RenderJob } from "./types";

/** The environment variable a render process gets its job from. */
export const RENDER_JOB_ENV = "TARVE_VIDEO_RENDER";
/** Marks the lines a render process writes to its standard output for renderVideo. */
export const MESSAGE_PREFIX = "\u001etarve-video-render ";

const encoded = (globalThis as { process?: { env?: Record<string, string | undefined> } }).process?.env?.[RENDER_JOB_ENV];

/** The render this process was started for: undefined outside a render process. */
export const renderJob: RenderJob | undefined = encoded ? JSON.parse(encoded) as RenderJob : undefined;

/** The clock of this render process. */
export const renderClock: VirtualClock | undefined = renderJob ? installVirtualClock(renderJob.date) : undefined;
