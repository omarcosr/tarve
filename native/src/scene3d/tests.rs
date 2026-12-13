use super::*;
use crate::protocol::Node;
use serde_json::json;

/// One rendering test at a time: each makes a GPU device and a Bevy app.
fn gpu_turn() -> std::sync::MutexGuard<'static, ()> {
    static TURN: std::sync::Mutex<()> = std::sync::Mutex::new(());
    TURN.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

fn document(entities: Value) -> Tree {
    let root: Node = serde_json::from_value(json!({
        "id": "root", "kind": "window", "style": {"width": 200, "height": 150},
        "children": [{
            "id": "scene", "kind": "scene", "style": {"width": 160, "height": 120},
            "scene3d": {"background": "#102030"},
            "children": entities,
        }],
    }))
    .unwrap();
    let mut tree = Tree::new(root);
    tree.compute(200.0, 150.0).unwrap();
    tree
}

fn box_scene() -> Value {
    json!([
        {"id": "camera", "kind": "camera", "scene3d": {"position": [0, 0, 4], "lookAt": [0, 0, 0]}},
        {"id": "sun", "kind": "light", "scene3d": {"type": "directional", "position": [2, 4, 3], "intensity": 8000}},
        {"id": "box", "kind": "mesh", "scene3d": {
            "geometry": {"type": "box", "size": [1.6, 1.6, 1.6]},
            "material": {"color": "#ff8800"},
            "rotation": [0.4, 0.6, 0],
        }},
    ])
}

/// Syncs until nothing moves or waits (pipelines compile synchronously in tests): a scene
/// that keeps rendering fails here instead of hanging.
fn settle(scenes: &mut Scenes, tree: &mut Tree) -> Vec<Value> {
    settle_on(scenes, tree, None)
}

/// `settle` with the window's renderer `graphics`.
fn settle_on(
    scenes: &mut Scenes,
    tree: &mut Tree,
    mut graphics: Option<&mut dyn Compositor>,
) -> Vec<Value> {
    let mut events = Vec::new();
    for _ in 0..12 {
        events.extend(scenes.sync(tree, graphics.as_deref_mut(), 1.0));
        if !scenes.animating() {
            return events;
        }
    }
    panic!("the scene kept rendering: {events:?}");
}

fn pixel(image: &ImageData, x: u32, y: u32) -> [u8; 4] {
    let at = ((y * image.width + x) * 4) as usize;
    image.data.data()[at..at + 4].try_into().unwrap()
}

/// What a lit orange box seen from the front looks like at the middle of the picture, apart
/// from the background at a corner.
fn assert_box_drawn(image: &ImageData) {
    let (middle, corner) = (
        pixel(image, image.width / 2, image.height / 2),
        pixel(image, 2, 2),
    );
    assert_eq!(middle[3], 255, "the box is opaque: {middle:?}");
    assert!(
        middle[0] > middle[2] + 40,
        "the box is orange (more red than blue): {middle:?}"
    );
    let difference: u32 = middle
        .iter()
        .zip(&corner)
        .map(|(a, b)| u32::from(a.abs_diff(*b)))
        .sum();
    assert!(
        difference > 120,
        "the middle ({middle:?}) is not the background ({corner:?})"
    );
}

#[test]
fn a_box_lit_and_seen_by_a_camera_renders_into_the_scene_picture() {
    let _turn = gpu_turn();
    let mut tree = document(box_scene());
    let mut scenes = Scenes::new();
    let events = settle(&mut scenes, &mut tree);
    assert!(events.is_empty(), "no errors: {events:?}");
    let image = tree.scene_frame("scene").expect("a picture for the scene");
    assert_eq!((image.width, image.height), (160, 120), "the box's size");
    assert_box_drawn(image);
}

/// Tarve's Vello device as `GpuGraphics` asks for it: the scene renders on it, as it does when
/// it shares the window's GPU.
fn vello_like_gpu() -> Gpu {
    let instance = wgpu::Instance::new(wgpu::InstanceDescriptor::new_without_display_handle());
    let adapter = pollster::block_on(instance.request_adapter(&Default::default()))
        .expect("a GPU adapter for the scene");
    let wanted =
        wgpu::Features::CLEAR_TEXTURE | wgpu::Features::PIPELINE_CACHE | wgpu::Features::SHADER_F16;
    let (device, queue) = pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor {
        label: None,
        required_features: adapter.features() & wanted,
        required_limits: wgpu::Limits::default(),
        memory_hints: wgpu::MemoryHints::MemoryUsage,
        ..Default::default()
    }))
    .expect("a GPU device");
    Gpu {
        instance,
        adapter,
        device,
        queue,
    }
}

#[test]
fn a_scene_renders_on_a_device_made_as_vellos_is() {
    let _turn = gpu_turn();
    let tree = document(box_scene());
    let mut world = world::World::new(&vello_like_gpu(), &Fault::default());
    world.sync(&tree, "scene");
    world.resize((96, 64));
    for _ in 0..12 {
        if !world.wants_render() {
            break;
        }
        world.render();
    }
    assert!(!world.wants_render(), "the scene settles");
    assert!(world.take_events().is_empty());
    let image = world.read_pixels().unwrap();
    assert_eq!((image.width, image.height), (96, 64));
    assert_box_drawn(&image);
}

