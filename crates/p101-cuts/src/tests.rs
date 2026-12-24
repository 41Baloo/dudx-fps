use crate::cut::Cut;
use p101_engine::{
    Engine, FieldOffset, Image, Method,
    abi::{Body, Client, ControlBlock, ControlVtable, CppString, Node, SharedPtr},
};
use p101_hooks::{Game, GameMemory, HookSite, Live, testing::TestProcess};
use std::{ptr::with_exposed_provenance, sync::OnceLock};
use windows::Win32::System::Memory::{PAGE_EXECUTE_READWRITE, VirtualProtect};

pub(crate) use p101_hooks::testing::on_game_thread;
pub(crate) use p101_scene::extract::test_engine::{FieldAccess, TestGame, fake_function};

/// The ids of the player's object and of another one.
pub(crate) const PLAYER: u64 = 7;
pub(crate) const OTHER: u64 = 8;

/// The client image of [`in_own_process`].
static IMAGE: OnceLock<&Image> = OnceLock::new();

extern "system-unwind" fn ignore(_: *mut ControlBlock) {}

pub(crate) const EMPTY_CONTROL: ControlVtable = ControlVtable {
    destructor: ignore,
    drop_object: ignore,
    drop_block: ignore,
};

/// Runs the test in its own process with a saved client image, whose code it may call.
pub(crate) fn in_own_process(test: impl FnOnce(&'static mut Engine)) {
    TestProcess::run(|| {
        let image = Image::supported().rebase_and_leak();
        let (start, size) = (image.address(0) as usize, image.size() as usize);
        let (start, mut old) = (with_exposed_provenance(start), Default::default());
        unsafe { VirtualProtect(start, size, PAGE_EXECUTE_READWRITE, &mut old) }.unwrap();
        IMAGE.get_or_init(|| image);
        test(Box::leak(Box::new(Engine::resolve(image).unwrap())));
    });
}

/// Sets the test engine and registers the current thread as the game's.
pub(crate) fn start(engine: &'static Engine) -> Live<Engine> {
    let engine = unsafe { Live::assume(engine) };
    Game::set_engine(engine);
    on_game_thread(|_| ());
    engine
}

pub(crate) fn engine() -> &'static Engine {
    on_game_thread(|game| game.engine().get())
}

pub(crate) fn game_memory() -> GameMemory<'static> {
    unsafe { GameMemory::assume_unchanged() }
}

/// Lets the entry of a hook call a test function as the game's.
pub(crate) fn install_fake<F: Copy>(site: &'static HookSite<F>, original: F, cut: &'static Cut) {
    site.bind_fake(original, &cut.feature);
}

pub(crate) fn read_method<T: 'static, F: Copy>(object: *mut T, method: &Method<T, F>) -> F {
    let vtable = game_memory().read_vtable(object).unwrap();
    unsafe { method.slot.address_in(vtable).unwrap().read() }.unwrap()
}

/// Changes the lowest bit of a 32-bit word of a field.
pub(crate) fn flip<T, V>(field: &FieldOffset<T, V>, owner: *mut T, word: usize) {
    let words = field.address_in(owner).unwrap().cast::<u32>();
    let word = words.wrapping_add(word);
    unsafe { word.write_unaligned(word.read_unaligned() ^ 1) };
}

/// Makes an object of zeros with a vtable that lives as long as the test.
pub(crate) fn fake_object<T>(vtable: usize) -> *mut T {
    TestGame::allocate(vtable, 0x1000)
}

/// Makes an object of zeros of one of the client's classes.
pub(crate) fn object_of_class<T>(class: &str) -> *mut T {
    TestGame::load_vtables(IMAGE.get().unwrap());
    fake_object(TestGame::vtable(class))
}

pub(crate) fn fake_node(parent: *mut Node) -> *mut Node {
    let layout = &engine().node;
    let node = fake_object(layout.vtable.address().addr());
    layout.reference_count.set(node, 1);
    layout.parent.set(node, parent);
    node
}

/// Replaces the children of a node. A null child is an empty slot.
pub(crate) fn set_children(parent: *mut Node, children: &[*mut Node]) {
    let layout = &engine().node;
    layout
        .children
        .set(parent, TestGame::new_children(children));
    for &child in children.iter().filter(|child| !child.is_null()) {
        layout.parent.set(child, parent);
    }
}

pub(crate) fn fake_client(player: u64) -> *mut Client {
    let layout = &engine().client;
    let client = TestGame::allocate(0, 0x8_0000);
    layout.player_id.set(client, player);
    TestGame::write_global(&layout.instance, client);
    client
}

pub(crate) fn set_owner(body: *mut Body, id: u64) {
    let (engine, owner) = (engine(), fake_object(0));
    engine.object.id.set(owner, id);
    let owner = shared_ptr(owner, &EMPTY_CONTROL);
    engine.body.owner.set(body, owner);
}

/// Makes a string of the game with a terminator.
pub(crate) fn cpp_string<C: Copy + Default + 'static>(
    characters: impl Iterator<Item = C>,
) -> CppString<C> {
    let units: Vec<C> = characters.chain([C::default()]).collect();
    let length = units.len() - 1;
    CppString {
        characters: units.leak().as_mut_ptr(),
        inline_rest: 0,
        length,
        capacity: length,
    }
}

pub(crate) fn shared_ptr<T>(object: *mut T, vtable: &'static ControlVtable) -> SharedPtr<T> {
    let control = Box::leak(Box::new(ControlBlock {
        vtable,
        strong: 1,
        weak: 1,
    }));
    SharedPtr { object, control }
}
