//! `windowBackdrop`: the windows behind, blurred by DWM (the host backdrop WinUI's Acrylic is
//! made of), under boxes of the UI. The UI swap chain is shown by a topmost DirectComposition
//! target; this is a Windows.UI.Composition target under it on the same window, one sprite per
//! box painting the host backdrop brush, clipped to the box's rounded rectangle (antialiased)
//! inside the rounded clip around it. The UI draws the box's background over it as its tint.

use crate::d3d11_overlay::OverlayPlacement;
use std::cell::RefCell;
use windows::System::{DispatcherQueue, DispatcherQueueController};
use windows::UI::Composition::Desktop::DesktopWindowTarget;
use windows::UI::Composition::{
    CompositionBrush, CompositionClip, CompositionGeometry, CompositionRoundedRectangleGeometry,
    Compositor, ContainerVisual, SpriteVisual, Visual,
};
use windows::Win32::Foundation::HWND;
use windows::Win32::System::WinRT::Composition::ICompositorDesktopInterop;
use windows::Win32::System::WinRT::{
    CreateDispatcherQueueController, DQTAT_COM_NONE, DQTYPE_THREAD_CURRENT, DispatcherQueueOptions,
    RO_INIT_SINGLETHREADED, RoInitialize,
};
use windows::core::Interface;
use windows_numerics::{Vector2, Vector3};

/// One `windowBackdrop` box of a frame, in window device pixels.
#[derive(Clone, Copy, PartialEq, Debug)]
pub(crate) struct BackdropBox {
    pub placement: OverlayPlacement,
    /// The box's corner radius.
    pub radius: f32,
    pub opacity: f32,
}

struct Slot {
    /// Holds the sprite inside the rounded clip around the box.
    outer: Visual,
    outer_clip: CompositionRoundedRectangleGeometry,
    sprite: SpriteVisual,
    shape: CompositionRoundedRectangleGeometry,
    shown: Option<BackdropBox>,
}

pub(crate) struct HostBackdrop {
    compositor: Compositor,
    _target: DesktopWindowTarget,
    root: ContainerVisual,
    brush: CompositionBrush,
    slots: Vec<Slot>,
}

thread_local! {
    /// The window thread's dispatcher queue: Windows.UI.Composition commits on it, between the
    /// messages the event loop pumps.
    static QUEUE: RefCell<Option<DispatcherQueueController>> = const { RefCell::new(None) };
}

fn win(error: windows::core::Error) -> String {
    format!("0x{:08x} {}", error.code().0 as u32, error.message())
}

fn geometric_clip(
    compositor: &Compositor,
    geometry: &CompositionRoundedRectangleGeometry,
) -> windows::core::Result<CompositionClip> {
    let geometry: CompositionGeometry = geometry.cast()?;
    compositor
        .CreateGeometricClipWithGeometry(&geometry)?
        .cast()
}

impl HostBackdrop {
    pub(crate) fn new(hwnd: HWND) -> Result<Self, String> {
        use windows_sys::Win32::Graphics::Dwm::{
            DWMWA_USE_HOSTBACKDROPBRUSH, DwmSetWindowAttribute,
        };
        // Already initialized (OLE, an earlier call) answers S_FALSE or RPC_E_CHANGED_MODE:
        // WinRT is usable either way.
        let _ = unsafe { RoInitialize(RO_INIT_SINGLETHREADED) };
        if DispatcherQueue::GetForCurrentThread().is_err() {
            let controller = unsafe {
                CreateDispatcherQueueController(DispatcherQueueOptions {
                    dwSize: size_of::<DispatcherQueueOptions>() as u32,
                    threadType: DQTYPE_THREAD_CURRENT,
                    apartmentType: DQTAT_COM_NONE,
                })
            }
            .map_err(win)?;
            QUEUE.with(|queue| *queue.borrow_mut() = Some(controller));
        }
        let on: i32 = 1;
        // Windows 11 (build 22000+): earlier builds have no host backdrop.
        let result = unsafe {
            DwmSetWindowAttribute(
                hwnd.0,
                DWMWA_USE_HOSTBACKDROPBRUSH as u32,
                (&on as *const i32).cast(),
                size_of::<i32>() as u32,
            )
        };
        if result < 0 {
            return Err(format!(
                "no host backdrop on this Windows version (0x{:08x})",
                result as u32
            ));
        }
        let make = || -> windows::core::Result<Self> {
            let compositor = Compositor::new()?;
            let target = unsafe {
                compositor
                    .cast::<ICompositorDesktopInterop>()?
                    .CreateDesktopWindowTarget(hwnd, false)?
            };
            let root = compositor.CreateContainerVisual()?;
            target.SetRoot(&root)?;
            let brush: CompositionBrush = compositor.CreateHostBackdropBrush()?.cast()?;
            Ok(Self {
                compositor,
                _target: target,
                root,
                brush,
                slots: Vec::new(),
            })
        };
        make().map_err(win)
    }

