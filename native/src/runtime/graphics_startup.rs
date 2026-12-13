//! Graphics startup and recovery: the CPU renderer of the first frames, its hand-over to the GPU,
//! and the recovery policy after a device loss.
use super::*;

impl App {
    /// Opens the window's graphics, on the CPU first when the GPU device is still being created.
    pub(super) fn create_graphics_window_cpu_first(
        &mut self,
        event_loop: &ActiveEventLoop,
        attributes: winit::window::WindowAttributes,
        without_redirection: bool,
        transparent: bool,
    ) -> Result<(Arc<Window>, Graphics), String> {
        // Waiting for the GPU device would hold the first frame (D3D11 creation takes ~60 ms,
        // ~250 ms from a cold start): an opaque window starts on the CPU renderer and switches
        // once the device exists, whether the app asked for the GPU or left it to Tarve. The
        // frames look the same; only the renderer behind them changes.
        #[cfg(target_os = "windows")]
        let cpu_first = matches!(
            self.document.renderer,
            crate::protocol::RendererPreference::Auto | crate::protocol::RendererPreference::Gpu
        ) && !transparent
            && std::env::var_os("TARVE_RENDERER").is_none()
            && std::env::var_os("WGPU_BACKEND").is_none()
            && std::env::var_os("TARVE_CPU_FIRST").is_none_or(|value| value != "0")
            // A `<scene>` starts on Vello (`Graphics::new_for`), not on the CPU then D3D11.
            && self.tree.scene_ids().next().is_none()
            && crate::d3d11::prewarm_pending();
        #[cfg(not(target_os = "windows"))]
        let cpu_first = {
            let _ = transparent;
            false
        };
        // Android draws on the GPU too: Vello's pipelines come from a disk cache after the first
        // launch (renderer/pipeline_cache.rs), so the first frame takes ~0.15 s, and the CPU
        // renderer cannot hand the surface over to Vulkan (Android keeps it connected to the CPU).
        let preference = self.document.renderer;
        if cpu_first {
            self.document.renderer = crate::protocol::RendererPreference::Cpu;
        }
        let created = self.create_graphics_window(event_loop, attributes, without_redirection);
        if cpu_first {
            self.document.renderer = preference;
            self.gpu_upgrade = created.is_ok();
            // The loop sleeps until then: `upgrade_graphics` runs as it wakes.
            #[cfg(target_os = "windows")]
            if self.gpu_upgrade {
                let proxy = self.event_proxy.clone();
                crate::d3d11::when_prewarmed(move || {
                    let _ = proxy.send_event(Command::GpuReady);
                });
            }
        }
        created
    }
    /// Paints the frame and saves its picture. A device just made again paints once more when its
    /// first frame brought back images only the lost device held (`sync_d3d11_images`).
    pub(super) fn capture_frame(
        &mut self,
        background: vello::peniko::Color,
        path: &str,
        new_device: bool,
    ) -> Result<(), CaptureError> {
        let prepared = self.prepare().and_then(|prepared| {
            if new_device && self.tree.dirty.paint {
                self.prepare()
            } else {
                Ok(prepared)
            }
        });
        match prepared {
            Err(RenderError::RecoverDevice(message)) => Err(CaptureError::RecoverDevice(message)),
            Err(RenderError::Fatal(message)) => Err(CaptureError::FatalGpu(message)),
            Ok(_) => match &mut self.graphics {
                GraphicsState::Ready(graphics) => {
                    graphics.capture(&self.scene, self.glass.as_ref(), background, path)
                }
                _ => Err(CaptureError::Request("Window renderer is not ready".into())),
            },
        }
    }
    /// GPU frames are checked against Vello's buffer sizes a frame late (renderer.rs): true when
    /// the last one overflowed and must be drawn again. Polls again shortly while one is pending.
    pub(super) fn poll_gpu_check(&mut self) -> bool {
        let check = match &mut self.graphics {
            GraphicsState::Ready(graphics) => graphics.poll_gpu_check(),
            _ => None,
        };
        self.gpu_check_pending = check == Some(false);
        check == Some(true)
    }
    /// Hands the window from the CPU renderer of the first frames to the GPU, once its device exists.
    pub(super) fn upgrade_graphics(&mut self) {
        #[cfg(target_os = "windows")]
        {
            if !self.gpu_upgrade || crate::d3d11::prewarm_pending() {
                return;
            }
            self.gpu_upgrade = false;
            let (Some(window), GraphicsState::Ready(old)) = (self.window.clone(), &self.graphics)
            else {
                return;
            };
            let (frames, generation) = (old.frames(), old.generation());
            match Graphics::new(
                window,
                self.document.renderer,
                self.document.window.backdrop.transparent(),
            ) {
                Ok(mut graphics) => {
                    graphics.restore_counters(frames, generation.saturating_add(1));
                    self.graphics = GraphicsState::Ready(Box::new(graphics));
                    self.tree.dirty.paint = true;
                    self.tree.dirty.full_paint = true;
                    self.request_present_now();
                }
                Err(message) => self.events.push(error(format!(
                    "GPU renderer unavailable, staying on the CPU: {message}"
                ))),
            }
        }
    }
}

