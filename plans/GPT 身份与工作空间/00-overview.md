# GPT 身份与工作空间执行总览

先让程序在可执行文件旁准备好 `data/gpt_space/`，再让每次普通聊天和上下文压缩都把这个位置告诉模型。两项工作在工作空间的相对路径上有约定。启动层掌握本机绝对路径，模型只需要固定的相对位置，切换项目或 Session 都不会改变它。

```mermaid
flowchart LR
    Boot["启动装配"] --> Data["可执行文件旁的 data/"]
    Data --> Stores["sessions/、projects/ 由 Store 管理"]
    Data --> Avatar["用户头像原图由头像插件管理"]
    Data --> Space["gpt_space/ 供 GPT 自主管理"]
    History["Session 历史或压缩检查点"] --> Context["有效历史"]
    Context --> Body["CodexClient 组装请求"]
    Identity["固定 Developer 消息"] --> Body
    Identity -. "说明相对位置" .-> Space
    Body --> Chat["普通聊天"]
    Body --> Compact["上下文压缩"]
```

用户发送消息后，轮次执行器先恢复有效历史，再决定是否压缩、何时接纳本批消息。客户端在最终请求组装时添加身份，因此重启后可以直接使用当前程序的指令。会话命名继续单独发起请求。实际文件读写留待本地文件工具接入，长期个性的积累留待长期记忆系统。

## 执行顺序

1. [分开程序数据与 GPT 工作空间](01-分开程序数据与GPT工作空间.md)
2. [为聊天和压缩请求加入固定 Developer 消息](02-为聊天和压缩请求加入固定Developer消息.md)