/// Vello's frame on the same device draws the scene's texture where the tree paints the scene,
/// cut to the box's rounded corners: what a window on Vello shows.
#[test]
fn vello_draws_the_scene_texture_in_its_frame_cut_to_the_box() {
    use vello::{AaConfig, AaSupport, RenderParams, Renderer, RendererOptions};
    let _turn = gpu_turn();
    let gpu = vello_like_gpu();
    let root: Node = serde_json::from_value(json!({
        "id": "root", "kind": "window", "style": {"width": 64, "height": 64},
        "children": [{
            "id": "scene", "kind": "scene", "style": {"width": 64, "height": 64, "radius": 24},
            "scene3d": {"background": "#102030"}, "children": box_scene(),
        }],
    }))
    .unwrap();
    let mut tree = Tree::new(root);
    tree.compute(64.0, 64.0).unwrap();
    let mut world = world::World::new(&gpu, &Fault::default());
    world.sync(&tree, "scene");
    world.resize((64, 64));
    for _ in 0..12 {
        if !world.wants_render() {
            break;
        }
        world.render();
    }
    let image = world::texture_image(world.size());
    tree.set_scene_frame("scene", Some(image.clone()));
    let mut scene = vello::Scene::new();
    crate::glass::paint_scene(&mut tree, 1.0, (64, 64), &mut false, &mut scene);
    let mut renderer = Renderer::new(
        &gpu.device,
        RendererOptions {
            antialiasing_support: AaSupport::area_only(),
            ..Default::default()
        },
    )
    .unwrap();
    renderer.override_image(
        &image,
        Some(wgpu::TexelCopyTextureInfoBase {
            texture: world.texture().unwrap().clone(),
            mip_level: 0,
            origin: wgpu::Origin3d::ZERO,
            aspect: wgpu::TextureAspect::All,
        }),
    );
    let target = gpu.device.create_texture(&wgpu::TextureDescriptor {
        label: None,
        size: wgpu::Extent3d {
            width: 64,
            height: 64,
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: wgpu::TextureFormat::Rgba8Unorm,
        usage: wgpu::TextureUsages::STORAGE_BINDING | wgpu::TextureUsages::COPY_SRC,
        view_formats: &[],
    });
    renderer
        .render_to_texture(
            &gpu.device,
            &gpu.queue,
            &scene,
            &target.create_view(&Default::default()),
            &RenderParams {
                base_color: vello::peniko::Color::WHITE,
                width: 64,
                height: 64,
                antialiasing_method: AaConfig::Area,
            },
        )
        .unwrap();
    let pitch = 256;
    let buffer = gpu.device.create_buffer(&wgpu::BufferDescriptor {
        label: None,
        size: u64::from(pitch * 64),
        usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
        mapped_at_creation: false,
    });
    let mut encoder = gpu.device.create_command_encoder(&Default::default());
    encoder.copy_texture_to_buffer(
        target.as_image_copy(),
        wgpu::TexelCopyBufferInfo {
            buffer: &buffer,
            layout: wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(pitch),
                rows_per_image: Some(64),
            },
        },
        wgpu::Extent3d {
            width: 64,
            height: 64,
            depth_or_array_layers: 1,
        },
    );
    gpu.queue.submit([encoder.finish()]);
    buffer.slice(..).map_async(wgpu::MapMode::Read, |_| {});
    gpu.device
        .poll(wgpu::PollType::wait_indefinitely())
        .unwrap();
    let mapped = buffer.slice(..).get_mapped_range().unwrap();
    let at = |x: usize, y: usize| -> [u8; 4] {
        let offset = y * pitch as usize + x * 4;
        mapped[offset..offset + 4].try_into().unwrap()
    };
    let (middle, corner, edge) = (at(32, 32), at(1, 1), at(2, 32));
    assert!(
        middle[0] > middle[2] + 40,
        "the box in the middle: {middle:?}"
    );
    assert_eq!(
        corner, [255; 4],
        "outside the rounded corner: Vello's white"
    );
    assert!(
        edge[0] < 100 && edge[2] > edge[0],
        "the scene's dark blue background inside the box: {edge:?}"
    );
}

#[test]
fn a_still_scene_draws_no_frames_and_a_spinning_one_keeps_them_coming() {
    let _turn = gpu_turn();
    let mut tree = document(box_scene());
    let mut scenes = Scenes::new();
    settle(&mut scenes, &mut tree);
    let drawn = tree.scene_frame("scene").unwrap().data.id();
    scenes.sync(&mut tree, None, 1.0);
    assert_eq!(
        tree.scene_frame("scene").unwrap().data.id(),
        drawn,
        "nothing changed: not rendered again"
    );
    assert!(!scenes.animating());

    let mut spinning = box_scene();
    spinning[2]["scene3d"]["spin"] = json!([0, 1, 0]);
    let mut tree = document(spinning);
    let mut scenes = Scenes::new();
    for _ in 0..4 {
        scenes.sync(&mut tree, None, 1.0);
    }
    assert!(scenes.animating(), "a spin moves by itself");
}

#[test]
fn entities_under_the_pointer_hover_and_click_with_the_scene_clicked_elsewhere() {
    let _turn = gpu_turn();
    let mut tree = document(box_scene());
    let mut scenes = Scenes::new();
    settle(&mut scenes, &mut tree);
    tree.pointer_move(80.0, 60.0);
    let (events, _) = scenes.pointer_moved(&tree);
    assert_eq!(
        events,
        [json!({"type":"hover", "id":"box", "entered":true})]
    );
    scenes.pressed(&tree, Button::Left);
    let (events, _) = scenes.released(&tree, Button::Left);
    assert_eq!(events, [json!({"type":"click", "id":"box"})]);

    tree.pointer_move(6.0, 6.0);
    let (events, _) = scenes.pointer_moved(&tree);
    assert_eq!(
        events,
        [json!({"type":"hover", "id":"box", "entered":false})]
    );
    scenes.pressed(&tree, Button::Left);
    let (events, _) = scenes.released(&tree, Button::Left);
    assert_eq!(
        events,
        [json!({"type":"click", "id":"scene"})],
        "a press on no entity clicks the scene"
    );
}

