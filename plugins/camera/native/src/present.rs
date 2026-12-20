//! The preview's way to a `<surface>`, chosen by the surface's `handleType`.

use crate::convert::{Image, Order, Placement, Scaler, Target};
use crate::session::{Keep, TargetKind, TargetSpec};

pub enum Status {
    Shown,
    /// Not shown this time, nothing wrong.
    Skipped,
    /// The surface is gone: nothing more goes to it.
    Gone,
    Failed(String),
}

/// Runs on the capture thread that made it.
pub trait Presenter {
    fn present(&mut self, image: &Image<'_>, placement: Placement) -> Status;
    /// The same surface was laid out at a new size (device pixels).
    fn resize(&mut self, width: u32, height: u32);
}

/// `keep` holds the surface while the presenter lives.
#[cfg_attr(not(windows), allow(unused_variables))]
pub fn create(spec: &TargetSpec, keep: Keep) -> Result<Box<dyn Presenter>, String> {
    match spec.kind {
        TargetKind::Frames => Ok(Box::new(Frames::new(spec)?)),
        #[cfg(windows)]
        TargetKind::Panel => Ok(Box::new(crate::windows::panel::Panel::new(spec, keep)?)),
        #[cfg(target_os = "linux")]
        TargetKind::Gl => Ok(Box::new(crate::linux::gl::GlPresenter::new(spec)?)),
        other => Err(format!("this platform has no {other:?} surfaces")),
    }
}

/// `TarveFrames`: the picture at the surface's size, handed to `tarve_surface_present` (which
/// copies it). The buffer is kept between frames.
pub struct Frames {
    handle: u64,
    width: u32,
    height: u32,
    pixels: Vec<u8>,
    scaler: Scaler,
    present: crate::runtime::Present,
}

impl Frames {
    pub fn new(spec: &TargetSpec) -> Result<Frames, String> {
        let present = crate::runtime::get()
            .present
            .ok_or("the Tarve runtime's tarve_surface_present was not found (camera_init)")?;
        let mut frames = Frames {
            handle: spec.handle,
            width: 0,
            height: 0,
            pixels: Vec::new(),
            scaler: Scaler::default(),
            present,
        };
        frames.resize(spec.width, spec.height);
        Ok(frames)
    }
}

impl Presenter for Frames {
    fn present(&mut self, image: &Image<'_>, placement: Placement) -> Status {
        if self.width == 0 || self.height == 0 {
            return Status::Skipped;
        }
        let stride = self.width as usize * 4;
        let mut target = Target {
            data: &mut self.pixels,
            width: self.width,
            height: self.height,
            stride,
            order: Order::Bgra,
        };
        self.scaler.draw(image, placement, &mut target);
        // SAFETY: `pixels` holds stride × height bytes; the runtime copies them before returning.
        let code = unsafe {
            (self.present)(
                self.handle,
                self.pixels.as_ptr(),
                self.width,
                self.height,
                stride as u32,
                crate::runtime::PRESENT_BGRX,
            )
        };
        match code {
            0 => Status::Shown,
            -1 => Status::Gone,
            code => Status::Failed(format!("tarve_surface_present returned {code}")),
        }
    }

    fn resize(&mut self, width: u32, height: u32) {
        // The runtime refuses pictures above 16384 a side.
        self.width = width.min(16384);
        self.height = height.min(16384);
        self.pixels
            .resize(self.width as usize * self.height as usize * 4, 0);
    }
}
