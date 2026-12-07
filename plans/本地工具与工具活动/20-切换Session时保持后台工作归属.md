# 切换 Session 时保持后台工作归属

用户切换到另一个 Session 后，聊天区随前台选择更新，Runtime 继续管理各 Session 已接纳的任务和进程。选择可以反复变化，每项工作的来源 Session、来源 Turn、执行实例和调用上下文在其整个生命周期内保持稳定。上一项的 `Ctrl+C` 只在用户主动停止时生效。

```mermaid
sequenceDiagram
    participant U as 用户
    participant UI as 聊天区
    participant R as Runtime
    participant A as Session A 的 Conversation
    U->>UI: 从 A 切到 B
    Note over R,A: A 中已接纳的任务继续运行
    R->>A: 提交 A 的任务结果及原调用身份
    U->>UI: 切回 A
    UI->>A: 读取 A 的聊天历史和前台状态
```

## 后台任务完成时的写入目标

每项任务保留来源 Session、Turn、原始 `call_id`、应用 `task_id` 和执行实例身份，以及接纳时确定的工作目录。若 `exec_command` 已返回进程会话标识，进程管理器继续在原 Session 下持有该进程。切换选择时保留原任务与进程的登记，允许另一个 Session 同时运行自己的工作。

后台完成通知按来源身份回到原 Conversation。结果可靠保存后按原始 `call_id` 追加到协议历史。切回原 Session 时能看到原聊天历史，下一条用户消息可以使用已进入协议历史的结果。任务完成本身不会生成回复，也不会往当前打开的聊天区插入另一 Session 的工具输出。

## 各视图跟随的 Session

聊天区呈现当前选择的历史与前台助手阶段，左侧列表保留各个 Session 自己的活动状态。原 Session 尚有后台工作时仍应显示为处理中。下一项使用选中 Session 的前台阶段驱动助手动作，左侧动态提示的样式与错误语义在其后落实。

## 验收

通过 BRP 在 A 启动会跨越当前 Turn 的命令，点击 B 并在 B 开始独立工作。核对切换后的聊天内容与任务登记，A 的进程应能继续产出，B 的 `Ctrl+C` 仅停止 B。让 A 在未选中时完成，检查结果保存于 A 且只与 A 的原始调用配对。切回 A 后通过下一条用户消息使用该结果，检查 B 的协议历史和两边的聊天区均无串写。
