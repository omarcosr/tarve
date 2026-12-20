// First: in a render process the video's clock takes over before the core and the view load.
import "./render-process";

export { default, renderVideo, videoRender, VideoRenderUnsupportedError } from "./plugin";
export { defineVideo } from "./program";
export type { DecodedFrame, ReadVideoFramesOptions } from "./decoder";
export type {
  RenderVideoOptions,
  RenderVideoProgress,
  VideoBackend,
  VideoClock,
  VideoCodec,
  VideoContainer,
  VideoDefinition,
  VideoEncoder,
  VideoEncoderKind,
  VideoEncoderOptions,
  VideoEncoderSupport,
  VideoFormat,
  VideoRenderResult,
  VideoView,
} from "./types";
