use super::{found_in, images_to_fit};
use crate::{
    abi::{mesh::*, *},
    code::{Code, Signature},
    image::Image,
    *,
};
use iced_x86::{Decoder, DecoderOptions};
use std::ops::Range;

/// The build whose addresses [`COMPARED_CODE`] names, that of 17 December 2026.
const ADDRESSED_BUILD: u32 = 0x6b22_aa27;

/// Returns the bytes of a piece of code, but for the addresses in it, which differ between builds. No
/// object has a field at 1 MB or behind, so such a displacement is an address too.
fn signature(image: &Image, name: &'static str, rvas: Range<u32>) -> Signature {
    let code = image.read(rvas.start, rvas.len()).unwrap();
    let mut bytes: Vec<_> = code.iter().map(|byte| format!("{byte:02X}")).collect();
    let mut decoder = Decoder::with_ip(64, code, rvas.start.into(), DecoderOptions::NONE);
    while decoder.can_decode() {
        let start = decoder.position();
        let instruction = decoder.decode();
        let places = decoder.get_constant_offsets(&instruction);
        let mut skip = |offset, size| bytes[start + offset..][..size].fill("??".to_owned());
        let displacement = instruction.memory_displacement64();
        if instruction.is_ip_rel_memory_operand()
            || (0x10_0000..image.size().into()).contains(&displacement)
        {
            skip(places.displacement_offset(), places.displacement_size());
        }
        if instruction.near_branch_target() != 0 && places.immediate_size() == 4 {
            skip(places.immediate_offset(), 4);
        }
    }
    let bytes = bytes.join(" ").leak();
    Signature { name, bytes }
}

/// Declares pieces of code that use offsets which we write out, so all builds must have the same. A
/// line names the structs and the layouts that hold the offsets. One that does not exist does not
/// compile.
macro_rules! compared_code {
    ($($name:ident $start:literal..$end:literal uses $($layout:ident),+;)+) => {
        const COMPARED_CODE: &[(&str, Range<u32>)] = &[$((
            concat!(stringify!($name), " at ", stringify!($start), ", which uses ", stringify!($($layout),+)),
            $start..$end,
        ),)+];

        $($(const _: usize = size_of::<$layout>();)+)+
    };
}

