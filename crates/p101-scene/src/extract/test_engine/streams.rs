use super::{StructAccess, TestGame, TestMesh};
use p101_engine::abi::mesh::{DataStream, Semantic, StreamReference};
use zerocopy::IntoBytes;

/// A buffer, the region of it that each submesh uses, and the name and index of each element.
pub type StreamBinding<'a> = (*mut DataStream, &'a [u16], &'a [(&'a str, u32)]);

impl TestGame {
    const INDEX_BUFFER: u32 = 0;
    pub const VERTEX_BUFFER: u32 = 1;
    pub(super) const PALETTE_BUFFER: u32 = 3;
    /// The access flags of a buffer that the game writes once.
    pub const STATIC_ACCESS: u8 = 0x12;
    /// The access flags of a buffer that the game writes again and again.
    pub const DYNAMIC_ACCESS: u8 = 0x10;
    const FLOAT2: u32 = 0x2_0436;
    pub const FLOAT3: u32 = 0x3_0437;
    const UBYTE4: u32 = 0x4_0108;
    const VERTEX_BYTES: u32 = 24;
    const ELEMENTS: [[u32; 2]; 3] = [[0, Self::FLOAT3], [12, Self::UBYTE4], [16, Self::FLOAT2]];
    const ELEMENT_NAMES: [(&str, u32); 3] = [("POSITION", 0), ("BLENDINDICES", 0), ("TEXCOORD", 1)];

    /// Returns six vertices of the test meshes, other ones for another first byte.
    pub fn vertex_bytes(first_byte: u8) -> Vec<u8> {
        let byte = |index| match index % 24 {
            12..16 => index % 2,
            _ => first_byte.wrapping_add(index),
        };
        (0..24 * 6).map(byte).collect()
    }

    /// Makes a buffer. A region is a start and a count, an element an offset and a format.
    pub fn stream(
        &self,
        kind: u32,
        access: u8,
        bytes: &[u8],
        stride: u32,
        regions: &[[u32; 2]],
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
            stream.regions = Self::leak_array(regions).cast();
            stream.element_count = elements.len() as u32;
            stream.elements = Self::leak_array(elements).cast();
        });
        self.rewrite(stream, bytes);
        stream
    }

    pub fn index_stream(&self, indices: &[u16], regions: &[[u32; 2]]) -> *mut DataStream {
        let (kind, bytes) = (Self::INDEX_BUFFER, indices.as_bytes());
        self.stream(kind, Self::STATIC_ACCESS, bytes, 2, regions, &[])
    }

    /// Makes vertices with the elements of the test meshes.
    pub fn vertex_stream(&self, access: u8, bytes: &[u8], regions: &[[u32; 2]]) -> *mut DataStream {
        let (kind, stride) = (Self::VERTEX_BUFFER, Self::VERTEX_BYTES);
        self.stream(kind, access, bytes, stride, regions, &Self::ELEMENTS)
    }

    /// Writes new bytes, as many as before, and unlocks the buffer, as the game does. The buffer gets
    /// new memory only if its system copy was freed.
    pub fn rewrite(&self, stream: *mut DataStream, bytes: &[u8]) {
        let old = stream.get();
        assert_eq!(old.size as usize, bytes.len());
        if old.system_copy.is_null() {
            stream.edit(|stream| stream.system_copy = Self::leak_array(bytes));
        } else {
            unsafe { old.system_copy.copy_from(bytes.as_ptr(), bytes.len()) };
        }
        self.unlock(stream);
        self.written_bytes
            .borrow_mut()
            .insert(stream, bytes.to_vec());
    }

    /// Returns the bytes that the game last wrote to the buffer.
    pub fn written_bytes(&self, stream: *mut DataStream) -> Vec<u8> {
        self.written_bytes.borrow()[&stream].clone()
    }

    pub fn delete_buffers(&self, mesh: &TestMesh) {
        self.delete_buffer(mesh.vertices);
        self.delete_buffer(mesh.indices);
    }

    pub fn set_streams(&self, mesh: &TestMesh, streams: &[StreamBinding<'_>]) {
        let references = streams.iter().map(|&(stream, regions, names)| {
            let semantics = names.iter().map(|&(name, index)| {
                let semantic = Self::zeroed(|semantic: &mut Semantic| {
                    semantic.name = self.intern(name);
                    semantic.index = index;
                });
                semantic.get()
            });
            Self::zeroed(|reference: &mut StreamReference| {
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

    /// Binds the buffers of the mesh for two submeshes. The first uses the second region of the indices,
    /// and the other way round.
    pub fn set_mesh_streams(&self, mesh: &TestMesh) {
        let mut streams: Vec<StreamBinding<'_>> = vec![
            (mesh.vertices, &[0, 1], &Self::ELEMENT_NAMES),
            (mesh.palette, &[0, 1], &[("BONE_PALETTE", 0)]),
            (mesh.indices, &[1, 0], &[]),
        ];
        streams.retain(|(stream, ..)| !stream.is_null());
        self.set_streams(mesh, &streams);
    }
}