#[test]
fn instances_hit_report_the_copy_index() {
    let _turn = gpu_turn();
    let mut tree = document(json!([
        {"id": "camera", "kind": "camera", "scene3d": {"position": [0, 0, 6]}},
        {"id": "sun", "kind": "light", "scene3d": {"type": "directional", "position": [0, 0, 5]}},
        {"id": "dots", "kind": "instances", "scene3d": {
            "geometry": {"type": "sphere", "radius": 0.5},
            "instances": [-1.5, 0, 0, 0, 0, 0, 1, 1.5, 0, 0, 0, 0, 0, 1],
        }},
    ]));
    let mut scenes = Scenes::new();
    let events = settle(&mut scenes, &mut tree);
    assert!(events.is_empty(), "{events:?}");
    // The second copy is right of the middle (x = 1.5 at 6 m, 50° vertical field of view).
    let x = 80.0 + 1.5 / (6.0 * (25f64).to_radians().tan()) * 60.0;
    tree.pointer_move(x, 60.0);
    let (events, _) = scenes.pointer_moved(&tree);
    assert_eq!(
        events,
        [json!({"type":"hover", "id":"dots", "entered":true, "index":1})]
    );
}

#[test]
fn an_orbit_drag_turns_the_camera_and_clicks_nothing() {
    let _turn = gpu_turn();
    let mut entities = box_scene();
    entities[0]["scene3d"]["orbit"] = json!(true);
    let mut tree = document(entities);
    let mut scenes = Scenes::new();
    settle(&mut scenes, &mut tree);
    let before = tree.scene_frame("scene").unwrap().clone();
    tree.pointer_move(20.0, 20.0);
    scenes.pointer_moved(&tree);
    scenes.pressed(&tree, Button::Left);
    tree.pointer_move(60.0, 20.0);
    let (_, redraw) = scenes.pointer_moved(&tree);
    assert!(redraw, "the turn asks for a frame");
    let (events, _) = scenes.released(&tree, Button::Left);
    assert!(events.is_empty(), "a drag is no click: {events:?}");
    scenes.sync(&mut tree, None, 1.0);
    let after = tree.scene_frame("scene").unwrap();
    assert_ne!(before.data.id(), after.data.id(), "rendered again");
    assert_ne!(
        before.data.data(),
        after.data.data(),
        "the box is seen from elsewhere"
    );
}

#[test]
fn removing_an_entity_takes_it_out_of_the_picture() {
    let _turn = gpu_turn();
    let mut tree = document(box_scene());
    let mut scenes = Scenes::new();
    settle(&mut scenes, &mut tree);
    let mut without_box = box_scene();
    without_box.as_array_mut().unwrap().pop();
    let mut tree_without = document(without_box);
    settle(&mut scenes, &mut tree_without);
    let image = tree_without.scene_frame("scene").unwrap();
    assert_eq!(
        pixel(image, 80, 60),
        pixel(image, 2, 2),
        "only the background is left"
    );
}

#[test]
fn a_translucent_background_reads_back_as_its_css_colour() {
    let _turn = gpu_turn();
    let root: Node = serde_json::from_value(json!({
        "id": "root", "kind": "window", "style": {"width": 64, "height": 64},
        "children": [{
            "id": "scene", "kind": "scene", "style": {"width": 32, "height": 32},
            "scene3d": {"background": "rgba(128, 64, 32, 0.5)"},
            "children": [{"id": "camera", "kind": "camera", "scene3d": {"position": [0, 0, 4]}}],
        }],
    }))
    .unwrap();
    let mut tree = Tree::new(root);
    tree.compute(64.0, 64.0).unwrap();
    let mut scenes = Scenes::new();
    settle(&mut scenes, &mut tree);
    let corner = pixel(tree.scene_frame("scene").unwrap(), 2, 2);
    let expected = [128u8, 64, 32, 128];
    assert!(
        corner.iter().zip(expected).all(|(a, b)| a.abs_diff(b) <= 2),
        "{corner:?} is not {expected:?} (straight alpha)"
    );
}

#[test]
fn a_scene_larger_than_the_gpu_allows_is_not_rendered_again_while_still() {
    let _turn = gpu_turn();
    let root: Node = serde_json::from_value(json!({
        "id": "root", "kind": "window", "style": {"width": 12000, "height": 20},
        "children": [{
            "id": "scene", "kind": "scene", "style": {"width": 12000, "height": 4},
            "scene3d": {"background": "#102030"},
            "children": [{"id": "camera", "kind": "camera", "scene3d": {"position": [0, 0, 4]}}],
        }],
    }))
    .unwrap();
    let mut tree = Tree::new(root);
    tree.compute(12000.0, 20.0).unwrap();
    let mut scenes = Scenes::new();
    // 48,000 device pixels wide: past any GPU's texture size limit.
    for _ in 0..12 {
        scenes.sync(&mut tree, None, 4.0);
        if !scenes.animating() {
            break;
        }
    }
    let drawn = tree.scene_frame("scene").unwrap().data.id();
    scenes.sync(&mut tree, None, 4.0);
    assert_eq!(
        tree.scene_frame("scene").unwrap().data.id(),
        drawn,
        "nothing changed: not rendered again"
    );
}

/// The scenes' own device (no window renderer to share) lost, as a driver reset leaves it: the
/// next GPU work on it finds it lost.
fn lose_own_device(scenes: &Scenes) {
    let Backend::Own(gpu, _) = &scenes.backend else {
        panic!("the scene renders on a device of its own");
    };
    gpu.device.destroy();
}

/// The box moved `x` to the right: rendered again with the meshes and materials it has.
fn moved_box(x: f64) -> Tree {
    let mut entities = box_scene();
    entities[2]["scene3d"]["position"] = json!([x, 0, 0]);
    document(entities)
}

