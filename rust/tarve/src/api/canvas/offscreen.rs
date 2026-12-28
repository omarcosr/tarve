//! `OffscreenCanvas`, `ImageBitmap` and `create_image_bitmap` (@tarve/core canvas.ts): bitmaps no
//! element shows, drawn on the app thread by native's canvas (`host::canvas_bitmap_*`), as a
//! TypeScript app's are through canvas-engine.ts. Their pixels go once nothing holds them.
use super::{
    CanvasController, CanvasImage, CanvasRenderingContext2D, ContextSettings, Error, ImageData,
    Request, invalid, load,
};
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use tarve_native::host::{
    self, CanvasImageSource, ImageBitmapQuality, ImageBitmapRequest, ImageSource,
};

pub(super) struct Canvas {
    width: u32,
    height: u32,
    context: Option<CanvasRenderingContext2D>,
}

/// HTML's `OffscreenCanvas`: a `width`×`height` bitmap that no element shows, drawn by its 2D
/// context. As a `<canvas>`'s, each call is drawn on it once, with the same rasterizer, whether or
/// not an app runs. `draw_image`, `create_pattern` and `get_image_data` take its pixels as they are
/// when called, its calls so far drawn first; `transfer_to_image_bitmap` hands them to an
/// `ImageBitmap`. Clones are the same canvas. App thread only.
///
/// A mounted canvas it draws is its pixels as they are then, which the canvas's window copies on
/// its own thread; an http(s) image it draws is loaded here (through native's fetcher, its disk
/// cache and 64 MiB held in memory), which needs tarve's `net` feature. As on a `<canvas>`, the
/// calls from the one naming either wait until it is in, then draw in order (`loaded`). Once a
/// remote image failed, it is an image not decoded and, as in HTML, draws nothing (with a
/// warning): draw `create_image_bitmap` of its bytes instead. Without an app, a remote image loads
/// as a call names it.
#[derive(Clone)]
pub struct OffscreenCanvas(pub(super) Rc<RefCell<Canvas>>);

impl PartialEq for OffscreenCanvas {
    fn eq(&self, other: &Self) -> bool {
        Rc::ptr_eq(&self.0, &other.0)
    }
}

impl std::fmt::Debug for OffscreenCanvas {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let canvas = self.0.borrow();
        f.debug_struct("OffscreenCanvas")
            .field("width", &canvas.width)
            .field("height", &canvas.height)
            .finish()
    }
}

impl OffscreenCanvas {
    pub fn new(width: u32, height: u32) -> Self {
        Self(Rc::new(RefCell::new(Canvas {
            width,
            height,
            context: None,
        })))
    }

    pub fn width(&self) -> u32 {
        self.0.borrow().width
    }

    pub fn height(&self) -> u32 {
        self.0.borrow().height
    }

    /// As in HTML, a new size empties the bitmap and resets the context's state.
    pub fn set_width(&self, width: u32) -> Result<(), Error> {
        self.0.borrow_mut().width = width;
        self.resized()
    }

    pub fn set_height(&self, height: u32) -> Result<(), Error> {
        self.0.borrow_mut().height = height;
        self.resized()
    }

    fn resized(&self) -> Result<(), Error> {
        let (context, width, height) = {
            let canvas = self.0.borrow();
            (canvas.context.clone(), canvas.width, canvas.height)
        };
        if let Some(context) = context {
            context.resize(width, height)?;
            context.clear_bitmap();
        }
        Ok(())
    }

    /// Its 2D context: the same one each time, made with the first call's `settings`. Each side
    /// is at most 32768.
    pub fn get_context(
        &self,
        settings: ContextSettings,
    ) -> Result<CanvasRenderingContext2D, Error> {
        let (context, width, height) = {
            let canvas = self.0.borrow();
            (canvas.context.clone(), canvas.width, canvas.height)
        };
        if let Some(context) = context {
            return Ok(context);
        }
        let context =
            CanvasRenderingContext2D::offscreen(width, height, settings, Rc::downgrade(&self.0))?;
        self.0.borrow_mut().context = Some(context.clone());
        Ok(context)
    }

    /// Its pixels as an ImageBitmap; its bitmap starts over, transparent (its context's state
    /// stays).
    pub fn transfer_to_image_bitmap(&self) -> Result<ImageBitmap, Error> {
        let context = self.0.borrow().context.clone();
        match context {
            Some(context) => context.transfer(),
            None => invalid("transfer_to_image_bitmap: the OffscreenCanvas has no context"),
        }
    }

