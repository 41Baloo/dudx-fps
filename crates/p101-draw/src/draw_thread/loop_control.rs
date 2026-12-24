use super::{
    FEATURE, PLAN_QUEUE,
    command_encoder::EncodeError,
    device_hooks::{BackBuffer, DeviceVtable},
    draw_loop::DrawLoop,
};
use crate::{DeviceError, SharedDevice};
use std::{
    cell::RefCell,
    mem::replace,
    time::{Duration, Instant},
};
use windows::Win32::Graphics::Direct3D9::{
    D3DBACKBUFFER_TYPE_MONO, D3DSBT_ALL, D3DSWAPEFFECT, D3DSWAPEFFECT_DISCARD, IDirect3DDevice9,
};

/// Why there is no draw thread for the game's device.
#[derive(Debug, thiserror::Error)]
pub(super) enum StartError {
    #[error("the mirror has no plan yet")]
    NoPlan,
    #[error(transparent)]
    Device(#[from] DeviceError),
    #[error(
        "the game runs in exclusive full screen, which the draw thread does not support; use a window"
    )]
    FullScreen,
    #[error("the swap effect is {}, not D3DSWAPEFFECT_DISCARD", .0.0)]
    SwapEffectNotDiscard(D3DSWAPEFFECT),
    #[error("the render target is not the back buffer")]
    TargetIsNotBackBuffer,
    #[error("the device also draws into render target {0}")]
    MultipleRenderTargets(u32),
    #[error("cannot make a state block, perhaps because a program records one: {0}")]
    StateBlock(windows::core::Error),
    #[error("cannot read the device state: {0}")]
    ReadState(#[from] EncodeError),
    #[error("Direct3D: {0}")]
    Direct3D(#[from] windows::core::Error),
    #[error("cannot start the thread: {0}")]
    Thread(#[from] std::io::Error),
}

thread_local! {
    static LOOP_CONTROL: RefCell<LoopControl> = RefCell::default();
}

/// When the next loop starts, and what the log says about it.
#[derive(Default)]
pub(super) struct LoopControl {
    /// `None` while a loop runs, and until the first `Present` after it.
    next_start: Option<Instant>,
    /// Why the last start that the log tells of failed.
    logged_reason: Option<String>,
    /// Whether the log says since then that a plan is missing.
    has_logged_no_plan: bool,
}

impl LoopControl {
    /// From the first `Present` without a loop, or from a start that failed, to the next start.
    const RESTART_DELAY: Duration = Duration::from_secs(2);

    /// Starts the loop for the device that the game has just presented, if one is due.
    pub fn on_present(device: &IDirect3DDevice9) {
        FEATURE.try_with_game(|_| {
            if LOOP_CONTROL.with_borrow_mut(Self::poll_start) {
                let has_plan = PLAN_QUEUE.get().is_some_and(|plans| !plans.is_empty());
                let result = if has_plan {
                    Self::start_loop(device)
                } else {
                    Err(StartError::NoPlan)
                };
                LOOP_CONTROL.with_borrow_mut(|control| control.finish_start(result));
            }
        });
    }

    /// Lets no loop start before this time is over. The log says again why none starts.
    #[cfg(feature = "testing")]
    pub fn delay_start(delay: Duration) {
        LOOP_CONTROL.set(Self {
            next_start: Some(Instant::now() + delay),
            ..Self::default()
        });
    }

    /// Starts the loop. Makes a state block first, only because that fails while a program records one:
    /// the recording would swallow what the draw thread sets.
    pub fn start_loop(device: &IDirect3DDevice9) -> Result<(), StartError> {
        unsafe { device.CreateStateBlock(D3DSBT_ALL) }.map_err(StartError::StateBlock)?;
        let device = SharedDevice::new(device.clone())?.with_methods(DeviceVtable::original());
        let back_buffer = Self::check_swap_chain(&device)?;
        DrawLoop::start(device, back_buffer)
    }

    /// Returns the back buffer, or the reason why the draw thread cannot present the swap chain.
    fn check_swap_chain(device: &SharedDevice) -> Result<BackBuffer, StartError> {
        let parameters = device.present_parameters()?;
        let back_buffer = unsafe { device.GetBackBuffer(0, 0, D3DBACKBUFFER_TYPE_MONO) }?;
        let render_target_at = |index| unsafe { device.GetRenderTarget(index) };
        let render_target = render_target_at(0)?;
        if !parameters.Windowed.as_bool() {
            Err(StartError::FullScreen)
        } else if parameters.SwapEffect != D3DSWAPEFFECT_DISCARD {
            Err(StartError::SwapEffectNotDiscard(parameters.SwapEffect))
        } else if render_target != back_buffer {
            Err(StartError::TargetIsNotBackBuffer)
        } else if let Some(index) = (1..4).find(|&index| render_target_at(index).is_ok()) {
            Err(StartError::MultipleRenderTargets(index))
        } else {
            Ok(BackBuffer::new(&back_buffer)?)
        }
    }

    /// Returns whether a loop is to start now. The first call without a loop begins the delay.
    fn poll_start(&mut self) -> bool {
        if DrawLoop::is_running() {
            self.next_start = None;
            return false;
        }
        let now = Instant::now();
        now >= *self.next_start.get_or_insert(now + Self::RESTART_DELAY)
    }

    /// Logs what came of a start, and why it failed only if the log does not say so yet. If only a plan
    /// was missing, the next `Present` tries again, otherwise the first one after the delay.
    fn finish_start(&mut self, result: Result<(), StartError>) {
        match result {
            Ok(()) => {
                *self = Self::default();
                tracing::info!("draw thread started");
            }
            Err(error @ StartError::NoPlan) => {
                if !replace(&mut self.has_logged_no_plan, true) {
                    tracing::info!("draw thread waits to start: {error}");
                }
            }
            Err(error) => {
                self.next_start = Some(Instant::now() + Self::RESTART_DELAY);
                let reason = Some(error.to_string());
                if self.logged_reason != reason {
                    tracing::warn!("draw thread not started: {error}");
                    self.logged_reason = reason;
                    self.has_logged_no_plan = false;
                }
            }
        }
    }
}
