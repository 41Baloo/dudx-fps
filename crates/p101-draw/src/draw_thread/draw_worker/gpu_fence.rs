use super::DrawError;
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

pub(super) struct GpuFence(SharedObject<IDirect3DQuery9>);

impl GpuFence {
    const TIMEOUT: Duration = Duration::from_secs(1);

    pub fn new(device: &SharedDevice) -> Result<Self> {
        let query = unsafe { device.CreateQuery(D3DQUERYTYPE_EVENT) }?;
        Ok(Self(device.share(query)))
    }

    fn is_pending(&self) -> Result<bool> {
        let get_data = Interface::vtable(&*self.0).GetData;
        match unsafe { get_data(self.0.as_raw(), null_mut(), 0, D3DGETDATA_FLUSH) } {
            S_OK => Ok(false),
            S_FALSE => Ok(true),
            error => Err(error.into()),
        }
    }

    pub fn wait(&self) -> std::result::Result<(), DrawError> {
        unsafe { self.0.Issue(D3DISSUE_END) }?;
        let start = Instant::now();
        while self.is_pending()? {
            if start.elapsed() > Self::TIMEOUT {
                return Err(DrawError::GpuTimeout);
            }
            thread::yield_now();
        }
        Ok(())
    }
}
