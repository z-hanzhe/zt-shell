//! 正式软件版本按发布顺序登记，文档从已完成的位置继续升级。

use anyhow::{anyhow, bail, ensure, Context, Result};
use serde::Deserialize;
use serde_json::Value;

use super::{legacy, Document};
use crate::credentials::CredentialWrite;

#[derive(Deserialize, Clone, Copy, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub(super) enum Migration {
    LegacyV0,
    Unchanged,
}

#[derive(Deserialize)]
pub(super) struct Release {
    pub version: String,
    pub migration: Migration,
}

/// 解析正式发布的三段式版本，逐段比较也能正确处理两位数补丁号。
fn components(version: &str) -> Result<[u64; 3]> {
    let mut parts = version.split('.');
    let mut result = [0; 3];
    for part in &mut result {
        let text = parts.next().context("版本号需要三个数字段")?;
        *part = text.parse().map_err(|_| anyhow!("版本号格式错误"))?;
        ensure!(part.to_string() == text, "版本号格式错误");
    }
    ensure!(parts.next().is_none(), "版本号格式错误");
    Ok(result)
}

/// 检查基线、顺序及终点，发布清单和运行中的程序须使用同一个版本。
pub(super) fn check_registry(releases: &[Release], current: &str) -> Result<()> {
    let mut previous = None;
    for release in releases {
        let version = components(&release.version)?;
        if let Some(last) = previous {
            ensure!(
                last < version && release.migration != Migration::LegacyV0,
                "迁移版本链顺序错误"
            );
        } else {
            ensure!(
                release.version == "1.0.0" && release.migration == Migration::LegacyV0,
                "缺少 v1.0.0 数据基线"
            );
        }
        previous = Some(version);
    }
    ensure!(
        releases.last().is_some_and(|r| r.version == current),
        "当前软件版本未登记持久化迁移"
    );
    Ok(())
}

/// 每步在内存中交给下一版本，全部完成才返回可提交的文档。
pub(super) fn upgrade(
    mut document: Value,
    releases: &[Release],
    current: &str,
    mut apply: impl FnMut(&Release, &mut Value) -> Result<()>,
) -> Result<(Value, bool)> {
    ensure!(document.is_object(), "数据根节点应为对象");
    let start = match document.get("appVersion") {
        None => 0,
        Some(value) => {
            let version = value.as_str().context("appVersion 应为软件版本字符串")?;
            if components(version)? > components(current)? {
                bail!("数据由更高版本 v{version} 写入，请更新软件后重试");
            }
            releases
                .iter()
                .position(|r| r.version == version)
                .context("文件中的软件版本没有对应的迁移步骤")?
                + 1
        }
    };
    for release in &releases[start..] {
        apply(release, &mut document)?;
        document["appVersion"] = release.version.as_str().into();
    }
    Ok((document, start < releases.len()))
}

impl Migration {
    /// 对单个文档执行登记的相邻转换，外部凭据操作由提交阶段统一处理。
    pub fn apply(
        self,
        kind: Document,
        document: &mut Value,
        downloads: &str,
        secrets: &mut Vec<CredentialWrite>,
    ) -> Result<()> {
        match self {
            Self::LegacyV0 => legacy::to_v1(kind, document, downloads, secrets),
            Self::Unchanged => Ok(()),
        }
    }
}
