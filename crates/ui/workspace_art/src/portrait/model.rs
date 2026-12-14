use super::PortraitPose;
use bevy::{
    asset::{AssetLoader, LoadContext, RenderAssetUsages, io::Reader},
    image::ImageLoaderSettings,
    mesh::{Indices, PrimitiveTopology, VertexAttributeValues},
    prelude::*,
};
use mocari::{
    ModelRuntime,
    json::Model3,
    moc3::{
        Moc3ArtMeshKeyforms, Moc3ArtMeshes, Moc3CanvasInfo, Moc3Deformers, Moc3DrawOrderGroups,
        Moc3DrawableBlendMode, Moc3Glues, Moc3Ids, Moc3KeyformBindings, Moc3OffscreenInfo,
        Moc3Parts,
    },
};
use std::io::{Error, ErrorKind};

#[derive(Asset, TypePath)]
pub(super) struct PortraitModel {
    runtime: ModelRuntime,
    pub(super) mesh_handle: Option<Handle<Mesh>>,
    #[dependency]
    pub(super) texture: Handle<Image>,
    draw_order: Vec<usize>,
    room: usize,
}

#[derive(Default, TypePath)]
pub(super) struct PortraitLoader;

impl AssetLoader for PortraitLoader {
    type Asset = PortraitModel;
    type Settings = ();
    type Error = Error;

    async fn load(
        &self,
        reader: &mut dyn Reader,
        _: &(),
        context: &mut LoadContext<'_>,
    ) -> Result<PortraitModel, Error> {
        let mut source = Vec::new();
        reader.read_to_end(&mut source).await?;
        let manifest = Model3::from_json_str(std::str::from_utf8(&source).map_err(invalid)?)
            .map_err(invalid)?;
        let [atlas] = manifest.textures() else {
            return Err(invalid(
                "The watercolor portrait requires one texture atlas",
            ));
        };
        let atlas = context.path().resolve_embed_str(atlas).map_err(invalid)?;
        let moc = context
            .path()
            .resolve_embed_str(manifest.moc())
            .map_err(invalid)?;
        let bytes = context.read_asset_bytes(moc).await.map_err(invalid)?;
        let ids = Moc3Ids::parse(&bytes).map_err(invalid)?;
        let room = ids
            .art_meshes()
            .iter()
            .position(|id| id == "Room")
            .ok_or_else(|| invalid("Missing room behind the assistant"))?;
        let runtime = ModelRuntime::new(
            manifest,
            Moc3CanvasInfo::parse(&bytes).map_err(invalid)?,
            Moc3ArtMeshes::parse(&bytes).map_err(invalid)?,
            Moc3ArtMeshKeyforms::parse(&bytes).map_err(invalid)?,
            Moc3Deformers::parse(&bytes).map_err(invalid)?,
            Moc3KeyformBindings::parse(&bytes).map_err(invalid)?,
            ids,
            Moc3OffscreenInfo::parse(&bytes).map_err(invalid)?,
            Moc3Glues::parse(&bytes).map_err(invalid)?,
            Moc3Parts::parse(&bytes).map_err(invalid)?,
            Moc3DrawOrderGroups::parse(&bytes).map_err(invalid)?,
            None,
        )
        .ok_or_else(|| invalid("Invalid watercolor portrait keyforms"))?;
        if runtime.meshes().iter().any(|m| {
            m.texture_index() != 0
                || !m.masks().is_empty()
                || m.blend_mode() != Moc3DrawableBlendMode::Normal
        }) {
            return Err(invalid(
                "The watercolor portrait uses unmasked, alpha-blended atlas layers",
            ));
        }
        let mut draw_order: Vec<_> = (0..runtime.meshes().len()).collect();
        draw_order.sort_by_key(|&i| runtime.meshes()[i].render_order());
        Ok(PortraitModel {
            runtime,
            mesh_handle: None,
            texture: context
                .load_builder()
                .with_settings(|settings: &mut ImageLoaderSettings| {
                    settings.asset_usage = RenderAssetUsages::RENDER_WORLD;
                })
                .load(atlas),
            draw_order,
            room,
        })
    }

    fn extensions(&self) -> &[&str] {
        &["model3.json"]
    }
}

