//! Our hooks on a frame of the game, in the order in which they run: from the update of its root object to
//! its frame limiter.

use crate::{frame_log::FrameLog, game_clock::GameClock, overlay::Overlay};
use p101_cuts::Cuts;
use p101_draw::DrawThread;
use p101_engine::{
    Engine,
    abi::{Client, ClientObject, SimpleMethod, Timer},
};
use p101_hooks::{Decision, Feature, Game, HookError, HookSet, Live, hook_site};
use std::{cell::Cell, sync::Once, time::Instant};

static FEATURE: Feature = Feature::new("frame hooks");

thread_local! {
    /// Whether the game has begun to update its root object, and with it all others, in this frame.
    static HAS_BEGUN_UPDATE: Cell<bool> = const { Cell::new(false) };
}

hook_site!(
    UpdateObject(object: *mut ClientObject, timer: *mut Timer),
    game before FrameHooks::before_update,
);
hook_site!(
    LimitFrameRate(client: *mut Client),
    any before FrameHooks::before_limit_frame_rate,
    through FrameHooks::run_or_skip_limiter,
    closed FrameHooks::on_frame_end_after_shutdown,
);

pub struct FrameHooks;

impl FrameHooks {
    pub fn add_hooks(engine: Live<Engine>, hooks: &mut HookSet) -> Result<(), HookError> {
        let mut hooks = hooks.for_feature(engine, &FEATURE);
        hooks.add(|e| &e.object.update, UpdateObject::site())?;
        hooks.add(|e| &e.client.limit_frame_rate, LimitFrameRate::site())
    }

    /// Corrects the game's clock before the update of the root object, which updates all others. The hook runs for
    /// each object. If the root cannot be read, the first object of a frame stands for it, and the log says why the
    /// clock is not corrected.
    fn before_update(game: Game<'_>, object: *mut ClientObject, _: *mut Timer) -> Decision<(), ()> {
        if HAS_BEGUN_UPDATE.get() {
            return Decision::Forward(());
        }
        let layout = &game.engine().client;
        let root = game
            .client()
            .and_then(|client| game.read_field(&layout.root_object, client));
        let corrected = match root {
            Ok(root) if root != object => return Decision::Forward(()),
            Ok(_) => GameClock::correct(game),
            Err(error) => Err(error),
        };
        HAS_BEGUN_UPDATE.set(true);
        if let Err(error) = corrected {
            static LOGGED: Once = Once::new();
            LOGGED.call_once(|| tracing::warn!("game clock not corrected: {error}"));
        }
        Decision::Forward(())
    }

    /// Ends the frame and decides whether the limiter is skipped. Whichever thread calls the limiter is the
    /// game's, and from here on it is known as such.
    fn before_limit_frame_rate(client: *mut Client) -> Decision<bool, ()> {
        let end_frame = |game: Game<'_>| {
            Self::on_frame_end(game);
            Cuts::should_skip_frame_limiter(game, client)
        };
        let is_skipped = unsafe { Game::run_as_game_thread(end_frame) };
        Decision::Forward(is_skipped)
    }

    fn on_frame_end(game: Game<'_>) {
        HAS_BEGUN_UPDATE.set(false);
        let now = Instant::now();
        Overlay::on_frame_end(game, now);
        if p101_hooks::Log::DETAILED {
            FrameLog::on_frame_end(game, now);
        }
        Cuts::on_frame_end(game);
    }

    /// Builds a part of the figures that a cut spreads over several frames, then runs the limiter unless it is skipped.
    /// The engine builds them, so an exception of the game may leave through this.
    ///
    /// # Safety
    /// Only `LimitFrameRate` may call this, with the game's own arguments.
    unsafe fn run_or_skip_limiter(
        is_skipped: bool,
        original: SimpleMethod<Client>,
        client: *mut Client,
    ) {
        Cuts::build_waiting_figures();
        if !is_skipped {
            unsafe { original(client) };
        }
    }

    /// Ends what the shutdown left open: the draw loop and the figures that wait. This runs inside our panic barrier,
    /// so a C++ exception from the build of a figure ends the process, as it would without us.
    fn on_frame_end_after_shutdown() {
        Game::try_with(DrawThread::on_frame_end_after_shutdown);
        Cuts::build_waiting_figures();
    }
}
