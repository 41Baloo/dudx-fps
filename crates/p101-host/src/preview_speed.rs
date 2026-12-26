use p101_engine::{
    Engine, FieldOffset,
    abi::{Body, Preview, SharedPtr, Timer},
};
use p101_hooks::{Decision, Feature, Game, HookError, HookSet, Live, hook_site};

static FEATURE: Feature = Feature::new("preview speed");

hook_site!(
    MovePreviewBody(preview: *mut Preview, timer: *mut Timer, body: *mut SharedPtr<Body>) -> u8,
    game before PreviewSpeed::scale_steps, after PreviewSpeed::restore_unchanged,
);

type Change = (&'static FieldOffset<Preview, f32>, f32, f32);

pub struct PreviewSpeed;

impl PreviewSpeed {
    const STEPS_PER_SECOND: f32 = 60.0;

    pub fn start(engine: Live<Engine>) -> Result<(), HookError> {
        let mut hooks = HookSet::default();
        let mut feature = hooks.for_feature(engine, &FEATURE);
        feature.add(|e| &e.preview.move_body, MovePreviewBody::site())?;
        hooks.install()
    }

    fn scale_steps(
        game: Game<'_>,
        preview: *mut Preview,
        _: *mut Timer,
        _: *mut SharedPtr<Body>,
    ) -> Decision<Option<(*mut Preview, [Change; 2])>, u8> {
        let engine = game.engine().get();
        let fields = &engine.preview;
        let changed = game.client().and_then(|client| {
            let steps =
                game.read_field(&engine.client.frame_seconds, client)? * Self::STEPS_PER_SECOND;
            let yaw_step = game.read_field(&fields.yaw_step, preview)?;
            let bob_step = game.read_global(&fields.bob_step)?;
            let phase = game.read_field(&fields.bob_phase, preview)?;
            let changes = [
                (&fields.yaw_step, yaw_step, yaw_step * steps),
                (&fields.bob_phase, phase, phase + bob_step * (steps - 1.0)),
            ];
            for (field, _, scaled) in changes {
                unsafe { game.write_field(field, preview, scaled)? };
            }
            Ok((preview, changes))
        });
        Decision::Forward(changed.ok())
    }

    fn restore_unchanged(game: Game<'_>, changed: Option<(*mut Preview, [Change; 2])>, _: u8) {
        let Some((preview, changes)) = changed else {
            return;
        };
        for (field, old, scaled) in changes {
            if game.read_field(field, preview) == Ok(scaled) {
                _ = unsafe { game.write_field(field, preview, old) };
            }
        }
    }
}
