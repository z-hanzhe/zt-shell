//! 应用私有密码文件。每个数据目录生成独立密钥，每次提交使用新的 AES-GCM 随机数。

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

use anyhow::{anyhow, ensure, Context, Result};
use base64::{engine::general_purpose::STANDARD, Engine};
use ring::{
    aead::{Aad, LessSafeKey, Nonce, UnboundKey, AES_256_GCM, NONCE_LEN},
    rand::{SecureRandom, SystemRandom},
};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use uuid::Uuid;

use super::{chain, chain::Release, disk, require_current, PreparedWrite};

const KEY_FILE: &str = "vault.key";
const DATA_FILE: &str = "vault.json";
const CONTEXT: &str = "site.hanzhe.zt-shell/credentials/1";

/// 仅在原生操作期间解密。待清理项保存旧密码摘要，用户之后修改密码也能安全重试。
#[derive(Default, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct VaultData {
    pub entries: BTreeMap<String, String>,
    pub pending_cleanup: BTreeMap<String, String>,
    /// 已完成 Windows 历史账户清理。
    pub windows_cleanup_complete: bool,
}

/// 主窗口启动准备与日常凭据读写使用同一套文件格式。
pub(crate) struct Vault {
    directory: PathBuf,
    version: String,
}

impl Vault {
    /// 将密文和本次安装的密钥限制在应用数据目录下。
    pub(crate) fn new(directory: &Path, version: &str) -> Self {
        Self {
            directory: directory.join("credentials"),
            version: version.into(),
        }
    }

    /// 读取并验证已提交的密文，缺少任何一个文件都需要恢复备份。
    fn document(&self) -> Result<Value> {
        disk::read(&self.directory.join(DATA_FILE))?.context("本地密码文件缺失，请恢复凭据目录备份")
    }

    /// 读取当前版本的密码副本，供建连、编辑、导出和迁移回读使用。
    pub(crate) fn read(&self) -> Result<VaultData> {
        let doc = self.document()?;
        require_current(&doc, &self.version)?;
        serde_json::from_slice(&self.decrypt(&doc, &self.version)?)
            .map_err(|_| anyhow!("本地密码数据格式错误"))
    }

    /// 原生密码文件也按正式版本链前进，完整打开已有文件后才允许迁移旧凭据。
    pub(super) fn open_for_upgrade(
        &self,
        releases: &[Release],
    ) -> Result<Option<(VaultData, bool)>> {
        if !self.directory.try_exists()? {
            return Ok(None);
        }
        let original = self.document()?;
        let saved_version = original["appVersion"]
            .as_str()
            .context("本地密码文件缺少软件版本")?
            .to_owned();
        let (doc, changed) =
            chain::upgrade(
                original,
                releases,
                &self.version,
                |release, _| match release.migration {
                    chain::Migration::Unchanged => Ok(()),
                    chain::Migration::LegacyV0 => Err(anyhow!("旧版没有应用密码文件")),
                },
            )?;
        let bytes = self.decrypt(&doc, &saved_version)?;
        if let Ok(data) = serde_json::from_slice(&bytes) {
            return Ok(Some((data, changed)));
        }
        // 首批 1.0.0 的密码库缺少清理标记，升级成功后即写回完整格式。
        ensure!(saved_version == "1.0.0", "本地密码数据格式错误");
        let mut value: Value =
            serde_json::from_slice(&bytes).map_err(|_| anyhow!("本地密码数据格式错误"))?;
        let fields = value.as_object_mut().context("本地密码数据格式错误")?;
        ensure!(
            !fields.contains_key("windows_cleanup_complete"),
            "本地密码数据格式错误"
        );
        fields.insert("windows_cleanup_complete".into(), false.into());
        let data = serde_json::from_value(value).map_err(|_| anyhow!("本地密码数据格式错误"))?;
        Ok(Some((data, true)))
    }

    /// 密钥与密文在首次创建时一起出现，中断后可从旧配置重试。
    pub(super) fn create(&self, data: &VaultData) -> Result<()> {
        let parent = self.directory.parent().context("找不到应用数据目录")?;
        fs::create_dir_all(parent)?;
        let temporary = parent.join(format!(".ztshell-credentials-{}", Uuid::new_v4()));
        #[cfg(unix)]
        {
            use std::os::unix::fs::DirBuilderExt;
            fs::DirBuilder::new().mode(0o700).create(&temporary)?;
        }
        #[cfg(not(unix))]
        fs::create_dir(&temporary)?;
        let result = (|| -> Result<()> {
            let mut key = [0; 32];
            SystemRandom::new()
                .fill(&mut key)
                .map_err(|_| anyhow!("生成本地密码密钥失败"))?;
            PreparedWrite::stage_bytes(&temporary.join(KEY_FILE), &key)?.commit()?;
            self.seal(&temporary, data)?;
            fs::rename(&temporary, &self.directory).context("提交本地凭据目录失败")?;
            #[cfg(unix)]
            fs::File::open(parent)?.sync_all()?;
            Ok(())
        })();
        if result.is_err() {
            let _ = fs::remove_dir_all(temporary);
        }
        result
    }

