use super::{DrawError, SPIN};
use crate::{SharedDevice, device::SharedObject};
use std::{
    ptr::null_mut,
    thread,
    time::{Duration, Instant},
};
use windows::{
    Win32::{
        Foundation::{S_FALSE, S_OK},
        Graphics::Direct3D9::{
            D3DGETDATA_FLUSH, D3DISSUE_END, D3DQUERYTYPE_EVENT, IDirect3DQuery9,
        },
    },
    core::{Interface, Result},
};

pub(super) struct GpuFence {
    query: SharedObject<IDirect3DQuery9>,
    issued_at: Option<Instant>,
    last_gpu_time: Option<Duration>,
}

impl GpuFence {
    const TIMEOUT: Duration = Duration::from_secs(1);

    pub fn new(device: &SharedDevice) -> Result<Self> {
        let query = unsafe { device.CreateQuery(D3DQUERYTYPE_EVENT) }?;
        Ok(Self {
            query: device.share(query),
            issued_at: None,
            last_gpu_time: None,
        })
    }

    fn is_pending(&self) -> Result<bool> {
        let get_data = Interface::vtable(&*self.query).GetData;
        match unsafe { get_data(self.query.as_raw(), null_mut(), 0, D3DGETDATA_FLUSH) } {
            S_OK => Ok(false),
            S_FALSE => Ok(true),
            error => Err(error.into()),
        }
    }

    /// Returns the time at which the GPU finishes the picture, a guess if `can_start_next` ends the wait.
    pub fn wait(
        &mut self,
        can_sleep: bool,
        can_start_next: impl FnMut(Duration) -> bool,
    ) -> std::result::Result<Instant, DrawError> {
        if let Some(issued_at) = self.issued_at.take() {
            self.wait_since(issued_at, can_sleep, |_| false)?;
        }
        unsafe { self.query.Issue(D3DISSUE_END) }?;
        self.wait_since(Instant::now(), can_sleep, can_start_next)
    }

    fn wait_since(
        &mut self,
        issued_at: Instant,
        can_sleep: bool,
        mut can_start_next: impl FnMut(Duration) -> bool,
    ) -> std::result::Result<Instant, DrawError> {
        while self.is_pending()? {
            let now = Instant::now();
            if now - issued_at > Self::TIMEOUT {
                return Err(DrawError::GpuTimeout);
            }
            let left = self
                .last_gpu_time
                .map(|time| (issued_at + time).saturating_duration_since(now));
            if let Some(left) = left
                && can_start_next(left)
            {
                self.issued_at = Some(issued_at);
                return Ok(now + left);
            }
            if can_sleep && left > Some(SPIN) {
                thread::sleep(Duration::from_micros(500));
            } else {
                thread::yield_now();
            }
        }
        let end = Instant::now();
        self.last_gpu_time = Some(end - issued_at);
        Ok(end)
    }
}
