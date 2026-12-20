//! A single-producer, single-consumer ring of frames that neither side ever waits on and that
//! allocates nothing after creation, for an audio thread to hand frames to another thread. A
//! full ring makes room by dropping its oldest frames (counted); a consumer whose copy the producer
//! overtook meanwhile discards that copy and takes the frames that are left. The bytes are relaxed
//! atomics, so a copy racing an overwrite reads stale values (then thrown away), never torn memory.

use std::sync::atomic::{AtomicU8, AtomicU64, Ordering};

pub struct Ring {
    data: Box<[AtomicU8]>,
    frame_bytes: usize,
    /// Bytes taken (by the consumer, or dropped by the producer), ever.
    read: AtomicU64,
    /// Bytes added, ever.
    write: AtomicU64,
    dropped: AtomicU64,
}

impl Ring {
    pub fn new(frames: usize, frame_bytes: usize) -> Ring {
        let frame_bytes = frame_bytes.max(1);
        Ring {
            data: (0..frames.max(1) * frame_bytes)
                .map(|_| AtomicU8::new(0))
                .collect(),
            frame_bytes,
            read: AtomicU64::new(0),
            write: AtomicU64::new(0),
            dropped: AtomicU64::new(0),
        }
    }

    pub fn capacity(&self) -> usize {
        self.data.len()
    }

    /// Frames dropped to make room, ever.
    pub fn dropped(&self) -> u64 {
        self.dropped.load(Ordering::Relaxed)
    }

    /// Producer only: appends whole frames, dropping the oldest when they do not fit (the start
    /// of `data` itself when it is longer than the ring). Returns the frames dropped.
    pub fn push(&self, data: &[u8]) -> u64 {
        let capacity = self.data.len();
        let mut data = &data[..data.len() / self.frame_bytes * self.frame_bytes];
        let mut dropped = 0u64;
        if data.len() > capacity {
            dropped += (data.len() - capacity) as u64;
            data = &data[data.len() - capacity..];
        }
        let len = data.len() as u64;
        let write = self.write.load(Ordering::Relaxed);
        let mut read = self.read.load(Ordering::Acquire);
        while write + len - read > capacity as u64 {
            let to = write + len - capacity as u64;
            match self
                .read
                .compare_exchange_weak(read, to, Ordering::AcqRel, Ordering::Acquire)
            {
                Ok(_) => {
                    dropped += to - read;
                    break;
                }
                Err(now) => read = now,
            }
        }
        let start = (write % capacity as u64) as usize;
        let first = data.len().min(capacity - start);
        for (slot, byte) in self.data[start..start + first].iter().zip(&data[..first]) {
            slot.store(*byte, Ordering::Relaxed);
        }
        for (slot, byte) in self.data.iter().zip(&data[first..]) {
            slot.store(*byte, Ordering::Relaxed);
        }
        self.write.store(write + len, Ordering::Release);
        let frames = dropped / self.frame_bytes as u64;
        if frames > 0 {
            self.dropped.fetch_add(frames, Ordering::Relaxed);
        }
        frames
    }

    /// Consumer only: moves the oldest whole frames, up to `out.len()` bytes, into `out`.
    /// Returns the bytes moved.
    pub fn pop(&self, out: &mut [u8]) -> usize {
        let capacity = self.data.len() as u64;
        let room = (out.len() / self.frame_bytes * self.frame_bytes) as u64;
        loop {
            let read = self.read.load(Ordering::Acquire);
            let write = self.write.load(Ordering::Acquire);
            let len = write.saturating_sub(read).min(room) as usize;
            if len == 0 {
                return 0;
            }
            let start = (read % capacity) as usize;
            let first = len.min(capacity as usize - start);
            for (byte, slot) in out[..first]
                .iter_mut()
                .zip(&self.data[start..start + first])
            {
                *byte = slot.load(Ordering::Relaxed);
            }
            for (byte, slot) in out[first..len].iter_mut().zip(self.data.iter()) {
                *byte = slot.load(Ordering::Relaxed);
            }
            // Fails only when the producer dropped frames meanwhile: the copy may hold newer bytes.
            if self
                .read
                .compare_exchange(read, read + len as u64, Ordering::AcqRel, Ordering::Acquire)
                .is_ok()
            {
                return len;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn frames_come_out_in_order_across_the_wrap() {
        let ring = Ring::new(4, 2);
        let mut out = [0u8; 8];
        assert_eq!(ring.push(&[1, 1, 2, 2, 3, 3]), 0);
        assert_eq!(ring.pop(&mut out[..4]), 4);
        assert_eq!(out[..4], [1, 1, 2, 2]);
        assert_eq!(ring.push(&[4, 4, 5, 5, 6, 6]), 0);
        assert_eq!(ring.pop(&mut out), 8);
        assert_eq!(out, [3, 3, 4, 4, 5, 5, 6, 6]);
        assert_eq!(ring.pop(&mut out), 0);
    }

    #[test]
    fn a_full_ring_drops_the_oldest_frames_and_counts_them() {
        let ring = Ring::new(3, 1);
        assert_eq!(ring.push(&[1, 2]), 0);
        assert_eq!(ring.push(&[3, 4]), 1);
        assert_eq!(ring.push(&[5, 6, 7, 8, 9]), 5);
        assert_eq!(ring.dropped(), 6);
        let mut out = [0u8; 8];
        assert_eq!(ring.pop(&mut out), 3);
        assert_eq!(out[..3], [7, 8, 9]);
    }

    #[test]
    fn a_consumer_racing_a_producer_gets_every_kept_frame_once_in_order() {
        let ring = std::sync::Arc::new(Ring::new(64, 4));
        const FRAMES: u32 = 200_000;
        let producer = {
            let ring = ring.clone();
            std::thread::spawn(move || {
                for chunk in (0..FRAMES).collect::<Vec<_>>().chunks(7) {
                    let bytes: Vec<u8> =
                        chunk.iter().flat_map(|frame| frame.to_le_bytes()).collect();
                    ring.push(&bytes);
                }
            })
        };
        let mut seen = 0u64;
        let mut last = None::<u32>;
        let mut out = [0u8; 40];
        loop {
            let finished = producer.is_finished();
            let bytes = ring.pop(&mut out);
            for frame in out[..bytes].as_chunks::<4>().0 {
                let frame = u32::from_le_bytes(*frame);
                assert!(
                    last.is_none_or(|last| frame > last),
                    "{frame} after {last:?}"
                );
                last = Some(frame);
                seen += 1;
            }
            if bytes == 0 && finished {
                break;
            }
        }
        producer.join().unwrap();
        assert_eq!(seen + ring.dropped(), u64::from(FRAMES));
        assert_eq!(last, Some(FRAMES - 1));
    }
}
