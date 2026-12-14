# Skill 的说明在什么时候确定

[本地目录](../../../crates/agent/skills/src/skills.rs)以可执行文件旁的 `data/lumi_space/skills/` 为根。每次扫描只取直接子目录。从 `SKILL.md` 的 YAML 头部读取名称和用途，检查说明编码、调用策略和名称冲突。目录还不存在就返回空列表，无法枚举则返回查询错误。

## 同一个目录有三种读法

| 入口 | 可以看到哪些内容 |
| --- | --- |
| [只读窗口](../../../crates/ui/skills_window/src/window.rs) | 本地条目及失败原因。读不到声明名称时用文件夹名定位 |
| [输入框补全](../../../crates/ui/chat/composer/src/completion.rs) | 有效的本地名称和编译进应用的 [skill-creator](../../../crates/agent/skills/src/skills/skill-creator.md)、[sticker-creator](../../../crates/agent/skills/src/skills/sticker-creator.md) |
| [按用途推荐](../../../crates/agent/runtime/src/worker.rs) | 允许自动匹配的有效本地 Skill 的名称、用途和说明路径 |

名称按声明值判断。同名条目即使只有一个缺少用途，也都标为冲突。保留名不能被本地条目替代。单条错误不妨碍其他条目使用。共享目录不可读时，普通聊天可以在没有推荐的情况下继续。

## 排队前先把显式说明读完

[引用解析](../../../crates/agent/skills/src/skills/references.rs)只看最终消息文本，手输和补全插入的内容走同一条路径。结合[文件引用的边界](../../../crates/agent/references/src/reference_text.rs)排除路径中的符号，跳过转义和数学公式，按出现顺序去重。仅引用内置项时直接读取内置清单。

显式引用必须全部读到说明才能入队。失败由提交入口退回草稿。[任务说明](../../../crates/agent/turns/src/skills.rs)把显式内容按接纳顺序与消息标识关联，本轮后续请求沿用。按用途推荐只提供索引，实际选中后由助手用现有工具读取。两种方式都不会增添权限。

## 改动本地安装项

[管理工具](../../../crates/agent/runtime/src/tools/skills.rs)把磁盘操作交给 [SkillLibrary](../../../crates/agent/skills/src/skills/library.rs)。

- 导入复制完整目录，拒绝重解析点。创建写入说明和合法相对路径下的文本资源。两者先放在临时位置校验，取得目录锁后再次检查声明名称和目标路径，再改名安装。
- 删除要能唯一定位本地项。先移出安装目录并更新版本，再清理文件。清理失败会区分已经移除和仍在安装目录这两种情况。
- 窗口按目录版本变化重读数据。外部修改不增加应用维护的版本，重新打开窗口会重新扫描。
- [交互产物](../交互式回复产物/产物的本地交互与会话状态.md)可在运行时读取已安装 Skill 的脚本。按名称和相对路径重新查找，逐级拒绝重解析点。这类文件并未随排队消息一起冻结。

[用户操作和故障处理](../../features/工具/Skills.md) · [文件引用](../聊天输入/聊天文件引用.md)
