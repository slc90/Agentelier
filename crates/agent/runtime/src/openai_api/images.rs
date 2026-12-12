use super::{ApiError, OpenAiApi};
use base64::{Engine, engine::general_purpose::STANDARD};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::json;

const MAX_EDGE: u32 = 3840;
const EDGE_MULTIPLE: u32 = 16;
const PIXEL_RANGE: std::ops::RangeInclusive<u64> = 655_360..=8_294_400;
const MAX_EDGE_RATIO: u32 = 3;
const MAX_PROMPT_LENGTH: usize = 32_000;

#[derive(Clone, Copy, Default, Deserialize, Serialize, JsonSchema)]
pub(crate) enum ImageModel {
    #[serde(rename = "gpt-image-2")]
    #[default]
    Image2,
    #[serde(rename = "gpt-image-2.5-sunburst")]
    Image25Sunburst,
    #[serde(rename = "gpt-image-2.5-flare")]
    Image25Flare,
    #[serde(rename = "gpt-image-2.6-sunburst")]
    Image26Sunburst,
    #[serde(rename = "gpt-image-2.6-flare")]
    Image26Flare,
}

#[derive(Clone, Copy, Default, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
enum Quality {
    #[default]
    Auto,
    Low,
    Medium,
    High,
    Xhigh,
    Max,
}

#[derive(Clone, Copy, Default, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
enum Background {
    #[default]
    Auto,
    Opaque,
    Transparent,
}

#[derive(Clone, Copy, Default, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
enum OutputFormat {
    #[default]
    Png,
    Jpeg,
}

#[derive(Default, Deserialize, Serialize, JsonSchema)]
#[serde(default, deny_unknown_fields)]
pub(crate) struct ImageOptions {
    model: ImageModel,
    #[schemars(description = "auto (default) or WIDTHxHEIGHT, for example 1536x1024.")]
    size: Option<String>,
    quality: Quality,
    background: Background,
    output_format: OutputFormat,
}

#[derive(Deserialize)]
struct ImageResponse {
    data: Vec<ImageData>,
}

#[derive(Deserialize)]
struct ImageData {
    b64_json: String,
}

impl ImageOptions {
    fn validate(&self, prompt: &str) -> Result<(), ApiError> {
        if prompt.chars().count() > MAX_PROMPT_LENGTH {
            return Err(ApiError::Request(format!(
                "图片描述不能超过 {MAX_PROMPT_LENGTH} 个字符。"
            )));
        }
        if matches!(self.model, ImageModel::Image2)
            && matches!(self.quality, Quality::Xhigh | Quality::Max)
        {
            return Err(ApiError::Request(
                "gpt-image-2 不支持 xhigh 或 max 画质。".into(),
            ));
        }
        if matches!(self.background, Background::Transparent)
            && matches!(self.output_format, OutputFormat::Jpeg)
        {
            return Err(ApiError::Request("透明背景须使用 PNG 输出。".into()));
        }
        if let Some(size) = self.size.as_deref().filter(|size| *size != "auto")
            && !valid_size(size)
        {
            return Err(ApiError::Request("图片尺寸须为 auto 或有效的宽x高，例如 1536x1024。边长须为 16 的倍数且最多 3840，宽高比须在 1:3 至 3:1 之间，像素数须在 655360 至 8294400 之间。".into()));
        }
        Ok(())
    }
}

fn valid_size(size: &str) -> bool {
    let Some((width, height)) = size.split_once('x') else {
        return false;
    };
    let (Ok(width), Ok(height)) = (width.parse::<u32>(), height.parse::<u32>()) else {
        return false;
    };
    let longest = width.max(height);
    longest <= MAX_EDGE
        && longest <= width.min(height) * MAX_EDGE_RATIO
        && width.is_multiple_of(EDGE_MULTIPLE)
        && height.is_multiple_of(EDGE_MULTIPLE)
        && PIXEL_RANGE.contains(&(u64::from(width) * u64::from(height)))
}

pub(crate) enum EditGuide {
    Markup(String),
    Mask(String),
}

pub(crate) struct EditImage<'a> {
    pub prompt: &'a str,
    pub reference: &'a str,
    pub guide: Option<EditGuide>,
    pub transparent: bool,
    pub size: Option<(u32, u32)>,
}

