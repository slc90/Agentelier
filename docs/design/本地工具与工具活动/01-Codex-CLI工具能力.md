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

当前工具读取静态 PNG 或 JPEG。附件原始字节先写入所属会话，随后由有效上下文为后续请求构造图像输入。

读取本地已有图像，并把图像内容提供给模型。它是模型主动查看本地文件的工具，不是用户上传图片的入口。
图像可用绝对路径访问，有会话工作目录时也可使用相对路径。

#### Codex CLI 图像预处理（待实现）

拟采用 Codex CLI 的图像解码和重新编码流程，并选择其标准缩放模式。工具读取本地文件，按实际字节识别格式。PNG 和 GIF 解码为静态图像并编码为 PNG，JPEG 和 WebP 重新编码为 JPEG。JPEG 按 EXIF 方向调整，WebP 转为 JPEG 时去除透明通道。

解码前检查输入文件大小，取得图像尺寸后检查像素数。输入和编码后的图像各以 79 MiB 为上限，解码图像以 10,240,000 像素为上限。解码后的长边超过 2048 像素时，按比例缩小至 2048 像素。文件不可读、图像损坏、格式不支持或超过限制时，返回工具失败及原因。

处理成功后，将编码后的字节写入会话的工具附件。工具结果中的宽、高和媒体类型对应处理后的附件，由有效上下文将该附件提供给模型。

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
