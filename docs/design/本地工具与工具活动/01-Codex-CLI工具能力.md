# Codex CLI 工具能力与 Agentelier 选型

## 1. 先明确工具职责

Agentelier 的本地开发工具沿用 Codex CLI 的四个工具职责。它们分别负责启动命令、继续与进程交互、修改文件，以及读取本地图像。

### `exec_command`

本地命令执行入口：

- 执行 Shell 命令。
- 可为单次命令指定 `workdir`，使用绝对目录或相对于会话工作目录的路径。省略时使用会话工作目录。两处都未设置时，Shell 继承应用进程的工作目录。
- 默认使用 PowerShell 7。可以为单次命令指定 Shell。
- 命令完成时返回输出和退出状态。
- 命令仍在运行时可以返回进程会话标识，后续通过 `write_stdin` 继续交互。

工作目录只是默认启动位置，不是沙箱或文件访问隔离。

### `write_stdin`

与已经启动的命令进程交互：

- 读取新的标准输出和标准错误。
- 向标准输入发送内容。
- 关闭标准输入。
- 获取进程最终输出和退出状态。

它是 `exec_command` 的进程交互配套工具，不是第二种命令执行入口。同一进程的交互由进程管理器串行协调。

### `apply_patch`

使用结构化补丁修改本地文件：

- 创建文件。
- 更新文件。
- 删除文件。

补丁使用 `*** Begin Patch` 和 `*** End Patch` 包围多项文件动作。应用先核对文件和上下文，再逐项提交，并在结果中列出实际写入、删除以及尚未执行的动作。
- 移动文件。
- 一次处理多个文件。
- 补丁中的相对路径以本次调用指定的目录或会话工作目录为基准。两处都未指定目录时，补丁中的文件路径使用绝对路径。

文件修改由专用补丁工具完成，不要求模型把所有文件修改都包装成 Shell 命令。

### `view_image`

助手通过此工具读取本地已有图像，并将图像内容提供给模型。
图像可用绝对路径访问，有会话工作目录时也可使用相对路径。

#### 图像预处理

工具按实际字节识别格式。PNG 和 GIF 解码为静态图像并编码为 PNG，JPEG 和 WebP 重新编码为 JPEG。JPEG 按 EXIF 方向调整，WebP 转为 JPEG 时去除透明通道。

读取的输入文件最多 79 MiB。解码器取得原图尺寸后，在读取像素前检查宽乘高是否超过 10,240,000 像素。解码后若长边超过 2048 像素，按 Codex CLI 标准缩放模式使用三角滤波等比缩小至长边 2048 像素。编码结果最多 79 MiB。文件不可读、图像损坏、格式不支持或超过限制时，返回工具失败及原因。

处理成功后，将编码后的字节写入会话的工具附件。工具结果中的宽、高和媒体类型对应处理后的附件，由有效上下文将该附件提供给模型。

### API 会话的视频分析

API 会话将视频问题交给 open_video。把需要观察的动作、时间和声音合并为一个问题，在单独的请求中上传视频并让 video_read 查看片段。让主会话接收带时间信息的分析结果，继续使用本地工具。分析结束后删除上传文件，同时给上传文件设置有效期，避免取消或中断时长期留存。

## 2. 网络搜索与时间工具

### `web_search`

保留 Codex 的 Web Search 能力。它属于 Hosted Built-in Tool，而不是本地 Shell 或普通本地 Function Handler，不纳入 GPT-6 原生异步 Function Tool 调度。

### 时间工具

- `clock.curr_time`：获取当前时间。
- `clock.sleep`：等待指定时间。

Agentelier 将这两个工具作为普通同步工具使用。

## 3. Agentelier 的调用方式

| 工具                 | 调用方式                     |
|----------------------|------------------------------|
| `exec_command`       | GPT-6 原生异步 Function Tool |
| `write_stdin`        | 同步 Function Tool           |
| `apply_patch`        | 同步 Function Tool           |
| `view_image`         | GPT-6 原生异步 Function Tool |
| `web_search`         | Hosted Built-in Tool         |
| `clock.curr_time`    | 同步 Function Tool           |
| `clock.sleep`        | 同步 Function Tool           |
| `list_async_tasks`   | 同步管理工具                 |
| `wait_for_tasks`     | 同步管理工具                 |
| `cancel_async_tasks` | 同步管理工具                 |

## 4. 与 Codex CLI 的关系

Codex CLI 是工具职责和进程管理行为的主要参考。Agentelier 按自身已经确认的产品取舍采用这些能力，而不是直接复制整个 Codex CLI。

本轮保留四个本地工具、Web Search、时间工具和三个后台任务管理工具。Shell 不再使用 Session 级独占许可；进程登记、输出缓冲、进程淘汰和退出清理参考 Codex Unified Exec。

## 5. 参考

- [Codex 工具注册规划](https://github.com/openai/codex/blob/main/codex-rs/core/src/tools/spec_plan.rs)
- [Shell 工具定义](https://github.com/openai/codex/blob/main/codex-rs/core/src/tools/handlers/shell_spec.rs)
- [Patch 工具定义](https://github.com/openai/codex/blob/main/codex-rs/core/src/tools/handlers/apply_patch_spec.rs)
- [Image 工具定义](https://github.com/openai/codex/blob/main/codex-rs/core/src/tools/handlers/view_image_spec.rs)
- [Hosted 工具定义](https://github.com/openai/codex/blob/main/codex-rs/core/src/tools/hosted_spec.rs)
- [Codex Unified Exec](https://github.com/openai/codex/tree/main/codex-rs/core/src/unified_exec)
