# BRP 双端口配置

交付可分别配置 Main World 与 Render World 的 BRP 端口。`config.ron` 沿用 `brp_enabled` 与 `brp_port`，新增 `brp_render_port`。启用时应用把两端口同时传给 `BrpRuntimePlugin::with_ports`。

Main 和 Render 默认值分别为 `15702`、`15703`，缺少新增项时使用其默认值。两项都在 `1024..=65534` 范围内，且彼此不同。现有仅针对固定 Render 默认端口的冲突检查改为比较本次配置的两个端口。环境变量覆盖沿用 BRP Runtime 的约定。测试配置文件生效时使用没有覆盖变量的进程。

当前锁定依赖只支持设置 Main 端口。采用与现有 Bevy 兼容并公开提供 `with_ports` 的上游版本，沿用 Workspace 依赖管理。此项和登录业务运行独立，安排于应用接入阶段，为后续 GUI 验证提供可配置端点。

## 完成条件

- 验证旧配置的默认 Render 端口、自定义双端口、非法范围以及两个端口相同的配置结果。
- 用 `cargo dev` 启动实际应用，确认两端口分别发现 Main World 和 Render World。改变 Render 端口后重新启动并实际发现新端点。关闭 `brp_enabled` 时确认两个端点均未装配。
