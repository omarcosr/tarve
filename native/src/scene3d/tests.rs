use super::*;
use crate::protocol::Node;
use crate::renderer::occlusion_tests::gpu_turn;
use serde_json::{Value, json};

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

/// The frames a scene may take to settle. Those that wait for pipelines or files do not count:
/// Bevy loads its shaders on its own threads, so how many pass meanwhile is the machine's speed.
struct Frames {
    drawn: usize,
    deadline: Instant,
}

impl Frames {
    fn new() -> Self {
        Self {
            drawn: 0,
            deadline: Instant::now() + std::time::Duration::from_secs(30),
        }
    }

    /// Counts a frame just rendered; false once the scene took more than one that settles does.
    fn allow(&mut self, waiting: bool) -> bool {
        if waiting {
            std::thread::sleep(std::time::Duration::from_millis(1));
        } else {
            self.drawn += 1;
        }
        self.drawn < 12 && Instant::now() < self.deadline
    }
}

/// Syncs until nothing moves or waits: a scene that keeps rendering fails here instead of
/// hanging.
fn settle(scenes: &mut Scenes, tree: &mut Tree) -> Vec<Event> {
    settle_on(scenes, tree, None)
}

/// `settle` with the window's renderer `graphics`.
fn settle_on(
    scenes: &mut Scenes,
    tree: &mut Tree,
    mut graphics: Option<&mut dyn Compositor>,
) -> Vec<Event> {
    let mut events = Vec::new();
    let mut frames = Frames::new();
    loop {
        events.extend(scenes.sync(tree, graphics.as_deref_mut(), 1.0));
        if !scenes.animating() {
            return events;
        }
        let waiting = scenes.waiting();
        assert!(
            frames.allow(waiting),
            "the scene kept rendering (waiting: {waiting}): {events:?}"
        );
    }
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
    gpu_with(wgpu::Limits::default())
}

