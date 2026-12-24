//! The part of the test engine that updates and draws: functions that take the place of the game's and are hooked
//! like those. `world` builds the scene that they draw, from the nodes and meshes of
//! `p101_scene::extract::test_engine`.

use super::world::Action;
use crate::exports::Direct3DCreate9;
use p101_draw::testing::{Buffer, TestDevice};
use p101_engine::{
    Engine, Method,
    abi::{mesh::*, *},
};
use p101_scene::extract::test_engine::{FieldAccess, StructAccess, TestGame, compile_shader};
use std::{
    cell::{Cell, RefCell},
    ptr::{null, null_mut},
    thread,
    time::Duration,
};
use windows::{
    Win32::{Foundation::HWND, Graphics::Direct3D9::*},
    core::{Interface, Result, s},
};

const SHADERS: &str = "
float4x4 g_World : register(c0); float4x4 g_ViewProj : register(c4);
float4x3 g_SkinBoneMatrix3[30] : register(c8);
float4 g_MaterialDiffuse : register(c0); sampler2D Base : register(s0);

float4 rigid(float3 position : POSITION, inout float2 uv : TEXCOORD1) : POSITION {
    return mul(mul(float4(position, 1), g_World), g_ViewProj);
}
float4 skinned(float3 position : POSITION, inout float2 uv : TEXCOORD1,
               float4 bones : BLENDINDICES) : POSITION {
    int4 bone = D3DCOLORtoUBYTE4(bones);
    return mul(float4(mul(float4(position, 1), g_SkinBoneMatrix3[bone.x]), 1), g_ViewProj);
}
float4 pixel(float2 uv : TEXCOORD1) : COLOR { return tex2D(Base, uv) * g_MaterialDiffuse; }";

const WORLD_REGISTER: u32 = 0;
const VIEW_PROJECTION_REGISTER: u32 = 4;
const BONES_REGISTER: u32 = 8;

thread_local! {
    static ENGINE: Cell<Option<&'static TestEngine>> = const { Cell::new(None) };
}

pub struct Programs {
    pub rigid: Vec<u8>,
    pub skinned: Vec<u8>,
    pub pixel: Vec<u8>,
}

/// A moment of the engine's drawing of the world's view, at which a test can interrupt it.
#[derive(Clone, Copy, PartialEq)]
pub enum Moment {
    BeforeCull,
    BeforeFinish,
    BetweenBlended,
}

type Interruption = (Moment, fn(&TestEngine));

pub struct TestEngine {
    pub game: &'static TestGame,
    pub test_device: TestDevice,
    pub programs: Programs,
    interruption: Cell<Option<Interruption>>,
    pub draws_world: Cell<bool>,
    pub drawn_mesh_count: Cell<usize>,
    seen_times: Cell<[f32; 3]>,
    rigid: IDirect3DVertexShader9,
    skinned: IDirect3DVertexShader9,
    accumulator: *mut Accumulator,
    /// The meshes that the culls have found, in the order of the scene, until they are drawn or queued.
    visible: RefCell<Vec<*mut Mesh>>,
    /// The queue of the accumulator.
    blended: RefCell<Vec<*mut Mesh>>,
}

impl TestEngine {
    const STRIDE: u32 = 24;
    /// Two triangles, clockwise as the camera sees them. Those that are counterclockwise are culled.
    pub const QUAD_INDICES: [u16; 6] = [0, 2, 1, 0, 3, 2];

    /// Returns a square with sides of 2 that faces the camera, bound to bone 0.
    pub fn quad_vertices() -> Vec<u8> {
        let corners = [[-1., -1.], [-1., 1.], [1., 1.], [1., -1.]];
        let corner = |[up, right]: [f32; 2]| [0., up, right, 0., 0.5, 0.5].map(f32::to_ne_bytes);
        corners.map(corner).as_flattened().as_flattened().to_vec()
    }

    /// Puts the functions of this test engine into the client's vtables. Our hooks have to come after that.
    pub fn replace_methods(engine: &mut Engine) {
        TestGame::replace_edits(engine);
        TestGame::replace(&mut engine.object.update, Self::update);
        TestGame::replace(&mut engine.view.draw, Self::draw_view);
        TestGame::replace(&mut engine.client.limit_frame_rate, Self::limit_frame_rate);
        TestGame::replace(&mut engine.view.cull, Self::cull);
        TestGame::replace(&mut engine.accumulator.finish, Self::finish);
        TestGame::replace(&mut engine.renderer.draw_mesh, Self::draw_mesh);
    }

