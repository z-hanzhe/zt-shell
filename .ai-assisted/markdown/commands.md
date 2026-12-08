# Tauri 命令

前端业务命令集中在 `src/api.ts`。SSH 命令由 `src-tauri/src/commands.rs` 适配，Agent、持久化、连接文件和更新命令各有自己的原生入口。所有命令在同一处注册。[命令注册表](../../src-tauri/src/lib.rs)

- 修改调用契约时，同步核对前端封装、TypeScript 类型和对应 Rust 命令的参数与返回值。[前端类型](../../src/types.ts) · [SSH 类型](../../src-tauri/src/ssh/types.rs)
- 主窗口和编辑器窗口分别授权。调整原生能力时核对目标窗口的 capability，Agent、持久化与更新命令还须在 Rust 端校验主窗口身份。[窗口权限配置](../../src-tauri/capabilities/)
- 建连请求同时携带本次会话标识和已保存的连接、代理标识。Rust 凭后两者读取认证信息。[SSH 命令](../../src-tauri/src/commands.rs)
