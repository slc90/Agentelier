use super::{ArtifactId, ArtifactMedia, Entry, Session, SessionId, SessionStore, TaskOrigin};
use crate::SliderInput;
use image::{DynamicImage, ImageReader};
use pulldown_cmark::{Event, Options, Parser, Tag};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, HashSet},
    io::{self, BufReader},
    sync::Arc,
};
use uuid::Uuid;

mod actions;
mod drawings;
mod script_sources;
mod spatial;
mod update;
pub use actions::{
    ReplyArtifactEvent, ReplyArtifactInteraction, ReplyArtifactOutput, ReplyArtifactScript,
    ReplyArtifactValue, ReplyArtifactValues, ReplyButtonCommand, ReplyButtonRole,
    ReplyPlaybackSpec,
};
use drawings::DrawingKind;
pub use drawings::{
    CANVAS_2D_SIZE, Canvas2dDrawing, ProjectedCanvasGeometry, ProjectedCanvasItem,
    ReplyArtifactDrawing, ReplyArtifactDrawings,
};
pub use script_sources::ReplyArtifactSkillScript;
use script_sources::{SavedSkillScript, with_script_origin};
pub use spatial::{Canvas3dDrawing, Canvas3dView, ProjectedSpatialGeometry, ProjectedSpatialItem};
pub use update::{PreparedReplyArtifactRevision, ReplyArtifactRevision, ReplyArtifactUpdate};

const MAX_EXPANDED_NODES: usize = 4096;
type ListItem = BTreeMap<String, String>;

#[derive(Clone, Debug, Deserialize, Serialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ReplyArtifactDefinition {
    #[serde(default)]
    pub parameters: BTreeMap<String, ReplyArtifactParameter>,
    pub root: ReplyArtifactNode,
    #[schemars(
        description = "Optional local Rhai program. Read event, state and params, then return a map of parameter updates."
    )]
    pub script: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(
        description = "Use a Rhai entry from an installed Skill instead of an inline script."
    )]
    pub skill_script: Option<ReplyArtifactSkillScript>,
    pub playback: Option<ReplyPlaybackSpec>,
}

#[derive(Clone, Debug, Deserialize, Serialize, JsonSchema)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum ReplyArtifactParameter {
    Number {
        input: SliderInput,
    },
    Choice {
        label: String,
        options: Vec<ReplyArtifactOption>,
        initial: String,
    },
    Boolean {
        label: String,
        initial: bool,
    },
    Text {
        label: String,
        initial: String,
    },
}

#[derive(Clone, Debug, Deserialize, Serialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ReplyArtifactOption {
    pub value: String,
    pub label: String,
    #[serde(default)]
    pub disabled: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Deserialize, Serialize, JsonSchema)]
#[serde(untagged)]
pub enum ReplyArtifactCondition {
    Flag(bool),
    Selected(String),
}

impl ReplyArtifactParameter {
    fn accepts(&self, value: &ReplyArtifactValue) -> bool {
        match (self, value) {
            (Self::Number { input }, ReplyArtifactValue::Number(value)) => input.contains(*value),
            (Self::Choice { options, .. }, ReplyArtifactValue::Text(value)) => {
                options.iter().any(|option| option.value == *value)
            }
            (Self::Boolean { .. }, ReplyArtifactValue::Flag(_)) => true,
            (Self::Text { .. }, ReplyArtifactValue::Text(value)) => !value.contains(['\r', '\n']),
            _ => false,
        }
    }

    fn initial_value(&self) -> ReplyArtifactValue {
        match self {
            Self::Number { input } => ReplyArtifactValue::Number(input.initial),
            Self::Choice { initial, .. } | Self::Text { initial, .. } => {
                ReplyArtifactValue::Text(initial.clone())
            }
            Self::Boolean { initial, .. } => ReplyArtifactValue::Flag(*initial),
        }
    }

    fn set_initial_value(&mut self, value: &ReplyArtifactValue) {
        match (self, value) {
            (Self::Number { input }, ReplyArtifactValue::Number(value)) => input.initial = *value,
            (
                Self::Choice { initial, .. } | Self::Text { initial, .. },
                ReplyArtifactValue::Text(value),
            ) => {
                initial.clone_from(value);
            }
            (Self::Boolean { initial, .. }, ReplyArtifactValue::Flag(value)) => *initial = *value,
            _ => panic!("Validated artifact parameter has an inconsistent type"),
        }
    }

