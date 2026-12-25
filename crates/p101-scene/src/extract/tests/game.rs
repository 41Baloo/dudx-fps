use super::*;
use glam::Quat;
use p101_engine::{Engine, Global, Image, Method, SectionKind, abi::*};
use p101_hooks::{Class, GameMemory, Live, testing::load_client};
use std::{cell::RefCell, iter::once, ptr::with_exposed_provenance_mut, sync::OnceLock};

pub trait StructAccess<T> {
    fn get(self) -> T;
    fn set(self, value: T);
    fn edit(self, change: impl FnOnce(&mut T));
}

impl<T: Plain> StructAccess<T> for *mut T {
    fn get(self) -> T {
        assert!(!self.is_null());
        unsafe { self.read_unaligned() }
    }

    fn set(self, value: T) {
        assert!(!self.is_null());
        unsafe { self.write_unaligned(value) }
    }

    fn edit(self, change: impl FnOnce(&mut T)) {
        let mut value = self.get();
        change(&mut value);
        self.set(value);
    }
}

#[derive(Clone, Copy)]
pub struct SceneNode {
    pub world: Mat4,
    pub is_shown: bool,
    /// `false` for a node that only the game can draw, and for all below it.
    pub is_supported: bool,
    /// The outermost billboard or sort-adjusting node from the root to this one.
    pub group: Option<*mut Node>,
}

/// Nodes by address in scene order, each before its children.
pub type SceneNodes = IndexMap<*mut Node, SceneNode>;

/// All that it makes stays until the process ends.
pub struct TestGame {
    pub engine: Live<Engine>,
    pub camera: *mut Camera,
    pub root: Cell<*mut Node>,
    client: *mut Client,
    pub shader: Cell<*mut Shader>,
    names: RefCell<HashMap<String, *mut Name>>,
    /// The bytes of each buffer as the game last wrote them.
    pub written_bytes: RefCell<HashMap<*mut DataStream, Vec<u8>>>,
}

static VTABLES: OnceLock<HashMap<String, usize>> = OnceLock::new();

impl TestGame {
    /// Enough for a node of any class.
    pub const NODE_BYTES: usize = 0x300;
    const HIDDEN: u16 = 1;
    pub const PARTICLE_SYSTEM: &str = "NiPSMeshParticleSystem";

