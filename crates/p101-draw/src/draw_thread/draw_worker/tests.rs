use super::*;
use crate::{
    Marker,
    buffer::Buffer,
    commands::*,
    plan_renderer::tests::scene::{Quad, TestScene},
    testing::TestDevice,
};
use p101_mirror::{
    live::LiveMirror,
    plan::{Camera, CameraMatrices, CameraRegisters},
};
use p101_scene::{extract::test_engine::compile_shader, stream::Epoch, world_split::FrameId};
use std::{
    ffi::c_void,
    sync::{
        OnceLock,
        atomic::{AtomicU32, Ordering::Relaxed},
        mpsc,
    },
};
use windows::{
    Win32::{Foundation::E_FAIL, Graphics::Direct3D9::*},
    core::{HRESULT, Interface, s},
};
use zerocopy::{IntoBytes, transmute_ref};

const EPOCH: Epoch = Epoch { number: 0 };

fn new_worker(test_device: &TestDevice) -> DrawWorker {
    let (_, submitted) = mpsc::channel();
    let state = TestDevice::read_state(&test_device.device);
    DrawWorker::new(test_device.device.clone(), state, submitted).unwrap()
}

fn empty_plan(number: u64, camera: Camera) -> FramePlan {
    FramePlan {
        epoch: EPOCH,
        number,
        matrices: CameraMatrices::new(&camera),
        ..FramePlan::default()
    }
}

fn split_draws(number: u64, units: Vec<NodeId>) -> SplitDraws {
    SplitDraws {
        camera_id: 1,
        frame: FrameId {
            epoch: EPOCH,
            number,
            loop_id: 1,
        },
        units,
    }
}

#[test]
fn sees_camera_change_in_skipped_frame() {
    let test_device = TestDevice::new();
    let mut worker = new_worker(&test_device);
    for (camera_id, is_same) in [(1, false), (1, true), (2, false)] {
        worker.previous_plan = Some(empty_plan(1, Camera::default()));
        let mut commands = CommandBuffer::default();
        commands.split(SplitDraws {
            camera_id,
            ..split_draws(1, vec![])
        });
        worker.play_frame(commands);
        assert_eq!(worker.previous_plan.is_some(), is_same);
    }
}

#[test]
fn extra_frame_restores_settings_and_pixels() {
    let test_device = TestDevice::new();
    let mut scene = TestScene::new(&test_device.device);
    let unit = scene.add_quad(Quad::FULL_SCREEN);
    let mut worker = new_worker(&test_device);
    worker.interleaver.objects = scene.game_objects();
    let plan = scene.split_plan().plan;
    let disable_depth_test = SetRenderState {
        state: D3DRS_ZENABLE.0 as u32,
        value: 0,
    };
    let mut commands = CommandBuffer::default();
    commands.split(split_draws(plan.number, vec![unit]));
    commands.push(&Command::BeginScene(&BeginScene {}));
    commands.insert_marker(Marker::BlendedEnd);
    commands.push(&Command::SetRenderState(&disable_depth_test));
    commands.push(&Command::EndScene(&EndScene {}));
    test_device.clear();
    let split_draws = commands.split_draws.as_ref().unwrap();
    worker.play_split(&commands, split_draws, plan, None);
    let first = test_device.take_screenshot();
    let end = TestDevice::read_state(&test_device.device);
    assert_eq!(first.color(32, 32), [255, 0, 0]);
    let depth_test = end.draw_state.render_states[D3DRS_ZENABLE.0 as usize];
    assert_eq!(depth_test, disable_depth_test);
    test_device.clear();
    let prediction = Prediction {
        plan: plan.clone(),
        engine_draws: vec![],
    };
    worker.play_extra_frame(&commands, &prediction).unwrap();
    assert!(first == test_device.take_screenshot());
    assert!(end.as_bytes() == TestDevice::read_state(&test_device.device).as_bytes());
}

