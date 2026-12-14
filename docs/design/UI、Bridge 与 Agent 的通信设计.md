# UI、Bridge 与 Agent 的通信设计

Bridge 将聊天提交和停止请求交给 Worker。Worker 把提交映射为轮次库的入队操作，停止按 Session ID 直接定位轮次库持有的取消信号。轮次事件经同一 Worker 和 Bridge 回到界面。

UI 和 Agent 之间有**两条方向相反的队列**：UI 把要后台做的事放进命令队列，Agent 把发生了什么放进结果队列。两条队列都不设容量上限。登录和聊天共用同一个 Bridge 连接（`Connection`），不各开一组队列。

```mermaid
flowchart LR
    UI["UI(AgentHost) · Bevy 主线程"]
    Agent["Agent · 后台线程"]
    subgraph Bridge["Bridge · Connection"]
        Commands["命令队列"]
        Results["结果队列"]
    end
    UI --> Commands --> Agent
    Agent --> Results --> UI
```

## 命令队列：UI → Agent

命令写清楚**要后台做什么**，以及这件事需要哪些信息：

| 操作 | 命令内容                                                           |
| ---- | ------------------------------------------------------------------ |
| 登录 | 尝试使用所选目录的凭据，无法使用时准备浏览器授权链接。                 |
| 聊天 | 发送一条消息，带上会话和消息内容；也可以明确要求把消息排到下一轮。 |

界面通过 `AgentHost` 提交命令。`Connection` 给操作一个编号（`operation_id`），方便把命令和回程消息对上。提交成功只表示命令已入队，界面不用等待后台做完。

例如，先给会话 A 发「比较这两个方案」，再给会话 B 发「总结这段文字」。Agent 先取到 A 的命令，再取到 B 的命令；等 A 的模型回复期间，B 的请求也能发出去。

```mermaid
sequenceDiagram
    participant UI as UI(AgentHost)
    participant Q as 命令队列
    participant A as Agent
    UI->>Q: 给会话 A 发送消息
    UI->>Q: 给会话 B 发送消息
    Q->>A: 取出 A 的命令
    Note over A: 发出 A 的模型请求
    Q->>A: 取出 B 的命令
    Note over A: A 仍在等回复，B 的请求也可以发出
```

如果会话 A 正在回答「比较这两个方案」，你又把「再比较一下成本」排到下一轮，Agent 会先从命令队列取走「排到下一轮」这个请求，把第二条记为 **A 的下一条消息**。等第一轮结束，再用它开启下一轮。等着的是会话里的消息，不是命令队列里的请求。

## 结果队列：Agent → UI

结果告诉界面**发生了什么**。`Connection` 把后台结果转成界面需要的数据，例如登录状态、回复内容或失败原因。

| 操作 | 界面收到什么                                                               |
| ---- | -------------------------------------------------------------------------- |
| 登录 | 登录成功、失败或取消。需要浏览器授权时，后台还会发送授权链接。           |
| 聊天 | 生成中的正文更新只保留尚未读取的最新一份；本轮完成、失败或取消走结果队列。 |

不同会话的结果共用一条队列。比如 A 在比较方案，B 在总结文字，结果队列里可能先收到 **B 的操作 42 已完成**，再收到 **A 的操作 41 已完成**。即使这时你正在看 A，第一条结果也只更新 B 的操作 42。界面用**会话编号**找到是哪段对话，再用**操作编号**找到这段对话里的哪一次操作，避免用上一轮的结果更新这一轮。

普通结果和操作结束时的结果共用这条队列。[正文缓冲区](../../crates/bridge/connection/src/connection/progress.rs)按回复编号合并尚未读取的进度。同一条回复首次更新时放入一个队列标记，后续增量拼到末尾，完整快照则替换原来的进度。界面读到标记时取走这份内容。比如界面还没显示「你好」，正文已经更新成「你好，有什么可以帮你」，直接显示后一份就够了。结束结果不参与合并；一轮结束后，旧进度不能再把它显示成「生成中」。

例如，登录请求发出后，就算用户没再碰窗口，界面也能收到「等待浏览器授权」。Bridge 先放好消息，再调用 UI 提供的函数，通过 Winit 唤醒界面。**唤醒只是叫界面来取，消息还在队列里。**

```mermaid
sequenceDiagram
    participant A as Agent
    participant B as Bridge
    participant Q as 结果队列
    participant UI as UI(AgentHost)
    A->>B: 等待浏览器授权
    B->>Q: 放入登录状态
    B-->>UI: 通过 Winit 唤醒界面
    UI->>Q: 在 Bevy 更新时取出登录状态
    Note over UI: 登录界面显示授权提示
```

`AgentHost` 通过 `AgentHostPlugin` 的更新阶段读取连接结果，再通过 Bevy 的 `Message` 把消息分给相应界面。每次更新只取已经到达的消息，最多取一批，好给输入和绘制留时间。取满一批就再唤醒一次，让下一次更新继续取；留在队列里的消息不用后台重发。

## 停止生成：给当前这一轮发取消信号

停止请求**不进普通命令队列**，也不是插到队首。`AgentHost` 经 Bridge 找到指定会话正在生成的那一轮，直接发出取消信号。等这一轮实际停下，Agent 才把结束结果放进结果队列，界面收到后再显示「已停止」。

比如 A 和 B 都在生成，你只点了 A 的「停止」。即使命令队列里还积着别的请求，A 也能收到取消信号；B 继续生成。

```mermaid
sequenceDiagram
    participant UI as UI(AgentHost)
    participant Q as 结果队列
    participant B as Bridge
    participant A as Agent
    UI->>B: 停止会话 A 的这一轮
    B->>A: 直接发送取消信号
    Note over A: A 的这一轮收尾，会话 B 继续生成
    A->>B: A 的这一轮已停止
    B->>Q: 放入结束结果
    B-->>UI: 唤醒界面
    UI->>Q: 取出结果，将 A 标为已停止
```

## 关闭连接：等后台收尾再退出

`ui/system_tray` 在关闭请求到来时隐藏主窗口，并在托盘恢复时重新显示同一窗口。隐藏期间 `AgentHost` 继续处理后台工作。托盘插件从关机菜单发出应用退出请求，`agentelier/app_close` 也使用这个请求。`AgentHostPlugin` 开始收尾时停止接收新命令，让 Bridge 停止为普通结果发送唤醒通知，并向 Agent 发出关闭信号。退出流程继续唤醒界面并检查后台是否收尾，不等结果队列里出现一条「已退出」消息。

比如 A 还在生成时选择退出，应用会让 Agent 取消正在进行的工作，同时关闭仍打开的登录目录选择器，并请求 Widgetry `JobManager` 取消界面后台任务。界面主线程继续运行，直到 Agent 线程和 Widgetry 任务都已回收，才提交 `AppExit` 并释放托盘。Widgetry 收尾超过 5 秒时，应用记录一次警告并继续等待。

```mermaid
sequenceDiagram
    participant UI as UI(AgentHost)
    participant B as Bridge
    participant A as Agent
    Note over UI: 用户选择退出应用
    UI->>B: 开始关闭，不再接收新命令
    B->>A: 发送关闭信号
    loop 退出流程继续唤醒界面
        UI->>B: 检查后台线程是否已经结束
    end
    Note over UI,B: 回收 Agent 线程并关闭连接，等待 Widgetry 任务回收
    Note over UI: 退出应用
```

连接开始关闭后，新命令直接返回错误。结果队列关闭或唤醒失败时，报告交付错误。
