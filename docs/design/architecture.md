# 当前架构

- `app/` 提供可执行程序入口。
- `crates/ui/` 负责桌面应用、界面和资源，通过 Bridge 与 Agent 交互。
  - `ui/bootstrap` 负责启动和界面装配。
  - `ui/assets` 管理应用资源文件、嵌入注册和开发监听配置。
  - `ui/runtime` 为主窗口外壳等界面提供窗口、诊断及通用 BRP 登记。
  - `ui/config` 为启动层、宿主与设置界面提供配置加载和保存。
  - `ui/agent_host` 经 Bridge 接入后台 Worker，由启动层与主窗口外壳分别装配。
  - `ui/shell` 提供主题、主窗口外壳和工作区布局。
  - `ui/login` 管理登录入口和登录流程，
  - `ui/settings` 管理设置窗口和设置交互。
  - `ui/model_controls` 为设置窗口与聊天区提供同一组模型、推理强度和 Fast 控件。
  - `ui/chat/activity` 按会话管理待接纳消息、回复进度、终态动作和未读。
  - `ui/chat/session` 管理项目和会话目录、选中会话、快照缓存与草稿和阅读位置恢复。
  - `ui/chat` 将聊天输入与当前会话的模型设置放在同一个工作区。
- `crates/bridge/` 负责界面与 Agent 之间的通信。
- `crates/agent/` 提供后台能力。
- `bevy_widgetry`：Git 默认分支依赖，提供窗口、UI Scale 和 App Logging 等能力。
- `bevy_brp_runtime`：Git 默认分支依赖，提供按配置启用的 BRP 运行时。