    /// Shows this frame's boxes; the compositor commits them on the window thread's queue.
    pub(crate) fn update(&mut self, boxes: &[BackdropBox]) -> Result<(), String> {
        self.sync(boxes).map_err(win)
    }

    fn sync(&mut self, boxes: &[BackdropBox]) -> windows::core::Result<()> {
        let children = self.root.Children()?;
        while self.slots.len() > boxes.len() {
            if let Some(slot) = self.slots.pop() {
                children.Remove(&slot.outer)?;
            }
        }
        while self.slots.len() < boxes.len() {
            let outer = self.compositor.CreateContainerVisual()?;
            let outer_clip = self.compositor.CreateRoundedRectangleGeometry()?;
            outer.SetClip(&geometric_clip(&self.compositor, &outer_clip)?)?;
            let sprite = self.compositor.CreateSpriteVisual()?;
            sprite.SetBrush(&self.brush)?;
            let shape = self.compositor.CreateRoundedRectangleGeometry()?;
            sprite.SetClip(&geometric_clip(&self.compositor, &shape)?)?;
            outer.Children()?.InsertAtTop(&sprite.cast::<Visual>()?)?;
            let outer: Visual = outer.cast()?;
            children.InsertAtTop(&outer)?;
            self.slots.push(Slot {
                outer,
                outer_clip,
                sprite,
                shape,
                shown: None,
            });
        }
        for (slot, item) in self.slots.iter_mut().zip(boxes) {
            if slot.shown == Some(*item) {
                continue;
            }
            let [x0, y0, x1, y1] = item.placement.dest;
            let size = Vector2 {
                X: (x1 - x0).max(0.0),
                Y: (y1 - y0).max(0.0),
            };
            // The rounded clip around the box (a scroll area, a rounded parent); none: the box.
            let (clip, clip_radius) = match item.placement.clip {
                Some((rect, radii)) => (rect, radii.into_iter().fold(0.0, f32::max)),
                None => (item.placement.dest, item.radius),
            };
            slot.outer_clip.SetOffset(Vector2 {
                X: clip[0],
                Y: clip[1],
            })?;
            slot.outer_clip.SetSize(Vector2 {
                X: (clip[2] - clip[0]).max(0.0),
                Y: (clip[3] - clip[1]).max(0.0),
            })?;
            slot.outer_clip.SetCornerRadius(Vector2 {
                X: clip_radius,
                Y: clip_radius,
            })?;
            slot.sprite.SetOffset(Vector3 {
                X: x0,
                Y: y0,
                Z: 0.0,
            })?;
            slot.sprite.SetSize(size)?;
            slot.sprite.SetOpacity(item.opacity)?;
            slot.shape.SetSize(size)?;
            slot.shape.SetCornerRadius(Vector2 {
                X: item.radius,
                Y: item.radius,
            })?;
            slot.shown = Some(*item);
        }
        Ok(())
    }
}
