use agentelier_bridge_connection::{TaskExecution, TaskResources, ToolTask};
use bevy::prelude::*;
use serde_json::Value;

pub(crate) struct Call<'a> {
    pub task: &'a ToolTask,
    pub args: Option<&'a str>,
    pub active: bool,
    pub detached: bool,
}

#[derive(Component, PartialEq)]
pub(crate) struct Log {
    pub(super) summary: String,
    pub(super) steps: Vec<Step>,
}

#[derive(PartialEq)]
pub(super) struct Step {
    pub text: String,
    pub state: State,
}

#[derive(Clone, Copy, PartialEq)]
pub(super) enum State {
    Running,
    Background,
    Complete,
    Failed,
    Stopped,
    Unconfirmed,
    Pending,
}

impl Log {
    pub(crate) fn new(calls: Vec<Call>) -> Self {
        let mut current = None;
        let steps: Vec<_> = calls
            .into_iter()
            .map(|call| {
                let name = call.task.name.as_str();
                let command = (name == "exec_command")
                    .then(|| {
                        let args: Value = serde_json::from_str(call.args?).ok()?;
                        args["cmd"].as_str().map(single_line)
                    })
                    .flatten();
                let action = tool_action(name, command.as_deref());
                let state = call.state();
                if state == State::Running {
                    current = Some(action);
                }
                let text = command.filter(|cmd| !cmd.is_empty()).unwrap_or_else(|| {
                    if name.starts_with("mcp_")
                        && name.ends_with("_invoke")
                        && let Some(args) = call
                            .args
                            .and_then(|a| serde_json::from_str::<Value>(a).ok())
                        && let Some(method) = args["name"].as_str()
                    {
                        return single_line(method);
                    }
                    if action == "使用工具" {
                        single_line(name)
                    } else {
                        action.to_owned()
                    }
                });
                Step { text, state }
            })
            .collect();
        let count = steps
            .iter()
            .filter(|step| step.state == State::Background)
            .count();
        let summary = match current {
            Some(action) => format!("正在{action}…"),
            None if count > 0 => format!("后台运行中 · {count} 项"),
            None => format!("工作记录 · {} 步", steps.len()),
        };
        Self { summary, steps }
    }
}

impl Call<'_> {
    fn state(&self) -> State {
        if self.task.resources == TaskResources::ReleaseUnconfirmed {
            return State::Unconfirmed;
        }
        if let Some(exit) = &self.task.process_exit {
            return if exit.stopped {
                State::Stopped
            } else if exit.exit_code == Some(0) {
                State::Complete
            } else {
                State::Failed
            };
        }
        if self.detached || (self.active && self.task.asynchronous) {
            return State::Background;
        }
        if self.active {
            return State::Running;
        }
        match self.task.execution {
            TaskExecution::Succeeded
                if self.task.name == "exec_command"
                    && self.task.resources == TaskResources::Held =>
            {
                State::Unconfirmed
            }
            TaskExecution::Succeeded => State::Complete,
            TaskExecution::Failed | TaskExecution::TimedOut => State::Failed,
            TaskExecution::Cancelled | TaskExecution::NotExecuted => State::Stopped,
            TaskExecution::Unconfirmed => State::Unconfirmed,
            TaskExecution::Registered
            | TaskExecution::Running
            | TaskExecution::WaitingForPermit
            | TaskExecution::Cancelling => State::Pending,
        }
    }
}

fn single_line(value: &str) -> String {
    value
        .trim()
        .replace("\r\n", " ↵ ")
        .replace(['\n', '\r', '\u{2028}', '\u{2029}'], " ↵ ")
}

pub fn tool_action(name: &str, command: Option<&str>) -> &'static str {
    match name {
        "exec_command" => {
            let mut words = command.unwrap_or_default().split_whitespace();
            let program = words.next().unwrap_or_default().to_ascii_lowercase();
            match (program.as_str(), words.next()) {
                ("cargo", Some("build" | "dev" | "run")) => "构建项目",
                ("cargo", Some("check" | "clippy" | "fmt")) => "检查代码",
                ("git", Some("diff" | "status")) => "核对改动",
                ("git", Some("commit")) => "提交改动",
                ("git", Some("grep")) | ("rg" | "select-string", _) => "查找相关内容",
                ("cat" | "gc" | "get-content", _) => "翻阅文件",
                ("ls" | "dir" | "get-childitem", _) => "查看项目目录",
                _ => "运行命令",
            }
        }
        "apply_patch" => "修改文件",
        "write_stdin" => "跟进命令进度",
        "computer_execute" => "查看桌面应用",
        "view_image" => "查看图片",
        "open_video" => "查看视频",
        "deliver_artifact" | "deliver_slider" => "制作交互小样",
        "draw_image" | "generate_image" | "edit_session_image" => "绘制图片",
        "deliver_media" | "deliver_web_media" => "整理分享的素材",
        "memory_inspect" => "翻阅记忆",
        "memory_change" => "整理记忆",
        "world_execute" => "查看应用状态",
        "load_tools" => "准备工具",
        "update_task_progress" => "更新本轮进度",
        "space_search" => "翻找收藏",
        "space_change" => "整理收藏",
        "clock.sleep" | "wait_for_tasks" => "等待任务完成",
        "list_async_tasks" => "查看任务进度",
        "cancel_async_tasks" => "停止后台任务",
        "web_search" | "web.run" => "查找资料",
        _ if name.starts_with("mcp_") => "使用扩展工具",
        _ => "使用工具",
    }
}