#[test]
fn a_scene_whose_own_device_is_lost_renders_again_unreported() {
    let _turn = gpu_turn();
    let mut tree = document(box_scene());
    let mut scenes = Scenes::new();
    settle(&mut scenes, &mut tree);
    lose_own_device(&scenes);
    // The move renders on the lost device first.
    let mut moved = moved_box(0.1);
    let events = settle(&mut scenes, &mut moved);
    assert!(events.is_empty(), "the loss is not reported: {events:?}");
    assert_box_drawn(moved.scene_frame("scene").expect("a picture again"));
}

#[test]
fn a_scene_device_lost_each_time_it_is_made_is_reported_once_and_not_made_again() {
    let _turn = gpu_turn();
    let mut tree = document(box_scene());
    let mut scenes = Scenes::new();
    settle(&mut scenes, &mut tree);
    let mut reported = Vec::new();
    for x in [0.1, -0.1, 0.1, -0.1] {
        assert!(
            reported.is_empty(),
            "reported before giving up: {reported:?}"
        );
        lose_own_device(&scenes);
        // A remake rendering on a slow (software) GPU can outlast the window after which
        // remakes are forgiven (tests.rs covers that decay): these losses come in a row.
        if let Some(at) = scenes.own_remade_at.as_mut() {
            *at = Instant::now();
        }
        tree = moved_box(x);
        reported = settle(&mut scenes, &mut tree);
    }
    assert_eq!(reported.len(), 1, "{reported:?}");
    assert_eq!(
        (&reported[0]["id"], &reported[0]["event"]),
        (&json!("scene"), &json!("error"))
    );
    assert!(tree.scene_frame("scene").is_none(), "it paints nothing");
    assert!(settle(&mut scenes, &mut tree).is_empty(), "reported once");
    assert!(
        tree.scene_frame("scene").is_none(),
        "no device made to be lost again"
    );
}

/// The scene's world made again on its own device, `fault` coming as it starts (before the
/// scenes take the device's callbacks back), then the box moved off the middle of the picture.
fn fault_as_the_world_is_made(fault: fn(&wgpu::Device)) {
    let _turn = gpu_turn();
    let mut tree = document(box_scene());
    let mut scenes = Scenes::new();
    settle(&mut scenes, &mut tree);
    let Backend::Own(gpu, own) = &scenes.backend else {
        panic!("the scene renders on a device of its own");
    };
    let world = world::World::new(gpu, own);
    fault(&gpu.device);
    scenes.backend.take_back(None);
    scenes.slots.get_mut("scene").expect("its slot").world = Some(world);
    let mut moved = moved_box(2.5);
    let events = settle(&mut scenes, &mut moved);
    assert!(events.is_empty(), "the fault is not reported: {events:?}");
    let image = moved.scene_frame("scene").expect("a picture again");
    let middle = pixel(image, image.width / 2, image.height / 2);
    assert!(
        middle[2] > middle[0],
        "the box moved off the middle: {middle:?}"
    );
}

#[test]
fn a_scene_whose_device_is_lost_as_its_world_is_made_renders_again_unreported() {
    fault_as_the_world_is_made(|device| {
        device.destroy();
        // The loss is told at the device's next maintenance, to the callback it has then.
        let _ = device.poll(wgpu::PollType::wait_indefinitely());
    });
}

/// A buffer mappable both ways: a validation error nothing captures.
fn uncaptured_error(device: &wgpu::Device) {
    drop(device.create_buffer(&wgpu::BufferDescriptor {
        label: None,
        size: 4,
        usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::MAP_WRITE,
        mapped_at_creation: false,
    }));
}

#[test]
fn a_scene_whose_device_errs_as_its_world_is_made_renders_again_unreported() {
    fault_as_the_world_is_made(uncaptured_error);
}

#[test]
fn a_scene_whose_device_is_lost_as_its_world_start_panics_renders_again() {
    let _turn = gpu_turn();
    let mut tree = document(box_scene());
    let mut scenes = Scenes::new();
    settle(&mut scenes, &mut tree);
    let Backend::Own(gpu, own) = &scenes.backend else {
        panic!("the scene renders on a device of its own");
    };
    // A start that panics after its device was lost, once Bevy's renderer had started.
    let made = guard(|| -> world::World {
        let world = world::World::new(gpu, own);
        gpu.device.destroy();
        let _ = gpu.device.poll(wgpu::PollType::wait_indefinitely());
        drop(world);
        panic!("the 3D renderer panicked");
    });
    scenes.backend.take_back(None);
    // What the scenes do with a start that failed.
    scenes.slots.get_mut("scene").expect("its slot").fail(
        "scene",
        &mut tree,
        None,
        &mut Vec::new(),
        made.err().expect("the start panicked"),
    );
    let events = settle(&mut scenes, &mut tree);
    assert!(events.is_empty(), "no other error: {events:?}");
    assert_box_drawn(tree.scene_frame("scene").expect("a picture again"));
}

#[test]
fn a_scene_whose_world_start_panics_before_taking_its_own_devices_callbacks_hears_of_its_loss() {
    let _turn = gpu_turn();
    let mut tree = document(box_scene());
    let mut scenes = Scenes::new();
    settle(&mut scenes, &mut tree);
    let Backend::Own(gpu, _) = &scenes.backend else {
        panic!("the scene renders on a device of its own");
    };
    // A start that panics once Bevy's renderer has put in its callbacks, before the world takes
    // them.
    let made = guard(|| -> world::World {
        gpu.device.set_device_lost_callback(|_, _| {});
        gpu.device.on_uncaptured_error(Arc::new(|_| {}));
        panic!("the 3D renderer panicked");
    });
    scenes.backend.take_back(None);
    // What the scenes do with a start that failed.
    scenes.slots.get_mut("scene").expect("its slot").fail(
        "scene",
        &mut tree,
        None,
        &mut Vec::new(),
        made.err().expect("the start panicked"),
    );
    lose_own_device(&scenes);
    let events = settle(&mut scenes, &mut tree);
    assert!(events.is_empty(), "the loss is not reported: {events:?}");
    assert_box_drawn(
        tree.scene_frame("scene")
            .expect("made again on a new device: drawn"),
    );
}

