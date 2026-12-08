//! 应用凭据的业务边界：沿用稳定标识，从应用自己的加密文件读取与保存密码。

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};

use anyhow::{anyhow, ensure, Context, Result};
use serde::{Deserialize, Serialize};
use tokio::task;
use uuid::Uuid;

use crate::persistence::Vault;
use crate::ssh::types::{AuthType, ConnectionConfig};

/// AI 密钥使用独立账户名空间，与连接和代理凭据隔离。
fn agent_account(id: Uuid) -> String {
    format!("v1:agent-key:{id}")
}

/// 启动迁移完成后才注册，所有凭据读改写在阻塞线程中串行执行。
pub struct CredentialManager {
    vault: Arc<Mutex<Vault>>,
}

/// 本地凭据类别
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum CredentialKind {
    /// SSH 密码认证使用的登录密码
    ConnectionPassword,
    /// SSH 私钥认证使用的私钥口令
    ConnectionPassphrase,
    /// SOCKS5 或 HTTP 代理使用的代理密码
    ProxyPassword,
}

impl CredentialKind {
    /// 返回凭据账户名使用的稳定类别标识
    fn account_prefix(self) -> &'static str {
        match self {
            Self::ConnectionPassword => "connection-password",
            Self::ConnectionPassphrase => "connection-passphrase",
            Self::ProxyPassword => "proxy-password",
        }
    }

    /// 返回适合错误提示的凭据名称
    fn display_name(self) -> &'static str {
        match self {
            Self::ConnectionPassword => "连接密码",
            Self::ConnectionPassphrase => "私钥口令",
            Self::ProxyPassword => "代理密码",
        }
    }
}

/// 本地凭据定位键
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct CredentialKey {
    /// 凭据类别
    pub kind: CredentialKind,
    /// 连接或代理的稳定标识
    pub id: String,
}

/// 待写入本地密码库的凭据
#[derive(Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CredentialWrite {
    /// 凭据类别
    pub kind: CredentialKind,
    /// 连接或代理的稳定标识
    pub id: String,
    /// 凭据明文，仅在本次写入期间存在
    pub value: String,
}

/// 代理密码匹配参数
#[derive(Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CredentialMatch {
    /// 凭据类别
    pub kind: CredentialKind,
    /// 连接或代理的稳定标识
    pub id: String,
    /// 仅在本次比较期间存在的候选明文
    pub value: String,
}

/// 本地凭据复制参数
#[derive(Debug, Clone, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct CredentialCopy {
    /// 凭据类别
    pub kind: CredentialKind,
    /// 来源连接或代理标识
    pub source_id: String,
    /// 目标连接或代理标识
    pub target_id: String,
}

/// 校验并生成本地凭据账户名
pub(crate) fn credential_account(kind: CredentialKind, id: &str) -> Result<String> {
    if id.trim().is_empty() {
        return Err(anyhow!("{}标识不能为空", kind.display_name()));
    }
    Ok(format!("v1:{}:{}", kind.account_prefix(), id))
}

/// 按类别和记录标识读取一项必需凭据。
fn required(entries: &BTreeMap<String, String>, key: &CredentialKey) -> Result<String> {
    let account = credential_account(key.kind, &key.id)?;
    entries.get(&account).cloned().ok_or_else(|| {
        anyhow!(
            "未找到已保存的{}，请重新填写并保存",
            key.kind.display_name()
        )
    })
}

impl CredentialManager {
    /// 绑定已完成迁移的本地密码库。
    pub(crate) fn new(vault: Vault) -> Self {
        Self {
            vault: Arc::new(Mutex::new(vault)),
        }
    }

