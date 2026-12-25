use super::*;
use crate::tests::with_saved_client;
use p101_hooks::testing::new_object;
use std::{cell::RefCell, ptr};

type EditSpace = unsafe extern "system-unwind" fn(*mut Space, *mut Geom);

thread_local! {
    static FOUND: RefCell<Vec<*mut Geom>> = const { RefCell::new(Vec::new()) };
}

/// Returns where the test keeps the bounds that a shape gets at its next update: right behind the shape.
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
    FOUND.with_borrow_mut(|found| found.push(geom));
}

fn new_shape() -> *mut Geom {
    let vtable = [ptr::null(), update_bounds as *const (), accept as *const ()];
    let vtable = Box::leak(Box::new(vtable)).as_ptr().addr();
    let geom: *mut Geom = new_object(vtable, size_of::<(Geom, [f32; 6])>());
    unsafe { (&raw mut (*geom).categories).write([1; 2]) };
    geom
}

/// The game's functions for a space, but for our hook at the end.
#[repr(C)]
struct SpaceVtable {
    _geom: [usize; 4],
    add: EditSpace,
    remove: EditSpace,
    move_to_front: EditSpace,
    _clean_and_collide_all: [usize; 2],
    collide: CollideSpace,
}

struct World {
    space: *mut Space,
    methods: SpaceVtable,
    shapes: Vec<*mut Geom>,
    query: *mut Geom,
    random: fastrand::Rng,
}

impl World {
    fn new(engine: Live<Engine>, seed: u64) -> Self {
        let vtable = engine.collision.collide.vtable();
        let mut world = Self {
            space: new_object(vtable.addr(), 0x1000),
            methods: unsafe { vtable.cast::<SpaceVtable>().read() },
            shapes: Vec::new(),
            query: new_shape(),
            random: fastrand::Rng::with_seed(seed),
        };
        (0..300).for_each(|_| world.add());
        world
    }

    fn change_bounds(&mut self, geom: *mut Geom) {
        const STALE_BOUNDS: u32 = 1 << 2;
        let mut side = || {
            if self.random.u32(..50) == 0 {
                return [f32::NAN; 2];
            }
            let mut length = |max: f32| (self.random.f32() * max).round();
            let (at, size) = (length(100.0), length(20.0));
            [at - size, at + size]
        };
        let sides = [side(), side(), side()];
        unsafe {
            next_bounds(geom).cast::<[[f32; 2]; 3]>().write(sides);
            (*geom).flags |= STALE_BOUNDS;
        }
    }

    fn add(&mut self) {
        let geom = new_shape();
        self.shapes.push(geom);
        self.change_bounds(geom);
        unsafe { (self.methods.add)(self.space, geom) };
    }

    fn edit(&mut self) {
        let index = self.random.usize(..self.shapes.len());
        let geom = self.shapes[index];
        match self.random.u32(..100) {
            0..12 => self.add(),
            12..20 => {
                self.shapes.swap_remove(index);
                unsafe { (self.methods.remove)(self.space, geom) };
            }
            _ => {
                self.change_bounds(geom);
                let flags = unsafe { &mut (*geom).flags };
                if *flags & Geom::CHANGED == 0 {
                    *flags |= Geom::CHANGED;
                    unsafe { (self.methods.move_to_front)(self.space, geom) };
                }
            }
        }
    }

    fn find(&self, collide: CollideSpace) -> Vec<*mut Geom> {
        unsafe {
            collide(
                self.space,
                ptr::null_mut(),
                self.query,
                callback as *const c_void,
            )
        };
        FOUND.take()
    }
}

#[test]
#[ignore = "run by `cargo xtask check-client FOLDER`"]
fn queries_find_the_same_shapes_as_the_game() {
    with_saved_client(
        |_| (),
        |engine| {
            Cut::install(engine, &[&CUT]).unwrap();
            let mut worlds = [1, 2].map(|seed| World::new(engine, seed));
            let mut hits = 0;
            for round in 0..20_000 {
                let world = &mut worlds[usize::from(round % 50 == 0)];
                (0..round % 4).for_each(|_| world.edit());
                world.change_bounds(world.query);
                let found = world.find(world.methods.collide);
                let game = engine.map(|e| &e.collision.collide.target).function();
                assert_eq!(found, world.find(game));
                hits += found.len();
            }
            assert!(hits > 20_000);
        },
    );
}