fn invalid(reason: impl std::fmt::Display) -> Error {
    Error::new(ErrorKind::InvalidData, reason.to_string())
}

impl PortraitModel {
    pub(super) fn transform(&self) -> Transform {
        Transform::from_scale(Vec3::splat(self.runtime.canvas().pixels_per_unit()))
    }

    pub(super) fn mesh(&self) -> Mesh {
        let mut indices = Vec::new();
        let mut positions = Vec::new();
        let mut uv = Vec::new();
        let mut colors = Vec::new();
        for &index in &self.draw_order {
            let drawable = &self.runtime.meshes()[index];
            let base = positions.len() as u32;
            indices.extend(drawable.indices().iter().map(|&i| base + u32::from(i)));
            for vertex in drawable.vertices() {
                let [x, y] = vertex.position();
                positions.push([x, y, 0.0]);
                uv.push(vertex.uv());
                colors.push([1.0, 1.0, 1.0, drawable.opacity()]);
            }
        }
        Mesh::new(
            PrimitiveTopology::TriangleList,
            RenderAssetUsages::default(),
        )
        .with_inserted_indices(Indices::U32(indices))
        .with_inserted_attribute(Mesh::ATTRIBUTE_POSITION, positions)
        .with_inserted_attribute(Mesh::ATTRIBUTE_UV_0, uv)
        .with_inserted_attribute(Mesh::ATTRIBUTE_COLOR, colors)
    }

    pub(super) fn deform(&mut self, mesh: &mut Mesh, pose: &PortraitPose) {
        for (name, value) in [
            ("ParamAngleX", pose.head_x),
            ("ParamAngleY", pose.head_y),
            ("ParamBreath", pose.breath),
            ("ParamHairSwing", pose.hair),
            ("ParamEyeLOpen", pose.left_eye),
            ("ParamEyeROpen", pose.right_eye),
            ("ParamEyeBallX", pose.gaze_x),
            ("ParamEyeBallY", pose.gaze_y),
            ("ParamMouthOpenY", pose.mouth),
            ("ParamBrowForm", pose.brow),
            ("ParamMouthForm", pose.smile),
            ("ParamBlush", pose.blush),
            ("ParamAngleZ", pose.tilt),
            ("ParamBodyAngleX", pose.lean),
            ("ParamHandLift", pose.hand),
            ("ParamTuft", pose.tuft),
            ("ParamStar", pose.star),
        ] {
            assert!(
                self.runtime.set_parameter(name, value),
                "Watercolor portrait is missing parameter {name}"
            );
        }
        self.runtime
            .update_meshes()
            .unwrap_or_else(|| panic!("Invalid watercolor portrait deformation"));
        let Some(VertexAttributeValues::Float32x3(positions)) =
            mesh.attribute_mut(Mesh::ATTRIBUTE_POSITION)
        else {
            panic!("Watercolor portrait mesh lost its position buffer");
        };
        let scale = self.runtime.canvas().pixels_per_unit() * Vec2::new(1., -1.);
        let center = super::CANVAS_SIZE.as_vec2() / 2.;
        let displacement = pose.pull.zw() / scale;
        let radius = 148.;
        let mut offset = 0;
        for &i in &self.draw_order {
            let vertices = self.runtime.meshes()[i].vertices();
            let pull = i != self.room && pose.pull.zw().length_squared() > 0.01;
            for (dst, src) in positions[offset..].iter_mut().zip(vertices) {
                let mut position = Vec2::from_array(src.position());
                if pull {
                    let d = position * scale + center - pose.pull.xy();
                    let weight = (1. - d.length_squared() / (radius * radius)).max(0.);
                    position += displacement * weight * weight;
                }
                *dst = position.extend(0.).to_array();
            }
            offset += vertices.len();
        }
        let Some(VertexAttributeValues::Float32x4(colors)) =
            mesh.attribute_mut(Mesh::ATTRIBUTE_COLOR)
        else {
            panic!("Watercolor portrait mesh lost its color buffer");
        };
        let mut offset = 0;
        for &i in &self.draw_order {
            let layer = &self.runtime.meshes()[i];
            let end = offset + layer.vertices().len();
            colors[offset..end].fill([1.0, 1.0, 1.0, layer.opacity()]);
            offset = end;
        }
    }
}