    /// HTML's `convertToBlob`: its pixels as they are now, as the file `to_data_url` writes for
    /// `mime` and `quality` (see `CanvasController::to_data_url`). A bitmap of no pixels is an
    /// error.
    pub fn convert_to_blob(&self, mime: Option<&str>, quality: Option<f64>) -> Result<Blob, Error> {
        let (width, height) = (self.width(), self.height());
        if width == 0 || height == 0 {
            return invalid("convert_to_blob: the OffscreenCanvas has no pixels");
        }
        let data = self
            .get_context(ContextSettings::default())?
            .get_image_data(0.0, 0.0, f64::from(width), f64::from(height))?;
        encode(data.data(), width, height, mime, quality)
            .map_err(|error| Error::Native(format!("convert_to_blob: {error}")))
    }

    /// Its pixels now, as an image source takes them: its calls so far go first.
    pub(super) fn snapshot(&self) -> Result<u32, Error> {
        if self.width() == 0 || self.height() == 0 {
            return invalid("The image is an empty canvas");
        }
        self.get_context(ContextSettings::default())?.snapshot()
    }

    /// Done once its calls so far are drawn, those waiting for the mounted canvases' pixels and
    /// remote images they name too.
    pub fn loaded(&self) -> Request<()> {
        match self.get_context(ContextSettings::default()) {
            Ok(context) => context.loaded(),
            Err(error) => Request::done(Err(error)),
        }
    }
}

/// An encoded image: its bytes and their media type.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Blob {
    pub bytes: Vec<u8>,
    pub mime: String,
}

/// The file types `to_data_url`, `to_blob` and `convert_to_blob` write: any other is written as
/// PNG, as HTML allows.
const FILE_TYPES: [&str; 3] = ["image/png", "image/jpeg", "image/webp"];

/// Straight-alpha RGBA rows as the file `mime` and `quality` ask for.
pub(super) fn encode(
    rgba: &[u8],
    width: u32,
    height: u32,
    mime: Option<&str>,
    quality: Option<f64>,
) -> Result<Blob, String> {
    let asked = mime.map_or_else(|| "image/png".to_string(), str::to_lowercase);
    let mime = if FILE_TYPES.contains(&asked.as_str()) {
        asked
    } else {
        "image/png".to_string()
    };
    let level = quality
        .filter(|quality| (0.0..=1.0).contains(quality))
        .unwrap_or(f64::NAN);
    let bytes = host::canvas_encode(rgba, width, height, &mime, level)?;
    Ok(Blob { bytes, mime })
}

struct Held {
    handle: Cell<Option<u32>>,
    width: u32,
    height: u32,
}

impl Drop for Held {
    fn drop(&mut self) {
        if let Some(handle) = self.handle.take() {
            host::canvas_release(handle);
        }
    }
}

/// HTML's `ImageBitmap`: native pixels that `draw_image` and `create_pattern` take. `close()`
/// lets them go at once; unclosed, they go once nothing holds it. Clones are the same bitmap.
#[derive(Clone)]
pub struct ImageBitmap(Rc<Held>);

impl PartialEq for ImageBitmap {
    fn eq(&self, other: &Self) -> bool {
        Rc::ptr_eq(&self.0, &other.0)
    }
}

impl std::fmt::Debug for ImageBitmap {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ImageBitmap")
            .field("width", &self.width())
            .field("height", &self.height())
            .finish()
    }
}

impl ImageBitmap {
    pub(super) fn new(handle: u32, width: u32, height: u32) -> Self {
        Self(Rc::new(Held {
            handle: Cell::new(Some(handle)),
            width,
            height,
        }))
    }

    /// 0 once closed.
    pub fn width(&self) -> u32 {
        if self.0.handle.get().is_some() {
            self.0.width
        } else {
            0
        }
    }

    pub fn height(&self) -> u32 {
        if self.0.handle.get().is_some() {
            self.0.height
        } else {
            0
        }
    }

    /// Lets its pixels go (a drawing that took them keeps them): drawing it is an error from then
    /// on.
    pub fn close(&self) {
        if let Some(handle) = self.0.handle.take() {
            host::canvas_release(handle);
        }
    }