/// The window's renderer on `gpu` whose fault handlers tell it of the device's loss.
struct Watched {
    gpu: Gpu,
    lost: Arc<std::sync::atomic::AtomicBool>,
}

impl Compositor for Watched {
    fn scene_gpu(&self) -> Option<Gpu> {
        Some(self.gpu.clone())
    }

    fn set_scene_texture(&mut self, _: &ImageData, _: Option<wgpu::Texture>) {}

    fn scene_texture_drawn(&mut self, _: &ImageData) {}

    fn restore_fault_handlers(&self) {
        let lost = self.lost.clone();
        self.gpu.device.set_device_lost_callback(move |_, _| {
            lost.store(true, std::sync::atomic::Ordering::SeqCst);
        });
    }
}

#[test]
fn a_world_failing_to_start_on_the_windows_gpu_gives_the_window_its_fault_handlers_back() {
    let _turn = gpu_turn();
    let window = Watched {
        gpu: vello_like_gpu(),
        lost: Arc::default(),
    };
    window.restore_fault_handlers();
    // The callbacks a start that then failed put in.
    drop(world::World::new(&window.gpu, &Fault::default()));
    Backend::Shared(window.gpu.clone()).take_back(Some(&window));
    window.gpu.device.destroy();
    let _ = window.gpu.device.poll(wgpu::PollType::wait_indefinitely());
    assert!(
        window.lost.load(std::sync::atomic::Ordering::SeqCst),
        "the window hears of its device's loss"
    );
}

#[test]
fn an_entity_hovered_while_its_scene_is_made_again_is_left_when_the_pointer_leaves_it() {
    let _turn = gpu_turn();
    let mut tree = document(box_scene());
    let mut scenes = Scenes::new();
    settle(&mut scenes, &mut tree);
    let hover = |entered: bool| [json!({"type":"hover", "id":"box", "entered":entered})];
    tree.pointer_move(80.0, 60.0);
    assert_eq!(scenes.pointer_moved(&tree).0, hover(true));

    // Its own device lost: the scene is made again on a new one.
    lose_own_device(&scenes);
    tree = moved_box(0.1);
    settle(&mut scenes, &mut tree);
    tree.pointer_move(81.0, 60.0);
    assert!(
        scenes.pointer_moved(&tree).0.is_empty(),
        "still on the box: no second enter"
    );
    tree.pointer_move(6.0, 6.0);
    assert_eq!(scenes.pointer_moved(&tree).0, hover(false));

    // The window's graphics given back (a driver reset) and the scene made again.
    tree.pointer_move(80.0, 60.0);
    assert_eq!(scenes.pointer_moved(&tree).0, hover(true));
    scenes.release(&mut tree);
    settle(&mut scenes, &mut tree);
    tree.pointer_move(6.0, 6.0);
    assert_eq!(scenes.pointer_moved(&tree).0, hover(false));
}

/// The scene box written again with `style` (its entities stay).
fn restyle(tree: &mut Tree, style: Value) {
    let node: Node = serde_json::from_value(json!({
        "id": "scene", "kind": "scene", "style": style, "scene3d": {"background": "#102030"},
    }))
    .unwrap();
    tree.patch(vec![node]).unwrap();
    tree.compute(200.0, 150.0).unwrap();
}

#[test]
fn a_scene_collapsed_and_shown_again_at_its_size_shows_its_picture() {
    let _turn = gpu_turn();
    let mut tree = document(box_scene());
    let mut scenes = Scenes::new();
    settle(&mut scenes, &mut tree);
    restyle(&mut tree, json!({"width": 0, "height": 120}));
    settle(&mut scenes, &mut tree);
    restyle(&mut tree, json!({"width": 160, "height": 120}));
    settle(&mut scenes, &mut tree);
    assert_box_drawn(tree.scene_frame("scene").expect("its picture is back"));
}

#[test]
fn picking_finds_the_entity_drawn_under_the_pointer_in_a_moved_box() {
    let _turn = gpu_turn();
    let mut tree = document(box_scene());
    restyle(
        &mut tree,
        json!({"width": 160, "height": 120, "transform": {"x": 60}}),
    );
    let mut scenes = Scenes::new();
    settle(&mut scenes, &mut tree);
    // The box's middle shows 60 px right of where layout put it.
    tree.pointer_move(140.0, 60.0);
    let (events, _) = scenes.pointer_moved(&tree);
    assert_eq!(
        events,
        [json!({"type":"hover", "id":"box", "entered":true})]
    );
}

#[test]
fn a_model_that_cannot_load_reports_an_error() {
    let _turn = gpu_turn();
    let mut tree = document(json!([
        {"id": "camera", "kind": "camera", "scene3d": {"position": [0, 0, 4]}},
        {"id": "ship", "kind": "model", "src": "Z:/missing/ship.glb", "scene3d": {}},
    ]));
    let mut scenes = Scenes::new();
    let mut events = Vec::new();
    for _ in 0..200 {
        events.extend(scenes.sync(&mut tree, None, 1.0));
        if events.iter().any(|event| event["id"] == "ship") {
            break;
        }
        // The file is read on Bevy's IO threads: the next sync looks again.
        std::thread::yield_now();
    }
    let error = events
        .iter()
        .find(|event| event["id"] == "ship")
        .expect("the model reports");
    assert_eq!(error["type"], "scene");
    assert_eq!(error["event"], "error");
    assert!(
        error["message"]
            .as_str()
            .is_some_and(|message| !message.is_empty())
    );
}

/// The window's renderer on Vello's GPU as scenes see it: the textures it draws, by the image
/// each stands for.
struct Vello {
    gpu: Gpu,
    textures: HashMap<u64, wgpu::Texture>,
}

