# 按任务查 BRP 方法

在 `brp_list_agent_tools` 查参数与返回值。下表省略共同前缀 `agentelier/`。例如要读取当前聊天，给 `brp_execute` 的方法名是 `agentelier/chat_state`，参数为 `{}`。

调用使用运行中应用的账号、文件、会话、设备与系统剪贴板。**修改会实际发生**。恢复已有登录时只需观察 `login_state`，账号操作遵守[登录保护](../../../rules/project-context.md#登录状态保护)。先读[调试步骤](BRP%20调试.md)了解窗口、输入和结束流程。

## 工作区和设置

| 目标 | 方法 | 结果或注意事项 |
| --- | --- | --- |
| 定位控件 | `list_entities`、`resolve_entity`、`ui_focus` | 查询作用域、语义键和应用内焦点 |
| 确认后台启动 | `startup_state`、`window_placement`、`tray_status`、`agent_state` | 区分启动演出、原生窗口、托盘和后台生命周期 |
| 隐藏、恢复或退出 | `main_window_close`、`main_window_restore`、`app_close` | 前两个操作保留进程，最后一个请求正常退出 |
| 打开或关闭设置 | `settings_open`、`settings_close` | 重复打开会复用窗口 |
| 缩放与启动演出 | `settings_get_scale`、`settings_set_scale`、`settings_get_splash`、`settings_set_splash` | `scale_factor` 可用 1、1.25、1.5 或 2。演出开关下次启动生效 |
| 读取和设置聊天模型 | `model_directory`、`model_defaults`、`settings_edit_model`、`model_error_dismiss` | 一次只写 `model`、`effort` 或 `fast` 之一。关闭错误提示后仍要检查目录是否可用 |
| 看登录进度 | `login_state`、`agent_api_config` | 确认凭据读取阶段与 API 登录目录 |
| 选择登录目录 | `login_open_directory`、`login_confirm_directory`、`login_cancel_directory` | 确认后检查已有凭据，可能进入浏览器授权 |
| 处理授权窗口 | `login_copy_authorization_link`、`login_cancel_authorization`、`login_dismiss_error` | 复制操作写入系统剪贴板 |
| 编辑用户头像 | `avatar_open`、`avatar_choose`、`avatar_state`、`avatar_save`、`avatar_cancel_edit` | 观察裁剪、保存原图与裁剪结果或放弃修改 |
| 检查指针和精灵 | `ui_cursors`、`ui_cursor_frame`、`sprite_animation_control` | 读取指针图集与单帧，或按实体查看和控制精灵播放 |

## 项目和历史会话

| 目标 | 方法 | 结果或注意事项 |
| --- | --- | --- |
| 找到项目和会话 | `chat_projects`、`chat_sessions` | 按侧栏或最近聊天顺序查标识、归属、归档、活动和未读 |
| 创建项目 | `project_open_create`、`project_confirm_create`、`project_cancel_create` | 确认时取名称框当前内容 |
| 项目改名 | `project_open_rename`、`project_confirm_rename`、`project_cancel_rename` | 用 `project_id` 指定目标 |
| 项目目录 | `project_open_directory`、`project_directory_state`、`project_browse_directory`、`project_clear_directory`、`project_save_directory`、`project_cancel_directory` | 浏览或清除改变待保存路径。保存后检查新草稿 |
| 会话改名 | `session_open_rename`、`session_confirm_rename`、`session_cancel_rename` | 用 `session_id` 打开已有名称 |
| 恢复聊天 | `chat_open`、`chat_loading_session`、`chat_session_cache` | 按 `id` 打开未归档会话，区分后台加载和缓存命中 |
| 整理归档 | `chat_archive`、`settings_archive_open`、`settings_archive_state`、`settings_archive_clear_filters`、`settings_archive_unarchive`、`settings_archive_close` | 在归档窗口按筛选后的可见条目恢复 |
| 打开永久删除确认 | `chat_open_delete`、`settings_archive_delete`、`project_open_delete` | 核对目标。删除项目会连同其会话一起删除 |
| 结束删除确认 | `chat_cancel_delete`、`chat_confirm_delete` | 取消保留目标。确认会永久删除当前对话框里的目标 |

## 输入、请求和阅读

| 目标 | 方法 | 结果或注意事项 |
| --- | --- | --- |
| 准备聊天 | `chat_prepare`、`chat_state`、`chat_set_channel` | 省略 `project_id` 创建独立草稿。首条接纳前可设置 `codex` 或 `api` |
| 修改工作目录 | `chat_browse_directory`、`chat_clear_directory` | 修改草稿路径，已有会话路径只读 |
| 查询文件与修订草稿 | `chat_files_query`、`chat_files_result`、`chat_remove_screenshot`、`chat_undo` | 查看查询来源，按截图标识移除或撤销一步编辑 |
| 修改 Ultra 委派设置 | `chat_set_subagent_selection` | 更新新子助手的模型或推理强度 |
| 提交与停止 | `chat_submit`、`chat_compact`、`chat_stop` | 提交会真实请求模型。压缩发送要求已有空闲会话及非空草稿。停止也会处理该会话后台任务 |
| 读上下文和额度 | `chat_session_context`、`chat_status_report` | 前者按 `id` 查询，后者看当前状态卡和独立的额度缓存 |
| 读消息和位置 | `chat_transcript`、`chat_reading_position`、`chat_reply_selection`、`chat_reply_images` | 查看有序内容、跟随底部状态、焦点块选文和正文图片引用 |
| 观察并行动作 | `chat_reply_motion`、`chat_tool_motion`、`chat_compaction_motion` | 分别查看回复、工具和压缩动作。动作行与消息数不同 |

## 媒体和交互产物

| 目标 | 方法 | 结果或注意事项 |
| --- | --- | --- |
| 复制或导出媒体 | `chat_artifact_images`、`chat_artifact_audio`、`chat_artifact_copy`、`chat_artifact_save_as` | 取卡片的 `entity`。复制会写剪贴板，另存会打开文件窗口 |
| 预览或编辑图片 | `chat_image_preview`、`chat_image_editor_open`、`chat_image_editor_send`、`chat_image_window_close` | 从图片打开窗口。发送会提交编辑草稿，关闭时传窗口根实体 |
| 直接提交图片编辑 | `image_edit_submit`、`image_edit_status` | 指定来源会话和保存的图片，按 `request_id` 查请求进度 |
| 查看独立滑块 | `chat_artifact_sliders` | 对比当前输入、有效值和显示结果 |
| 读取组合产物 | `chat_reply_artifacts`、`chat_reply_actions`、`chat_reply_artifact_revisions` | 核对版本、挂载错误、本地事件队列和更新中的定义数量 |
| 核对控件联动 | `chat_reply_number_bindings`、`chat_reply_selection_bindings`、`chat_reply_text_bindings` | 分别检查数字、选项与开关、文字的订阅者和呈现结果 |
| 核对保存 | `chat_reply_saved_states`、`chat_reply_state_writes` | 对比选择、计算和已写状态，查看等待写入与在途批次 |
| 查看画布 | `chat_reply_canvases_2d`、`chat_reply_canvases_3d` | 检查投影、图元、视角、纹理和重绘情况 |

## 助手与桌面

| 目标 | 方法 | 结果或注意事项 |
| --- | --- | --- |
| 看助手反应 | `portrait_state` | 动作、互动部位、视线、表情耗时、笔尖和口型 |
| 设置语音 | `settings_get_voice`、`settings_set_voice`、`voice_state` | 前两个读写下次启动的选择，最后一个读本次运行状态 |
| 检查朗读与处理故障 | `voice_reading`、`voice_preview`、`voice_error_dismiss` | 依次用于只看发音请求、本地试播并替换当前发言、处理故障并退出 |
| 设置麦克风和过滤 | `settings_get_microphone`、`settings_set_microphone`、`settings_get_speaker_filter`、`settings_set_speaker_filter` | 开启麦克风可能立即采集并发送语音。过滤要求已登记声纹 |
| 浏览或修改收藏 | `space_search`、`space_change` | 写入来源限文字和本地绝对路径。移动、替换和删除作用于真实收藏 |
| 检查桌面标记 | `doodle_show`、`doodle_state`、`doodle_snapshot`、`doodle_clear` | 导出透明标记层。清除会影响所有会话已显示及待播的标记 |

## 记忆和扩展

| 目标 | 方法 | 结果或注意事项 |
| --- | --- | --- |
| 浏览记忆 | `memory_window_open`、`memory_window_state`、`memory_window_select_topic`、`memory_window_close` | 在只读窗口按主题标识定位 |
| 查看记忆整理进度 | `memory_active`、`memory_scan`、`memory_schedule`、`memory_job_state` | 区分已生效内容、待处理轮次、调度时间和最近任务 |
| 执行记忆操作 | `memory_extract`、`memory_consolidate`、`memory_publish` | 提取和整合会请求模型，整合与发布可修改跨会话记忆 |
| 核对 Skill | `skills_open`、`skill_catalog`、`resolve_skill_references`、`skills_close` | 按名称查目录、诊断，或解析消息里的显式引用 |
| 核对 MCP | `mcp_open`、`mcp_catalog`、`mcp_card_details`、`mcp_close` | 查看连接、能力目录、服务器卡片展开及当前标签 |

[调试步骤](BRP%20调试.md) · [登记机制](../../design/工程/BRP%20登记.md)