impl OpenAiApi {
    pub(crate) async fn generate_image(
        &self,
        prompt: &str,
        options: &ImageOptions,
        turn: &str,
    ) -> Result<Vec<u8>, ApiError> {
        options.validate(prompt)?;
        let size = options.size.as_deref().unwrap_or("auto");
        let body = json!({
            "model": options.model, "prompt": prompt, "size": size,
            "quality": options.quality, "background": options.background, "output_format": options.output_format,
        });
        tracing::info!(turn, model = %body["model"], size, quality = %body["quality"],
            background = %body["background"], format = %body["output_format"], "通过 OpenAI Images API 生成图片");
        let bytes = self
            .image_bytes(self.post("images/generations").json(&body))
            .await?;
        let format = match options.output_format {
            OutputFormat::Png => image::ImageFormat::Png,
            OutputFormat::Jpeg => image::ImageFormat::Jpeg,
        };
        if image::guess_format(&bytes).ok() != Some(format) {
            return Err(ApiError::Request(
                "OpenAI 返回的图片格式与请求不符。".into(),
            ));
        }
        Ok(bytes)
    }

    pub(crate) async fn edit_image(
        &self,
        edit: EditImage<'_>,
        turn: &str,
    ) -> Result<Vec<u8>, ApiError> {
        let size = edit.size.map(|(width, height)| format!("{width}x{height}"));
        let options = ImageOptions {
            size,
            ..Default::default()
        };
        options.validate(edit.prompt)?;
        let model = if edit.transparent || matches!(edit.guide, Some(EditGuide::Markup(_))) {
            ImageModel::Image25Sunburst
        } else {
            ImageModel::Image2
        };
        let mut body = json!({
            "model": model, "prompt": edit.prompt,
            "images": [{"image_url": edit.reference}], "quality": "auto", "size": options.size.as_deref().unwrap_or("auto"), "output_format": "png",
        });
        if edit.transparent {
            body["background"] = json!("transparent");
        }
        if let Some(guide) = edit.guide {
            let (field, image_url) = match guide {
                EditGuide::Markup(data) => ("markup", data),
                EditGuide::Mask(data) => ("mask", data),
            };
            body[field] = json!({"image_url": image_url});
        }
        tracing::info!(turn, model = %body["model"], "通过 OpenAI Images API 编辑图片");
        let bytes = self
            .image_bytes(self.post("images/edits").json(&body))
            .await?;
        if !matches!(image::guess_format(&bytes), Ok(image::ImageFormat::Png)) {
            return Err(ApiError::Request(
                "OpenAI 图片编辑服务未返回 PNG 原件。".into(),
            ));
        }
        if let Some(expected) = edit.size {
            let size = image::ImageReader::with_format(
                std::io::Cursor::new(&bytes),
                image::ImageFormat::Png,
            )
            .into_dimensions()
            .map_err(|error| ApiError::Request(format!("无法校验构图尺寸：{error}")))?;
            if size != expected {
                return Err(ApiError::Request(
                    "图片服务返回的尺寸与选定比例不符。".into(),
                ));
            }
        }
        if edit.transparent {
            let image = image::load_from_memory_with_format(&bytes, image::ImageFormat::Png)
                .map_err(|error| ApiError::Request(format!("无法校验去背景结果：{error}")))?;
            if !image.color().has_alpha()
                || !image.to_rgba8().pixels().any(|pixel| pixel[3] < u8::MAX)
            {
                return Err(ApiError::Request("图片服务未返回带透明背景的图片。".into()));
            }
        }
        Ok(bytes)
    }

    async fn image_bytes(&self, request: reqwest::RequestBuilder) -> Result<Vec<u8>, ApiError> {
        let response: ImageResponse = self.send(request).await?;
        let image = response
            .data
            .into_iter()
            .next()
            .ok_or_else(|| ApiError::Request("OpenAI 图片服务未返回图片。".into()))?;
        STANDARD
            .decode(image.b64_json)
            .map_err(|_| ApiError::Request("OpenAI 图片服务返回了无效的图片数据。".into()))
    }
}
