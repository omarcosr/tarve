//! The CPU renderer's raster thread: a frame's display list is rasterized there while the
//! window's thread applies the app's next update, lays it out and records it. The window's
//! thread presents the finished pixels (softbuffer's surface belongs to it); on Windows the raster
//! thread draws them into the surface's bitmap itself (`FrameTarget`).
use super::*;
use std::sync::{Condvar, mpsc};

/// The raster thread's state: the rasterizer and the retained frame it draws into.
pub(super) struct CpuRaster {
    pub(super) context: CpuRenderContext,
    pub(super) resources: CpuResources,
    pub(super) scratch: Vec<u8>,
    pub(super) shadows: ShadowCache,
    pub(super) masks: crate::cpu_display::GlyphMasks,
    /// The retained frame, packed for softbuffer (on Windows it is in the surface's bitmap,
    /// `target`), and its size.
    #[cfg(not(target_os = "windows"))]
    pub(super) pixels: Vec<u32>,
    pub(super) size: (u16, u16),
    /// Windows: the address of the bitmap holding the retained frame.
    #[cfg(target_os = "windows")]
    target: usize,
    /// The context's helper threads (`cpu_render_settings`).
    pub(super) threads: u16,
}

/// One frame to rasterize: scrolled pixels to move, then the regions of `list` that changed.
pub(super) struct CpuJob {
    pub(super) list: Arc<DisplayList>,
    pub(super) regions: Vec<vello::kurbo::Rect>,
    pub(super) blits: Vec<ScrollBlit>,
    pub(super) size: (u16, u16),
    pub(super) background: vello::peniko::Color,
    pub(super) alpha: bool,
    pub(super) scale: f64,
    #[cfg(target_os = "windows")]
    pub(super) target: FrameTarget,
}

/// Windows: the surface's bitmap (softbuffer's DIB section), `size` pixels, which the raster
/// thread draws the frame into: the window's thread presents it as it is, so the frame is not
/// kept a second time.
#[cfg(target_os = "windows")]
#[derive(Clone, Copy)]
pub(super) struct FrameTarget {
    pub(super) pixels: *mut u32,
    pub(super) len: usize,
}

// SAFETY: plain memory, which the window's thread neither reads nor frees while the raster thread
// draws into it: `CpuGraphics::render` waits for the frame in flight before it presents it or
// resizes the surface, and the worker is dropped before the surface.
#[cfg(target_os = "windows")]
unsafe impl Send for FrameTarget {}

/// Windows: one write per page of `target`, so that the pages are there before the first frame
/// draws into them.
#[cfg(target_os = "windows")]
fn commit(target: FrameTarget) {
    for index in (0..target.len).step_by(4096 / size_of::<u32>()) {
        // SAFETY: in bounds; the bitmap is the worker's until its first frame (`FrameTarget`).
        unsafe { target.pixels.add(index).write_volatile(0) };
    }
}

/// Tests: frames drawn whole into a frame new to the raster thread, and partial redraws found equal
/// to a whole one (TARVE_CPU_DAMAGE_CHECK=1).
#[cfg(test)]
pub(crate) static NEW_FRAMES: std::sync::atomic::AtomicUsize =
    std::sync::atomic::AtomicUsize::new(0);
#[cfg(test)]
pub(crate) static CHECKED_REDRAWS: std::sync::atomic::AtomicUsize =
    std::sync::atomic::AtomicUsize::new(0);
/// Tests: frames of a window on this background (RGBA, little-endian) panic half drawn, as many
/// times as `PANICS_LEFT` says.
#[cfg(test)]
pub(crate) static PANIC_BACKGROUND: std::sync::atomic::AtomicU32 =
    std::sync::atomic::AtomicU32::new(0);
#[cfg(test)]
pub(crate) static PANICS_LEFT: std::sync::atomic::AtomicUsize =
    std::sync::atomic::AtomicUsize::new(0);

