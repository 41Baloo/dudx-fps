use super::{
    FieldAccess, StructAccess, TestGame,
    shaders::{FILE_VERTEX_SHADER, GENERATED_VERTEX_SHADER, PIXEL_SHADER},
};
use p101_engine::abi::{ExtraData, Node, mesh::*};
use std::{
    ffi::c_void,
    ptr::{dangling_mut, null_mut},
};
use zerocopy::IntoBytes;

/// A mesh with everything that its draw depends on.
#[derive(Clone, Copy)]
pub struct TestMesh {
    pub node: *mut Node,
    pub draw_state: *mut MeshDrawState,
    pub instance: *mut MaterialInstance,
    pub shader: *mut Shader,
    pub pass: *mut Pass,
    pub stage: *mut D3dTextureStage,
    pub map: *mut TextureMap,
    pub texture_transform: *mut TextureTransform,
    pub properties: *mut PropertyState,
    pub vertices: *mut DataStream,
    pub indices: *mut DataStream,
    /// Null without a skin.
    pub modifier: *mut SkinningModifier,
    /// Null without a skin.
    pub palette: *mut DataStream,
    pub sort_key: *mut ExtraData,
    /// Present only for a shader loaded from a file.
    pub file_inputs: Option<FileShaderInputs>,
}

impl TestMesh {
    pub fn texture(&self) -> *mut Texture {
        self.map.get().texture
    }

    pub fn set_alpha(&self, alpha: f32) {
        let material = self.properties.get().material;
        material.edit(|material| material.alpha = alpha);
    }

    /// Takes the transform off the texture, which is what has a new mesh read in every frame.
    pub fn remove_texture_transform(&self) {
        self.map.edit(|map| map.transform = null_mut());
    }

    /// Clears the system copies of the buffers that are written once, as the game does after it has
    /// uploaded them.
    pub fn free_static_copies(&self) {
        for stream in [self.vertices, self.indices] {
            if stream.get().access == TestGame::STATIC_ACCESS {
                stream.edit(|stream| stream.system_copy = null_mut());
            }
        }
    }

    /// Sets whether the game has picked the shader, as it does when it first draws the mesh.
    pub fn set_shader_picked(&self, is_picked: bool) {
        let state = if is_picked { 2 } else { 1 };
        self.instance.edit(|instance| instance.state = state);
    }
}

/// The attribute `Inner_Opacity` of a mesh whose shader comes from a file, and the time that this
/// shader reads.
#[derive(Clone, Copy)]
pub struct FileShaderInputs {
    pub opacity_entry: *mut ConstantEntry,
    pub opacity: *mut ExtraData,
    /// The time of the client, or the age of a particle.
    pub time: *mut f32,
}

impl TestGame {
    const INDICES: [u16; 9] = [0, 1, 2, 2, 1, 3, 3, 4, 5];
    const PALETTE: [u16; 5] = [0, 1, 1, 0, 2];
    pub const AMBIENT_LIGHT: u8 = 0;
    pub const POINT_LIGHT: u8 = 2;
    pub const DIRECTIONAL_LIGHT: u8 = 3;
    /// The default of `Warp_Amount`, which no mesh sets.
    pub const WARP: f32 = 0.1;

    pub fn program(code: &[u8]) -> *mut Program {
        Self::zeroed(|program: &mut Program| {
            program.code = Self::leak_array(code);
            program.code_bytes = code.len() as u32;
        })
    }

    pub fn material(diffuse: [f32; 3], alpha: f32) -> *mut MaterialProperty {
        let vtable = Self::vtable("NiMaterialProperty");
        Self::object(vtable, |material: &mut MaterialProperty| {
            material.ambient = [0.1, 0.2, 0.3];
            material.diffuse = diffuse;
            material.specular = [0.2, 0.3, 0.4];
            material.emissive = [0.3, 0.4, 0.5];
            material.power = 8.;
            material.alpha = alpha;
        })
    }

