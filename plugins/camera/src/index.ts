// @tarve/plugin-camera: cameras on Windows (Media Foundation), Linux (the PipeWire camera portal,
// else V4L2) and Android (Camera2). The native library in ./native streams each open camera on
// its own thread straight into a `<surface>` (frames never cross into JavaScript), takes photos
// (JPEG or PNG, upright through EXIF Orientation) and records H.264 MP4 where the OS has an encoder.
//
//   import camera from "@tarve/plugin-camera";
//   const app = createApp(View, { plugins: [camera] });
//   const cam = camera.client(app);
//   const session = await cam.open({ facing: "back", width: 1280, height: 720 });
//   <surface onSurface={event => cam.preview(session.session, event)} />
//   const jpeg = await cam.photo(session.session);
import { definePlugin, type AppHandle, type PermissionState, type PluginContext, type SurfaceEvent, type TarvePlugin } from "@tarve/core";
import { CameraError, openCameraLibrary, takeJson, takeResult, type CameraErrorCode, type CameraLibrary } from "./native";

export { CameraError, type CameraErrorCode };

export type CameraFacing = "front" | "back" | "external" | "unknown";

/** A size and pixel format a camera streams, with its frame rates (descending). */
export interface CameraFormat {
  width: number;
  height: number;
  fps: number[];
  /** As the camera delivers it: `nv12`, `yuyv`, `mjpeg`, `yuv420`, `bgrx`, `rgb24`. */
  pixelFormat: string;
}

export interface CameraDevice {
  id: string;
  name: string;
  facing: CameraFacing;
  /** Clockwise degrees the sensor's picture turns to stand upright on the device held naturally. */
  orientation: number;
  /** Largest first. */
  formats: CameraFormat[];
}

export interface CameraList {
  /** `mediafoundation`, `pipewire`, `v4l2`, `camera2` or `fake`. */
  backend: string;
  /** Whether sessions can record video here. */
  recording: boolean;
  devices: CameraDevice[];
}

export interface CameraOpenOptions {
  /** A `CameraDevice.id`; default the first camera facing `facing`, else the first. */
  device?: string;
  /** A preference: with no camera facing that way the first camera opens (the session says how it faces). */
  facing?: CameraFacing;
  /** Preferred size and frame rate: the closest format the camera offers wins. */
  width?: number;
  height?: number;
  fps?: number;
}

/** An open camera. `session` names it in every other call. */
export interface CameraSession {
  session: number;
  device: string;
  name: string;
  facing: CameraFacing;
  orientation: number;
  /** What the camera actually streams. */
  width: number;
  height: number;
  fps: number;
  pixelFormat: string;
  recording: boolean;
}

export interface CameraPreviewOptions {
  /** How the picture fills the surface: `cover` (default) crops, `contain` letterboxes, `fill` stretches. */
  fit?: "cover" | "contain" | "fill";
  /** Default: mirrored for front cameras, as a mirror. */
  mirror?: boolean;
}

export interface CameraPhotoOptions {
  /** Default `jpeg`. */
  format?: "jpeg" | "png";
  /** JPEG quality 1–100; default 92. */
  quality?: number;
  /** Mirrored (through EXIF Orientation, as the turn is); default false: as the camera saw it. */
  mirror?: boolean;
  /** How long to wait for the next frame; default 5000 ms. */
  timeoutMs?: number;
}

export interface CameraRecordOptions {
  /** H.264 bits per second; default 8 Mbit/s for 1080p, scaled by the frame's area. */
  bitrate?: number;
}

export interface CameraRecording {
  path: string;
  frames: number;
  durationMs: number;
  width: number;
  height: number;
}

export interface CameraStats {
  /** Frames the camera delivered. */
  frames: number;
  /** Frames shown in the preview surface. */
  presented: number;
  /** Frames the surface refused (it was gone or failed). */
  failed: number;
  uptimeMs: number;
  /** Milliseconds since the last frame. */
  idleMs: number;
  /** The camera stopped on its own (see the `ended` event). */
  ended: boolean;
}

