use super::*;
use p101_engine::{FieldOffset, abi::ExtraData};
use p101_hooks::testing::compile_shader;
use std::{ffi::c_void, sync::LazyLock};
use zerocopy::IntoBytes;

/// Its registers are those of [`Fixture::game_registers`](super::Fixture).
static VERTEX_SHADER: LazyLock<Vec<u8>> = LazyLock::new(|| {
    let text = "
        float4 g_MaterialDiffuse : register(c0);
        float4 g_AmbientLight : register(c1);
        float4 g_DirDiffuse0 : register(c2);
        float4 g_DirWorldDirection0 : register(c3);
        float4 g_PointDiffuse0 : register(c4);
        float4 g_PointWorldPosition0 : register(c5);
        float4 g_PointAttenuation0 : register(c6);
        float4 g_EyePos : register(c7);
        float4 g_FogNearFar : register(c8);
        float4 g_DirSpecular0 : register(c9);
        float4x2 UVSet0_TexTransform : register(c10);
        float curTime : register(c12);
        float Warp_Amount : register(c13);
        float Inner_Opacity : register(c14);
        float4 main(float4 at : POSITION) : POSITION {
            float4 sum = g_MaterialDiffuse + g_AmbientLight + g_DirDiffuse0 + g_DirWorldDirection0
                + g_PointDiffuse0 + g_PointWorldPosition0 + g_PointAttenuation0 + g_EyePos
                + g_FogNearFar + g_DirSpecular0 + curTime + Warp_Amount + Inner_Opacity;
            return sum + mul(at, UVSet0_TexTransform).xyxy;
        }";
    compile_shader(text, "main", "vs_2_0")
});

static PIXEL_SHADER: LazyLock<Vec<u8>> = LazyLock::new(|| {
    let text = "float4 main() : COLOR { return 1; }";
    compile_shader(text, "main", "ps_2_0")
});

#[derive(Clone, Copy)]
pub struct TestMesh {
    pub node: *mut Node,
    pub draw_state: *mut MeshDrawState,
    pub instance: *mut MaterialInstance,
    pub map: *mut TextureMap,
    pub properties: *mut PropertyState,
    pub vertices: *mut DataStream,
    pub indices: *mut DataStream,
    /// Null without a skin, like the palette.
    pub modifier: *mut SkinningModifier,
    pub palette: *mut DataStream,
    pub sort_key: *mut ExtraData,
    pub opacity: *mut ExtraData,
    /// The time of the client, or the age of a particle.
    pub time: *mut f32,
}

/// A buffer, the region of it that each submesh uses, and the name and index of each element.
type StreamBinding<'a> = (*mut DataStream, &'a [u16], &'a [(&'a str, u32)]);

impl TestGame {
    pub const AMBIENT_LIGHT: u8 = 0;
    pub const POINT_LIGHT: u8 = 2;
    pub const DIRECTIONAL_LIGHT: u8 = 3;
    /// The default of `Warp_Amount`, which no mesh sets.
    pub const WARP: f32 = 0.1;
    /// The access flags of a buffer that the game writes once.
    pub const STATIC_ACCESS: u8 = 0x12;
    /// The access flags of a buffer that the game writes again and again.
    pub const DYNAMIC_ACCESS: u8 = 0x10;
    const INDEX_BUFFER: u32 = 0;
    const VERTEX_BUFFER: u32 = 1;
    const PALETTE_BUFFER: u32 = 3;
    const SORT_KEY_NAME: &str = "A";

