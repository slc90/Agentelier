use resvg::usvg;
use serde::Deserialize;
use std::{
    collections::BTreeMap,
    sync::{Arc, LazyLock},
};
use tokio_util::sync::CancellationToken;

pub(super) struct Picture {
    pub width: u32,
    pub height: u32,
    pub bytes: Arc<Vec<u8>>,
}

#[derive(Deserialize)]
pub(super) struct Layer {
    fill: Option<String>,
    gradient: Option<String>,
    stroke: Option<String>,
    stroke_width: Option<f32>,
    opacity: Option<f32>,
    shadow: Option<f32>,
    #[serde(flatten)]
    shape: Shape,
}

#[derive(Deserialize)]
#[serde(tag = "kind", rename_all = "lowercase", deny_unknown_fields)]
enum Shape {
    Rect {
        at: [f32; 4],
        radius: Option<f32>,
    },
    Circle {
        at: [f32; 3],
    },
    Ellipse {
        at: [f32; 4],
    },
    Line {
        at: [f32; 4],
    },
    Path {
        d: String,
    },
    Text {
        at: [f32; 2],
        text: String,
        size: Option<f32>,
        bold: Option<bool>,
        align: Option<Align>,
    },
    Image {
        at: [f32; 4],
        source: String,
        crop: Option<[f32; 4]>,
        radius: Option<f32>,
        fit: Option<Fit>,
    },
}

#[derive(Deserialize)]
#[serde(rename_all = "lowercase")]
enum Align {
    Left,
    Center,
    Right,
}

#[derive(Deserialize)]
#[serde(rename_all = "lowercase")]
enum Fit {
    Cover,
    Contain,
    Stretch,
}

const FONT: &str = "Microsoft YaHei";
const DEFAULT_SIZE: f32 = 32.0;
const MAX_BLUR: f32 = 64.0;
const MAX_SVG_BYTES: usize = 2 * 1024 * 1024;
static FONTS: LazyLock<Result<Arc<usvg::fontdb::Database>, String>> = LazyLock::new(|| {
    let dir = std::path::PathBuf::from(
        std::env::var_os("WINDIR").unwrap_or_else(|| panic!("Missing Windows directory")),
    )
    .join("Fonts");
    let mut db = usvg::fontdb::Database::new();
    for file in ["msyh.ttc", "msyhbd.ttc"] {
        db.load_font_data(
            std::fs::read(dir.join(file)).map_err(|e| format!("无法读取字体 {file}：{e}"))?,
        );
    }
    Ok(Arc::new(db))
});

pub(super) fn png(
    width: u32,
    height: u32,
    layers: Vec<Layer>,
    pictures: BTreeMap<String, Picture>,
    cancel: &CancellationToken,
) -> Result<Vec<u8>, String> {
    let mut svg = format!(
        r#"<svg xmlns="http://www.w3.org/2000/svg" xmlns:xlink="http://www.w3.org/1999/xlink" width="{width}" height="{height}" stroke-linecap="round" stroke-linejoin="round" font-family="{FONT}">"#
    );
    let mut options = usvg::Options {
        image_rendering: usvg::ImageRendering::OptimizeQuality,
        ..Default::default()
    };
    for (i, layer) in layers.into_iter().enumerate() {
        if matches!(layer.shape, Shape::Text { .. }) {
            options.fontdb = FONTS.clone()?;
        }
        layer
            .append(&mut svg, i, &pictures)
            .map_err(|e| format!("第 {} 层：{e}", i + 1))?;
        if svg.len() > MAX_SVG_BYTES {
            return Err("绘图内容太复杂，请简化路径或减少图层。".into());
        }
    }
    svg.push_str("</svg>");
    // Resolve only generated numeric references, never file paths or nested SVGs.
    let images: Vec<_> = pictures.into_values().map(|p| p.bytes).collect();
    options.image_href_resolver = usvg::ImageHrefResolver {
        resolve_data: Box::new(|_, _, _| None),
        resolve_string: Box::new(move |href, _| {
            images
                .get(href.parse::<usize>().ok()?)
                .cloned()
                .map(usvg::ImageKind::PNG)
        }),
    };
    let tree = usvg::Tree::from_str(&svg, &options).map_err(|e| e.to_string())?;
    if tree.root().children().is_empty() {
        return Err("没有可绘制的内容。".into());
    }
    if cancel.is_cancelled() {
        return Err("绘图已取消。".into());
    }
    let mut pixmap = tiny_skia::Pixmap::new(width, height)
        .unwrap_or_else(|| panic!("Invalid validated drawing size {width}x{height}"));
    resvg::render(
        &tree,
        tiny_skia::Transform::identity(),
        &mut pixmap.as_mut(),
    );
    pixmap.encode_png().map_err(|e| e.to_string())
}