impl CpuRaster {
    fn draw(&mut self, job: &CpuJob) -> Result<vello::kurbo::Rect, String> {
        let (width, height) = (usize::from(job.size.0), usize::from(job.size.1));
        let full = vello::kurbo::Rect::new(0.0, 0.0, width as f64, height as f64);
        let mut regions = job.regions.clone();
        let mut blits = job.blits.as_slice();
        // A bitmap made for a new size holds no frame yet.
        #[cfg(target_os = "windows")]
        let fresh = self.target != job.target.pixels as usize;
        #[cfg(not(target_os = "windows"))]
        let fresh = self.pixels.len() != width * height;
        if self.size != job.size || fresh {
            #[cfg(target_os = "windows")]
            {
                self.target = job.target.pixels as usize;
            }
            #[cfg(not(target_os = "windows"))]
            {
                self.pixels.clear();
                self.pixels.resize(width * height, 0);
            }
            self.size = job.size;
            regions = vec![full];
            blits = &[];
            #[cfg(test)]
            NEW_FRAMES.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            // A window resized across the helper threshold rasterizes with its new count.
            let settings = cpu_render_settings(width * height);
            if settings.num_threads != self.threads {
                self.threads = settings.num_threads;
                self.context = CpuRenderContext::new_with(job.size.0, job.size.1, settings);
            }
        }
        #[cfg(target_os = "windows")]
        if job.target.len != width * height {
            return Err(format!(
                "CPU frame bitmap holds {} pixels, not {width} × {height}",
                job.target.len
            ));
        }
        // SAFETY: the bitmap of `job.size`, nobody else's while this job runs (`FrameTarget`).
        #[cfg(target_os = "windows")]
        let pixels = unsafe { std::slice::from_raw_parts_mut(job.target.pixels, job.target.len) };
        #[cfg(not(target_os = "windows"))]
        let pixels = &mut self.pixels[..];
        // Glass reads what lies under it: a region alone is drawn only over the backdrop the
        // last frame cached, when nothing under the glass changed (and nothing scrolled).
        if job.list.has_glass()
            && regions != [full]
            && (!blits.is_empty()
                || !crate::glass::cpu::backdrop_reusable(
                    &job.list,
                    (u32::from(job.size.0), u32::from(job.size.1)),
                    job.background,
                    cfg!(target_os = "android") && !job.alpha,
                    job.scale,
                ))
        {
            regions = vec![full];
            blits = &[];
        }
        for blit in blits {
            blit.apply(pixels, width, height);
        }
        for region in &regions {
            rasterize_cpu_region(
                &mut self.context,
                &mut self.resources,
                &job.list,
                CpuFrame {
                    pixels: &mut *pixels,
                    width,
                    height,
                    alpha: job.alpha,
                },
                &mut self.scratch,
                Some(&mut self.shadows),
                *region,
                job.background,
                Some(job.scale),
                Some(&mut self.masks),
            );
        }
        #[cfg(test)]
        if u32::from_le_bytes(job.background.to_rgba8().to_u8_array())
            == PANIC_BACKGROUND.load(std::sync::atomic::Ordering::Relaxed)
            && PANICS_LEFT
                .try_update(
                    std::sync::atomic::Ordering::Relaxed,
                    std::sync::atomic::Ordering::Relaxed,
                    |left| left.checked_sub(1),
                )
                .is_ok()
        {
            panic!("raster test panic");
        }
        // What changed on screen: the regions drawn and the pixels moved.
        let region = regions
            .iter()
            .copied()
            .chain(blits.iter().map(|blit| blit.rect))
            .reduce(|all, rect| all.union(rect))
            .unwrap_or(vello::kurbo::Rect::ZERO);
        // Moved pixels are checked too, even when the move spans the whole frame.
        if (region != full || !blits.is_empty()) && cpu_damage_check() {
            check_partial_redraw(
                &mut self.context,
                &mut self.resources,
                &job.list,
                pixels,
                width,
                height,
                region,
                job.background,
                job.alpha,
                Some(job.scale),
            )
            .map_err(|error| match error {
                RenderError::Fatal(message) | RenderError::RecoverDevice(message) => message,
            })?;
            #[cfg(test)]
            CHECKED_REDRAWS.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        }
        self.shadows.next_frame();
        Ok(region)
    }
}

/// The last finished job's region (or its error), until the window's thread takes it.
type Finished = (
    Mutex<Option<Result<vello::kurbo::Rect, RenderError>>>,
    Condvar,
);

/// The raster thread. TARVE_CPU_PIPELINE=0 rasterizes each frame before presenting it, as
/// the window's thread did itself.
pub(super) struct CpuWorker {
    pub(super) raster: Arc<Mutex<CpuRaster>>,
    jobs: Option<mpsc::Sender<CpuJob>>,
    finished: Arc<Finished>,
    thread: Option<std::thread::JoinHandle<()>>,
    in_flight: bool,
    pub(super) pipelined: bool,
    /// Windows: the first frame's bitmap still being committed on the raster thread (`commit`),
    /// which `settle` waits for: the surface may not replace it before.
    #[cfg(target_os = "windows")]
    committing: Option<mpsc::Receiver<()>>,
}

