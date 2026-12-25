use p101_engine::Engine;
use p101_hooks::{
    Live,
    testing::{TestProcess, load_client, on_game_thread},
};

pub(crate) fn with_saved_client(replace: fn(&mut Engine), test: fn(Live<Engine>)) {
    TestProcess::run(|| {
        let (_, engine) = load_client(replace);
        on_game_thread(|_| test(engine));
    });
}