/// A buffer must not keep an earlier write of the frame when its last one fails.
#[test]
fn failed_extra_frame_repeats_buffer_writes() {
    static ORIGINAL: OnceLock<IDirect3DVertexBuffer9_Vtbl> = OnceLock::new();
    static LOCK_COUNT: AtomicU32 = AtomicU32::new(0);
    unsafe extern "system" fn fail_second_lock(
        buffer: *mut c_void,
        offset: u32,
        size: u32,
        start: *mut *mut c_void,
        flags: u32,
    ) -> HRESULT {
        if LOCK_COUNT.fetch_add(1, Relaxed) == 1 {
            return E_FAIL;
        }
        unsafe { (ORIGINAL.get().unwrap().Lock)(buffer, offset, size, start, flags) }
    }
    let test_device = TestDevice::new();
    let vertices = test_device.create_vertex_buffer(4, 0, D3DPOOL_MANAGED);
    let mut worker = new_worker(&test_device);
    let shared_vertices = test_device.device.share(vertices.clone().into());
    worker.interleaver.objects.insert(shared_vertices);
    let mut commands = CommandBuffer::default();
    for byte in [1, 2] {
        let write = VertexData {
            buffer: ObjectAddress::of(&vertices.clone().into()),
            offset: 0,
            flags: 0,
        };
        commands.push(&Command::VertexData(&write, &[byte; 4]));
    }
    let prediction = Prediction {
        plan: empty_plan(1, Camera::default()),
        engine_draws: vec![],
    };

    let vtable_pointer = vertices
        .as_raw()
        .cast::<*const IDirect3DVertexBuffer9_Vtbl>();
    let original = unsafe { vtable_pointer.read() };
    let mut vtable = unsafe { original.read() };
    let _ = ORIGINAL.set(unsafe { original.read() });
    vtable.Lock = fail_second_lock;
    unsafe { vtable_pointer.write(&vtable) };
    let repeated = worker.play_extra_frame(&commands, &prediction);
    unsafe { vtable_pointer.write(original) };
    assert_eq!(repeated, None);
    let start = vertices.lock(0, 4, D3DLOCK_READONLY as u32).unwrap();
    assert_eq!(unsafe { start.cast::<[u8; 4]>().read() }, [2; 4]);
    vertices.unlock().unwrap();
}

#[test]
fn keeps_plan_of_later_frame() {
    let queue = LiveMirror::plan_queue();
    let mut plans = Plans::new(Some(queue.clone()));
    let later = Duration::from_nanos(3);
    let mut of_next_snapshot = empty_plan(3, Camera::default());
    (of_next_snapshot.epoch.number, of_next_snapshot.timestamp) = (1, later);
    queue.force_push(empty_plan(7, Camera::default()));
    queue.force_push(of_next_snapshot);
    let wait_for = |plans: &mut Plans, epoch, number| {
        let mut frame = split_draws(number, vec![]).frame;
        frame.epoch.number = epoch;
        let plan = plans.wait_for(frame, Instant::now());
        plan.map(|plan| plan.number)
    };
    assert_eq!(wait_for(&mut plans, 0, 8), Err(PlanError::Overtaken));
    assert!(plans.has_plan_since(later) && plans.has_plan_since(later));
    assert_eq!(wait_for(&mut plans, 1, 3), Ok(3));
    assert!(!plans.has_plan_since(later));
}

