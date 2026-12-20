//! The NDK's Camera2 (`libcamera2ndk`), image reader, codec and muxer (`libmediandk`) and window
//! (`libandroid`) entry points this library calls, as their headers declare them (API 26+).

#![allow(non_camel_case_types)]

use std::ffi::{c_char, c_int, c_void};

pub type camera_status_t = c_int;
pub type media_status_t = c_int;

#[repr(C)]
pub struct ACameraManager(c_void);
#[repr(C)]
pub struct ACameraMetadata(c_void);
#[repr(C)]
pub struct ACameraDevice(c_void);
#[repr(C)]
pub struct ACaptureRequest(c_void);
#[repr(C)]
pub struct ACaptureSessionOutputContainer(c_void);
#[repr(C)]
pub struct ACaptureSessionOutput(c_void);
#[repr(C)]
pub struct ACameraOutputTarget(c_void);
#[repr(C)]
pub struct ACameraCaptureSession(c_void);
#[repr(C)]
pub struct AImageReader(c_void);
#[repr(C)]
pub struct AImage(c_void);
#[repr(C)]
pub struct ANativeWindow(c_void);
#[repr(C)]
pub struct AMediaCodec(c_void);
#[repr(C)]
pub struct AMediaFormat(c_void);
#[repr(C)]
pub struct AMediaMuxer(c_void);

#[repr(C)]
pub struct ACameraIdList {
    pub num_cameras: c_int,
    pub camera_ids: *const *const c_char,
}

#[repr(C)]
pub struct ACameraMetadata_const_entry {
    pub tag: u32,
    pub kind: u8,
    pub count: u32,
    pub data: *const c_void,
}

#[repr(C)]
pub struct ACameraDevice_StateCallbacks {
    pub context: *mut c_void,
    pub on_disconnected: Option<unsafe extern "C" fn(*mut c_void, *mut ACameraDevice)>,
    pub on_error: Option<unsafe extern "C" fn(*mut c_void, *mut ACameraDevice, c_int)>,
}

#[repr(C)]
pub struct ACameraCaptureSession_stateCallbacks {
    pub context: *mut c_void,
    pub on_closed: Option<unsafe extern "C" fn(*mut c_void, *mut ACameraCaptureSession)>,
    pub on_ready: Option<unsafe extern "C" fn(*mut c_void, *mut ACameraCaptureSession)>,
    pub on_active: Option<unsafe extern "C" fn(*mut c_void, *mut ACameraCaptureSession)>,
}

#[repr(C)]
pub struct AImageReader_ImageListener {
    pub context: *mut c_void,
    pub on_image_available: Option<unsafe extern "C" fn(*mut c_void, *mut AImageReader)>,
}

#[repr(C)]
#[derive(Default)]
pub struct AMediaCodecBufferInfo {
    pub offset: i32,
    pub size: i32,
    pub presentation_time_us: i64,
    pub flags: u32,
}

pub const ACAMERA_OK: camera_status_t = 0;
pub const ACAMERA_ERROR_CAMERA_DISCONNECTED: camera_status_t = -10002;
pub const ACAMERA_ERROR_CAMERA_IN_USE: camera_status_t = -10010;
pub const ACAMERA_ERROR_MAX_CAMERA_IN_USE: camera_status_t = -10011;
pub const ACAMERA_ERROR_CAMERA_DISABLED: camera_status_t = -10012;
pub const ACAMERA_ERROR_PERMISSION_DENIED: camera_status_t = -10013;

const CONTROL_START: u32 = 1 << 16;
const LENS_START: u32 = 8 << 16;
const SCALER_START: u32 = 13 << 16;
const SENSOR_START: u32 = 14 << 16;
pub const ACAMERA_CONTROL_AE_TARGET_FPS_RANGE: u32 = CONTROL_START + 5;
pub const ACAMERA_CONTROL_AE_AVAILABLE_TARGET_FPS_RANGES: u32 = CONTROL_START + 20;
pub const ACAMERA_LENS_FACING: u32 = LENS_START + 5;
pub const ACAMERA_SCALER_AVAILABLE_STREAM_CONFIGURATIONS: u32 = SCALER_START + 10;
pub const ACAMERA_SCALER_AVAILABLE_MIN_FRAME_DURATIONS: u32 = SCALER_START + 11;
pub const ACAMERA_SENSOR_ORIENTATION: u32 = SENSOR_START + 14;
pub const ACAMERA_LENS_FACING_FRONT: u8 = 0;
pub const ACAMERA_LENS_FACING_BACK: u8 = 1;
pub const ACAMERA_SCALER_AVAILABLE_STREAM_CONFIGURATIONS_OUTPUT: i32 = 0;
pub const TEMPLATE_PREVIEW: c_int = 1;
pub const TEMPLATE_RECORD: c_int = 3;
pub const AIMAGE_FORMAT_YUV_420_888: i32 = 0x23;

