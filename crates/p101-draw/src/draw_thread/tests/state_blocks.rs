use super::{other_devices::second_device, *};

#[test]
fn state_block_outlives_draw_loop() {
    let game = TestGame::new();
    game.bind_new_texture([1; 3]);
    game.start_loop().unwrap();
    game.set_render_state(D3DRS_TEXTUREFACTOR, 1);
    let block = unsafe { game.device.device.CreateStateBlock(D3DSBT_ALL) }.unwrap();
    let value_after_apply = |value_before| {
        let is_running = DrawLoop::is_running();
        game.set_render_state(D3DRS_TEXTUREFACTOR, value_before);
        unsafe { game.device.device.SetTexture(0, None) }.unwrap();
        unsafe { block.Apply() }.unwrap();
        assert_eq!(DrawLoop::is_running(), is_running);
        assert!(unsafe { game.device.device.GetTexture(0) }.is_ok());
        game.render_state(D3DRS_TEXTUREFACTOR)
    };
    assert_eq!(value_after_apply(2), 1);
    assert_eq!(value_after_apply(3), 1);
    game.start_loop().unwrap();
    assert_eq!(value_after_apply(4), 1);
    game.set_render_state(D3DRS_TEXTUREFACTOR, 5);
    unsafe { block.Capture() }.unwrap();
    assert_eq!(value_after_apply(6), 5);
    let second = second_device();
    for call in [IDirect3DStateBlock9::Capture, IDirect3DStateBlock9::Apply] {
        LoopControl::start_loop(&second.device).unwrap();
        unsafe { call(&block) }.unwrap();
        assert!(!DrawLoop::is_running());
    }
}

/// The loop looks for objects that nobody needs any more meanwhile, and the block alone needs the texture.
#[test]
fn state_block_keeps_its_texture() {
    const FRAMES_UNTIL_RELEASE: usize = 40;
    let game = TestGame::running();
    let device = &game.device.device;
    game.write_strip(0, 0., D3DLOCK_DISCARD);
    game.bind_new_texture([0x10, 0x20, 0x30]);
    let block = unsafe { device.CreateStateBlock(D3DSBT_ALL) }.unwrap();
    unsafe { device.SetTexture(0, None) }.unwrap();
    for _ in 0..FRAMES_UNTIL_RELEASE {
        game.present().unwrap();
    }
    unsafe { block.Apply() }.unwrap();
    assert!(DrawLoop::is_running());
    let screenshot = game.screenshot(|| game.draw_strip(0).unwrap());
    assert_eq!(screenshot.color(8, 0), [0x10, 0x20, 0x30]);
}

/// Direct3D makes a block itself without a loop, and when it records one.
#[test]
fn native_state_blocks_end_loop() {
    let game = TestGame::new();
    let device = &game.device.device;
    let set_color = |color| game.set_render_state(D3DRS_TEXTUREFACTOR, color);
    let record = || unsafe {
        device.BeginStateBlock()?;
        assert!(matches!(game.start_loop(), Err(StartError::StateBlock(_))));
        set_color(0);
        device.EndStateBlock()
    };
    let reference_count = game.reference_count();
    for block in [record(), unsafe { device.CreateStateBlock(D3DSBT_ALL) }] {
        let block = block.unwrap();
        let use_block = |call: unsafe fn(&_) -> windows::core::Result<()>, color| {
            game.start_loop().unwrap();
            set_color(color);
            unsafe { call(&block) }.unwrap();
            assert!(!DrawLoop::is_running());
        };
        use_block(IDirect3DStateBlock9::Capture, 1);
        use_block(IDirect3DStateBlock9::Apply, 2);
        assert_eq!(game.render_state(D3DRS_TEXTUREFACTOR), 1);
    }
    assert_eq!(game.reference_count(), reference_count);
}