    pub fn create(game: &'static TestGame) -> &'static Self {
        let direct3d = Direct3DCreate9(D3D_SDK_VERSION);
        assert!(!direct3d.is_null(), "Direct3DCreate9 failed");
        let direct3d = unsafe { IDirect3D9::from_raw(direct3d) };
        let samples = D3DMULTISAMPLE_NONE;
        let test_device = TestDevice::for_game(&direct3d, samples, D3DPRESENT_INTERVAL_ONE);
        let programs = Programs {
            rigid: compile_shader(SHADERS, s!("rigid"), s!("vs_2_0")),
            skinned: compile_shader(SHADERS, s!("skinned"), s!("vs_2_0")),
            pixel: compile_shader(SHADERS, s!("pixel"), s!("ps_2_0")),
        };
        let shader =
            |code: &[u8]| unsafe { test_device.device.CreateVertexShader(code.as_ptr().cast()) };
        let engine = Self {
            rigid: shader(&programs.rigid).unwrap(),
            skinned: shader(&programs.skinned).unwrap(),
            interruption: Cell::default(),
            draws_world: Cell::new(true),
            drawn_mesh_count: Cell::default(),
            seen_times: Cell::default(),
            accumulator: TestGame::allocate(0, 0x1000),
            visible: RefCell::default(),
            blended: RefCell::default(),
            game,
            test_device,
            programs,
        };
        engine.set_shared_state().unwrap();
        let engine: &_ = Box::leak(Box::new(engine));
        ENGINE.set(Some(engine));
        engine
    }

    /// Sets everything on the device that all meshes share, which each `Reset` undoes. The states of the sampler are
    /// those that the map of [`TestGame::mesh`] asks for.
    pub fn set_shared_state(&self) -> Result<()> {
        let device = &self.test_device.device;
        let declaration = self.test_device.create_vertex_declaration(&[
            (0, D3DDECLTYPE_FLOAT3, D3DDECLUSAGE_POSITION, 0),
            (12, D3DDECLTYPE_D3DCOLOR, D3DDECLUSAGE_BLENDINDICES, 0),
            (16, D3DDECLTYPE_FLOAT2, D3DDECLUSAGE_TEXCOORD, 1),
        ]);
        let (vertices, pool) = (Self::quad_vertices(), D3DPOOL_MANAGED);
        let buffer = self
            .test_device
            .create_vertex_buffer(vertices.len(), 0, pool);
        buffer.write(0, 0, &vertices)?;
        unsafe {
            device.SetVertexDeclaration(&declaration)?;
            device.SetStreamSource(0, &buffer, 0, Self::STRIDE)?;
            device.SetIndices(&self.test_device.create_index_buffer(&Self::QUAD_INDICES))?;
            let pixel = device.CreatePixelShader(self.programs.pixel.as_ptr().cast())?;
            device.SetPixelShader(&pixel)?;
            device.SetRenderState(D3DRS_FOGTABLEMODE, D3DFOG_LINEAR.0 as u32)?;
            device.SetRenderState(D3DRS_SRCBLEND, D3DBLEND_SRCALPHA.0 as u32)?;
            device.SetRenderState(D3DRS_DESTBLEND, D3DBLEND_INVSRCALPHA.0 as u32)?;
            device.SetSamplerState(0, D3DSAMP_MINFILTER, D3DTEXF_ANISOTROPIC.0 as u32)?;
            device.SetSamplerState(0, D3DSAMP_MAGFILTER, D3DTEXF_LINEAR.0 as u32)?;
            device.SetSamplerState(0, D3DSAMP_ADDRESSU, D3DTADDRESS_CLAMP.0 as u32)?;
            device.SetSamplerState(0, D3DSAMP_MAXANISOTROPY, 4)
        }
    }

    pub fn texture(&self, color: [u8; 3]) -> *mut Texture {
        let texture = TestGame::texture();
        let device_texture = TestDevice::create_texture(&self.test_device.device, color).into_raw();
        let data = texture.get().data;
        data.edit(|data| data.device_texture = device_texture);
        texture
    }

    /// Runs the interruption once, as soon as the engine gets to this moment.
    pub fn run_at(&self, moment: Moment, interruption: fn(&Self)) {
        self.interruption.set(Some((moment, interruption)));
    }

    /// Reads the render target. The draw loop cannot record that, so it ends.
    pub fn end_draw_loop(&self) {
        self.test_device.take_screenshot();
    }

    /// Draws another view, without meshes, within the world's, and from now on in every frame.
    pub fn draw_nested_view(&self) {
        let game = self.game;
        let (sky, blended) = (game.sky.take(), self.blended.take());
        let (view, mut scene) = (TestGame::allocate(0, 0x200), game.node("NiNode"));
        unsafe { self.method(|e| &e.view.draw)(view, game.camera.as_ptr(), &mut scene) };
        game.sky.set(sky);
        self.blended.replace(blended);
        self.run_at(Moment::BeforeFinish, Self::draw_nested_view);
    }

    /// Adds a frame of this length to the game's clock and updates the root object. Returns the frame length, the
    /// total time and the global time that the update saw.
    pub fn update_objects(&self, frame_length: f32) -> [f32; 3] {
        let (client, layout) = (self.game.client, &self.game.engine.client);
        let total_time = layout.total_time.get(client) + f64::from(frame_length);
        layout.frame_length.set(client, frame_length);
        layout.total_time.set(client, total_time);
        let root_object = layout.root_object.get(client);
        unsafe { self.method(|e| &e.object.update)(root_object, null_mut()) };
        self.seen_times.get()
    }

    /// Draws the world and an interface that hides a part of it. The action is the color of the interface.
    pub fn draw_frame(&self, action: Action) {
        let (game, device) = (self.game, &self.test_device.device);
        self.drawn_mesh_count.set(0);
        self.test_device.clear();
        let interface = D3DRECT {
            x1: 0,
            y1: 0,
            x2: 24,
            y2: 40,
        };
        unsafe {
            device.BeginScene().unwrap();
            self.method(|e| &e.view.draw)(game.view, game.camera.as_ptr(), game.root.as_ptr());
            let target = D3DCLEAR_TARGET as u32;
            device
                .Clear(1, &interface, target, action as u32, 1., 0)
                .unwrap();
            device.EndScene().unwrap();
            let window = HWND::default();
            device.Present(null(), null(), window, null()).unwrap();
            self.method(|e| &e.client.limit_frame_rate)(game.client);
        }
    }

    fn current() -> &'static Self {
        ENGINE.get().unwrap()
    }

