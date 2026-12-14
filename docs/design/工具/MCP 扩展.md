# MCP 配置和一条连接的寿命

[服务器注册表](../../../crates/agent/mcp/src/mcp.rs)用 UUID 关联保存的配置和当前连接。`data/lumi_space/mcp_servers.json` 只记录标识、名称与传输参数。启动时连接表为空，读取配置失败会保留错误，避免把读失败当作空目录再覆盖文件。

[聊天管理工具](../../../crates/agent/runtime/src/tools/mcp.rs)按标识或名称找到服务器。新增、删除先写配置，写入成功再更新注册表。停用只移除本次连接。停用和删除都会撤下能力，等待对应连接结束。[服务器引用](../../../crates/agent/mcp/src/mcp/references.rs)按名称解析并按标识去重，引用本身不触发连接。

## 同一聊天怎样用上新工具

```mermaid
sequenceDiagram
    participant A as 当前轮次
    participant R as 注册表
    participant S as MCP 服务器
    participant W as 只读窗口
    A->>R: 请求启用
    R-->>W: 连接中
    R->>S: 初始化并获取能力声明
    R-->>W: 更新连接状态
    par 取得工具目录
        S-->>R: 工具列表或发现错误
        R-->>A: 结束启用等待
    and 取得其他目录
        S-->>R: 资源和提示词模板分别返回
    end
    R-->>W: 发布各目录的最新状态
    A->>R: 为下次请求准备工具
```

[连接任务](../../../crates/agent/mcp/src/mcp/connection.rs)每次启动都有独立代次。初始化和各类目录发现各限 30 秒。仅对服务器声明的能力发起发现。启用操作等工具目录得出结果，资源和模板可以稍后到达。取消等待不等同于停用全局连接。

[目录快照](../../../crates/agent/mcp/src/mcp/catalog.rs)提供名称、简短说明、各类发现状态和错误。经 Bridge 更新[只读窗口](../../../crates/ui/mcp_window/src/window.rs)。[卡片](../../../crates/ui/mcp_window/src/window/details.rs)按服务器保存展开状态和当前标签，切换标签不请求资源正文。

## 控制每次请求的体积

[声明生成器](../../../crates/agent/mcp/src/mcp/declarations.rs)只收录已连接、工具目录就绪且传输有效的服务器。每个服务器各算一份序列化后的工具声明大小。

- 不超过 16 KiB 时直接给出每个工具。请求内的名字含服务器标识和序号，执行时映射回服务器原名。
- 超过时整组换成检索和调用入口。按名称和用途匹配全部关键词，每页至多 5 项，返回参数结构、连接代次和下一页位置。

[执行入口](../../../crates/agent/mcp/src/mcp/execution.rs)使用发出请求时的目标，再检查当前服务器、连接代次和工具名称。重连后同名工具的参数或含义可能已经变了，旧目标会被拒绝。远端调用、读取资源和获取模板都可取消，单次等待最多 120 秒。断开连接会中止等待，已在服务端发生的操作可能仍然生效。

[用户操作](../../features/工具/MCP%20扩展.md) · [应用内工具选择](按需加载.md) · [结果交付](调用记录与结果交付.md)
