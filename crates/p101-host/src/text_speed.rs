use p101_engine::{Engine, abi::OverheadText};
use p101_hooks::{Decision, Feature, Game, HookError, HookSet, Live, MemoryError, hook_site};

static FEATURE: Feature = Feature::new("text speed");

hook_site!(
    UpdateText(text: *mut OverheadText, now: f32) -> u32,
    game before TextSpeed::read_height, after TextSpeed::scale_step,
);

pub struct TextSpeed;

impl TextSpeed {
    const STEPS_PER_SECOND: f32 = 60.0;

    pub fn start(engine: Live<Engine>) -> Result<(), HookError> {
        let mut hooks = HookSet::default();
        let mut feature = hooks.for_feature(engine, &FEATURE);
        feature.add(|e| &e.overhead_text.update, UpdateText::site())?;
        hooks.install()
    }

    fn read_height(
        game: Game<'_>,
        text: *mut OverheadText,
        _: f32,
    ) -> Decision<Option<(*mut OverheadText, f32)>, u32> {
        let height = game.read_field(&game.engine().get().overhead_text.height, text);
        Decision::Forward(height.ok().map(|height| (text, height)))
    }

    fn scale_step(game: Game<'_>, before: Option<(*mut OverheadText, f32)>, _: u32) {
        let Some((text, height)) = before else {
            return;
        };
        let engine = game.engine().get();
        let field = &engine.overhead_text.height;
        _ = game.batch::<_, MemoryError>(|game| {
            let frame_seconds = game.read_field(&engine.client.frame_seconds, game.client()?)?;
            let step = game.read_field(field, text)? - height;
            let scaled = step * frame_seconds * Self::STEPS_PER_SECOND;
            unsafe { game.write_field(field, text, height + scaled) }
        });
    }
}
