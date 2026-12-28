//! Delta updates: a release can carry, beside each executable, binary diffs from earlier builds
//! (`tarve release --delta-from`). A delta is gzip of: "TARVEDLT", format 1, the target size, then
//! operations (1: copy <offset> <length> from the installed executable, 2: add <length> literal
//! bytes, 0: end), numbers as unsigned LEB128, lengths above 0 (packages/core/src/update-delta.ts).
use super::Error;
use flate2::read::GzDecoder;
use sha2::{Digest, Sha256};
use std::fs::{File, OpenOptions};
use std::io::{BufRead, BufReader, Read, Seek, SeekFrom, Write};
use std::path::Path;

const MAGIC: &[u8; 8] = b"TARVEDLT";
const CHUNK: usize = 256 * 1024;

/// Fails once more than `left` bytes came through.
struct Bounded<R> {
    source: R,
    left: u64,
    exceeded: bool,
}

impl<R: Read> Read for Bounded<R> {
    fn read(&mut self, buffer: &mut [u8]) -> std::io::Result<usize> {
        let read = self.source.read(buffer)?;
        match self.left.checked_sub(read as u64) {
            Some(left) => {
                self.left = left;
                Ok(read)
            }
            None => {
                self.exceeded = true;
                Err(std::io::Error::other("too large"))
            }
        }
    }
}

type Stream = BufReader<Bounded<GzDecoder<BufReader<File>>>>;

fn invalid(message: impl Into<String>) -> Error {
    Error::Invalid(message.into())
}

/// What a failed read of the unpacked delta means: it unpacks to too much, or the gzip is bad.
fn read_error(stream: &Stream) -> Error {
    if stream.get_ref().exceeded {
        invalid("Update delta unpacks to more than its target size allows")
    } else {
        invalid("Update delta is not valid gzip")
    }
}

fn truncated() -> Error {
    invalid("Update delta is truncated")
}

fn byte(stream: &mut Stream) -> Result<u8, Error> {
    match stream.fill_buf() {
        Ok([first, ..]) => {
            let first = *first;
            stream.consume(1);
            Ok(first)
        }
        Ok([]) => Err(truncated()),
        Err(_) => Err(read_error(stream)),
    }
}

fn number(stream: &mut Stream) -> Result<u64, Error> {
    let (mut value, mut scale) = (0u64, 1u64);
    loop {
        let byte = byte(stream)?;
        value += u64::from(byte & 0x7f) * scale;
        if byte < 0x80 {
            return Ok(value);
        }
        scale *= 128;
        if scale > 1 << 53 {
            return Err(invalid("Update delta holds an invalid number"));
        }
    }
}

/// Rebuilds the new executable at `output` from the installed `base` and the gzipped delta file at
/// `delta`, a chunk at a time; the SHA-256 (hex) of what it wrote, flushed to disk. `target_size` is
/// the size the signed release gives the executable: a delta building anything else, reading past
/// the end of `base`, holding an operation of no length or more than that size calls for, or
/// malformed is refused (and whatever was written is left for the caller to remove).
pub(super) fn apply_update_delta(
    base: &Path,
    delta: &Path,
    output: &Path,
    target_size: u64,
) -> Result<String, Error> {
    let mut input = File::open(base)?;
    let base_size = input.metadata()?.len();
    let unpacked = GzDecoder::new(BufReader::with_capacity(CHUNK, File::open(delta)?));
    // Literal bytes take one byte each and an operation a few more: twice the target and some
    // slack is more than any delta tarve release writes.
    let mut stream = BufReader::with_capacity(
        CHUNK,
        Bounded {
            source: unpacked,
            left: target_size * 2 + (1 << 20),
            exceeded: false,
        },
    );
    let mut magic = [0u8; 9];
    for slot in &mut magic {
        *slot = byte(&mut stream)?;
    }
    if &magic[..8] != MAGIC || magic[8] != 1 {
        return Err(invalid("Not a Tarve update delta"));
    }
    let declared = number(&mut stream)?;
    if declared != target_size {
        return Err(invalid(format!(
            "Update delta builds {declared} bytes, the release's executable has {target_size}"
        )));
    }
    let mut options = OpenOptions::new();
    options.write(true).create(true).truncate(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o755);
    }
    let mut out = options.open(output)?;
    let mut hash = Sha256::new();
    let mut buffer = vec![0u8; CHUNK];
    let mut written = 0u64;
    loop {
        let op = number(&mut stream)?;
        if op == 0 {
            break;
        }
        if op != 1 && op != 2 {
            return Err(invalid(format!(
                "Update delta has an unknown operation {op}"
            )));
        }
        let offset = if op == 1 { number(&mut stream)? } else { 0 };
        let length = number(&mut stream)?;
        if length == 0 {
            return Err(invalid("Update delta holds an operation of no length"));
        }
        if length > target_size - written {
            return Err(invalid(
                "Update delta writes past the release's executable size",
            ));
        }
        let mut left = length;
        if op == 1 {
            if offset > base_size || length > base_size - offset {
                return Err(invalid("Update delta reads past the installed executable"));
            }
            input.seek(SeekFrom::Start(offset))?;
            while left > 0 {
                let want = left.min(CHUNK as u64) as usize;
                let read = input.read(&mut buffer[..want])?;
                if read == 0 {
                    return Err(invalid("The installed executable is shorter than it was"));
                }
                out.write_all(&buffer[..read])?;
                hash.update(&buffer[..read]);
                left -= read as u64;
            }
        } else {
            while left > 0 {
                let run = match stream.fill_buf() {
                    Ok([]) => return Err(truncated()),
                    Ok(run) => run,
                    Err(_) => return Err(read_error(&stream)),
                };
                let take = run.len().min(left.min(CHUNK as u64) as usize);
                out.write_all(&run[..take])?;
                hash.update(&run[..take]);
                stream.consume(take);
                left -= take as u64;
            }
        }
        written += length;
    }
    match stream.fill_buf() {
        Ok([]) => {}
        Ok(_) => return Err(invalid("Update delta has data after its end")),
        Err(_) => return Err(read_error(&stream)),
    }
    if written != target_size {
        return Err(invalid("Update delta is incomplete"));
    }
    out.sync_all()?;
    Ok(super::hex(&hash.finalize()))
}