    /// 替换既有密码文件，密钥缺失或损坏时保留原密文。
    pub(crate) fn save(&self, data: &VaultData) -> Result<()> {
        self.seal(&self.directory, data)
    }

    /// 使用安装密钥和认证标签保护整个密码索引及待清理记录。
    fn seal(&self, directory: &Path, data: &impl Serialize) -> Result<()> {
        let key = encryption_key(directory)?;
        let mut nonce = [0; NONCE_LEN];
        SystemRandom::new()
            .fill(&mut nonce)
            .map_err(|_| anyhow!("生成密码文件随机数失败"))?;
        let mut bytes = serde_json::to_vec(data)?;
        key.seal_in_place_append_tag(
            Nonce::assume_unique_for_key(nonce),
            Aad::from(format!("{CONTEXT}/{}", self.version).as_bytes()),
            &mut bytes,
        )
        .map_err(|_| anyhow!("加密本地密码文件失败"))?;
        let doc = json!({"appVersion": self.version, "nonce": STANDARD.encode(nonce), "ciphertext": STANDARD.encode(bytes)});
        PreparedWrite::stage(&directory.join(DATA_FILE), &doc)?.commit()
    }

    /// 验证认证标签后返回明文字节，错误信息不携带文件内容或密码。
    fn decrypt(&self, doc: &Value, saved_version: &str) -> Result<Vec<u8>> {
        let decode = |field: &str| -> Result<Vec<u8>> {
            STANDARD
                .decode(doc[field].as_str().context("本地密码文件字段缺失")?)
                .map_err(|_| anyhow!("本地密码文件编码错误"))
        };
        let nonce = Nonce::try_assume_unique_for_key(&decode("nonce")?)
            .map_err(|_| anyhow!("本地密码文件随机数无效"))?;
        let mut bytes = decode("ciphertext")?;
        let clear_len = encryption_key(&self.directory)?
            .open_in_place(
                nonce,
                Aad::from(format!("{CONTEXT}/{saved_version}").as_bytes()),
                &mut bytes,
            )
            .map_err(|_| anyhow!("本地密码文件无法验证，请恢复配套的密码文件和密钥"))?
            .len();
        bytes.truncate(clear_len);
        Ok(bytes)
    }
}

/// 打开已保存的安装密钥。读取路径从不补建密钥。
fn encryption_key(directory: &Path) -> Result<LessSafeKey> {
    let bytes =
        fs::read(directory.join(KEY_FILE)).context("读取本地密码密钥失败，请恢复凭据目录备份")?;
    UnboundKey::new(&AES_256_GCM, &bytes)
        .map(LessSafeKey::new)
        .map_err(|_| anyhow!("本地密码密钥长度错误"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::persistence::Persistence;
    use std::env::temp_dir;

    /// 早期同版本密码库须经启动升级，成功后再次启动保持原字节。
    #[test]
    fn upgrades_missing_marker_once() -> Result<()> {
        let directory = temp_dir().join(format!("ztshell-vault-test-{}", Uuid::new_v4()));
        let vault = Vault::new(&directory, "1.0.0");
        vault.create(&VaultData::default())?;
        let mut old = json!({"entries":{"测试账号":"测试密码"},"pending_cleanup":{}});
        let restart = || {
            Persistence::new(directory.clone(), "1.0.0".into(), String::new())
                .prepare_without_system_for_test()
        };
        vault.seal(&vault.directory, &old)?;
        assert!(vault.read().is_err());
        restart()?;
        assert_eq!(vault.read()?.entries["测试账号"], "测试密码");
        let path = vault.directory.join(DATA_FILE);
        let upgraded = fs::read(&path)?;
        restart()?;
        assert_eq!(fs::read(&path)?, upgraded);
        old["windows_cleanup_complete"] = Value::Null;
        vault.seal(&vault.directory, &old)?;
        let damaged = fs::read(&path)?;
        assert!(restart().is_err());
        assert_eq!(fs::read(path)?, damaged);
        fs::remove_dir_all(directory)?;
        Ok(())
    }
}
