use crate::{
    frame_hooks::FrameHooks,
    mouse_look::MouseLook,
    overlay::{Overlay, UpdateNotice},
    preview_speed::PreviewSpeed,
    refresh_rate_limit::RefreshRateLimit,
    settings::SettingsFile,
    smooth_camera::SmoothCamera,
    split_hooks::SplitHooks,
    text_speed::TextSpeed,
};
use p101_cuts::{CompiledShaderCache, Cuts};
use p101_draw::DrawThread;
use p101_engine::Engine;
use p101_hooks::{
    EngineError, Game, HookError, HookSet, Live, LoadedModule, PRODUCT, Session, Shutdown,
};
use p101_mirror::live::LiveMirror;
use p101_scene::{extract::SceneExtraction, stream::StreamSender};
use std::{
    env,
    fmt::Display,
    io,
    path::{Path, PathBuf},
};

#[derive(Debug, thiserror::Error)]
enum StartupError {
    #[error("cannot find the engine: {0}")]
    Engine(#[from] EngineError),
    #[error("cannot install a hook: {0}")]
    Hook(#[from] HookError),
    #[error("cannot start a thread: {0}")]
    Thread(#[from] io::Error),
}

pub struct Startup;

impl Startup {
    pub fn run(session: &mut Session) {
        match Self::start(session) {
            Ok(()) | Err(StartupError::Hook(HookError::ShuttingDown)) => {}
            Err(error) => {
                if let StartupError::Engine(EngineError::Resolve { .. }) = error {
                    UpdateNotice::show_during_shutdown(session);
                }
                Shutdown::request(error);
            }
        }
    }

    fn start(session: &mut Session) -> Result<(), StartupError> {
        let folder = Self::open_log(session);
        let engine = unsafe { Live::find_in_client()? };
        Self::start_parts(engine, &folder, session)?;
        Ok(())
    }

    fn open_log(session: &mut Session) -> PathBuf {
        let local = env::var_os("LOCALAPPDATA").map_or_else(env::temp_dir, PathBuf::from);
        let folder = local.join(PRODUCT);
        let (version, commit) = (env!("CARGO_PKG_VERSION"), env!("P101_COMMIT"));
        let repository = env!("CARGO_PKG_REPOSITORY");
        let platform = if LoadedModule::is_wine() {
            ", under Wine"
        } else {
            ""
        };
        session.open_log(
            &folder,
            format_args!("start {commit}, {repository}{platform}"),
        );
        let base = LoadedModule::own().base();
        tracing::info!("start: {PRODUCT} {version}, commit {commit}{platform}, at {base}");
        folder
    }

    /// The wait for the end of the draw loop must be registered last: a shutdown runs it first, before the mirror ends.
    pub fn start_parts(
        engine: Live<Engine>,
        folder: &Path,
        session: &mut Session,
    ) -> Result<(), HookError> {
        Game::set_engine(engine);
        SettingsFile::init(folder);
        RefreshRateLimit::init();
        let mut hooks = HookSet::default();
        FrameHooks::add_hooks(engine, &mut hooks)?;
        SplitHooks::add_hooks(engine, &mut hooks)?;
        hooks.install()?;
        Cuts::start(engine, session);
        if Shutdown::is_requested() {
            return Ok(());
        }
        Self::log_failed_start("mouse look", MouseLook::start(engine));
        Self::log_failed_start("preview speed", PreviewSpeed::start(engine));
        Self::log_failed_start("smooth camera", SmoothCamera::start(engine));
        Self::log_failed_start("text speed", TextSpeed::start(engine));
        let shaders = CompiledShaderCache::start(folder.join("shaders"), session);
        Self::log_failed_start("shader cache", shaders);
        Self::log_failed_start("overlay", Overlay::start(session));
        Self::log_failed_start("mirror", Self::start_mirror(engine, session));
        session.on_shutdown(DrawThread::wait_for_loop_end);
        if !Shutdown::is_requested() {
            tracing::info!("start: ready");
        }
        Ok(())
    }

    fn start_mirror(engine: Live<Engine>, session: &mut Session) -> Result<(), StartupError> {
        let (stream, receiver) = StreamSender::channel();
        let (mirror_thread, plans) = LiveMirror::start(receiver, session)?;
        DrawThread::set_plan_source(plans);
        SceneExtraction::start(engine, stream, mirror_thread)?;
        Cuts::start_unused_skeletons(engine);
        Ok(())
    }

    fn log_failed_start(part: &str, started: Result<(), impl Display>) {
        if let Err(error) = started {
            tracing::warn!("{part} not started: {error}");
        }
    }
}
