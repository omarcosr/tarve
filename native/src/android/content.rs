//! `content://` URIs (what the photo picker returns) read as files: the ContentResolver opens
//! a descriptor and Rust reads it. The JS app's `fs` calls (src/android/qjs.rs) and the
//! `readContent` request (crate::device) come through here.

use super::with_env;
use jni::objects::{JObject, JValue};
use std::io::{self, Read, Seek, SeekFrom};
use std::os::fd::FromRawFd;
use std::sync::Arc;

pub(crate) fn is_content(path: &str) -> bool {
    path.starts_with("content://")
}

/// The Java exception's name decides the error kind: a missing document, or no grant to it.
fn failure(message: String) -> io::Error {
    let kind = if message.contains("FileNotFoundException") {
        io::ErrorKind::NotFound
    } else if message.contains("SecurityException") {
        io::ErrorKind::PermissionDenied
    } else {
        io::ErrorKind::Other
    };
    io::Error::new(kind, message)
}

fn uri<'local>(env: &mut jni::JNIEnv<'local>, text: &str) -> jni::errors::Result<JObject<'local>> {
    let text = env.new_string(text)?;
    env.call_static_method(
        "android/net/Uri",
        "parse",
        "(Ljava/lang/String;)Landroid/net/Uri;",
        &[JValue::Object(&text)],
    )?
    .l()
}

fn resolver<'local>(
    env: &mut jni::JNIEnv<'local>,
    activity: &JObject,
) -> jni::errors::Result<JObject<'local>> {
    env.call_method(
        activity,
        "getContentResolver",
        "()Landroid/content/ContentResolver;",
        &[],
    )?
    .l()
}

/// Opens the document for reading.
pub(crate) fn open(location: &str) -> io::Result<std::fs::File> {
    let fd = with_env(|env, activity| {
        let resolver = resolver(env, activity)?;
        let uri = uri(env, location)?;
        let mode = env.new_string("r")?;
        let descriptor = env
            .call_method(
                &resolver,
                "openFileDescriptor",
                "(Landroid/net/Uri;Ljava/lang/String;)Landroid/os/ParcelFileDescriptor;",
                &[JValue::Object(&uri), JValue::Object(&mode)],
            )?
            .l()?;
        if descriptor.is_null() {
            return Ok(-1);
        }
        env.call_method(&descriptor, "detachFd", "()I", &[])?.i()
    })
    .map_err(failure)?;
    if fd < 0 {
        return Err(io::Error::new(
            io::ErrorKind::NotFound,
            format!("no provider answered for {location}"),
        ));
    }
    // SAFETY: detachFd hands the descriptor over; the File closes it.
    Ok(unsafe { std::fs::File::from_raw_fd(fd) })
}

pub(crate) fn read(location: &str) -> io::Result<Vec<u8>> {
    let mut bytes = Vec::new();
    open(location)?.read_to_end(&mut bytes)?;
    Ok(bytes)
}

/// The document's bytes read straight into the buffer the app gets (`readContent`): a file
/// (media is) of its size at once, else whatever the provider streams.
pub(crate) fn read_shared(location: &str) -> io::Result<Arc<[u8]>> {
    let mut file = open(location)?;
    let metadata = file.metadata()?;
    if metadata.is_file()
        && let Ok(length) = usize::try_from(metadata.len())
    {
        let bytes = Arc::<[u8]>::new_zeroed_slice(length);
        // SAFETY: zeroed bytes are valid u8s.
        let mut bytes = unsafe { bytes.assume_init() };
        let buffer = Arc::get_mut(&mut bytes).expect("a new Arc has one owner");
        file.read_exact(buffer)?;
        // A document that grew while it was read is read again as a stream.
        if file.read(&mut [0])? == 0 {
            return Ok(bytes);
        }
        drop(bytes);
        file.seek(SeekFrom::Start(0))?;
    }
    let mut bytes = Vec::new();
    file.read_to_end(&mut bytes)?;
    Ok(Arc::from(bytes))
}

/// The document's size: its descriptor's when it is a file (media is), else what the
/// provider's `_size` column says.
pub(crate) fn size(location: &str) -> io::Result<u64> {
    let metadata = open(location)?.metadata()?;
    if metadata.is_file() {
        return Ok(metadata.len());
    }
    with_env(|env, activity| {
        let resolver = resolver(env, activity)?;
        let uri = uri(env, location)?;
        let column = env.new_string("_size")?;
        let columns = env.new_object_array(1, "java/lang/String", &column)?;
        let null = JObject::null();
        let cursor = env
            .call_method(
                &resolver,
                "query",
                "(Landroid/net/Uri;[Ljava/lang/String;Ljava/lang/String;[Ljava/lang/String;Ljava/lang/String;)Landroid/database/Cursor;",
                &[
                    JValue::Object(&uri),
                    JValue::Object(&columns),
                    JValue::Object(&null),
                    JValue::Object(&null),
                    JValue::Object(&null),
                ],
            )?
            .l()?;
        if cursor.is_null() {
            return Ok(0);
        }
        let size = if env.call_method(&cursor, "moveToFirst", "()Z", &[])?.z()? {
            env.call_method(&cursor, "getLong", "(I)J", &[JValue::Int(0)])?
                .j()?
        } else {
            0
        };
        env.call_method(&cursor, "close", "()V", &[])?;
        Ok(size.max(0) as u64)
    })
    .map_err(failure)
}