    pub fn states(state: u32, value: u32) -> *mut StateGroup {
        let entry = Self::zeroed(|entry: &mut StateEntry| {
            entry.state = state;
            entry.value = value;
        });
        Self::zeroed(|group: &mut StateGroup| group.states = entry)
    }

    pub fn effects(lights: &[*mut Light]) -> *mut EffectState {
        let first = lights.iter().rfold(null_mut(), |next, &light| {
            Self::zeroed(|link: &mut EffectLink| {
                link.next = next;
                link.light = light;
            })
        });
        Self::zeroed(|effects: &mut EffectState| effects.lights = first)
    }

    pub fn light(&self, kind: u8) -> *mut Light {
        let light: *mut Light = Self::allocate(0, Self::NODE_BYTES);
        light.edit(|light| {
            light.is_on = 1;
            light.kind = kind;
            light.dimmer = 0.5;
            light.ambient = [0.25, 0.5, 1.0];
            light.diffuse = [0.9, 0.8, 0.7];
            light.specular = [0.6, 0.4, 0.2];
            light.position = [1.0, 2.0, 3.0];
        });
        let vector = &self.engine.shading.light_attenuation_or_direction;
        vector.set(light, [0.0, 0.6, -0.8]);
        light
    }

    pub fn texture() -> *mut Texture {
        let data: *mut TextureData = Self::zeroed(|_: &mut SourceTextureData| {}).cast();
        data.edit(|data| {
            data.levels = 1;
            data.flags = 1;
        });
        let texture = Self::zeroed(|texture: &mut SourceTexture| {
            texture.pixels = Self::zeroed(|_| {});
        });
        let texture: *mut Texture = texture.cast();
        texture.edit(|texture| texture.data = data);
        Self::replace_device_texture(texture);
        texture
    }

    /// Returns the address of the texture on the device, or 0 for a null texture.
    pub fn device_texture(texture: *mut Texture) -> u64 {
        if texture.is_null() {
            return 0;
        }
        texture.get().data.get().device_texture.addr() as u64
    }

    /// Gives the texture a new address on the device, which nobody can read.
    pub fn replace_device_texture(texture: *mut Texture) {
        let data = texture.get().data;
        let address = Self::allocate::<c_void>(0, 1).map_addr(|it| it | 1 << 63);
        data.edit(|data| data.device_texture = address);
    }

    /// Makes properties without textures.
    pub fn properties() -> *mut PropertyState {
        const BLENDED: u16 = 1 | 6 << 1 | 7 << 5;
        const TESTED: u16 = 1 << 9 | 4 << 10;
        const COUNTERCLOCKWISE_CULLED: u16 = 2 << 10;
        const DEPTH_TESTED_AND_WRITTEN: u16 = 3 | 3 << 2;
        let flags = |flags| Self::zeroed(|property: &mut PropertyFlags| property.flags = flags);
        Self::zeroed(|properties: &mut PropertyState| {
            properties.alpha = Self::zeroed(|alpha: &mut AlphaProperty| {
                alpha.flags = BLENDED | TESTED;
                alpha.reference = 77;
            });
            properties.fog = Self::zeroed(|fog: &mut FogProperty| {
                fog.flags = 1;
                fog.depth = 0.25;
                fog.color = [0.1, 0.2, 0.3];
            });
            properties.stencil = Self::zeroed(|stencil: &mut StencilProperty| {
                stencil.flags = COUNTERCLOCKWISE_CULLED;
            });
            properties.depth = Self::zeroed(|depth: &mut DepthProperty| {
                depth.flags = DEPTH_TESTED_AND_WRITTEN;
            });
            properties.material = Self::material([0.5, 0.6, 0.7], 0.75);
            properties.shade = flags(1);
            properties.wireframe = flags(0);
        })
    }

    /// Makes a texturing property that has only a base map.
    pub fn texturing(base_map: *mut TextureMap) -> *mut TexturingProperty {
        let vtable = Self::vtable("NiTexturingProperty");
        Self::object(vtable, |texturing: &mut TexturingProperty| {
            let mut maps = [null_mut(); 9];
            maps[0] = base_map;
            texturing.map_count = maps.len() as u16;
            texturing.maps = Self::leak_array(&maps);
        })
    }

