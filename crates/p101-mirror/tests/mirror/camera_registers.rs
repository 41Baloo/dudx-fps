use crate::test_scene::{TestScene, TestShader, translated_x};
use p101_mirror::plan::{CameraRegisters, FallbackReasons, Shader};
use p101_scene::stream::{Blob, Transform};
use zerocopy::little_endian::F32;

#[test]
fn updates_camera_registers_of_engine_shaders() {
    let mut scene = TestScene::new();
    scene.camera = Transform {
        rotation: [[1., 0., 0.], [0., 0., -1.], [0., 1., 0.]],
        ..translated_x(5.)
    };
    (scene.frustum.near, scene.frustum.far) = (2., 4.);
    let view = scene.plan().matrices;
    let mut values = [[F32::ZERO; 4]; 256];
    for world_count in [3, 4] {
        let constants = [
            ("g_World", world_count),
            ("g_WorldViewProj", 4),
            ("g_EyePos", 1),
            ("EyeDir", 1),
            ("viewInverse", 4),
            ("g_WorldViewTranspose", 4),
        ];
        let world = [
            [1., 0., 0., 7.],
            [0., 1., 0., 1.5],
            [0., 0., 1., 2.],
            [0., 0., 0., 1.],
        ];
        for (value, row) in values.iter_mut().zip(&world[..world_count as usize]) {
            *value = row.map(F32::new);
        }
        let registers = CameraRegisters::parse(&TestShader::vertex(&constants)).unwrap();
        let mut found = vec![];
        let set = |register, rows: &[_]| found.push((register, rows.to_vec()));
        registers.write(&view, &values, set).unwrap();
        let world_view_projection = vec![
            [0., -1., 0., -1.5],
            [0., 0., 4. / 3., 8. / 3.],
            [2., 0., 0., 0.],
            [1., 0., 0., 2.],
        ];
        let camera_to_world = vec![
            [0., 0., 1., 5.],
            [-1., 0., 0., 0.],
            [0., 1., 0., 0.],
            [0., 0., 0., 1.],
        ];
        let transposed_world_view = vec![
            [0., 0., 1., 0.],
            [-1., 0., 0., 0.],
            [0., 1., 0., 0.],
            [-1.5, 2., 2., 1.],
        ];
        let expected = [
            (0, world_view_projection),
            (4, vec![[5., 0., 0., 1.]]),
            (5, vec![[1., 0., 0., 0.]]),
            (6, camera_to_world),
            (10, transposed_world_view),
        ];
        let expected = expected.map(|(register, rows)| (world_count + register, rows));
        assert_eq!(found, expected);

        values[0][0] = F32::new(f32::NAN);
        let result = registers.write(&view, &values, |_, _| {});
        assert!(result.is_none());
    }
    let without_world = CameraRegisters::parse(&TestShader::vertex(&[("g_ViewProj", 4)]));
    let result = without_world.unwrap().write(&view, &values, |_, _| {});
    assert!(result.is_some());
}

#[test]
fn rejects_shaders_without_usable_camera_registers() {
    assert!(CameraRegisters::parse(&TestShader::pixel(&[])).is_some());
    assert!(CameraRegisters::parse(&TestShader::pixel(&[("g_EyePos", 1)])).is_none());
    for name in ["g_World", "WorldViewProj", "UnknownView"] {
        let shader = TestShader::vertex(&[(name, 4)]);
        assert!(CameraRegisters::parse(&shader).is_none());
    }
}

#[test]
fn only_camera_registers_accept_a_preshader() {
    let mut code = TestShader::vertex(&[("g_View", 4)]);
    let comment = [0xfe, 0xff, 1, 0, b'P', b'R', b'E', b'S'];
    let end = code.len() - 4;
    code.splice(end..end, comment);
    assert!(CameraRegisters::parse(&code).is_some());
    let shader = Shader::parse(Blob::new(code));
    assert_eq!(shader.unwrap_err(), FallbackReasons::PRESHADER);
}
