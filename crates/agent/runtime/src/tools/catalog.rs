use super::{ToolDefinition, ToolResult, artifacts, collaboration, drawing, space};
use agentelier_agent_context::MemoryTool;
use agentelier_agent_session_store::{Session, TaskExecution, TaskResources};
use agentelier_agent_turns::ToolDeclarations;
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::{collections::BTreeSet, sync::Arc};

pub(super) const NAME: &str = "load_tools";

#[derive(Clone, Copy, Deserialize, Serialize, PartialEq, Eq, PartialOrd, Ord)]
#[serde(rename_all = "snake_case")]
enum Group {
    Companion,
    Mcp,
    McpResources,
    Skills,
    Sliders,
    Widgets,
    Images,
    Media,
    Memory,
    Tasks,
    Agents,
}

fn group(name: &str) -> Option<Group> {
    match name {
        super::companion::NAME => Some(Group::Companion),
        "mcp_add" | "mcp_enable" | "mcp_disable" | "mcp_delete" | "mcp_list_prompts"
        | "mcp_get_prompt" => Some(Group::Mcp),
        "mcp_list_resources" | "mcp_read_resource" => Some(Group::McpResources),
        "skill_create" | "skill_import" | "skill_delete" => Some(Group::Skills),
        "deliver_slider" | "update_slider" => Some(Group::Sliders),
        "deliver_artifact" => Some(Group::Widgets),
        drawing::NAME | artifacts::GENERATE => Some(Group::Images),
        artifacts::LOCAL | artifacts::WEB | space::SEARCH | space::CHANGE => Some(Group::Media),
        name if name == MemoryTool::Change.name() => Some(Group::Memory),
        "list_async_tasks" | "wait_for_tasks" | "cancel_async_tasks" => Some(Group::Tasks),
        collaboration::NAMESPACE => Some(Group::Agents),
        name if collaboration::is_tool(name) => Some(Group::Agents),
        _ => None,
    }
}

const INDEX: &[(Group, &[&str])] = &[
    (
        Group::Companion,
        &[
            "陪伴模式",
            "陪玩",
            "陪我玩",
            "陪我看",
            "主动提醒",
            "后台提醒",
            "本地通知",
            "持续监听",
            "companion",
            "background alert",
        ],
    ),
    (
        Group::Sliders,
        &["滑块", "滑杆", "滑条", "slider", "range control"],
    ),
    (
        Group::Widgets,
        &[
            "交互控件",
            "交互组件",
            "交互式图",
            "交互式产物",
            "交互式演示",
            "交互式控件",
            "交互式组件",
            "交互式回复",
            "交互式动画",
            "画布",
            "流程图",
            "示意图",
            "架构图",
            "结构图",
            "关系图",
            "思维导图",
            "图表",
            "折线图",
            "柱状图",
            "散点图",
            "饼图",
            "函数图",
            "函数曲线",
            "二维图",
            "三维图",
            "2d图",
            "3d图",
            "交互演示",
            "算法演示",
            "可视化",
            "可交互",
            "复选框",
            "单选框",
            "切换开关",
            "canvas",
            "widget",
            "flowchart",
            "flow chart",
            "diagram",
            "mind map",
            "interactive control",
            "interactive chart",
            "interactive demo",
            "interactive plot",
            "interactive graph",
            "interactive artifact",
            "visualization",
            "line chart",
            "bar chart",
            "pie chart",
            "scatter plot",
            "function plot",
            "2d plot",
            "3d plot",
            "checkbox",
            "radio button",
            "toggle button",
        ],
    ),
    (
        Group::Images,
        &[
            "画图",
            "绘图",
            "做张图",
            "做个图",
            "配字",
            "加字",
            "拼图",
            "合成图",
            "图片合成",
            "截图标注",
            "贺卡",
            "卡片",
            "明信片",
            "海报",
            "效果图",
            "mockup",
            "postcard",
            "poster",
            "collage",
            "画张",
            "画一张",
            "画只",
            "画一只",
            "画幅",
            "画一幅",
            "画个",
            "画一个",
            "生成图",
            "生成个图",
            "生成一张",
            "生成一幅",
            "文生图",
            "生图",
            "image generation",
            "generate an image",
            "generate a picture",
            "create an image",
            "draw a ",
            "draw me ",
            "illustrate ",
        ],
    ),
    (
        Group::Media,
        &[
            "交付媒体",
            "个人空间",
            "自画像",
            "表情包",
            "收藏",
            "资料库",
            "你的相册",
            "你的照片",
            "lumi_space",
            "self-portrait",
            "sticker",
            "发送图片",
            "展示图片",
            "展示音频",
            "播放音频",
            "发张图",
            "deliver media",
            "deliver an image",
            "show an image",
            "play audio",
            "embed an image",
        ],
    ),
    (
        Group::Memory,
        &[
            "请记住",
            "帮我记住",
            "请记下",
            "更新记忆",
            "删除记忆",
            "忘掉我的",
            "remember that",
            "remember my",
            "forget my",
            "update memory",
        ],
    ),
    (
        Group::Tasks,
        &[
            "后台任务",
            "异步任务",
            "后台进程",
            "background task",
            "async task",
            "running process",
            "cancel task",
        ],
    ),
    (
        Group::Agents,
        &[
            "子助手",
            "子代理",
            "子 agent",
            "子agent",
            "子智能体",
            "多智能体",
            "并行助手",
            "委派",
            "分派给",
            "subagent",
            "sub-agent",
            "child agent",
            "delegate to",
            "delegate this",
            "spawn an agent",
            "multiple agents",
        ],
    ),
];