impl Compositor for Vello {
    fn scene_gpu(&self) -> Option<Gpu> {
        Some(self.gpu.clone())
    }

    fn set_scene_texture(&mut self, image: &ImageData, texture: Option<wgpu::Texture>) {
        match texture {
            Some(texture) => self.textures.insert(image.data.id(), texture),
            None => self.textures.remove(&image.data.id()),
        };
    }

    fn scene_texture_drawn(&mut self, _: &ImageData) {}

    fn restore_fault_handlers(&self) {}
}

#[test]
fn a_scene_whose_world_errs_as_it_is_made_on_the_windows_gpu_reports_it_and_lets_go() {
    world_errs_as_it_is_made_on_the_windows_gpu(false);
}

#[test]
fn a_hidden_scene_whose_world_errs_as_it_is_made_on_the_windows_gpu_reports_it_unshown() {
    world_errs_as_it_is_made_on_the_windows_gpu(true);
}

/// A scene on a `Vello` (`collapsed`: its box then emptied, so that it renders nothing) whose
/// world is made again, an error coming as it starts: what is reported and what Vello holds.
fn world_errs_as_it_is_made_on_the_windows_gpu(collapsed: bool) {
    let _turn = gpu_turn();
    let mut tree = document(box_scene());
    let mut vello = Vello {
        gpu: vello_like_gpu(),
        textures: HashMap::new(),
    };
    let mut scenes = Scenes::new();
    settle_on(&mut scenes, &mut tree, Some(&mut vello));
    if collapsed {
        restyle(&mut tree, json!({"width": 0, "height": 120}));
        settle_on(&mut scenes, &mut tree, Some(&mut vello));
    }
    // The error comes before the scenes take the device's callbacks back.
    let world = world::World::new(&vello.gpu, &Fault::default());
    uncaptured_error(&vello.gpu.device);
    scenes.backend.take_back(Some(&vello));
    scenes.slots.get_mut("scene").expect("its slot").world = Some(world);
    let events = settle_on(&mut scenes, &mut tree, Some(&mut vello));
    assert_eq!(events.len(), 1, "{events:?}");
    assert_eq!(
        (&events[0]["id"], &events[0]["event"]),
        (&json!("scene"), &json!("error"))
    );
    assert!(
        events[0]["message"]
            .as_str()
            .is_some_and(|message| message.contains("Validation")),
        "it names the validation error: {events:?}"
    );
    assert!(
        vello.textures.is_empty(),
        "Vello no longer holds the failed scene's texture"
    );
    assert!(tree.scene_frame("scene").is_none(), "it paints nothing");
}

#[test]
fn a_failed_scene_lets_go_of_its_texture_and_registers_one_again_on_a_new_gpu() {
    fail_then_swap_gpu(true);
}

#[test]
fn a_new_gpu_handed_over_without_a_release_is_rendered_on() {
    fail_then_swap_gpu(false);
}

/// A scene rendered on a `Vello` fails, then the window's renderer comes back on a new GPU
/// (`release`: its scenes let go of first, as runtime.rs does after a driver reset): what
/// Vello holds and draws at each step.
fn fail_then_swap_gpu(release: bool) {
    let _turn = gpu_turn();
    let mut tree = document(box_scene());
    let mut vello = Vello {
        gpu: vello_like_gpu(),
        textures: HashMap::new(),
    };
    let mut scenes = Scenes::new();
    let events = settle_on(&mut scenes, &mut tree, Some(&mut vello));
    assert!(events.is_empty(), "no errors: {events:?}");
    let drawn = tree.scene_frame("scene").expect("its picture").data.id();
    assert_eq!(
        vello.textures.keys().collect::<Vec<_>>(),
        [&drawn],
        "Vello draws the scene's texture as its picture"
    );

    // What every failure of the 3D renderer does to the scene (a Bevy panic, a lost read).
    let mut events = Vec::new();
    scenes.slots.get_mut("scene").unwrap().fail(
        "scene",
        &mut tree,
        Some(&mut vello),
        &mut events,
        "the 3D renderer panicked".into(),
    );
    assert_eq!(events.len(), 1, "the error is reported: {events:?}");
    assert!(
        vello.textures.is_empty(),
        "Vello no longer holds the failed scene's texture"
    );
    assert!(tree.scene_frame("scene").is_none(), "it paints nothing");
    settle_on(&mut scenes, &mut tree, Some(&mut vello));
    assert!(vello.textures.is_empty(), "and registers none while failed");
    assert!(tree.scene_frame("scene").is_none());

    // On a new wgpu instance, as the window's renderer makes: the scene renders again.
    if release {
        scenes.release(&mut tree);
    }
    vello.gpu = vello_like_gpu();
    let events = settle_on(&mut scenes, &mut tree, Some(&mut vello));
    assert!(events.is_empty(), "no errors: {events:?}");
    let image = tree.scene_frame("scene").expect("its picture is back");
    let world = scenes.slots["scene"].world.as_ref().unwrap();
    assert_eq!(
        vello.textures.get(&image.data.id()),
        world.texture(),
        "Vello draws the new texture as its picture"
    );
    assert_eq!(vello.textures.len(), 1, "and that one alone");
    assert_box_drawn(&world.read_pixels().unwrap());
}

