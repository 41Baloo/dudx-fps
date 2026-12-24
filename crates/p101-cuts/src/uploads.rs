//! The upload of new meshes and textures, spread over several frames.

#[cfg(test)]
mod tests;

use crate::cut::Cut;
use p101_engine::abi::{Renderer, UploadAll, UploadList, UploadLock};
use p101_hooks::{Decision, Game, hook_site};
use std::{
    cell::Cell,
    ptr::null_mut,
    time::{Duration, Instant},
};
use windows::Win32::System::Threading::{
    CRITICAL_SECTION, EnterCriticalSection, LeaveCriticalSection,
};

pub(crate) static CUT: Cut =
    Cut::new("uploads").with_hooks(|hooks| hooks.add(|e| &e.renderer.upload_all, Upload::site()));

thread_local! {
    /// Since when no upload has emptied the lists, or `None` if the last one did.
    pub(crate) static UNFINISHED_SINCE: Cell<Option<Instant>> = const { Cell::new(None) };
}

hook_site!(
    Upload(renderer: *mut Renderer) -> u8,
    game before Uploads::before, through Uploads::upload
);

/// The game's lists of new meshes and new textures, for as long as its call of [`Upload`] lasts.
#[derive(Clone, Copy)]
pub(crate) struct Uploads {
    lists: *mut [UploadList; 2],
    lock: *mut UploadLock,
}

impl Uploads {
    const MIN_TIME_LIMIT: Duration = Duration::from_micros(750);
    /// The time limit of an upload is the time since [`UNFINISHED_SINCE`] divided by this, but at
    /// least [`Self::MIN_TIME_LIMIT`].
    const WAIT_DIVISOR: u32 = 200;

    /// Returns whether the last upload has left nothing for a later frame.
    pub fn is_finished() -> bool {
        UNFINISHED_SINCE.get().is_none()
    }

    /// Finds the lists of the renderer. If the renderer is null, the game uploads as without us.
    fn before(game: Game<'_>, renderer: *mut Renderer) -> Decision<Option<Self>, u8> {
        let layout = &game.engine().renderer;
        let lists = layout.upload_lists.address_in(renderer);
        let lock = layout.upload_lock.address_in(renderer);
        Decision::Forward(lists.zip(lock).map(|(lists, lock)| Self { lists, lock }))
    }

    /// Lets the game upload one mesh and one texture at a time until the time is up or the game
    /// cannot upload, and the rest in later frames. A C++ exception in the game's upload ends the
    /// game, so nothing has to put the rest back then.
    ///
    /// # Safety
    /// Only [`Upload`] may call this, with the game's own arguments.
    unsafe fn upload(uploads: Option<Self>, original: UploadAll, renderer: *mut Renderer) -> u8 {
        let Some(uploads) = uploads else {
            return unsafe { original(renderer) };
        };
        let start = Instant::now();
        let since = UNFINISHED_SINCE.get().unwrap_or(start);
        let time_limit = Self::MIN_TIME_LIMIT.max((start - since) / Self::WAIT_DIVISOR);
        loop {
            let rest = uploads.split_rest();
            let result = unsafe { original(renderer) };
            let is_done = uploads.put_back(rest);
            if is_done || result == 0 || start.elapsed() >= time_limit {
                UNFINISHED_SINCE.set((!is_done).then_some(since));
                return result;
            }
        }
    }

    /// Leaves the first item in each list and returns the others.
    fn split_rest(self) -> [UploadList; 2] {
        let split = |list: &mut UploadList| {
            let mut rest = *list;
            if let Some(first) = unsafe { list.first.as_mut() } {
                (rest.first, rest.len) = (first.next, list.len - 1);
                match unsafe { first.next.as_mut() } {
                    Some(next) => next.previous = null_mut(),
                    None => rest.last = null_mut(),
                }
                first.next = null_mut();
                (list.last, list.len) = (first, 1);
            }
            rest
        };
        self.with_lock(|lists| lists.each_mut().map(split))
    }

    /// Puts the items of [`Self::split_rest`] back, in front of what the lists hold by now. Returns
    /// whether both lists are empty.
    fn put_back(self, rest: [UploadList; 2]) -> bool {
        self.with_lock(|lists| {
            for (list, rest) in lists.iter_mut().zip(rest) {
                let Some(last) = (unsafe { rest.last.as_mut() }) else {
                    continue;
                };
                last.next = list.first;
                match unsafe { list.first.as_mut() } {
                    Some(first) => first.previous = rest.last,
                    None => list.last = rest.last,
                }
                list.first = rest.first;
                list.len += rest.len;
            }
            lists.iter().all(|list| list.first.is_null())
        })
    }

    fn with_lock<R>(self, work: impl FnOnce(&mut [UploadList; 2]) -> R) -> R {
        let lock = self.lock.cast::<CRITICAL_SECTION>();
        unsafe { EnterCriticalSection(lock) };
        let result = work(unsafe { &mut *self.lists });
        unsafe { LeaveCriticalSection(lock) };
        result
    }
}
