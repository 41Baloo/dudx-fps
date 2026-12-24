//! Opens the log, finds the engine and starts all parts.

use crate::{frame_hooks::FrameHooks, overlay::Overlay, split_hooks::SplitHooks};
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
    /// Starts everything, or requests a shutdown if that fails. After `ShuttingDown` one is requested already.
    pub fn run(session: &mut Session) {
        match Self::start(session) {
            Ok(()) | Err(StartupError::Hook(HookError::ShuttingDown)) => {}
            Err(error) => Shutdown::request(error),
        }
    }

    /// Opens the log, finds the engine and starts all parts.
    fn start(session: &mut Session) -> Result<(), StartupError> {
        let folder = Self::open_log(session);
        let engine = unsafe { Live::find_in_client()? };
        Self::start_parts(engine, &folder, session)?;
        Ok(())
    }

    /// Opens the log and returns its folder, in which everything else is saved too.
    fn open_log(session: &mut Session) -> PathBuf {
        let local = env::var_os("LOCALAPPDATA").map_or_else(env::temp_dir, PathBuf::from);
        let folder = local.join(PRODUCT);
        let (version, commit) = (env!("CARGO_PKG_VERSION"), env!("P101_COMMIT"));
        session.open_log(&folder, commit);
        let base = LoadedModule::own().base();
        tracing::info!("start: {PRODUCT} {version}, commit {commit}, at {base}");
        folder
    }

    /// Starts all parts, or returns an error if the hooks of the frame and of the split cannot be installed. Any
    /// other part that fails is logged and left out, and requests a shutdown if some of its hooks are in place
    /// already. If a shutdown is requested before the overlay starts, the overlay and the mirror stay off.
    ///
    /// The wait for the end of the draw loop is registered last, so that a shutdown runs it first: the draw thread
    /// needs the mirror's plans until then.
    pub fn start_parts(
        engine: Live<Engine>,
        folder: &Path,
        session: &mut Session,
    ) -> Result<(), HookError> {
        Game::set_engine(engine);
        let mut hooks = HookSet::default();
        FrameHooks::add_hooks(engine, &mut hooks)?;
        SplitHooks::add_hooks(engine, &mut hooks)?;
        hooks.install()?;
        Cuts::start(engine, session);
        if Shutdown::is_requested() {
            return Ok(());
        }
        let shaders = CompiledShaderCache::start(folder.join("shaders"), session);
        Self::log_failed_start("shader cache", shaders);
        Self::log_failed_start("overlay", Overlay::start(folder.into(), session));
        Self::log_failed_start("mirror", Self::start_mirror(engine, session));
        session.on_shutdown(DrawThread::wait_for_loop_end);
        if !Shutdown::is_requested() {
            tracing::info!("start: ready");
        }
        Ok(())
    }

    /// Starts the mirror and the extraction, which feeds it, then the cut that needs the hooks of the
    /// extraction.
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
