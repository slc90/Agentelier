# BRP 怎样定位界面和调用业务操作

开发时常有两类问题。要查「这次点击为什么没发出去」，需要定位输入框、检查焦点和观察交互。要查「这条消息有没有被接纳」，需要看会话和轮次的状态。两者分别由实体登记和业务方法支持。

## 哪些构建提供入口

[开发构建](开发构建.md)通过 `dev` 启用 `brp`。[启动装配](../../../crates/ui/bootstrap/src/application.rs)在配置开启服务时安装 `BrpRuntimePlugin` 和 `BrpRegistrationPlugin`。后者建立登记表、提供焦点查询并接入后台滑块交互。

普通应用默认关闭 `brp`。调试插件、登记代码、处理方法和相关可选依赖由 Cargo feature 隔离。普通构建读取配置时可以跳过 BRP 字段，再次保存只写通用设置。

## 从语义键找到当前实例

[登记表](../../../crates/ui/runtime/src/brp/entities.rs)按 `scope` 和 `key` 查找实体。`list_entities` 可以按作用域列举，`resolve_entity` 返回当前的 `entity`，没有绑定时返回 `null`。

| 目标 | 登记时机 | 怎样重新定位 |
| --- | --- | --- |
| [聊天输入框](../../../crates/ui/chat/composer/src/brp.rs) | `track_named_entities` 观察 `ChatComposer` 的 `Name` 插入与移除 | 在 `chat` 下查 `composer` |
| [缩放选项](../../../crates/ui/settings/src/window/brp.rs) | 选项行绑定数据后插入 `BrpEntity` | 展开下拉框后在 `settings` 下查 `scale.option/125` |
| [项目行](../../../crates/ui/navigation/projects/src/brp.rs) | 用所绑定的项目标识区分各条目 | 在 `chat` 下查 `project/<项目标识>` |

`BrpEntity` 的插入和移除钩子负责更新映射。新实例可先占用原键，旧实例移除时只有登记表仍指向自身才删除该键。虚拟列表可能将同一个实体改绑到另一项，一次成功查询得到的实体编号不适合跨窗口重建或跨滚动复用。

## 从方法名到业务入口

[register_method](../../../crates/ui/runtime/src/brp.rs)用同一对参数和结果类型建立调用与发现入口。没有 `RemoteMethods` 时跳过注册。注册时要求方法名唯一，自动加上 `agentelier/` 前缀，使用 `register_agent_tool` 发布名字、说明和两份 JSON Schema。

```mermaid
flowchart LR
    A[BRP 调用] --> B[反序列化参数]
    B --> C[功能模块的系统]
    C --> D[业务操作或状态查询]
    E[界面输入] --> D
    C --> F[返回结果或 BRP 错误]
    D --> G[后续帧和后台任务]
```

例如 `chat_submit` 走输入框的现有提交路径。返回受理结果后，后台还有接纳、发请求和增量输出等步骤。要确认用户看到了回复，需继续观察正文和[呈现帧](../../../crates/ui/chat/transcript/src/brp/presentation.rs)。

## 为什么调试时能保留前台焦点

`BrpRuntimePlugin` 默认让新建和重新显示的 Bevy 窗口在后台出现，处理后台窗口的最大化、最小化和还原，并在 Winit 同步前拦截程序发出的聚焦和置顶请求。[启动演出](../工作区/启动演出.md)自行等待完整画面，通过[原生显示逻辑](../../../crates/ui/bootstrap/src/splash/native.rs)控制主窗口与演出窗口的前后顺序。后台模式下，重复打开已有窗口时，[公共窗口逻辑](../../../crates/ui/runtime/src/window.rs)跳过原生聚焦调用。

[托盘恢复](../../../crates/ui/system_tray/src/visibility.rs)区分远程请求和用户点击。前者设置 `Window.visible`，由 Runtime 按当前策略处理。后者按主窗口和模态窗口关系直接恢复原生窗口。[`window_placement`](../../../crates/ui/bootstrap/src/window_placement.rs) 枚举实际窗口顺序，便于核对系统前台窗口与应用内焦点。

Widgetry 滑块在原生窗口失焦时忽略常规输入。[后台适配](../../../crates/ui/runtime/src/brp/slider.rs)只处理可见、启用且没有原生焦点的滑块。自定义指针的主键点击或拖动按轨道、滑钮和缩放换算落点。方向键要求滑块已获应用内焦点且有步长。两者都通过控件的设值接口提交，保留禁用检查。窗口回到前台后交还控件处理。

[调试步骤](../../features/开发/BRP%20调试.md) · [登记规则](../../../rules/brp-registration.md) · [界面验证规则](../../../rules/gui-debugging.md)
