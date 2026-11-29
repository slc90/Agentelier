# AgentHost 接入主窗口

交付 Bevy 应用中的 `AgentHost`。主窗口打开后，它提交启动恢复，读取 Bridge 结果并发布给界面系统。应用使用同一个宿主提交手动登录和定向取消，并在关闭窗口时等待 Agent 收尾。

```mermaid
sequenceDiagram
    participant Main as 已打开的主窗口
    participant Host as AgentHost
    participant Bridge as Connection
    participant Agent as Agent 后台
    Main->>Host: 主窗口就绪
    Host->>Bridge: 提交启动恢复及启动目录
    Bridge->>Agent: 恢复操作
    Agent-->>Bridge: 账号状态
    Bridge-->>Host: 结果入队后经 Winit 唤醒
    Host->>Bridge: 在 Bevy 更新中读取
    Host-->>Main: 发布账号状态供界面使用
```

## 主线程接入

`AgentHost` 是连接在应用中的唯一结果读取方。在 Bevy 更新中非阻塞地取一批已到达结果，再通过 `Message` 分发。取满一批时再次唤醒应用，队列内剩余结果在下一次更新继续处理。每次启动在主窗口就绪后提交一次恢复，交付未登录、已恢复账号或可显示的不可用原因。手动登录将已确认的目录交给 Bridge，保留返回的操作编号。

应用退出时，`AgentHost` 开始关闭连接。主线程继续刷新并检查后台是否已经结束，收到线程结束事实后回收连接及线程并退出。后台已经保存的凭据保留。

此阶段依赖 Bridge 和登录目录配置，BRP 双端口只用于运行时检查。登录入口、目录选择、授权窗口和错误显示随后接收同一宿主的消息。

## 完成条件

- 在实际应用从打开主窗口到收到状态之间观测时序，确认有有效凭据时自动恢复，无目录或凭据缺失时可手动登录，凭据无效时发布原因。在没有连续输入的情况下仍能收到结果。
- 验证单帧批量限制与续帧唤醒。输入窗口关闭事件时检查主线程继续处理更新，正在等待的后台操作结束，线程回收后应用退出，保存的凭据可在同目录恢复。