/// A predicted frame must match the one that the engine would draw with its camera. The sky keeps its
/// distance from the camera.
#[test]
fn predicted_camera_moves_sky_and_world() {
    const SHADERS: &str = "
        float4x4 g_ViewProj : register(c4);
        float4 vertex(float3 position : POSITION) : POSITION {
            return mul(float4(position, 1), g_ViewProj);
        }
        float4 pixel() : COLOR { return 1; }";
    const STEP: f64 = 0.007;
    let test_device = TestDevice::new();
    let device = &test_device.device;
    let vertex_code = compile_shader(SHADERS, s!("vertex"), s!("vs_2_0"));
    let pixel_code = compile_shader(SHADERS, s!("pixel"), s!("ps_2_0"));
    let strip = |y: f32| [[5., y, 0.], [5., y + 1., 0.], [5., y, 1.], [5., y + 1., 1.]];
    let strips = [0.9, -0.5, -1.9].map(strip);
    let vertices = test_device.create_vertex_buffer(size_of_val(&strips), 0, D3DPOOL_MANAGED);
    vertices.write(0, 0, strips.as_bytes()).unwrap();
    unsafe {
        let shader = device.CreateVertexShader(vertex_code.as_ptr().cast());
        device.SetVertexShader(&shader.unwrap()).unwrap();
        let shader = device.CreatePixelShader(pixel_code.as_ptr().cast());
        device.SetPixelShader(&shader.unwrap()).unwrap();
        device.SetFVF(D3DFVF_XYZ).unwrap();
        device.SetStreamSource(0, &vertices, 0, 12).unwrap();
    }
    let encoder = CommandEncoder::new(device, [TestDevice::SIZE; 2]).unwrap();
    let mut worker = DrawWorker::new(device.clone(), encoder.state, mpsc::channel().1).unwrap();
    for object in encoder.commands.new_objects {
        worker.interleaver.objects.insert(object);
    }

    let camera = TestScene::new(device).plan.camera();
    let registers = CameraRegisters::parse(&vertex_code).unwrap();
    let draw_strip = |commands: &mut CommandBuffer, index: u32, camera| {
        let set = |start: u32, rows: &[[f32; 4]]| {
            let set = SetVertexShaderConstantF { start };
            commands.push(&Command::SetVertexShaderConstantF(
                &set,
                transmute_ref!(rows),
            ));
        };
        registers
            .write(&CameraMatrices::new(&camera), &[[F32::ZERO; 4]; 256], set)
            .unwrap();
        commands.push(&Command::DrawPrimitive(&DrawPrimitive {
            primitive_type: D3DPT_TRIANGLESTRIP.0 as u32,
            start_vertex: 4 * index,
            primitive_count: 2,
        }));
    };
    let frame = |sky_camera: Camera, world_camera: Camera| {
        let mut commands = CommandBuffer::default();
        commands.push(&Command::BeginScene(&BeginScene {}));
        commands.begin_view();
        draw_strip(&mut commands, 0, sky_camera);
        commands.split(split_draws(2, vec![]));
        commands.insert_marker(Marker::GameDraw {
            id: None,
            depth: None,
        });
        draw_strip(&mut commands, 1, world_camera);
        commands.insert_marker(Marker::BlendedEnd);
        draw_strip(&mut commands, 2, camera);
        commands.push(&Command::EndScene(&EndScene {}));
        commands
    };

    let (sin, cos) = 1_f32.to_radians().sin_cos();
    let mut before = camera;
    before.world.rotation.x_axis = [cos, 0., sin].into();
    before.world.rotation.z_axis = [-sin, 0., cos].into();
    before.world.translation = [0., 0., -0.5].into();
    let [last, now] = [(1, before), (2, camera)].map(|(number, camera)| {
        let mut plan = empty_plan(number, camera);
        plan.time = number as f64 * STEP;
        plan
    });
    let commands = frame(camera, camera);
    worker.previous_plan = Some(last);
    worker.pace = FramePacing::new();
    let time_of_third_frame = Instant::now() + Duration::from_secs_f64(3. * STEP);
    worker.pace.aim_at(time_of_third_frame);
    let prediction = worker.predict(&commands, &now).unwrap();
    let moved = prediction.plan.camera();
    let mut sky_camera = moved;
    sky_camera.world.translation = camera.world.translation;

    let mut screenshot = |draw: &dyn Fn(&mut DrawWorker)| {
        test_device.clear();
        draw(&mut worker);
        test_device.take_screenshot()
    };
    let expected = frame(sky_camera, moved);
    let expected = screenshot(&|worker| worker.interleaver.play_all(expected.commands()));
    let held = screenshot(&|worker| worker.interleaver.play_all(commands.commands()));
    assert!(expected.count_different_pixels(&held) > 100);
    assert!(
        expected == screenshot(&|worker| worker.play_extra_frame(&commands, &prediction).unwrap())
    );
}
