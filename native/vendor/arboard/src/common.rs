/*
SPDX-License-Identifier: Apache-2.0 OR MIT

Copyright 2022 The Arboard contributors

The project to which this file belongs is licensed under either of
the Apache 2.0 or the MIT license at the licensee's choice. The terms
and conditions of the chosen license apply to this file.
*/

#[cfg(feature = "image-data")]
use std::borrow::Cow;

/// An error that might happen during a clipboard operation.
///
/// Note that both the `Display` and the `Debug` trait is implemented for this type in such a way
/// that they give a short human-readable description of the error; however the documentation
/// gives a more detailed explanation for each error kind.
#[non_exhaustive]
pub enum Error {
	/// The clipboard contents were not available in the requested format.
	/// This could either be due to the clipboard being empty or the clipboard contents having
	/// an incompatible format to the requested one (eg when calling `get_image` on text)
	ContentNotAvailable,

	/// The selected clipboard is not supported by the current configuration (system and/or environment).
	///
	/// This can be caused by a few conditions:
	/// - Using the Primary clipboard with an older Wayland compositor (that doesn't support version 2)
	/// - Using the Secondary clipboard on Wayland
	ClipboardNotSupported,

	/// The native clipboard is not accessible due to being held by another party.
	///
	/// This "other party" could be a different process or it could be within
	/// the same program. So for example you may get this error when trying
	/// to interact with the clipboard from multiple threads at once.
	///
	/// Note that it's OK to have multiple `Clipboard` instances. The underlying
	/// implementation will make sure that the native clipboard is only
	/// opened for transferring data and then closed as soon as possible.
	ClipboardOccupied,

	/// The image or the text that was about the be transferred to/from the clipboard could not be
	/// converted to the appropriate format.
	ConversionFailure,

	/// Any error that doesn't fit the other error types.
	///
	/// The `description` field is only meant to help the developer and should not be relied on as a
	/// means to identify an error case during runtime.
	Unknown { description: String },

	/// Tarve patch: the clipboard holds more than a read takes (`MAX_READ_BYTES`, and for images
	/// `MAX_IMAGE_DIMENSION` and `MAX_IMAGE_BYTES`); the description says what and how much.
	TooLarge { description: String },
}

/// Tarve patch: the most bytes a read takes from another app (an X11 transfer), and the largest
/// image it decodes: Tarve's paste and image limits.
#[cfg(all(unix, not(target_os = "macos")))]
pub(crate) const MAX_READ_BYTES: usize = 64 << 20;
#[cfg(all(feature = "image-data", any(windows, all(unix, not(target_os = "macos")))))]
pub(crate) const MAX_IMAGE_DIMENSION: u32 = 16_384;
/// Of straight RGBA.
#[cfg(all(feature = "image-data", any(windows, all(unix, not(target_os = "macos")))))]
pub(crate) const MAX_IMAGE_BYTES: usize = 64 << 20;
/// Tarve patch: the most bytes a Windows clipboard image read copies: an image of
/// `MAX_IMAGE_BYTES` stored uncompressed (a 32-bpp bitmap is that many bytes of pixels) with room
/// on top for its header, colour masks, palette and colour profile, or a PNG's chunks.
#[cfg(all(windows, feature = "image-data"))]
pub(crate) const MAX_IMAGE_READ_BYTES: usize = MAX_IMAGE_BYTES + (1 << 20);

/// Tarve patch: fails a read of `len` bytes past `max`.
#[cfg(any(all(windows, feature = "image-data"), all(unix, not(target_os = "macos"))))]
pub(crate) fn check_read_size(len: usize, max: usize) -> Result<(), Error> {
	if len > max {
		return Err(Error::TooLarge {
			description: format!("the clipboard holds {len} bytes; a read takes at most {max}"),
		});
	}
	Ok(())
}

