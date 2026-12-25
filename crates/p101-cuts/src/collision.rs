//! Collision queries test cached bounds before calling the game's pair test.

#[cfg(test)]
mod tests;

use crate::{cut::Cut, frame_counter::FrameCounter};
use glam::Vec4;
use p101_engine::{
    Engine,
    abi::{CollideSpace, Geom, Space},
};
use p101_hooks::{Decision, Game, Live, hook_site};
use std::{cell::Cell, collections::VecDeque, ffi::c_void, iter::successors, ptr::NonNull};

pub(crate) static CUT: Cut =
    Cut::new("collision").with_hooks(|hooks| hooks.add(|e| &e.collision.collide, Collide::site()));

thread_local! {
    static SHAPES: Cell<CollisionShapes> = Cell::default();
}

hook_site!(
    Collide(space: *mut Space, data: *mut c_void, query: *mut Geom, callback: *const c_void),
    game before CollisionShapes::before, through CollisionShapes::collide
);

#[derive(Default)]
pub(crate) struct CollisionShapes {
    space: *mut Space,
    shapes: VecDeque<Shape>,
}

impl CollisionShapes {
    pub fn on_frame_end() {
        const PERIOD: u64 = 1024;
        if FrameCounter::current().is_multiple_of(PERIOD) {
            SHAPES.take();
        }
    }

    fn before(
        game: Game<'_>,
        _: *mut Space,
        _: *mut c_void,
        _: *mut Geom,
        _: *const c_void,
    ) -> Decision<Live<Engine>, ()> {
        Decision::Forward(*game.engine())
    }

    unsafe fn collide(
        engine: Live<Engine>,
        _: CollideSpace,
        space: *mut Space,
        data: *mut c_void,
        query: *mut Geom,
        callback: *const c_void,
    ) {
        let layout = engine.map(|e| &e.collision);
        let mut copy = SHAPES.take();
        let mut bounds = [0.0; 6];
        unsafe {
            let is_changed = |geom: &*mut Geom| (**geom).flags & Geom::CHANGED != 0;
            let changed_count = Self::geoms(space).take_while(is_changed).count();
            layout.map(|c| &c.clean).function()(space);
            copy.update(space, changed_count);
            layout.map(|c| &c.get_bounds).function()(query, &mut bounds);
        }
        let query_shape = Shape::new(query, bounds);
        let test_pair = layout.map(|c| &c.test_pair).function();
        for shape in &copy.shapes {
            if shape.intersects(&query_shape) {
                unsafe { test_pair(shape.geom, query, data, callback) };
            }
        }
        SHAPES.set(copy);
    }

    /// The game puts each added or changed shape in front of its list: the first `changed_count`.
    /// The shapes' bounds must be up to date.
    unsafe fn update(&mut self, space: *mut Space, changed_count: usize) {
        let read = |geom: *mut Geom| Shape::new(geom, unsafe { (*geom).bounds });
        let read_shapes = || unsafe { Self::geoms(space) }.map(read);
        if self.space == space {
            for (index, shape) in read_shapes().take(changed_count).enumerate() {
                if let Some(old_index) = self.shapes.iter().position(|old| old.geom == shape.geom) {
                    self.shapes.remove(old_index);
                }
                self.shapes.insert(index, shape);
            }
        } else {
            self.space = space;
            self.shapes.clear();
        }
        let count = unsafe { (*space).count } as usize;
        if self.shapes.len() != count || self.shapes.front() != read_shapes().next().as_ref() {
            self.shapes.clear();
            self.shapes.extend(read_shapes());
        }
    }

    /// Keep the shape list alive and linked while iterating.
    unsafe fn geoms(space: *mut Space) -> impl Iterator<Item = *mut Geom> {
        let first = unsafe { (*space).first };
        successors(first, |geom| unsafe { geom.as_ref().next }).map(NonNull::as_ptr)
    }
}

#[derive(PartialEq)]
struct Shape {
    geom: *mut Geom,
    min: Vec4,
    max: Vec4,
}

impl Shape {
    fn new(geom: *mut Geom, [min_x, max_x, min_y, max_y, min_z, max_z]: [f32; 6]) -> Self {
        let min = Vec4::new(min_x, min_y, min_z, 0.0);
        let max = Vec4::new(max_x, max_y, max_z, 0.0);
        Self { geom, min, max }
    }

    /// As in the game's test, a bound that is not a number never separates two shapes.
    fn intersects(&self, other: &Self) -> bool {
        !(self.min.cmpgt(other.max) | other.min.cmpgt(self.max)).any()
    }
}
