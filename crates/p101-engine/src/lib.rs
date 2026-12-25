//! Where a client image has the functions, vtables and fields of the game and of its engine.
//!
//! Offsets that no update has moved are written out as numbers. If one moves, a signature in
//! `struct_layouts` no longer matches.
//! Run `cargo xtask check-client FOLDER` after each change here, and after an update of the game.

#![forbid(unsafe_code)]

pub mod abi;
mod behavior;
mod body;
mod camera_controller;
mod chat;
mod client;
mod code;
mod collision;
mod controller_manager;
mod data_stream;
mod figure_building;
mod image;
mod layout;
mod mesh;
mod mouse;
mod node;
mod overhead_text;
mod particles;
mod presenter;
mod preview;
mod renderer;
mod shading;
mod struct_layouts;
mod symbols;
#[cfg(test)]
mod tests;
mod update_process;

pub use code::{CodeError, ResolveError, SignatureError};
pub use image::{Image, ImageError, SectionKind};
pub use symbols::{FieldOffset, Function, Global, Method, MethodSlot};

use code::{Code, Signature};

/// Joins the layouts and the signatures of the modules in [`Engine`].
macro_rules! engine {
    ($($module:ident { $($field:ident: $layout:ident),+ })+) => {
        $(pub use $module::{$($layout),+};)+

        /// The addresses and offsets of one build of the client, grouped by class.
        #[derive(Debug)]
        pub struct Engine {
            $($(pub $field: $layout,)+)+
        }

        impl Engine {
            fn find(code: &Code<'_>) -> Result<Self, ResolveError> {
                Ok(Self { $($($field: $layout::find(code)?,)+)+ })
            }

            fn signatures() -> Vec<Signature> {
                [$($module::SIGNATURES,)+ struct_layouts::SIGNATURES].concat()
            }
        }
    };
}

engine! {
    client { client: ClientLayout, object: ObjectLayout }
    behavior { behavior: BehaviorLayout, render_behavior: RenderBehaviorLayout }
    body { body: BodyLayout }
    camera_controller { camera_controller: CameraControllerLayout }
    controller_manager {
        controller_manager: ControllerManagerLayout,
        object_palette: ObjectPaletteLayout
    }
    presenter { presenter: PresenterLayout, view: ViewLayout, camera: CameraLayout }
    preview { preview: PreviewLayout }
    renderer { renderer: RendererLayout, accumulator: AccumulatorLayout }
    shading { shading: ShadingLayout }
    node {
        node: NodeLayout,
        extra_data: ExtraDataLayout,
        controller: ControllerLayout
    }
    update_process { update_process: UpdateProcessLayout }
    mesh { mesh: MeshLayout }
    particles { particles: ParticleLayout }
    data_stream { data_stream: DataStreamLayout }
    chat { chat: ChatLayout }
    mouse { mouse: MouseLayout }
    overhead_text { overhead_text: OverheadTextLayout }
    figure_building { figure_building: FigureBuildingLayout }
    collision { collision: CollisionLayout }
}

impl Engine {
    pub fn resolve(image: &Image) -> Result<Self, ResolveError> {
        Self::find(&Code::scan(image, &Self::signatures())?)
    }
}
