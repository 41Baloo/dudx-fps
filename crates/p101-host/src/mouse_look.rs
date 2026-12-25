use p101_engine::{
    Engine,
    abi::{Cursor, MouseMessage, WindowManager},
};
use p101_hooks::{Decision, Feature, Game, HookError, HookSet, Live, MemoryError, hook_site};
use std::array;
use windows::Win32::UI::WindowsAndMessaging::WM_MOUSEMOVE;

static FEATURE: Feature = Feature::new("mouse look");

hook_site!(
    HandleMouse(manager: *mut WindowManager, message: *mut MouseMessage),
    game before MouseLook::shift_rounded, after MouseLook::restore_rounded,
);

type Rounded = [[i32; 2]; 2];
type Change = (*mut Cursor, Rounded, Rounded);

pub struct MouseLook;

impl MouseLook {
    pub fn start(engine: Live<Engine>) -> Result<(), HookError> {
        let mut hooks = HookSet::default();
        let mut feature = hooks.for_feature(engine, &FEATURE);
        feature.add(|e| &e.mouse.handle, HandleMouse::site())?;
        hooks.install()
    }

    /// The game ignores a movement of a locked cursor that leaves its rounded position the same.
    fn shift_rounded(
        game: Game<'_>,
        _: *mut WindowManager,
        message: *mut MouseMessage,
    ) -> Decision<Option<Change>, ()> {
        let fields = &game.engine().get().mouse;
        let change = game.batch::<_, MemoryError>(|game| {
            if game.read(message.cast::<u32>())? != WM_MOUSEMOVE {
                return Ok(None);
            }
            let cursor = game.read_global(&fields.cursor)?;
            if game.read_field(&fields.locked, cursor)? == 0 {
                return Ok(None);
            }
            let position = game.read_field(&fields.position, message)?;
            let pixels = game.read_field(&fields.pixels, cursor)?;
            if pixels.contains(&position) {
                return Ok(None);
            }
            let rounded = game.read_field(&fields.rounded, cursor)?;
            let shifted = array::from_fn(|i| {
                array::from_fn(|axis| {
                    rounded[i][axis] + pixels[i][axis].cmp(&position[axis]) as i32
                })
            });
            unsafe { game.write_field(&fields.rounded, cursor, shifted)? };
            Ok(Some((cursor, rounded, shifted)))
        });
        Decision::Forward(change.ok().flatten())
    }

    fn restore_rounded(game: Game<'_>, change: Option<Change>, (): ()) {
        let fields = &game.engine().get().mouse;
        if let Some((cursor, rounded, shifted)) = change
            && game.read_global(&fields.cursor) == Ok(cursor)
            && game.read_field(&fields.rounded, cursor) == Ok(shifted)
        {
            _ = unsafe { game.write_field(&fields.rounded, cursor, rounded) };
        }
    }
}