    /// Its pixels' handle, to draw.
    pub(super) fn drawn(&self) -> Result<u32, Error> {
        let Some(handle) = self.0.handle.get() else {
            return invalid("The image is a closed ImageBitmap");
        };
        if self.0.width == 0 || self.0.height == 0 {
            return invalid("The image is an empty ImageBitmap");
        }
        Ok(handle)
    }
}

/// An image file turned as its EXIF orientation says (`FromImage`), or then upside down.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ImageOrientation {
    #[default]
    FromImage,
    FlipY,
}

/// How the pixels scale: `None` with straight alpha, the others premultiplied; an ImageData's
/// straight whatever it says, as in Chromium.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum PremultiplyAlpha {
    #[default]
    Default,
    Premultiply,
    None,
}

/// Tarve's pixels are sRGB: either converts nothing.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ColorSpaceConversion {
    #[default]
    Default,
    None,
}

/// `Pixelated` takes the nearest pixel, `Low` and `Medium` filter linearly, `High` with cubics.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ResizeQuality {
    Pixelated,
    #[default]
    Low,
    Medium,
    High,
}

/// `create_image_bitmap`'s options, as HTML's `ImageBitmapOptions`. One resize side alone keeps
/// the rect's proportions, rounding up.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ImageBitmapOptions {
    pub image_orientation: ImageOrientation,
    pub premultiply_alpha: PremultiplyAlpha,
    pub color_space_conversion: ColorSpaceConversion,
    pub resize_width: Option<u32>,
    pub resize_height: Option<u32>,
    pub resize_quality: ResizeQuality,
}

/// What `create_image_bitmap` takes: what `draw_image` does, an `ImageData`, or the bytes of an
/// image file (a Blob's).
#[derive(Clone, Copy, Debug)]
pub enum ImageBitmapSource<'a> {
    Image(CanvasImage<'a>),
    ImageData(&'a ImageData),
    Blob(&'a [u8]),
}

macro_rules! image_sources {
    ($($ty:ty),*) => {
        $(impl<'a> From<&'a $ty> for ImageBitmapSource<'a> {
            fn from(image: &'a $ty) -> Self {
                Self::Image(image.into())
            }
        })*
    };
}

image_sources!(
    str,
    String,
    ImageSource,
    CanvasController,
    CanvasRenderingContext2D,
    OffscreenCanvas,
    ImageBitmap
);

impl<'a> From<CanvasImage<'a>> for ImageBitmapSource<'a> {
    fn from(image: CanvasImage<'a>) -> Self {
        Self::Image(image)
    }
}

impl<'a> From<&'a ImageData> for ImageBitmapSource<'a> {
    fn from(data: &'a ImageData) -> Self {
        Self::ImageData(data)
    }
}

impl<'a> From<&'a [u8]> for ImageBitmapSource<'a> {
    fn from(bytes: &'a [u8]) -> Self {
        Self::Blob(bytes)
    }
}

/// HTML's `createImageBitmap`: an ImageBitmap of `image`'s pixels as they are now (an image
/// file's at its own size), or of the `rect` of them (x, y, width, height: transparent black where
/// it lies off them, a negative width or height reaching left or up), scaled and turned as
/// `options` ask. It fails for an image that does not decode or has no pixels (a closed
/// ImageBitmap, a canvas of no size), or that would be larger than an image may be (16384 pixels
/// a side, 64 MiB). A mounted canvas's pixels come once its window answers, an http(s) image's
/// once it is loaded (as an OffscreenCanvas loads it; without tarve's `net` feature it fails
/// saying so, unless native's disk cache holds it); the others now.
pub fn create_image_bitmap<'a>(
    image: impl Into<ImageBitmapSource<'a>>,
    rect: Option<[i32; 4]>,
    options: ImageBitmapOptions,
) -> Request<ImageBitmap> {
    let asked = match request(rect, options) {
        Ok(asked) => asked,
        Err(error) => return Request::done(Err(error)),
    };
    match image.into() {
        ImageBitmapSource::Image(CanvasImage::Canvas(canvas)) => {
            match canvas.get_context(ContextSettings::default()) {
                Ok(context) => mounted(&context, asked),
                Err(error) => Request::done(Err(error)),
            }
        }
        ImageBitmapSource::Image(CanvasImage::Context(context)) if !context.is_offscreen() => {
            mounted(context, asked)
        }
        ImageBitmapSource::Image(CanvasImage::Path(url)) if load::is_remote(url) => {
            remote(url, asked)
        }
        image => Request::done(now(image, asked)),
    }
}