    /// Gives the property a controller, so that its meshes are read in every frame.
    pub fn animate_property<T>(&self, property: *mut T) {
        let controller = &self.engine.node.property_controller;
        controller.set(property.cast(), dangling_mut());
    }

    pub fn mesh(&self) -> TestMesh {
        self.mesh_with_access(Self::STATIC_ACCESS)
    }

    /// Makes a mesh whose shader was loaded from a file.
    pub fn mesh_with_file_shader(&self) -> TestMesh {
        self.with_file_shader(self.mesh())
    }

    /// Makes a mesh of two submeshes, whose vertices have these access flags and whose shader the engine
    /// has generated. Its texture has a transform, so that its inputs are read in every frame.
    pub fn mesh_with_access(&self, access: u8) -> TestMesh {
        let engine = self.engine;
        let texture = Self::texture();
        let transform = Self::zeroed(|transform: &mut TextureTransform| {
            transform.rows = [[1., 0., 0.], [0., 1., 0.]];
            transform.scale = [1.; 2];
        });
        let map = Self::zeroed(|map: &mut TextureMap| {
            map.flags = 6 << 8 | 1 << 12 | 1;
            map.anisotropy = 4;
            map.texture = texture;
            map.transform = transform;
        });
        let properties = Self::properties();
        properties.edit(|properties| properties.texturing = Self::texturing(map));

        let samplers = Self::zeroed(|group: &mut SamplerGroup| group.is_set = [1; 14]);
        let stage = Self::zeroed(|stage: &mut D3dTextureStage| {
            stage.map_selector = 0x1020_0000;
            stage.samplers = samplers;
        });
        let empty_stage = Self::zeroed(|stage: &mut D3dTextureStage| {
            stage.number = 1;
            stage.samplers = samplers;
        });
        let pass = Self::zeroed(|pass: &mut Pass| {
            pass.consecutive_stages = 2;
            pass.stage_count = 2;
            pass.stages = Self::leak_array(&[stage, empty_stage]);
            pass.vertex_program = Self::program(&GENERATED_VERTEX_SHADER);
            pass.pixel_program = Self::program(&PIXEL_SHADER);
        });
        let vtable = Self::vtable("NiDX9FragmentShader");
        let shader = Self::object(vtable, |shader: &mut Shader| {
            shader.applies_properties = 1;
            shader.pass_count = 1;
            shader.passes = Self::leak_array(&[pass]);
        });
        let renderer = engine.renderer.instance.address().get();
        let instance = Self::zeroed(|instance: &mut MaterialInstance| {
            instance.material = engine.renderer.default_material.get(renderer);
            instance.shader = shader;
            instance.state = 2;
        });
        let other = Self::zeroed(|other: &mut MaterialInstance| other.material = dangling_mut());
        let instances = Self::leak_array(&[other.get(), instance.get()]);

        let (node, layout) = (self.node("NiMesh"), &engine.mesh);
        layout.local_bound.set(node.cast(), Self::EVERYWHERE);
        let draw_state = layout.draw_state.address_in(node.cast()).unwrap();
        draw_state.edit(|state| {
            state.properties = properties;
            state.effects = Self::effects(&[]);
            state.material_instances = instances;
            state.material_instance_count = 2;
            state.active_material_instance = u32::MAX;
            state.submesh_count = 2;
        });
        let regions = [[0, 4], [4, 2]];
        let sort_key = self.extra_data(Self::SORT_KEY_NAME, &engine.extra_data.integer, 0);
        let mesh = TestMesh {
            node,
            draw_state,
            instance: instances.wrapping_add(1),
            shader,
            pass,
            stage,
            map,
            texture_transform: transform,
            properties,
            vertices: self.vertex_stream(access, &Self::vertex_bytes(1), &regions),
            indices: self.index_stream(&Self::INDICES, &[[0, 6], [6, 3]]),
            modifier: null_mut(),
            palette: null_mut(),
            sort_key,
            file_inputs: None,
        };
        self.set_mesh_streams(&mesh);
        self.set_extra_data(node, &[sort_key]);
        mesh
    }

