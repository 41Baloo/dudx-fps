use super::*;

#[test]
fn stops_when_lock_keeps_contents() {
    let game = TestGame::running();
    game.write_strip(0, 0., D3DLOCK_DISCARD);
    game.write_strip(1, 0., D3DLOCK_NOOVERWRITE);
    assert!(DrawLoop::is_running());
    game.write_strip(1, 0., D3DLOCK_NOOVERWRITE);
    assert!(!DrawLoop::is_running());
}

#[test]
fn second_thread_waits_for_unlock() {
    let game = TestGame::running();
    let device = &game.device.device;
    let write = game.lock_strip(0, D3DLOCK_DISCARD);
    thread::scope(|threads| {
        let second_caller = threads.spawn(|| {
            unsafe { device.SetRenderState(D3DRS_ZENABLE, 0) }.unwrap();
            Instant::now()
        });
        thread::sleep(SHORT_DELAY);
        let unlocked_at = Instant::now();
        write(0.);
        assert!(second_caller.join().unwrap() > unlocked_at);
    });
}

/// A second thread does not wait forever for the unlock.
#[test]
fn next_loop_draws_after_abandoned_lock() {
    let game = TestGame::running();
    let device = &game.device.device;
    let write = game.lock_strip(0, D3DLOCK_DISCARD);
    let set_state = || unsafe { device.SetRenderState(D3DRS_ZENABLE, 0) }.unwrap();
    thread::scope(|threads| threads.spawn(set_state).join().unwrap());
    assert!(!DrawLoop::is_running());
    game.start_loop().unwrap();
    write(0.);
    game.write_strip(0, 40., D3DLOCK_DISCARD);
    assert!(DrawLoop::is_running());
    game.check_strips(&[40]);
}

#[test]
fn shutdown_keeps_nested_writes() {
    TestProcess::run(|| {
        let game = TestGame::running();
        let end_frame = || on_game_thread(DrawThread::on_frame_end_after_shutdown);
        let write = game.lock_strip(0, D3DLOCK_DISCARD);
        Shutdown::request("the test");
        game.write_strip(1, 40., D3DLOCK_NOOVERWRITE);
        end_frame();
        assert!(DrawLoop::is_running());
        write(20.);
        end_frame();
        assert!(!DrawLoop::is_running());
        game.check_strips(&[20, 40]);
    });
}
