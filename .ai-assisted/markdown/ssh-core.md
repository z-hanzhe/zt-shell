# SSH 内核

`src-tauri/src/ssh/manager.rs` 持有活动会话并协调 SFTP、隧道和文件操作取消。`session.rs` 负责握手、认证和交互终端。[会话管理](../../src-tauri/src/ssh/manager.rs) · [SSH 会话](../../src-tauri/src/ssh/session.rs)

- 主机信任按目标主机与端口保存在应用私有记录中。未知主机可仅本次信任或永久保存，已知主机换钥须显式确认替换。[主机信任](../../src-tauri/src/ssh/host_keys.rs)
- 代理连接失败会阻断 SSH 建连。单条隧道启动失败记入本次连接结果，已建立的 SSH 会话继续可用。
- 旧终端的关闭通知迟于重连 → 可能释放新会话 → 释放前核对实际会话实例。
- 远端命令与其他进程共用进程组 → 取消时可能误伤其他任务 → 仅在能确认独立 POSIX 进程组时启动可中断命令。[远端命令](../../src-tauri/src/ssh/remote_command.rs)