export type CameraEvent =
  /** The camera stopped on its own: unplugged, taken by another app, failed. Close the session. */
  | { type: "ended"; session: number; code: CameraErrorCode; error: string }
  /** The preview could not be shown in its surface. */
  | { type: "previewError"; session?: number; error: string }
  /** The recording failed while running (the encoder or the file); `stopRecording` rejects with the same error. */
  | { type: "recordError"; session: number; error: string }
  /**
   * Android: the app stopped being active (`paused`: the camera stopped and other apps may use it;
   * photos fail meanwhile) and became active again (`resumed`: it streams into the same preview again).
   * A camera that cannot open again ends the session instead.
   */
  | { type: "paused" | "resumed"; session: number };

export interface CameraPluginOptions {
  /**
   * `fake`: two cameras the library draws (a front one, and a back one mounted at 90° as phones
   * mount theirs) for tests and demos without a camera. Default `system`.
   */
  source?: "system" | "fake";
}

type AppLifecycle = "active" | "inactive" | "background";

const HANDLE_KINDS: Partial<Record<NonNullable<SurfaceEvent["handleType"]>, number>> = { TarveFrames: 1, ISwapChainPanelNative: 2, TarveGL: 3 };
const FITS = { cover: 0, contain: 1, fill: 2 } as const;
const DEFAULT_PHOTO_TIMEOUT_MS = 5000;

interface Preview {
  kind: number;
  handle: bigint;
  width: number;
  height: number;
}

function integer(value: number, name: string): number {
  if (!Number.isInteger(value) || value < 0 || value > 0xffff_ffff) throw new TypeError(`camera: ${name} must be a non-negative integer`);
  return value;
}

