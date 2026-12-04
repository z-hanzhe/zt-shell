# 发布流水线

分支与 PR 检查在 `.github/workflows/ci.yml`。稳定版标签触发 `.github/workflows/release.yml`，目标平台、安装器映射和更新清单由发布脚本定义。[发布脚本](../../scripts/release.mjs) · [操作步骤](../../README.md#发布)

- 发布校验对齐标签、项目版本、锁文件、更新说明与数据升级登记。`release-notes/<版本>.md` 同时供 GitHub Release 和应用内展示。[数据版本链](persistence.md)
- 调整构建密钥的传递范围时，核对本地 CLI 包装脚本与发布工作流的签名步骤。[签名入口](../../scripts/tauri.mjs) · [发布工作流](../../.github/workflows/release.yml)
- `latest.json` 按平台架构和原安装器类型分发更新。所有目标产物与签名校验通过后才公开草稿，失败可重跑，正式版本只读。
- 更换图标时使用调色板 PNG → 部分平台打包失败 → 保留 RGBA 格式的应用图标。