pub const AMEDIACODEC_CONFIGURE_FLAG_ENCODE: u32 = 1;
pub const AMEDIACODEC_BUFFER_FLAG_CODEC_CONFIG: u32 = 2;
pub const AMEDIACODEC_BUFFER_FLAG_END_OF_STREAM: u32 = 4;
pub const AMEDIACODEC_INFO_OUTPUT_FORMAT_CHANGED: isize = -2;
pub const AMEDIAMUXER_OUTPUT_FORMAT_MPEG_4: c_int = 0;
/// `MediaCodecInfo.CodecCapabilities.COLOR_FormatSurface`.
pub const COLOR_FORMAT_SURFACE: i32 = 0x7F00_0789;

#[link(name = "camera2ndk")]
unsafe extern "C" {
    pub fn ACameraManager_create() -> *mut ACameraManager;
    pub fn ACameraManager_delete(manager: *mut ACameraManager);
    pub fn ACameraManager_getCameraIdList(
        manager: *mut ACameraManager,
        list: *mut *mut ACameraIdList,
    ) -> camera_status_t;
    pub fn ACameraManager_deleteCameraIdList(list: *mut ACameraIdList);
    pub fn ACameraManager_getCameraCharacteristics(
        manager: *mut ACameraManager,
        id: *const c_char,
        out: *mut *mut ACameraMetadata,
    ) -> camera_status_t;
    pub fn ACameraManager_openCamera(
        manager: *mut ACameraManager,
        id: *const c_char,
        callbacks: *mut ACameraDevice_StateCallbacks,
        device: *mut *mut ACameraDevice,
    ) -> camera_status_t;
    pub fn ACameraMetadata_free(metadata: *mut ACameraMetadata);
    pub fn ACameraMetadata_getConstEntry(
        metadata: *const ACameraMetadata,
        tag: u32,
        entry: *mut ACameraMetadata_const_entry,
    ) -> camera_status_t;
    pub fn ACameraDevice_close(device: *mut ACameraDevice) -> camera_status_t;
    pub fn ACameraDevice_createCaptureRequest(
        device: *const ACameraDevice,
        template: c_int,
        request: *mut *mut ACaptureRequest,
    ) -> camera_status_t;
    pub fn ACameraDevice_createCaptureSession(
        device: *mut ACameraDevice,
        outputs: *const ACaptureSessionOutputContainer,
        callbacks: *const ACameraCaptureSession_stateCallbacks,
        session: *mut *mut ACameraCaptureSession,
    ) -> camera_status_t;
    pub fn ACaptureSessionOutputContainer_create(
        container: *mut *mut ACaptureSessionOutputContainer,
    ) -> camera_status_t;
    pub fn ACaptureSessionOutputContainer_free(container: *mut ACaptureSessionOutputContainer);
    pub fn ACaptureSessionOutputContainer_add(
        container: *mut ACaptureSessionOutputContainer,
        output: *const ACaptureSessionOutput,
    ) -> camera_status_t;
    pub fn ACaptureSessionOutput_create(
        window: *mut ANativeWindow,
        output: *mut *mut ACaptureSessionOutput,
    ) -> camera_status_t;
    pub fn ACaptureSessionOutput_free(output: *mut ACaptureSessionOutput);
    pub fn ACameraOutputTarget_create(
        window: *mut ANativeWindow,
        target: *mut *mut ACameraOutputTarget,
    ) -> camera_status_t;
    pub fn ACameraOutputTarget_free(target: *mut ACameraOutputTarget);
    pub fn ACaptureRequest_addTarget(
        request: *mut ACaptureRequest,
        target: *const ACameraOutputTarget,
    ) -> camera_status_t;
    pub fn ACaptureRequest_setEntry_i32(
        request: *mut ACaptureRequest,
        tag: u32,
        count: u32,
        data: *const i32,
    ) -> camera_status_t;
    pub fn ACaptureRequest_free(request: *mut ACaptureRequest);
    pub fn ACameraCaptureSession_setRepeatingRequest(
        session: *mut ACameraCaptureSession,
        callbacks: *mut c_void,
        count: c_int,
        requests: *mut *mut ACaptureRequest,
        sequence: *mut c_int,
    ) -> camera_status_t;
    pub fn ACameraCaptureSession_stopRepeating(
        session: *mut ACameraCaptureSession,
    ) -> camera_status_t;
    pub fn ACameraCaptureSession_close(session: *mut ACameraCaptureSession);
}

