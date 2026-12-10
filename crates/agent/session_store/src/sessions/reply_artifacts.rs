use super::{ArtifactId, Entry, Session, SessionStore, TaskOrigin};
use pulldown_cmark::{Event, Options, Parser, Tag};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use std::{collections::BTreeMap, io};

const MAX_EXPANDED_NODES: usize = 4096;
type ListItem = BTreeMap<String, String>;

#[derive(Clone, Debug, Deserialize, Serialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ReplyArtifactDefinition {
    pub root: ReplyArtifactNode,
}

#[derive(Clone, Debug, Deserialize, Serialize, JsonSchema)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum ReplyArtifactNode {
    Markdown {
        #[schemars(
            description = "Displayable Markdown text with formatting and lists. Embedded images and raw HTML are unavailable here."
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
}

pub enum PreparedReplyArtifactNode {
    Markdown(String),
    Row(Vec<PreparedReplyArtifactNode>),
    Column {
        preferred_width: Option<f32>,
        children: Vec<PreparedReplyArtifactNode>,
    },
    List(Vec<PreparedReplyArtifactNode>),
}

#[derive(Clone, Copy)]
enum Item<'a> {
    OutsideList,
    EmptyListTemplate,
    Present(&'a ListItem),
}

impl ReplyArtifactDefinition {
    fn prepare(&self) -> Result<PreparedReplyArtifactNode, String> {
        let mut remaining = MAX_EXPANDED_NODES;
        self.root.prepare(Item::OutsideList, "root", &mut remaining)
    }
}

impl ReplyArtifactNode {
    fn prepare(
        &self,
        item: Item<'_>,
        path: &str,
        remaining: &mut usize,
    ) -> Result<PreparedReplyArtifactNode, String> {
        *remaining = remaining
            .checked_sub(1)
            .ok_or_else(|| format!("{path} 超出 {MAX_EXPANDED_NODES} 个节点的展开限制"))?;
        let children_at = |children: &[Self], remaining: &mut usize| {
            children
                .iter()
                .enumerate()
                .map(|(index, child)| {
                    child.prepare(item, &format!("{path}.children[{index}]"), remaining)
                })
                .collect::<Result<Vec<_>, _>>()
        };
        match self {
            Self::Markdown { markdown } => {
                let markdown = replace_item_fields(markdown, item)
                    .map_err(|error| format!("{path}.markdown：{error}"))?;
                validate_markdown(&markdown)
                    .map_err(|error| format!("{path}.markdown：{error}"))?;
                Ok(PreparedReplyArtifactNode::Markdown(markdown))
            }
            Self::Row { children } => Ok(PreparedReplyArtifactNode::Row(children_at(
                children, remaining,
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
                    children: children_at(children, remaining)?,
                })
            }
            Self::List { items, template } => {
                if items.is_empty() {
                    template.prepare(
                        Item::EmptyListTemplate,
                        &format!("{path}.template"),
                        remaining,
                    )?;
                }
                let nodes = items
                    .iter()
                    .enumerate()
                    .map(|(index, row)| {
                        template.prepare(
                            Item::Present(row),
                            &format!("{path}.items[{index}]"),
                            remaining,
                        )
                    })
                    .collect::<Result<_, _>>()?;
                Ok(PreparedReplyArtifactNode::List(nodes))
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

fn validate_markdown(markdown: &str) -> Result<(), &'static str> {
    let options = Options::ENABLE_STRIKETHROUGH
        | Options::ENABLE_TASKLISTS
        | Options::ENABLE_TABLES
        | Options::ENABLE_MATH;
    let mut visible = false;
    for event in Parser::new_ext(markdown, options) {
        match event {
            Event::Start(Tag::Image { .. }) => return Err("不能嵌入图片"),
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
    Ok(())
}

#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct ReplyArtifact {
    pub id: ArtifactId,
    pub origin: TaskOrigin,
    pub version: u32,
    // Decode at the reply marker so a malformed definition only affects its own mount.
    #[serde(default)]
    definition: serde_json::Value,
}

impl ReplyArtifact {
    pub fn prepare(&self) -> io::Result<PreparedReplyArtifactNode> {
        let definition: ReplyArtifactDefinition =
            serde_json::from_value(self.definition.clone())
                .map_err(|error| io::Error::new(io::ErrorKind::InvalidData, error))?;
        definition
            .prepare()
            .map_err(|reason| io::Error::new(io::ErrorKind::InvalidData, reason))
    }
}

impl Session {
    pub fn reply_artifact(&self, id: ArtifactId) -> Option<&ReplyArtifact> {
        self.reply_artifacts.get(&id)
    }
}

impl SessionStore {
    pub fn publish_reply_artifact(
        &self,
        session: &mut Session,
        origin: TaskOrigin,
        definition: ReplyArtifactDefinition,
    ) -> io::Result<ReplyArtifact> {
        assert_eq!(
            session.id, origin.session,
            "Reply artifact belongs to another session"
        );
        definition
            .prepare()
            .map_err(|reason| io::Error::new(io::ErrorKind::InvalidInput, reason))?;
        let artifact = ReplyArtifact {
            id: ArtifactId::new(),
            origin,
            version: 1,
            definition: serde_json::to_value(definition)?,
        };
        let _guard = self.lock();
        self.commit_entry(
            session,
            Entry::ReplyArtifactDefined {
                artifact: artifact.clone(),
            },
        )
        .map_err(|error| io::Error::new(error.kind(), format!("无法保存交互产物：{error}")))?;
        Ok(artifact)
    }
}
