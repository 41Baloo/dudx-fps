//! How the objects of the game and of its engine lie in memory, and where a client image has their
//! functions.
//!
//! A module declares the layout of a few classes. Signatures find the functions, the vtables, the
//! global variables and the fields of the game's own classes in the code of the client. The fields of
//! the engine's classes and most slots of the vtables are written out as numbers, because no update
//! has moved them. The tests compare in all saved images the code that reads these fields and the
//! functions in these slots. Run them with `cargo xtask check-client FOLDER` after each change here, and
//! after an update of the game, once [`Image::SUPPORTED_BUILD`] names the new build.

#![forbid(unsafe_code)]

pub mod abi;
mod behavior;
mod body;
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
mod node;
mod overhead_text;
mod particles;
mod presenter;
mod preview;
mod renderer;
mod shading;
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
                [$($module::SIGNATURES),+].concat()
            }
        }
    };
}

engine! {
    client { client: ClientLayout, object: ObjectLayout }
    behavior { behavior: BehaviorLayout, render_behavior: RenderBehaviorLayout }
    body { body: BodyLayout }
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
    overhead_text { overhead_text: OverheadTextLayout }
    figure_building { figure_building: FigureBuildingLayout }
    collision { collision: CollisionLayout }
}

impl Engine {
    /// Finds all addresses and offsets in a client image. Fails for any build but
    /// [`Image::SUPPORTED_BUILD`], or if one of them is not found.
    pub fn resolve(image: &Image) -> Result<Self, ResolveError> {
        let build = image.timestamp();
        if build != Image::SUPPORTED_BUILD {
            return Err(ResolveError::UnknownBuild(build));
        }
        Self::find(&Code::scan(image, &Self::signatures())?)
    }
}
