use super::{DrawError, SPIN};
use crate::{IS_LIMITED_TO_REFRESH_RATE, SharedDevice, device::SharedObject};
use std::{
    ptr::null_mut,
    sync::atomic::Ordering::Relaxed,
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
    last_wait: Duration,
}

impl GpuFence {
    const TIMEOUT: Duration = Duration::from_secs(1);

    pub fn new(device: &SharedDevice) -> Result<Self> {
        let query = unsafe { device.CreateQuery(D3DQUERYTYPE_EVENT) }?;
        Ok(Self {
            query: device.share(query),
            last_wait: Duration::ZERO,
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

    pub fn wait(&mut self) -> std::result::Result<(), DrawError> {
        unsafe { self.query.Issue(D3DISSUE_END) }?;
        let start = Instant::now();
        while self.is_pending()? {
            let waited = start.elapsed();
            if waited > Self::TIMEOUT {
                return Err(DrawError::GpuTimeout);
            }
            if IS_LIMITED_TO_REFRESH_RATE.load(Relaxed) && waited + SPIN < self.last_wait {
                thread::sleep(Duration::from_micros(500));
            } else {
                thread::yield_now();
            }
        }
        self.last_wait = start.elapsed();
        Ok(())
    }
}