    fn validate(&self) -> Result<(), String> {
        let label = match self {
            Self::Number { input } => return input.validate().map_err(|error| error.to_string()),
            Self::Choice {
                label,
                options,
                initial,
            } => {
                let mut values = HashSet::with_capacity(options.len());
                for option in options {
                    if option.value.trim().is_empty() || option.label.trim().is_empty() {
                        return Err("选项的值和标签不能为空".to_owned());
                    }
                    if !values.insert(option.value.as_str()) {
                        return Err(format!("选项值 {:?} 重复", option.value));
                    }
                }
                if !values.contains(initial.as_str()) {
                    return Err(format!("初始选择 {initial:?} 必须在选项中"));
                }
                label
            }
            Self::Boolean { label, .. } => label,
            Self::Text { label, initial } => {
                if initial.contains(['\r', '\n']) {
                    return Err("文本初值必须是单行内容".to_owned());
                }
                label
            }
        };
        if label.trim().is_empty() {
            return Err("标签不能为空".to_owned());
        }
        Ok(())
    }
}

#[derive(Clone, Debug, Deserialize, Serialize, JsonSchema)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum ReplyArtifactNode {
    Markdown {
        #[schemars(
            description = "Formatted Markdown. Embed a saved session image with an artifact:art_… reference or an attachment:… key."
        )]
        markdown: String,
    },
    Row {
        #[schemars(
            description = "Children in visual order. The content wraps to additional lines when the available width narrows."
        )]
        children: Vec<ReplyArtifactNode>,
    },
    Column {
        #[schemars(
            description = "Preferred width in logical pixels when this column is a child of a row."
        )]
        preferred_width: Option<f32>,
        children: Vec<ReplyArtifactNode>,
    },
    List {
        #[schemars(description = "Ordered rows of text fields referenced by the template.")]
        items: Vec<ListItem>,
        #[schemars(
            description = "Node to repeat for each item. In Markdown use {{item.field}} to insert an item's text field."
        )]
        template: Box<ReplyArtifactNode>,
    },
    Image {
        #[schemars(
            description = "A saved image in this session, as artifact:art_… or attachment:… with the exact saved attachment key."
        )]
        source: String,
        alt: Option<String>,
    },
    Preview {
        #[schemars(description = "The preview background as #RRGGBB.")]
        background: String,
        #[schemars(description = "The preview text color as #RRGGBB.")]
        foreground: String,
        content: Box<ReplyArtifactNode>,
    },
    Slider {
        id: Option<String>,
        #[schemars(
            description = "A local number parameter. Its label, bounds, step and initial value are shared with other subscribers."
        )]
        parameter: String,
    },
    NumberInput {
        id: Option<String>,
        #[schemars(
            description = "A local number parameter. A typed draft changes the parameter only after a valid commit."
        )]
        parameter: String,
    },
    PreviewText {
        text: String,
        #[schemars(
            description = "A local number parameter with a positive range, used as the text font size in logical pixels."
        )]
        font_size: String,
    },
    Choice {
        id: Option<String>,
        parameter: String,
    },
    Toggle {
        id: Option<String>,
        parameter: String,
        #[serde(default)]
        disabled: bool,
    },
    When {
        parameter: String,
        equals: ReplyArtifactCondition,
        content: Box<ReplyArtifactNode>,
    },
    TextInput {
        #[schemars(
            description = "Stable ID used for local input and submit events. Defaults to this node's definition path."
        )]
        id: Option<String>,
        parameter: String,
        #[serde(default)]
        disabled: bool,
    },
    BoundText {
        parameter: String,
    },
    Canvas2d {
        id: String,
        #[schemars(
            description = "Static starting drawing. Omit if the local script sets drawings[id] on mount."
        )]
        initial: Option<Canvas2dDrawing>,
    },
    Canvas3d {
        id: String,
        view: Canvas3dView,
        #[schemars(
            description = "Static starting geometry. Omit if the local script sets drawings[id] on mount."
        )]
        initial: Option<Canvas3dDrawing>,
    },
    Button {
        id: Option<String>,
        label: String,
        #[schemars(
            description = "Optional text parameter displayed below the button as local feedback."
        )]
        result: Option<String>,
        #[serde(default)]
        role: ReplyButtonRole,
        #[serde(default)]
        command: ReplyButtonCommand,
        #[serde(default)]
        disabled: bool,
    },
}