    /// Gives the mesh a shader from a file, which brings constants, the culling and most sampler states.
    /// The mesh has a value for one of the two attributes.
    pub fn with_file_shader(&self, mut mesh: TestMesh) -> TestMesh {
        const ENGINE: u32 = 2;
        const ATTRIBUTE: u32 = 3;
        const FLOAT: u32 = 4;
        const CULLING: u32 = 22;
        let [address_u, address_v, magnify, minify, mip] = [0, 1, 4, 5, 6];
        let entry = |name, source: u32, default: f32| {
            Self::zeroed(|entry: &mut ConstantEntry| {
                entry.name = self.intern(name);
                entry.flags = source << 28 | FLOAT;
                entry.default = Self::leak_array(&[default]);
            })
        };
        let opacity = entry("Inner_Opacity", ATTRIBUTE, 1.);
        let entries = [
            entry("curTime", ENGINE, 0.),
            null_mut(),
            entry("Warp_Amount", ATTRIBUTE, Self::WARP),
            opacity,
        ];
        let constants = Self::zeroed(|constants: &mut ConstantMap| {
            constants.entries = Self::leak_array(&entries);
            constants.entry_count = entries.len() as u16;
        });
        mesh.pass.edit(|pass| {
            pass.vertex_program = Self::program(&FILE_VERTEX_SHADER);
            pass.pixel_constants = constants;
            pass.vertex_constants = constants;
        });
        mesh.shader
            .cast::<usize>()
            .set(Self::vtable("NiBinaryShader"));
        let culling = Self::states(CULLING, 2);
        mesh.shader.edit(|shader| shader.states = culling);
        mesh.stage.get().samplers.edit(|samplers| {
            samplers.values[address_u] = 1;
            samplers.values[address_v] = 3;
            samplers.values[magnify] = 2;
            samplers.values[minify] = 1;
            samplers.is_from_map[mip] = 1;
        });
        let layout = &self.engine.extra_data.float;
        let extra = self.extra_data("Inner_Opacity", layout, 0.4);
        let other = self.extra_data("Other", layout, 7.);
        self.set_extra_data(mesh.node, &[mesh.sort_key, other, extra]);
        mesh.file_inputs = Some(FileShaderInputs {
            opacity_entry: opacity,
            opacity: extra,
            time: self.engine.client.global_time.address(),
        });
        mesh
    }

    pub fn skin(&self, mesh: &mut TestMesh, parent: *mut Node, bones: [*mut Node; 3]) {
        let translated = |x| [1., 0., 0., 0., 1., 0., 0., 0., 1., x, 0., 0., 1.];
        let vtable = Self::vtable("NiSkinningMeshModifier");
        mesh.modifier = Self::object(vtable, |modifier: &mut SkinningModifier| {
            modifier.flags = 2;
            modifier.bone_count = bones.len() as u32;
            modifier.root_parent = parent;
            modifier.root_parent_to_skin = translated(9.);
            modifier.bones = Self::leak_array(&bones);
            modifier.skin_to_bone = Self::leak_array(&[1., 2., 3.].map(translated));
            modifier.bone_bounds = Self::leak_array(&[[1.0, 2.0, 3.0, 1e9]; 3]);
        });
        mesh.shader.edit(|shader| shader.takes_bones_as_colors = 1);
        mesh.draw_state.edit(|state| {
            state.modifiers[0] = mesh.modifier.cast();
            state.modifier_count = 1;
            state.enabled_modifiers = 1;
        });
        let regions = [[0, 2], [2, 3]];
        let palette = Self::PALETTE.as_bytes();
        mesh.palette = self.stream(Self::PALETTE_BUFFER, 1, palette, 2, &regions, &[]);
        self.set_mesh_streams(mesh);
    }
}
