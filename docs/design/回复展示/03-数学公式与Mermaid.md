# Agentelier 数学公式与 Mermaid

数学公式与 Mermaid 都需要从 Markdown 源码变成可阅读的图形内容。两者共享所在答复的 Markdown 展示容器，原始源码始终保留在该答复中。同一份最终答复内的公式或图表可以跨 Response 延续，新的用户输入被接纳后，后续答复独立解释自己的源码。

## 数学公式

### 行内与独立公式

支持行内数学公式和独立数学公式。数学公式使用 STIX Two Math 字体，普通正文继续使用得意黑。

公式的显示结果属于 Markdown 展示内容；整条回复复制仍读取原始 Markdown，因此复制内容保留公式对应的 LaTeX。

### 公式渲染失败

公式无法完成解析或排版时，在原位置显示原始 LaTeX 文本。失败不替换或丢弃公式源码，也不使用额外错误提示代替公式内容。

### 现有 Prototype 基础

当前 Prototype 已有数学公式排版路径，使用 latex-rust 处理公式，并通过 resvg 将 SVG 结果转换为 Bevy 可显示的图像；数学字体使用 STIX Two Math。后续设计沿用这一现有基础。

独立公式的对齐方式、超宽公式的布局与横向浏览行为仍需单独确认，不在本设计中把居中或特定溢出策略写成已确定规则。

## Mermaid 图表

Mermaid 图表纳入 Markdown 展示范围，处理库选用 Merman。有效 Mermaid 内容应显示为图表，而不是一直作为代码块展示。

```mermaid
flowchart TD
    Source["Markdown 中的 Mermaid 源码"] --> Merman["Merman 处理"]
    Merman -->|成功| Diagram["显示图表"]
    Merman -->|语法无效或渲染失败| Plain["显示原始 Mermaid 文本"]
```

Mermaid 语法无效或图表渲染失败时，直接显示原始 Mermaid 文本，不额外反馈错误。失败只影响对应图表，不改变整条 Turn 的状态。

图表的默认背景、配色、尺寸策略和超宽布局尚未形成确认设计，后续确定时再补入对应视觉规范。

## 原始源码与复制

整条回复复制读取所点最终答复的 Markdown，包含该答复内的原始 LaTeX 和 Mermaid 源码。渲染成功或回退到源码显示，都使用同一份复制原文。
