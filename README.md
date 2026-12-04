<p align="center">
  <img src="./public/app-icon.png" width="96" alt="ZTShell 图标">
</p>

<h1 align="center">ZTShell</h1>

<p align="center">基于 Tauri 2 与 Rust 构建的跨平台桌面 SSH 客户端。</p>

<p align="center">
  <a href="https://github.com/z-hanzhe/zt-shell/releases"><img src="https://img.shields.io/github/v/release/z-hanzhe/zt-shell?display_name=tag&sort=semver" alt="最新发布版本"></a>
  <a href="./LICENSE"><img src="https://img.shields.io/badge/license-MIT-4c8bf5" alt="MIT 许可证"></a>
  <img src="https://img.shields.io/badge/Tauri-2-24c8db" alt="Tauri 2">
  <img src="https://img.shields.io/badge/Vue-3-42b883" alt="Vue 3">
  <img src="https://img.shields.io/badge/Rust-2021-dea584" alt="Rust 2021">
</p>

ZTShell 将终端、多会话、远程文件管理、传输任务和 Linux 监控集中在一个可调整布局的桌面工作台中。它适合需要频繁维护服务器、传输文件或配置 SSH 代理与隧道的使用场景。界面与交互设计借鉴了 FinalShell 及其他优秀 SSH 工具，谨向其开发者致敬。

![ZTShell 主工作台](./.ai-assisted/img/homepage.png)

## 功能

### 会话与终端

- 多标签 SSH 会话，支持密码与私钥认证、PTY 交互、重连和终端搜索。
- 支持 SOCKS4、SOCKS4A、SOCKS5、HTTP CONNECT 代理。
- 支持本地、远程、动态 SOCKS 与动态 HTTP 隧道；会话内展示代理和隧道的启用状态。

### 文件与传输

- SFTP 文件浏览、目录树、重命名、新建、删除、压缩与解压。
- 普通与 sudo 文件管理模式，适合需要提升远端文件权限的场景。
- 后台上传、下载、打包下载、断点续传、暂停、恢复和失败重试。
- 集成 Monaco 编辑器，以独立工作区打开远端文本文件，支持语法高亮、只读检测与未保存更改提示。

### 连接与监控

- 连接管理器支持分组文件夹、搜索、排序和复制。
- 可复用代理配置，并在单个连接中管理隧道配置。
- 登录密码、私钥口令和代理密码由 ZTShell 在本地加密保存。备份时请保管好应用数据目录里的 `credentials` 文件夹。持有其中的密钥和密文即可读取密码。
- 按会话采集远端系统信息、CPU、内存、磁盘、进程和网卡流量。

## 界面预览

### 远程文件编辑

![ZTShell 文本编辑器](./.ai-assisted/img/editor.png)

### 连接管理器

![ZTShell 连接管理器](./.ai-assisted/img/conn.png)

### 连接配置

<p align="center">
  <img src="./.ai-assisted/img/conn_base.png" width="32%" alt="基本连接配置">
  <img src="./.ai-assisted/img/conn_proxy.png" width="32%" alt="代理配置">
  <img src="./.ai-assisted/img/conn_tunnel.png" width="32%" alt="隧道配置">
</p>

## 快速开始

### 环境要求

- Node.js LTS
- Rust stable 与对应平台的 Tauri 系统依赖

### 本地开发

```bash
git clone https://github.com/z-hanzhe/zt-shell.git
cd zt-shell
npm ci
npm run tauri dev
```

首次启动会下载并编译 Rust 依赖。浏览器运行 `npm run dev` 只能预览界面，SSH、文件操作和窗口能力须在 `npm run tauri dev` 中验证。

### 构建安装包

```bash
npm run build
npm run tauri build
```

构建结果位于 `src-tauri/target/` 下。发布版本可从 [Releases](https://github.com/z-hanzhe/zt-shell/releases) 获取。

安装包会生成更新签名。本地构建前请在当前终端环境中提供 `ZTSHELL_PRIVATE_KEY` 和 `ZTSHELL_PRIVATE_KEY_PASSWORD`；`npm run tauri` 只会向需要签名的构建、打包和签名命令传递凭据，并为帮助、版本、开发和信息查询清除签名环境变量。私钥只用于构建，不应放入代码或前端环境变量。

涉及签名时使用上述 `npm run tauri` 入口；直接运行 `npx tauri` 或 `cargo tauri` 会绕过项目的凭据保护。不要把私钥或口令直接写在命令行参数中，以免进入终端历史或进程参数。

## 发布

推送标签后，GitHub Actions 会校验版本号、标签和更新说明，构建并签名 Windows x64、macOS Intel、macOS Apple Silicon 和 Linux x64 安装包。所有平台成功后，工作流汇总 `latest.json` 并自动正式发布 Release。

首次使用须在 GitHub 仓库的 **Settings → Secrets and variables → Actions** 中配置 `ZTSHELL_PRIVATE_KEY` 与 `ZTSHELL_PRIVATE_KEY_PASSWORD` 两个 Repository secrets，分别使用本地同名环境变量中的值。本机用户环境变量不会自动同步到 GitHub Actions。

每次发布前：

1. 同步 `package.json`、`package-lock.json`、`src-tauri/tauri.conf.json`、`src-tauri/Cargo.toml` 与 `src-tauri/Cargo.lock` 的应用版本。
2. 新建 `release-notes/X.Y.Z.md`，填写该版本的更新说明；这份内容同时用于 Release 和应用内更新页面。
3. 在 `src-tauri/src/persistence/releases.json` 末尾登记本次版本。格式相同使用 `{"version":"X.Y.Z","migration":"unchanged"}`，格式变化则在 `persistence/chain.rs` 注册仅处理相邻版本的转换，并增加回归样本。
4. 运行 `npm test`、`cargo test --locked --manifest-path src-tauri/Cargo.toml` 和 `node scripts/release.mjs validate vX.Y.Z`，再推送对应标签。

```bash
git tag vX.Y.Z
git push origin vX.Y.Z
```

标签须为 `X.Y.Z` 或 `vX.Y.Z`，更新源目前只发布稳定版。工作流上传期间使用草稿，附件齐全后自动公开；失败时可重跑，已经正式发布的版本不会被覆盖。

应用默认在启动时静默检查一次更新，可在设置页关闭自动检查并改为手动检查。设置页支持打开当前更新源的发布页面、配置 HTTP / HTTPS 代理、下载更新或跳过本版本。下载完成后点击“安装并重启”，程序会先执行退出保护。旧版本若尚未包含更新功能，首次仍须手动安装包含此功能的版本。

## 许可证

本项目采用 [MIT License](./LICENSE) 开源。