pub struct PreparedReplyArtifact {
    pub root: PreparedReplyArtifactNode,
    pub parameters: BTreeMap<String, ReplyArtifactParameter>,
    pub script: Option<(Arc<ReplyArtifactScript>, ReplyArtifactValues)>,
    pub playback: Option<ReplyPlaybackSpec>,
    pub drawings: ReplyArtifactDrawings,
    pub effective: ReplyArtifactState,
    pub saved: Option<ReplyArtifactState>,
}

pub enum PreparedReplyArtifactNode {
    Markdown {
        markdown: String,
        images: BTreeMap<String, Arc<DynamicImage>>,
    },
    Row(Vec<PreparedReplyArtifactNode>),
    Column {
        preferred_width: Option<f32>,
        children: Vec<PreparedReplyArtifactNode>,
    },
    List(Vec<PreparedReplyArtifactNode>),
    Image {
        source: String,
        image: Arc<DynamicImage>,
        alt: Option<String>,
    },
    Preview {
        background: [u8; 3],
        foreground: [u8; 3],
        content: Box<PreparedReplyArtifactNode>,
    },
    Slider {
        parameter: String,
        id: String,
    },
    NumberInput {
        parameter: String,
        id: String,
    },
    PreviewText {
        text: String,
        font_size: String,
    },
    Choice {
        parameter: String,
        id: String,
    },
    Toggle {
        id: String,
        parameter: String,
        disabled: bool,
    },
    When {
        parameter: String,
        equals: ReplyArtifactCondition,
        content: Box<PreparedReplyArtifactNode>,
    },
    TextInput {
        id: String,
        parameter: String,
        disabled: bool,
    },
    BoundText(String),
    Canvas2d {
        id: String,
    },
    Canvas3d {
        id: String,
        view: Canvas3dView,
    },
    Button {
        id: String,
        label: String,
        result: Option<String>,
        role: ReplyButtonRole,
        command: ReplyButtonCommand,
        disabled: bool,
    },
}

struct Preparation<'a> {
    store: &'a SessionStore,
    owner: SessionId,
    remaining: usize,
    images: BTreeMap<String, Arc<DynamicImage>>,
    parameters: &'a BTreeMap<String, ReplyArtifactParameter>,
    control_ids: HashSet<String>,
    scripted: bool,
    playback: bool,
    canvases: BTreeMap<String, DeclaredCanvas>,
}

struct DeclaredCanvas {
    kind: DrawingKind,
    initial: Option<ReplyArtifactDrawing>,
}

impl Preparation<'_> {
    fn control_id(&mut self, path: &str, id: Option<&str>) -> Result<String, String> {
        let id = id.unwrap_or(path);
        if id.trim().is_empty() || !self.control_ids.insert(id.to_owned()) {
            return Err(format!("{path}.id 必须非空且唯一"));
        }
        Ok(id.to_owned())
    }

    fn canvas(
        &mut self,
        path: &str,
        id: &str,
        kind: DrawingKind,
        initial: Option<ReplyArtifactDrawing>,
    ) -> Result<String, String> {
        let id = self.control_id(path, Some(id))?;
        if let Some(drawing) = &initial {
            drawing
                .validate()
                .map_err(|error| format!("{path}.initial：{error}"))?;
        }
        self.canvases
            .insert(id.clone(), DeclaredCanvas { kind, initial });
        Ok(id)
    }

    fn number(&self, name: &str) -> Result<&SliderInput, String> {
        match self.parameters.get(name) {
            Some(ReplyArtifactParameter::Number { input }) => Ok(input),
            _ => Err(format!("没有名为 {name:?} 的数值参数")),
        }
    }

    fn image(&mut self, source: &str) -> Result<Arc<DynamicImage>, String> {
        if let Some(image) = self.images.get(source) {
            return Ok(Arc::clone(image));
        }
        let file = if let Some(id) = source.strip_prefix("artifact:") {
            let id: ArtifactId = id.parse()?;
            let artifact = self
                .store
                .artifact(self.owner, id)
                .map_err(|error| format!("无法读取会话媒体 {id}：{error}"))?
                .ok_or_else(|| format!("所属会话没有媒体 {id}"))?;
            if !matches!(artifact.media, ArtifactMedia::Image { .. }) {
                return Err(format!("会话媒体 {id} 不是图片"));
            }
            self.store
                .open_artifact(self.owner, id)
                .map_err(|error| format!("无法读取会话图片 {id}：{error}"))?
        } else if let Some(key) = source
            .strip_prefix("attachment:")
            .filter(|key| !key.is_empty())
        {
            self.store
                .open_attachment(self.owner, key)
                .map_err(|error| format!("无法读取会话附件 {key}：{error}"))?
                .ok_or_else(|| format!("所属会话没有附件 {key}"))?
        } else {
            return Err("图片必须引用所属会话内的 artifact:art_… 或 attachment:…".to_owned());
        };
        let image = ImageReader::new(BufReader::new(file))
            .with_guessed_format()
            .map_err(|error| format!("无法识别图片 {source}：{error}"))?
            .decode()
            .map_err(|error| format!("无法解码图片 {source}：{error}"))?;
        let image = Arc::new(image);
        self.images.insert(source.to_owned(), Arc::clone(&image));
        Ok(image)
    }
}

