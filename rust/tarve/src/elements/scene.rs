//! `<scene>` and its entities `<group>`, `<camera>`, `<light>`, `<mesh>`, `<model>`,
//! `<instances>`, `<buffer>`, `<texture>`, `<compute>`: the nodes `Scene`, `Group`, … make
//! (components/scene.rs).
use crate::components::scene::{
    BufferEntity, CameraEntity, ComputeEntity, Entity, EntityProps, Failing, InstancesEntity, LightEntity, ModelEntity, Painted, Pickable,
    Placed, Resource, Shaped, TextureEntity, entities, entity_tag, scene_kind, scene_props,
};
use crate::dom::Node;
use crate::elements::{ElementProps, Tag, tag};
use crate::surface::props;
use crate::view::View;

tag!(SceneEl, "scene", scene_kind("scene"), [SCENE, OWN]);

scene_props!(SceneEl);

/// A laid-out box rendering the 3D entities inside it.
pub fn scene(props: ElementProps<SceneEl>) -> Node {
    props.into_node()
}

props! {
    impl ElementProps<SceneEl> => OWN {
        pub fn children(self, children: impl View) -> Self {
            self.eager_children(children)
        }
    }
}

entities! {
    group(GroupEl: Placed);
    camera(CameraEl: Placed CameraEntity);
    light(LightEl: Placed LightEntity);
    mesh(MeshEl: Placed Pickable Failing Shaped Painted);
    model(ModelEl: Placed Pickable Failing Painted ModelEntity);
    instances(InstancesEl: Placed Pickable Failing Shaped Painted InstancesEntity);
    buffer(BufferEl: Failing Resource BufferEntity);
    texture(TextureEl: Failing Resource TextureEntity);
    compute(ComputeEl: Failing ComputeEntity);
}

impl Tag for GroupEl { entity_tag!(GroupEl, "group", "group", [PLACED]); }
impl Tag for CameraEl { entity_tag!(CameraEl, "camera", "camera", [PLACED, CAMERA]); }
impl Tag for LightEl { entity_tag!(LightEl, "light", "light", [PLACED, LIGHT]); }
impl Tag for MeshEl { entity_tag!(MeshEl, "mesh", "mesh", [PLACED, PICKABLE, FAILING, SHAPED, PAINTED]); }
impl Tag for ModelEl { entity_tag!(ModelEl, "model", "model", [PLACED, PICKABLE, FAILING, PAINTED, MODEL]); }
impl Tag for InstancesEl { entity_tag!(InstancesEl, "instances", "instances", [PLACED, PICKABLE, FAILING, SHAPED, PAINTED, INSTANCES]); }
impl Tag for BufferEl { entity_tag!(BufferEl, "buffer", "buffer", [FAILING, RESOURCE, BUFFER]); }
impl Tag for TextureEl { entity_tag!(TextureEl, "texture", "texture", [FAILING, RESOURCE, TEXTURE]); }
impl Tag for ComputeEl { entity_tag!(ComputeEl, "compute", "compute", [FAILING, COMPUTE]); }

#[cfg(test)]
mod tests {
    use crate::prelude::*;
    use crate::testing::Headless;
    use serde_json::json;

    #[test]
    fn intrinsic_entities_are_the_components_nodes() {
        let mut app = Headless::new(
            || {
                view! {
                    <scene id="world" tonemapping={false}>
                        <light id="sun" r#type="directional" intensity={2} />
                        <mesh id="box" geometry={{ r#type: "box" }} />
                        <texture id="field" name="field" size={[8, 8]} />
                    </scene>
                }
            },
            None,
        );
        let json = |value: serde_json::Value| serde_json::from_value::<tarve_native::host::scene3d::Scene3d>(value).unwrap().boxed();
        assert_eq!(app.node("world").unwrap().extra().scene3d, json(json!({ "tonemapping": false })));
        assert_eq!(app.node("sun").unwrap().extra().scene3d, json(json!({ "type": "directional", "intensity": 2 })));
        assert_eq!(app.node("box").unwrap().kind_name(), "mesh");
        assert_eq!(app.node("field").unwrap().extra().scene3d, json(json!({ "name": "field", "size": [8, 8] })));
    }
}
