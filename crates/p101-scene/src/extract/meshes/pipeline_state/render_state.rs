use crate::{
    extract::{fallback::MeshFallback, meshes::watched_reader::WatchedReader},
    stream::{AlphaBlend, AlphaTest, BlendFactor, CompareFunction, CullMode, Fog, RenderState},
};
use p101_engine::abi::mesh::{AlphaProperty, FogProperty, PropertyState, StencilProperty};

impl RenderState {
    /// Reads the render state but for the sort key. A `shader_culling` replaces the culling mode of the
    /// mesh.
    pub(super) fn from_properties(
        reader: &mut WatchedReader<'_>,
        properties: &PropertyState,
        shader_culling: Option<CullMode>,
    ) -> Result<Self, MeshFallback> {
        let shade = reader.read(properties.shade)?;
        let wireframe = reader.read(properties.wireframe)?;
        if !shade.is_on() || wireframe.is_on() {
            return Err(MeshFallback::WireframeOrFlatShading);
        }
        let alpha = reader.read(properties.alpha)?;
        let stencil = reader.read(properties.stencil)?;
        if stencil.is_on() {
            return Err(MeshFallback::Stencil);
        }
        let depth = reader.read(properties.depth)?;
        let depth_test = if depth.is_tested() {
            Some(CompareFunction::from_engine(depth.comparison())?)
        } else {
            depth.is_written().then_some(CompareFunction::Always)
        };
        let culling = match stencil.culling() {
            StencilProperty::CULL_BY_DEFAULT | StencilProperty::CULL_CLOCKWISE => {
                CullMode::Clockwise
            }
            StencilProperty::CULL_COUNTER_CLOCKWISE => CullMode::CounterClockwise,
            _ => CullMode::None,
        };
        Ok(Self {
            alpha_blend: AlphaBlend {
                is_enabled: alpha.is_blended(),
                source: BlendFactor::from_engine(alpha.source_factor())?,
                destination: BlendFactor::from_engine(alpha.destination_factor())?,
            },
            sort_key: None,
            alpha_test: AlphaTest::from_property(&alpha)?,
            depth_test,
            is_depth_written: depth.is_written(),
            culling: shader_culling.unwrap_or(culling),
            fog: Fog::from_property(&reader.read(properties.fog)?)?,
        })
    }
}

impl BlendFactor {
    /// Returns the factor with this number in an [`AlphaProperty`].
    fn from_engine(number: u16) -> Result<Self, MeshFallback> {
        const FACTORS: [BlendFactor; 11] = {
            use BlendFactor::*;
            [
                One,
                Zero,
                SourceColor,
                InverseSourceColor,
                DestinationColor,
                InverseDestinationColor,
                SourceAlpha,
                InverseSourceAlpha,
                DestinationAlpha,
                InverseDestinationAlpha,
                SourceAlphaSaturated,
            ]
        };
        let factor = FACTORS.get(usize::from(number)).copied();
        factor.ok_or(MeshFallback::UnsupportedBlendFactor(number))
    }
}

impl CompareFunction {
    /// Returns the comparison with this number in an [`AlphaProperty`] or a
    /// [`DepthProperty`](p101_engine::abi::mesh::DepthProperty).
    fn from_engine(number: u16) -> Result<Self, MeshFallback> {
        const FUNCTIONS: [CompareFunction; 8] = {
            use CompareFunction::*;
            [
                Always,
                Less,
                Equal,
                LessOrEqual,
                Greater,
                NotEqual,
                GreaterOrEqual,
                Never,
            ]
        };
        let function = FUNCTIONS.get(usize::from(number)).copied();
        function.ok_or(MeshFallback::UnsupportedComparison(number))
    }
}

impl AlphaTest {
    fn from_property(alpha: &AlphaProperty) -> Result<Option<Self>, MeshFallback> {
        if !alpha.is_tested() {
            return Ok(None);
        }
        Ok(Some(Self {
            comparison: CompareFunction::from_engine(alpha.comparison())?,
            reference: alpha.reference,
        }))
    }
}

impl Fog {
    fn from_property(fog: &FogProperty) -> Result<Self, MeshFallback> {
        if fog.is_on() && !fog.is_linear() {
            return Err(MeshFallback::UnsupportedFog);
        }
        Ok(Self {
            is_enabled: fog.is_on(),
            depth: fog.depth,
            color: fog.color.into(),
        })
    }
}