    pub fn new() -> &'static Self {
        static CLIENT: OnceLock<(&Image, Live<Engine>)> = OnceLock::new();
        let (image, engine) = *CLIENT.get_or_init(|| load_client(Self::replace_buffer_methods));
        VTABLES.get_or_init(|| Self::find_vtables(image));
        let game = Self {
            engine,
            camera: new_object(0, Self::NODE_BYTES),
            root: Cell::default(),
            client: new_object(0, 0x4_0000),
            shader: Cell::default(),
            names: RefCell::default(),
            written_bytes: RefCell::default(),
        };
        game.init_node(game.camera.cast(), "NiCamera");
        game.root.set(game.node("NiNode"));
        game.shader.set(game.new_shader());
        game.move_camera(Vec3::ZERO);
        let frustum = CameraFrustum {
            left: -1.0,
            right: 1.0,
            top: 0.5,
            bottom: -0.5,
            near: 2.0,
            far: 9000.0,
        };
        engine.camera.frustum.set(game.camera, frustum);
        let [presenter, view] = [(); 2].map(|()| new_object::<usize>(0, 0x400));
        engine.presenter.view.set(presenter.cast(), view.cast());
        engine.client.presenter.set(game.client, presenter.cast());
        Self::write_global(&engine.client.instance, game.client);
        game.set_time(0.0);
        let (layout, renderer, target) = (
            &engine.renderer,
            new_object(0, 0x1000),
            new_object(0, 0x100),
        );
        Self::write_global(&layout.instance, renderer);
        layout.target.set(renderer, target);
        layout.surface.set(target, new_object(0, 0x40));
        let material = new_object(0, 0x40);
        layout.default_material.set(renderer, material);
        let palette_name = &engine.shading.bone_palette_name;
        Self::write_global(palette_name, game.intern("BONE_PALETTE"));
        game.set_objects(&[]);
        Box::leak(Box::new(game))
    }

    /// Puts functions in place of those that need the client's renderer and memory.
    fn replace_buffer_methods(engine: &mut Engine) {
        unsafe extern "system-unwind" fn delete(_: *mut DataStream) {}

        unsafe extern "system-unwind" fn unlock(stream: *mut DataStream, _: u8) {
            unsafe { (*stream).is_locked = 0 };
        }

        let streams = &mut engine.data_stream;
        Self::replace(&mut streams.delete, delete);
        Self::replace(&mut streams.unlock_mutable, unlock);
        Self::replace(&mut streams.unlock_static, unlock);
        Self::replace(&mut streams.unlock_counted, unlock);
    }

    fn replace<T, F: Copy, const N: usize>(method: &mut Method<T, F, N>, function: F) {
        method.target = p101_hooks::testing::fake_function(function);
        for vtable in &method.vtables {
            method.slot.set(vtable.address(), Some(function));
        }
    }

    /// Returns the vtable of each class by its name. Finds it by the method that returns the class.
    fn find_vtables(image: &Image) -> HashMap<String, usize> {
        let game = unsafe { GameMemory::assume_unchanged() };
        let addresses = image.address(0)..image.address(image.size());
        let mut vtables = HashMap::new();
        for (start, bytes) in image.sections(SectionKind::ReadOnly) {
            for (index, word) in bytes.as_chunks().0.iter().enumerate() {
                if addresses.contains(&u64::from_le_bytes(*word)) {
                    let vtable = image.address(start) as usize + 8 * index - 0x10;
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

    pub fn vtable(class: &str) -> usize {
        VTABLES.get().unwrap()[class]
    }

    pub fn method_of<T: 'static, F, const N: usize>(method: &Method<T, F, N>, object: *mut T) -> F {
        let vtable = object.cast::<*mut Vtable<T>>().get();
        method.slot.get(vtable).unwrap()
    }

    fn write_global<V>(global: &Global<V>, value: V) {
        unsafe { global.address().write(value) }
    }

    pub fn object<T: Plain>(vtable: usize, set_fields: impl FnOnce(&mut T)) -> *mut T {
        let object: *mut T = new_object(vtable, size_of::<T>());
        object.edit(set_fields);
        object
    }

    pub fn record<T: Plain>(set_fields: impl FnOnce(&mut T)) -> *mut T {
        Self::object(0, set_fields)
    }

    pub fn copy<T: Plain>(original: *mut T) -> *mut T {
        Self::record(|copy| *copy = original.get())
    }

    /// Overwrites a value as if other objects had got its memory.
    pub fn overwrite<T>(value: *mut T) {
        unsafe { value.cast::<u8>().write_bytes(0xdd, size_of::<T>()) };
    }

    /// Copies the values to an address that is no multiple of 8, because those of the engine's arrays need not
    /// be one either.
    pub fn leak_array<T: Copy>(values: &[T]) -> *mut T {
        let bytes = size_of_val(values);
        let array = new_object::<u8>(0, bytes + 8).wrapping_add(4);
        unsafe { array.copy_from(values.as_ptr().cast(), bytes) };
        array.cast()
    }

    /// The length of a name lies 4 bytes before its characters.
    pub fn intern(&self, text: &str) -> *mut Name {
        let mut names = self.names.borrow_mut();
        *names.entry(text.into()).or_insert_with(|| {
            let name = new_object::<u8>(0, 8 + text.len() + 1).wrapping_add(8);
            name.wrapping_sub(4).cast::<u16>().set(text.len() as u16);
            unsafe { name.copy_from(text.as_ptr(), text.len()) };
            name.cast()
        })
    }

    pub fn set_time(&self, seconds: f64) {
        let layout = &self.engine.client;
        layout.total_time.set(self.client, seconds);
        Self::write_global(&layout.global_time, seconds as f32);
    }

    /// Its object lists something that is no node too.
    pub fn object_of_figure(&self, root: *mut Node, bones: &[*mut Node]) -> *mut ClientObject {
        let engine = self.engine;
        let target = |(object, index)| {
            let target = Self::record(|target: &mut AnimationTarget| {
                target.object = object;
                target.index = index;
            });
            target.get()
        };
        let bones = bones.iter().map(|bone| (bone.cast(), u16::MAX));
        let targets = once((new_object(0, 0x40), 0)).chain(bones).map(target);
        let targets: Vec<_> = targets.collect();
        let (layout, handler) = (&engine.controller_manager, new_object(0, 0x100));
        layout.target_count.set(handler, targets.len() as u32);
        layout.targets.set(handler, targets.leak().as_mut_ptr());
        let controller_manager = new_object(layout.vtable.address().addr(), 0x200);
        layout.handler.set(controller_manager, handler);

        let body = new_object(0, 0x600);
        engine.body.model.set(body, root);
        engine.body.fade_alpha.set(body, 1.);
        let (layout, actor_manager) = (&engine.render_behavior, new_object(0, 0x100));
        (layout.controller_manager).set(actor_manager, controller_manager);
        let behavior = new_object(layout.tick_animated.vtables[1].address().addr(), 0x500);
        layout.body.set(behavior, body);
        layout.actor_manager.set(behavior, actor_manager);
        let object = new_object(0, 0x400);
        engine.object.render_behavior.set(object, behavior);
        object
    }

    pub fn set_objects(&self, objects: &[*mut ClientObject]) {
        let (engine, owner) = (self.engine, new_object(0, 0x400));
        engine.client.root_object.set(self.client, owner);
        let control = null_mut();
        let objects = objects.iter().map(|&object| SharedPtr { object, control });
        let range = objects.collect::<Vec<_>>().leak().as_mut_ptr_range();
        let children = Vector {
            begin: range.start,
            end: range.end,
            capacity_end: range.end,
        };
        engine.object.children.set(owner, children);
    }

    pub fn node(&self, class: &str) -> *mut Node {
        let node = new_object(0, Self::NODE_BYTES);
        self.init_node(node, class);
        node
    }

    pub fn init_node(&self, node: *mut Node, class: &str) {
        /// The flags of a shown node that counts in the bounds of a skin.
        const SHOWN: u16 = 0b1110;
        const EVERYWHERE: [f32; 4] = [0., 0., 0., 1e9];
        const RIGID_SCREEN_ALIGNED: u16 = 2;
        let layout = &self.engine.node;
        node.cast::<[u8; Self::NODE_BYTES]>().set([0; _]);
        node.cast::<usize>().set(Self::vtable(class));
        layout.reference_count.set(node, 1000);
        layout.flags.set(node, SHOWN);
        layout.world_bound.set(node, EVERYWHERE);
        self.move_node(node, Vec3::ZERO);
        if class == "NiBillboardNode" {
            layout.billboard_mode.set(node, RIGID_SCREEN_ALIGNED);
        }
        if self.has_child_list(node) {
            layout.children.set(node, Self::new_children(&[]));
        }
    }

    pub fn add_node(&self, parent: *mut Node, class: &str) -> *mut Node {
        let node = self.node(class);
        self.attach(parent, node);
        node
    }

    /// Makes an array of these children with room for more, since the client could not make a larger one.
    pub fn new_children(children: &[*mut Node]) -> ChildArray {
        const CAPACITY: usize = 1024;
        let len = children.len() as u16;
        let mut items = children.to_vec();
        items.resize(CAPACITY, null_mut());
        ChildArray {
            items: items.leak().as_mut_ptr(),
            capacity: CAPACITY as u16,
            len,
            non_null_count: len,
            grow_by: 1,
        }
    }

    /// Overwrites the subtree as if other objects had got its memory.
    pub fn free(&self, root: *mut Node) {
        for node in self.subtree(root) {
            Self::overwrite(node.cast::<[u8; Self::NODE_BYTES]>());
        }
    }

    pub fn attach(&self, parent: *mut Node, child: *mut Node) {
        self.attach_at(parent, child, false);
    }

    pub fn attach_at(&self, parent: *mut Node, child: *mut Node, fills_hole: bool) {
        let attach = Self::method_of(&self.engine.node.attach_child, parent);
        unsafe { attach(parent, child, fills_hole.into()) }
    }

    pub fn detach(&self, parent: *mut Node, child: *mut Node) {
        let detach = Self::method_of(&self.engine.node.detach_child, parent);
        unsafe { detach(parent, &mut null_mut(), child) };
    }

    pub fn set_child(&self, parent: *mut Node, slot: usize, child: *mut Node) {
        let set_child = Self::method_of(&self.engine.node.set_child_at, parent);
        unsafe { set_child(parent, &mut null_mut(), slot as u32, child) };
    }

    /// Returns the children, null for an empty slot.
    pub fn child_slots(&self, node: *mut Node) -> Vec<*mut Node> {
        if !self.has_child_list(node) {
            return vec![];
        }
        let children = self.engine.node.children.get(node);
        let slots = 0..children.len.into();
        let slots = slots.map(|slot| children.items.wrapping_add(slot).get());
        slots.collect()
    }

    pub fn subtree(&self, root: *mut Node) -> Vec<*mut Node> {
        let children = self.child_slots(root).into_iter();
        let children = children.filter(|child| !child.is_null());
        let below = children.flat_map(|child| self.subtree(child));
        once(root).chain(below).collect()
    }

    pub fn has_child_list(&self, node: *mut Node) -> bool {
        let vtable = p101_hooks::VtableCopy::class_vtable(node.cast::<*mut Vtable<Node>>().get());
        let mut parents = self.engine.node.attach_child.vtables.iter();
        parents.any(|parent| parent.address() == vtable)
    }

    /// Moves the node, and turns and scales it by its new position.
    pub fn move_node(&self, node: *mut Node, position: Vec3) {
        let rotation = Mat3::from_quat(Quat::from_scaled_axis(position / 7.)).transpose();
        let local = Transform {
            rotation: rotation.to_cols_array(),
            translation: position.to_array(),
            scale: 1. + position.x.sin() / 4.,
        };
        self.engine.node.local.set(node, local);
    }

    pub fn move_camera(&self, position: Vec3) {
        let (camera, layout) = (self.camera.cast(), &self.engine.node);
        self.move_node(camera, position);
        layout.world.set(camera, layout.local.get(camera));
    }

    pub fn matrix(transform: &Transform) -> Mat4 {
        let rotation = Mat3::from_cols_array(&transform.rotation).transpose();
        Mat4::from_mat3_translation(rotation * transform.scale, transform.translation.into())
    }

    pub fn is_hidden(&self, node: *mut Node) -> bool {
        self.engine.node.flags.get(node) & Self::HIDDEN != 0
    }

    pub fn set_hidden(&self, node: *mut Node, is_hidden: bool) {
        let flags = &self.engine.node.flags;
        let hidden = if is_hidden { Self::HIDDEN } else { 0 };
        flags.set(node, flags.get(node) & !Self::HIDDEN | hidden);
    }

    pub fn set_transform_controller(&self, node: *mut Node) {
        const RUNNING: u16 = 1 << 2 | 1 << 3;
        let layout = &self.engine.controller;
        let other = new_object(0, 0x100);
        let controller = new_object(layout.transform_vtable.address().addr(), 0x100);
        layout.flags.set(controller, RUNNING);
        layout.next.set(other, controller);
        self.engine.node.first_controller.set(node, other);
    }

    pub fn walk(&self) -> SceneNodes {
        let mut nodes = SceneNodes::new();
        let outside = SceneNode {
            world: Mat4::IDENTITY,
            is_shown: true,
            is_supported: true,
            group: None,
        };
        self.walk_subtree(self.root.get(), outside, &mut nodes);
        nodes
    }

    /// Adds the node and all below it to `nodes`. `parent` is what the walk has found for the node above.
    pub fn walk_subtree(&self, node: *mut Node, parent: SceneNode, nodes: &mut SceneNodes) {
        let is_class = |class| node.cast::<usize>().get() == Self::vtable(class);
        let mut found = SceneNode {
            world: parent.world * Self::matrix(&self.engine.node.local.get(node)),
            is_shown: parent.is_shown && !self.is_hidden(node),
            ..parent
        };
        if is_class("NiLODNode") {
            found.is_supported = false;
        } else if is_class(Self::PARTICLE_SYSTEM) {
            found.is_supported &= parent.group.is_none();
        } else if is_class("NiBillboardNode") {
            found.world = self.turn_to_camera(found.world);
            found.group.get_or_insert(node);
        } else if is_class("NiSortAdjustNode") {
            found.group.get_or_insert(node);
        }
        nodes.insert(node, found);
        for child in self.child_slots(node) {
            if !child.is_null() {
                self.walk_subtree(child, found, nodes);
            }
        }
    }

    fn turn_to_camera(&self, world: Mat4) -> Mat4 {
        let camera = Self::matrix(&self.engine.node.local.get(self.camera.cast()));
        let axes = [Vec3::Z, Vec3::Y, Vec3::NEG_X];
        let [right, up, back] = axes.map(|axis| camera.transform_vector3(axis).normalize());
        let rotation = Mat3::from_cols(right, up, back) * world.x_axis.length();
        Mat4::from_mat3_translation(rotation, world.w_axis.truncate())
    }
}
