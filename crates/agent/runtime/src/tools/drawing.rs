use super::{ToolDefinition, artifact_catalog, artifacts, media_path, space, view_image};
use crate::space::Source;
use agentelier_agent_turns::{ToolDestination, ToolInvocation};
use image::codecs::png::PngEncoder;
use rhai::{Engine, EvalAltResult, Map, Scope};
use schemars::JsonSchema;
use serde::Deserialize;
use serde_json::json;
use std::{
    collections::BTreeMap,
    path::Path,
    sync::{Arc, Mutex},
};
use tokio_util::sync::CancellationToken;

mod render;
use render::{Layer, Picture};

pub(super) const NAME: &str = "draw_image";
const MAX_EDGE: u32 = 4096;
const MAX_SOURCES: usize = 12;
const MAX_LAYERS: usize = 2048;
const MAX_OPERATIONS: u64 = 100_000;
const MAX_STRING: usize = 16_384;

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct Arguments {
    width: u32,
    height: u32,
    name: Option<String>,
    #[serde(default)]
    #[schemars(
        description = "Optional map of aliases to image sources (up to 12). Each value is a collection path from space_search, absolute or session-relative file, ::artifact[art_…] from this chat, or user:1 for the first image in the latest user message with pictures. PNG/JPEG/WebP/GIF."
    )]
    images: BTreeMap<String, String>,
    script: String,
}

const HELP: &str = concat!(
    "Compose and deliver a static PNG locally. Prefer this over shell for cards, posters, mockups, annotations, text or combining existing images. Return the resulting marker alone in its own paragraph. ",
    "Rhai script, transparent canvas 1..4096 px per side. Constants W,H and sizes[alias] = [width,height]. Top left origin, y down. Call draw(map) in paint order, up to 2048 layers. ",
    r##"Examples: draw(#{kind:"rect",at:[0,0,W,H],fill:"#FDE9E0",gradient:"#EBDAFF"}); draw(#{kind:"image",source:"face",at:[20,20,100,100],radius:50}); draw(#{kind:"text",text:"早安",at:[140,84],size:36,bold:true,fill:"#483D60"}); "##,
    "rect and image at:[x,y,width,height], optional radius in px. image source is an images alias, optional crop:[x,y,w,h] in original pixels, fit: cover (default centered), contain or stretch. ",
    "text at:[x,baselineY], size in px, bold bool, align: left (default), center or right, one line per call. circle at:[cx,cy,r], ellipse at:[cx,cy,rx,ry], line at:[x1,y1,x2,y2], path d:SVG path string. ",
    "Optional keys: fill (#RRGGBB or #RRGGBBAA or none), gradient (vertical end color), stroke (color), stroke_width (px), opacity (0..1), shadow (blur px). Use double-quoted strings."
);

pub(super) fn definition(root: &Path) -> ToolDefinition {
    let root = root.to_owned();
    ToolDefinition {
        declaration: json!({
            "type":"function","name":NAME,"strict":false,
            "description":HELP, "parameters":artifact_catalog::parameters::<Arguments>()
        }),
        run: Arc::new(move |call, cancel, destination| {
            let root = root.clone();
            Box::pin(async move {
                tokio::task::spawn_blocking(move || {
                    let result =
                        compose(&call, &root, &destination, &cancel).and_then(|(bytes, name)| {
                            artifacts::submit(
                                &destination,
                                call.task.origin,
                                name,
                                bytes,
                                false,
                                &cancel,
                            )
                        });
                    artifacts::outcome(result, &cancel)
                })
                .await
                .unwrap_or_else(|error| panic!("Drawing worker failed: {error}"))
            })
        }),
    }
}