#[derive(Clone, Copy)]
enum Item<'a> {
    OutsideList,
    EmptyListTemplate,
    Present(&'a ListItem),
}

impl ReplyArtifactDefinition {
    fn prepare(
        &self,
        store: &SessionStore,
        owner: SessionId,
        saved: Option<ReplyArtifactState>,
    ) -> Result<PreparedReplyArtifact, String> {
        if let Some(playback) = self.playback
            && (self.script.is_none() || playback.period_ms == 0)
        {
            return Err("播放需要产物脚本和正数 period_ms".to_owned());
        }
        for (name, parameter) in &self.parameters {
            if name.trim().is_empty() {
                return Err("参数名不能为空".to_owned());
            }
            parameter
                .validate()
                .map_err(|error| format!("parameters.{name}：{error}"))?;
        }
        if let Some(saved) = &saved {
            self.validate_state(saved)?;
        }
        let mut preparation = Preparation {
            store,
            owner,
            remaining: MAX_EXPANDED_NODES,
            images: BTreeMap::new(),
            parameters: &self.parameters,
            control_ids: HashSet::new(),
            scripted: self.script.is_some(),
            playback: self.playback.is_some(),
            canvases: BTreeMap::new(),
        };
        let root = self
            .root
            .prepare(Item::OutsideList, "root", &mut preparation)?;
        let mut parameters = self.parameters.clone();
        let declared_canvases: BTreeMap<_, _> = preparation
            .canvases
            .iter()
            .map(|(id, canvas)| (id.clone(), canvas.kind))
            .collect();
        let mut drawings: ReplyArtifactDrawings = preparation
            .canvases
            .into_iter()
            .filter_map(|(id, canvas)| canvas.initial.map(|drawing| (id, drawing)))
            .collect();
        let defaults: ReplyArtifactValues = self
            .parameters
            .iter()
            .map(|(name, parameter)| (name.clone(), parameter.initial_value()))
            .collect();
        let script = self
            .script
            .as_deref()
            .map(|source| {
                let images = preparation
                    .images
                    .into_iter()
                    .map(|(key, image)| (key, (image.width(), image.height())))
                    .collect();
                let script = ReplyArtifactScript::compile(
                    source,
                    self.parameters.clone(),
                    images,
                    declared_canvases.clone(),
                )?;
                let output = script.run(
                    &defaults,
                    &drawings,
                    &ReplyArtifactEvent::Mount,
                    self.playback.map(|_| 0),
                )?;
                drawings.extend(output.drawings);
                Ok::<_, String>((Arc::new(script), output.values))
            })
            .transpose()?;
        let effective = match (&saved, &script) {
            (Some(saved), Some((script, _))) => {
                let output = script.run(
                    &saved.values,
                    &drawings,
                    &ReplyArtifactEvent::Restore {
                        elapsed_ms: saved.elapsed_ms,
                    },
                    None,
                )?;
                drawings.extend(output.drawings);
                ReplyArtifactState {
                    values: output.values,
                    elapsed_ms: saved.elapsed_ms,
                    camera_views: saved.camera_views.clone(),
                }
            }
            (Some(saved), None) => saved.clone(),
            (None, script) => ReplyArtifactState {
                values: script
                    .as_ref()
                    .map_or(defaults, |(_, values)| values.clone()),
                elapsed_ms: self.playback.map(|_| 0),
                camera_views: BTreeMap::new(),
            },
        };
        // Both static and script-driven views need a complete first drawing on mount or restore.
        for id in declared_canvases.into_keys() {
            if !drawings.contains_key(&id) {
                return Err(format!("画布 {id:?} 缺少初始图元批次"));
            }
        }
        for (name, value) in &effective.values {
            parameters
                .get_mut(name)
                .unwrap_or_else(|| panic!("Unknown validated artifact parameter {name}"))
                .set_initial_value(value);
        }
        Ok(PreparedReplyArtifact {
            root,
            parameters,
            script,
            playback: self.playback,
            drawings,
            effective,
            saved,
        })
    }

