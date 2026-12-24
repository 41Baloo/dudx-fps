use super::{FieldAccess, StructAccess};
use glam::Vec3;
use p101_engine::{
    Engine, Image, SectionKind,
    abi::{Camera, CameraFrustum, Client, Name, Node, View, Vtable, mesh::DataStream},
};
use p101_hooks::{Class, Game, GameMemory, Live};
use std::{
    cell::{Cell, RefCell},
    collections::HashMap,
    ptr::with_exposed_provenance_mut,
    sync::OnceLock,
};

static VTABLES: OnceLock<HashMap<String, usize>> = OnceLock::new();

/// A client with one view, its camera, a scene and a renderer. The engine's globals point to the game
/// made last. All that it makes stays until the process ends.
pub struct TestGame {
    pub engine: Live<Engine>,
    pub view: *mut View,
    pub camera: Cell<*mut Camera>,
    pub root: Cell<*mut Node>,
    pub sky: Cell<Option<*mut Node>>,
    pub client: *mut Client,
    names: RefCell<HashMap<String, *mut Name>>,
    /// The bytes of each buffer as the game last wrote them.
    pub(super) written_bytes: RefCell<HashMap<*mut DataStream, Vec<u8>>>,
}

impl TestGame {
    /// Makes a game with the engine of the supported build. Panics without its saved image.
    pub fn from_supported_image() -> &'static Self {
        static IMAGE_AND_ENGINE: OnceLock<(&Image, Engine)> = OnceLock::new();
        let (image, engine) = IMAGE_AND_ENGINE.get_or_init(|| {
            let image = Image::supported().rebase_and_leak();
            let mut engine = Engine::resolve(image).unwrap();
            Self::replace_edits(&mut engine);
            (image, engine)
        });
        Self::new(image, unsafe { Live::assume(engine) })
    }

    /// Makes a game with this engine, on which [`Self::replace_edits`] was called.
    pub fn new(image: &Image, engine: Live<Engine>) -> &'static Self {
        Game::set_engine(engine);
        Self::load_vtables(image);
        let game = Self {
            engine,
            view: Self::allocate(0, 0x200),
            camera: Cell::default(),
            root: Cell::default(),
            sky: Cell::default(),
            client: Self::allocate(0, 0x4_0000),
            names: RefCell::default(),
            written_bytes: RefCell::default(),
        };
        game.root.set(game.node("NiNode"));
        game.camera.set(game.node("NiCamera").cast());
        game.move_camera(Vec3::ZERO);
        let frustum = CameraFrustum {
            left: -1.0,
            right: 1.0,
            top: 0.5,
            bottom: -0.5,
            near: 2.0,
            far: 9000.0,
        };
        engine.camera.frustum.set(game.camera.get(), frustum);
        let presenter = Self::allocate(0, 0x400);
        engine.presenter.view.set(presenter, game.view);
        engine.client.presenter.set(game.client, presenter);
        Self::write_global(&engine.client.instance, game.client);
        game.set_time(0.0);
        let (renderer, target) = (Self::allocate(0, 0x1000), Self::allocate(0, 0x100));
        let layout = &engine.renderer;
        Self::write_global(&layout.instance, renderer);
        layout.target.set(renderer, target);
        layout.surface.set(target, Self::allocate(0, 0x40));
        layout
            .default_material
            .set(renderer, Self::allocate(0, 0x40));
        let palette_name = &engine.shading.bone_palette_name;
        Self::write_global(palette_name, game.intern("BONE_PALETTE"));
        game.set_objects(&[]);
        Box::leak(Box::new(game))
    }

    /// Finds the vtables of an image for [`Self::vtable`].
    pub fn load_vtables(image: &Image) {
        VTABLES.get_or_init(|| Self::find_vtables(image));
    }

    /// Returns the vtable of each class by its name. Finds it by the method that returns the class.
    fn find_vtables(image: &Image) -> HashMap<String, usize> {
        let game = unsafe { GameMemory::assume_unchanged() };
        let addresses = image.address(0)..image.address(image.size());
        let mut vtables = HashMap::new();
        for (start, bytes) in image.sections(SectionKind::ReadOnly) {
            for (index, word) in bytes.as_chunks::<8>().0.iter().enumerate() {
                if addresses.contains(&u64::from_le_bytes(*word)) {
                    let slot = image.address(start) as usize + 8 * index;
                    let vtable = slot - 0x10;
                    let pointer: *mut Vtable<Node> = with_exposed_provenance_mut(vtable);
                    let class = Class::from_vtable(game, pointer);
                    if let Ok(name) = class.and_then(Class::name) {
                        vtables.insert(name.to_string(), vtable);
                    }
                }
            }
        }
        vtables
    }

    pub fn set_time(&self, seconds: f64) {
        let layout = &self.engine.client;
        layout.total_time.set(self.client, seconds);
        Self::write_global(&layout.global_time, seconds as f32);
    }

    /// Returns the vtable of a class. Panics if the client has none of this name.
    pub fn vtable(class: &str) -> usize {
        VTABLES.get().unwrap()[class]
    }

    /// Returns the name of this text. Its length lies 4 bytes before its characters.
    pub fn intern(&self, text: &str) -> *mut Name {
        let mut names = self.names.borrow_mut();
        *names.entry(text.into()).or_insert_with(|| {
            let name = Self::allocate::<u8>(0, 8 + text.len() + 1).wrapping_add(8);
            name.wrapping_sub(4).cast::<u16>().set(text.len() as u16);
            unsafe { name.copy_from(text.as_ptr(), text.len()) };
            name.cast()
        })
    }
}