/// Tarve patch: an image's straight RGBA, decoded only when it is at most `MAX_IMAGE_DIMENSION`
/// pixels a side and `MAX_IMAGE_BYTES`, its decoder held to those too (`image_limits`).
#[cfg(all(feature = "image-data", any(windows, all(unix, not(target_os = "macos")))))]
pub(crate) fn decode_image(
	mut decoder: impl image::ImageDecoder,
) -> Result<ImageData<'static>, Error> {
	let (width, height) = decoder.dimensions();
	let bytes =
		(width as usize).checked_mul(height as usize).and_then(|pixels| pixels.checked_mul(4));
	if width > MAX_IMAGE_DIMENSION
		|| height > MAX_IMAGE_DIMENSION
		|| bytes.map_or(true, |bytes| bytes > MAX_IMAGE_BYTES)
	{
		return Err(Error::TooLarge {
			description: format!(
				"the clipboard image is {width}x{height} pixels; a read takes at most \
				 {MAX_IMAGE_DIMENSION} a side and {MAX_IMAGE_BYTES} bytes of RGBA"
			),
		});
	}
	decoder.set_limits(image_limits()).map_err(image_error)?;
	let bytes =
		image::DynamicImage::from_decoder(decoder).map_err(image_error)?.into_rgba8().into_raw();
	Ok(ImageData { width: width as usize, height: height as usize, bytes: bytes.into() })
}

/// Tarve patch: what a decoder of a clipboard image may take, as `decode_image` checks.
#[cfg(all(feature = "image-data", any(windows, all(unix, not(target_os = "macos")))))]
pub(crate) fn image_limits() -> image::Limits {
	let mut limits = image::Limits::default();
	limits.max_image_width = Some(MAX_IMAGE_DIMENSION);
	limits.max_image_height = Some(MAX_IMAGE_DIMENSION);
	// A 16-bit image takes twice its RGBA before it is converted.
	limits.max_alloc = Some((MAX_IMAGE_BYTES * 2) as u64);
	limits
}

/// Tarve patch: a decoder held to `image_limits` fails as `TooLarge`.
#[cfg(all(feature = "image-data", any(windows, all(unix, not(target_os = "macos")))))]
pub(crate) fn image_error(error: image::ImageError) -> Error {
	match error {
		image::ImageError::Limits(error) => {
			Error::TooLarge { description: format!("the clipboard image is too large: {error}") }
		}
		_ => Error::ConversionFailure,
	}
}

impl std::fmt::Display for Error {
	fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
		match self {
			Error::TooLarge { description } => f.write_str(description),
			Error::ContentNotAvailable => f.write_str("The clipboard contents were not available in the requested format or the clipboard is empty."),
			Error::ClipboardNotSupported => f.write_str("The selected clipboard is not supported with the current system configuration."),
			Error::ClipboardOccupied => f.write_str("The native clipboard is not accessible due to being held by another party."),
			Error::ConversionFailure => f.write_str("The image or the text that was about the be transferred to/from the clipboard could not be converted to the appropriate format."),
			Error::Unknown { description } => f.write_fmt(format_args!("Unknown error while interacting with the clipboard: {description}")),
		}
	}
}

impl std::error::Error for Error {}

impl std::fmt::Debug for Error {
	fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
		use Error::*;
		macro_rules! kind_to_str {
			($( $e: pat ),*) => {
				match self {
					$(
						$e => stringify!($e),
					)*
				}
			}
		}
		let name = kind_to_str!(
			ContentNotAvailable,
			ClipboardNotSupported,
			ClipboardOccupied,
			ConversionFailure,
			Unknown { .. },
			TooLarge { .. }
		);
		f.write_fmt(format_args!("{name} - \"{self}\""))
	}
}

impl Error {
	pub(crate) fn unknown<M: Into<String>>(message: M) -> Self {
		Error::Unknown { description: message.into() }
	}
}

/// Stores pixel data of an image.
///
/// Each element in `bytes` stores the value of a channel of a single pixel.
/// This struct stores four channels (red, green, blue, alpha) so
/// a `3*3` image is going to be stored on `3*3*4 = 36` bytes of data.
///
/// The pixels are in row-major order meaning that the second pixel
/// in `bytes` (starting at the fifth byte) corresponds to the pixel that's
/// sitting to the right side of the top-left pixel (x=1, y=0)
///
/// Assigning a `2*1` image would for example look like this
/// ```
/// use arboard::ImageData;
/// use std::borrow::Cow;
/// let bytes = [
///     // A red pixel
///     255, 0, 0, 255,
///
///     // A green pixel
///     0, 255, 0, 255,
/// ];
/// let img = ImageData {
///     width: 2,
///     height: 1,
///     bytes: Cow::from(bytes.as_ref())
/// };
/// ```
#[cfg(feature = "image-data")]
#[derive(Debug, Clone)]
pub struct ImageData<'a> {
	pub width: usize,
	pub height: usize,
	pub bytes: Cow<'a, [u8]>,
}

