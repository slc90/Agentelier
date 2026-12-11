# 通过 Codex 账号编辑参考图

统一开关关闭时，用户仍能提交静态参考图和文字。沿用前一方案的来源会话、原图解析和新图交付路径，在 Agent 增加 Codex 的参考图编辑适配。现有 `CodexClient::generate_image` 能发送文字生成请求，编辑所需的图片输入需要单独接入。

## 参考图请求与账号绑定

Agent 在真正发出编辑请求前读取统一开关。关闭时，使用来源轮次绑定的 Codex 账号授权，把会话原图与文字作为同一次参考图编辑的输入。该路径不读取 OpenAI 项目 Key。排队时按意图保存，已发出的请求由接收它的图像服务收尾。开关关闭时只受理文字编辑，带区域标注、擦除或其他 API 专用操作的草稿须移除这些操作或重新开启 API 后才能提交。

发送前以会话原件的真实格式和帧数复核资格。静态 PNG、JPEG、WebP 直接提交。BMP、单帧 GIF 等其他可解码静态图只允许文字编辑，以本次转换的 PNG 副本作为图像输入，原件留在原回复。多帧 GIF、APNG、动态 WebP 一律拒绝编辑，包括直接经 BRP 或 Bridge 提交的文字请求。开关关闭时所有图片均隐藏工具栏，重新开启也只有来源原件为静态 PNG、JPEG 或 WebP 才具备工具栏资格。

官方 Codex CLI 从指定路径或最近会话图片取得参考图后，把图像引用与修改文字一起装入 `ImageEditRequest`。这里由来源会话及附件标识准确选图，Agent 读取图片数据，构成含一项的 `images` 数组。数组项的 `image_url` 为带实际 MIME 类型的 Base64 data URL。文字放在同一 JSON 请求的 `prompt` 中。服务无需访问本地附件路径。[参考图编辑请求构造](https://github.com/openai/codex/blob/main/codex-rs/ext/image-generation/src/tool.rs)

ChatGPT 账号的默认编辑入口为 `POST https://chatgpt.com/backend-api/codex/images/edits`。复用 Agent 的 Codex 账号授权和当前轮次 ID，传递 `x-codex-image-turn-id`。CLI 在有轮次元数据时还会传递 `x-codex-turn-metadata`。参考其纯文字修图调用，模型取 `gpt-image-2`，`quality` 和 `size` 使用 `auto`，普通非透明输出用 `background: "opaque"`。[账号对应的服务基址](https://github.com/openai/codex/blob/main/codex-rs/model-provider-info/src/lib.rs) · [请求头与账号授权](https://github.com/openai/codex/blob/main/codex-rs/ext/image-generation/src/backend.rs) · [Images 编辑入口](https://github.com/openai/codex/blob/main/codex-rs/codex-api/src/endpoint/images.rs)

成功响应从 `data` 中取第一张图的 `b64_json`，解码并校验图片，再通过当前编辑轮次提交到来源会话。每次成功都写入一个新的图片产物，原回复继续引用旧图。账号或服务拒绝、空结果、无效图片数据及附件写入失败各自返回原因。下一方案的编辑窗口把同一份文字草稿交给这个业务入口，按开关在两种服务间选路。[图片响应结构](https://github.com/openai/codex/blob/main/codex-rs/codex-api/src/images.rs)

## 验收

- 关闭开关，用已保存的参考图提交文字，例如选取背景含不同颜色物件的商品图，仅要求「把左边物件改成白色」。核对调用经过该会话绑定的 Codex 账号，传输了对应原件及这段文字，回复中新图保留可辨认的参考构图并体现指定修改。不能仅以成功收到任意新图判为通过。
- 在该次调用中核对实际编辑入口、轮次头、模型、`prompt` 和单项 `images`。用非敏感样图比对输入的图像内容和 MIME 类型，确认发送的是选中的图片数据。成功响应解出的图片字节与会话中结果附件一致。检查业务日志及 BRP 结果时，账号凭据和整段图片编码均不应出现。
- 分别用产物标识和 Markdown 附件键提交。检查两份结果均归入各自来源会话，引用新标识，原回复和历史恢复能同时定位原图与结果。此路径在开关关闭、没有可用项目 Key 时仍可用。
- 对 BMP 和单帧 GIF 分别提交文字说明。解出 `images[0].image_url`，MIME 类型应为 `image/png`，字节可解码为单张与来源内容一致的图片。重新打开原回复，附件仍分别是原始 BMP 和 GIF，未被传输副本覆盖。对合格的静态图直接提交 API 专用操作，关闭状态下应拒绝且无 Codex 编辑请求。
- 绕过编辑窗口，经 BRP 或 Bridge 分别提交多帧 GIF、APNG 和动态 WebP。Agent 应返回动图不可编辑，Codex 服务未收到编辑请求，原件和回复未被改写。与开启时的规格合并核对，动态资格在两条认证路径上相同。
- 比较开关在排队中变更与服务已收到请求后变更两种时机。前者按发请求时的开关选路，后者只在原路径完成一次。Codex 编辑失败时，来源轮次返回实际原因，未发布新图，开关维持当前值。
- 分别核对账号或服务拒绝、`data` 为空、图片数据无法解码时的反馈。来源轮次能区分对应原因，旧图仍可打开，无新图引用。账户没有编辑资格时如实记录该项在线验证的结果。