    /// Returns what the class's vtable holds now, so a call goes through our hooks like one of the game.
    fn method<T, F: Copy, const N: usize>(
        &self,
        select: impl FnOnce(&Engine) -> &Method<T, F, N>,
    ) -> F {
        let method = select(self.game.engine.get());
        method.slot.get(method.vtables[0].address()).unwrap()
    }

    unsafe extern "system-unwind" fn update(_: *mut ClientObject, _: *mut Timer) {
        let this = Self::current();
        let (client, layout) = (this.game.client, &this.game.engine.client);
        let frame_length = layout.frame_length.get(client);
        let total_time = layout.total_time.get(client) as f32;
        let global_time = unsafe { layout.global_time.address().read() };
        this.seen_times.set([frame_length, total_time, global_time]);
    }

    unsafe extern "system-unwind" fn limit_frame_rate(_: *mut Client) {
        thread::sleep(Duration::from_millis(1));
    }

    unsafe extern "system-unwind" fn draw_view(
        _: *mut View,
        camera: *mut *mut Camera,
        scene: *mut *mut Node,
    ) -> u8 {
        let this = Self::current();
        let (camera, scene) = unsafe { (*camera, *scene) };
        this.set_camera(camera).unwrap();
        let world = this.draws_world.get().then_some(scene);
        for root in this.game.sky.get().into_iter().chain(world) {
            let reach_in_world = |moment| {
                if root == scene {
                    this.reach(moment);
                }
            };
            unsafe {
                reach_in_world(Moment::BeforeCull);
                this.method(|e| &e.view.cull)(null_mut(), camera, root, null_mut());
                this.draw_opaque();
                reach_in_world(Moment::BeforeFinish);
                this.method(|e| &e.accumulator.finish)(this.accumulator);
            }
        }
        1
    }

    /// Runs the interruption of [`Self::run_at`] if this is its moment.
    fn reach(&self, moment: Moment) {
        if let Some((at, interrupt)) = self.interruption.get()
            && at == moment
        {
            self.interruption.set(None);
            interrupt(self);
        }
    }

    unsafe extern "system-unwind" fn cull(
        _: *mut Culler,
        _: *mut Camera,
        root: *mut Node,
        _: *mut VisibleArray,
    ) {
        let (this, mut nodes) = (Self::current(), Self::current().game.subtree(root));
        let mesh_vtable = this.game.engine.mesh.vtable.address();
        nodes.retain(|node| node.cast::<*mut Vtable<Mesh>>().get() == mesh_vtable);
        let meshes = nodes.into_iter().map(|node| node.cast());
        this.visible.borrow_mut().extend(meshes);
    }