pub(crate) fn graphics_fault_action(kind: GraphicsFaultKind) -> GraphicsFaultAction {
    match kind {
        GraphicsFaultKind::DeviceLost | GraphicsFaultKind::Internal => {
            GraphicsFaultAction::RecoverDevice
        }
        GraphicsFaultKind::OutOfMemory | GraphicsFaultKind::Validation => {
            GraphicsFaultAction::Fatal
        }
    }
}

pub(crate) fn graphics_recovery_delay(attempt: u8) -> Duration {
    match attempt {
        0 | 1 => Duration::from_millis(100),
        2 => Duration::from_millis(250),
        _ => Duration::from_millis(500),
    }
}

pub(crate) fn graphics_recovery_failure_action(attempts: u8) -> GraphicsRecoveryFailureAction {
    if attempts >= MAX_GRAPHICS_RECOVERY_ATTEMPTS {
        GraphicsRecoveryFailureAction::Fatal
    } else {
        GraphicsRecoveryFailureAction::RetryAfter(graphics_recovery_delay(attempts))
    }
}

pub(crate) fn graphics_recovery_circuit_action(
    recoveries_in_window: usize,
) -> GraphicsRecoveryCircuitAction {
    if recoveries_in_window >= MAX_GRAPHICS_RECOVERY_EPISODES {
        GraphicsRecoveryCircuitAction::Fatal
    } else {
        GraphicsRecoveryCircuitAction::Allow
    }
}

pub(crate) fn graphics_recoveries_after_stability(
    recovery_episodes: usize,
    stable_for: Duration,
) -> usize {
    if stable_for >= GRAPHICS_RECOVERY_WINDOW {
        0
    } else {
        recovery_episodes
    }
}

#[derive(Debug, PartialEq, Eq)]
pub(crate) enum CaptureOutcome {
    Captured,
    /// Answered with this error, handled as any capture error.
    Failed(CaptureError),
    /// The device was lost and could not be made again: answered with the loss, while the
    /// recovery it started goes on by its own schedule.
    Unrecovered(String),
}

/// A capture that finds its device lost has it made again (`recover`: true when a renderer is
/// ready), moves what decodes onto the device to the new one (`reattach`: textures of the lost
/// device must not be bound on the new one) and is taken once more on it (`capture`'s flag).
pub(crate) fn capture_recovering<S>(
    state: &mut S,
    mut capture: impl FnMut(&mut S, bool) -> Result<(), CaptureError>,
    recover: impl FnOnce(&mut S, &str) -> bool,
    reattach: impl FnOnce(&mut S),
) -> CaptureOutcome {
    match capture(state, false) {
        Ok(()) => CaptureOutcome::Captured,
        Err(CaptureError::RecoverDevice(cause)) => {
            if !recover(state, &cause) {
                return CaptureOutcome::Unrecovered(cause);
            }
            reattach(state);
            match capture(state, true) {
                Ok(()) => CaptureOutcome::Captured,
                Err(error) => CaptureOutcome::Failed(error),
            }
        }
        Err(error) => CaptureOutcome::Failed(error),
    }
}