/// A device as `vello_like_gpu`'s, held to `limits`.
fn gpu_with(limits: wgpu::Limits) -> Gpu {
    let instance = wgpu::Instance::new(wgpu::InstanceDescriptor {
        backend_options: wgpu::BackendOptions::from_env_or_default(),
        ..wgpu::InstanceDescriptor::new_without_display_handle()
    });
    let adapter = pollster::block_on(instance.request_adapter(&Default::default()))
        .expect("a GPU adapter for the scene");
    let wanted = wgpu::Features::CLEAR_TEXTURE
        | wgpu::Features::PIPELINE_CACHE
        | wgpu::Features::SHADER_F16
        | SCENE_FEATURES;
    let (device, queue) = pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor {
        label: None,
        required_features: adapter.features() & wanted,
        required_limits: limits,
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
    render_still(&mut world);
    assert!(world.take_events().is_empty());
    let image = world.read_pixels().unwrap();
    assert_eq!((image.width, image.height), (96, 64));
    assert_box_drawn(&image);
}

#[test]
fn a_scene_with_bloom_renders_without_a_gpu_error_on_a_device_made_as_vellos_is() {
    let _turn = gpu_turn();
    let root: Node = serde_json::from_value(json!({
        "id": "root", "kind": "window", "style": {"width": 200, "height": 150},
        "children": [{
            "id": "scene", "kind": "scene", "style": {"width": 160, "height": 120},
            "scene3d": {"background": "#102030", "bloom": true},
            "children": box_scene(),
        }],
    }))
    .unwrap();
    let mut tree = Tree::new(root);
    tree.compute(200.0, 150.0).unwrap();
    let fault = Fault::default();
    let mut world = world::World::new(&vello_like_gpu(), &fault);
    world.sync(&tree, "scene");
    world.resize((96, 64));
    render_still(&mut world);
    assert_eq!(fault.cause(), None, "no GPU error");
    assert_box_drawn(&world.read_pixels().unwrap());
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
    render_still(&mut world);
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

/// What every primitive of the meshes `FOX`'s nodes place adds up to, read from the file's own
/// JSON chunk: `count` gives a primitive's share from the file and its accessors' counts.
fn fox_sum(count: impl Fn(&Value, &dyn Fn(&Value) -> usize) -> usize) -> usize {
    let bytes = std::fs::read(FOX).unwrap();
    let length = u32::from_le_bytes(bytes[12..16].try_into().unwrap()) as usize;
    let gltf: Value = serde_json::from_slice(&bytes[20..20 + length]).unwrap();
    let accessor = |index: &Value| {
        gltf["accessors"][index.as_u64().unwrap() as usize]["count"]
            .as_u64()
            .unwrap() as usize
    };
    gltf["nodes"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|node| node["mesh"].as_u64())
        .flat_map(|mesh| {
            gltf["meshes"][mesh as usize]["primitives"]
                .as_array()
                .unwrap()
                .clone()
        })
        .map(|primitive| count(&primitive, &accessor))
        .sum()
}

/// The vertices of every mesh `FOX`'s nodes place.
fn fox_vertex_count() -> usize {
    fox_sum(|primitive, count| count(&primitive["attributes"]["POSITION"]))
}

/// The triangles of `FOX`'s triangle-list primitives (glTF's default mode, 4): a third of their
/// indices, or of their vertices without.
fn fox_triangle_count() -> usize {
    fox_sum(|primitive, count| {
        if primitive["mode"].as_u64().unwrap_or(4) != 4 {
            return 0;
        }
        match primitive.get("indices") {
            Some(indices) => count(indices) / 3,
            None => count(&primitive["attributes"]["POSITION"]) / 3,
        }
    })
}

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
        [json!({
            "type": "scene", "id": "fox", "event": "loaded", "clips": ["Survey", "Walk", "Run"],
            "vertices": fox_vertex_count(), "triangles": fox_triangle_count(),
        })]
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

/// The fox under `scene3d` (plus a camera and a light), once it shows: the summed red and green
/// of its drawn pixels.
fn fox_colour(scenes: &mut Scenes, tree: &mut Tree, fox: Value) -> (u64, u64) {
    let node: Node = serde_json::from_value(fox).unwrap();
    tree.patch(vec![node]).unwrap();
    tree.compute(200.0, 150.0).unwrap();
    let deadline = Instant::now() + std::time::Duration::from_secs(30);
    let mut events = Vec::new();
    let mut last = None;
    loop {
        events.extend(scenes.sync(tree, None, 1.0));
        assert!(
            !events.iter().any(|event| event["event"] == "error"),
            "{events:?}"
        );
        if let Some(image) = tree.scene_frame("scene")
            && drawn_pixels(image) > 160 * 120 / 50
        {
            let (mut red, mut green) = (0, 0);
            for pixel in image.data.data().as_chunks::<4>().0 {
                if !is_background(pixel) {
                    red += u64::from(pixel[0]);
                    green += u64::from(pixel[1]);
                }
            }
            // Settled: the same picture twice.
            if last == Some((red, green)) && !scenes.animating() {
                return (red, green);
            }
            last = Some((red, green));
        }
        assert!(
            Instant::now() < deadline,
            "the fox never settled: {events:?}"
        );
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
}

#[test]
fn a_models_material_is_worn_by_its_meshes_and_removing_it_gives_their_own_back() {
    let _turn = gpu_turn();
    let fox = |material: Value| {
        json!({"id": "fox", "kind": "model", "src": FOX, "scene3d": {
            "scale": 0.02, "animation": {"playing": false}, "material": material,
        }})
    };
    let green = json!({"color": "#000000", "emissive": "#00ff00", "emissiveIntensity": 2});
    let mut tree = document(json!([
        {"id": "camera", "kind": "camera", "scene3d": {"position": [0, 1, 4], "lookAt": [0, 0.7, 0]}},
        {"id": "sun", "kind": "light", "scene3d": {"type": "directional", "position": [2, 4, 3], "intensity": 8000}},
        fox(green.clone()),
    ]));
    let mut scenes = Scenes::new();
    let (red, worn) = fox_colour(&mut scenes, &mut tree, fox(green.clone()));
    assert!(
        worn > red * 2,
        "the fox wears green: red {red}, green {worn}"
    );
    let (red, own) = fox_colour(&mut scenes, &mut tree, fox(Value::Null));
    assert!(red > own, "the fox is orange again: red {red}, green {own}");
    let (red, worn) = fox_colour(&mut scenes, &mut tree, fox(green));
    assert!(worn > red * 2, "worn again: red {red}, green {worn}");
    let red = json!({"color": "#000000", "emissive": "#ff0000", "emissiveIntensity": 2});
    let (worn, green) = fox_colour(&mut scenes, &mut tree, fox(red));
    assert!(
        worn > green * 2,
        "a change to the worn material shows: red {worn}, green {green}"
    );
}

#[test]
fn a_models_material_is_worn_from_the_first_frame_its_meshes_draw() {
    let _turn = gpu_turn();
    let mut world = world_of(&document(json!([
        {"id": "camera", "kind": "camera", "scene3d": {"position": [0, 1, 4], "lookAt": [0, 0.7, 0]}},
        {"id": "sun", "kind": "light", "scene3d": {"type": "directional", "position": [2, 4, 3], "intensity": 8000}},
        {"id": "fox", "kind": "model", "src": FOX, "scene3d": {
            "scale": 0.02, "animation": {"playing": false},
            "material": {"color": "#000000", "emissive": "#00ff00", "emissiveIntensity": 2},
        }},
    ])));
    let events = render_until_loaded(&mut world);
    assert_eq!(events[0]["event"], "loaded", "{events:?}");
    let mut drawn = 0;
    for frame in 0..3 {
        world.render();
        let image = world.read_pixels().unwrap();
        let (mut red, mut green) = (0u64, 0u64);
        drawn = 0;
        for pixel in image.data.data().as_chunks::<4>().0 {
            if !is_background(pixel) {
                drawn += 1;
                red += u64::from(pixel[0]);
                green += u64::from(pixel[1]);
            }
        }
        assert!(
            green >= red * 2,
            "frame {frame}: the fox shows only in green: red {red}, green {green}"
        );
    }
    assert!(drawn > 160 * 120 / 50, "the fox shows: {drawn} pixels");
}

/// A pixel's red, green and blue summed.
fn brightness(pixel: [u8; 4]) -> u32 {
    pixel[..3].iter().map(|channel| u32::from(*channel)).sum()
}

#[test]
fn additive_copies_add_their_light_where_they_overlap() {
    let _turn = gpu_turn();
    let right_angle = std::f64::consts::FRAC_PI_2;
    // Two unlit squares facing the camera, overlapping in the middle of the picture; the right
    // one nearer.
    let quads = |blend: &str| {
        document(json!([
            {"id": "camera", "kind": "camera", "scene3d": {"position": [0, 0, 4], "lookAt": [0, 0, 0]}},
            {"id": "quads", "kind": "instances", "scene3d": {
                "geometry": {"type": "plane", "size": [1.2, 1.2]},
                "material": {"color": "#505050", "unlit": true, "blend": blend},
                "instances": [-0.4, 0, 0, right_angle, 0, 0, 1, 0.4, 0, 0.01, right_angle, 0, 0, 1],
            }},
        ]))
    };
    let mut scenes = Scenes::new();
    // 32 pixels a metre at 4 m (50° vertical field of view, 120 pixels high).
    let (left, middle, right) = ((60, 60), (80, 60), (100, 60));
    let mut tree = quads("additive");
    assert!(settle(&mut scenes, &mut tree).is_empty());
    let image = tree.scene_frame("scene").unwrap();
    let [left, middle, right] = [left, middle, right].map(|(x, y)| brightness(pixel(image, x, y)));
    assert!(
        middle > left + 30 && middle > right + 30,
        "the overlap is brighter than either alone: {left} {middle} {right}"
    );
    let mut tree = quads("normal");
    settle(&mut scenes, &mut tree);
    let image = tree.scene_frame("scene").unwrap();
    let (alone, overlap) = (
        brightness(pixel(image, 60, 60)),
        brightness(pixel(image, 80, 60)),
    );
    assert!(
        overlap.abs_diff(alone) < 10,
        "without blending the nearer hides the other: {alone} {overlap}"
    );
}

/// The pixels drawn over `document`'s background, and the width and height of the box they fill.
fn drawn_box(image: &ImageData) -> (usize, u32, u32) {
    let (mut count, mut low, mut high) = (0, (u32::MAX, u32::MAX), (0, 0));
    for y in 0..image.height {
        for x in 0..image.width {
            if !is_background(&pixel(image, x, y)) {
                count += 1;
                low = (low.0.min(x), low.1.min(y));
                high = (high.0.max(x), high.1.max(y));
            }
        }
    }
    if count == 0 {
        return (0, 0, 0);
    }
    (count, high.0 - low.0 + 1, high.1 - low.1 + 1)
}

#[test]
fn billboard_copies_face_the_camera_as_it_moves_under_a_turned_parent() {
    let _turn = gpu_turn();
    let right_angle = std::f64::consts::FRAC_PI_2;
    // A tall card (0.5 m by 1.6 m) standing up facing +Z, in a group turned a quarter about Y:
    // the turn leaves it edge-on to a camera in front unless it faces the camera.
    let scene = |billboard: bool, camera: [f64; 3], rz: f64| {
        document(json!([
            {"id": "camera", "kind": "camera", "scene3d": {"position": camera, "lookAt": [0, 0, 0]}},
            {"id": "rig", "kind": "group", "scene3d": {"rotation": [0, right_angle, 0]}, "children": [
                {"id": "cards", "kind": "instances", "scene3d": {
                    "geometry": {"type": "plane", "size": [0.5, 1.6]},
                    "material": {"color": "#ffffff", "unlit": true},
                    "billboard": billboard,
                    "instances": [0, 0, 0, right_angle, 0, rz, 1],
                }},
            ]},
        ]))
    };
    let mut scenes = Scenes::new();
    let mut seen = |billboard: bool, camera: [f64; 3], rz: f64| {
        let mut tree = scene(billboard, camera, rz);
        assert!(settle(&mut scenes, &mut tree).is_empty());
        drawn_box(tree.scene_frame("scene").unwrap())
    };
    let (count, _, _) = seen(false, [0.0, 0.0, 4.0], 0.0);
    assert!(
        count < 40,
        "a card that does not turn is edge-on: {count} pixels"
    );
    let (count, width, height) = seen(true, [0.0, 0.0, 4.0], 0.0);
    assert!(
        count > 400 && height > width * 2,
        "a billboard shows its face upright: {count} pixels, {width}x{height}"
    );
    let (count, width, height) = seen(true, [4.0, 0.0, 0.0], 0.0);
    assert!(
        count > 400 && height > width * 2,
        "and still does from the side: {count} pixels, {width}x{height}"
    );
    let (count, width, height) = seen(true, [4.0, 0.0, 0.0], right_angle);
    assert!(
        count > 400 && width > height * 2,
        "its rz turns it on the screen: {count} pixels, {width}x{height}"
    );
}

#[test]
fn billboards_face_the_viewing_camera_beside_a_model_holding_cameras() {
    let _turn = gpu_turn();
    // A glTF file with only a camera: Bevy spawns it as a camera of the scene's world.
    let file =
        std::env::temp_dir().join(format!("tarve-scene3d-camera-{}.gltf", std::process::id()));
    let gltf = json!({
        "asset": {"version": "2.0"}, "scene": 0, "scenes": [{"nodes": [0]}],
        "nodes": [{"camera": 0, "translation": [0, 0, 10]}],
        "cameras": [{"type": "perspective", "perspective": {"yfov": 0.8, "znear": 0.1}}],
    });
    std::fs::write(&file, gltf.to_string()).unwrap();
    let right_angle = std::f64::consts::FRAC_PI_2;
    // A card standing edge-on to a camera at +Z unless it turns to face it.
    let scene = |camera: [f64; 3]| {
        document(json!([
            {"id": "camera", "kind": "camera", "scene3d": {"position": camera, "lookAt": [0, 0, 0]}},
            {"id": "set", "kind": "model", "src": file.to_str().unwrap()},
            {"id": "rig", "kind": "group", "scene3d": {"rotation": [0, right_angle, 0]}, "children": [
                {"id": "cards", "kind": "instances", "scene3d": {
                    "geometry": {"type": "plane", "size": [0.5, 1.6]},
                    "material": {"color": "#ffffff", "unlit": true},
                    "billboard": true,
                    "instances": [0, 0, 0, 0, 0, 0, 1],
                }},
            ]},
        ]))
    };
    let mut tree = scene([4.0, 0.0, 0.0]);
    let mut scenes = Scenes::new();
    let mut events = Vec::new();
    let deadline = Instant::now() + std::time::Duration::from_secs(30);
    while events.is_empty() {
        events.extend(scenes.sync(&mut tree, None, 1.0));
        assert!(Instant::now() < deadline, "the model never loaded");
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    events.extend(settle(&mut scenes, &mut tree));
    let _ = std::fs::remove_file(&file);
    assert_eq!(
        events,
        [
            json!({"type": "scene", "id": "set", "event": "loaded", "clips": [], "vertices": 0, "triangles": 0})
        ]
    );
    // The camera moves once the file's camera is in the world.
    let mut tree = scene([0.0, 0.0, 4.0]);
    assert!(settle(&mut scenes, &mut tree).is_empty());
    let (count, width, height) = drawn_box(tree.scene_frame("scene").unwrap());
    assert!(
        count > 400 && height > width * 2,
        "the billboard faces the scene's camera: {count} pixels, {width}x{height}"
    );
}

/// A buffer's bytes as the `f32`s a shader wrote.
fn floats(bytes: &[u8]) -> Vec<f32> {
    bytes
        .as_chunks::<4>()
        .0
        .iter()
        .map(|word| f32::from_le_bytes(*word))
        .collect()
}

/// Replaces the node with `node`'s id in `tree`.
fn patch(tree: &mut Tree, node: Value) {
    tree.patch(vec![serde_json::from_value(node).unwrap()])
        .unwrap();
    tree.compute(200.0, 150.0).unwrap();
}

/// A 4×4×4 volume a compute pass fills with its `color` uniform each frame, and a box whose
/// additive shader material ray-marches it from the camera, in the box's own space.
fn volume_scene(color: [f64; 4]) -> Value {
    const MARCH: &str = "
fn fragment(in: VertexOutput) -> vec4<f32> {
    let to_box = local_from_world(in.instance_index);
    let eye = (to_box * vec4<f32>(camera_position(), 1.0)).xyz;
    let entry = (to_box * in.world_position).xyz;
    let step = normalize(entry - eye) * (uniforms.size / 16.0);
    var light = vec3<f32>(0.0);
    var p = entry;
    for (var i = 0; i < 32; i++) {
        let uvw = p / uniforms.size + vec3<f32>(0.5);
        if any(uvw < vec3<f32>(-0.001)) || any(uvw > vec3<f32>(1.001)) {
            break;
        }
        light += textureSampleLevel(density, linear_sampler, uvw, 0.0).rgb / 16.0;
        p += step;
    }
    return vec4<f32>(light, 1.0);
}";
    json!([
        {"id": "camera", "kind": "camera", "scene3d": {"position": [0, 0, 4], "lookAt": [0, 0, 0]}},
        {"id": "volume", "kind": "texture", "scene3d": {
            "name": "density", "dimension": "3d", "size": [4, 4, 4], "format": "rgba16float",
        }},
        fill_pass(color),
        {"id": "box", "kind": "mesh", "scene3d": {
            "geometry": {"type": "box", "size": [1.6, 1.6, 1.6]},
            "material": {"blend": "additive", "shader": {
                "code": MARCH,
                "bindings": {
                    "density": {"texture": "density"},
                    "linear_sampler": {"sampler": "linear"},
                },
                "uniforms": {"size": 1.6},
            }},
        }},
    ])
}

fn fill_pass(color: [f64; 4]) -> Value {
    json!({"id": "fill", "kind": "compute", "scene3d": {
        "code": "@compute @workgroup_size(4, 4, 4)\n\
                 fn main(@builtin(global_invocation_id) id: vec3<u32>) {\n    \
                 textureStore(volume, id, uniforms.color);\n}",
        "workgroups": [1, 1, 1],
        "bindings": {"volume": {"texture": "density", "access": "write"}},
        "uniforms": {"color": color},
    }})
}

#[test]
fn a_compute_pass_fills_a_3d_texture_that_an_additive_shader_material_ray_marches() {
    let _turn = gpu_turn();
    let mut tree = document(volume_scene([0.0, 1.0, 0.0, 1.0]));
    let mut scenes = Scenes::new();
    let mut events = Vec::new();
    for _ in 0..3 {
        events.extend(scenes.sync(&mut tree, None, 1.0));
    }
    assert!(events.is_empty(), "{events:?}");
    assert!(
        scenes.animating(),
        "a scene holding compute keeps rendering"
    );
    let image = tree.scene_frame("scene").unwrap();
    let middle = pixel(image, 80, 60);
    assert!(
        middle[1] > middle[0] + 60 && middle[1] > middle[2] + 60,
        "the box shows the volume's green: {middle:?}"
    );
    assert!(
        is_background(&pixel(image, 2, 2)),
        "around it, the background"
    );
    // The pass runs each frame with its uniforms as they are now.
    patch(&mut tree, fill_pass([1.0, 0.0, 0.0, 1.0]));
    for _ in 0..2 {
        events.extend(scenes.sync(&mut tree, None, 1.0));
    }
    assert!(events.is_empty(), "{events:?}");
    let middle = pixel(tree.scene_frame("scene").unwrap(), 80, 60);
    assert!(
        middle[0] > middle[1] + 60 && middle[0] > middle[2] + 60,
        "the volume, filled red, shows red: {middle:?}"
    );
}

/// A compute pass of one invocation running `body` on the buffer `cells` (`array<f32>`).
fn cells_pass(id: &str, body: &str) -> Value {
    json!({"id": id, "kind": "compute", "scene3d": {
        "code": format!("@compute @workgroup_size(1)\nfn main() {{\n    {body}\n}}"),
        "bindings": {"cells": {"buffer": "cells", "access": "read_write"}},
    }})
}

#[test]
fn compute_passes_run_each_frame_in_tree_order_from_a_buffers_initial_data() {
    let _turn = gpu_turn();
    let tree = document(json!([
        {"id": "camera", "kind": "camera", "scene3d": {"position": [0, 0, 4]}},
        {"id": "cells", "kind": "buffer", "scene3d": {"name": "cells", "size": 16, "data": [10, 0, 0, 0]}},
        cells_pass("count", "cells[0] = cells[0] + 1.0;"),
        {"id": "rig", "kind": "group", "children": [
            cells_pass("double", "cells[1] = cells[0] * 2.0;"),
        ]},
    ]));
    let mut world = world::World::new(&vello_like_gpu(), &Fault::default());
    world.sync(&tree, "scene");
    world.resize((160, 120));
    for _ in 0..5 {
        world.render();
    }
    assert!(world.take_events().is_empty());
    assert_eq!(
        floats(&world.read_buffer("cells")),
        [15.0, 30.0, 0.0, 0.0],
        "five frames counted on 10, each doubled after its count"
    );
}

/// The bytes `gpu`'s device holds, once its work is done, for the scene's buffer or texture
/// `name` (its label, which names its allocations), where its backend reports its allocations
/// (wgpu's DX12 and Vulkan backends do, its Metal and GL ones do not). Not the device's total:
/// Bevy's own buffers grow and shrink by a few bytes from frame to frame.
fn allocated(gpu: &Gpu, name: &str) -> Option<u64> {
    gpu.device
        .poll(wgpu::PollType::wait_indefinitely())
        .unwrap();
    gpu.device.generate_allocator_report().map(|report| {
        report
            .allocations
            .iter()
            .filter(|allocation| allocation.name == name)
            .map(|allocation| allocation.size)
            .sum()
    })
}

/// Asserts that `gpu`'s device held at least `bytes` for the scene's `name` (`held`, from
/// `allocated`) and holds nothing for it now: it is freed. Where its backend reports no
/// allocations, says that this goes unmeasured.
#[expect(
    clippy::print_stderr,
    reason = "the notice of what the backend leaves unmeasured"
)]
fn assert_freed(gpu: &Gpu, held: Option<u64>, bytes: u64, name: &str) {
    let Some(held) = held else {
        eprintln!(
            "{:?} reports no allocations: whether \"{name}\" is freed is not measured",
            gpu.adapter.get_info().backend
        );
        return;
    };
    assert!(
        held >= bytes,
        "\"{name}\" is allocated: {held} bytes of its {bytes}"
    );
    assert_eq!(
        allocated(gpu, name),
        Some(0),
        "\"{name}\" is freed: its {held} bytes let go"
    );
}

#[test]
fn removing_a_compute_pass_stops_it_and_removing_a_texture_frees_it() {
    let _turn = gpu_turn();
    let gpu = vello_like_gpu();
    // A box whose shader reads a texel of `big`, which exists with the pass.
    let scene = |with: bool| {
        let mut entities = vec![
            json!({"id": "camera", "kind": "camera", "scene3d": {"position": [0, 0, 4]}}),
            json!({"id": "cells", "kind": "buffer", "scene3d": {"name": "cells", "size": 16}}),
            json!({"id": "box", "kind": "mesh", "scene3d": {
                "geometry": {"type": "box"},
                "material": {"shader": {
                    "code": "fn fragment(in: VertexOutput) -> vec4<f32> {\n    \
                             return textureLoad(big, vec3<i32>(0), 0);\n}",
                    "bindings": {"big": {"texture": "big"}},
                }},
            }}),
        ];
        if with {
            entities.push(cells_pass("count", "cells[0] = cells[0] + 1.0;"));
            entities.push(json!({"id": "big", "kind": "texture", "scene3d": {
                "name": "big", "size": [64, 64, 64], "format": "rgba32float",
            }}));
        }
        document(Value::Array(entities))
    };
    let mut world = world::World::new(&gpu, &Fault::default());
    world.sync(&scene(true), "scene");
    world.resize((160, 120));
    for _ in 0..3 {
        world.render();
    }
    world.read_pixels().unwrap();
    assert!(world.take_events().is_empty());
    let held = allocated(&gpu, "big");
    assert_eq!(floats(&world.read_buffer("cells"))[0], 3.0);

    world.sync(&scene(false), "scene");
    render_still(&mut world);
    world.read_pixels().unwrap();
    assert_eq!(
        floats(&world.read_buffer("cells"))[0],
        3.0,
        "the pass no longer runs"
    );
    // 64³ texels of 16 bytes.
    assert_freed(&gpu, held, 64 * 64 * 64 * 16, "big");
    assert_eq!(
        world.take_events(),
        [json!({"type": "scene", "id": "box", "event": "error",
            "message": "material.shader: \"big\": the scene has no texture \"big\""})],
        "its material is told the texture went"
    );
}

#[test]
fn a_buffer_without_a_size_takes_the_length_of_its_new_data() {
    let _turn = gpu_turn();
    let cells = |data: Value| json!({"id": "cells", "kind": "buffer", "scene3d": {"name": "cells", "data": data}});
    let mut tree = document(json!([cells(json!([1, 2, 3, 4]))]));
    let mut world = world::World::new(&vello_like_gpu(), &Fault::default());
    world.sync(&tree, "scene");
    assert_eq!(floats(&world.read_buffer("cells")), [1.0, 2.0, 3.0, 4.0]);
    patch(&mut tree, cells(json!([5, 6])));
    world.sync(&tree, "scene");
    assert_eq!(
        floats(&world.read_buffer("cells")),
        [5.0, 6.0],
        "shorter data leaves no stale tail for a shader's arrayLength to reach"
    );
    patch(&mut tree, cells(json!([7, 8])));
    world.sync(&tree, "scene");
    assert_eq!(floats(&world.read_buffer("cells")), [7.0, 8.0]);
    assert!(world.take_events().is_empty());
}

#[test]
fn removing_the_buffer_a_models_vertices_go_to_frees_it() {
    let _turn = gpu_turn();
    let gpu = vello_like_gpu();
    // Far more than the fox's vertices fill.
    const SIZE: u64 = 16 << 20;
    let scene = |with: bool| {
        let mut entities = vec![
            json!({"id": "camera", "kind": "camera", "scene3d": {"position": [0, 1, 4], "lookAt": [0, 0.7, 0]}}),
            json!({"id": "fox", "kind": "model", "src": FOX, "scene3d": {
                "scale": 0.02, "vertices": "points", "animation": {"playing": false},
            }}),
        ];
        if with {
            entities.push(json!({"id": "points", "kind": "buffer", "scene3d": {"name": "points", "size": SIZE}}));
        }
        document(Value::Array(entities))
    };
    let mut world = world::World::new(&gpu, &Fault::default());
    world.sync(&scene(true), "scene");
    world.resize((160, 120));
    let deadline = Instant::now() + std::time::Duration::from_secs(30);
    let mut events = Vec::new();
    while !events
        .iter()
        .any(|event: &Event| event["event"] == "loaded")
    {
        world.render();
        events.extend(world.take_events());
        assert!(
            Instant::now() < deadline,
            "the fox never loaded: {events:?}"
        );
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    // `loaded` comes as the fox spawns: Bevy draws it, and makes its per-frame buffers, in the
    // renders after.
    world.render();
    world.render();
    assert!(
        floats(&world.read_buffer("points"))
            .iter()
            .any(|value| *value != 0.0),
        "the fox's vertices are written: {events:?}"
    );
    let held = allocated(&gpu, "points");

    world.sync(&scene(false), "scene");
    world.render();
    assert_freed(&gpu, held, SIZE, "points");
    assert_eq!(
        world.take_events(),
        [json!({"type": "scene", "id": "fox", "event": "error",
            "message": "vertices: the scene has no buffer \"points\""})],
        "the model is told its buffer went"
    );
}

/// The first and last columns `image` draws over the background.
fn drawn_columns(image: &ImageData) -> (u32, u32) {
    let columns: Vec<u32> = (0..image.width)
        .filter(|x| (0..image.height).any(|y| !is_background(&pixel(image, *x, y))))
        .collect();
    (columns[0], columns[columns.len() - 1])
}

/// How many of `image`'s drawn pixels are magenta, of how many.
fn magenta_share(image: &ImageData) -> (usize, usize) {
    let drawn: Vec<&[u8; 4]> = image
        .data
        .data()
        .as_chunks::<4>()
        .0
        .iter()
        .filter(|pixel| !is_background(pixel.as_slice()))
        .collect();
    let magenta = drawn
        .iter()
        .filter(|pixel| pixel[0] > pixel[1] + 60 && pixel[2] > pixel[1] + 60)
        .count();
    (magenta, drawn.len())
}

/// `scenes`' picture once it shows the fox, nine tenths of it magenta, and once it is `still`,
/// two renders the same.
fn magenta_fox(scenes: &mut Scenes, tree: &mut Tree, still: bool) -> ImageData {
    let deadline = Instant::now() + std::time::Duration::from_secs(30);
    let mut last: Option<ImageData> = None;
    let mut share = (0, 0);
    loop {
        let events = scenes.sync(tree, None, 1.0);
        assert!(
            !events.iter().any(|event| event["event"] == "error"),
            "{events:?}"
        );
        if let Some(image) = tree.scene_frame("scene") {
            share = magenta_share(image);
            let (magenta, drawn) = share;
            if drawn > 160 * 120 / 50 && magenta * 10 > drawn * 9 {
                if !still
                    || (!scenes.animating()
                        && last
                            .as_ref()
                            .is_some_and(|last| last.data.data() == image.data.data()))
                {
                    return image.clone();
                }
                last = Some(image.clone());
            }
        }
        assert!(
            Instant::now() < deadline,
            "the fox never showed in the shader's magenta: {} of {} pixels",
            share.0,
            share.1
        );
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
}

#[test]
fn a_shader_material_draws_a_skinned_model_as_it_runs_and_its_vertex_function_moves_it() {
    let _turn = gpu_turn();
    let code = "fn fragment(in: VertexOutput) -> vec4<f32> {\n    \
                return vec4<f32>(1.0, 0.0, 1.0, 1.0);\n}\n\
                fn shift(vertex: Vertex) -> VertexOutput {\n    \
                var out = standard_vertex(vertex);\n    \
                out.world_position.x += 0.5;\n    \
                out.position = world_to_clip(out.world_position.xyz);\n    \
                return out;\n}";
    let fox = |playing: bool, vertex: Option<&str>| {
        let mut shader = json!({"code": code});
        if let Some(vertex) = vertex {
            shader["vertex"] = json!(vertex);
        }
        json!({"id": "fox", "kind": "model", "src": FOX, "scene3d": {
            "scale": 0.02, "animation": {"clip": "Run", "playing": playing},
            "material": {"shader": shader},
        }})
    };
    let mut tree = document(json!([
        {"id": "camera", "kind": "camera", "scene3d": {"position": [0, 1, 4], "lookAt": [0, 0.7, 0]}},
        fox(true, None),
    ]));
    let mut scenes = Scenes::new();
    let first = magenta_fox(&mut scenes, &mut tree, false);
    let moved = (0..30).any(|_| {
        std::thread::sleep(std::time::Duration::from_millis(30));
        scenes.sync(&mut tree, None, 1.0);
        tree.scene_frame("scene").unwrap().data.data() != first.data.data()
    });
    assert!(moved, "the running fox moved, skinned under its shader");

    patch(&mut tree, fox(false, None));
    let (left, right) = drawn_columns(&magenta_fox(&mut scenes, &mut tree, true));
    patch(&mut tree, fox(false, Some("shift")));
    let (shifted_left, shifted_right) = drawn_columns(&magenta_fox(&mut scenes, &mut tree, true));
    // Half a metre at 4 m is 16 pixels here.
    assert!(
        shifted_left >= left + 10 && shifted_right >= right + 10,
        "the vertex function moves it right: {left}..{right} to {shifted_left}..{shifted_right}"
    );
}

#[test]
fn a_models_vertices_follow_its_animation_in_world_space_and_their_count_is_told() {
    let _turn = gpu_turn();
    let count = fox_vertex_count();
    let fox = |x: f64, playing: bool| {
        json!({"id": "fox", "kind": "model", "src": FOX, "scene3d": {
            "position": [x, 0, 0], "scale": 0.02, "vertices": "points",
            "animation": {"clip": "Run", "playing": playing},
        }})
    };
    let mut tree = document(json!([
        {"id": "camera", "kind": "camera", "scene3d": {"position": [0, 1, 4], "lookAt": [0, 0.7, 0]}},
        {"id": "points", "kind": "buffer", "scene3d": {"name": "points", "size": count * 16}},
        fox(0.0, true),
    ]));
    let mut scenes = Scenes::new();
    let deadline = Instant::now() + std::time::Duration::from_secs(30);
    let loaded = loop {
        let events = scenes.sync(&mut tree, None, 1.0);
        assert!(
            !events.iter().any(|event| event["event"] == "error"),
            "{events:?}"
        );
        if let Some(loaded) = events.into_iter().find(|event| event["event"] == "loaded") {
            break loaded;
        }
        assert!(Instant::now() < deadline, "the fox never loaded");
        std::thread::sleep(std::time::Duration::from_millis(10));
    };
    assert_eq!(
        loaded["vertices"], count,
        "every vertex of the file's meshes"
    );
    let mut read = |tree: &mut Tree| {
        scenes.sync(tree, None, 1.0);
        let world = scenes.world("scene").unwrap();
        floats(&world.read_buffer("points"))
            .as_chunks::<4>()
            .0
            .to_vec()
    };
    let first = read(&mut tree);
    assert_eq!(first.len(), count);
    assert!(
        first
            .iter()
            .all(|p| p[3] == 1.0 && p[..3].iter().all(|v| v.is_finite() && v.abs() < 10.0)),
        "world-space points"
    );
    assert!(
        first.iter().any(|p| p[..3] != [0.0; 3]),
        "written, not left at zero"
    );
    let moved = (0..30).any(|_| {
        std::thread::sleep(std::time::Duration::from_millis(30));
        read(&mut tree) != first
    });
    assert!(moved, "the points follow the running animation");

    patch(&mut tree, fox(0.0, false));
    let mut still = read(&mut tree);
    for _ in 0..12 {
        let next = read(&mut tree);
        if next == still {
            break;
        }
        still = next;
    }
    patch(&mut tree, fox(5.0, false));
    let shifted = read(&mut tree);
    assert!(
        still.iter().zip(&shifted).all(|(a, b)| {
            (b[0] - a[0] - 5.0).abs() < 1e-3
                && (b[1] - a[1]).abs() < 1e-3
                && (b[2] - a[2]).abs() < 1e-3
        }),
        "the model moved 5 m along x: so did every point"
    );
}

#[test]
fn a_failing_shader_or_compute_pass_tells_its_node_and_the_scene_renders_on() {
    let _turn = gpu_turn();
    let shader =
        |code: &str, bindings: Value| json!({"shader": {"code": code, "bindings": bindings}});
    let mut tree = document(json!([
        {"id": "camera", "kind": "camera", "scene3d": {"position": [0, 0, 6]}},
        {"id": "broken", "kind": "mesh", "scene3d": {
            "geometry": {"type": "box"},
            "material": shader("fn fragment(in: VertexOutput) -> vec4<f32> { return nothing; }", json!({})),
        }},
        {"id": "unbound", "kind": "mesh", "scene3d": {
            "geometry": {"type": "box"}, "position": [2, 0, 0],
            "material": shader(
                "fn fragment(in: VertexOutput) -> vec4<f32> { return vec4<f32>(1.0); }",
                json!({"data": {"buffer": "missing"}}),
            ),
        }},
        {"id": "pass", "kind": "compute", "scene3d": {
            "code": "@compute @workgroup_size(1)\nfn main() { undefined(); }",
        }},
    ]));
    let mut scenes = Scenes::new();
    let mut events = Vec::new();
    for _ in 0..4 {
        events.extend(scenes.sync(&mut tree, None, 1.0));
    }
    let errors: Vec<(String, String)> = events
        .iter()
        .map(|event| {
            assert_eq!(event["event"], "error", "{event}");
            (
                event["id"].as_str().unwrap().to_string(),
                event["message"].as_str().unwrap().to_string(),
            )
        })
        .collect();
    let ids: Vec<&str> = errors.iter().map(|(id, _)| id.as_str()).collect();
    assert_eq!(
        ids.len(),
        3,
        "each failure is told once, to its own node: {errors:?}"
    );
    for (id, start) in [
        ("broken", "material.shader: "),
        (
            "unbound",
            "material.shader: \"data\": the scene has no buffer \"missing\"",
        ),
        ("pass", "compute: "),
    ] {
        assert!(
            errors
                .iter()
                .any(|(node, message)| node == id && message.starts_with(start)),
            "{id}: {errors:?}"
        );
    }
    assert!(
        is_background(&pixel(tree.scene_frame("scene").unwrap(), 2, 2)),
        "the scene renders on"
    );
}

/// A buffer's bytes as `u32`s.
fn u32s(bytes: &[u8]) -> Vec<u32> {
    bytes
        .as_chunks::<4>()
        .0
        .iter()
        .map(|word| u32::from_le_bytes(*word))
        .collect()
}

/// A world of `tree` on a GPU made as Vello's, sized to it.
fn world_of(tree: &Tree) -> world::World {
    let mut world = world::World::new(&vello_like_gpu(), &Fault::default());
    world.sync(tree, "scene");
    world.resize((160, 120));
    world
}

/// Renders `world` until a model in it loads or fails: the events so far.
fn render_until_loaded(world: &mut world::World) -> Vec<Event> {
    let deadline = Instant::now() + std::time::Duration::from_secs(30);
    let mut events = Vec::new();
    while !events
        .iter()
        .any(|event: &Event| event["event"] == "loaded" || event["event"] == "error")
    {
        world.render();
        events.extend(world.take_events());
        assert!(
            Instant::now() < deadline,
            "the model never loaded: {events:?}"
        );
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    events
}

/// Renders `world` until it wants no frame: one that keeps rendering fails here.
fn render_still(world: &mut world::World) {
    let mut frames = Frames::new();
    while world.wants_render() {
        world.render();
        let waiting = world.waiting();
        assert!(
            frames.allow(waiting) || !world.wants_render(),
            "the scene kept rendering (waiting: {waiting}): {:?}",
            world.take_events()
        );
    }
}

#[test]
fn a_models_triangles_are_written_as_the_indices_of_its_vertices_in_order() {
    let _turn = gpu_turn();
    let (vertices, triangles) = (fox_vertex_count(), fox_triangle_count());
    assert_eq!(
        (vertices, triangles),
        (1728, 576),
        "Khronos' Fox: 576 triangles without an index buffer"
    );
    let mut world = world_of(&document(json!([
        {"id": "camera", "kind": "camera", "scene3d": {"position": [0, 1, 4], "lookAt": [0, 0.7, 0]}},
        {"id": "tris", "kind": "buffer", "scene3d": {"name": "tris", "size": triangles * 12}},
        {"id": "fox", "kind": "model", "src": FOX, "scene3d": {
            "scale": 0.02, "indices": "tris", "animation": {"playing": false},
        }},
    ])));
    assert_eq!(
        render_until_loaded(&mut world),
        [json!({
            "type": "scene", "id": "fox", "event": "loaded", "clips": ["Survey", "Walk", "Run"],
            "vertices": vertices, "triangles": triangles,
        })]
    );
    world.render();
    assert_eq!(
        u32s(&world.read_buffer("tris")),
        (0..vertices as u32).collect::<Vec<_>>(),
        "a mesh without indices draws its vertices in order"
    );
    assert!(world.take_events().is_empty());
}

/// A glTF primitive: its positions, its indices and its mode.
type Primitive<'a> = (&'a [[f32; 3]], Option<&'a [u16]>, u32);

/// A glTF binary of one mesh of `primitives`: each vertex's normal faces +Z (Bevy computes flat
/// normals, and drops the indices, for a mesh without).
fn glb(primitives: &[Primitive]) -> Vec<u8> {
    let mut bin: Vec<u8> = Vec::new();
    let mut views = Vec::new();
    let mut accessors = Vec::new();
    let mut add = |bin: &mut Vec<u8>, bytes: Vec<u8>, accessor: Value| {
        bin.resize(bin.len().next_multiple_of(4), 0);
        views.push(json!({"buffer": 0, "byteOffset": bin.len(), "byteLength": bytes.len()}));
        bin.extend(bytes);
        let mut accessor = accessor;
        accessor["bufferView"] = json!(views.len() - 1);
        accessors.push(accessor);
        accessors.len() - 1
    };
    let mut meshes = Vec::new();
    for (positions, indices, mode) in primitives {
        let floats = |vectors: &[[f32; 3]]| -> Vec<u8> {
            vectors
                .iter()
                .flatten()
                .flat_map(|value| value.to_le_bytes())
                .collect()
        };
        let axis = |pick: fn(f32, f32) -> f32| {
            (0..3)
                .map(|i| positions.iter().map(|p| p[i]).reduce(pick).unwrap())
                .collect::<Vec<f32>>()
        };
        let count = positions.len();
        let position = add(
            &mut bin,
            floats(positions),
            json!({"componentType": 5126, "count": count, "type": "VEC3",
                "min": axis(f32::min), "max": axis(f32::max)}),
        );
        let normal = add(
            &mut bin,
            floats(&vec![[0.0, 0.0, 1.0]; count]),
            json!({"componentType": 5126, "count": count, "type": "VEC3"}),
        );
        let mut primitive =
            json!({"attributes": {"POSITION": position, "NORMAL": normal}, "mode": mode});
        if let Some(indices) = indices {
            primitive["indices"] = json!(add(
                &mut bin,
                indices
                    .iter()
                    .flat_map(|index| index.to_le_bytes())
                    .collect(),
                json!({"componentType": 5123, "count": indices.len(), "type": "SCALAR"}),
            ));
        }
        meshes.push(primitive);
    }
    bin.resize(bin.len().next_multiple_of(4), 0);
    let mut json = json!({
        "asset": {"version": "2.0"}, "scene": 0, "scenes": [{"nodes": [0]}],
        "nodes": [{"mesh": 0}], "meshes": [{"primitives": meshes}],
        "buffers": [{"byteLength": bin.len()}], "bufferViews": views, "accessors": accessors,
    })
    .to_string()
    .into_bytes();
    json.resize(json.len().next_multiple_of(4), b' ');
    let mut file = Vec::new();
    file.extend(b"glTF");
    file.extend(2u32.to_le_bytes());
    file.extend(((12 + 8 + json.len() + 8 + bin.len()) as u32).to_le_bytes());
    file.extend((json.len() as u32).to_le_bytes());
    file.extend(b"JSON");
    file.extend(json);
    file.extend((bin.len() as u32).to_le_bytes());
    file.extend(b"BIN\0");
    file.extend(bin);
    file
}

#[test]
fn an_indexed_models_triangles_index_its_meshes_vertices_and_are_written_again_as_needed() {
    let _turn = gpu_turn();
    // A quad of two indexed triangles, a line (no triangles) and a triangle indexed backwards.
    let quad: &[[f32; 3]] = &[
        [-1.0, -1.0, 0.0],
        [1.0, -1.0, 0.0],
        [1.0, 1.0, 0.0],
        [-1.0, 1.0, 0.0],
    ];
    let line: &[[f32; 3]] = &[[0.0, 0.0, 0.0], [0.0, 2.0, 0.0]];
    let triangle: &[[f32; 3]] = &[[2.0, 0.0, 0.0], [3.0, 0.0, 0.0], [2.0, 1.0, 0.0]];
    let (quad_indices, triangle_indices): (&[u16], &[u16]) = (&[0, 1, 2, 0, 2, 3], &[2, 1, 0]);
    let file =
        std::env::temp_dir().join(format!("tarve-scene3d-indexed-{}.glb", std::process::id()));
    std::fs::write(
        &file,
        glb(&[
            (quad, Some(quad_indices), 4),
            (line, None, 1),
            (triangle, Some(triangle_indices), 4),
        ]),
    )
    .unwrap();
    // The line's two vertices come between: the triangle's indices start at 6.
    let expected: Vec<u32> = vec![0, 1, 2, 0, 2, 3, 8, 7, 6];
    let positions: Vec<[f32; 3]> = quad.iter().chain(line).chain(triangle).copied().collect();
    let scene = |size: usize, indices: &str| {
        document(json!([
            {"id": "camera", "kind": "camera", "scene3d": {"position": [0, 0, 6]}},
            {"id": "points", "kind": "buffer", "scene3d": {"name": "points", "size": 9 * 16}},
            {"id": "tris", "kind": "buffer", "scene3d": {"name": "tris", "size": size}},
            {"id": "other", "kind": "buffer", "scene3d": {"name": "other", "size": 36}},
            {"id": "shape", "kind": "model", "src": file.to_str().unwrap(), "scene3d": {
                "vertices": "points", "indices": indices,
            }},
        ]))
    };
    let mut world = world_of(&scene(36, "tris"));
    let events = render_until_loaded(&mut world);
    let _ = std::fs::remove_file(&file);
    assert_eq!(
        events,
        [
            json!({"type": "scene", "id": "shape", "event": "loaded", "clips": [],
            "vertices": 9, "triangles": 3})
        ]
    );
    // The vertex writer starts with the next render and writes with the one after.
    world.render();
    world.render();
    let indices = u32s(&world.read_buffer("tris"));
    assert_eq!(indices, expected);
    let points = floats(&world.read_buffer("points"));
    for index in &indices {
        let at = *index as usize * 4;
        assert_eq!(
            points[at..at + 3],
            positions[*index as usize],
            "index {index} addresses that vertex as written"
        );
    }
    // Made again at a new size, the buffer has them written again.
    world.sync(&scene(48, "tris"), "scene");
    world.render();
    assert_eq!(u32s(&world.read_buffer("tris"))[..9], expected);
    // Named another, it has them.
    world.sync(&scene(48, "other"), "scene");
    world.render();
    assert_eq!(u32s(&world.read_buffer("other")), expected);
    assert!(world.take_events().is_empty());
}

#[test]
fn a_models_triangle_strips_are_written_as_three_js_lists_them_degenerate_triangles_kept() {
    let _turn = gpu_turn();
    // Two zigzag strips: one drawing its 5 vertices in order, one indexed with a corner repeated
    // (its second and third triangles degenerate).
    let strip: &[[f32; 3]] = &[
        [-1.0, 0.0, 0.0],
        [-1.0, 1.0, 0.0],
        [0.0, 0.0, 0.0],
        [0.0, 1.0, 0.0],
        [1.0, 0.0, 0.0],
    ];
    let indexed: &[[f32; 3]] = &[
        [-1.0, -2.0, 0.0],
        [-1.0, -1.0, 0.0],
        [0.0, -2.0, 0.0],
        [0.0, -1.0, 0.0],
        [1.0, -2.0, 0.0],
    ];
    let indices: &[u16] = &[0, 1, 2, 2, 3, 4];
    let file =
        std::env::temp_dir().join(format!("tarve-scene3d-strips-{}.glb", std::process::id()));
    std::fs::write(&file, glb(&[(strip, None, 5), (indexed, Some(indices), 5)])).unwrap();
    let mut world = world_of(&document(json!([
        {"id": "camera", "kind": "camera", "scene3d": {"position": [0, 0, 6]}},
        {"id": "tris", "kind": "buffer", "scene3d": {"name": "tris", "size": 7 * 12}},
        {"id": "shape", "kind": "model", "src": file.to_str().unwrap(), "scene3d": {
            "indices": "tris",
        }},
    ])));
    let events = render_until_loaded(&mut world);
    let _ = std::fs::remove_file(&file);
    assert_eq!(
        events,
        [
            json!({"type": "scene", "id": "shape", "event": "loaded", "clips": [],
            "vertices": 10, "triangles": 7})
        ]
    );
    world.render();
    // three.js's `toTrianglesDrawMode`: triangle i of a strip is its corners i, i+1, i+2, every
    // odd one reversed; the indexed strip's vertices start at 5.
    assert_eq!(
        u32s(&world.read_buffer("tris")),
        [
            0, 1, 2, 3, 2, 1, 2, 3, 4, 5, 6, 7, 7, 7, 6, 7, 7, 8, 9, 8, 7
        ]
    );
    assert_eq!(world.fault(), None);
    assert!(world.take_events().is_empty());
}

#[test]
fn a_vertices_buffer_too_large_to_bind_is_told_once_until_it_changes() {
    let _turn = gpu_turn();
    let fits = (fox_vertex_count() * 16) as u64;
    let too_large = wgpu::Limits::default().max_storage_buffer_binding_size + 16;
    let scene = |size: u64, other: bool| {
        let mut entities = vec![
            json!({"id": "camera", "kind": "camera", "scene3d": {"position": [0, 1, 4], "lookAt": [0, 0.7, 0]}}),
            json!({"id": "points", "kind": "buffer", "scene3d": {"name": "points", "size": size}}),
            json!({"id": "fox", "kind": "model", "src": FOX, "scene3d": {
                "scale": 0.02, "vertices": "points", "animation": {"playing": false},
            }}),
        ];
        if other {
            entities.push(
                json!({"id": "other", "kind": "buffer", "scene3d": {"name": "other", "size": 16}}),
            );
        }
        document(Value::Array(entities))
    };
    let mut world = world_of(&scene(too_large, false));
    let mut events = render_until_loaded(&mut world);
    for _ in 0..3 {
        world.render();
    }
    // Another buffer made: the cause stays, and is not told again.
    world.sync(&scene(too_large, true), "scene");
    world.render();
    world.render();
    events.extend(world.take_events());
    let told: Vec<&Event> = events
        .iter()
        .filter(|event| event["event"] == "error")
        .collect();
    assert_eq!(told.len(), 1, "told once: {events:?}");
    assert_eq!(told[0]["id"], "fox");
    assert!(
        told[0]["message"]
            .as_str()
            .unwrap()
            .starts_with("vertices: "),
        "{told:?}"
    );
    // Made at a size it binds, the vertices are written.
    world.sync(&scene(fits, true), "scene");
    world.render();
    world.render();
    assert!(
        floats(&world.read_buffer("points"))
            .iter()
            .any(|value| *value != 0.0),
        "the fox's vertices are written"
    );
    assert!(world.take_events().is_empty());
}

#[test]
fn a_vertices_buffer_smaller_than_a_vertex_is_told_to_its_model_not_the_device() {
    let _turn = gpu_turn();
    let scene = |size: usize| {
        document(json!([
            {"id": "camera", "kind": "camera", "scene3d": {"position": [0, 1, 4], "lookAt": [0, 0.7, 0]}},
            {"id": "points", "kind": "buffer", "scene3d": {"name": "points", "size": size}},
            {"id": "fox", "kind": "model", "src": FOX, "scene3d": {
                "scale": 0.02, "vertices": "points", "animation": {"playing": false},
            }},
        ]))
    };
    // 8 bytes: half a `vec4<f32>`.
    let mut world = world_of(&scene(8));
    let mut events = render_until_loaded(&mut world);
    for _ in 0..3 {
        world.render();
    }
    events.extend(world.take_events());
    assert_eq!(world.fault(), None, "nothing reached the device's handler");
    let told: Vec<&Event> = events
        .iter()
        .filter(|event| event["event"] == "error")
        .collect();
    assert_eq!(told.len(), 1, "told once: {events:?}");
    assert_eq!(told[0]["id"], "fox");
    assert!(
        told[0]["message"]
            .as_str()
            .unwrap()
            .starts_with("vertices: "),
        "{told:?}"
    );
    world.sync(&scene(fox_vertex_count() * 16), "scene");
    world.render();
    world.render();
    assert!(
        floats(&world.read_buffer("points"))
            .iter()
            .any(|value| *value != 0.0),
        "the fox's vertices are written"
    );
    assert_eq!(world.fault(), None);
    assert!(world.take_events().is_empty());
}

/// A glTF binary of `count` vertices (a multiple of 3): thin triangles side by side.
fn many_triangles(count: usize) -> Vec<u8> {
    let positions: Vec<[f32; 3]> = (0..count)
        .map(|i| {
            let x = (i / 3) as f32 * 1e-4;
            match i % 3 {
                0 => [x, 0.0, 0.0],
                1 => [x, 1.0, 0.0],
                _ => [x + 1e-4, 0.0, 0.0],
            }
        })
        .collect();
    glb(&[(&positions, None, 4)])
}

#[test]
fn a_models_vertices_are_written_when_their_workgroups_overflow_one_dimension_of_the_gpu() {
    let _turn = gpu_turn();
    // 257 workgroups of 64: 16 by 16 by 2 on a GPU dispatching 16 per dimension (Bevy's own
    // passes need 16).
    let count = 16 * 16 * 64 + 2;
    let file =
        std::env::temp_dir().join(format!("tarve-scene3d-spread-{}.glb", std::process::id()));
    std::fs::write(&file, many_triangles(count)).unwrap();
    let scene = document(json!([
        {"id": "camera", "kind": "camera", "scene3d": {"position": [0, 0, 6]}},
        {"id": "points", "kind": "buffer", "scene3d": {"name": "points", "size": count * 16}},
        {"id": "shape", "kind": "model", "src": file.to_str().unwrap(), "scene3d": {
            "vertices": "points",
        }},
    ]));
    let points = |gpu: &Gpu| {
        let mut world = world::World::new(gpu, &Fault::default());
        world.sync(&scene, "scene");
        world.resize((160, 120));
        let mut events = render_until_loaded(&mut world);
        for _ in 0..4 {
            world.render();
        }
        events.extend(world.take_events());
        assert_eq!(world.fault(), None, "nothing reached the device's handler");
        assert!(
            !events.iter().any(|event| event["event"] == "error"),
            "{events:?}"
        );
        floats(&world.read_buffer("points"))
    };
    let spread = points(&gpu_with(wgpu::Limits {
        max_compute_workgroups_per_dimension: 16,
        ..Default::default()
    }));
    let one_dimension = points(&vello_like_gpu());
    let _ = std::fs::remove_file(&file);
    assert!(
        spread.as_chunks::<4>().0.iter().all(|p| p[3] == 1.0),
        "every vertex written"
    );
    assert_eq!(
        spread, one_dimension,
        "as on a GPU dispatching them in one dimension"
    );
}

#[test]
fn a_model_whose_vertices_to_skin_overflow_a_gpu_buffer_is_told_to_its_model_not_the_device() {
    let _turn = gpu_turn();
    // Bevy's mesh buffers take a little over 1 MiB: a GPU whose buffers hold 1.25 MiB, and a
    // model whose 36 bytes per vertex to skin take more.
    let most = 5 << 18;
    let count = (most as usize / 36 / 3 + 1) * 3;
    let file = std::env::temp_dir().join(format!("tarve-scene3d-many-{}.glb", std::process::id()));
    std::fs::write(&file, many_triangles(count)).unwrap();
    let gpu = gpu_with(wgpu::Limits {
        max_buffer_size: most,
        ..Default::default()
    });
    let mut world = world::World::new(&gpu, &Fault::default());
    world.sync(
        &document(json!([
            {"id": "camera", "kind": "camera", "scene3d": {"position": [0, 0, 6]}},
            {"id": "points", "kind": "buffer", "scene3d": {"name": "points", "size": count * 16}},
            {"id": "shape", "kind": "model", "src": file.to_str().unwrap(), "scene3d": {
                "vertices": "points",
            }},
        ])),
        "scene",
    );
    world.resize((160, 120));
    let mut events = render_until_loaded(&mut world);
    for _ in 0..3 {
        world.render();
    }
    events.extend(world.take_events());
    let _ = std::fs::remove_file(&file);
    assert_eq!(world.fault(), None, "nothing reached the device's handler");
    let told: Vec<&Event> = events
        .iter()
        .filter(|event| event["event"] == "error")
        .collect();
    assert_eq!(told.len(), 1, "told once: {events:?}");
    assert_eq!(told[0]["id"], "shape");
    assert!(
        told[0]["message"]
            .as_str()
            .unwrap()
            .starts_with("vertices: "),
        "{told:?}"
    );
}

#[test]
fn a_skinning_pass_the_gpu_cannot_make_is_told_to_every_model_writing_vertices() {
    let _turn = gpu_turn();
    // No compute workgroups: the skinning pass cannot be made (Bevy preprocesses on the CPU).
    let gpu = gpu_with(wgpu::Limits {
        max_compute_workgroup_size_x: 0,
        ..Default::default()
    });
    let size = fox_vertex_count() * 16;
    let fox = |id: &str, buffer: &str| {
        json!({"id": id, "kind": "model", "src": FOX, "scene3d": {
            "scale": 0.02, "vertices": buffer, "animation": {"playing": false},
        }})
    };
    let mut world = world::World::new(&gpu, &Fault::default());
    world.sync(
        &document(json!([
            {"id": "camera", "kind": "camera", "scene3d": {"position": [0, 1, 4], "lookAt": [0, 0.7, 0]}},
            {"id": "a", "kind": "buffer", "scene3d": {"name": "a", "size": size}},
            {"id": "b", "kind": "buffer", "scene3d": {"name": "b", "size": size}},
            fox("left", "a"),
            fox("right", "b"),
        ])),
        "scene",
    );
    world.resize((160, 120));
    let deadline = Instant::now() + std::time::Duration::from_secs(30);
    let mut events = Vec::new();
    while events
        .iter()
        .filter(|event: &&Event| event["event"] == "loaded")
        .count()
        < 2
    {
        world.render();
        events.extend(world.take_events());
        assert!(
            Instant::now() < deadline,
            "the foxes never loaded: {events:?}"
        );
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    for _ in 0..3 {
        world.render();
    }
    events.extend(world.take_events());
    let mut told: Vec<(&str, &str)> = events
        .iter()
        .filter(|event| event["event"] == "error")
        .map(|event| {
            (
                event["id"].as_str().unwrap(),
                event["message"].as_str().unwrap(),
            )
        })
        .collect();
    told.sort();
    assert_eq!(told.len(), 2, "each model told once: {told:?}");
    assert_eq!(
        (told[0].0, told[1].0),
        ("left", "right"),
        "each model told once: {told:?}"
    );
    assert!(
        told[0].1.starts_with("vertices: ") && told[0].1 == told[1].1,
        "{told:?}"
    );
}

#[test]
fn a_shader_pipeline_the_gpu_would_refuse_tells_its_node_and_the_scene_renders_on() {
    let _turn = gpu_turn();
    let shader = |id: &str, code: &str, vertex: Option<&str>, bindings: Value| {
        let mut shader = json!({"code": code, "bindings": bindings});
        if let Some(vertex) = vertex {
            shader["vertex"] = json!(vertex);
        }
        json!({"id": id, "kind": "mesh", "scene3d": {
            "geometry": {"type": "box"}, "position": [0, 0, -3], "material": {"shader": shader},
        }})
    };
    // More storage buffers than a stage may bind once Bevy's view and mesh add theirs.
    let crowded: serde_json::Map<String, Value> = (0..6)
        .map(|i| (format!("b{i}"), json!({"buffer": "cells"})))
        .collect();
    let mut entities = box_scene().as_array().unwrap().clone();
    entities.extend([
        json!({"id": "cells", "kind": "buffer", "scene3d": {"name": "cells", "size": 16}}),
        shader(
            "reads",
            "fn fragment(in: VertexOutput) -> vec4<f32> {\n    cells[0] = 1.0;\n    \
             return vec4<f32>(1.0);\n}\n\
             fn lift(vertex: Vertex) -> VertexOutput {\n    \
             var out = standard_vertex(vertex);\n    out.position.y += cells[1];\n    \
             return out;\n}",
            Some("lift"),
            json!({"cells": {"buffer": "cells", "access": "read_write"}}),
        ),
        shader(
            "large",
            "fn fragment(in: VertexOutput) -> vec4<f32> {\n    return cells[3];\n}",
            None,
            json!({"cells": {"buffer": "cells", "type": "array<vec4<f32>, 4>"}}),
        ),
        shader(
            "crowded",
            "fn fragment(in: VertexOutput) -> vec4<f32> {\n    \
             return vec4<f32>(b0[0] + b1[0] + b2[0] + b3[0] + b4[0] + b5[0]);\n}",
            None,
            Value::Object(crowded),
        ),
    ]);
    let mut world = world_of(&document(Value::Array(entities)));
    render_still(&mut world);
    assert_eq!(world.fault(), None, "nothing reached the device's handler");
    let mut events = world.take_events();
    events.sort_by_key(|event| event["id"].as_str().unwrap().to_string());
    let told: Vec<(&str, &str)> = events
        .iter()
        .map(|event| {
            assert_eq!(event["event"], "error", "{event}");
            (
                event["id"].as_str().unwrap(),
                event["message"].as_str().unwrap(),
            )
        })
        .collect();
    assert_eq!(told.len(), 3, "each told once: {told:?}");
    assert_eq!(told[0].0, "crowded");
    assert!(
        told[0].1.starts_with("material.shader: ") && told[0].1.contains("StorageBuffers"),
        "{told:?}"
    );
    assert_eq!(
        told[1..],
        [
            (
                "large",
                "material.shader: \"cells\": its type takes 64 bytes, more than its buffer's 16"
            ),
            (
                "reads",
                "material.shader: \"cells\": the vertex function cannot use a binding the \
                 shader writes"
            ),
        ]
    );
    assert_box_drawn(&world.read_pixels().unwrap());
}

#[test]
fn a_resource_name_held_twice_is_told_to_the_node_not_holding_it_wherever_it_is() {
    let _turn = gpu_turn();
    let cells = |id: &str, data: [u32; 2]| json!({"id": id, "kind": "buffer", "scene3d": {"name": "cells", "data": data}});
    let mut world = world_of(&document(json!([cells("first", [1, 2])])));
    assert_eq!(floats(&world.read_buffer("cells")), [1.0, 2.0]);
    // A second node of the name comes before the first in the tree.
    world.sync(
        &document(json!([cells("second", [3, 4]), cells("first", [1, 2])])),
        "scene",
    );
    assert_eq!(
        world.take_events(),
        [json!({"type": "scene", "id": "second", "event": "error",
            "message": "another buffer or texture of the scene is named \"cells\""})]
    );
    assert_eq!(
        floats(&world.read_buffer("cells")),
        [1.0, 2.0],
        "the first keeps it"
    );
    world.sync(&document(json!([cells("second", [3, 4])])), "scene");
    assert!(world.take_events().is_empty());
    assert_eq!(
        floats(&world.read_buffer("cells")),
        [3.0, 4.0],
        "the first gone, the second holds the name"
    );
}

#[test]
fn a_pass_or_shader_binding_a_missing_resource_is_told_once_as_other_resources_change() {
    let _turn = gpu_turn();
    let scene = |others: usize| {
        let mut entities = vec![
            json!({"id": "camera", "kind": "camera", "scene3d": {"position": [0, 0, 4]}}),
            json!({"id": "pass", "kind": "compute", "scene3d": {
                "code": "@compute @workgroup_size(1)\nfn main() {\n    data[0] = 1.0;\n}",
                "bindings": {"data": {"buffer": "missing", "access": "read_write"}},
            }}),
            json!({"id": "box", "kind": "mesh", "scene3d": {
                "geometry": {"type": "box"},
                "material": {"shader": {
                    "code": "fn fragment(in: VertexOutput) -> vec4<f32> {\n    \
                             return vec4<f32>(data[0]);\n}",
                    "bindings": {"data": {"buffer": "missing"}},
                }},
            }}),
        ];
        entities.extend((0..others).map(|i| {
            json!({"id": format!("o{i}"), "kind": "buffer", "scene3d": {"name": format!("o{i}"), "size": 16}})
        }));
        document(Value::Array(entities))
    };
    let mut world = world_of(&scene(0));
    for _ in 0..3 {
        world.render();
    }
    let told: Vec<Value> = world
        .take_events()
        .iter()
        .map(|event| event["id"].clone())
        .collect();
    assert_eq!(told, [json!("pass"), json!("box")]);
    for others in [1, 2, 0] {
        world.sync(&scene(others), "scene");
        for _ in 0..3 {
            world.render();
        }
        assert_eq!(
            world.take_events(),
            Vec::<Value>::new(),
            "an unrelated buffer made or gone tells nothing again"
        );
    }
}

#[test]
fn a_shader_imports_from_bevys_library_and_a_missing_module_is_told_without_waiting_for_it() {
    let _turn = gpu_turn();
    // The shader reads the item it imports.
    let scene = |module: &str, item: &str| {
        document(json!([
            {"id": "camera", "kind": "camera", "scene3d": {"position": [0, 0, 4]}},
            {"id": "box", "kind": "mesh", "scene3d": {
                "geometry": {"type": "box", "size": [1.6, 1.6, 1.6]},
                "material": {"shader": {"code": format!(
                    "import {module}::{item};\n\
                     fn fragment(in: VertexOutput) -> vec4<f32> {{\n    \
                     return vec4<f32>({item} / 4.0, 0.0, 0.0, 1.0);\n}}"
                )}},
            }},
        ]))
    };
    let mut world = world_of(&scene("bevy_render::maths", "PI"));
    render_still(&mut world);
    assert!(world.take_events().is_empty());
    let middle = pixel(&world.read_pixels().unwrap(), 80, 60);
    assert!(
        middle[0] > middle[2] + 60,
        "the box shows PI / 4 in red: {middle:?}"
    );
    world.sync(&scene("nowhere", "thing"), "scene");
    render_still(&mut world);
    assert_eq!(
        world.take_events(),
        [json!({"type": "scene", "id": "box", "event": "error",
            "message": "material.shader: no module to import as `nowhere::thing`"})]
    );
}

#[test]
fn a_model_whose_scene_cannot_spawn_reports_an_error_and_the_scene_settles() {
    let _turn = gpu_turn();
    let camera = json!({"id": "camera", "kind": "camera", "scene3d": {"position": [0, 1, 4]}});
    let mut world = world_of(&document(json!([camera])));
    render_still(&mut world);
    // A registry without the types the file's scene is made of, where Bevy's spawner panics.
    world
        .bevy_world()
        .insert_resource(bevy::ecs::reflect::AppTypeRegistry::default());
    world.sync(
        &document(
            json!([camera, {"id": "fox", "kind": "model", "src": FOX, "scene3d": {"scale": 0.02}}]),
        ),
        "scene",
    );
    let events = render_until_loaded(&mut world);
    assert_eq!(events.len(), 1, "{events:?}");
    assert_eq!(
        (&events[0]["id"], &events[0]["event"]),
        (&json!("fox"), &json!("error"))
    );
    assert!(
        events[0]["message"]
            .as_str()
            .unwrap()
            .starts_with("world contains"),
        "{events:?}"
    );
    render_still(&mut world);
    assert!(world.take_events().is_empty());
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
    let mut world = world::World::with_setup(&gpu, &Fault::default(), super::bench::setup());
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
    let settings = props::Settings::read(None);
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

/// A floor and a box over it seen at a slant, lit by `light` (a light node's `scene3d`) alone:
/// where a light, and the box's shadow, show.
fn lit(light: Option<Value>) -> Tree {
    lit_with(light, Vec::new())
}

/// `lit`'s scene with the entities `more`.
fn lit_with(light: Option<Value>, more: Vec<Value>) -> Tree {
    let mut entities = vec![
        json!({"id": "camera", "kind": "camera", "scene3d": {
            "position": [0, 4, 5], "lookAt": [0, 0, 0],
        }}),
        json!({"id": "floor", "kind": "mesh", "scene3d": {
            "geometry": {"type": "plane", "size": [8, 8]}, "material": {"color": "#cccccc"},
        }}),
        json!({"id": "box", "kind": "mesh", "scene3d": {
            "position": [0, 0.8, 0], "geometry": {"type": "box", "size": [1, 1, 1]},
            "material": {"color": "#ff8800"},
        }}),
    ];
    if let Some(light) = light {
        entities.push(json!({"id": "light", "kind": "light", "scene3d": light}));
    }
    entities.extend(more);
    document(Value::Array(entities))
}

fn pixels(world: &world::World) -> Vec<u8> {
    world.read_pixels().unwrap().data.data().to_vec()
}

/// The picture `tree`'s scene shows in a world of its own (`picture_with`).
fn settled_picture(tree: &Tree) -> Vec<u8> {
    picture_with(tree, world::Setup::default())
}

/// The picture `world` settles on once its scene is `tree`.
fn picture_after(world: &mut world::World, tree: &Tree) -> Vec<u8> {
    world.sync(tree, "scene");
    render_still(world);
    assert!(world.take_events().is_empty());
    pixels(world)
}

fn assert_same_picture(seen: &[u8], expected: &[u8], what: &str) {
    assert_eq!(seen.len(), expected.len(), "{what}: the picture's size");
    let differing = seen
        .chunks(4)
        .zip(expected.chunks(4))
        .filter(|(seen, expected)| seen != expected)
        .count();
    let most = seen
        .iter()
        .zip(expected)
        .map(|(seen, expected)| seen.abs_diff(*expected))
        .max()
        .unwrap_or(0);
    assert_eq!(
        differing, 0,
        "{what}: pixels differing (by up to {most} in a channel)"
    );
}

fn with(light: &Value, changes: Value) -> Value {
    let mut light = light.clone();
    if let (Some(light), Value::Object(changes)) = (light.as_object_mut(), changes) {
        light.extend(changes);
    }
    light
}

#[test]
fn a_light_casting_shadows_draws_as_one_made_so_once_turned_on_off_and_on_again() {
    let _turn = gpu_turn();
    for light in [
        json!({"type": "directional", "position": [2, 4, 1], "intensity": 8000}),
        json!({"type": "point", "position": [1.5, 3, 1]}),
        json!({"type": "spot", "position": [1.5, 3, 1], "angle": 0.8}),
    ] {
        let casting = with(&light, json!({"shadows": true}));
        let shadowed = settled_picture(&lit(Some(casting.clone())));
        let unshadowed = settled_picture(&lit(Some(light.clone())));
        assert!(shadowed != unshadowed, "{light}: the box casts a shadow");
        let mut world = world_of(&lit(Some(light.clone())));
        render_still(&mut world);
        for (step, light, expected) in [
            ("turned on", &casting, &shadowed),
            ("off", &light, &unshadowed),
            ("on again", &casting, &shadowed),
        ] {
            let seen = picture_after(&mut world, &lit(Some(light.clone())));
            assert_same_picture(&seen, expected, &format!("{light}: shadows {step}"));
        }
    }
}

#[test]
fn a_shadow_casting_light_turned_to_nothing_draws_as_none_and_as_before_once_back() {
    let _turn = gpu_turn();
    let dark = settled_picture(&lit(None));
    for light in [
        json!({"type": "directional", "position": [2, 4, 1], "intensity": 8000, "shadows": true}),
        json!({"type": "point", "position": [1.5, 3, 1], "shadows": true}),
        json!({"type": "spot", "position": [1.5, 3, 1], "angle": 0.8, "shadows": true}),
    ] {
        let shining = settled_picture(&lit(Some(light.clone())));
        let mut world = world_of(&lit(Some(light.clone())));
        render_still(&mut world);
        for nothing in [
            json!({"intensity": 0}),
            json!({"color": "#000000"}),
            json!({"visible": false}),
        ] {
            let seen = picture_after(&mut world, &lit(Some(with(&light, nothing.clone()))));
            assert_same_picture(&seen, &dark, &format!("{light} with {nothing}"));
            let seen = picture_after(&mut world, &lit(Some(light.clone())));
            assert_same_picture(&seen, &shining, &format!("{light} back from {nothing}"));
        }
    }
}

#[test]
fn a_light_changed_in_place_or_to_another_kind_draws_as_one_made_so() {
    let _turn = gpu_turn();
    let mut world = world_of(&lit(Some(json!({
        "type": "spot", "position": [1.5, 3, 1], "color": "#ffeedd", "shadows": true,
    }))));
    render_still(&mut world);
    for light in [
        json!({"type": "spot", "position": [1.5, 3, 1], "color": "#88aaff",
               "intensity": 300000, "range": 12, "angle": 0.5, "shadows": true}),
        json!({"type": "point", "position": [-1, 2, 2], "color": "#ff8844", "shadows": true}),
        json!({"type": "point", "position": [-1, 2, 2], "intensity": 600000, "range": 9}),
        json!({"type": "directional", "position": [2, 4, 1], "intensity": 5000, "shadows": true}),
        json!({"type": "directional", "position": [-2, 3, 2], "intensity": 9000,
               "color": "#ffddaa", "shadows": true}),
    ] {
        let expected = settled_picture(&lit(Some(light.clone())));
        let seen = picture_after(&mut world, &lit(Some(light.clone())));
        assert_same_picture(&seen, &expected, &light.to_string());
    }
}

#[test]
fn a_shadow_casting_light_giving_nothing_takes_no_place_among_more_directional_lights_than_bevy_draws()
 {
    let _turn = gpu_turn();
    // Bevy draws ten directional lights, those casting shadows after the others, which go latest
    // made first: a red one, nine lighting only what is unseen (from below), then one giving
    // nothing, which leaves the red one drawn.
    let mut suns = vec![json!({"id": "red", "kind": "light", "scene3d": {
        "type": "directional", "position": [2, 4, 1], "intensity": 6000, "color": "#ff2200",
    }})];
    suns.extend((0..9).map(|i| {
        json!({"id": format!("under{i}"), "kind": "light", "scene3d": {
            "type": "directional", "rotation": [std::f64::consts::FRAC_PI_2, 0, 0],
            "intensity": 400,
        }})
    }));
    let expected = settled_picture(&lit_with(None, suns.clone()));
    let casting = json!({"type": "directional", "position": [-2, 4, 1], "shadows": true});
    for nothing in [json!({"intensity": 0}), json!({"color": "#000000"})] {
        let mut lights = suns.clone();
        lights.push(json!({"id": "nothing", "kind": "light",
                           "scene3d": with(&casting, nothing.clone())}));
        let seen = settled_picture(&lit_with(None, lights));
        assert_same_picture(&seen, &expected, &format!("a light with {nothing}"));
    }
}

/// The bytes of the directional and spot lights' shadow maps and of the point lights' that the
/// scene's device holds, where its backend tells; else those its view binds.
fn shadow_map_bytes(world: &mut world::World, gpu: &Gpu) -> (u64, u64) {
    if let Some(report) = gpu.device.generate_allocator_report() {
        let held = |label: &str| {
            report
                .allocations
                .iter()
                .filter(|allocation| allocation.name == label)
                .map(|allocation| allocation.size)
                .sum()
        };
        return (
            held("directional_light_shadow_map_texture"),
            held("point_light_shadow_map_texture"),
        );
    }
    let bytes = |texture: &wgpu::Texture| {
        let size = texture.size();
        u64::from(size.width) * u64::from(size.height) * u64::from(size.depth_or_array_layers) * 4
    };
    let render = world.render_world();
    let mut views = render.query::<&bevy::pbr::ViewShadowBindings>();
    views
        .iter(render)
        .fold((0, 0), |(directional, point), view| {
            (
                directional + bytes(&view.directional_light_depth_texture),
                point + bytes(&view.point_light_depth_texture),
            )
        })
}

#[test]
fn shadow_maps_shrink_while_no_light_casts_one_and_grow_back_once_one_does() {
    let _turn = gpu_turn();
    let gpu = vello_like_gpu();
    let mut world = world::World::new(&gpu, &Fault::default());
    world.resize((160, 120));
    let sun = json!({"type": "directional", "position": [2, 4, 1], "intensity": 8000});
    let casting = with(&sun, json!({"shadows": true}));
    let mut held = |sun: &Value, lamp: bool| {
        let tree = lit_with(
            Some(sun.clone()),
            vec![json!({"id": "lamp", "kind": "light", "scene3d": {
                "type": "point", "position": [-1, 2, 2], "shadows": lamp,
            }})],
        );
        world.sync(&tree, "scene");
        // Bevy lets go of a texture no frame used for three frames.
        for _ in 0..5 {
            world.render();
        }
        let _ = gpu.device.poll(wgpu::PollType::wait_indefinitely());
        shadow_map_bytes(&mut world, &gpu)
    };
    const MIB: u64 = 1 << 20;
    // Bevy's sizes: a 2048² layer of 4-byte depth per cascade, six 1024² faces per point light.
    let (cascades, cube) = (16 * MIB, 24 * MIB);
    let (directional, point) = held(&sun, false);
    assert!(directional < MIB && point < MIB, "{directional} {point}");
    let (directional, point) = held(&casting, false);
    assert!(
        directional >= cascades && point < MIB,
        "{directional} {point}"
    );
    let (directional, point) = held(&sun, true);
    assert!(directional < MIB && point >= cube, "{directional} {point}");
    let (directional, point) = held(&casting, true);
    assert!(
        directional >= cascades && point >= cube,
        "{directional} {point}"
    );
    for nothing in [json!({"intensity": 0}), json!({"visible": false})] {
        let (directional, point) = held(&with(&casting, nothing.clone()), false);
        assert!(
            directional < MIB && point < MIB,
            "{nothing}: {directional} {point}"
        );
        let (directional, point) = held(&casting, false);
        assert!(
            directional >= cascades && point < MIB,
            "back from {nothing}: {directional} {point}"
        );
    }
    let (directional, point) = held(&sun, false);
    assert!(directional < MIB && point < MIB, "{directional} {point}");
}

#[test]
fn a_shadow_casting_light_hidden_with_its_group_lets_go_of_its_shadow_maps_until_shown_again() {
    let _turn = gpu_turn();
    let gpu = vello_like_gpu();
    let mut world = world::World::new(&gpu, &Fault::default());
    world.resize((160, 120));
    const MIB: u64 = 1 << 20;
    for shown in [true, false, true] {
        let tree = lit_with(
            None,
            vec![
                json!({"id": "group", "kind": "group", "scene3d": {"visible": shown},
                    "children": [
                        {"id": "sun", "kind": "light", "scene3d": {
                            "type": "directional", "position": [2, 4, 1], "intensity": 3000,
                            "shadows": true,
                        }},
                        {"id": "lamp", "kind": "light", "scene3d": {
                            "type": "point", "position": [-1, 2, 2], "shadows": true,
                        }},
                        {"id": "beam", "kind": "light", "scene3d": {
                            "type": "spot", "position": [1.5, 3, -1], "angle": 0.6,
                            "shadows": true,
                        }},
                    ],
                }),
            ],
        );
        world.sync(&tree, "scene");
        // Bevy lets go of a texture no frame used for three frames.
        for _ in 0..5 {
            world.render();
        }
        let _ = gpu.device.poll(wgpu::PollType::wait_indefinitely());
        let (directional, point) = shadow_map_bytes(&mut world, &gpu);
        if shown {
            // Bevy's sizes: a 2048² layer of 4-byte depth per cascade, six 1024² faces per point
            // light.
            assert!(
                directional >= 16 * MIB && point >= 24 * MIB,
                "shown: {directional} {point}"
            );
            assert_same_picture(&pixels(&world), &settled_picture(&tree), "shown");
        } else {
            assert!(
                directional < MIB && point < MIB,
                "hidden: {directional} {point}"
            );
        }
    }
}

#[test]
fn lights_giving_nothing_let_go_of_their_shadow_maps_with_the_last_light_shining_casting() {
    let _turn = gpu_turn();
    let gpu = vello_like_gpu();
    let mut world = world::World::new(&gpu, &Fault::default());
    world.resize((160, 120));
    const MIB: u64 = 1 << 20;
    for casting in [true, false, true] {
        let tree = lit_with(
            None,
            vec![
                json!({"id": "ember", "kind": "light", "scene3d": {
                    "type": "point", "position": [-1, 2, 2], "intensity": 0, "shadows": true,
                }}),
                json!({"id": "glow", "kind": "light", "scene3d": {
                    "type": "spot", "position": [1.5, 3, 1], "angle": 0.8, "intensity": 0,
                    "shadows": true,
                }}),
                json!({"id": "lamp", "kind": "light", "scene3d": {
                    "type": "point", "position": [1, 2, 2], "shadows": casting,
                }}),
                json!({"id": "beam", "kind": "light", "scene3d": {
                    "type": "spot", "position": [-1.5, 3, 1], "angle": 0.8, "shadows": casting,
                }}),
            ],
        );
        world.sync(&tree, "scene");
        // Bevy lets go of a texture no frame used for three frames.
        for _ in 0..5 {
            world.render();
        }
        let _ = gpu.device.poll(wgpu::PollType::wait_indefinitely());
        let (directional, point) = shadow_map_bytes(&mut world, &gpu);
        if casting {
            // Bevy's sizes: a 2048² layer of 4-byte depth per spot light, six 1024² faces per
            // point light.
            assert!(
                directional >= 16 * MIB && point >= 24 * MIB,
                "casting: {directional} {point}"
            );
            assert_same_picture(&pixels(&world), &settled_picture(&tree), "casting");
        } else {
            assert!(
                directional < MIB && point < MIB,
                "not casting: {directional} {point}"
            );
        }
    }
}

/// Bevy as it works by default: each of `world::Setup`'s choices made as Bevy makes it.
const BEVY_SETUP: world::Setup = world::Setup {
    gpu_clustering: true,
    multi_threaded_from: 0,
};

/// The picture `tree`'s scene shows with Bevy working as `setup` says, settled, the GPU idle and
/// two frames more. Bevy's GPU clustering takes a view's far plane from a readback of an earlier
/// frame and, until one came back, clusters only to its first slice's depth (5 m), leaving the
/// point and spot lights out of what lies past it. A readback comes back as wgpu finds its frame
/// done, frames later on Metal than on DX12 or Vulkan: once the GPU is idle every one is back,
/// the next frame hands it to the clustering and the one after clusters with it.
fn picture_with(tree: &Tree, setup: world::Setup) -> Vec<u8> {
    let gpu = vello_like_gpu();
    let mut world = world::World::with_setup(&gpu, &Fault::default(), setup);
    world.sync(tree, "scene");
    world.resize((160, 120));
    render_still(&mut world);
    gpu.device
        .poll(wgpu::PollType::wait_indefinitely())
        .unwrap();
    world.render();
    world.render();
    assert!(world.take_events().is_empty());
    pixels(&world)
}

#[test]
fn each_setup_choice_draws_the_picture_bevys_own_does() {
    let _turn = gpu_turn();
    let copies: Vec<f64> = (0..48)
        .flat_map(|i| {
            let (x, z) = (f64::from(i % 8) * 0.9 - 3.2, f64::from(i / 8) * 0.9 - 2.4);
            [x, 0.15, z, 0.0, f64::from(i) * 0.3, 0.0, 1.0]
        })
        .collect();
    let tree = lit_with(
        Some(json!({
            "type": "directional", "position": [2, 4, 1], "intensity": 3000, "shadows": true,
        })),
        vec![
            json!({"id": "lamp", "kind": "light", "scene3d": {
                "type": "point", "position": [-1, 1.5, 1], "range": 6, "shadows": true,
            }}),
            json!({"id": "lamp2", "kind": "light", "scene3d": {
                "type": "point", "position": [0.5, 1, 1.5], "range": 4, "color": "#4488ff",
            }}),
            json!({"id": "spot", "kind": "light", "scene3d": {
                "type": "spot", "position": [1.5, 3, -1], "angle": 0.6, "color": "#ffaa66",
            }}),
            json!({"id": "dots", "kind": "instances", "scene3d": {
                "geometry": {"type": "box", "size": [0.3, 0.3, 0.3]},
                "material": {"color": "#22cc88"}, "instances": copies,
            }}),
            json!({"id": "glass", "kind": "mesh", "scene3d": {
                "position": [-1.2, 0.8, 0.8], "geometry": {"type": "sphere", "radius": 0.5},
                "material": {"color": "#ffffff", "opacity": 0.5},
            }}),
            json!({"id": "painted", "kind": "mesh", "scene3d": {
                "position": [1.4, 0.6, 0.8], "geometry": {"type": "box", "size": [0.8, 0.8, 0.8]},
                "material": {"shader": {"code": "fn fragment(in: VertexOutput) -> vec4<f32> {\n    \
                    return vec4<f32>(fract(in.world_position.xyz * 2.0), 1.0);\n}"}},
            }}),
        ],
    );
    let expected = picture_with(&tree, BEVY_SETUP);
    for (choice, setup) in [
        (
            "CPU clustering",
            world::Setup {
                gpu_clustering: false,
                ..BEVY_SETUP
            },
        ),
        (
            "schedules on the calling thread",
            world::Setup {
                multi_threaded_from: usize::MAX,
                ..BEVY_SETUP
            },
        ),
    ] {
        assert_same_picture(&picture_with(&tree, setup), &expected, choice);
    }
}

#[test]
fn a_shader_material_worn_again_after_the_last_went_is_checked_as_the_first_was() {
    let _turn = gpu_turn();
    let scene = |material: Value| {
        let mut entities = box_scene().as_array().unwrap().clone();
        entities.extend([
            json!({"id": "cells", "kind": "buffer", "scene3d": {"name": "cells", "size": 16}}),
            json!({"id": "large", "kind": "mesh", "scene3d": {
                "geometry": {"type": "box"}, "position": [0, 0, -3], "material": material,
            }}),
        ]);
        document(Value::Array(entities))
    };
    let large = json!({"shader": {
        "code": "fn fragment(in: VertexOutput) -> vec4<f32> {\n    return cells[3];\n}",
        "bindings": {"cells": {"buffer": "cells", "type": "array<vec4<f32>, 4>"}},
    }});
    let mut world = world_of(&scene(large.clone()));
    for round in 0..2 {
        render_still(&mut world);
        let events = world.take_events();
        assert_eq!(events.len(), 1, "round {round}: {events:?}");
        assert_eq!(
            (&events[0]["id"], &events[0]["message"]),
            (
                &json!("large"),
                &json!(
                    "material.shader: \"cells\": its type takes 64 bytes, more than its buffer's 16"
                )
            ),
            "round {round}"
        );
        world.sync(&scene(json!({"color": "#00ff00"})), "scene");
        render_still(&mut world);
        assert!(world.take_events().is_empty(), "round {round}");
        world.sync(&scene(large.clone()), "scene");
    }
    assert_eq!(world.fault(), None, "nothing reached the device's handler");
}

/// A scene's GPU work alone on a GPU made as Vello's, and the Bevy world whose time its passes
/// read.
fn gpu_work() -> (gpu::Work, bevy::ecs::world::World) {
    bevy::tasks::AsyncComputeTaskPool::get_or_init(bevy::tasks::TaskPool::default);
    let mut world = bevy::ecs::world::World::new();
    world.insert_resource(bevy::time::Time::<()>::default());
    (gpu::Work::new(&vello_like_gpu()), world)
}

/// `nodes` as the scene hands them to its GPU work: each a version of its own.
fn gpu_nodes(nodes: Value) -> Vec<std::sync::Arc<Node>> {
    serde_json::from_value::<Vec<Node>>(nodes)
        .unwrap()
        .into_iter()
        .map(std::sync::Arc::new)
        .collect()
}

/// Syncs `work` with `nodes`, then runs `frames` frames: the events told.
fn sync_and_run(
    work: &mut gpu::Work,
    world: &bevy::ecs::world::World,
    nodes: Value,
    frames: usize,
) -> Vec<Event> {
    let mut events = Vec::new();
    work.sync(&gpu_nodes(nodes), &mut events);
    for _ in 0..frames {
        work.run(world, std::iter::empty(), &mut events);
    }
    events
}

#[test]
fn passes_recorded_together_run_in_tree_order_each_seeing_the_writes_before_it() {
    let _turn = gpu_turn();
    let (mut work, world) = gpu_work();
    let scene = |added: f64| {
        json!([
            {"id": "cells", "kind": "buffer", "scene3d": {"name": "cells", "size": 16, "data": [1, 0, 0, 0]}},
            {"id": "volume", "kind": "texture", "scene3d": {
                "name": "volume", "dimension": "3d", "size": [1, 1, 1], "format": "r32float",
            }},
            cells_pass("double", "cells[0] = cells[0] * 2.0;"),
            {"id": "store", "kind": "compute", "scene3d": {
                "code": format!("@compute @workgroup_size(1)\nfn main() {{\n    \
                    textureStore(volume, vec3<u32>(0u), vec4<f32>(cells[0] + {added:.1}));\n}}"),
                "bindings": {
                    "cells": {"buffer": "cells"},
                    "volume": {"texture": "volume", "access": "write"},
                },
            }},
            {"id": "load", "kind": "compute", "scene3d": {
                "code": "@compute @workgroup_size(1)\nfn main() {\n    \
                    cells[1] = textureLoad(volume, vec3<i32>(0), 0).r;\n}",
                "bindings": {
                    "cells": {"buffer": "cells", "access": "read_write"},
                    "volume": {"texture": "volume"},
                },
            }},
            cells_pass("sum", "cells[2] = cells[2] + cells[1];"),
        ])
    };
    // Two frames, the second recorded together; then the middle pass made again runs on its own
    // between the others.
    let mut events = sync_and_run(&mut work, &world, scene(1.0), 2);
    events.extend(sync_and_run(&mut work, &world, scene(2.0), 2));
    assert!(events.is_empty(), "{events:?}");
    // Doubled each frame from 1; stored plus 1 (then 2), loaded, and summed.
    let (doubled, loaded) = (16.0, 16.0 + 2.0);
    let summed = (2.0 + 1.0) + (4.0 + 1.0) + (8.0 + 2.0) + loaded;
    assert_eq!(
        floats(&work.read_buffer("cells")),
        [doubled, loaded, summed, 0.0]
    );
}

#[test]
fn a_pass_failing_among_those_recorded_together_is_told_alone_and_the_others_run_on() {
    let _turn = gpu_turn();
    let (mut work, world) = gpu_work();
    let scene = json!([
        {"id": "cells", "kind": "buffer", "scene3d": {"name": "cells", "size": 16}},
        cells_pass("a", "cells[0] = cells[0] + 1.0;"),
        cells_pass("b", "cells[1] = cells[1] + 1.0;"),
        cells_pass("c", "cells[2] = cells[2] + 1.0;"),
    ]);
    let events = sync_and_run(&mut work, &world, scene, 2);
    assert!(events.is_empty(), "{events:?}");
    // More workgroups than the GPU dispatches, as if "b" had run with them.
    work.set_workgroups("b", [1 << 20, 1, 1]);
    let mut told = Vec::new();
    for _ in 0..2 {
        work.run(&world, std::iter::empty(), &mut told);
    }
    assert_eq!(told.len(), 1, "told once: {told:?}");
    assert_eq!(told[0]["id"], "b");
    assert!(
        told[0]["message"]
            .as_str()
            .unwrap()
            .starts_with("compute: "),
        "{told:?}"
    );
    assert_eq!(
        floats(&work.read_buffer("cells")),
        [4.0, 2.0, 4.0, 0.0],
        "the others ran each frame"
    );
}

#[test]
fn new_workgroups_more_than_the_gpu_dispatches_are_told_to_their_pass_alone() {
    let _turn = gpu_turn();
    let (mut work, world) = gpu_work();
    let scene = |workgroups: u32| {
        let mut wide = cells_pass("b", "cells[1] = cells[1] + 1.0;");
        wide["scene3d"]["workgroups"] = json!([workgroups, 1, 1]);
        json!([
            {"id": "cells", "kind": "buffer", "scene3d": {"name": "cells", "size": 16}},
            cells_pass("a", "cells[0] = cells[0] + 1.0;"),
            wide,
            cells_pass("c", "cells[2] = cells[2] + 1.0;"),
        ])
    };
    let events = sync_and_run(&mut work, &world, scene(1), 2);
    assert!(events.is_empty(), "{events:?}");
    let told = sync_and_run(&mut work, &world, scene(1 << 20), 2);
    assert_eq!(told.len(), 1, "told once: {told:?}");
    assert_eq!(told[0]["id"], "b");
    assert_eq!(floats(&work.read_buffer("cells")), [4.0, 2.0, 4.0, 0.0]);
    // Back to one workgroup, it runs again.
    let events = sync_and_run(&mut work, &world, scene(1), 1);
    assert!(events.is_empty(), "{events:?}");
    assert_eq!(floats(&work.read_buffer("cells")), [5.0, 3.0, 5.0, 0.0]);
}

#[test]
fn new_uniform_values_reach_a_pass_without_making_its_pipeline_or_bind_group_again() {
    let _turn = gpu_turn();
    let (mut work, world) = gpu_work();
    let scene = |value: f64| {
        json!([
            {"id": "cells", "kind": "buffer", "scene3d": {"name": "cells", "size": 16}},
            {"id": "fill", "kind": "compute", "scene3d": {
                "code": "@compute @workgroup_size(1)\nfn main() {\n    cells[0] = uniforms.value;\n}",
                "bindings": {"cells": {"buffer": "cells", "access": "read_write"}},
                "uniforms": {"value": value},
            }},
        ])
    };
    let events = sync_and_run(&mut work, &world, scene(1.0), 2);
    assert!(events.is_empty(), "{events:?}");
    assert_eq!(floats(&work.read_buffer("cells"))[0], 1.0);
    let made = work.made();
    let events = sync_and_run(&mut work, &world, scene(5.0), 1);
    assert!(events.is_empty(), "{events:?}");
    assert_eq!(floats(&work.read_buffer("cells"))[0], 5.0, "the new value");
    assert_eq!(work.made(), made, "no pipeline or bind group made again");
}

#[test]
fn passes_of_the_same_code_and_bindings_share_a_pipeline_that_goes_with_the_last() {
    let _turn = gpu_turn();
    let (mut work, world) = gpu_work();
    let cells = json!({"id": "cells", "kind": "buffer", "scene3d": {"name": "cells", "size": 16}});
    let twin = |id: &str| cells_pass(id, "cells[0] = cells[0] + 1.0;");
    let other = cells_pass("other", "cells[1] = cells[1] + 1.0;");
    let events = sync_and_run(
        &mut work,
        &world,
        json!([cells, twin("t1"), twin("t2"), other]),
        1,
    );
    assert!(events.is_empty(), "{events:?}");
    assert_eq!(floats(&work.read_buffer("cells")), [2.0, 1.0, 0.0, 0.0]);
    let (made, _, held) = work.made();
    assert_eq!((made, held), (2, 2), "the twins share one");
    sync_and_run(&mut work, &world, json!([cells, twin("t2"), other]), 1);
    assert_eq!(floats(&work.read_buffer("cells")), [3.0, 2.0, 0.0, 0.0]);
    assert_eq!(work.made().2, 2, "kept for the twin left");
    sync_and_run(&mut work, &world, json!([cells, other]), 0);
    assert_eq!(work.made().2, 1, "gone with the last twin");
    sync_and_run(&mut work, &world, json!([cells]), 0);
    assert_eq!(work.made().2, 0);
}

#[test]
fn passes_sharing_a_pipeline_that_fails_are_each_told_their_own_error_once() {
    let _turn = gpu_turn();
    let (mut work, world) = gpu_work();
    let broken = |id: &str| {
        json!({"id": id, "kind": "compute", "scene3d": {
            "code": "@compute @workgroup_size(1)\nfn main() { undefined(); }",
        }})
    };
    let events = sync_and_run(&mut work, &world, json!([broken("a"), broken("b")]), 3);
    assert_eq!(events.len(), 2, "{events:?}");
    for (event, id, other) in [(&events[0], "a", "b"), (&events[1], "b", "a")] {
        assert_eq!(event["id"], id);
        let message = event["message"].as_str().unwrap();
        assert!(
            message.starts_with("compute: ")
                && message.contains(&format!("'{id}'"))
                && !message.contains(&format!("'{other}'")),
            "{id}: {message}"
        );
    }
}

#[test]
fn the_same_gpu_nodes_again_change_nothing_but_a_resource_not_made_is_tried_again() {
    let _turn = gpu_turn();
    let (mut work, _) = gpu_work();
    let mut events = Vec::new();
    let nodes = gpu_nodes(
        json!([{"id": "cells", "kind": "buffer", "scene3d": {"name": "cells", "size": 16}}]),
    );
    assert!(work.sync(&nodes, &mut events).resources);
    let again = work.sync(&nodes, &mut events);
    assert!(!again.changed && !again.resources);
    assert!(events.is_empty(), "{events:?}");
    // Larger than the GPU makes: tried, and told, at each sync.
    let nodes = gpu_nodes(json!([
        {"id": "huge", "kind": "buffer", "scene3d": {"name": "huge", "size": 1u64 << 50}},
    ]));
    for round in 1..=2 {
        assert!(work.sync(&nodes, &mut events).resources);
        assert_eq!(events.len(), round, "{events:?}");
    }
}

#[test]
fn a_models_vertices_skinned_with_16_bit_joint_indices_match_those_with_32() {
    let _turn = gpu_turn();
    let points = |wide: bool| {
        gpu::WIDE_JOINTS.set(wide);
        let mut world = world_of(&document(json!([
            {"id": "camera", "kind": "camera", "scene3d": {"position": [0, 1, 4], "lookAt": [0, 0.7, 0]}},
            {"id": "points", "kind": "buffer", "scene3d": {"name": "points", "size": fox_vertex_count() * 16}},
            {"id": "fox", "kind": "model", "src": FOX, "scene3d": {
                "scale": 0.02, "vertices": "points", "animation": {"playing": false},
            }},
        ])));
        let mut events = render_until_loaded(&mut world);
        for _ in 0..3 {
            world.render();
        }
        gpu::WIDE_JOINTS.set(false);
        events.extend(world.take_events());
        assert!(
            !events.iter().any(|event| event["event"] == "error"),
            "{events:?}"
        );
        floats(&world.read_buffer("points"))
    };
    let narrow = points(false);
    assert!(narrow.iter().any(|value| *value != 0.0), "written");
    assert_eq!(narrow, points(true));
}

#[test]
fn the_composer_is_freed_with_the_last_shader_material_and_a_new_one_is_still_checked() {
    let _turn = gpu_turn();
    let scene = |material: Value| {
        let mut entities = box_scene().as_array().unwrap().clone();
        entities.extend([
            json!({"id": "cells", "kind": "buffer", "scene3d": {"name": "cells", "size": 16}}),
            json!({"id": "painted", "kind": "mesh", "scene3d": {
                "geometry": {"type": "box"}, "position": [0, 0, -3], "material": material,
            }}),
        ]);
        document(Value::Array(entities))
    };
    let mut world = world_of(&scene(json!({"shader": {
        "code": "fn fragment(in: VertexOutput) -> vec4<f32> {\n    return vec4<f32>(1.0);\n}",
    }})));
    render_still(&mut world);
    assert!(world.take_events().is_empty());
    let composer = {
        let materials = world
            .bevy_world()
            .resource::<bevy::asset::Assets<shader::ShaderMaterial>>();
        let (_, material) = materials.iter().next().expect("the shader material");
        material.key.0.check.composer()
    };
    assert!(
        composer.upgrade().is_some(),
        "made with the shader material"
    );
    world.sync(&scene(json!({"color": "#00ff00"})), "scene");
    render_still(&mut world);
    assert!(world.take_events().is_empty());
    assert_eq!(
        composer.strong_count(),
        0,
        "freed with the last shader material"
    );
    world.sync(
        &scene(json!({"shader": {
            "code": "fn fragment(in: VertexOutput) -> vec4<f32> {\n    return cells[3];\n}",
            "bindings": {"cells": {"buffer": "cells", "type": "array<vec4<f32>, 4>"}},
        }})),
        "scene",
    );
    render_still(&mut world);
    let events = world.take_events();
    assert_eq!(events.len(), 1, "{events:?}");
    assert_eq!(
        (&events[0]["id"], &events[0]["message"]),
        (
            &json!("painted"),
            &json!(
                "material.shader: \"cells\": its type takes 64 bytes, more than its buffer's 16"
            )
        )
    );
    assert_eq!(world.fault(), None, "nothing reached the device's handler");
}

#[test]
fn a_scene_growing_onto_bevys_thread_pool_and_shrinking_off_it_draws_as_one_made_so() {
    let _turn = gpu_turn();
    // The floor, the box and `count` copies: on the pool from 8 meshes, until under 6.
    let scene = |count: u32| {
        let copies: Vec<f64> = (0..count)
            .flat_map(|i| {
                let i = f64::from(i);
                [i * 0.6 - 1.5, 0.15, 1.6, 0.0, i * 0.4, 0.0, 1.0]
            })
            .collect();
        lit_with(
            Some(json!({
                "type": "directional", "position": [2, 4, 1], "intensity": 3000, "shadows": true,
            })),
            vec![json!({"id": "dots", "kind": "instances", "scene3d": {
                "geometry": {"type": "box", "size": [0.3, 0.3, 0.3]},
                "material": {"color": "#22cc88"}, "instances": copies,
            }})],
        )
    };
    let setup = world::Setup {
        multi_threaded_from: 8,
        ..world::Setup::default()
    };
    let mut world = world::World::with_setup(&vello_like_gpu(), &Fault::default(), setup);
    world.resize((160, 120));
    for (count, multi_threaded) in [
        (2, false),
        (6, true),
        (4, true),
        (3, false),
        (5, false),
        (6, true),
    ] {
        let seen = picture_after(&mut world, &scene(count));
        assert_eq!(world.multi_threaded(), multi_threaded, "{count} copies");
        assert_same_picture(
            &seen,
            &settled_picture(&scene(count)),
            &format!("{count} copies"),
        );
    }
}
