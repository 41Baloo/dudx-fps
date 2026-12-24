//! The search for the shapes that a collision query touches, in one array of bounds instead of the
//! game's linked list.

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

/// A copy of the game's list of the shapes in a space.
#[derive(Default)]
pub(crate) struct CollisionShapes {
    space: *mut Space,
    shapes: VecDeque<Shape>,
}

impl CollisionShapes {
    /// Forgets the shapes now and then, so that no mistake lasts.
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

    /// Does what the game's function does, but skips the shapes that its test would reject for
    /// their bounds. If the game throws, the shapes are lost and the next query reads them again.
    ///
    /// # Safety
    /// Only [`Collide`] may call this, with the game's own arguments.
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

    /// Reads the changed shapes again, which are the first `changed_count` of the game's list. The
    /// game puts each added or changed shape in front and leaves the others in their order. Reads
    /// all shapes if this is another space, or if its count or first shape still differs from ours.
    ///
    /// # Safety
    /// The bounds of the shapes must be up to date, and the space's list must stay valid until this
    /// returns.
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

    /// Returns the game's shapes in the order in which it searches them.
    ///
    /// # Safety
    /// The space's list must stay valid until the iterator is dropped.
    unsafe fn geoms(space: *mut Space) -> impl Iterator<Item = *mut Geom> {
        let first = unsafe { (*space).first };
        successors(first, |geom| unsafe { geom.as_ref().next }).map(NonNull::as_ptr)
    }
}

/// A shape of the game with a copy of its bounds.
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

    /// Returns whether the bounds meet. As in the game's test, a bound that is not a number never
    /// separates two shapes.
    fn intersects(&self, other: &Self) -> bool {
        !(self.min.cmpgt(other.max) | other.min.cmpgt(self.max)).any()
    }
}
