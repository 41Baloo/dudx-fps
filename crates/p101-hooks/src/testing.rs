mod test_process;

pub use test_process::TestProcess;

use crate::{Game, Live};
use p101_engine::{Engine, FieldOffset, Function, Image};
use std::{ffi::CString, mem::transmute_copy, ptr::with_exposed_provenance, slice};
use windows::{
    Win32::{
        Graphics::Direct3D::Fxc::D3DCompile,
        System::Memory::{PAGE_EXECUTE_READWRITE, VirtualProtect},
    },
    core::PCSTR,
};

/// Runs the work as the game's thread, which this one is from now on.
pub fn on_game_thread<R>(work: impl FnOnce(Game<'_>) -> R) -> R {
    unsafe { Game::run_as_game_thread(work) }
}

/// Loads the saved client of the supported build, so that its code can run. `replace` can put functions of the
/// test in place of the client's.
pub fn load_client(replace: impl FnOnce(&mut Engine)) -> (&'static Image, Live<Engine>) {
    let image = Image::supported().rebase_and_leak();
    let start = with_exposed_provenance(image.address(0) as usize);
    let (size, mut old) = (image.size() as usize, Default::default());
    unsafe { VirtualProtect(start, size, PAGE_EXECUTE_READWRITE, &mut old) }.unwrap();
    let mut engine = Engine::resolve(image).unwrap();
    replace(&mut engine);
    let engine = unsafe { Live::assume(Box::leak(Box::new(engine))) };
    Game::set_engine(engine);
    (image, engine)
}

pub fn fake_function<F: Copy>(function: F) -> Function<F> {
    const { assert!(size_of::<F>() == size_of::<Function<F>>()) }
    unsafe { transmute_copy(&function) }
}

/// Makes an object of zeros with this vtable, which is never freed.
pub fn new_object<T>(vtable: usize, bytes: usize) -> *mut T {
    let words = vec![0; bytes.div_ceil(size_of::<usize>())].leak();
    words[0] = vtable;
    words.as_mut_ptr().cast()
}

pub trait FieldAccess<T, V> {
    fn get(&self, owner: *mut T) -> V;
    fn set(&self, owner: *mut T, value: V);
}

impl<T, V> FieldAccess<T, V> for FieldOffset<T, V> {
    fn get(&self, owner: *mut T) -> V {
        unsafe { self.address_in(owner).unwrap().read_unaligned() }
    }

    fn set(&self, owner: *mut T, value: V) {
        unsafe { self.address_in(owner).unwrap().write_unaligned(value) }
    }
}

pub fn compile_shader(text: &str, entry: &str, profile: &str) -> Vec<u8> {
    let names = [entry, profile].map(|name| CString::new(name).unwrap());
    let [entry, profile] = names.each_ref().map(|it| PCSTR(it.as_ptr().cast()));
    let (start, length) = (text.as_ptr().cast(), text.len());
    let mut code = None;
    unsafe {
        let compiled = D3DCompile(
            start, length, None, None, None, entry, profile, 0, 0, &mut code, None,
        );
        compiled.unwrap();
        let code = code.unwrap();
        let start = code.GetBufferPointer().cast::<u8>();
        slice::from_raw_parts(start, code.GetBufferSize()).to_vec()
    }
}
