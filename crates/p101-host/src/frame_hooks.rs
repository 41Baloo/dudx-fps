use crate::{
    frame_log::FrameLog, game_clock::GameClock, overlay::Overlay,
    refresh_rate_limit::RefreshRateLimit,
};
use p101_cuts::Cuts;
use p101_draw::DrawThread;
use p101_engine::{
    Engine,
    abi::{Client, ClientObject, SimpleMethod, Timer},
};
use p101_hooks::{Decision, Feature, Game, HookError, HookSet, Live, hook_site};
use std::{cell::Cell, sync::Once, time::Instant};
use windows::Win32::Foundation::HWND;

static FEATURE: Feature = Feature::new("frame hooks");

thread_local! {
    static HAS_BEGUN_UPDATE: Cell<bool> = const { Cell::new(false) };
}

hook_site!(
    UpdateObject(object: *mut ClientObject, timer: *mut Timer),
    game before FrameHooks::before_update,
);
hook_site!(
    LimitFrameRate(client: *mut Client),
    any before FrameHooks::before_limit_frame_rate,
    through FrameHooks::run_limiter,
    closed FrameHooks::on_frame_end_after_shutdown,
);

pub struct FrameHooks;

impl FrameHooks {
    pub fn add_hooks(engine: Live<Engine>, hooks: &mut HookSet) -> Result<(), HookError> {
        let mut hooks = hooks.for_feature(engine, &FEATURE);
        hooks.add(|e| &e.object.update, UpdateObject::site())?;
        hooks.add(|e| &e.client.limit_frame_rate, LimitFrameRate::site())
    }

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

    /// Whichever thread calls the limiter is the game's, and from here on it is known as such.
    fn before_limit_frame_rate(client: *mut Client) -> Decision<Option<HWND>, ()> {
        let end_frame = |game: Game<'_>| {
            Self::on_frame_end(game);
            Cuts::active_game_window(game, client)
        };
        let active_window = unsafe { Game::run_as_game_thread(end_frame) };
        Decision::Forward(active_window)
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

    /// # Safety
    /// Only `LimitFrameRate` may call this, with the game's own arguments.
    unsafe fn run_limiter(
        active_window: Option<HWND>,
        original: SimpleMethod<Client>,
        client: *mut Client,
    ) {
        Cuts::build_waiting_figures();
        if let Some(window) = active_window {
            FEATURE.try_with_game(|game| RefreshRateLimit::wait_for_frame_end(game, window));
        } else {
            unsafe { original(client) };
        }
    }

    fn on_frame_end_after_shutdown() {
        Game::try_with(DrawThread::on_frame_end_after_shutdown);
        Cuts::build_waiting_figures();
    }
}