/// What every image asks: the rect, the size and quality to scale to, the orientation.
fn request(
    rect: Option<[i32; 4]>,
    options: ImageBitmapOptions,
) -> Result<ImageBitmapRequest, Error> {
    if rect.is_some_and(|[_, _, width, height]| width == 0 || height == 0) {
        return invalid("create_image_bitmap: the rect's width and height must not be 0");
    }
    if options.resize_width == Some(0) || options.resize_height == Some(0) {
        return invalid("create_image_bitmap: a resize side is 0");
    }
    Ok(ImageBitmapRequest {
        rect: rect.map(|rect| rect.map(i64::from)),
        width: options.resize_width,
        height: options.resize_height,
        quality: match options.resize_quality {
            ResizeQuality::Pixelated => ImageBitmapQuality::Pixelated,
            ResizeQuality::Low => ImageBitmapQuality::Low,
            ResizeQuality::Medium => ImageBitmapQuality::Medium,
            ResizeQuality::High => ImageBitmapQuality::High,
        },
        flip_y: options.image_orientation == ImageOrientation::FlipY,
        straight: options.premultiply_alpha == PremultiplyAlpha::None,
        ..ImageBitmapRequest::default()
    })
}

/// An ImageBitmap of pixels held by handle, read now, or an image file.
fn now(image: ImageBitmapSource<'_>, mut asked: ImageBitmapRequest) -> Result<ImageBitmap, Error> {
    let mut bytes: &[u8] = &[];
    match image {
        ImageBitmapSource::ImageData(data) => {
            asked.pixels = Some((data.width(), data.height()));
            asked.straight = true;
            bytes = data.data();
        }
        ImageBitmapSource::Blob(blob) => bytes = blob,
        ImageBitmapSource::Image(image) => match image {
            CanvasImage::Offscreen(canvas) => asked.bitmap = Some(canvas.snapshot()?),
            CanvasImage::Context(context) => asked.bitmap = Some(context.snapshot()?),
            CanvasImage::Bitmap(bitmap) => asked.bitmap = Some(bitmap.drawn()?),
            CanvasImage::Path(path) => {
                asked.source = Some(CanvasImageSource::Path {
                    path: host::Src::new(path),
                })
            }
            CanvasImage::Source(source) => {
                asked.source = Some(CanvasImageSource::Image {
                    image: Box::new(source.clone()),
                })
            }
            CanvasImage::Canvas(_) => {
                return invalid("create_image_bitmap: a mounted canvas's pixels come later");
            }
        },
    }
    make(&asked, bytes)
}

/// An ImageBitmap of the remote image `url`, once it is loaded.
fn remote(url: &str, asked: ImageBitmapRequest) -> Request<ImageBitmap> {
    let (request, resolver) = Request::new();
    load::fetch(url, move |bytes| {
        resolver.resolve(match bytes {
            Ok(bytes) => make(&asked, bytes),
            Err(error) => Err(Error::Native(format!("create_image_bitmap: {error}"))),
        });
    });
    request
}

/// An ImageBitmap of a mounted canvas's pixels, once its window answers.
fn mounted(
    context: &CanvasRenderingContext2D,
    mut asked: ImageBitmapRequest,
) -> Request<ImageBitmap> {
    let (width, height) = (context.width(), context.height());
    if width == 0 || height == 0 {
        return Request::done(invalid("create_image_bitmap: the canvas has no pixels"));
    }
    let pixels = context.read_image_data(0.0, 0.0, f64::from(width), f64::from(height));
    let (request, resolver) = Request::new();
    pixels.then(move |data| {
        resolver.resolve(data.and_then(|data| {
            asked.pixels = Some((width, height));
            make(&asked, data.data())
        }));
    });
    request
}

fn make(asked: &ImageBitmapRequest, bytes: &[u8]) -> Result<ImageBitmap, Error> {
    let [handle, width, height] = host::canvas_image_bitmap(asked, bytes)
        .map_err(|error| Error::Invalid(format!("create_image_bitmap: {error}")))?;
    Ok(ImageBitmap::new(handle, width, height))
}
