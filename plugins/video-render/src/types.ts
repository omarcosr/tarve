import type { AppHandle, Signal, TarvePlugin, ThemeChoice, VNode } from "@tarve/core";
import type { HeadlessFont } from "@tarve/headless";

/** The file format: an MPEG-4 file (`.mp4`) or a WebM file (`.webm`). */
export type VideoContainer = "mp4" | "webm";
/** H.264 goes in MP4, VP9 and VP8 in WebM. */
export type VideoCodec = "h264" | "vp9" | "vp8";
/**
 * `os`: the system's encoders (Media Foundation on Windows, GStreamer on Linux).
 * `ffmpeg`: an `ffmpeg` executable (on PATH, or `ffmpeg`), opted into.
 */
export type VideoEncoderKind = "os" | "ffmpeg";
/** What encodes: Media Foundation (Windows), GStreamer (Linux) or ffmpeg. */
export type VideoBackend = "media-foundation" | "gstreamer" | "ffmpeg";

export interface VideoFormat {
  container: VideoContainer;
  codec: VideoCodec;
  /** The encoder that writes it here: the GStreamer element (`x264enc`, `openh264enc`, `vp9enc`…) or ffmpeg encoder (`libx264`…). */
  element?: string;
}

/** One of `videoRender.encoders()`: whether this machine can encode with it, and what. */
export interface VideoEncoderSupport {
  encoder: VideoEncoderKind;
  backend: VideoBackend;
  available: boolean;
  /** Why it cannot encode here, when it cannot. */
  reason?: string;
  /** The backend's version, when it says (GStreamer, ffmpeg). */
  version?: string;
  formats: VideoFormat[];
}

export interface VideoEncoderOptions {
  /** The file to write. Its extension (`.mp4`, `.webm`) picks the container unless `container` does. */
  output: string;
  /** Frame size in pixels; both even (4:2:0 chroma). */
  width: number;
  height: number;
  /** Frames per second (24, 30, 60, 29.97…). */
  fps: number;
  container?: VideoContainer;
  /** Default: `h264` in MP4, `vp9` in WebM. */
  codec?: VideoCodec;
  /** Bits per second. Default: 0.15 bit per pixel per frame (about 4 Mbit/s at 1280×720, 30 fps). */
  bitrate?: number;
  /** Default `os`. */
  encoder?: VideoEncoderKind;
  /** The ffmpeg executable for `encoder: "ffmpeg"`. Default `ffmpeg`, from PATH. */
  ffmpeg?: string;
}

/**
 * An open video file being written: RGBA frames in, one per `write`, in order. The OS encoder
 * opens on a thread of its own while the first frames are drawn: when it cannot open, a `write`
 * (or `finish`) rejects with the reason.
 */
export interface VideoEncoder {
  readonly backend: VideoBackend;
  readonly container: VideoContainer;
  readonly codec: VideoCodec;
  /** What encodes (`NVIDIA H.264 Encoder MFT`, `openh264enc`, `libx264`…): waits for the OS encoder to open. */
  readonly element?: string;
  readonly width: number;
  readonly height: number;
  /** Queues one frame: `width × height × 4` bytes of top-down RGBA (alpha ignored). Resolves once it is taken. */
  write(rgba: Uint8Array): Promise<void>;
  /** Ends the stream and resolves once the file is complete. */
  finish(): Promise<void>;
  /** Stops and deletes the unfinished file. */
  abort(): Promise<void>;
}

/** A view to render: a VNode, or a function of the clock that returns one (it runs on every render; reading `clock.frame` or `clock.time` renders it every frame). */
export type VideoView = VNode | ((clock: VideoClock) => VNode);

/** What a video program renders (`defineVideo`). */
export interface VideoDefinition {
  view: VideoView;
  /**
   * Once the offscreen app is up, before the first frame: start timers, `app.requestAnimationFrame`
   * loops (their callbacks get the clock's time, in ms) or anything else that needs the app. The
   * clock stays at 0 until it is done: a timer it awaits (but one of 0 ms) never runs, and the
   * render fails with that reason.
   */
  onStart?: (app: AppHandle, clock: VideoClock) => void | Promise<void>;
  /** Plugins the view's app installs (this one is installed already). */
  plugins?: TarvePlugin[];
  /** Extra fonts (CJK, emoji): only the bundled Inter and JetBrains Mono exist otherwise. */
  fonts?: readonly HeadlessFont[];
}

/** The time a rendered view sees: set before each frame is drawn. */
export interface VideoClock {
  /** The frame being drawn, from 0. A view that reads it renders again every frame. */
  readonly frame: number;
  /** Its time in seconds (`frame / fps`). A view that reads it renders again every frame. */
  readonly time: number;
  /** `frame` and `time` as signals, to bind to a node's text or style without a render. */
  readonly frameSignal: Signal<number>;
  readonly timeSignal: Signal<number>;
  readonly fps: number;
  /** How many frames the video has. */
  readonly frames: number;
}

export interface RenderVideoProgress {
  /** Frames written so far. */
  frame: number;
  frames: number;
}

export interface RenderVideoOptions extends Omit<VideoEncoderOptions, "width" | "height"> {
  /** Logical size of the frame; default the Window's (a view that is not a Window: 640×480). */
  width?: number;
  height?: number;
  /** Device pixels per logical pixel. Default 1. */
  scale?: number;
  /** Seconds of video; or give `frames`. */
  duration?: number;
  /** Frames of video; overrides `duration`. */
  frames?: number;
  /** Theme of the Window wrapped around a view that is not a Window already. */
  theme?: ThemeChoice;
  /** Where relative `Image` paths are read from. Default the working directory. */
  assetRoot?: string;
  /**
   * `Date.now()` at the first frame, in ms since 1970 (or a Date). Default 2000-01-01T00:00:00Z,
   * the same on every render; pass `Date.now()` for the time of rendering.
   */
  date?: number | Date;
  /** After each frame is written. */
  onProgress?: (progress: RenderVideoProgress) => void;
  /** Aborting stops the render and deletes the unfinished file. */
  signal?: AbortSignal;
}

/** The render a video program is started for, in its environment. */
export interface RenderJob {
  encoding: Omit<VideoEncoderOptions, "width" | "height">;
  width?: number;
  height?: number;
  scale?: number;
  frames: number;
  theme?: ThemeChoice;
  assetRoot?: string;
  date: number;
}

/** What a render process reports on its standard output. */
export type RenderMessage =
  | { type: "onStart" }
  | { type: "frame"; frame: number }
  | { type: "done"; result: Omit<VideoRenderResult, "elapsedMs" | "framesPerSecond"> }
  | { type: "error"; message: string };

export interface VideoRenderResult {
  output: string;
  container: VideoContainer;
  codec: VideoCodec;
  backend: VideoBackend;
  element?: string;
  /** Frame size in pixels (logical size × scale). */
  width: number;
  height: number;
  fps: number;
  frames: number;
  /** Seconds of video. */
  duration: number;
  /** Wall time of the whole render: starting the render process, the offscreen app and the encoder, drawing, encoding. */
  elapsedMs: number;
  /** Frames drawn and encoded per second of wall time. */
  framesPerSecond: number;
  /** The render process's peak resident memory (sampled every frame), where its runtime reports it (Bun, Node.js). */
  peakMemoryBytes?: number;
}