    fn validate_state(&self, state: &ReplyArtifactState) -> Result<(), String> {
        if state.values.len() != self.parameters.len() {
            return Err("已存状态的参数集合与当前定义不同".to_owned());
        }
        for (name, parameter) in &self.parameters {
            if !state
                .values
                .get(name)
                .is_some_and(|value| parameter.accepts(value))
            {
                return Err(format!("已存参数 {name:?} 不符合当前定义"));
            }
        }
        for (id, view) in &state.camera_views {
            if !self.root.has_spatial_canvas(id) {
                return Err(format!("已存视角引用了未声明的三维画布 {id:?}"));
            }
            view.validate()
                .map_err(|reason| format!("已存三维画布 {id:?} 的视角：{reason}"))?;
        }
        match (self.playback, state.elapsed_ms) {
            (None, None) => Ok(()),
            (Some(playback), Some(_)) if playback.period_ms > 0 => Ok(()),
            _ => Err("已存的播放进度不符合当前定义".to_owned()),
        }
    }
}

impl ReplyArtifactNode {
    fn has_spatial_canvas(&self, id: &str) -> bool {
        match self {
            Self::Canvas3d { id: own, .. } => own == id,
            Self::Row { children } | Self::Column { children, .. } => {
                children.iter().any(|child| child.has_spatial_canvas(id))
            }
            Self::Preview { content, .. } | Self::When { content, .. } => {
                content.has_spatial_canvas(id)
            }
            Self::List { items, template } => !items.is_empty() && template.has_spatial_canvas(id),
            _ => false,
        }
    }

