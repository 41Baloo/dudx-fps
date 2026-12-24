use super::*;
use crate::{tests::*, walk::frame_figures::tests::end_frame};
use p101_engine::{Engine, FieldOffset};
use std::{
    cell::Cell,
    ptr::{dangling_mut, null_mut},
};

/// The function of the game that ran, with the `forced` that it got.
#[derive(Clone, Copy, Debug, PartialEq)]
enum UpdateKind {
    Full(u8),
    WithoutWalk(u8),
    TimersOnly,
}

thread_local! {
    static LAST_UPDATE: Cell<Option<UpdateKind>> = const { Cell::new(None) };
}

extern "system-unwind" fn full_update(body: *mut Body, _: f64, forced: u8) {
    let engine = engine();
    let figure = engine.body.model.get(body);
    let has_own_vtable = || game_memory().read_vtable(figure) == Ok(engine.node.vtable.address());
    let is_walked = figure.is_null() || has_own_vtable();
    LAST_UPDATE.set(Some(match is_walked {
        true => UpdateKind::Full(forced),
        false => UpdateKind::WithoutWalk(forced),
    }));
}

extern "system-unwind" fn timers_only_update(body: *mut Body, _: f64, forced: u8) {
    assert_eq!((forced, engine().body.is_dirty.get(body)), (0, 0));
    LAST_UPDATE.set(Some(UpdateKind::TimersOnly));
}

struct TestFigure {
    engine: &'static Engine,
    update: BodyUpdate,
    body: *mut Body,
    node: *mut Node,
}

impl TestFigure {
    fn one_of_each_class(engine: &'static mut Engine) -> [Self; 3] {
        engine.body.update.target = fake_function(timers_only_update);
        let engine = start(engine);
        SkipGuard::create_vtable(engine).unwrap();
        let layout = &engine.body;
        let classes = [
            (&layout.update_character, UpdateCharacter::site()),
            (&layout.update_actor, UpdateActor::site()),
            (&layout.update, UpdateBody::site()),
        ];
        classes.map(|(method, site)| {
            install_fake(site, full_update, &CUT);
            let body = fake_object(method.vtable().addr());
            let node = fake_node(null_mut());
            layout.model.set(body, node);
            Self {
                engine: engine.get(),
                update: site.replacement,
                body,
                node,
            }
        })
    }

    fn update(&self, forced: u8) -> UpdateKind {
        unsafe { (self.update)(self.body, 0.007, forced) };
        LAST_UPDATE.take().unwrap()
    }

    fn assert_one_full_update_after<T, V>(&self, field: &FieldOffset<T, V>, owner: *mut T) {
        flip(field, owner, 0);
        assert_eq!(self.update(0), UpdateKind::Full(0), "{field:?}");
        assert_eq!(self.update(0), UpdateKind::TimersOnly);
    }

    fn assert_full_updates_while<V>(&self, field: &FieldOffset<Body, V>, busy: V, idle: V) {
        field.set(self.body, busy);
        assert!((0..3).all(|_| matches!(self.update(0), UpdateKind::Full(_))));
        field.set(self.body, idle);
        self.update(0);
        assert_eq!(self.update(0), UpdateKind::TimersOnly);
    }

    fn run_until_full_update(&self) -> UpdateKind {
        for _ in 0..TrackedBody::MAX_TIMER_UPDATES {
            assert_eq!(self.update(0), UpdateKind::TimersOnly);
        }
        self.update(0)
    }
}