    pub fn mesh(&self, access: u8) -> TestMesh {
        const FLOAT2: u32 = 0x2_0436;
        const FLOAT3: u32 = 0x3_0437;
        const UBYTE4: u32 = 0x4_0108;
        const ELEMENTS: [[u32; 2]; 3] = [[0, FLOAT3], [12, UBYTE4], [16, FLOAT2]];
        const INDICES: [u16; 9] = [0, 1, 2, 2, 1, 3, 3, 4, 5];
        let engine = self.engine;
        let transform = Self::record(|transform: &mut TextureTransform| {
            transform.rows = [[1., 0., 0.], [0., 1., 0.]];
            transform.scale = [1.; 2];
        });
        let map = Self::record(|map: &mut TextureMap| {
            map.flags = 6 << 8 | 1 << 12 | 1;
            map.texture = Self::texture();
            map.transform = transform;
        });
        let properties = Self::properties();
        properties.edit(|properties| properties.texturing = Self::texturing(map));
        let instance = Self::record(|instance: &mut MaterialInstance| {
            let renderer = engine.renderer.instance.address().get();
            instance.material = engine.renderer.default_material.get(renderer);
            instance.shader = self.shader.get();
            instance.state = 2;
        });

        let (node, layout) = (self.node("NiMesh"), &engine.mesh);
        layout.local_bound.set(node.cast(), [0., 0., 0., 1e9]);
        let draw_state = layout.draw_state.address_in(node.cast()).unwrap();
        draw_state.edit(|state| {
            state.properties = properties;
            state.effects = Self::effects(&[]);
            state.material_instances = instance;
            state.material_instance_count = 1;
            state.active_material_instance = u32::MAX;
            state.submesh_count = 2;
        });
        let sort_key = self.extra_data(Self::SORT_KEY_NAME, &engine.extra_data.integer, 0);
        let opacity = self.extra_data("Inner_Opacity", &engine.extra_data.float, 0.4);
        self.set_extra_data(node, &[sort_key, opacity]);
        let vertices = Self::vertex_bytes(1);
        let (vertices, indices) = (
            self.stream(
                (Self::VERTEX_BUFFER, access),
                (&vertices, 24),
                [[0, 4], [4, 2]],
                &ELEMENTS,
            ),
            self.stream(
                (Self::INDEX_BUFFER, Self::STATIC_ACCESS),
                (INDICES.as_bytes(), 2),
                [[0, 6], [6, 3]],
                &[],
            ),
        );
        let mesh = TestMesh {
            node,
            draw_state,
            instance,
            map,
            properties,
            vertices,
            indices,
            modifier: null_mut(),
            palette: null_mut(),
            sort_key,
            opacity,
            time: engine.client.global_time.address(),
        };
        self.bind_streams(&mesh);
        mesh
    }

    pub fn new_shader(&self) -> *mut Shader {
        const ENGINE: u32 = 2;
        const ATTRIBUTE: u32 = 3;
        const FLOAT: u32 = 4;
        let entry = |name, source: u32, default: f32| {
            Self::record(|entry: &mut ConstantEntry| {
                entry.name = self.intern(name);
                entry.flags = source << 28 | FLOAT;
                entry.default = Self::leak_array(&[default]);
            })
        };
        let entries = [
            entry("curTime", ENGINE, 0.),
            null_mut(),
            entry("Warp_Amount", ATTRIBUTE, Self::WARP),
            entry("Inner_Opacity", ATTRIBUTE, 1.),
        ];
        let constants = Self::record(|constants: &mut ConstantMap| {
            constants.entries = Self::leak_array(&entries);
            constants.entry_count = entries.len() as u16;
        });
        let stage = Self::record(|stage: &mut D3dTextureStage| {
            stage.map_selector = 0x1020_0000;
            stage.samplers = Self::record(|samplers: &mut SamplerGroup| {
                samplers.is_from_map = [1; 14];
            });
        });
        let program = |code: &[u8]| {
            Self::record(|program: &mut Program| {
                program.code = Self::leak_array(code);
                program.code_bytes = code.len() as u32;
            })
        };
        let pass = Self::record(|pass: &mut Pass| {
            pass.consecutive_stages = 1;
            pass.stage_count = 1;
            pass.stages = Self::leak_array(&[stage]);
            pass.vertex_program = program(&VERTEX_SHADER);
            pass.pixel_program = program(&PIXEL_SHADER);
            pass.pixel_constants = constants;
            pass.vertex_constants = constants;
        });
        Self::object(Self::vtable("NiBinaryShader"), |shader: &mut Shader| {
            shader.applies_properties = 1;
            shader.takes_bones_as_colors = 1;
            shader.pass_count = 1;
            shader.passes = Self::leak_array(&[pass]);
        })
    }

    pub fn material(diffuse: [f32; 3], alpha: f32) -> *mut MaterialProperty {
        let vtable = Self::vtable("NiMaterialProperty");
        Self::object(vtable, |material: &mut MaterialProperty| {
            material.diffuse = diffuse;
            material.alpha = alpha;
        })
    }

    pub fn properties() -> *mut PropertyState {
        const BLENDED: u16 = 1 | 6 << 1 | 7 << 5;
        const DEPTH_TESTED_AND_WRITTEN: u16 = 3 | 3 << 2;
        let flags = |flags| Self::record(|property: &mut PropertyFlags| property.flags = flags);
        Self::record(|properties: &mut PropertyState| {
            properties.alpha = Self::record(|alpha: &mut AlphaProperty| alpha.flags = BLENDED);
            properties.fog = Self::record(|fog: &mut FogProperty| {
                fog.flags = 1;
                fog.depth = 0.25;
            });
            properties.stencil = Self::record(|_| ());
            properties.depth = Self::record(|depth: &mut DepthProperty| {
                depth.flags = DEPTH_TESTED_AND_WRITTEN;
            });
            properties.material = Self::material([0.5, 0.6, 0.7], 1.);
            properties.shade = flags(1);
            properties.wireframe = flags(0);
        })
    }

