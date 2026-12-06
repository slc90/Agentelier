# Agentelier Markdown 图片与 Session 附件

Markdown 图片需要同时支持远程来源和本地来源。图片首次成功加载后，资源进入所属 Session 的附件目录；之后的图片展示可以通过 Session 附件索引找到本地保存的副本。

## 图片从引用进入展示

```mermaid
flowchart TD
    Markdown["Markdown 图片引用"] --> Resolve["解析图片来源"]
    Resolve --> Load["加载远程或本地图片"]
    Load --> Result{"加载是否成功？"}
    Result -->|成功：远程来源| Download["下载到 Session attachments"]
    Result -->|成功：本地来源| Copy["复制到 Session attachments"]
    Download --> Index["更新附件索引"]
    Copy --> Index
    Index --> Display["在原文位置显示图片"]
    Result -->|失败| Placeholder["显示明确的图片占位"]
```

远程图片在首次成功加载后下载到 Session 附件目录；本地图片在首次成功加载后复制到同一附件目录。原始 Markdown 中的图片引用与附件之间通过索引建立关联。

## 附件索引的职责

附件索引负责把消息中的图片引用与 Session 内保存的图片文件联系起来。它需要支持后续查找和清理，避免图片资源脱离所属 Session 成为无法追踪的文件。

附件文件由 Session 持有。每份答复在自己的排版位置使用图片，复制所点最终答复时保留它的原始图片引用。即使同一 Turn 的其他答复也引用了这张图片，各自的复制范围仍由答复边界决定。

## 加载失败

图片缺失、读取失败、下载失败或无法显示时，在原图片位置显示明确的视觉占位。失败只影响对应图片，不替换整条回复，也不改变 Turn 的完成、停止或失败状态。

## 尚未确定的资源范围

图片格式范围、文件大小上限和图像尺寸限制尚未形成确认要求。附件索引的具体字段结构也不在当前设计中提前固定；需要在后续存储设计中根据实际引用关系确定。
