# 从流式原文到可阅读的 Markdown 回复

同一轮里，助手可以先用一条 `commentary` 汇报进度，再用多个 Response 写完一份最终答复。聊天区让进度说明留在原处，把同一输入下连续的 `final_answer` 合在一起。用户追加要求时，实际接纳它的 Request 开启新的答复范围。Turn 结束后，各份原文分别排版，因此代码围栏可以跨同一份答复的 Response 延续，也能在用户改变要求后与新答复分开。

```mermaid
flowchart TD
    Saved["已保存的输入接纳顺序、助手消息与 phase"] --> Group["聊天区按消息顺序分组"]
    Live["ChatActivity 中各条消息的流式文字"] --> Group
    Group --> Separate["进度说明与未标记消息各自显示"]
    Group --> Raw["每份最终答复的连续原文"]
    Separate --> Streaming
    Separate -->|Turn 终态| Parse
    Raw --> Streaming["活动回复中的纯文本"]
    Raw --> Copy["回复右上角复制完整 Markdown"]
    Raw -->|完成、Stop 或最终失败| Parse["pulldown-cmark 解析完整快照"]
    Parse --> Blocks["递归 Block 与连续 Inline"]
    Blocks --> Text["段落、标题、引用、列表与行内样式"]
    Blocks --> Code["可横向滚动的代码块"]
    Blocks --> Table["按列对齐的表格"]
    Blocks --> Link["链接文字与原始目标"]
    Link -->|网页或文件| Open["Widgetry 调起系统默认程序"]
    Blocks --> Math["LaTeX 排版或原位显示源码"]
    Blocks --> Mermaid["Merman 图表或原位显示源码"]
    Blocks --> Image["原文位置的图片块"]
    Image --> Store["按 Session 查找附件"]
    Store -->|首次加载| Source["本地图片或远程图片"]
    Source -->|成功| Save["保存副本并登记原引用"]
    Text --> Select["拖选并复制所选文字"]
    Code --> Select
    Table --> Select
    Link --> Select
    Math --> Select
```

## 一条回复经过哪些边界

`agent/codex_client` 识别一份 Response 中各条助手消息及其可选阶段。`agent/turns` 交付实际接纳的输入和有序进度，`agent/session_store` 保存供历史恢复的原文与消息边界。UI 经过 Bridge 取得会话快照，`ui/chat/activity` 补上活动输出，`ui/chat/transcript` 用相同的源消息在流式与写回之间交接。同一条消息的增量按原文接续，只有同一份最终答复内的相邻 Response 才额外插入一个空行。历史中的原始输出项按上下文规则进入模型请求，UI 专用的合并和排版不参与这条路径。

若生成 B 的 Request 已接纳“改成表格”，界面依次显示答复 A、用户补充、新答复 B。若它已经按旧输入发出，即使用户在 B 的首字出现前就按下发送，B 仍可接在 A 后面。补充消息保持在这份答复下方，从待接纳转为正式消息。助手动作和压缩提示按各自的活动身份显示。

终态到来后，Markdown 展示层用 Bevy / Widgetry 的 BSN 组合正文。Block 决定层级、宽度和间距，Inline 使同一段中的样式、链接与公式能连续阅读。代码块管理自身的横向滚动，表格在多行之间共享列边界。公式与图表在原位置处理，失败时保留各自的源码。文本选择使用排版后的文字位置，最终答复右上角的按钮直接取所点答复的原文，包括其围栏、目标地址与缩进。

图片是需要随会话保存的外部内容。图片块负责位置和宽高比，会话存储负责 `attachments` 和附件索引。本地复制与远程下载都使用所属 Session 与原始引用查找副本，重开时仍能显示第一次成功加载的图像。普通文件链接则由 Widgetry 交给 Windows 关联程序，其打开规则由上游单独维护。

## 实施顺序

代码块与表格各自接入块级排版，公式与 Mermaid 也各自消费终态原文。文件链接的接入取决于 Widgetry 提供公开支持，远程图片则复用本地图片方案建立的 Session 附件读写能力。按下列顺序交付，每项通过自己的场景验收。涉及 GUI 的部分使用 `cargo dev` 和 BRP 实际输入、截图及状态核对。

1. [保留助手消息阶段与原文](01-保留助手消息阶段与原文.md)
2. [按消息接纳边界展示最终答复](02-按消息接纳边界展示最终答复.md)
3. [终态正文与行内排版](03-终态正文与行内排版.md)
4. [嵌套引用与列表](04-嵌套引用与列表.md)
5. [围栏代码块](05-围栏代码块.md)
6. [表格网格](06-表格网格.md)
7. [网页链接与目标文本](07-网页链接与目标文本.md)
8. [文件链接与系统关联程序](08-文件链接与系统关联程序.md)
9. [局部文本选择与复制](09-局部文本选择与复制.md)
10. [整条回复复制](10-整条回复复制.md)
11. [行内与独立公式](11-行内与独立公式.md)
12. [Mermaid 图表](12-Mermaid图表.md)
13. [显示本地图片并保存为所属 Session 的附件](13-本地图片与Session附件.md)
14. [将远程图片保存到会话并在回复中显示](14-远程图片展示.md)
