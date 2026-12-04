//! 本地 JSON 文件的读取及同目录原子替换。

use std::fs::{self, OpenOptions};
use std::io::{ErrorKind, Write};
use std::path::{Path, PathBuf};

use anyhow::{anyhow, Context, Result};
use serde_json::Value;
use uuid::Uuid;

/// 只有文件确实不存在时返回空，解析错误不会变成空文档。
pub(super) fn read(path: &Path) -> Result<Option<Value>> {
    match fs::read(path) {
        Ok(bytes) => serde_json::from_slice(&bytes)
            .map(Some)
            .map_err(|_| anyhow!("文件不是有效的 JSON")),
        Err(error) if error.kind() == ErrorKind::NotFound => Ok(None),
        Err(error) => Err(error).context("读取本地文件失败"),
    }
}

/// 已准备好替换的文件，未提交时自动清理本次临时文件。
pub(crate) struct PreparedWrite {
    target: PathBuf,
    temporary: PathBuf,
}

impl PreparedWrite {
    /// 以私有权限在目标目录生成完整文件并刷盘，原文件只在提交时替换。
    pub(crate) fn stage(target: &Path, value: &Value) -> Result<Self> {
        Self::stage_bytes(target, &serde_json::to_vec_pretty(value)?)
    }

    /// 对密钥和普通文档采用相同的私有权限和刷盘约束。
    pub(super) fn stage_bytes(target: &Path, bytes: &[u8]) -> Result<Self> {
        let directory = target.parent().context("找不到数据目录")?;
        fs::create_dir_all(directory)?;
        let temporary = directory.join(format!(".ztshell-{}.tmp", Uuid::new_v4()));
        let mut options = OpenOptions::new();
        options.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.mode(0o600);
        }
        let mut file = options.open(&temporary)?;
        let staged = Self {
            target: target.to_owned(),
            temporary,
        };
        let result = (|| -> Result<()> {
            file.write_all(bytes)?;
            file.sync_all()?;
            Ok(())
        })();
        drop(file);
        result?;
        Ok(staged)
    }

    /// 在同一文件系统内替换目标，替换失败时保留目标文件。
    pub(crate) fn commit(self) -> Result<()> {
        fs::rename(&self.temporary, &self.target).context("替换本地数据文件失败")?;
        #[cfg(unix)]
        fs::File::open(self.target.parent().context("找不到数据目录")?)?.sync_all()?;
        Ok(())
    }
}

impl Drop for PreparedWrite {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.temporary);
    }
}