    fn prepare(
        &self,
        item: Item<'_>,
        path: &str,
        preparation: &mut Preparation<'_>,
    ) -> Result<PreparedReplyArtifactNode, String> {
        preparation.remaining = preparation
            .remaining
            .checked_sub(1)
            .ok_or_else(|| format!("{path} 超出 {MAX_EXPANDED_NODES} 个节点的展开限制"))?;
        let children_at = |children: &[Self], preparation: &mut Preparation<'_>| {
            children
                .iter()
                .enumerate()
                .map(|(index, child)| {
                    child.prepare(item, &format!("{path}.children[{index}]"), preparation)
                })
                .collect::<Result<Vec<_>, _>>()
        };
        match self {
            Self::Markdown { markdown } => {
                let markdown = replace_item_fields(markdown, item)
                    .map_err(|error| format!("{path}.markdown：{error}"))?;
                let images = markdown_image_references(&markdown)
                    .map_err(|error| format!("{path}.markdown：{error}"))?
                    .into_iter()
                    .map(|target| {
                        preparation
                            .image(&target)
                            .map(|image| (target, image))
                            .map_err(|error| format!("{path}.markdown：{error}"))
                    })
                    .collect::<Result<_, _>>()?;
                Ok(PreparedReplyArtifactNode::Markdown { markdown, images })
            }
            Self::Row { children } => Ok(PreparedReplyArtifactNode::Row(children_at(
                children,
                preparation,
            )?)),
            Self::Column {
                preferred_width,
                children,
            } => {
                if preferred_width.is_some_and(|width| !width.is_finite() || width <= 0.0) {
                    return Err(format!("{path}.preferred_width 必须是有限的正数"));
                }
                Ok(PreparedReplyArtifactNode::Column {
                    preferred_width: *preferred_width,
                    children: children_at(children, preparation)?,
                })
            }
            Self::List { items, template } => {
                if items.is_empty() {
                    template.prepare(
                        Item::EmptyListTemplate,
                        &format!("{path}.template"),
                        preparation,
                    )?;
                }
                let nodes = items
                    .iter()
                    .enumerate()
                    .map(|(index, row)| {
                        template.prepare(
                            Item::Present(row),
                            &format!("{path}.items[{index}]"),
                            preparation,
                        )
                    })
                    .collect::<Result<_, _>>()?;
                Ok(PreparedReplyArtifactNode::List(nodes))
            }
            Self::Image { source, alt } => {
                let image = preparation
                    .image(source)
                    .map_err(|error| format!("{path}.source：{error}"))?;
                Ok(PreparedReplyArtifactNode::Image {
                    source: source.clone(),
                    image,
                    alt: alt.clone(),
                })
            }
            Self::Preview {
                background,
                foreground,
                content,
            } => {
                let background = preview_color(background)
                    .map_err(|reason| format!("{path}.background：{reason}"))?;
                let foreground = preview_color(foreground)
                    .map_err(|reason| format!("{path}.foreground：{reason}"))?;
                let content = content.prepare(item, &format!("{path}.content"), preparation)?;
                Ok(PreparedReplyArtifactNode::Preview {
                    background,
                    foreground,
                    content: Box::new(content),
                })
            }
            Self::Slider { parameter, id } => {
                preparation
                    .number(parameter)
                    .map_err(|error| format!("{path}.parameter：{error}"))?;
                let id = preparation.control_id(path, id.as_deref())?;
                Ok(PreparedReplyArtifactNode::Slider {
                    parameter: parameter.clone(),
                    id,
                })
            }
            Self::NumberInput { parameter, id } => {
                preparation
                    .number(parameter)
                    .map_err(|error| format!("{path}.parameter：{error}"))?;
                let id = preparation.control_id(path, id.as_deref())?;
                Ok(PreparedReplyArtifactNode::NumberInput {
                    parameter: parameter.clone(),
                    id,
                })
            }
            Self::PreviewText { text, font_size } => {
                let input = preparation
                    .number(font_size)
                    .map_err(|error| format!("{path}.font_size：{error}"))?;
                if input.min as f32 <= 0.0 {
                    return Err(format!("{path}.font_size 的取值范围必须大于零"));
                }
                if text.trim().is_empty() {
                    return Err(format!("{path}.text 必须包含可显示的内容"));
                }
                Ok(PreparedReplyArtifactNode::PreviewText {
                    text: text.clone(),
                    font_size: font_size.clone(),
                })
            }
            Self::Choice { parameter, id } => {
                if !matches!(
                    preparation.parameters.get(parameter),
                    Some(ReplyArtifactParameter::Choice { .. })
                ) {
                    return Err(format!("{path}.parameter 必须引用单选参数"));
                }
                let id = preparation.control_id(path, id.as_deref())?;
                Ok(PreparedReplyArtifactNode::Choice {
                    parameter: parameter.clone(),
                    id,
                })
            }
            Self::Toggle {
                id,
                parameter,
                disabled,
            } => {
                if !matches!(
                    preparation.parameters.get(parameter),
                    Some(ReplyArtifactParameter::Boolean { .. })
                ) {
                    return Err(format!("{path}.parameter 必须引用布尔参数"));
                }
                let id = preparation.control_id(path, id.as_deref())?;
                Ok(PreparedReplyArtifactNode::Toggle {
                    id,
                    parameter: parameter.clone(),
                    disabled: *disabled,
                })
            }
            Self::When {
                parameter,
                equals,
                content,
            } => {
                match (preparation.parameters.get(parameter), equals) {
                    (
                        Some(ReplyArtifactParameter::Boolean { .. }),
                        ReplyArtifactCondition::Flag(_),
                    ) => {}
                    (
                        Some(ReplyArtifactParameter::Choice { options, .. }),
                        ReplyArtifactCondition::Selected(value),
                    ) if options.iter().any(|option| option.value == *value) => {}
                    _ => {
                        return Err(format!(
                            "{path}.equals 必须是参数 {parameter:?} 可取的比较值"
                        ));
                    }
                }
                let content = content.prepare(item, &format!("{path}.content"), preparation)?;
                Ok(PreparedReplyArtifactNode::When {
                    parameter: parameter.clone(),
                    equals: equals.clone(),
                    content: Box::new(content),
                })
            }
            Self::TextInput {
                id,
                parameter,
                disabled,
            } => {
                if !matches!(
                    preparation.parameters.get(parameter),
                    Some(ReplyArtifactParameter::Text { .. })
                ) {
                    return Err(format!("{path}.parameter 必须引用文本参数"));
                }
                let id = preparation.control_id(path, id.as_deref())?;
                Ok(PreparedReplyArtifactNode::TextInput {
                    id,
                    parameter: parameter.clone(),
                    disabled: *disabled,
                })
            }
            Self::BoundText { parameter } => {
                if !matches!(
                    preparation.parameters.get(parameter),
                    Some(ReplyArtifactParameter::Text { .. })
                ) {
                    return Err(format!("{path}.parameter 必须引用文本参数"));
                }
                Ok(PreparedReplyArtifactNode::BoundText(parameter.clone()))
            }
            Self::Canvas2d { id, initial } => {
                let id = preparation.canvas(
                    path,
                    id,
                    DrawingKind::Canvas2d,
                    initial.clone().map(ReplyArtifactDrawing::Canvas2d),
                )?;
                Ok(PreparedReplyArtifactNode::Canvas2d { id })
            }
            Self::Canvas3d { id, view, initial } => {
                view.validate()
                    .map_err(|reason| format!("{path}.view：{reason}"))?;
                let id = preparation.canvas(
                    path,
                    id,
                    DrawingKind::Canvas3d,
                    initial.clone().map(ReplyArtifactDrawing::Canvas3d),
                )?;
                Ok(PreparedReplyArtifactNode::Canvas3d { id, view: *view })
            }
            Self::Button {
                id,
                label,
                result,
                role,
                command,
                disabled,
            } => {
                if !preparation.scripted {
                    return Err(format!("{path} 的按钮需要产物脚本"));
                }
                if !matches!(command, ReplyButtonCommand::Click) && !preparation.playback {
                    return Err(format!("{path} 的播放命令需要产物播放配置"));
                }
                if label.trim().is_empty() {
                    return Err(format!("{path}.label 不能为空"));
                }
                if let Some(result) = result
                    && !matches!(
                        preparation.parameters.get(result),
                        Some(ReplyArtifactParameter::Text { .. })
                    )
                {
                    return Err(format!("{path}.result 必须引用文本参数"));
                }
                let id = preparation.control_id(path, id.as_deref())?;
                Ok(PreparedReplyArtifactNode::Button {
                    id,
                    label: label.clone(),
                    result: result.clone(),
                    role: *role,
                    command: *command,
                    disabled: *disabled,
                })
            }
        }
    }
}

