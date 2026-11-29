# 当前架构

- `app/` 提供可执行程序入口。
- `crates/ui/` 负责桌面应用、界面和资源，通过 Bridge 与 Agent 交互。
- `crates/bridge/` 负责界面与 Agent 之间的通信。
- `crates/agent/` 提供后台能力。
- `bevy_widgetry`：Git 默认分支依赖，提供窗口、UI Scale 和 App Logging 等能力。
- `bevy_brp_runtime`：Git 默认分支依赖，提供按配置启用的 BRP 运行时。