compared_code! {
    UPDATE_SCENE 0x22b7d70..0x22b7da8 uses UpdateProcess;
    MAKE_JOB_LIST 0x243b400..0x243b477 uses JobList;
    MOVE_NODE 0x23a1cc0..0x23a1cd0 uses ControllerLayout;
    SHOW_NODE 0x23a4bf0..0x23a4c16 uses ControllerLayout, NodeLayout;
    FIND_BONE_PALETTE 0x2416984..0x2416a18 uses MeshDrawState, StreamReference, DataStream;
    SET_CLAMP 0x241275a..0x2412790 uses ShadingLayout;
    SET_FILTER 0x241285f..0x24128b7 uses ShadingLayout;
    FIND 0x2330a60..0x2330b7d uses ObjectPaletteLayout, PaletteEntry;
    SUBMIT 0x24422c7..0x24422e6 uses MeshDrawState;
    KEEP_MATERIAL 0x22edbe0..0x22edc2a uses MaterialInstance, MeshDrawState;
    PICK_MATERIAL 0x23e86c6..0x23e870e uses RendererLayout, MeshDrawState, MaterialInstance;
    BOUND 0x246028d..0x24602b4 uses MeshLayout;
    DRAW_PRIMITIVE 0x23e6d10..0x23e6dfb uses MeshDrawState;
    RUN_MODIFIERS 0x2440c77..0x2440ca7 uses MeshDrawState;
    FIND_SEMANTIC 0x2460780..0x24607b4 uses StreamReference, DataStream, Semantic;
    COMPARE_STREAMS 0x246c97e..0x246c9f2 uses DataStream, DataRegion, DataElement;
    LOCK_REGION 0x246d0a0..0x246d0f6 uses DataStream, DataRegion;
    INDEX_WIDTH 0x23f513f..0x23f5151 uses DataStream, DataElement;
    UPLOAD_STREAM 0x23f610a..0x23f619d uses DataStream;
    INDEX_BUFFER 0x23f5910..0x23f5a3a uses DataStream;
    BIND_STREAM 0x240b3e6..0x240b436 uses StreamReference, DataStream, DataRegion, MeshDrawState;
    LOCKED 0x23f5bd8..0x23f5be7 uses DataStream;
    PROPERTIES 0x23f4044..0x23f42e2 uses PropertyState, PropertyFlags, DepthProperty,
        MaterialProperty;
    ALPHA 0x23f2dcf..0x23f2f1f uses AlphaProperty;
    STENCIL 0x23f331a..0x23f34db uses StencilProperty;
    FOG 0x23f2f9f..0x23f322d uses FogProperty;
    MATERIAL 0x2410f50..0x2410fbe uses MaterialProperty;
    SHADER_STATES 0x240b2d6..0x240b32b uses Shader;
    PACKED_BONES 0x240b688..0x240b6a1 uses Shader;
    STATE_GROUP 0x24094af..0x2409504 uses StateGroup, StateEntry;
    FIRST_PASS 0x240a270..0x240a2cd uses Shader;
    APPLY_PASS 0x23f713f..0x23f729b uses Pass;
    WALK_STAGES 0x23f731d..0x23f7336 uses Pass, D3dTextureStage;
    APPLY_STAGE 0x2412160..0x2412179 uses D3dTextureStage;
    EMPTY_STAGE 0x24124d8..0x24124f3 uses D3dTextureStage;
    STAGE_MAP 0x23f7e2f..0x23f81c9 uses D3dTextureStage, PropertyState, TexturingProperty,
        ShaderMaps, TextureMap, EffectState, TextureEffect;
    SPHERE_PROJECTION 0x233eac3..0x233eb8b uses TextureEffect, ShadingLayout;
    SET_SAMPLER 0x2409ca0..0x2409d53 uses SamplerGroup;
    MAP_TRANSFORM 0x2416a78..0x2416a95 uses TexturingProperty, TextureMap;
    TEXTURE 0x23fea88..0x23feb6b uses Texture, TextureData, SourceTexture;
    UPLOAD_PIXELS 0x24087e6..0x240886f uses SourceTexture, SourceTextureData, PixelData, NodeLayout;
    UPLOADED 0x2407c1a..0x2407cee uses TextureData, SourceTextureData, PixelData;
    WALK_CONSTANTS 0x24180b9..0x241813c uses ConstantMap, ConstantEntry;
    READ_ATTRIBUTE 0x241625f..0x2416290 uses ConstantEntry;
    PROGRAM_CODE 0x240f160..0x240f168 uses Program;
    SAME_SKIN 0x245e020..0x245e035 uses SkinningModifier;
    SAME_BONE 0x245e08c..0x245e0ca uses SkinningModifier;
    SKIN_BOUND 0x2460060..0x2460082 uses SkinningModifier;
    SKIN_IN_SOFTWARE 0x245fce7..0x245fd0a uses SkinningModifier;
    SET_FRUSTUM 0x22c4391..0x22c43c8 uses CameraLayout, CameraFrustum;
    USE_FRUSTUM 0x22c45c0..0x22c45d3 uses CameraLayout, CameraFrustum;
    TARGET_ASPECT 0x23e7419..0x23e743e uses RendererLayout;
    TARGET_WIDTH 0x22e5830..0x22e5847 uses RendererLayout;
    UPLOAD_LISTS 0x23eac6b..0x23ead50 uses RendererLayout, UploadList;
    APPEND_UPLOAD 0x23eae17..0x23eae52 uses RendererLayout, UploadList, UploadItem;
    PRINT_SORTED_DEPTH 0x1b05f64..0x1b05f79 uses AccumulatorLayout;
    IS_NODE 0x1a6e030..0x1a6e04e uses NodeLayout, Rtti;
    COMPARE_NAME 0x22b6daa..0x22b6db9 uses NodeLayout;
    FIND_EXTRA_DATA 0x22b569a..0x22b56b4 uses NodeLayout;
    UPDATE_FLAGS 0x22ba0d0..0x22ba0df uses NodeLayout;
    SET_CHILD 0x22b9e22..0x22b9e56 uses NodeLayout, ChildArray;
    UPDATE_WORLD 0x22e3886..0x22e38fa uses NodeLayout;
    TURN_BILLBOARD 0x22d566d..0x22d5680 uses NodeLayout;
    SAVE_EXTRA_DATA 0x22cb4ea..0x22cb500 uses ExtraDataLayout;
    SAVE_TEXT 0x22cca14..0x22cca28 uses ExtraDataLayout;
    SAVE_NUMBER 0x22cbde5..0x22cbe03 uses ExtraDataLayout;
    UPDATE_PROPERTIES 0x22ba540..0x22ba612 uses NodeLayout, ControllerLayout;
    UPDATE_SEQUENCES 0x235ed27..0x235ed40 uses RenderBehaviorLayout;
    WRITE_TARGET 0x2375064..0x2375070 uses AnimationTarget;
    LAY_OUT 0x2374360..0x237475f uses ControllerManagerLayout, AnimationTarget, TargetId;
    FORGET_LAYOUT 0x2361fd0..0x2361ff5 uses ControllerManagerLayout;
    ADD_ENTRY 0x2376879..0x2376893 uses ControllerManagerLayout;
    FIND_LIGHT 0x23313ed..0x2331435 uses EffectState, EffectLink, Light;
    ADD_AMBIENT 0x24170be..0x2417134 uses EffectState, EffectLink, Light;
    PLAIN_LIGHT 0x24142bb..0x241452f uses Light, ShadingLayout;
    LIGHT_FADING 0x24149cf..0x2414a01 uses Light, ShadingLayout;
    MAP_MATRIX 0x23fdaf0..0x23fdb18 uses TextureTransform;
    MAKE_MATRIX 0x22d4e90..0x22d50ad uses TextureTransform;
    KEEP_NAME 0x22b3765..0x22b3777 uses NameHeader;
    PLACE_PARTICLES 0x23b2ac5..0x23b2bf9 uses ParticleArrays;
    COPY_COLORS 0x23ae685..0x23ae698 uses ParticleArrays;
    COPY_MASTER 0x23b248c..0x23b24e6 uses ParticleLayout, ParticleArrays;
    STORE_TIME 0x23afa56..0x23afa60 uses ParticleLayout;
    SAVE_SYSTEM 0x23b0365..0x23b03cf uses ParticleLayout;
    RUN_STEPS 0x23b6ae4..0x23b6b0a uses ParticleLayout;
    COPY_INFLUENCES 0x23b9ecf..0x23b9f11 uses ParticleLayout;
    CLEAN 0x24dcad0..0x24dcb64 uses Space, Geom;
    ADD_GEOM 0x24dca7d..0x24dcab3 uses Geom, Space;
    COMPARE_SHAPES 0x24dd3ca..0x24dd42e uses Geom;
    PLACE_BODY 0x1a03040..0x1a03118 uses BodyPlacement;
}

#[test]
#[ignore = "run by `cargo xtask check-client FOLDER`"]
fn all_builds_use_same_struct_layouts() {
    let mut images = Image::all_saved().into_iter();
    let addressed = images.find(|it| it.timestamp() == ADDRESSED_BUILD);
    let addressed = addressed.expect("the image of 17 Dec is missing");
    let signatures = COMPARED_CODE.iter();
    let signatures: Vec<_> = signatures
        .map(|(name, rvas)| signature(&addressed, name, rvas.clone()))
        .collect();
    for image in &images_to_fit() {
        found_in(image, Code::scan(image, &signatures));
    }
}
