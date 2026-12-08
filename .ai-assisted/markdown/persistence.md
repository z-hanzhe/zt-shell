# 本地持久化

主窗口在原生层准备好本地数据后才挂载工作区，失败时可重试。业务 Store 只读写当前格式的快照，旧字段转换和密码标记核对都在启动准备阶段完成。[主窗口入口](../../src/components/MainWindow.vue) · [快照类型](../../src/localDocuments.ts) · [原生协调器](../../src-tauri/src/persistence/mod.rs)

- 快照允许整组尚未保存的偏好，首次使用时取默认值。
- 内部 JSON 的 `appVersion` 表示最后成功提交的软件版本。每个正式版在 `releases.json` 登记一步，结构未变也登记 `unchanged`。保留已发布步骤，供跨版本升级使用。[版本链](../../src-tauri/src/persistence/chain.rs)
- 无版本号的 v0 文档统一从 `legacy.rs` 进入 1.0.0。主机信任文件另有独立的格式号，首次永久信任时创建。
- 多份文件的升级中途退出 → 磁盘上可能同时存在不同版本 → 先校验整批数据与跨文件引用，再逐文件原子替换，重启时从各文件已提交的版本继续。
- 登录密码、私钥口令、代理密码和 Agent 的 API 密钥保存在应用的本地加密库。备份与恢复须同时包含 `credentials` 目录内的密文和安装密钥。[密码库](../../src-tauri/src/persistence/vault.rs)
- 配置仍引用的旧系统凭据须先迁入本地库，回读一致且业务文件提交后才清理原值。Windows 清理失去引用的条目时，仅处理服务全名、用户名和历史账户类别均匹配的普通凭据，删除失败留待下次启动重试。[旧凭据迁移](../../src-tauri/src/persistence/legacy_credentials.rs)
