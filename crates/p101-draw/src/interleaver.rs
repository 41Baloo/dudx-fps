mod device_objects;

pub use device_objects::DeviceObjects;

use crate::{
    SharedDevice,
    commands::{Command, CommandReader, DeviceState, ObjectAddress},
    player::CommandPlayer,
};
use hashbrown::HashSet;
use std::mem::replace;
use windows::Win32::Graphics::Direct3D9::D3DLOCK_DISCARD;

/// Plays the game's calls and ours in turn, so that each call of the game finds the device as the
/// game left it.
///
/// Each frame begins with [`begin_frame`](Self::begin_frame), and an extra frame, which plays the
/// last one again, with [`rewind`](Self::rewind). One that is shown takes [`play`](Self::play) for
/// the game's calls and [`play_ours`](Self::play_ours) for ours, and ends with
/// [`restore_game_state`](Self::restore_game_state). One that is not shown takes only
/// [`skip`](Self::skip).
pub struct Interleaver {
    pub objects: DeviceObjects,
    player: CommandPlayer,
    /// The settings that the device has.
    device_state: Box<DeviceState>,
    /// The settings that the game's next call relies on.
    game_state: Box<DeviceState>,
    /// `game_state` at the start of the frame.
    start_state: Box<DeviceState>,
    /// Between `device_state` and `game_state`.
    difference: Difference,
    /// The failure count when the device's settings were last read back and repaired.
    failure_count_at_repair: u32,
}

/// Which settings may differ.
#[derive(Clone, Copy, PartialEq)]
enum Difference {
    None,
    DrawState,
    All,
}

impl Interleaver {
    /// `game_state` must be what the device has now.
    pub fn new(device: SharedDevice, game_state: Box<DeviceState>) -> Self {
        Self {
            player: CommandPlayer::new(device),
            objects: DeviceObjects::default(),
            device_state: game_state.clone(),
            start_state: game_state.clone(),
            game_state,
            difference: Difference::None,
            failure_count_at_repair: 0,
        }
    }

    /// Returns the settings that the game's next call relies on.
    pub fn game_state(&self) -> &DeviceState {
        &self.game_state
    }

    /// Returns the settings that the first call of the frame relies on.
    pub fn start_state(&self) -> &DeviceState {
        &self.start_state
    }

    pub fn failure_count(&self) -> u32 {
        self.player.failure_count()
    }

    /// Returns whether a call has failed within the last second.
    pub fn has_failed_recently(&self) -> bool {
        self.player.has_failed_recently()
    }

    /// Marks the start of the game's next frame, to which [`rewind`](Self::rewind) goes back.
    pub fn begin_frame(&mut self) {
        self.start_state.copy_from(&self.game_state);
    }

    /// Goes back to the start of the frame, to play it again.
    pub fn rewind(&mut self) {
        self.game_state.copy_from(&self.start_state);
        self.difference = Difference::All;
    }

    /// Plays the calls of a frame without draws of ours, and leaves the device with the game's
    /// settings.
    pub fn play_all(&mut self, commands: CommandReader<'_>) {
        for command in commands {
            self.play(&command);
        }
        self.restore_game_state();
    }

    /// Plays a call of the game.
    ///
    /// While the device differs from the game's settings, as after our draws, a setting of the draw
    /// state is only noted. The next call that is no setting brings the device up to date first, so
    /// that nothing is restored that the game changes anyway.
    #[inline]
    pub fn play(&mut self, command: &Command<'_>) {
        let sets_draw_state = self.game_state.draw_state.apply(command).is_some();
        let sets_anything = sets_draw_state || self.game_state.apply_to_slot(command).is_some();
        if self.difference != Difference::None {
            if sets_draw_state {
                return;
            }
            if !sets_anything {
                self.sync_device();
            }
        }
        self.device_state.apply(command);
        self.player.play(command);
    }

    /// Plays only the writes into buffers, except those that `next` discards before use.
    pub fn skip(&mut self, commands: CommandReader<'_>, next: Option<CommandReader<'_>>) {
        self.difference = Difference::All;
        for command in commands.clone() {
            self.game_state.apply(&command);
        }
        let discarded = self.discarded_before_use(next);
        for command in commands {
            if let Some((buffer, _)) = command.buffer_write()
                && !discarded.contains(&buffer)
            {
                self.player.play(&command);
            }
        }
    }

    fn discarded_before_use(&self, next: Option<CommandReader<'_>>) -> HashSet<ObjectAddress> {
        let mut state = self.game_state.draw_state.clone();
        let (mut used, mut discarded) = (HashSet::new(), HashSet::new());
        for command in next.into_iter().flatten() {
            if command.is_draw() {
                used.extend(state.bound_objects());
            } else if let Some((buffer, flags)) = command.buffer_write() {
                if used.insert(buffer) && flags & D3DLOCK_DISCARD as u32 != 0 {
                    discarded.insert(buffer);
                }
            } else {
                state.apply(&command);
            }
        }
        discarded
    }

    /// Plays calls of ours, and leaves out those that set what the device has already. They may
    /// change only the draw state.
    pub fn play_ours(&mut self, commands: CommandReader<'_>) {
        if self.difference == Difference::All {
            self.sync_device();
        }
        self.difference = Difference::DrawState;
        for command in commands {
            if self.device_state.draw_state.apply(&command) != Some(false) {
                self.player.play(&command);
            }
        }
    }

    /// Gives the device the game's settings back. After a failed call it also reads the device's
    /// settings and repairs them once, because we no longer know them.
    pub fn restore_game_state(&mut self) {
        self.sync_device();
        if self.failure_count() != self.failure_count_at_repair {
            self.player.set_state(&self.game_state);
            self.failure_count_at_repair = self.failure_count();
        }
    }

    /// Gives the device the settings of the game where they differ.
    #[cold]
    fn sync_device(&mut self) {
        let (device_state, game_state) = (&mut self.device_state, &self.game_state);
        let play = |command: Command<'_>| self.player.play(&command);
        match replace(&mut self.difference, Difference::None) {
            Difference::None => {}
            Difference::DrawState => {
                let draw_state = &mut device_state.draw_state;
                draw_state.change_to(&game_state.draw_state, play);
            }
            Difference::All => device_state.change_to(game_state, play),
        }
    }

    /// Leaves the device with the settings of `state`, which are the game's at the end of the loop,
    /// and returns how many calls have failed.
    ///
    /// The device first gets our own `game_state`, which may lack the settings of a frame that was
    /// not played to its end. That is all it gets if its own settings cannot be read back.
    pub fn finish(mut self, state: &DeviceState) -> u32 {
        self.sync_device();
        self.player.set_state(state);
        self.failure_count()
    }
}
