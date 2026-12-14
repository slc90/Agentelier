use agentelier_ui_runtime::brp::{BrpError, Request, invalid_params, register_method};
use base64::{Engine as _, engine::general_purpose::STANDARD};
use bevy::{
    prelude::*,
    window::{CursorIcon, CustomCursor},
};
use bevy_widgetry::cursor::{CursorImageSource, CursorStyle, WidgetryCursorTheme};
use image::codecs::png::PngEncoder;

#[derive(serde::Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
struct Frame {
    intent: String,
    index: usize,
}

pub(super) fn register(app: &mut App) {
    #[derive(serde::Serialize, schemars::JsonSchema)]
    struct CursorView {
        intent: String,
        path: Option<String>,
        hotspot: (u16, u16),
        loaded_size: Option<[u32; 2]>,
        frames: usize,
        frame_size: [u32; 2],
        frame_ms: u64,
        active_frame: Option<usize>,
    }

    // The enum keys of WidgetryCursorTheme cannot be encoded as JSON object keys.
    register_method(
        app,
        "ui_cursors",
        "Read the assistant cursor atlases, hotspots, timing and current native frame.",
        |In(params): Request,
         theme: Res<WidgetryCursorTheme>,
         images: Res<Assets<Image>>,
         cursors: Query<&CursorIcon, With<Window>>| {
            params?;
            let mut bindings = Vec::new();
            for (intent, style) in theme.styles() {
                let CursorStyle::Animation(animation) = style else {
                    continue;
                };
                let CursorImageSource::Handle(handle) = &animation.source else {
                    continue;
                };
                let active_frame = cursors.iter().find_map(|cursor| match cursor {
                    CursorIcon::Custom(CustomCursor::Image(image)) if image.handle == *handle => {
                        image.texture_atlas.as_ref().map(|atlas| atlas.index)
                    }
                    _ => None,
                });
                let frame = &animation.frames[0];
                bindings.push(CursorView {
                    intent: format!("{intent:?}"),
                    path: handle.path().map(ToString::to_string),
                    hotspot: animation.hotspot,
                    loaded_size: images.get(handle).map(|asset| asset.size().to_array()),
                    frames: animation.frames.len(),
                    frame_size: frame.rect.size().to_array(),
                    frame_ms: frame.duration.as_millis() as u64,
                    active_frame,
                });
            }
            bindings.sort_by(|a, b| a.intent.cmp(&b.intent));
            Ok(bindings)
        },
    );
    register_method(
        app,
        "ui_cursor_frame",
        "Return one loaded cursor frame as a base64 PNG by intent from ui_cursors and zero-based index.",
        frame_png,
    );
}

fn frame_png(
    In(params): Request<Frame>,
    theme: Res<WidgetryCursorTheme>,
    images: Res<Assets<Image>>,
) -> Result<String, BrpError> {
    let Frame { intent, index } = params?;
    let animation = theme
        .styles()
        .iter()
        .find_map(|(key, style)| match style {
            CursorStyle::Animation(animation) if format!("{key:?}") == intent => Some(animation),
            _ => None,
        })
        .ok_or_else(|| invalid_params("未找到对应的指针动画"))?;
    let frame = animation
        .frames
        .get(index)
        .ok_or_else(|| invalid_params("指针帧索引越界"))?;
    let CursorImageSource::Handle(handle) = &animation.source else {
        return Err(BrpError::internal("该指针没有图集句柄"));
    };
    let atlas = images
        .get(handle)
        .ok_or_else(|| BrpError::internal("指针图集尚未加载"))?;
    let rect = frame.rect;
    let mut png = Vec::new();
    atlas
        .clone()
        .try_into_dynamic()
        .map_err(BrpError::internal)?
        .crop_imm(rect.min.x, rect.min.y, rect.width(), rect.height())
        .write_with_encoder(PngEncoder::new(&mut png))
        .map_err(BrpError::internal)?;
    Ok(STANDARD.encode(png))
}
