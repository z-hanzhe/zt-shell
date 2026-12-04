# 软件更新

`src/stores/updates.ts` 持有检查、下载和安装状态，`UpdateSettings.vue` 展示状态，Rust 更新模块持有检查结果和已验签的安装包。[更新 Store](../../src/stores/updates.ts) · [原生更新入口](../../src-tauri/src/updater.rs)

- 默认在偏好加载完成后静默检查一次。下载和安装由用户触发，安装前须经过应用退出保护。开发构建只开放检查。
- 官方源和加速源共用 GitHub Release 清单与签名。检查和下载共用网络配置，关闭代理时显式直连。代理密码由原生层按凭据引用注入。[凭据存储](persistence.md)
- 检查后更改更新源或代理 → 原检查结果对应旧网络配置 → 用新配置重新检查成功后再下载。[发布契约](release.md)