    /// Draws opaque meshes and queues blended ones.
    fn draw_opaque(&self) {
        let is_blended = |mesh: &*mut Mesh| {
            let properties = self.draw_state(*mesh).properties.get();
            properties.alpha.get().is_blended()
        };
        let visible = self.visible.take().into_iter();
        let (blended, opaque): (_, Vec<_>) = visible.partition(is_blended);
        self.blended.replace(blended);
        for mesh in opaque {
            unsafe { self.method(|e| &e.renderer.draw_mesh)(null_mut(), mesh) };
        }
    }

    unsafe extern "system-unwind" fn finish(accumulator: *mut Accumulator) {
        let (this, layout) = (Self::current(), &Self::current().game.engine.accumulator);
        let depth = |mesh: &*mut Mesh| this.world_rows(mesh.cast())[0][3];
        let mut blended = this.blended.take();
        blended.sort_by(|a, b| depth(b).total_cmp(&depth(a)));
        let mut depths: Vec<_> = blended.iter().map(depth).collect();
        layout.sorted_depths.set(accumulator, depths.as_mut_ptr());
        for (index, mesh) in blended.into_iter().enumerate() {
            if index > 0 {
                this.reach(Moment::BetweenBlended);
            }
            layout.sorted_index.set(accumulator, index as u32);
            unsafe { this.method(|e| &e.renderer.draw_mesh)(null_mut(), mesh) };
        }
    }

    unsafe extern "system-unwind" fn draw_mesh(_: *mut Renderer, mesh: *mut Mesh) {
        let this = Self::current();
        this.drawn_mesh_count.update(|count| count + 1);
        this.draw(mesh).unwrap();
    }

    fn draw_state(&self, mesh: *mut Mesh) -> MeshDrawState {
        self.game.engine.mesh.draw_state.get(mesh)
    }

    fn draw(&self, mesh: *mut Mesh) -> Result<()> {
        let device = &self.test_device.device;
        let draw_state = self.draw_state(mesh);
        let properties = draw_state.properties.get();
        let is_blended = properties.alpha.get().is_blended();
        let map = properties.texturing.get().maps.get();
        let texture = map.get().texture.get().data.get().device_texture;
        let material = properties.material.get();
        let [red, green, blue] = material.diffuse;
        let diffuse = [red, green, blue, material.alpha];
        unsafe {
            device.SetRenderState(D3DRS_ALPHABLENDENABLE, is_blended.into())?;
            device.SetRenderState(D3DRS_ZWRITEENABLE, (!is_blended).into())?;
            device.SetTexture(0, IDirect3DBaseTexture9::from_raw_borrowed(&texture))?;
            device.SetPixelShaderConstantF(0, diffuse.as_ptr(), 1)?;
        }
        let skin = draw_state.modifiers[0].cast::<SkinningModifier>();
        if skin.is_null() {
            unsafe { device.SetVertexShader(&self.rigid)? };
            return self.draw_quad(mesh.cast(), WORLD_REGISTER, 4);
        }
        unsafe { device.SetVertexShader(&self.skinned)? };
        (0..draw_state.submesh_count.into()).try_for_each(|submesh| {
            let bone = skin.get().bones.wrapping_add(submesh).get();
            self.draw_quad(bone, BONES_REGISTER, 3)
        })
    }

    fn draw_quad(&self, node: *mut Node, first: u32, registers: u32) -> Result<()> {
        let (matrix, device) = (self.world_rows(node), &self.test_device.device);
        unsafe {
            device.SetVertexShaderConstantF(first, matrix.as_flattened().as_ptr(), registers)?;
            device.DrawIndexedPrimitive(D3DPT_TRIANGLELIST, 0, 0, 4, 0, 2)
        }
    }

    fn world_rows(&self, node: *mut Node) -> [[f32; 4]; 4] {
        self.game.walk()[&node].world.transpose().to_cols_array_2d()
    }

    fn set_camera(&self, camera: *mut Camera) -> Result<()> {
        let layout = self.game.engine.get();
        let [x, y, z] = layout.node.world.get(camera.cast()).translation;
        let far = layout.camera.frustum.get(camera).far;
        let rows = [
            [0., 0., 1., -z],
            [0., 1., 0., -y],
            [1. / far, 0., 0., -x / far],
            [0., 0., 0., 1.],
        ];
        let (device, rows) = (&self.test_device.device, rows.as_flattened().as_ptr());
        unsafe { device.SetVertexShaderConstantF(VIEW_PROJECTION_REGISTER, rows, 4) }
    }
}