fn paint(key: &str, value: &str) -> Result<String, String> {
    if value == "none" {
        return Ok(if key == "stop-color" {
            r#"stop-color="black" stop-opacity="0""#.to_owned()
        } else {
            format!(r#"{key}="none""#)
        });
    }
    let color = value
        .parse::<svgtypes::Color>()
        .map_err(|_| format!("无效颜色 {value}"))?;
    let channel = key.strip_suffix("-color").unwrap_or(key);
    let opacity = f32::from(color.alpha) / f32::from(u8::MAX);
    Ok(format!(
        r##"{key}="#{:02x}{:02x}{:02x}" {channel}-opacity="{opacity}""##,
        color.red, color.green, color.blue
    ))
}

impl Layer {
    fn append(
        self,
        svg: &mut String,
        i: usize,
        pictures: &BTreeMap<String, Picture>,
    ) -> Result<(), String> {
        let opacity = self.opacity.unwrap_or(1.0);
        let shadow = self.shadow.unwrap_or_default();
        let stroke_width = self.stroke_width.unwrap_or(1.0);
        if !(0.0..=1.0).contains(&opacity)
            || !(0.0..=MAX_BLUR).contains(&shadow)
            || stroke_width < 0.0
        {
            return Err(format!(
                "透明度须在 0 到 1 之间，阴影须在 0 到 {MAX_BLUR} 之间，描边宽度不能为负。"
            ));
        }
        let mut filter = String::new();
        if shadow > 0.0 {
            let offset = shadow / 2.0;
            svg.push_str(&format!(
                r#"<defs><filter id="s{i}" x="-50%" y="-50%" width="200%" height="200%">
                <feDropShadow dx="0" dy="{offset}" stdDeviation="{shadow}" flood-opacity="0.25"/>
                </filter></defs>"#
            ));
            filter = format!(r##"filter="url(#s{i})""##);
        }
        let fill = self.fill.as_deref().unwrap_or("black");
        let stroke =
            self.stroke
                .as_deref()
                .unwrap_or(if matches!(self.shape, Shape::Line { .. }) {
                    fill
                } else {
                    "none"
                });
        let stroke = paint("stroke", stroke)?;
        let fill = if let Some(end) = self.gradient {
            let from = paint("stop-color", fill)?;
            let to = paint("stop-color", &end)?;
            svg.push_str(&format!(
                r#"<defs><linearGradient id="g{i}" x1="0" y1="0" x2="0" y2="1">
                <stop offset="0" {from}/><stop offset="1" {to}/>
                </linearGradient></defs>"#
            ));
            format!(r##"fill="url(#g{i})""##)
        } else {
            paint("fill", fill)?
        };
        svg.push_str(&format!(
            r#"<g opacity="{opacity}" {filter} {fill} {stroke} stroke-width="{stroke_width}">"#
        ));
        match self.shape {
            Shape::Rect {
                at: [x, y, w, h],
                radius,
            } => {
                let radius = radius.unwrap_or_default();
                if w <= 0.0 || h <= 0.0 || radius < 0.0 {
                    return Err("矩形尺寸必须为正，圆角不能为负。".into());
                }
                svg.push_str(&format!(
                    r#"<rect x="{x}" y="{y}" width="{w}" height="{h}" rx="{radius}"/>"#
                ));
            }
            Shape::Circle { at: [x, y, r] } => {
                if r <= 0.0 {
                    return Err("圆半径必须为正。".into());
                }
                svg.push_str(&format!(r#"<circle cx="{x}" cy="{y}" r="{r}"/>"#));
            }
            Shape::Ellipse { at: [x, y, rx, ry] } => {
                if rx <= 0.0 || ry <= 0.0 {
                    return Err("椭圆半径必须为正。".into());
                }
                svg.push_str(&format!(
                    r#"<ellipse cx="{x}" cy="{y}" rx="{rx}" ry="{ry}"/>"#
                ));
            }
            Shape::Line { at: [x, y, u, v] } => {
                svg.push_str(&format!(r#"<line x1="{x}" y1="{y}" x2="{u}" y2="{v}"/>"#))
            }
            Shape::Path { d } => {
                if d.trim().is_empty() || svgtypes::PathParser::from(d.as_str()).any(|s| s.is_err())
                {
                    return Err("无效的 SVG 路径。".into());
                }
                svg.push_str(&format!(r#"<path d="{d}"/>"#));
            }
            Shape::Text {
                at: [x, y],
                text,
                size,
                bold,
                align,
            } => {
                let anchor = match align.unwrap_or(Align::Left) {
                    Align::Left => "start",
                    Align::Center => "middle",
                    Align::Right => "end",
                };
                let weight = if bold.unwrap_or(false) {
                    "bold"
                } else {
                    "normal"
                };
                let size = size.unwrap_or(DEFAULT_SIZE);
                if size <= 0.0 || text.is_empty() || text.contains(['\r', '\n']) {
                    return Err("文字须为非空单行且字号为正。".into());
                }
                let text = text
                    .replace('&', "&amp;")
                    .replace('<', "&lt;")
                    .replace('>', "&gt;");
                svg.push_str(&format!(
                    r#"<text xml:space="preserve" x="{x}" y="{y}" font-size="{size}"
                    font-weight="{weight}" text-anchor="{anchor}">{text}</text>"#
                ));
            }
            Shape::Image {
                at: [x, y, w, h],
                source,
                crop,
                radius,
                fit,
            } => {
                let (index, (_, picture)) = pictures
                    .iter()
                    .enumerate()
                    .find(|(_, (name, _))| **name == source)
                    .ok_or_else(|| format!("images 中未声明 {source}"))?;
                let (iw, ih) = (picture.width as f32, picture.height as f32);
                let [left, top, cw, ch] = crop.unwrap_or([0.0, 0.0, iw, ih]);
                let radius = radius.unwrap_or_default();
                if w <= 0.0
                    || h <= 0.0
                    || radius < 0.0
                    || cw <= 0.0
                    || ch <= 0.0
                    || left < 0.0
                    || top < 0.0
                    || left + cw > iw
                    || top + ch > ih
                {
                    return Err(format!("图片尺寸或裁剪区域无效，原图为 {iw} × {ih}。"));
                }
                let (sx, sy) = (w / cw, h / ch);
                let (sx, sy) = match fit.unwrap_or(Fit::Cover) {
                    Fit::Cover => (sx.max(sy), sx.max(sy)),
                    Fit::Contain => (sx.min(sy), sx.min(sy)),
                    Fit::Stretch => (sx, sy),
                };
                let dx = (w - cw * sx) / 2.0;
                let dy = (h - ch * sy) / 2.0;
                let (cx, cy) = (x + dx.max(0.0), y + dy.max(0.0));
                let (clip_w, clip_h) = (w.min(cw * sx), h.min(ch * sy));
                let (px, py) = (x + dx - left * sx, y + dy - top * sy);
                let (pw, ph) = (iw * sx, ih * sy);
                svg.push_str(&format!(
                    r##"<defs><clipPath id="c{i}">
                    <rect x="{cx}" y="{cy}" width="{clip_w}" height="{clip_h}"
                    rx="{radius}" fill="black" stroke="none"/></clipPath></defs>
                    <image xlink:href="{index}" x="{px}" y="{py}" width="{pw}" height="{ph}"
                    preserveAspectRatio="none" clip-path="url(#c{i})"/>"##
                ));
            }
        }
        svg.push_str("</g>");
        Ok(())
    }
}
