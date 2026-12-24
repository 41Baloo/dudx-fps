use super::{
    fixture::Fallback::{self, *},
    *,
};
use crate::extract::fallback::MeshFallback::*;
use p101_engine::abi::mesh::SourceTexture;

type Change = (&'static str, fn(Fallback) -> bool, Box<dyn FnMut()>);

/// Each change becomes a closure: the first call writes the value, the second brings the old one back.
macro_rules! changes {
    ($($place:expr => $value:expr => $reason:pat,)+) => {
        vec![$({
            let (address, mut value) = (&raw mut $place, $value);
            (
                concat!(stringify!($place), " => ", stringify!($value)),
                |reason| matches!(reason, $reason),
                Box::new(move || {
                    let old = address.get();
                    address.set(value);
                    value = old;
                }),
            )
        },)+]
    };
}

#[test]
#[ignore = "needs WIZ_DUMP_IMAGES"]
fn game_draws_mesh_while_it_is_unsupported() {
    let (mut fixture, game, root) = Fixture::new();
    let figure = fixture.add_figure(root, game.mesh_with_file_shader());
    let (object, mesh) = (figure.object, figure.mesh);
    let inputs = mesh.file_inputs.unwrap();
    fixture.run_until_synced();

    let engine = game.engine;
    let request = game.intern("reqcam=Cine");
    let text = game.extra_data("UserPropBuffer", &engine.extra_data.text, request);
    let extra_data = &engine.node.extra_data;
    extra_data.set(figure.root, TestGame::leak_array(&[text]));
    let foreign_vtable = TestGame::vtable("NiCamera");
    let dangling = dangling_mut::<u8>();
    const SPOTLIGHT: u8 = 4;
    let spotlight = game.light(SPOTLIGHT);
    const FOG_COLOR: u32 = 34;
    const CULLING: u32 = 22;
    const MINIFY: usize = 5;
    const ATTRIBUTE: u32 = 3 << 28;
    let streams = mesh.draw_state.get().streams;
    let [reference, palette_reference] = [0, 1].map(|index| streams.wrapping_add(index).get());
    let texture: *mut SourceTexture = mesh.texture().cast();
    let changes: Vec<Change> = unsafe {
        changes! {
            *engine.node.extra_count.address_in(figure.root).unwrap() => 1 => Mesh(RequiresCamera),
            *engine.extra_data.integer.address_in(mesh.sort_key).unwrap() => 6 << 16 => Mesh(UnsupportedSortMode),
            *object.behavior.cast::<usize>() => 0_usize => Figure(FigureFallback::UnknownBehavior(_)),
            *object.controller_manager.cast::<usize>() => 0_usize => Figure(FigureFallback::UnknownController),
            (*mesh.instance).state => 1 => WaitsForShader,
            (*mesh.instance).material => dangling.cast() => WaitsForShader,
            (*mesh.draw_state).active_material_instance => 0 => WaitsForShader,
            (*mesh.draw_state).picks_shader_per_draw => 1 => Mesh(ShaderChangesPerDraw),
            (*mesh.draw_state).properties => dangling.cast() => Mesh(ReadFailed(_)),
            (*mesh.draw_state).effects => dangling.cast() => Mesh(ReadFailed(_)),
            (*mesh.draw_state).effects => TestGame::effects(&[spotlight]) => Mesh(UnsupportedLight),
            (*mesh.draw_state).effects => TestGame::effects(&[spotlight; 33]) => Mesh(TooManyLights),
            *mesh.shader.cast::<usize>() => foreign_vtable => Mesh(UnknownShader(_)),
            (*mesh.shader).pass_count => 2 => Mesh(MultiplePasses),
            (*mesh.shader).applies_properties => 0 => Mesh(IgnoredProperties),
            (*mesh.shader).states => TestGame::states(FOG_COLOR, 0) => Mesh(UnsupportedShaderStates),
            (*mesh.pass).states => TestGame::states(CULLING, 2) => Mesh(UnsupportedShaderStates),
            (*(*mesh.pass).vertex_program).code_bytes => 0 => Mesh(UnsupportedProgramSize),
            (*(*mesh.pass).pixel_program).code_bytes => 1 << 20 => Mesh(UnsupportedProgramSize),
            (*mesh.stage).effect => 1 => Mesh(UnsupportedTextureEffect(1)),
            (*mesh.stage).is_transformed => 1 => Mesh(TransformedStage),
            (*mesh.stage).number => 16 => Mesh(TooManyTextureStages),
            (*mesh.pass).stage_count => 3 => Mesh(GapInTextureStages),
            (*mesh.stage).samplers => null_mut() => Mesh(UnsupportedSamplerState),
            (*(*mesh.stage).samplers).is_set[MINIFY] => 0 => Mesh(UnsupportedSamplerState),
            (*inputs.opacity_entry).flags => ATTRIBUTE => Mesh(UnsupportedShaderAttribute),
            (*mesh.map).flags => 7 << 8 => Mesh(UnsupportedSamplerState),
            (*mesh.map).transform => dangling.cast() => Mesh(ReadFailed(_)),
            (*mesh.texture()).data => null_mut() => Mesh(NotUploaded),
            (*(*mesh.texture()).data).device_texture => null_mut() => Mesh(NotUploaded),
            (*(*texture).pixels).revision => 2 => Mesh(NotUploaded),
            (*(*texture).pixels).palette => dangling.cast() => Mesh(NotUploaded),
            (*(*mesh.properties).alpha).flags => 1 | 11 << 1 => Mesh(UnsupportedBlendFactor(11)),
            (*(*mesh.properties).shade).flags => 0 => Mesh(WireframeOrFlatShading),
            (*(*mesh.properties).wireframe).flags => 1 => Mesh(WireframeOrFlatShading),
            (*(*mesh.properties).depth).flags => 1 | 8 << 2 => Mesh(UnsupportedComparison(8)),
            (*(*mesh.properties).fog).flags => 1 | 1 << 1 => Mesh(UnsupportedFog),
            *mesh.vertices.cast::<usize>() => foreign_vtable => Mesh(UnknownBuffer(_)),
            (*(*mesh.properties).stencil).flags => 1 => Mesh(Stencil),
            (*mesh.draw_state).primitive => 2 => Mesh(UnsupportedPrimitive(2)),
            (*mesh.indices).stride => 4 => Mesh(UnsupportedIndexSize(4)),
            (*(*mesh.vertices).regions).count => 7 => Mesh(SubmeshOutOfBounds),
            *(*reference).region_indices => 200 => Mesh(ScatteredSubmeshes),
            (*mesh.vertices).has_no_stride => 1 => Mesh(MissingStride),
            (*mesh.vertices).stride => 0 => Mesh(MissingStride),
            (*mesh.vertices).access => 0x18 => Mesh(VolatileBuffer),
            (*mesh.vertices).element_count => 65 => Mesh(TooManyElements),
            (*(*mesh.vertices).elements).format => 0 => Mesh(UnsupportedVertexFormat),
            (*(*mesh.vertices).elements.add(2)).offset => 20 => Mesh(ElementOutOfBounds),
            (*(*reference).semantics).index => 256 => Mesh(UnsupportedSemanticIndex),
            *mesh.modifier.cast::<usize>() => foreign_vtable => Mesh(UnknownModifier(_)),
            (*mesh.modifier).flags => 3 => Mesh(CpuSkinning),
            (*mesh.modifier).bone_count => 0 => Mesh(SkinWithoutBones),
            (*mesh.modifier).root_parent => null_mut() => Mesh(BoneNotInScene),
            (*mesh.modifier).bone_bounds => TestGame::leak_array(&[[1., 2., 3., -1.], [0.; 4], [0.; 4]]) => Mesh(InvalidBound),
            *(*mesh.modifier).bones => null_mut() => Mesh(BoneNotInScene),
            (*mesh.palette).stride => 4 => Mesh(UnsupportedIndexSize(4)),
            (*mesh.palette).system_copy => TestGame::leak_array(&[3_u16, 1, 1, 0, 2]).cast() => Mesh(InvalidPalette),
            (*(*palette_reference).semantics).name => request => Mesh(MissingPalette),
            (*mesh.draw_state).modifier_count => 9 => Mesh(MultipleModifiers),
            (*mesh.draw_state).is_instanced => 1 => Mesh(Instanced),
            (*reference).is_per_instance => 1 => Mesh(Instanced),
            (*mesh.draw_state).stream_count => 33 => Mesh(TooManyBuffers),
            (*mesh.draw_state).submesh_count => 0 => Mesh(Empty),
            (*mesh.draw_state).submesh_count => 129 => Mesh(TooManySubmeshes),
        }
    };
    for (change, is_expected, mut swap) in changes {
        println!("{change}");
        fixture.give_to_us(mesh.node);
        swap();
        fixture.run_frame();
        for _ in 0..30 {
            fixture.run_frame();
            assert!(!fixture.is_planned(&mesh) && !fixture.is_ours(mesh.node));
        }
        let reasons = fixture.fallbacks();
        assert!(reasons.len() == 1 && is_expected(reasons[0]), "{reasons:?}");
        swap();
        fixture.run_until_synced();
    }
}

#[test]
#[ignore = "needs WIZ_DUMP_IMAGES"]
fn new_mesh_is_sent_after_first_draw() {
    let (mut fixture, game, root) = Fixture::new();
    let billboard = game.add_node(root, "NiBillboardNode");
    fixture.add_mesh(billboard);
    fixture.run_until_synced();
    let mesh = fixture.add_mesh(billboard);
    mesh.set_shader_picked(false);
    fixture.run_frames(30);
    mesh.set_shader_picked(true);
    fixture.next_split();
    assert!(!fixture.is_planned(&mesh));
    fixture.run_frames(2);
    assert!(fixture.is_planned(&mesh));
}
