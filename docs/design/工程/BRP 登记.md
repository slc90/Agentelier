# BRP 调试登记机制

假设 Agent 要在窗口 `main` 中定位聊天输入框。它可以用 `chat.composer` 这个稳定的键查询当前的 UI `Entity`，再用返回的 ID 读取 `Component` 或截取控件区域。如果它想停止某个会话的生成，则调用 BRP 方法，传入会话 ID。

```mermaid
flowchart LR
    Agent["Agent"]
    Lookup["BRP Entity 查询"]
    Registry["Entity 登记表"]
    Method["BRP 业务方法"]
    Operation["功能模块的业务操作"]
    Lifecycle["功能模块的 UI Entity 生命周期"]

    Agent -->|窗口作用域和 Entity 键| Lookup
    Lookup -->|读取当前 Entity| Registry
    Agent -->|方法名和业务参数| Method
    Method -->|发起操作| Operation
    Lifecycle -->|写入或移除映射| Registry
```

## 一个输入框在重建前后使用同一个键

应用在 ECS `World` 中维护 Entity 登记表，以作用域和语义键为索引，保存当前实例的 `Entity`。功能模块决定键指向哪个 `Entity`，并在 `spawn`、替换或 `despawn` 时更新登记。

一个 Widget 可能由多个 UI Entity 组成。假设聊天输入框由外层布局容器、文本和光标组成，`chat.composer` 指向输入框的 root Entity，也就是挂载布局 `Node` Component 的外层容器。文本和光标属于这个 Widget 的 Entity hierarchy。

假设窗口 `main` 的聊天视图先创建输入框 `E41`，随后重建为 `E97`。两次查找使用相同的作用域和键，返回值随当前实例变化。若独立聊天窗口 `popout` 也有输入框，它可以用同一个键登记在自己的作用域下。

| 界面变化 | 作用域 | 键 | 查询结果 |
| --- | --- | --- | --- |
| 主窗口创建输入框 | `main` | `chat.composer` | `E41` |
| 主窗口重建输入框 | `main` | `chat.composer` | `E97` |
| 独立窗口创建输入框 | `popout` | `chat.composer` | `E63` |

在一个作用域内，每个键最多指向一个当前实例的 `Entity`。旧输入框 `despawn` 时，模块只撤销仍指向 `E41` 的登记，因此会保留 `E97` 的映射。Agent 已知作用域和键时可直接查询，也可以按作用域列出已登记的 UI Entity。

## 列表行随绑定的业务对象更新登记

输入框的键来自它在界面里的角色。会话列表还需要区分同一角色下的各个条目，所以列表行的 Entity 键包含会话 ID。示例采用 `chat.session_list/<session_id>`。会话改名或排序时，其 ID 和登记键保持原值。

假设虚拟列表先用 row Entity `E52` 显示会话 A，滚动后复用 `E52` 显示会话 B。登记随**数据绑定**更新。`E52` 继续存在，它对应的 Entity 键从 A 换成 B。

| 行的变化 | `chat.session_list/A` | `chat.session_list/B` |
| --- | --- | --- |
| `E52` 绑定会话 A | `E52` | 空 |
| `E52` 改为绑定会话 B | 空 | `E52` |
| `E52` 解绑或 `despawn` | 空 | 空 |
| `E81` 已 `spawn`，等待绑定会话 A | 空 | 空 |
| `E81` 绑定会话 A 并完成登记 | `E81` | 空 |

会话 A 的旧行解绑后，到新行完成绑定和登记前，BRP 查询 `chat.session_list/A` 会返回空结果。这段时间仍可用 A 的会话 ID 查询业务数据。新行完成登记后，同一个键才会返回当前的 `Entity`，示例中是 `E81`。

## 一个业务操作可以从界面或 BRP 发起

假设聊天面板里有个「停止生成」按钮。Agent 可以定位已登记的按钮 `Entity`，也可以通过 BRP 方法请求停止会话 A 的生成。处理按钮点击的 UI 逻辑和 BRP handler system 都调用聊天模块的停止入口，由该入口检查会话和生成状态并执行操作。

应用在装配 BRP 时，通过 `RemoteMethods` 将方法名绑定到对应的 Bevy system，再用 `register_agent_tool` 发布方法说明以及参数和返回值的 schema。以停止生成为例，方法名可以是 `agentelier/stop_chat_generation`，参数是会话 ID。Agent 可以用 `brp_list_agent_tools` 了解方法和参数，再用 `brp_execute` 调用。Entity 查询由通用 BRP 方法提供，row Entity 重绑时只更新登记表。

```mermaid
flowchart LR
    Button["停止按钮的点击逻辑"]
    Handler["BRP handler system"]
    Stop["聊天模块的停止操作"]

    Button -->|会话 A| Stop
    Handler -->|会话 A| Stop
```

## 公共模块用相同机制提供定位入口

假设聊天菜单没有显示。Agent 可以按菜单的作用域定位对应的窗口和用于挂载 popup 的父 Entity，再向输入模块查询当前哪个 UI Entity 持有 keyboard focus。窗口模块维护 popup 父 Entity 的登记，输入模块提供 focus 查询。这些入口可供聊天、设置和其他功能共用。

共享后台状态也可以通过 BRP 方法查询。例如任务队列模块可以提供按任务 ID 查询进度的只读入口。BRP handler system 通过应用已有的模块接口读取状态，任务本身及其状态由后台模块管理。