function commands(ctx: PluginContext, fake: boolean) {
  let library: CameraLibrary | undefined;
  const open = new Set<number>();
  const previews = new Map<number, Preview>();
  const listeners = new Set<(event: CameraEvent) => void>();
  // FFI buffers are Uint8Arrays on every runtime; the f64 counters are read through a view.
  const statsBytes = new Uint8Array(6 * 8);
  const stats = new Float64Array(statsBytes.buffer);
  const encoder = new TextEncoder();
  // The library loads on the first call: an app that never uses the camera pays nothing.
  const native = (): CameraLibrary => library ??= openCameraLibrary(ctx, fake);
  const android = !fake && !!ctx.target?.startsWith("android-");

  ctx.events("camera.event").on(data => {
    const event = JSON.parse(new TextDecoder().decode(data)) as CameraEvent;
    for (const listener of [...listeners]) listener(event);
  });
  /** False when the surface is already gone (its `destroyed` follows, or its window closed): the preview stops. */
  const target = (session: number, preview: Preview | undefined, options: CameraPreviewOptions): boolean => {
    const fit = FITS[options.fit ?? "cover"];
    if (fit === undefined) throw new TypeError(`camera: fit must be cover, contain or fill`);
    const placement = fit | (options.mirror === undefined ? 2 : options.mirror ? 1 : 0) << 8;
    const code = preview
      ? native().symbols.camera_target(session, preview.kind, preview.handle, preview.width, preview.height, placement)
      : native().symbols.camera_target(session, 0, 0n, 0, 0, placement);
    if (code === -1) throw new CameraError("notFound", `camera session ${session} is closed`);
    return code === 0;
  };
  const stop = async (session: number): Promise<number | undefined> => {
    open.delete(session);
    previews.delete(session);
    return library && await library.symbols.camera_close(session);
  };
  let closed = false;
  const appClosed = () => new CameraError("failed", "camera: the app has closed");
  /** The result handle a call gave. The app may have closed since, and the library with it: nothing to read then. */
  const answered = async (call: Promise<number>): Promise<number> => {
    const handle = await call;
    if (closed) throw appClosed();
    return handle;
  };
  const opening = new Set<Promise<unknown>>();
  // Android: the camera stops while the app is not active and comes back when it is. One change at
  // a time, in order. `onLifecycleChange` is optional in the type for cores that predate it.
  const app = ctx.app as AppHandle & { onLifecycleChange?(listener: (state: AppLifecycle) => void): () => void };
  let lifecycle = Promise.resolve();
  let following: (() => void) | undefined;
  let away = false;
  const pause = (sessions: number[], paused: boolean) => {
    lifecycle = lifecycle.then(async () => {
      for (const session of sessions) {
        if (!library || !open.has(session)) continue;
        // A camera that fails to stop or to open again ends its session: the library says why in an `ended` event.
        await library.symbols.camera_pause(session, paused ? 1 : 0).then(handle => takeResult(library!, handle)).catch(() => {});
      }
    });
    return lifecycle;
  };
  // The listener hears the current state at once, then each change; `inactive` to `background` is none.
  const follow = () => {
    following ??= app.onLifecycleChange?.(state => {
      if ((state !== "active") === away) return;
      away = !away;
      void pause([...open], away);
    });
  };
  // Capture threads present into the app's surfaces and run code of the library: both end before
  // it closes. Cameras still opening close once open; no other call is waited for, since each runs
  // after the ones before it and one may be a permission prompt nobody answers.
  ctx.onClosed(async () => {
    closed = true;
    following?.();
    await Promise.allSettled([...opening]);
    await lifecycle;
    await Promise.all([...open].map(async session => {
      const handle = await stop(session);
      if (handle !== undefined) takeResult(library!, handle);
    }));
  });

  return {
    /** The cameras, their formats, and which stack found them. */
    list: async (): Promise<CameraList> => {
      const lib = native();
      return takeJson<CameraList>(lib, await answered(lib.symbols.camera_list()));
    },
    /** Camera access as it stands, without asking. */
    permission: async (): Promise<PermissionState> => {
      if (android) return (await ctx.app.checkPermissions(["CAMERA"])).CAMERA ?? "denied";
      const lib = native();
      return takeJson<{ state: PermissionState }>(lib, await answered(lib.symbols.camera_permission(0))).state;
    },
    /** Asks for camera access where the platform has a prompt (Android, the Linux portal). */
    requestPermission: async (): Promise<PermissionState> => {
      if (android) return (await ctx.app.requestPermissions(["CAMERA"])).CAMERA ?? "denied";
      const lib = native();
      return takeJson<{ state: PermissionState }>(lib, await answered(lib.symbols.camera_permission(1))).state;
    },
    /** Starts a camera in the format closest to the preferences. */
    open: (options: CameraOpenOptions = {}): Promise<CameraSession> => {
      if (closed) return Promise.reject(appClosed());
      const opened = (async () => {
        const lib = native();
        const request = encoder.encode(JSON.stringify(options));
        const session = takeJson<CameraSession>(lib, await lib.symbols.camera_open(request, request.byteLength));
        open.add(session.session);
        if (android) {
          if (!following) follow();
          else if (away) void pause([session.session], true);
          await lifecycle;
        }
        return session;
      })();
      opening.add(opened);
      const settled = () => { opening.delete(opened); };
      opened.then(settled, settled);
      return opened;
    },
    /**
     * Shows the session's preview in a `<surface>`: pass each of its `onSurface` events (or null to
     * stop). The capture thread draws straight into it at the surface's size.
     */
    preview: (session: number, event: SurfaceEvent | null, options: CameraPreviewOptions = {}): void => {
      integer(session, "session");
      let preview: Preview | undefined;
      if (event?.type === "ready") {
        const kind = event.handleType && HANDLE_KINDS[event.handleType];
        if (!kind || !event.handle) throw new CameraError("unsupported", `camera: a ${event.handleType ?? "handleless"} surface cannot show the preview`);
        preview = { kind, handle: BigInt(event.handle), width: event.width, height: event.height };
      } else if (event?.type === "resize") {
        const last = previews.get(session);
        if (!last) return;
        preview = { ...last, width: event.width, height: event.height };
      }
      if (target(session, preview, options) && preview) previews.set(session, preview);
      else previews.delete(session);
    },
    /**
     * The UI turned `degrees` (0, 90, 180, 270) clockwise with the device from its natural
     * orientation: the preview turns to stay upright and photos are tagged for it.
     */
    setRotation: (session: number, degrees: number): void => {
      if (native().symbols.camera_rotation(integer(session, "session"), ((Math.round(degrees / 90) * 90) % 360 + 360) % 360) !== 0) {
        throw new CameraError("notFound", `camera session ${session} is closed`);
      }
    },
    /** The next frame as a JPEG or PNG file's bytes, upright through its EXIF Orientation. */
    photo: async (session: number, options: CameraPhotoOptions = {}): Promise<Uint8Array> => {
      const format = options.format ?? "jpeg";
      if (format !== "jpeg" && format !== "png") throw new TypeError("camera: photo format must be jpeg or png");
      const quality = Math.min(100, Math.max(1, Math.round(options.quality ?? 92)));
      const timeout = integer(options.timeoutMs ?? DEFAULT_PHOTO_TIMEOUT_MS, "timeoutMs");
      const lib = native();
      return takeResult(lib, await answered(lib.symbols.camera_photo(integer(session, "session"), format === "png" ? 1 : 0, quality, options.mirror ? 1 : 0, timeout)));
    },
    /** Records the session to an H.264 MP4 at `path` (Windows, Android); `unsupported` elsewhere. */
    startRecording: async (session: number, path: string, options: CameraRecordOptions = {}): Promise<void> => {
      if (typeof path !== "string" || !path) throw new TypeError("camera: startRecording needs a path");
      const lib = native();
      const bytes = encoder.encode(path);
      // 0: the library scales its default to the frame's area.
      takeResult(lib, await answered(lib.symbols.camera_record_start(integer(session, "session"), bytes, bytes.byteLength, integer(options.bitrate ?? 0, "bitrate"))));
    },
    stopRecording: async (session: number): Promise<CameraRecording> => {
      const lib = native();
      return takeJson<CameraRecording>(lib, await answered(lib.symbols.camera_record_stop(integer(session, "session"))));
    },
    stats: (session: number): CameraStats => {
      if (native().symbols.camera_stats(integer(session, "session"), statsBytes) !== 0) throw new CameraError("notFound", `camera session ${session} is closed`);
      return { frames: stats[0]!, presented: stats[1]!, failed: stats[2]!, uptimeMs: stats[3]!, idleMs: stats[4]!, ended: stats[5] === 1 };
    },
    /** Stops the camera (a recording is finished first). */
    close: async (session: number): Promise<void> => {
      integer(session, "session");
      // The app closes its cameras as it closes.
      if (closed) return;
      const handle = await stop(session);
      if (handle !== undefined && !closed) takeResult(library!, handle);
    },
    /** Camera events (`ended`, `previewError`, `recordError`, Android's `paused` and `resumed`); returns the listener's removal. */
    onEvent: (listener: (event: CameraEvent) => void): (() => void) => {
      if (typeof listener !== "function") throw new TypeError("camera: onEvent needs a function");
      listeners.add(listener);
      return () => { listeners.delete(listener); };
    },
  };
}

export type CameraCommands = ReturnType<typeof commands>;

/** A camera plugin; `source: "fake"` for tests and demos without a camera. */
export function createCameraPlugin(options: CameraPluginOptions = {}): TarvePlugin<CameraCommands> {
  const source = options.source ?? "system";
  if (source !== "system" && source !== "fake") throw new TypeError(`camera: source must be system or fake`);
  return definePlugin({
    name: "@tarve/plugin-camera",
    version: "0.17.3",
    namespace: "camera",
    tarvePluginApi: 1,
    root: import.meta.dirname,
    setup: ctx => commands(ctx, source === "fake"),
  });
}

const camera = createCameraPlugin();
export default camera;
