//! Builds a bone index on the second uncached search while binding an animation.

mod binding_key;
mod bone_index;
use crate::cut::{Cut, CutError};
use binding_key::BindingKey;
use bone_index::BoneIndex;
use p101_engine::abi::{FindObject, InsertObject, Node, ObjectPalette};
use p101_hooks::{Decision, Game, hook_site};
use std::{
    cell::RefCell,
    ffi::{CStr, c_char},
};

pub(crate) static CUT: Cut = Cut::new("bone search").with_hooks(|hooks| {
    hooks.add(|e| &e.object_palette.clear, ClearPalette::site())?;
    hooks.add(|e| &e.object_palette.delete, DeletePalette::site())?;
    hooks.add(|e| &e.object_palette.find, FindBone::site())
});

thread_local! {
    static CURRENT_BINDING: RefCell<Option<Binding>> = const { RefCell::new(None) };
}

hook_site!(
    FindBone(palette: *mut ObjectPalette, name: *const c_char) -> *mut Node,
    game before BoneSearch::before_find, through BoneSearch::find
);
hook_site!(ClearPalette(palette: *mut ObjectPalette), game before BoneSearch::before_clear);
hook_site!(
    DeletePalette(palette: *mut ObjectPalette, flags: u32) -> *mut ObjectPalette,
    game before BoneSearch::before_delete
);

#[derive(Clone, Copy)]
struct BoneLookup {
    bone: *mut Node,
    insert: InsertObject,
}

pub(crate) struct BoneSearch;

impl BoneSearch {
    pub fn on_frame_end() {
        CURRENT_BINDING.take();
    }

    fn before_find(
        game: Game<'_>,
        palette: *mut ObjectPalette,
        name: *const c_char,
    ) -> Decision<Option<BoneLookup>, *mut Node> {
        Decision::Forward(CUT.run(|| Self::look_up(game, palette, name)))
    }

    unsafe fn find(
        lookup: Option<BoneLookup>,
        original: FindObject,
        palette: *mut ObjectPalette,
        name: *const c_char,
    ) -> *mut Node {
        let Some(BoneLookup { bone, insert }) = lookup else {
            return unsafe { original(palette, name) };
        };
        if !bone.is_null() {
            unsafe { insert(palette, name, bone) };
        }
        bone
    }

    fn before_clear(_: Game<'_>, _: *mut ObjectPalette) -> Decision<(), ()> {
        CURRENT_BINDING.take();
        Decision::Forward(())
    }

    fn before_delete(
        _: Game<'_>,
        _: *mut ObjectPalette,
        _: u32,
    ) -> Decision<(), *mut ObjectPalette> {
        CURRENT_BINDING.take();
        Decision::Forward(())
    }

    fn look_up(
        game: Game<'_>,
        palette: *mut ObjectPalette,
        name: *const c_char,
    ) -> Result<Option<BoneLookup>, CutError> {
        let key = BindingKey::read(game, palette)?;
        CURRENT_BINDING.with_borrow_mut(|current| {
            current.take_if(|binding| Some(binding.key) != key);
            let Some(key) = key else {
                return Ok(None);
            };
            if Self::is_cached(game, palette, name)? {
                return Ok(None);
            }
            let Some(binding) = current else {
                *current = Some(Binding { key, index: None });
                return Ok(None);
            };
            let build_index = || CUT.run(|| BoneIndex::build(game, &key));
            let index = binding.index.get_or_insert_with(build_index);
            let insert = game.engine().map(|e| &e.object_palette.insert.target);
            let insert = insert.function();
            Ok(index.find(name).map(|bone| BoneLookup { bone, insert }))
        })
    }

    fn is_cached(
        game: Game<'_>,
        palette: *mut ObjectPalette,
        name: *const c_char,
    ) -> Result<bool, CutError> {
        let layout = &game.engine().object_palette;
        game.batch(|game| {
            let name = unsafe { CStr::from_ptr(name) };
            let bucket_count = game.read_field(&layout.bucket_count, palette)?;
            let bucket = Self::hash(name).checked_rem(bucket_count);
            let bucket = bucket.ok_or(CutError::NoBuckets)?;
            let buckets = game.read_field(&layout.buckets, palette)?;
            let mut next = game.read(buckets.wrapping_add(bucket as usize))?;
            while !next.is_null() {
                let entry = game.read(next)?;
                if unsafe { CStr::from_ptr(entry.name) } == name {
                    return Ok(true);
                }
                next = entry.next;
            }
            Ok(false)
        })
    }

    fn hash(name: &CStr) -> u32 {
        name.to_bytes().iter().fold(0, |hash: u32, &byte| {
            hash.wrapping_mul(33)
                .wrapping_add_signed(byte.cast_signed().into())
        })
    }
}

struct Binding {
    key: BindingKey,
    index: Option<BoneIndex>,
}