impl CpuWorker {
    /// `wake` runs on the raster thread when a frame is done (a redraw request presents it).
    /// Windows: the thread first commits `target`, the bitmap of the first frame, while the
    /// window's thread opens the window.
    /// A panic ends the thread and becomes its last result, a lost device: the window's graphics
    /// are made again, and fail with its message when they keep panicking. The thread's queue
    /// closes after that result is in, where a `submit` the queue refuses finds the panic.
    pub(super) fn new(
        (width, height): (u16, u16),
        #[cfg(target_os = "windows")] target: FrameTarget,
        wake: impl Fn() + Send + 'static,
    ) -> Result<Self, String> {
        let settings = cpu_render_settings(usize::from(width) * usize::from(height));
        let raster = Arc::new(Mutex::new(CpuRaster {
            threads: settings.num_threads,
            context: CpuRenderContext::new_with(width, height, settings),
            resources: CpuResources::new(),
            scratch: Vec::new(),
            shadows: ShadowCache::new(),
            masks: crate::cpu_display::GlyphMasks::new(),
            #[cfg(not(target_os = "windows"))]
            pixels: Vec::new(),
            size: (0, 0),
            #[cfg(target_os = "windows")]
            target: 0,
        }));
        let finished: Arc<Finished> = Arc::new((Mutex::new(None), Condvar::new()));
        let (jobs, receiver) = mpsc::channel::<CpuJob>();
        #[cfg(target_os = "windows")]
        let (committed, committing) = mpsc::sync_channel::<()>(1);
        let thread = {
            let raster = raster.clone();
            let finished = finished.clone();
            std::thread::Builder::new()
                .name("tarve-cpu-raster".into())
                .spawn(move || {
                    let served = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                        #[cfg(target_os = "windows")]
                        {
                            commit(target);
                            let _ = committed.send(());
                        }
                        for job in &receiver {
                            let result = match raster.lock() {
                                Ok(mut raster) => raster.draw(&job).map_err(RenderError::Fatal),
                                Err(_) => {
                                    Err(RenderError::Fatal("CPU raster state poisoned".into()))
                                }
                            };
                            drop(job);
                            if let Ok(mut slot) = finished.0.lock() {
                                *slot = Some(result);
                            }
                            finished.1.notify_all();
                            wake();
                        }
                    }));
                    if let Err(panic) = served {
                        let message = panic
                            .downcast_ref::<&str>()
                            .map(|message| message.to_string())
                            .or_else(|| panic.downcast_ref::<String>().cloned())
                            .unwrap_or_default();
                        *finished
                            .0
                            .lock()
                            .unwrap_or_else(std::sync::PoisonError::into_inner) =
                            Some(Err(RenderError::RecoverDevice(format!(
                                "CPU raster thread panicked: {message}"
                            ))));
                        finished.1.notify_all();
                        wake();
                    }
                })
                .map_err(|error| format!("CPU raster thread: {error}"))?
        };
        Ok(Self {
            raster,
            jobs: Some(jobs),
            finished,
            thread: Some(thread),
            in_flight: false,
            pipelined: std::env::var_os("TARVE_CPU_PIPELINE").is_none_or(|value| value != "0"),
            #[cfg(target_os = "windows")]
            committing: Some(committing),
        })
    }

    pub(super) fn submit(&mut self, job: CpuJob) -> Result<(), RenderError> {
        if !self
            .jobs
            .as_ref()
            .is_some_and(|jobs| jobs.send(job).is_ok())
        {
            let panicked = self
                .finished
                .0
                .lock()
                .ok()
                .and_then(|mut slot| slot.take())
                .and_then(Result::err);
            return Err(
                panicked.unwrap_or_else(|| RenderError::Fatal("CPU raster thread stopped".into()))
            );
        }
        self.in_flight = true;
        Ok(())
    }

    /// Waits for the job in flight, if any: the region it drew.
    pub(super) fn settle(&mut self) -> Result<Option<vello::kurbo::Rect>, RenderError> {
        #[cfg(target_os = "windows")]
        if let Some(committing) = self.committing.take() {
            let _ = committing.recv();
        }
        if !self.in_flight {
            return Ok(None);
        }
        let poisoned = |_| RenderError::Fatal("CPU raster result poisoned".into());
        let (slot, ready) = &*self.finished;
        let mut slot = slot.lock().map_err(poisoned)?;
        while slot.is_none() {
            slot = ready.wait(slot).map_err(poisoned)?;
        }
        self.in_flight = false;
        slot.take().expect("checked above").map(Some)
    }
}

impl Drop for CpuWorker {
    fn drop(&mut self) {
        self.jobs = None;
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}