#[link(name = "mediandk")]
unsafe extern "C" {
    pub fn AImageReader_new(
        width: i32,
        height: i32,
        format: i32,
        max_images: i32,
        reader: *mut *mut AImageReader,
    ) -> media_status_t;
    pub fn AImageReader_delete(reader: *mut AImageReader);
    pub fn AImageReader_getWindow(
        reader: *mut AImageReader,
        window: *mut *mut ANativeWindow,
    ) -> media_status_t;
    pub fn AImageReader_setImageListener(
        reader: *mut AImageReader,
        listener: *mut AImageReader_ImageListener,
    ) -> media_status_t;
    pub fn AImageReader_acquireLatestImage(
        reader: *mut AImageReader,
        image: *mut *mut AImage,
    ) -> media_status_t;
    pub fn AImage_delete(image: *mut AImage);
    pub fn AImage_getWidth(image: *const AImage, width: *mut i32) -> media_status_t;
    pub fn AImage_getHeight(image: *const AImage, height: *mut i32) -> media_status_t;
    pub fn AImage_getPlaneData(
        image: *const AImage,
        plane: c_int,
        data: *mut *mut u8,
        length: *mut c_int,
    ) -> media_status_t;
    pub fn AImage_getPlaneRowStride(
        image: *const AImage,
        plane: c_int,
        stride: *mut i32,
    ) -> media_status_t;
    pub fn AImage_getPlanePixelStride(
        image: *const AImage,
        plane: c_int,
        stride: *mut i32,
    ) -> media_status_t;

    pub fn AMediaCodec_createEncoderByType(mime: *const c_char) -> *mut AMediaCodec;
    pub fn AMediaCodec_configure(
        codec: *mut AMediaCodec,
        format: *const AMediaFormat,
        surface: *mut ANativeWindow,
        crypto: *mut c_void,
        flags: u32,
    ) -> media_status_t;
    pub fn AMediaCodec_createInputSurface(
        codec: *mut AMediaCodec,
        surface: *mut *mut ANativeWindow,
    ) -> media_status_t;
    pub fn AMediaCodec_start(codec: *mut AMediaCodec) -> media_status_t;
    pub fn AMediaCodec_stop(codec: *mut AMediaCodec) -> media_status_t;
    pub fn AMediaCodec_delete(codec: *mut AMediaCodec) -> media_status_t;
    pub fn AMediaCodec_signalEndOfInputStream(codec: *mut AMediaCodec) -> media_status_t;
    pub fn AMediaCodec_dequeueOutputBuffer(
        codec: *mut AMediaCodec,
        info: *mut AMediaCodecBufferInfo,
        timeout_us: i64,
    ) -> isize;
    pub fn AMediaCodec_getOutputBuffer(
        codec: *mut AMediaCodec,
        index: usize,
        size: *mut usize,
    ) -> *mut u8;
    pub fn AMediaCodec_getOutputFormat(codec: *mut AMediaCodec) -> *mut AMediaFormat;
    pub fn AMediaCodec_releaseOutputBuffer(
        codec: *mut AMediaCodec,
        index: usize,
        render: bool,
    ) -> media_status_t;
    pub fn AMediaFormat_new() -> *mut AMediaFormat;
    pub fn AMediaFormat_delete(format: *mut AMediaFormat) -> media_status_t;
    pub fn AMediaFormat_setString(
        format: *mut AMediaFormat,
        name: *const c_char,
        value: *const c_char,
    );
    pub fn AMediaFormat_setInt32(format: *mut AMediaFormat, name: *const c_char, value: i32);
    pub fn AMediaMuxer_new(fd: c_int, format: c_int) -> *mut AMediaMuxer;
    pub fn AMediaMuxer_delete(muxer: *mut AMediaMuxer) -> media_status_t;
    pub fn AMediaMuxer_setOrientationHint(
        muxer: *mut AMediaMuxer,
        degrees: c_int,
    ) -> media_status_t;
    pub fn AMediaMuxer_addTrack(muxer: *mut AMediaMuxer, format: *const AMediaFormat) -> isize;
    pub fn AMediaMuxer_start(muxer: *mut AMediaMuxer) -> media_status_t;
    pub fn AMediaMuxer_stop(muxer: *mut AMediaMuxer) -> media_status_t;
    pub fn AMediaMuxer_writeSampleData(
        muxer: *mut AMediaMuxer,
        track: usize,
        data: *const u8,
        info: *const AMediaCodecBufferInfo,
    ) -> media_status_t;
}

#[link(name = "android")]
unsafe extern "C" {
    pub fn ANativeWindow_release(window: *mut ANativeWindow);
}