#[cfg(feature = "image-data")]
impl ImageData<'_> {
	/// Returns a the bytes field in a way that it's guaranteed to be owned.
	/// It moves the bytes if they are already owned and clones them if they are borrowed.
	pub fn into_owned_bytes(self) -> Cow<'static, [u8]> {
		self.bytes.into_owned().into()
	}

	/// Returns an image data that is guaranteed to own its bytes.
	/// It moves the bytes if they are already owned and clones them if they are borrowed.
	pub fn to_owned_img(&self) -> ImageData<'static> {
		ImageData {
			width: self.width,
			height: self.height,
			bytes: self.bytes.clone().into_owned().into(),
		}
	}
}

#[cfg(any(windows, all(unix, not(target_os = "macos"))))]
pub(crate) struct ScopeGuard<F: FnOnce()> {
	callback: Option<F>,
}

#[cfg(any(windows, all(unix, not(target_os = "macos"))))]
impl<F: FnOnce()> ScopeGuard<F> {
	#[cfg_attr(all(windows, not(feature = "image-data")), allow(dead_code))]
	pub(crate) fn new(callback: F) -> Self {
		ScopeGuard { callback: Some(callback) }
	}
}

#[cfg(any(windows, all(unix, not(target_os = "macos"))))]
impl<F: FnOnce()> Drop for ScopeGuard<F> {
	fn drop(&mut self) {
		if let Some(callback) = self.callback.take() {
			(callback)();
		}
	}
}

#[cfg(all(test, feature = "image-data", any(windows, all(unix, not(target_os = "macos")))))]
mod tests {
	use super::*;
	use image::ImageEncoder as _;

	fn crc32(bytes: &[u8]) -> u32 {
		let mut crc = !0u32;
		for &byte in bytes {
			crc ^= u32::from(byte);
			for _ in 0..8 {
				crc = if crc & 1 == 1 { (crc >> 1) ^ 0xEDB8_8320 } else { crc >> 1 };
			}
		}
		!crc
	}

	/// A one-pixel PNG whose header says it is `width`x`height`.
	fn png_declaring(width: u32, height: u32) -> Vec<u8> {
		let mut png = Vec::new();
		image::codecs::png::PngEncoder::new(&mut png)
			.write_image(&[1, 2, 3, 4], 1, 1, image::ExtendedColorType::Rgba8)
			.unwrap();
		// IHDR follows the 8-byte signature and its chunk's length and type; its CRC covers the
		// type and the 13 bytes of data, width and height first.
		png[16..20].copy_from_slice(&width.to_be_bytes());
		png[20..24].copy_from_slice(&height.to_be_bytes());
		let crc = crc32(&png[12..29]);
		png[29..33].copy_from_slice(&crc.to_be_bytes());
		png
	}

	fn decode(png: &[u8]) -> Result<ImageData<'static>, Error> {
		image::codecs::png::PngDecoder::with_limits(std::io::Cursor::new(png), image_limits())
			.map_err(image_error)
			.and_then(decode_image)
	}

	#[test]
	fn an_image_past_the_read_limits_is_refused_before_it_is_decoded() {
		assert!(matches!(decode(&png_declaring(30_000, 30_000)), Err(Error::TooLarge { .. })));
		// Within a side, past the RGBA bytes.
		assert!(matches!(decode(&png_declaring(4096, 4097)), Err(Error::TooLarge { .. })));
		let image = decode(&png_declaring(1, 1)).unwrap();
		assert_eq!((image.width, image.height, &*image.bytes), (1, 1, &[1, 2, 3, 4][..]));
		assert!(matches!(
			check_read_size(MAX_IMAGE_BYTES + 1, MAX_IMAGE_BYTES),
			Err(Error::TooLarge { .. })
		));
		assert!(check_read_size(MAX_IMAGE_BYTES, MAX_IMAGE_BYTES).is_ok());
	}

	#[test]
	#[cfg(windows)]
	fn the_largest_bitmap_is_read_with_its_header() {
		// 4096x4096 at 32 bpp: a BITMAPV5HEADER and 64 MiB of pixels, which decode to the most RGBA
		// a read takes.
		assert!(check_read_size(124 + 4096 * 4096 * 4, MAX_IMAGE_READ_BYTES).is_ok());
	}
}

/// Common trait for sealing platform extension traits.
pub(crate) mod private {
	pub trait Sealed {}

	impl Sealed for crate::Get<'_> {}
	impl Sealed for crate::Set<'_> {}
	impl Sealed for crate::Clear<'_> {}
}