    pub fn texturing(base_map: *mut TextureMap) -> *mut TexturingProperty {
        let vtable = Self::vtable("NiTexturingProperty");
        Self::object(vtable, |texturing: &mut TexturingProperty| {
            texturing.map_count = 1;
            texturing.maps = Self::leak_array(&[base_map]);
        })
    }

    fn texture() -> *mut Texture {
        let data: *mut TextureData = Self::record(|_: &mut SourceTextureData| {}).cast();
        data.edit(|data| {
            data.levels = 1;
            data.flags = 1;
        });
        let texture = Self::record(|texture: &mut SourceTexture| {
            texture.pixels = Self::record(|_| {});
        });
        let texture: *mut Texture = texture.cast();
        texture.edit(|texture| texture.data = data);
        Self::replace_device_texture(texture);
        texture
    }

    /// Gives the texture a new address on the device, which nobody can read.
    pub fn replace_device_texture(texture: *mut Texture) {
        let address = new_object::<c_void>(0, 8).map_addr(|it| it | 1 << 63);
        (texture.get().data).edit(|data| data.device_texture = address);
    }

    pub fn light(&self, kind: u8) -> *mut Light {
        let light: *mut Light = new_object(0, Self::NODE_BYTES);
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

    pub fn effects(lights: &[*mut Light]) -> *mut EffectState {
        let first = lights.iter().rfold(null_mut(), |next, &light| {
            Self::record(|link: &mut EffectLink| {
                link.next = next;
                link.light = light;
            })
        });
        Self::record(|effects: &mut EffectState| effects.lights = first)
    }

    pub fn skin(&self, mesh: &mut TestMesh, parent: *mut Node, bones: [*mut Node; 3]) {
        const PALETTE: [u16; 5] = [0, 1, 1, 0, 2];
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
        mesh.draw_state.edit(|state| {
            state.modifiers[0] = mesh.modifier.cast();
            state.modifier_count = 1;
            state.enabled_modifiers = 1;
        });
        mesh.palette = self.stream(
            (Self::PALETTE_BUFFER, 1),
            (PALETTE.as_bytes(), 2),
            [[0, 2], [2, 3]],
            &[],
        );
        self.bind_streams(mesh);
    }

    pub fn vertex_bytes(first_byte: u8) -> Vec<u8> {
        let byte = |index| match index % 24 {
            12..16 => index % 2,
            _ => first_byte.wrapping_add(index),
        };
        (0..24 * 6).map(byte).collect()
    }

    /// Makes a buffer. A region is a start and a count, an element an offset and a format.
    fn stream(
        &self,
        (kind, access): (u32, u8),
        (bytes, stride): (&[u8], u32),
        regions: [[u32; 2]; 2],
        elements: &[[u32; 2]],
    ) -> *mut DataStream {
        let streams = &self.engine.data_stream;
        let unlock = match kind {
            Self::PALETTE_BUFFER => &streams.unlock_counted,
            _ if access == Self::STATIC_ACCESS => &streams.unlock_static,
            _ => &streams.unlock_mutable,
        };
        let stream = Self::object(unlock.vtable().addr(), |stream: &mut DataStream| {
            stream.kind = kind;
            stream.access = access;
            stream.stride = stride;
            stream.size = bytes.len() as u32;
            stream.regions = Self::leak_array(&regions).cast();
            stream.element_count = elements.len() as u32;
            stream.elements = Self::leak_array(elements).cast();
        });
        self.rewrite(stream, bytes);
        stream
    }

    /// The first submesh uses the second region of the indices, and the other way round.
    fn bind_streams(&self, mesh: &TestMesh) {
        const VERTEX: [(&str, u32); 3] = [("POSITION", 0), ("BLENDINDICES", 0), ("TEXCOORD", 1)];
        let mut streams: Vec<StreamBinding<'_>> = vec![
            (mesh.vertices, &[0, 1], &VERTEX),
            (mesh.palette, &[0, 1], &[("BONE_PALETTE", 0)]),
            (mesh.indices, &[1, 0], &[]),
        ];
        streams.retain(|(stream, ..)| !stream.is_null());
        let references = streams.iter().map(|&(stream, regions, names)| {
            let semantics = names.iter().map(|&(name, index)| {
                let semantic = Self::record(|semantic: &mut Semantic| {
                    semantic.name = self.intern(name);
                    semantic.index = index;
                });
                semantic.get()
            });
            Self::record(|reference: &mut StreamReference| {
                reference.stream = stream;
                reference.region_indices = Self::leak_array(regions);
                reference.semantics = Self::leak_array(&semantics.collect::<Vec<_>>());
            })
        });
        mesh.draw_state.edit(|state| {
            state.stream_count = streams.len() as u32;
            state.streams = Self::leak_array(&references.collect::<Vec<_>>());
        });
    }