#[test]
fn a_failed_scene_tries_again_when_the_app_changes_its_settings_or_entities_not_its_box_style() {
    let _turn = gpu_turn();
    let mut tree = document(box_scene());
    let mut scenes = Scenes::new();
    settle(&mut scenes, &mut tree);
    let fail = |scenes: &mut Scenes, tree: &mut Tree| {
        scenes.slots.get_mut("scene").expect("its slot").fail(
            "scene",
            tree,
            None,
            &mut Vec::new(),
            "the 3D renderer panicked".into(),
        );
    };
    let patch = |tree: &mut Tree, node: Value| {
        tree.patch(vec![serde_json::from_value(node).unwrap()])
            .unwrap();
        tree.compute(200.0, 150.0).unwrap();
    };

    fail(&mut scenes, &mut tree);
    assert!(settle(&mut scenes, &mut tree).is_empty());
    assert!(
        tree.scene_frame("scene").is_none(),
        "unchanged: not tried again"
    );
    // Its box resized each frame, as a signal animating its style sets it.
    for width in [150, 140] {
        tree.set_nodes(vec![
            serde_json::from_value(json!({"id": "scene", "style": {"width": width}})).unwrap(),
        ])
        .unwrap();
        tree.compute(200.0, 150.0).unwrap();
        assert!(settle(&mut scenes, &mut tree).is_empty());
        assert!(
            tree.scene_frame("scene").is_none(),
            "only its box's style changed: not tried again"
        );
    }
    patch(
        &mut tree,
        json!({
            "id": "scene", "kind": "scene", "style": {"width": 160, "height": 120},
            "scene3d": {"background": "#203040"},
        }),
    );
    assert!(settle(&mut scenes, &mut tree).is_empty());
    assert_box_drawn(tree.scene_frame("scene").expect("its props changed: drawn"));

    fail(&mut scenes, &mut tree);
    let mut moved = box_scene()[2].clone();
    moved["scene3d"]["position"] = json!([0.1, 0, 0]);
    patch(&mut tree, moved);
    assert!(settle(&mut scenes, &mut tree).is_empty());
    assert_box_drawn(tree.scene_frame("scene").expect("an entity changed: drawn"));
}

#[test]
fn a_texture_that_cannot_load_reports_an_error_and_its_mesh_draws_untextured() {
    let _turn = gpu_turn();
    let garbled =
        std::env::temp_dir().join(format!("tarve-scene3d-garbled-{}.png", std::process::id()));
    std::fs::write(&garbled, b"not a png").unwrap();
    let mut entities = box_scene();
    entities[2]["scene3d"]["material"]["texture"] = json!("Z:/missing/wood.png");
    entities.as_array_mut().unwrap().push(json!(
        {"id": "dots", "kind": "instances", "scene3d": {
            "geometry": {"type": "box", "size": [0.1, 0.1, 0.1]},
            "material": {"texture": garbled.to_str().unwrap()},
            // Out of the camera's view: the middle of the picture stays the box's.
            "instances": [40, 0, 0, 0, 0, 0, 1],
        }}
    ));
    let mut tree = document(entities);
    let mut scenes = Scenes::new();
    let mut events = Vec::new();
    // The files are read on Bevy's IO threads: syncs until both report, then until the scene
    // settles, which takes syncs, not time.
    let deadline = Instant::now() + std::time::Duration::from_secs(30);
    while events.len() < 2 {
        events.extend(scenes.sync(&mut tree, None, 1.0));
        assert!(Instant::now() < deadline, "no report: {events:?}");
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    events.extend(settle(&mut scenes, &mut tree));
    let _ = std::fs::remove_file(&garbled);
    for id in ["box", "dots"] {
        let error = events
            .iter()
            .find(|event| event["id"] == id)
            .unwrap_or_else(|| panic!("{id} reports its texture: {events:?}"));
        assert_eq!(error["type"], "scene");
        assert_eq!(error["event"], "error");
        assert!(
            error["message"]
                .as_str()
                .is_some_and(|message| !message.is_empty())
        );
    }
    assert_eq!(events.len(), 2, "each reports once: {events:?}");
    assert_box_drawn(tree.scene_frame("scene").expect("a picture for the scene"));
}

/// Khronos' Fox: a skinned glTF with three animation clips.
const FOX: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../examples/assets/models/Fox.glb"
);

/// Whether a pixel is `document`'s background, #102030.
fn is_background(pixel: &[u8]) -> bool {
    pixel
        .iter()
        .zip([0x10, 0x20, 0x30, 0xff])
        .map(|(a, b)| u32::from(a.abs_diff(b)))
        .sum::<u32>()
        <= 24
}

/// The pixels of a rendered picture (its corner is the background) that are not the background.
fn drawn_pixels(image: &ImageData) -> usize {
    if !is_background(&pixel(image, 2, 2)) {
        return 0;
    }
    image
        .data
        .data()
        .as_chunks::<4>()
        .0
        .iter()
        .filter(|pixel| !is_background(pixel.as_slice()))
        .count()
}

#[test]
fn a_skinned_animated_model_spawns_draws_and_moves() {
    let _turn = gpu_turn();
    let mut tree = document(json!([
        {"id": "camera", "kind": "camera", "scene3d": {"position": [0, 1, 4], "lookAt": [0, 0.7, 0]}},
        {"id": "sun", "kind": "light", "scene3d": {"type": "directional", "position": [2, 4, 3], "intensity": 8000}},
        {"id": "fox", "kind": "model", "src": FOX, "scene3d": {"scale": 0.02, "animation": {"clip": "Run"}}},
    ]));
    let mut scenes = Scenes::new();
    let mut events = Vec::new();
    // Read on Bevy's IO threads, then spawned and posed by later renders.
    let deadline = Instant::now() + std::time::Duration::from_secs(30);
    let drawn = loop {
        events.extend(scenes.sync(&mut tree, None, 1.0));
        assert!(
            !events.iter().any(|event| event["event"] == "error"),
            "{events:?}"
        );
        if let Some(image) = tree.scene_frame("scene")
            && drawn_pixels(image) > 160 * 120 / 50
        {
            break image.data.data().to_vec();
        }
        assert!(
            Instant::now() < deadline,
            "the fox never showed: {events:?}"
        );
        std::thread::sleep(std::time::Duration::from_millis(10));
    };
    assert_eq!(
        events,
        [
            json!({"type": "scene", "id": "fox", "event": "loaded", "clips": ["Survey", "Walk", "Run"]})
        ]
    );
    assert!(scenes.animating(), "a playing clip keeps frames coming");
    // Frames a running fox draws over a second (Bevy's clock lags its renders by one).
    let moved = (0..30).any(|_| {
        std::thread::sleep(std::time::Duration::from_millis(30));
        scenes.sync(&mut tree, None, 1.0);
        let image = tree.scene_frame("scene").unwrap();
        assert!(
            drawn_pixels(image) > 160 * 120 / 50,
            "the fox stays in view"
        );
        image.data.data() != drawn.as_slice()
    });
    assert!(moved, "the running fox moved");
}