    /// 在同一快照中完成一批操作；整批成功才提交，加密文件在读取失败时保留原样。
    async fn access<T: Send + 'static>(
        &self,
        write: bool,
        operation: impl FnOnce(&mut BTreeMap<String, String>) -> Result<T> + Send + 'static,
    ) -> Result<T> {
        let vault = Arc::clone(&self.vault);
        task::spawn_blocking(move || {
            let vault = vault
                .lock()
                .map_err(|_| anyhow!("本地密码库访问状态异常，请重启应用后重试"))?;
            let mut data = vault.read()?;
            let result = operation(&mut data.entries)?;
            if write {
                vault.save(&data)?;
            }
            Ok(result)
        })
        .await
        .map_err(|_| anyhow!("本地凭据任务中断"))?
    }

    /// 分配专用账户，通用 SSH 凭据命令无法定位 Agent 密钥。
    pub(crate) async fn save_agent_key(&self, secret: String) -> Result<String> {
        ensure!(
            !secret.is_empty()
                && secret.len() <= 2048
                && secret.bytes().all(|b| b.is_ascii_graphic()),
            "请填写有效的 API 密钥"
        );
        let id = Uuid::new_v4();
        self.access(true, move |entries| {
            entries.insert(agent_account(id), secret);
            Ok(id.to_string())
        })
        .await
    }

    /// 只从本地密码库读取指定 Agent 引用，缺失时提示重新配置。
    pub(crate) async fn read_agent_key(&self, key_ref: &str) -> Result<String> {
        let id = Uuid::parse_str(key_ref).context("AI 密钥引用无效")?;
        self.access(false, move |entries| {
            entries
                .get(&agent_account(id))
                .cloned()
                .context("无法读取已保存的 AI 密钥，请重新配置")
        })
        .await
    }

    /// 在提供商配置提交后幂等清理已释放的密钥。
    pub(crate) async fn delete_agent_key(&self, key_ref: &str) -> Result<()> {
        let id = Uuid::parse_str(key_ref).context("AI 密钥引用无效")?;
        self.access(true, move |entries| {
            entries.remove(&agent_account(id));
            Ok(())
        })
        .await
    }

    /// 批量保存密码。
    pub async fn set_many(&self, changes: Vec<CredentialWrite>) -> Result<()> {
        self.access(true, move |entries| {
            for change in changes {
                entries.insert(credential_account(change.kind, &change.id)?, change.value);
            }
            Ok(())
        })
        .await
    }

    /// 比较代理密码用于导入去重，保留比较接口的类别限制。
    pub async fn match_many(&self, changes: Vec<CredentialMatch>) -> Result<Vec<bool>> {
        if changes
            .iter()
            .any(|c| c.kind != CredentialKind::ProxyPassword)
        {
            return Err(anyhow!("本地凭据比较仅支持代理密码"));
        }
        self.access(false, move |entries| {
            changes
                .iter()
                .map(|c| Ok(entries.get(&credential_account(c.kind, &c.id)?) == Some(&c.value)))
                .collect()
        })
        .await
    }

    /// 批量删除密码，已删除的记录可安全重试。
    pub async fn delete_many(&self, keys: Vec<CredentialKey>) -> Result<()> {
        self.access(true, move |entries| {
            for key in keys {
                entries.remove(&credential_account(key.kind, &key.id)?);
            }
            Ok(())
        })
        .await
    }

    /// 复制已保存连接时，密码和私钥口令使用新连接的标识。
    pub async fn copy_many(&self, changes: Vec<CredentialCopy>) -> Result<()> {
        self.access(true, move |entries| {
            for change in changes {
                let source = CredentialKey {
                    kind: change.kind,
                    id: change.source_id,
                };
                let value = required(entries, &source)?;
                entries.insert(credential_account(change.kind, &change.target_id)?, value);
            }
            Ok(())
        })
        .await
    }

    /// 从同一磁盘快照读取导出所需的凭据。
    pub async fn get_many(&self, keys: Vec<CredentialKey>) -> Result<Vec<Option<String>>> {
        if keys.is_empty() {
            return Ok(Vec::new());
        }
        self.access(false, move |entries| {
            keys.iter()
                .map(|key| {
                    Ok(entries
                        .get(&credential_account(key.kind, &key.id)?)
                        .cloned())
                })
                .collect()
        })
        .await
    }

    /// 读取编辑器或更新代理所需的一项可选凭据。
    pub async fn get_optional(&self, kind: CredentialKind, id: &str) -> Result<Option<String>> {
        let account = credential_account(kind, id)?;
        self.access(false, move |entries| Ok(entries.get(&account).cloned()))
            .await
    }

    /// 按保存记录标识向 SSH 建连配置注入本地凭据
    pub async fn inject_connection_credentials(
        &self,
        config: &mut ConnectionConfig,
        saved_connection_id: String,
        saved_proxy_id: Option<String>,
    ) -> Result<()> {
        // 无条件丢弃渲染层传入的秘密，只允许使用本地密码库中的值。
        config.password = None;
        config.passphrase = None;
        if let Some(proxy) = config.proxy.as_mut() {
            proxy.password = None;
        }

        let connection_kind = match config.auth_type {
            AuthType::Password if config.has_password => Some(CredentialKind::ConnectionPassword),
            // 没有关联密码的记录不能使用凭据库中同标识的孤立条目。
            AuthType::Password => return Err(anyhow!("未找到已保存的连接密码，请重新填写并保存")),
            AuthType::PrivateKey if config.has_passphrase => {
                Some(CredentialKind::ConnectionPassphrase)
            }
            AuthType::PrivateKey => None,
        };

        let proxy_kind = match (&config.proxy, saved_proxy_id.as_deref()) {
            (Some(proxy), Some(proxy_id)) if proxy.id != proxy_id => {
                return Err(anyhow!("连接使用的代理标识与已保存代理不一致"));
            }
            (Some(proxy), Some(_)) if proxy.has_password => Some(CredentialKind::ProxyPassword),
            (Some(proxy), None) if proxy.has_password => {
                return Err(anyhow!("缺少已保存代理标识，无法读取代理密码"));
            }
            (None, Some(_)) => return Err(anyhow!("未找到连接使用的代理配置")),
            _ => None,
        };

        let connection_key = connection_kind.map(|kind| CredentialKey {
            kind,
            id: saved_connection_id,
        });
        let proxy_key = match (proxy_kind, saved_proxy_id) {
            (Some(kind), Some(id)) => Some(CredentialKey { kind, id }),
            _ => None,
        };

        // 无口令私钥或无需认证的代理可以直接握手。
        if connection_key.is_none() && proxy_key.is_none() {
            return Ok(());
        }
        let (connection_secret, proxy_secret) = self
            .access(false, move |entries| {
                let connection_secret = connection_key
                    .as_ref()
                    .map(|key| required(entries, key))
                    .transpose()?;
                let proxy_secret = proxy_key
                    .as_ref()
                    .map(|key| required(entries, key))
                    .transpose()?;
                Ok((connection_secret, proxy_secret))
            })
            .await?;

        match connection_kind {
            Some(CredentialKind::ConnectionPassword) => config.password = connection_secret,
            Some(CredentialKind::ConnectionPassphrase) => config.passphrase = connection_secret,
            _ => {}
        }
        if let Some(proxy) = config.proxy.as_mut() {
            proxy.password = proxy_secret;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;

    /// 凭据类别必须使用约定的 camelCase 值跨端传输
    #[test]
    fn serializes_credential_kinds_as_camel_case() {
        assert_eq!(
            serde_json::to_string(&CredentialKind::ConnectionPassword).unwrap(),
            "\"connectionPassword\""
        );
        assert_eq!(
            serde_json::to_string(&CredentialKind::ConnectionPassphrase).unwrap(),
            "\"connectionPassphrase\""
        );
        assert_eq!(
            serde_json::to_string(&CredentialKind::ProxyPassword).unwrap(),
            "\"proxyPassword\""
        );
    }

    /// 不同类别与标识必须生成互不冲突的账户名
    #[test]
    fn builds_stable_distinct_accounts() {
        let password = credential_account(CredentialKind::ConnectionPassword, "same-id").unwrap();
        let passphrase =
            credential_account(CredentialKind::ConnectionPassphrase, "same-id").unwrap();
        let proxy = credential_account(CredentialKind::ProxyPassword, "same-id").unwrap();
        assert_ne!(password, passphrase);
        assert_ne!(password, proxy);
        assert_ne!(passphrase, proxy);
        assert_eq!(password, "v1:connection-password:same-id");
    }

    /// 空白标识不得进入本地密码库
    #[test]
    fn rejects_blank_credential_id() {
        let error = credential_account(CredentialKind::ProxyPassword, "  ").unwrap_err();
        assert!(error.to_string().contains("代理密码标识不能为空"));
    }

    /// 凭据匹配参数必须按 camelCase 跨端反序列化
    #[test]
    fn deserializes_credential_match_from_camel_case_fields() {
        let change: CredentialMatch =
            serde_json::from_str(r#"{"kind":"proxyPassword","id":"proxy-id","value":"candidate"}"#)
                .unwrap();
        assert_eq!(change.kind, CredentialKind::ProxyPassword);
        assert_eq!(change.id, "proxy-id");
        assert_eq!(change.value, "candidate");
    }

    /// 比较接口不得成为连接密码或私钥口令的通用验证入口
    #[tokio::test]
    async fn rejects_non_proxy_credential_matches() {
        let error = CredentialManager::new(Vault::new(Path::new("测试目录"), "1.0.0"))
            .match_many(vec![CredentialMatch {
                kind: CredentialKind::ConnectionPassword,
                id: "connection-id".to_string(),
                value: "candidate".to_string(),
            }])
            .await
            .unwrap_err();
        assert_eq!(error.to_string(), "本地凭据比较仅支持代理密码");
    }
}
