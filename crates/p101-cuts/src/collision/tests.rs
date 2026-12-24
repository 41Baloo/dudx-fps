use super::*;
use crate::tests::*;
use p101_engine::abi::SimpleMethod;
use std::{cell::RefCell, ptr};

type EditSpace = unsafe extern "system-unwind" fn(*mut Space, *mut Geom);

const STALE_BOUNDS: u32 = 1 << 2;

thread_local! {
    static CALLED: RefCell<Vec<*mut Geom>> = const { RefCell::new(Vec::new()) };
}

/// Returns where the test keeps the bounds that a shape gets at its next update: right behind the
/// shape.
fn next_bounds(geom: *mut Geom) -> *mut [f32; 6] {
    geom.wrapping_add(1).cast()
}

extern "system-unwind" fn update_bounds(geom: *mut Geom) {
    unsafe { (*geom).bounds = next_bounds(geom).read() };
}

extern "system-unwind" fn accept(_: *mut Geom, _: *mut Geom, _: *mut [f32; 6]) -> i32 {
    1
}

extern "system-unwind" fn callback(_: *mut c_void, geom: *mut Geom, _: *mut Geom) {
    CALLED.with_borrow_mut(|called| called.push(geom));
}

fn make_shape() -> *mut Geom {
    let vtable = [ptr::null(), update_bounds as *const (), accept as *const ()];
    let geom = fake_object::<Geom>(Box::leak(Box::new(vtable)).as_ptr().addr());
    unsafe { (&raw mut (*geom).categories).write([1; 2]) };
    geom
}

/// The game's functions for a space.
#[repr(C)]
struct SpaceVtable {
    _geom: [usize; 4],
    add: EditSpace,
    remove: EditSpace,
    move_to_front: EditSpace,
    clean: SimpleMethod<Space>,
    _collide_all: usize,
    collide: CollideSpace,
}

struct World {
    space: *mut Space,
    game: SpaceVtable,
    shapes: Vec<*mut Geom>,
    query: *mut Geom,
    random: fastrand::Rng,
}

impl World {
    fn new(seed: u64) -> Self {
        let vtable = engine().collision.collide.vtable();
        Self {
            space: fake_object(vtable.addr()),
            game: unsafe { vtable.cast::<SpaceVtable>().read() },
            shapes: Vec::new(),
            query: make_shape(),
            random: fastrand::Rng::with_seed(seed),
        }
    }

    fn change_bounds(&mut self, geom: *mut Geom) {
        let mut side = || {
            if self.random.u32(..50) == 0 {
                return [f32::NAN; 2];
            }
            let mut length = |max: f32| (self.random.f32() * max).round();
            let (at, size) = (length(100.0), length(20.0));
            [at - size, at + size]
        };
        let [x, y, z] = [side(), side(), side()];
        unsafe {
            next_bounds(geom).write([x[0], x[1], y[0], y[1], z[0], z[1]]);
            (*geom).flags |= STALE_BOUNDS;
        }
    }

    fn add(&mut self, geom: *mut Geom) {
        self.shapes.push(geom);
        self.change_bounds(geom);
        unsafe { (self.game.add)(self.space, geom) };
    }

    fn change(&mut self) {
        let geom = self.shapes[self.random.usize(..self.shapes.len())];
        self.change_bounds(geom);
        let flags = unsafe { &mut (*geom).flags };
        if *flags & Geom::CHANGED == 0 {
            *flags |= Geom::CHANGED;
            unsafe { (self.game.move_to_front)(self.space, geom) };
        }
    }

    fn remove(&mut self) {
        let index = self.random.usize(..self.shapes.len());
        let geom = self.shapes.swap_remove(index);
        unsafe { (self.game.remove)(self.space, geom) };
    }

    fn edit(&mut self) {
        match self.random.u32(..100) {
            0..80 => self.change(),
            80..92 => self.add(make_shape()),
            _ => self.remove(),
        }
    }

    fn find(&mut self, collide: CollideSpace) -> Vec<*mut Geom> {
        unsafe {
            let callback = callback as *const c_void;
            collide(self.space, ptr::null_mut(), self.query, callback);
        }
        CALLED.take()
    }

    fn compare(&mut self) -> usize {
        self.change_bounds(self.query);
        let found = self.find(Collide::site().replacement);
        assert_eq!(found, self.find(self.game.collide));
        found.len()
    }
}

#[test]
#[ignore = "needs WIZ_DUMP_IMAGES"]
fn queries_find_same_shapes_in_order() {
    in_own_process(|engine| {
        start(engine);
        install_fake(Collide::site(), World::new(0).game.collide, &CUT);
        let mut worlds = [World::new(1), World::new(2)];
        for world in &mut worlds {
            (0..300).for_each(|_| world.add(make_shape()));
        }
        let mut hits = 0;
        for round in 0..20_000 {
            let world = &mut worlds[usize::from(round % 50 == 0)];
            (0..round % 4).for_each(|_| world.edit());
            hits += world.compare();
        }
        assert!(hits > 20_000);

        let world = &mut worlds[0];
        for _ in 0..100 {
            world.change();
            unsafe { (world.game.clean)(world.space) };
            world.compare();
        }
    });
}