fn compose(
    call: &ToolInvocation,
    root: &Path,
    destination: &ToolDestination,
    cancel: &CancellationToken,
) -> Result<(Vec<u8>, Option<String>), String> {
    let args: Arguments = serde_json::from_str(&call.arguments).map_err(|e| e.to_string())?;
    if !(1..=MAX_EDGE).contains(&args.width) || !(1..=MAX_EDGE).contains(&args.height) {
        return Err(format!("画布宽高须在 1 到 {MAX_EDGE} 像素之间。"));
    }
    if args.images.len() > MAX_SOURCES {
        return Err(format!("一次最多使用 {MAX_SOURCES} 张素材。"));
    }
    let mut pictures = BTreeMap::new();
    let mut sizes = Map::new();
    for (alias, value) in args.images {
        if cancel.is_cancelled() {
            return Err("绘图已取消。".into());
        }
        let picture = load(&value, root, call.task.directory.as_deref(), destination)
            .map_err(|error| format!("无法读取素材 {alias}：{error}"))?;
        sizes.insert(
            alias.clone().into(),
            rhai::Dynamic::from_array(vec![
                i64::from(picture.width).into(),
                i64::from(picture.height).into(),
            ]),
        );
        pictures.insert(alias, picture);
    }

    let mut scope = Scope::new();
    scope
        .push_constant("W", i64::from(args.width))
        .push_constant("H", i64::from(args.height))
        .push_constant("sizes", sizes);
    let layers = evaluate(&args.script, &mut scope, cancel)?;
    let bytes = render::png(args.width, args.height, layers, pictures, cancel)?;
    Ok((bytes, args.name))
}

fn load(
    value: &str,
    root: &Path,
    base: Option<&Path>,
    destination: &ToolDestination,
) -> Result<Picture, String> {
    let source = if let Some(number) = value.strip_prefix("user:") {
        Source::UserImage {
            number: number.parse().map_err(|_| "用户图片编号应从 1 开始。")?,
        }
    } else if value.starts_with("::artifact[") || value.starts_with("artifact:") {
        Source::Artifact {
            marker: value.strip_prefix("artifact:").unwrap_or(value).to_owned(),
        }
    } else {
        Source::Local {
            path: media_path(root, base, Path::new(value))?,
        }
    };
    let reader = space::open(source, base, Some(destination)).map_err(|e| e.to_string())?;
    let (image, _) = view_image::read_pixels(reader)?;
    let image = image.into_rgba8();
    let mut data = Vec::new();
    image
        .write_with_encoder(PngEncoder::new(&mut data))
        .map_err(|e| e.to_string())?;
    Ok(Picture {
        width: image.width(),
        height: image.height(),
        bytes: Arc::new(data),
    })
}

fn evaluate(
    script: &str,
    scope: &mut Scope,
    cancel: &CancellationToken,
) -> Result<Vec<Layer>, String> {
    let mut engine = Engine::new();
    let layers = Arc::new(Mutex::new(Vec::new()));
    let output = Arc::clone(&layers);
    let cancellation = cancel.clone();
    engine
        .set_max_operations(MAX_OPERATIONS)
        .set_max_string_size(MAX_STRING)
        .set_max_array_size(MAX_LAYERS)
        .set_max_map_size(MAX_LAYERS)
        .on_progress(move |_| cancellation.is_cancelled().then(|| "绘图已取消".into()))
        .register_fn("draw", move |map: Map| -> Result<(), Box<EvalAltResult>> {
            let mut layers = output
                .lock()
                .unwrap_or_else(|_| panic!("Drawing layers lock poisoned"));
            if layers.len() >= MAX_LAYERS {
                return Err(format!("最多绘制 {MAX_LAYERS} 层。").into());
            }
            // JSON numbers let Rhai integers and floats share pixel coordinates.
            let value =
                serde_json::to_value(rhai::Dynamic::from_map(map)).map_err(|e| e.to_string())?;
            let layer = serde_json::from_value(value)
                .map_err(|e| format!("第 {} 层：{e}", layers.len() + 1))?;
            layers.push(layer);
            Ok(())
        });
    engine
        .run_with_scope(scope, script)
        .map_err(|e| e.to_string())?;
    drop(engine);
    let layers = Arc::into_inner(layers)
        .unwrap_or_else(|| panic!("Drawing engine retained the layer list"))
        .into_inner()
        .unwrap_or_else(|_| panic!("Drawing layers lock poisoned"));
    if layers.is_empty() {
        return Err("脚本没有调用 draw。".into());
    }
    Ok(layers)
}