#[test]
#[ignore]
#[expect(clippy::print_stdout, reason = "benchmark: its output is the result")]
fn measure_ten_thousand_instances() {
    let _turn = gpu_turn();
    let mut copies = Vec::new();
    for i in 0..10_000 {
        let (x, y) = ((i % 100) as f64 * 0.3 - 15.0, (i / 100) as f64 * 0.3 - 15.0);
        copies.extend([x, y, 0.0, 0.0, 0.0, 0.0, 1.0]);
    }
    let tree = document(json!([
        {"id": "camera", "kind": "camera", "scene3d": {"position": [0, 0, 40]}},
        {"id": "sun", "kind": "light", "scene3d": {"type": "directional", "position": [1, 2, 3]}},
        {"id": "dots", "kind": "instances", "scene3d": {
            "geometry": {"type": "box", "size": [0.2, 0.2, 0.2]}, "spin": [0, 0.5, 0],
            "instances": copies,
        }},
    ]));
    let gpu = vello_like_gpu();
    let mut world = world::World::new(&gpu, &Fault::default());
    let started = Instant::now();
    world.sync(&tree, "scene");
    println!("sync 10k: {:?}", started.elapsed());
    world.resize((1280, 720));
    for _ in 0..10 {
        world.render();
    }
    let _ = gpu.device.poll(wgpu::PollType::wait_indefinitely());
    let started = Instant::now();
    for _ in 0..60 {
        world.render();
        let _ = gpu.device.poll(wgpu::PollType::wait_indefinitely());
    }
    println!("render 10k x60: {:?} per frame", started.elapsed() / 60);
}

#[test]
fn scene3d_props_read_the_contract_defaults_and_values() {
    let node: Node = serde_json::from_value(json!({
        "id": "m", "kind": "mesh",
        "scene3d": {
            "position": [1, 2, 3], "scale": 2, "spin": [0, 1, 0],
            "transition": {"duration": 300, "easing": "ease-out"},
            "geometry": {"type": "torus", "radius": 1, "tube": 0.25},
            "material": {"color": "red", "opacity": 0.5, "emissive": "#00ff00"},
        },
    }))
    .unwrap();
    let entity = props::entity(&node).unwrap();
    assert_eq!(entity.common.position, [1.0, 2.0, 3.0]);
    assert_eq!(entity.common.scale, [2.0; 3]);
    assert_eq!(entity.common.rotation, None);
    assert!(entity.common.visible);
    let transition = entity.common.transition.unwrap();
    assert_eq!(
        (transition.seconds, transition.easing),
        (0.3, props::Easing::EaseOut)
    );
    let props::Kind::Mesh(geometry, material) = entity.kind else {
        panic!("a mesh");
    };
    assert_eq!(
        geometry,
        props::Geometry::Torus {
            radius: 1.0,
            tube: 0.25
        }
    );
    assert_eq!(material.color, [1.0, 0.0, 0.0, 1.0]);
    assert_eq!(material.opacity, 0.5);
    assert_eq!(material.emissive, [0.0, 1.0, 0.0, 1.0]);
    let settings = props::Settings::read(&json!({}));
    assert_eq!(
        (
            settings.msaa,
            settings.tonemapping,
            settings.bloom,
            settings.background
        ),
        (4, true, false, [0.0; 4])
    );
}

#[test]
fn eased_transitions_start_and_end_where_they_should() {
    for easing in [
        props::Easing::Linear,
        props::Easing::Ease,
        props::Easing::EaseIn,
        props::Easing::EaseOut,
        props::Easing::EaseInOut,
    ] {
        assert!(easing.at(0.0).abs() < 1e-3, "{easing:?} starts at 0");
        assert!((easing.at(1.0) - 1.0).abs() < 1e-3, "{easing:?} ends at 1");
    }
    // CSS `ease-in` is slow at first, `ease-out` fast.
    assert!(props::Easing::EaseIn.at(0.25) < 0.25);
    assert!(props::Easing::EaseOut.at(0.25) > 0.25);
}

#[test]
fn an_orbit_keeps_its_distance_and_a_fling_slows_to_a_stop() {
    use bevy::math::Vec3;
    let mut orbit = orbit::Orbit::new(Vec3::new(0.0, 0.0, 5.0), Vec3::ZERO, 1.0, 10.0, 0.0);
    let start = orbit.eye();
    assert!((start - Vec3::new(0.0, 0.0, 5.0)).length() < 1e-4);
    orbit.turn(100.0, 0.0, 400.0, 0.0);
    orbit.turn(100.0, 0.0, 400.0, 0.016);
    assert!(
        (orbit.eye().length() - 5.0).abs() < 1e-4,
        "turning keeps the distance"
    );
    orbit.release(0.02);
    assert!(orbit.moving(), "a quick release keeps turning");
    for _ in 0..600 {
        orbit.advance(1.0 / 60.0);
    }
    assert!(!orbit.moving(), "and slows to a stop");
    orbit.zoom(-10_000.0);
    assert_eq!(orbit.distance, 1.0, "the wheel stops at minDistance");
    orbit.zoom(10_000.0);
    assert_eq!(orbit.distance, 10.0, "and at maxDistance");
}
