//! 迁移旧凭据并清理可确认属于 ZTShell 的 Windows 遗留账户。

use std::collections::{BTreeMap, BTreeSet};

use anyhow::{anyhow, ensure, Context, Result};
use base64::{engine::general_purpose::STANDARD, Engine};
use keyring::{Entry, Error as KeyringError};
use ring::digest::{digest, SHA256};
use serde_json::Value;

use super::{vault::VaultData, Document};
use crate::credentials::{credential_account, CredentialKind, CredentialWrite};

const SERVICE: &str = "site.hanzhe.zt-shell";

/// 迁移只需要读取及删除已确认归属的条目。
pub(super) trait LegacyKeyring {
    /// 精确读取 ZTShell 服务下的一项，只有条目确实不存在时返回空。
    fn read(&self, account: &str) -> Result<Option<String>>;
    /// 返回当前用户凭据管理器中属于 ZTShell 的账户名。
    fn owned_accounts(&self) -> Result<Vec<String>>;
    /// 幂等删除指定旧条目。
    fn remove(&self, account: &str) -> Result<()>;
}

pub(super) struct SystemKeyring<'a>(pub(super) &'a str);

impl Default for SystemKeyring<'_> {
    /// 使用历史版本正式登记的服务名。
    fn default() -> Self {
        Self(SERVICE)
    }
}

impl LegacyKeyring for SystemKeyring<'_> {
    fn read(&self, account: &str) -> Result<Option<String>> {
        let entry = Entry::new(self.0, account).context("打开 ZTShell 旧系统凭据失败")?;
        match entry.get_password() {
            Ok(value) => Ok(Some(value)),
            Err(KeyringError::NoEntry) => Ok(None),
            Err(_) => Err(anyhow!(
                "读取 ZTShell 旧系统凭据失败，请解锁系统凭据库后重试"
            )),
        }
    }

    #[cfg(windows)]
    fn owned_accounts(&self) -> Result<Vec<String>> {
        enumerate_windows_accounts(self.0)
    }

    #[cfg(not(windows))]
    fn owned_accounts(&self) -> Result<Vec<String>> {
        Ok(Vec::new())
    }

    fn remove(&self, account: &str) -> Result<()> {
        let entry = Entry::new(self.0, account).context("打开 ZTShell 旧系统凭据失败")?;
        match entry.delete_credential() {
            Ok(()) | Err(KeyringError::NoEntry) => Ok(()),
            Err(_) => Err(anyhow!("清理 ZTShell 旧系统凭据失败")),
        }
    }
}

/// 限定历史账户前缀后按服务全名、凭据类型及用户名核对归属，只使用条目元数据。
#[cfg(windows)]
fn enumerate_windows_accounts(service: &str) -> Result<Vec<String>> {
    use std::{io, ptr, slice};
    use windows_sys::Win32::{
        Foundation::ERROR_NOT_FOUND,
        Security::Credentials::{CredEnumerateW, CredFree, CREDENTIALW, CRED_TYPE_GENERIC},
    };

    let filter: Vec<u16> = "v1:*\0".encode_utf16().collect();
    let mut count = 0;
    let mut credentials: *mut *mut CREDENTIALW = ptr::null_mut();
    // Windows 成功时交付含 count 项的缓冲区，所有字符串指针在 CredFree 前有效。
    if unsafe { CredEnumerateW(filter.as_ptr(), 0, &mut count, &mut credentials) } == 0 {
        let error = io::Error::last_os_error();
        if error.raw_os_error() == Some(ERROR_NOT_FOUND as i32) {
            return Ok(Vec::new());
        }
        return Err(error).context("枚举 Windows 旧凭据失败");
    }
    let mut accounts = Vec::new();
    let suffix = format!(".{service}");
    unsafe {
        for &ptr in slice::from_raw_parts(credentials, count as usize) {
            let Some(entry) = ptr.as_ref() else { continue };
            if entry.Type != CRED_TYPE_GENERIC {
                continue;
            }
            let (Some(target), Some(user)) =
                (wide_string(entry.TargetName), wide_string(entry.UserName))
            else {
                continue;
            };
            if target.strip_suffix(&suffix) == Some(user.as_str())
                && [
                    "v1:connection-password:",
                    "v1:connection-passphrase:",
                    "v1:proxy-password:",
                ]
                .iter()
                .any(|prefix| {
                    user.strip_prefix(prefix)
                        .is_some_and(|id| !id.trim().is_empty())
                })
            {
                accounts.push(user);
            }
        }
        CredFree(credentials.cast());
    }
    Ok(accounts)
}