#[test]
#[ignore = "needs WIZ_DUMP_IMAGES"]
fn standing_figure_updates_only_its_timers() {
    in_own_process(|engine| {
        let figures = TestFigure::one_of_each_class(engine);
        for figure in &figures {
            assert_eq!(figure.update(0), UpdateKind::Full(1), "new");
            assert_eq!(figure.update(0), UpdateKind::TimersOnly);
            assert_eq!(figure.update(1), UpdateKind::Full(1));
        }
        let [character, actor, _] = &figures;
        let (layout, body) = (&character.engine.body, character.body);
        character.assert_one_full_update_after(&character.engine.node.local, character.node);
        character.assert_one_full_update_after(&layout.placement, body);
        character.assert_one_full_update_after(&layout.preserves_rotation, body);
        character.assert_one_full_update_after(&layout.parent_node, body);
        for figure in [character, actor] {
            figure.assert_one_full_update_after(&layout.shadow_kind, figure.body);
            figure.assert_one_full_update_after(&layout.shadow, figure.body);
        }
        character.assert_full_updates_while(&layout.scale_timer, dangling_mut(), null_mut());
        character.assert_full_updates_while(&layout.liquids, [0, 0, 1, 0], [0; 4]);

        layout.model.set(body, null_mut());
        assert_eq!(character.update(2), UpdateKind::Full(2), "no figure");
        layout.model.set(body, character.node);
        assert_eq!(character.update(0), UpdateKind::Full(1), "new again");
        assert_eq!(character.update(2), UpdateKind::Full(2));
    });
}

#[test]
#[ignore = "needs WIZ_DUMP_IMAGES"]
fn dirty_figure_gets_a_forced_update_later() {
    in_own_process(|engine| {
        let figures = TestFigure::one_of_each_class(engine);
        for figure in &figures {
            figure.update(0);
            let timer_updates = (0..).take_while(|_| figure.update(0) == UpdateKind::TimersOnly);
            let phase = FrameCounter::phase(figure.body, 31);
            assert_eq!(timer_updates.count(), usize::from(31 - phase));
        }
        let [figure, ..] = &figures;
        assert_eq!(figure.run_until_full_update(), UpdateKind::Full(0));
        figure.engine.body.is_dirty.set(figure.body, 1);
        assert_eq!(figure.run_until_full_update(), UpdateKind::Full(1));

        TestGame::write_global(&figure.engine.client.instance, null_mut());
        set_owner(figure.body, 0);
        figure.engine.body.is_dirty.set(figure.body, 1);
        let update = figure.run_until_full_update();
        assert_eq!(update, UpdateKind::Full(1), "with an unreadable player");
    });
}

#[test]
#[ignore = "needs WIZ_DUMP_IMAGES"]
fn forces_update_if_figure_was_not_queued() {
    in_own_process(|engine| {
        let [player, figure, _] = TestFigure::one_of_each_class(engine);
        fake_client(PLAYER);
        set_owner(player.body, PLAYER);
        let (body, parent) = (&figure.engine.body, &figure.engine.node.parent);
        let (root, figures) = (fake_node(null_mut()), [player.node, figure.node]);
        set_children(root, &figures);
        player.update(1);
        end_frame(&figures);
        let status = || FrameFigures::with(|frame| frame.get(figure.node));
        assert_eq!(figure.update(1), UpdateKind::WithoutWalk(1));
        assert!(status().is_forced);
        FrameFigures::with(FrameFigures::require_own_walks);
        assert_eq!(figure.update(1), UpdateKind::Full(1), "too late to skip");
        end_frame(&figures);
        assert_eq!(figure.update(0), UpdateKind::TimersOnly);
        assert!(status().is_updated && !status().is_forced);

        flip(&body.placement, figure.body, 0);
        assert_eq!(figure.update(0), UpdateKind::Full(0), "no walk to skip");
        flip(&body.placement, figure.body, 0);
        body.is_dirty.set(figure.body, 1);
        assert_eq!(figure.update(0), UpdateKind::WithoutWalk(0), "dirty");
        body.is_dirty.set(figure.body, 0);
        assert_eq!(figure.update(0), UpdateKind::TimersOnly);
        end_frame(&[]);
        assert_eq!(figure.update(0), UpdateKind::Full(1), "not queued");
        end_frame(&[]);
        assert_eq!(figure.run_until_full_update(), UpdateKind::Full(0));

        end_frame(&figures);
        assert_eq!(figure.update(1), UpdateKind::WithoutWalk(1));
        parent.set(figure.node, player.node);
        end_frame(&[]);
        assert_eq!(figure.update(0), UpdateKind::Full(0), "in its seat");
        assert_eq!(figure.run_until_full_update(), UpdateKind::Full(0));
        parent.set(figure.node, root);
        let update = figure.run_until_full_update();
        assert_eq!(update, UpdateKind::Full(1), "after it has left its seat");
    });
}