fn replace_item_fields(markdown: &str, item: Item<'_>) -> Result<String, String> {
    let mut result = String::with_capacity(markdown.len());
    let mut rest = markdown;
    while let Some((prefix, suffix)) = rest.split_once("{{item.") {
        result.push_str(prefix);
        let (field, following) = suffix
            .split_once("}}")
            .ok_or_else(|| "列表字段缺少结束的 }}".to_owned())?;
        if field.is_empty() || field.contains(['{', '\n', '\r']) {
            return Err(format!("无效的列表字段 {field:?}"));
        }
        let value = match item {
            Item::OutsideList => return Err(format!("item.{field} 只能在列表模板中使用")),
            Item::EmptyListTemplate => field,
            Item::Present(row) => row
                .get(field)
                .map(String::as_str)
                .ok_or_else(|| format!("该列表项没有字段 {field}"))?,
        };
        for ch in value.chars() {
            if ch.is_ascii_punctuation() {
                result.push('\\');
            }
            result.push(if matches!(ch, '\r' | '\n') { ' ' } else { ch });
        }
        rest = following;
    }
    result.push_str(rest);
    Ok(result)
}

fn preview_color(value: &str) -> Result<[u8; 3], &'static str> {
    let reason = "颜色必须使用 #RRGGBB";
    let hex = value
        .strip_prefix('#')
        .filter(|hex| hex.len() == 6 && hex.bytes().all(|byte| byte.is_ascii_hexdigit()))
        .ok_or(reason)?;
    let channel = |start| u8::from_str_radix(&hex[start..start + 2], 16).map_err(|_| reason);
    Ok([channel(0)?, channel(2)?, channel(4)?])
}

fn markdown_image_references(markdown: &str) -> Result<Vec<String>, &'static str> {
    let options = Options::ENABLE_STRIKETHROUGH
        | Options::ENABLE_TASKLISTS
        | Options::ENABLE_TABLES
        | Options::ENABLE_MATH;
    let mut visible = false;
    let mut images = Vec::new();
    for event in Parser::new_ext(markdown, options) {
        match event {
            Event::Start(Tag::Image { dest_url, .. }) => {
                visible = true;
                images.push(dest_url.into_string());
            }
            Event::Html(_) | Event::InlineHtml(_) => return Err("不能嵌入 HTML"),
            Event::Text(text)
            | Event::Code(text)
            | Event::InlineMath(text)
            | Event::DisplayMath(text) => visible |= !text.trim().is_empty(),
            Event::Rule | Event::TaskListMarker(_) => visible = true,
            _ => (),
        }
    }
    if !visible {
        return Err("必须包含可显示的内容");
    }
    Ok(images)
}

#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct ReplyArtifact {
    pub id: ArtifactId,
    pub origin: TaskOrigin,
    pub version: u32,
    // Decode at the reply marker so a malformed definition only affects its own mount.
    #[serde(default)]
    definition: serde_json::Value,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(super) saved_state: Option<serde_json::Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    script_attachment: Option<Uuid>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    skill_script: Option<SavedSkillScript>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Deserialize, Serialize)]
