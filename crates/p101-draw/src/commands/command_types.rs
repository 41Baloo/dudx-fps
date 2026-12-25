use crate::commands::{Encode, F32, ObjectAddress};
use zerocopy::{FromBytes, Immutable, IntoBytes, KnownLayout, TryFromBytes, Unaligned};

macro_rules! packed_structs {
    ($($name:ident { $($field:ident: $ty:ty),* $(,)? })+) => {$(
        #[derive(Clone, Copy, Debug, PartialEq, FromBytes, IntoBytes, KnownLayout, Immutable, Unaligned)]
        #[repr(C, packed)]
        pub struct $name {
            $(pub $field: $ty),*
        }
    )+};
}

/// Takes the name and the fields of each command, and after a `+` the name and the entries of a list
/// that follows the fields and is as long as the rest of the command:
/// `SetVertexShaderConstantF { start: u32 } + registers: [[F32; 4]];`.
macro_rules! commands {
    (@item) => { () };
    (@item $item:ty) => { $item };
    (@list) => { &[] };
    (@list $list:ident) => { $list };
    (@decode $name:ident $body:ident) => {
        $name::ref_from_bytes($body).ok().map(Self::$name)
    };
    (@decode $name:ident $body:ident $item:ty) => {
        $name::ref_from_prefix($body).ok().and_then(|(command, list)| {
            Some(Self::$name(command, <[$item]>::ref_from_bytes(list).ok()?))
        })
    };
    ($(
        $name:ident { $($field:ident: $ty:ty),* $(,)? }
        $(+ $list:ident: [$item:ty])?;
    )+) => {
        packed_structs! { $($name { $($field: $ty),* })+ }

        $(impl Encode for $name {
            const KIND: CommandKind = CommandKind::$name;
            type Item = commands!(@item $($item)?);
        })+

        /// The kind of a command, as its header holds it.
        #[derive(Clone, Copy, TryFromBytes, IntoBytes, KnownLayout, Immutable, Unaligned)]
        #[repr(u8)]
        pub enum CommandKind {
            $($name),+
        }

        /// A device call of a frame or a write into a buffer.
        #[derive(Clone, Copy, Debug, PartialEq)]
        pub enum Command<'a> {
            $($name(&'a $name $(, &'a [$item])?),)+
        }

        impl<'a> Command<'a> {
            /// Returns the command with these bytes, or `None` if they are too many or too few.
            #[inline(always)]
            pub(super) fn decode(kind: CommandKind, body: &'a [u8]) -> Option<Self> {
                match kind {
                    $(CommandKind::$name => commands!(@decode $name body $($item)?),)+
                }
            }

            #[inline(always)]
            pub fn write(&self, sink: &mut Vec<u8>) {
                match self {
                    $(Self::$name(command $(, $list)?) => {
                        command.write(commands!(@list $($list)?), sink)
                    })+
                }
            }

            pub fn name(&self) -> &'static str {
                match self {
                    $(Self::$name(..) => stringify!($name),)+
                }
            }
        }
    };
}

packed_structs! {
    Rect { left: i32, top: i32, right: i32, bottom: i32 }
    Material {
        diffuse: [f32; 4],
        ambient: [f32; 4],
        specular: [f32; 4],
        emissive: [f32; 4],
        power: f32,
    }
    Light {
        kind: u32,
        diffuse: [f32; 4],
        specular: [f32; 4],
        ambient: [f32; 4],
        position: [f32; 3],
        direction: [f32; 3],
        range: f32,
        falloff: f32,
        attenuation: [f32; 3],
        inner_angle: f32,
        outer_angle: f32,
    }
}

commands! {
    VertexData { buffer: ObjectAddress, offset: u32, flags: u32 } + bytes: [u8];
    IndexData { buffer: ObjectAddress, offset: u32, flags: u32 } + bytes: [u8];

    BeginScene {};
    EndScene {};
    Clear { flags: u32, color: u32, z: f32, stencil: u32 } + rects: [Rect];
    SetTransform { state: u32, matrix: [f32; 16] };
    SetViewport { x: u32, y: u32, width: u32, height: u32, min_z: f32, max_z: f32 };
    SetScissorRect { rect: Rect };
    SetMaterial { material: Material };
    SetLight { index: u32, light: Light };
    LightEnable { index: u32, enable: u32 };
    SetRenderState { state: u32, value: u32 };
    SetTexture { stage: u32, texture: ObjectAddress };
    SetTextureStageState { stage: u32, state: u32, value: u32 };
    SetSamplerState { sampler: u32, state: u32, value: u32 };

    DrawPrimitive { primitive_type: u32, start_vertex: u32, primitive_count: u32 };
    DrawIndexedPrimitive {
        primitive_type: u32,
        base_vertex: i32,
        min_vertex: u32,
        vertex_count: u32,
        start_index: u32,
        primitive_count: u32,
    };

    SetVertexDeclaration { declaration: ObjectAddress };
    SetFVF { fvf: u32 };
    SetVertexShader { shader: ObjectAddress };
    SetPixelShader { shader: ObjectAddress };
    SetVertexShaderConstantF { start: u32 } + registers: [[F32; 4]];
    SetPixelShaderConstantF { start: u32 } + registers: [[F32; 4]];
    SetStreamSource { stream: u32, buffer: ObjectAddress, offset: u32, stride: u32 };
    SetStreamSourceFreq { stream: u32, setting: u32 };
    SetIndices { buffer: ObjectAddress };
}

impl Command<'_> {
    pub fn is_draw(&self) -> bool {
        matches!(self, Self::DrawIndexedPrimitive(_) | Self::DrawPrimitive(_))
    }

    /// Returns the buffer and the `D3DLOCK_…` flags of a write that is not empty.
    pub fn buffer_write(&self) -> Option<(ObjectAddress, u32)> {
        match self {
            Self::VertexData(data, bytes) if !bytes.is_empty() => Some((data.buffer, data.flags)),
            Self::IndexData(data, bytes) if !bytes.is_empty() => Some((data.buffer, data.flags)),
            _ => None,
        }
    }
}