/// 读取 Windows 返回的空结尾字符串，无法精确识别的目标跳过。
#[cfg(windows)]
unsafe fn wide_string(ptr: *const u16) -> Option<String> {
    if ptr.is_null() {
        return None;
    }
    let mut len = 0;
    while *ptr.add(len) != 0 {
        len += 1;
    }
    String::from_utf16(std::slice::from_raw_parts(ptr, len)).ok()
}

/// 在补齐字段前收集旧系统凭据引用，纯明文旧版和新安装都无需打开系统凭据库。
pub(super) fn references(
    kind: Document,
    doc: &Value,
    accounts: &mut BTreeSet<String>,
) -> Result<()> {
    let records = match kind {
        Document::Connections => &doc["connections"],
        Document::Proxies => &doc["proxies"],
        Document::Updater => {
            if let Some(id) = doc["preferences"]["proxyCredentialId"].as_str() {
                accounts.insert(credential_account(CredentialKind::ProxyPassword, id)?);
            }
            return Ok(());
        }
        _ => return Ok(()),
    };
    if let Some(records) = records.as_array() {
        for record in records {
            for &(flag, category) in kind.credential_flags() {
                if record[flag] == true {
                    accounts.insert(credential_account(
                        category,
                        record["id"].as_str().context("缺少旧凭据所属标识")?,
                    )?);
                }
            }
        }
    }
    Ok(())
}

/// 分别合并旧明文与系统中确认的密码，遇到不同副本时保留双方原值。
pub(super) fn import(
    data: &mut VaultData,
    writes: Vec<CredentialWrite>,
    accounts: BTreeSet<String>,
    system: &impl LegacyKeyring,
) -> Result<bool> {
    let mut changed = false;
    for write in writes {
        let account = credential_account(write.kind, &write.id)?;
        changed |= merge(&mut data.entries, account, write.value)?;
    }
    for account in accounts {
        if let Some(value) = system.read(&account)? {
            let fingerprint = STANDARD.encode(digest(&SHA256, value.as_bytes()));
            changed |= merge(&mut data.entries, account.clone(), value)?;
            changed |= data
                .pending_cleanup
                .insert(account, fingerprint.clone())
                .as_ref()
                != Some(&fingerprint);
        }
    }
    Ok(changed)
}

/// 幂等合并一个来源，冲突错误中只描述处置方式。
fn merge(entries: &mut BTreeMap<String, String>, account: String, value: String) -> Result<bool> {
    if let Some(existing) = entries.get(&account) {
        ensure!(
            existing == &value,
            "同一凭据的本地副本与旧数据不同，请核对后重试"
        );
        return Ok(false);
    }
    entries.insert(account, value);
    Ok(true)
}

/// 已验证的密码和业务文件都提交后再清理。系统拒绝访问时保留任务，供下次启动重试。
pub(super) fn cleanup(
    data: &mut VaultData,
    protected: &BTreeSet<String>,
    system: &impl LegacyKeyring,
) -> bool {
    let before = data.pending_cleanup.len();
    data.pending_cleanup
        .retain(|account, expected| match system.read(account) {
            Ok(Some(current))
                if STANDARD.encode(digest(&SHA256, current.as_bytes())) == *expected =>
            {
                system.remove(account).is_err()
            }
            // 条目已删除或已被其他副本修改时，本次迁移对它的清理授权已结束。
            Ok(_) => false,
            Err(_) => true,
        });
    let changed = data.pending_cleanup.len() != before;
    if cfg!(windows) && !data.windows_cleanup_complete {
        if let Ok(owned) = system.owned_accounts() {
            let mut complete = true;
            for account in owned {
                if !protected.contains(&account) && system.remove(&account).is_err() {
                    complete = false;
                }
            }
            data.windows_cleanup_complete = complete;
            return changed || complete;
        }
    }
    changed
}
