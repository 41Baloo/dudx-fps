use std::{slice, sync::LazyLock};
use windows::{
    Win32::Graphics::Direct3D::Fxc::D3DCompile,
    core::{PCSTR, s},
};

const VERTEX: &str = "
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
    #ifdef FROM_FILE
    float4x2 UVSet0_TexTransform : register(c10);
    float curTime : register(c12);
    float Warp_Amount : register(c13);
    float Inner_Opacity : register(c14);
    #else
    static float4x2 UVSet0_TexTransform;
    static float curTime, Warp_Amount, Inner_Opacity;
    #endif
    float4 main(float4 at : POSITION) : POSITION {
        float4 sum = g_MaterialDiffuse + g_AmbientLight + g_DirDiffuse0 + g_DirWorldDirection0
            + g_PointDiffuse0 + g_PointWorldPosition0 + g_PointAttenuation0 + g_EyePos
            + g_FogNearFar + g_DirSpecular0 + curTime + Warp_Amount + Inner_Opacity;
        return sum + mul(at, UVSet0_TexTransform).xyxy;
    }";

/// The vertex shader of most meshes, which the engine generates.
pub(super) static GENERATED_VERTEX_SHADER: LazyLock<Vec<u8>> =
    LazyLock::new(|| compile_shader(VERTEX, s!("main"), s!("vs_2_0")));

/// The vertex shader of a mesh whose shader comes from a file. It also reads the texture transform, the
/// time and two attributes.
pub(super) static FILE_VERTEX_SHADER: LazyLock<Vec<u8>> = LazyLock::new(|| {
    let text = ["#define FROM_FILE\n", VERTEX].concat();
    compile_shader(&text, s!("main"), s!("vs_2_0"))
});

pub(super) static PIXEL_SHADER: LazyLock<Vec<u8>> = LazyLock::new(|| {
    let text = "float4 main() : COLOR { return 1; }";
    compile_shader(text, s!("main"), s!("ps_2_0"))
});

/// Compiles HLSL. Panics if it has an error.
pub fn compile_shader(text: &str, entry: PCSTR, profile: PCSTR) -> Vec<u8> {
    let (start, length) = (text.as_ptr().cast(), text.len());
    let mut code = None;
    unsafe {
        let compiled = D3DCompile(
            start, length, None, None, None, entry, profile, 0, 0, &mut code, None,
        );
        compiled.unwrap();
        let code = code.unwrap();
        let start = code.GetBufferPointer().cast::<u8>();
        slice::from_raw_parts(start, code.GetBufferSize()).to_vec()
    }
}
