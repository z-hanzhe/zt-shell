# 架构

ZTShell 是 Tauri 2 桌面 SSH 客户端。Vue 3 和 Pinia 管理界面与用户操作，xterm 展示终端，Monaco 编辑远端文本。Rust 后端通过 Tokio、russh 和 russh-sftp 执行远端操作。

- 主窗口与独立编辑器各有自己的 Vue 应用和 Pinia 实例。跨窗口操作通过编辑器协议协调。[窗口入口](../../src/main.ts) · [前端](frontend.md)
- 界面通过 Tauri 调用 Rust。原生进程持有 SSH 会话和传输任务，窗口可以切换视图并复用已有资源。[原生入口](../../src-tauri/src/lib.rs) · [命令边界](commands.md)
- 跨重启保存的配置和密码由原生持久化层管理。涉及磁盘格式或升级时，从该模块入手。[本地持久化](persistence.md)