fn match_groups(text: &str, enabled: &mut BTreeSet<Group>) {
    let lower = text.to_ascii_lowercase();
    let any = |words: &[&str]| words.iter().any(|word| lower.contains(word));
    for &(group, words) in INDEX {
        if any(words) {
            enabled.insert(group);
        }
    }
    if lower.contains("rhai") {
        enabled.extend([Group::Images, Group::Widgets]);
    }
    for word in lower.split(|c: char| !c.is_ascii_alphanumeric() && c != '_' && c != '.') {
        if let Some(group) = group(word.trim_matches('.')) {
            enabled.insert(group);
        }
    }
    for (group, words) in [
        (Group::McpResources, &["资源", "resource"][..]),
        (Group::Mcp, &["mcp"]),
        (Group::Skills, &["skill", "技能"]),
        (Group::Agents, &["agent", "协作", "delegate"][..]),
        (Group::Media, &["media", "audio", "媒体", "音频"]),
        (
            Group::Images,
            &["image", "picture", "illustration", "画图", "图像", "图片"],
        ),
        (Group::Memory, &["memory", "preference", "记忆", "偏好"]),
        (Group::Tasks, &["task", "任务"]),
        (
            Group::Widgets,
            &[
                "control", "artifact", "layout", "控件", "布局", "chart", "plot",
            ],
        ),
    ] {
        if any(words) {
            enabled.insert(group);
        }
    }
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Selection {
    groups: Vec<Group>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Lookup {
    #[serde(default)]
    groups: Vec<Group>,
    query: Option<String>,
}

fn lookup(arguments: &str, tools: &ToolDeclarations) -> Option<Selection> {
    let query = serde_json::from_str::<Lookup>(arguments).ok()?;
    let mut selected = query.groups.into_iter().collect::<BTreeSet<_>>();
    if let Some(text) = query.query {
        match_groups(&text, &mut selected);
    }
    let available = tools
        .items
        .iter()
        .filter_map(|item| item["name"].as_str())
        .chain(tools.deferred.iter().map(String::as_str))
        .filter_map(group)
        .collect::<BTreeSet<_>>();
    if selected.is_empty() || !selected.is_subset(&available) {
        return None;
    }
    Some(Selection {
        groups: selected.into_iter().collect(),
    })
}

pub(super) fn definition() -> ToolDefinition {
    ToolDefinition {
        declaration: json!({
            "type":"function", "name":NAME, "strict":false,
            "description": "Find and load missing tools by query or groups for later calls. companion (background events, recent observations, local alerts), sliders, widgets (deliver_artifact: native diagrams, charts, 2D/3D canvases, controls and Rhai demos), images (draw_image for local PNG composition, cards, labels and mockups, generate_image for original illustrations), media (deliver, search and manage personal files), mcp (servers/prompts), mcp_resources (list/read this turn), skills (create/import/delete), memory (change), tasks (async controls), agents (delegation). Loading grants no permissions.",
            "parameters":{"type":"object","additionalProperties":false,
                "properties":{"query":{"type":"string"},"groups":{"type":"array","minItems":1,"items":{"type":"string","enum":[Group::Companion,Group::Mcp,Group::McpResources,Group::Skills,Group::Sliders,Group::Widgets,Group::Images,Group::Media,Group::Memory,Group::Tasks,Group::Agents]}}}}
        }),
        run: Arc::new(|call, _, destination| {
            Box::pin(async move {
                let (execution, receipt) = match lookup(
                    &call.arguments,
                    destination.request_tools(),
                ) {
                    Some(selection) => (TaskExecution::Succeeded, json!(selection)),
                    None => (
                        TaskExecution::Failed,
                        json!({"error":"No matching set of available tools. Choose valid groups from the index or refine the query."}),
                    ),
                };
                ToolResult {
                    execution,
                    resources: TaskResources::None,
                    text: receipt.to_string(),
                    attachments: Vec::new(),
                }
            })
        }),
    }
}

pub(super) fn select(session: &Session, child: bool, tools: &mut ToolDeclarations) -> usize {
    let mut enabled = BTreeSet::new();
    let retain = |group: &Group, task_turn| {
        *group != Group::McpResources
            || session
                .turns
                .last()
                .is_some_and(|turn| turn.id == task_turn)
    };
    if child || session.selection.allows_proactive_delegation() || !session.delegations().is_empty()
    {
        enabled.insert(Group::Agents);
    }
    for task in session.tool_tasks().values() {
        if task.asynchronous || task.resources != TaskResources::None {
            enabled.insert(Group::Tasks);
        }
        if let Some(group) = group(&task.name)
            && retain(&group, task.origin.turn)
        {
            enabled.insert(group);
        }
    }
    let mut management = false;
    for output in session.tool_outputs() {
        let task = &session.tool_tasks()[&output.origin.task];
        if task.name == NAME && output.result.execution == TaskExecution::Succeeded {
            let loaded: Selection =
                serde_json::from_str(&output.result.text).unwrap_or_else(|error| {
                    panic!("Invalid tool selection for {}: {error}", output.origin.task)
                });
            enabled.extend(
                loaded
                    .groups
                    .into_iter()
                    .filter(|group| retain(group, task.origin.turn)),
            );
        } else if task.name == MemoryTool::Inspect.name()
            && output.result.execution == TaskExecution::Succeeded
            && session
                .turns
                .last()
                .is_some_and(|turn| turn.id == task.origin.turn)
            && !management
            && !enabled.contains(&Group::Memory)
            && agentelier_agent_memory::dialogue::is_management_inspection(&output.result.text)
        {
            management = true;
        }
    }
    let mut persistent = enabled.clone();
    persistent.remove(&Group::McpResources);
    if management {
        enabled.insert(Group::Memory);
    }
    tools.items.retain(|tool| {
        let Some(name) = tool["name"].as_str() else {
            return true;
        };
        if group(name).is_some_and(|group| persistent.contains(&group)) {
            tools.persistent.insert(name.to_owned());
        }
        if group(name).is_some_and(|group| !enabled.contains(&group)) {
            tools.deferred.insert(name.to_owned());
            return false;
        }
        true
    });
    let additional = |tool: &serde_json::Value| {
        tool["name"]
            .as_str()
            .is_some_and(|name| group(name).is_some())
    };
    tools.items.sort_by_key(additional);
    tools.items.partition_point(|tool| !additional(tool))
}
