//! The game around the test engine: starts our parts, draws frames and compares each that is presented with
//! the one of the engine alone.

use super::{
    engine::TestEngine,
    world::{Action, World},
};
use crate::{exports::performance_101_changes, startup::Startup};
use p101_draw::testing::{Screenshot, before_present};
use p101_engine::{Engine, Image};
use p101_hooks::{ClientChanges, Live, Log, Session, Shutdown, testing::TestProcess};
use p101_scene::extract::test_engine::TestGame;
use std::{
    env, fs,
    mem::take,
    sync::Mutex,
    thread,
    time::{Duration, Instant},
};

/// The presented frames that nobody has looked at yet, whoever drew them.
static SCREENSHOTS: Mutex<Vec<Screenshot>> = Mutex::new(Vec::new());

pub struct GameHarness {
    pub engine: &'static TestEngine,
    pub world: World,
    action: Action,
    engine_screenshots: [Screenshot; Action::ALL.len()],
    last_shown: Action,
    /// How many frames since the current action still showed the one before it.
    pub late_frames: usize,
    /// Frames in a row that have shown the current action while the engine drew only its own meshes.
    pub split_frames: usize,
}

impl Drop for GameHarness {
    fn drop(&mut self) {
        if thread::panicking() {
            eprintln!("{}", Self::log());
        }
    }
}

impl GameHarness {
    const PIXEL_TOLERANCE: usize = 8;
    pub const TIMEOUT: Duration = Duration::from_secs(20);

    /// Runs the test in a process of its own, because the start changes the whole process.
    pub fn run(test: impl FnOnce(Self)) {
        TestProcess::run(|| test(Self::start()));
    }

    fn start() -> Self {
        let image = Image::supported().rebase_and_leak();
        let mut engine = Engine::resolve(image).unwrap();
        TestEngine::replace_methods(&mut engine);
        let live_engine = unsafe { Live::assume(Box::leak(Box::new(engine))) };
        let test_engine = TestEngine::create(TestGame::new(image, live_engine));
        Self::hook_present();
        let engine_screenshots = Self::draw_reference_frames(test_engine);
        Self::start_parts(live_engine);
        Self {
            engine: test_engine,
            world: World::new(test_engine),
            action: Action::Start,
            engine_screenshots,
            last_shown: Action::Start,
            late_frames: 0,
            split_frames: 0,
        }
    }

    /// Draws the world after each action by the engine alone. Only before our parts start.
    fn draw_reference_frames(engine: &'static TestEngine) -> [Screenshot; Action::ALL.len()] {
        let world = World::new(engine);
        Action::ALL.map(|action| {
            world.apply(action);
            engine.draw_frame(action);
            SCREENSHOTS.lock().unwrap().pop().unwrap()
        })
    }

    /// Starts all parts with this engine and returns what they have changed in the client.
    pub fn start_parts(engine: Live<Engine>) -> &'static ClientChanges {
        Session::start(move |session| {
            let folder = env::temp_dir();
            session.open_log(&folder, "test");
            Startup::start_parts(engine, &folder, session).unwrap();
        })
        .unwrap();
        let changes = performance_101_changes();
        assert!(!Shutdown::is_requested(), "{}", Self::log());
        changes
    }

    fn hook_present() {
        before_present(|device| {
            let screenshot = Screenshot::read(device);
            SCREENSHOTS.lock().unwrap().push(screenshot);
            None
        });
    }

    pub fn log() -> String {
        fs::read_to_string(env::temp_dir().join(Log::FILE_NAME)).unwrap_or_default()
    }

    pub fn request_shutdown() {
        Shutdown::request("the test ends");
    }

    pub fn has_shut_down() -> bool {
        Self::log().ends_with("plays on: the test ends\n")
    }

    /// Draws a frame and checks all that were presented since the last one. Returns how many those were.
    #[track_caller]
    pub fn draw_frame(&mut self) -> usize {
        self.engine.draw_frame(self.action);
        let screenshots = take(&mut *SCREENSHOTS.lock().unwrap());
        for screenshot in &screenshots {
            self.check(screenshot);
            if self.last_shown == self.action {
                self.split_frames += 1;
            } else {
                self.late_frames += 1;
            }
        }
        if self.engine.drawn_mesh_count.get() != self.action.engine_mesh_count() {
            self.split_frames = 0;
        }
        screenshots.len()
    }

    /// Compares a frame with the one of the engine alone.
    #[track_caller]
    fn check(&mut self, screenshot: &Screenshot) {
        let shown = Action::shown_in(screenshot);
        assert!(
            [self.last_shown, self.action].contains(&shown),
            "{shown:?} shown again"
        );
        self.last_shown = shown;
        let expected = &self.engine_screenshots[shown as usize];
        let wrong_pixels = screenshot.count_different_pixels(expected);
        assert!(
            wrong_pixels < Self::PIXEL_TOLERANCE,
            "{wrong_pixels} wrong pixels in {shown:?}"
        );
    }

    /// Draws and checks frames until the condition is met.
    #[track_caller]
    pub fn draw_until(&mut self, mut is_done: impl FnMut(&Self) -> bool) {
        let start = Instant::now();
        while !is_done(self) {
            assert!(
                start.elapsed() < Self::TIMEOUT,
                "the condition was never met"
            );
            self.draw_frame();
        }
    }

    /// Draws until ten split frames in a row show the current action.
    #[track_caller]
    pub fn draw_split_frames(&mut self) {
        self.draw_until(|harness| harness.split_frames >= 10);
    }

    /// Runs the interruption between two split frames, and draws until the engine has drawn a whole frame.
    #[track_caller]
    pub fn interrupt_split(&mut self, interruption: impl FnOnce(&mut Self)) {
        self.draw_split_frames();
        interruption(self);
        self.draw_until(|harness| harness.split_frames == 0);
    }

    /// Changes the world, and draws until our split frames show it.
    #[track_caller]
    pub fn apply(&mut self, action: Action) {
        self.action = action;
        (self.late_frames, self.split_frames) = (0, 0);
        self.world.apply(action);
        self.draw_split_frames();
    }
}