pub struct ReplyArtifactVersion {
    pub session: SessionId,
    pub artifact: ArtifactId,
    pub version: u32,
}

#[derive(Clone, Debug, PartialEq, Deserialize, Serialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ReplyArtifactState {
    pub values: ReplyArtifactValues,
    pub elapsed_ms: Option<u64>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub camera_views: BTreeMap<String, Canvas3dView>,
}

impl ReplyArtifact {
    pub fn prepare(
        &self,
        store: &SessionStore,
        session: SessionId,
    ) -> io::Result<PreparedReplyArtifact> {
        if self.origin.session != session {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "产物定义不属于当前会话",
            ));
        }
        let (definition, script_origin) = self.load_definition(store)?;
        definition
            .prepare(store, session, self.saved_state()?)
            .map_err(|error| invalid_data(with_script_origin(script_origin.as_deref(), error)))
    }

    fn definition(&self) -> io::Result<ReplyArtifactDefinition> {
        serde_json::from_value(self.definition.clone()).map_err(invalid_data)
    }

    fn saved_state(&self) -> io::Result<Option<ReplyArtifactState>> {
        self.saved_state
            .as_ref()
            .map(|state| {
                serde_json::from_value(state.clone())
                    .map_err(|error| invalid_data(format!("无法读取已存交互状态：{error}")))
            })
            .transpose()
    }
}

impl Session {
    pub fn reply_artifact(&self, id: ArtifactId) -> Option<&ReplyArtifact> {
        self.reply_artifacts.get(&id)
    }
}

impl SessionStore {
    pub fn reply_artifact_state(
        &self,
        session: SessionId,
        id: ArtifactId,
    ) -> io::Result<Option<(u32, ReplyArtifactState)>> {
        let snapshot = self.load(session)?;
        snapshot
            .reply_artifact(id)
            .map(|artifact| {
                artifact
                    .prepare(self, session)
                    .map(|prepared| (artifact.version, prepared.effective))
            })
            .transpose()
    }

    pub fn publish_reply_artifact(
        &self,
        session: &mut Session,
        origin: TaskOrigin,
        mut definition: ReplyArtifactDefinition,
        resolved_skill_script: Option<String>,
    ) -> io::Result<ReplyArtifact> {
        assert_eq!(
            session.id, origin.session,
            "Reply artifact belongs to another session"
        );
        let skill_script = match (definition.skill_script.take(), resolved_skill_script) {
            (None, None) => None,
            (Some(link), Some(source)) if definition.script.is_none() => {
                definition.script = Some(source);
                Some(SavedSkillScript::new(link))
            }
            _ => return Err(invalid_data("交互产物的内联脚本或 Skill 脚本来源不一致")),
        };
        definition
            .prepare(self, session.id, None)
            .map_err(|reason| io::Error::new(io::ErrorKind::InvalidInput, reason))?;
        let backup = if skill_script.is_some() {
            definition.script.take()
        } else {
            None
        };
        let artifact = ReplyArtifact {
            id: ArtifactId::new(),
            origin,
            version: 1,
            definition: serde_json::to_value(definition)?,
            saved_state: None,
            script_attachment: None,
            skill_script,
        };
        let backup_path = artifact.skill_backup_path(self);
        let _guard = self.lock();
        self.commit_artifact_definition(
            session,
            Entry::ReplyArtifactDefined {
                artifact: artifact.clone(),
            },
            backup_path.as_deref().zip(backup.as_deref()),
            "保存交互产物",
        )?;
        Ok(artifact)
    }

    pub fn save_reply_artifact_state(
        &self,
        version: ReplyArtifactVersion,
        state: &ReplyArtifactState,
    ) -> io::Result<Option<Session>> {
        let _guard = self.lock();
        let mut session = match self.load_unlocked(version.session) {
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
            result => result?,
        };
        let Some(artifact) = session
            .reply_artifact(version.artifact)
            .filter(|artifact| artifact.version == version.version)
        else {
            return Ok(None);
        };
        artifact
            .definition()?
            .validate_state(state)
            .map_err(invalid_data)?;
        let state = serde_json::to_value(state)?;
        if artifact.saved_state.as_ref() != Some(&state) {
            self.commit_entry(
                &mut session,
                Entry::ReplyArtifactStateSaved { version, state },
            )?;
        }
        Ok(Some(session))
    }
}

fn invalid_data(error: impl Into<Box<dyn std::error::Error + Send + Sync>>) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, error)
}
