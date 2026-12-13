//! The Media Engine's audio streams.
use super::*;

/// A string or GUID stream attribute of the engine's stream `index`.
fn engine_attribute(
    engine: &IMFMediaEngineEx,
    index: u32,
    key: &windows::core::GUID,
) -> (String, Option<windows::core::GUID>) {
    use windows::Win32::System::Com::StructuredStorage::PropVariantClear;
    use windows::Win32::System::Variant::{VT_CLSID, VT_LPWSTR};
    unsafe {
        let Ok(mut value) = engine.GetStreamAttribute(index, key) else {
            return (String::new(), None);
        };
        let inner = &value.Anonymous.Anonymous;
        let out = if inner.vt == VT_LPWSTR {
            (
                inner.Anonymous.pwszVal.to_string().unwrap_or_default(),
                None,
            )
        } else if inner.vt == VT_CLSID && !inner.Anonymous.puuid.is_null() {
            (String::new(), Some(*inner.Anonymous.puuid))
        } else {
            (String::new(), None)
        };
        let _ = PropVariantClear(&mut value);
        out
    }
}

/// Frames per second of the engine's selected video stream, when the file tells it.
pub(super) fn engine_frame_rate(engine: &IMFMediaEngine) -> Option<f64> {
    use windows::Win32::System::Variant::VT_UI8;
    let engine = engine.cast::<IMFMediaEngineEx>().ok()?;
    let count = unsafe { engine.GetNumberOfStreams() }.unwrap_or(0);
    let index = (0..count).find(|&index| {
        engine_attribute(&engine, index, &MF_MT_MAJOR_TYPE).1 == Some(MFMediaType_Video)
            && unsafe { engine.GetStreamSelection(index) }.is_ok_and(|on| on.as_bool())
    })?;
    let value = unsafe { engine.GetStreamAttribute(index, &MF_MT_FRAME_RATE) }.ok()?;
    let inner = unsafe { &value.Anonymous.Anonymous };
    if inner.vt != VT_UI8 {
        return None;
    }
    // A ratio: numerator in the high 32 bits, denominator in the low.
    let packed = unsafe { inner.Anonymous.uhVal };
    let (numerator, denominator) = ((packed >> 32) as u32, packed as u32);
    (numerator > 0 && denominator > 0).then(|| f64::from(numerator) / f64::from(denominator))
}

/// The engine's audio streams, numbered as it numbers them.
pub(super) fn engine_tracks(engine: &IMFMediaEngine) -> Vec<AudioTrack> {
    let Ok(engine) = engine.cast::<IMFMediaEngineEx>() else {
        return Vec::new();
    };
    let count = unsafe { engine.GetNumberOfStreams() }.unwrap_or(0);
    (0..count)
        .filter(|&index| {
            engine_attribute(&engine, index, &MF_MT_MAJOR_TYPE).1 == Some(MFMediaType_Audio)
        })
        .map(|index| {
            let subtype = engine_attribute(&engine, index, &MF_MT_SUBTYPE).1;
            AudioTrack {
                index,
                label: engine_attribute(&engine, index, &MF_SD_STREAM_NAME).0,
                language: engine_attribute(&engine, index, &MF_SD_LANGUAGE).0,
                enabled: unsafe { engine.GetStreamSelection(index) }.is_ok_and(|on| on.as_bool()),
                codec: subtype.as_ref().map(audio_codec).unwrap_or_default(),
                // The engine does not say whether its decoder plays the stream: an MFT
                // can be registered for AC-3 and still not decode it.
                playable: None,
            }
        })
        .collect()
}
