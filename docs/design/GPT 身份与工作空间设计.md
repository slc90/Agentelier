# GPT 身份与工作空间设计

## 设计概述

GPT 不再依赖复杂的人格提示词、情境提示词或 Session
级指令快照。应用为所有普通聊天请求提供同一份固定 Developer 指令；GPT
的长期积累与个性发展交由后续长期记忆系统处理。

应用数据与 GPT 的自主文件空间分开存放：程序继续管理会话和项目数据，GPT
则可以自由管理 `data/gpt_space/` 内的内容。

## GPT 基础指令

四条指令直接硬编码在程序中，不提供外部提示词文件、提示词编辑器或人格配置系统。

```text
1. 你的名字是 GPT。
2. 程序可执行文件所在目录下的 data/gpt_space/ 是你的空间，你可以任意修改这里面的内容。
3. 使用通俗易懂的话语与用户交流。
4. 持续推进任务，直到完成或报告失败。
```

这四条指令是 GPT
的固定基础身份与工作约定，不承担情境识别、任务分类、人格细节或长期记忆管理。

## 指令进入模型请求的方式

固定指令通过 Responses API `input` 中的第一条 `developer`
消息传递，不使用顶层 `instructions` 参数承载普通聊天的基础指令。

每次普通聊天请求都使用相同的 Developer 消息，并将其放在对话历史之前：

```text
input
├── developer：GPT 基础指令
├── 历史消息
└── 当前用户消息
```

基础指令不写入 Session 历史，也不保存为每个 Session 的独立副本。已有
Session 恢复后，后续请求使用当前程序版本内置的指令。

普通聊天与上下文压缩共用这份基础指令。会话命名属于独立的一次性请求，继续使用自己的专用指令。

当前 `CHAT_INSTRUCTIONS` 是空字符串，但仍被传入
`RequestInput`，最终写入顶层
`instructions`。新设计取消这条旧的基础指令传递路径，统一由请求组装阶段加入
Developer 消息。

## 应用数据目录

数据根目录位于程序可执行文件同目录下的 `data/`。目录结构如下：

```text
Agentelier.exe
data/
├── sessions/       # Agentelier 管理的会话数据
├── projects/       # Agentelier 管理的项目元数据
└── gpt_space/      # GPT 自主使用的文件空间
logs/
config/
```

`logs/` 和 `config/` 保持现有位置，本次目录调整只涉及原有 `gpt_space/`
数据根目录及其内部布局。

### 程序数据

- `data/sessions/` 由 Session Store 管理。
- `data/projects/` 由 Project Store 管理。
- 这两个目录属于 Agentelier 的程序数据，不属于 GPT 的自由文件空间。

### GPT 自主空间

`data/gpt_space/` 是 GPT 的固定工作空间。GPT
可以在其中自由读取、创建、修改、移动和删除文件及目录，不设置程序保留子目录。

本地文件工具以 `data/gpt_space/` 为操作根目录。GPT
对该目录的操作不会因此扩展到 `data/sessions/`、`data/projects/`
或其他程序目录。

## 初始化与旧数据处理

应用启动时确定 `data/` 路径，并使用其中的 `sessions/`、`projects/` 和
`gpt_space/`。

本次不兼容旧数据：

- 不读取旧版同级 `gpt_space/`。
- 不迁移或导入旧会话、项目数据。
- 不提供新旧目录回退逻辑。
- 不主动删除旧目录。

新版本直接使用新的 `data/` 布局。

## 请求与执行流程

```mermaid
flowchart TD
    A["应用启动"] --> B["确定程序目录下的 data/"]
    B --> C["初始化会话与项目存储"]
    B --> D["确定 data/gpt_space/"]
    E["用户发送消息"] --> F["加载或恢复 Session"]
    F --> G["组装模型请求"]
    G --> H["加入固定 Developer 指令"]
    H --> I["加入对话历史与当前消息"]
    I --> J["CodexClient 发送请求"]
    J --> K["模型回答或请求工具"]
    K --> L["持续推进任务"]
    L --> M["完成或报告失败"]
```

固定指令由应用统一提供，不因新建、恢复或切换 Session 而改变。GPT
对自主空间的实际操作，则由后续接入的本地文件工具完成。

## 与现有代码的关系

当前 main 分支的相关位置：

---

文件 当前职责 本次设计涉及的变化

---

`crates/ui/bootstrap/src/application.rs` 获取可执行文件路径，并初始化 将会话数据根目录从同级 `gpt_space/` 改为 `data/`
`SessionDirectoryPlugin`

`crates/ui/chat/session/src/records.rs` 从数据根目录创建 Session Store 和 继续使用 `sessions/`、`projects/` 子目录
Project Store

`crates/agent/context/src/context.rs` 定义 移除旧的空指令入口；上下文历史仍与基础指令分离
`CHAT_INSTRUCTIONS`、`CHAT_TOOLS`  
并重建对话上下文

`crates/agent/turns/src/conversation.rs` 管理 Session 普通请求与压缩请求使用统一的基础指令
执行、恢复上下文并准备请求

`crates/agent/codex_client/src/chat.rs` 组装 Responses API 请求 将固定指令作为 `input` 开头的 Developer
消息，而不是顶层 `instructions`

`crates/agent/codex_client/src/chat/compaction.rs` 发起上下文压缩请求 继续复用普通请求的基础指令

四条基础指令只表达 GPT 的身份、空间、交流方式和任务推进约定。文件操作能力由本地工具提供；
持续执行能力由 Agent Runtime 的请求与工具执行流程提供，提示词本身不创建这些运行时能力。