    /// Writes new bytes, as many as before, and unlocks the buffer, as the game does. The buffer gets
    /// new memory only if its system copy was freed.
    pub fn rewrite(&self, stream: *mut DataStream, bytes: &[u8]) {
        const WRITE_LOCK: u8 = 1 << 1;
        let copy = stream.get().system_copy;
        if copy.is_null() {
            stream.edit(|stream| stream.system_copy = Self::leak_array(bytes));
        } else {
            unsafe { copy.copy_from(bytes.as_ptr(), bytes.len()) };
        }
        let unlock = Self::method_of(&self.engine.data_stream.unlock_mutable, stream);
        unsafe { unlock(stream, WRITE_LOCK) };
        let mut written_bytes = self.written_bytes.borrow_mut();
        written_bytes.insert(stream, bytes.to_vec());
    }

    pub fn delete_buffers(&self, mesh: &TestMesh) {
        for stream in [mesh.vertices, mesh.indices] {
            let delete = Self::method_of(&self.engine.data_stream.delete, stream);
            unsafe { delete(stream) };
        }
    }

    fn extra_data<T>(
        &self,
        name: &str,
        field: &FieldOffset<ExtraData, T>,
        value: T,
    ) -> *mut ExtraData {
        let extra = new_object(0, 0x20);
        self.engine.extra_data.name.set(extra, self.intern(name));
        field.set(extra, value);
        extra
    }

    fn set_extra_data(&self, node: *mut Node, extra_data: &[*mut ExtraData]) {
        let layout = &self.engine.node;
        layout.extra_data.set(node, Self::leak_array(extra_data));
        layout.extra_count.set(node, extra_data.len() as u16);
    }

    fn is_sorted(mesh: &TestMesh) -> bool {
        let properties = mesh.properties.get();
        properties.alpha.get().flags & 1 != 0 || properties.material.get().alpha < 1.
    }

    /// Gives a sorted mesh its rank as the game does before it first draws the mesh, and lowers the
    /// rank of one that has become see-through.
    pub fn assign_rank(&self, mesh: &TestMesh) {
        let layout = &self.engine.extra_data;
        let (name, sort_key) = (&layout.name, &layout.integer);
        if Self::is_sorted(mesh) && self.rank(mesh).is_none() {
            let depth_write = mesh.properties.get().depth.get().flags >> 1 & 1;
            name.set(mesh.sort_key, self.intern(Self::SORT_KEY_NAME));
            sort_key.set(mesh.sort_key, u32::from(depth_write) << 24);
        }
        if self.rank(mesh) == Some(0) {
            sort_key.set(mesh.sort_key, sort_key.get(mesh.sort_key) & 0xff_ffff);
        }
    }

    /// Removes the rank, as the game does when it writes new sort settings to the mesh.
    pub fn remove_rank(&self, mesh: &TestMesh) {
        let name = &self.engine.extra_data.name;
        name.set(mesh.sort_key, self.intern("Other"));
    }

    pub fn rank(&self, mesh: &TestMesh) -> Option<i8> {
        let layout = &self.engine.extra_data;
        let is_see_through = mesh.properties.get().material.get().alpha < 1.;
        let rank = (layout.integer.get(mesh.sort_key) >> 24) as i8;
        let has_rank = layout.name.get(mesh.sort_key) == self.intern(Self::SORT_KEY_NAME);
        (has_rank && Self::is_sorted(mesh)).then_some(match rank {
            1 if is_see_through => 0,
            rank => rank,
        })
    }

    /// A particle shares the texture map with its master, and the lights and most properties with the system.
    pub fn copy_mesh(&self, original: &TestMesh, system: MeshDrawState) -> TestMesh {
        let node: *mut [u8; Self::NODE_BYTES] = original.node.cast();
        let node: *mut Node = Self::copy(node).cast();
        self.engine.node.parent.set(node, null_mut());
        let properties = Self::copy(system.properties);
        properties.edit(|properties| {
            properties.material = Self::copy(original.properties.get().material);
            properties.texturing = Self::texturing(original.map);
        });
        let instance = Self::copy(original.instance);
        let draw_state = self.engine.mesh.draw_state.address_in(node.cast());
        let draw_state = draw_state.unwrap();
        draw_state.edit(|state| {
            state.material_instances = instance;
            state.properties = properties;
            state.effects = system.effects;
        });
        let sort_key = self.extra_data("Other", &self.engine.extra_data.integer, 0);
        self.set_extra_data(node, &[sort_key, original.opacity]);
        let mesh = TestMesh {
            node,
            draw_state,
            instance,
            properties,
            sort_key,
            ..*original
        };
        self.assign_rank(&mesh);
        mesh
    }
}
