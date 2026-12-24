use super::*;
use p101_hooks::testing::TestProcess;
use std::{env, ptr::null};
use windows::core::s;

#[test]
#[ignore = "needs d3dx9_43.dll and its compiler"]
fn saved_shader_is_not_compiled_again() {
    const SOURCE: &str = "
        float4x4 view;
        float4 Main(float4 position : POSITION) : POSITION { return mul(position, view); }
    ";
    let compile = || {
        let (mut code, mut constants) = (None, None);
        let (source, length) = (SOURCE.as_ptr(), SOURCE.len() as u32);
        let (name, profile) = (s!("Main"), s!("vs_3_0"));
        #[rustfmt::skip]
        let result = unsafe {
            Compile::entry(
                source, length, null(), null(), name, profile, 0, &mut code, &mut None, &mut constants,
            )
        };
        result.unwrap();
        assert!(constants.is_some());
        CompiledShaderCache::bytes(&code.unwrap())
    };
    TestProcess::run(|| {
        let folder = env::temp_dir();
        let d3dx = LoadedModule::load(h!("d3dx9_43.dll")).unwrap();
        let original = unsafe { d3dx.function("D3DXCompileShader") }.unwrap();
        Compile::site().bind_fake(original, &FEATURE);
        let (sender, compiled) = mpsc::channel();
        let cache = CompiledShaderCache::init(d3dx, sender).unwrap();

        let code = compile();
        let (shader, _) = compiled.try_recv().unwrap();
        shader.save(&folder).unwrap();
        cache.read(&folder).unwrap();
        assert_eq!(compile(), code);
        assert!(compiled.try_recv().is_err());
    });
}

#[test]
fn damaged_shader_files_are_ignored() {
    TestProcess::run(|| {
        let folder = env::temp_dir();
        let path = folder.join("00000000000000ff");
        let (key, code) = (ShaderKey(255), b"code".to_vec());
        let shader = CompiledShader { key, code };
        shader.save(&folder).unwrap();
        let whole = fs::read(&path).unwrap();
        assert_eq!(CompiledShader::read(&path), Some(shader));

        let mut changed = whole.clone();
        changed[9] ^= 1;
        for damaged in [&whole[..0], &whole[..whole.len() - 1], &changed] {
            fs::write(&path, damaged).unwrap();
            assert_eq!(CompiledShader::read(&path), None);
        }
        let renamed = folder.join("fe");
        fs::write(&renamed, whole).unwrap();
        assert_eq!(CompiledShader::read(&renamed), None);
    });
}
