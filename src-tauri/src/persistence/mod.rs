//! 应用私有 JSON 的版本检查、迁移协调及普通读写边界。

mod agent;
mod chain;
mod disk;
mod legacy;
mod legacy_credentials;
mod validate;
mod vault;

#[cfg(test)]
mod tests;

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::PathBuf;
use std::sync::{Mutex, MutexGuard};

use anyhow::{anyhow, ensure, Context, Result};
use serde::Deserialize;
use serde_json::{json, Map, Value};
use tauri::{async_runtime::spawn_blocking, AppHandle, Manager, WebviewWindow};

use self::chain::Release;
pub(crate) use self::disk::PreparedWrite;
use self::legacy_credentials::{LegacyKeyring, SystemKeyring};
pub(crate) use self::vault::Vault;
use crate::credentials::{credential_account, CredentialKind, CredentialManager};
use crate::ssh::host_keys::HostKeyStore;

const REGISTRY: &str = include_str!("releases.json");

/// 文件名来自固定清单，主机信任记录只能由原生 SSH 模块读写。
#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq, PartialOrd, Ord)]
#[serde(rename_all = "camelCase")]
pub enum Document {
    Connections,
    Proxies,
    Settings,
    Updater,
    AgentConfig,
    AgentHistory,
    KnownHosts,
}

impl Document {
    const ALL: [Self; 7] = [
        Self::Connections,
        Self::Proxies,
        Self::Settings,
        Self::Updater,
        Self::AgentConfig,
        Self::AgentHistory,
        Self::KnownHosts,
    ];

    /// 连接与代理都有独立保存的密码，文件中的布尔字段只表示是否引用该密码。
    fn credential_flags(self) -> &'static [(&'static str, CredentialKind)] {
        match self {
            Self::Connections => &[
                ("hasPassword", CredentialKind::ConnectionPassword),
                ("hasPassphrase", CredentialKind::ConnectionPassphrase),
            ],
            Self::Proxies => &[("hasPassword", CredentialKind::ProxyPassword)],
            _ => &[],
        }
    }

    /// 返回各持久化文档的固定文件名。
    fn filename(self) -> &'static str {
        match self {
            Self::Connections => "connections.json",
            Self::Proxies => "proxies.json",
            Self::Settings => "settings.json",
            Self::Updater => "updater.json",
            Self::AgentConfig => "agent-config.json",
            Self::AgentHistory => "agent-history.json",
            Self::KnownHosts => "known_hosts.json",
        }
    }

    /// 指定各文档拥有的业务键，版本元数据由持久化层管理。
    fn keys(self) -> &'static [&'static str] {
        match self {
            Self::Connections => &["connections", "folders", "expandedFolderIds"],
            Self::Proxies => &["proxies"],
            Self::Settings => &["settings", "transferPathColumns"],
            Self::Updater => &["preferences", "skippedVersion"],
            Self::AgentConfig => &[
                "providers",
                "selection",
                "thinkingSelections",
                "agentSettings",
            ],
            Self::AgentHistory => &["conversations"],
            Self::KnownHosts => &["version", "hosts"],
        }
    }

    /// 新安装直接创建当前结构；用户尚未保存的偏好由业务层提供默认值。
    fn fresh(self, current: &str) -> Value {
        let mut doc = match self {
            Self::Connections => json!({"connections": [], "folders": [], "expandedFolderIds": []}),
            Self::Proxies => json!({"proxies": []}),
            Self::KnownHosts => json!({"version": 1, "hosts": []}),
            Self::AgentConfig => {
                json!({"providers": [], "selection": "", "thinkingSelections": {}})
            }
            Self::AgentHistory => json!({"conversations": []}),
            _ => json!({}),
        };
        doc["appVersion"] = current.into();
        doc
    }
}

/// 进程内唯一的持久化入口。首次升级与所有普通读改写共用同一把锁。
pub struct Persistence {
    directory: PathBuf,
    current: String,
    downloads: String,
    ready: Mutex<bool>,
}

impl Persistence {
    /// 使用实际运行的应用版本和系统目录建立边界。
    pub fn new(directory: PathBuf, current: String, downloads: String) -> Self {
        Self {
            directory,
            current,
            downloads,
            ready: Mutex::new(false),
        }
    }

    /// 全量预检，回读加密副本并提交业务文件后，才清理旧系统条目。
    fn prepare(&self, releases: &[Release], system: &impl LegacyKeyring) -> Result<()> {
        let mut ready = self.ready.lock().map_err(|_| anyhow!("持久化状态异常"))?;
        if *ready {
            return Ok(());
        }
        chain::check_registry(releases, &self.current)?;
        let vault = Vault::new(&self.directory, &self.current);
        let previous = vault.open_for_upgrade(releases)?;
        let fresh = previous.is_none();
        let sweep_pending = cfg!(windows)
            && previous
                .as_ref()
                .is_none_or(|(data, _)| !data.windows_cleanup_complete);
        let mut accounts = BTreeSet::new();
        let mut versioned_accounts = BTreeSet::new();
        let mut documents = BTreeMap::new();
        let mut changed = BTreeSet::new();
        let mut secrets = Vec::new();
        let mut recovered_hosts = None;
        for kind in Document::ALL {
            let path = self.directory.join(kind.filename());
            let mut source = disk::read(&path).with_context(|| kind.filename())?;
            if kind == Document::KnownHosts && source.is_none() {
                // v0 曾先写固定临时文件。主文件缺失时保留其中已经确认过的信任记录。
                let temporary = path.with_extension("json.tmp");
                source = disk::read(&temporary).context("读取主机密钥恢复文件失败")?;
                if source.is_none() {
                    continue;
                }
                recovered_hosts = Some(temporary);
            }
            let (document, dirty) = if let Some(doc) = source {
                // 兼容已经写有软件版本、但还在使用系统凭据的开发版配置。
                if doc.get("appVersion").is_none() {
                    legacy_credentials::references(kind, &doc, &mut accounts)?;
                } else if fresh || sweep_pending {
                    legacy_credentials::references(kind, &doc, &mut versioned_accounts)?;
                }
                chain::upgrade(doc, releases, &self.current, |release, value| {
                    release
                        .migration
                        .apply(kind, value, &self.downloads, &mut secrets)
                })
                .with_context(|| kind.filename())?
            } else {
                (kind.fresh(&self.current), true)
            };
            validate::document(kind, &document).with_context(|| kind.filename())?;
            documents.insert(kind, document);
            if dirty || (kind == Document::KnownHosts && recovered_hosts.is_some()) {
                changed.insert(kind);
            }
        }
        validate::proxy_references(
            &documents[&Document::Connections],
            &documents[&Document::Proxies],
        )?;
        let (mut data, version_changed) = previous.unwrap_or_default();
        let mut protected = BTreeSet::new();
        if sweep_pending {
            protected.extend(
                accounts
                    .iter()
                    .chain(&versioned_accounts)
                    .chain(data.pending_cleanup.keys())
                    .cloned(),
            );
        }
        if fresh {
            accounts.extend(versioned_accounts.iter().cloned());
        }
        let imported = legacy_credentials::import(&mut data, secrets, accounts, system)?;
        // 整个凭据目录被移走时，不能把已有连接覆盖成一个成功升级的空密码库。
        ensure!(
            !fresh
                || (versioned_accounts
                    .iter()
                    .all(|key| data.entries.contains_key(key))
                    && agent::config(&documents[&Document::AgentConfig])?.is_empty()),
            "缺少已保存的密码，请恢复应用数据目录中的 credentials 文件夹后重试"
        );
        for (kind, list) in [
            (Document::Connections, "connections"),
            (Document::Proxies, "proxies"),
        ] {
            let records = documents
                .get_mut(&kind)
                .and_then(|doc| doc[list].as_array_mut())
                .context("凭据所属记录格式错误")?;
            if reconcile_password_flags(kind, records, &data)? {
                changed.insert(kind);
            }
        }
        let staged = changed
            .iter()
            .map(|kind| {
                PreparedWrite::stage(&self.directory.join(kind.filename()), &documents[kind])
                    .with_context(|| kind.filename())
            })
            .collect::<Result<Vec<_>>>()?;
        if fresh || imported || version_changed {
            if fresh {
                vault.create(&data)?;
            } else {
                vault.save(&data)?;
            }
            ensure!(vault.read()? == data, "本地密码文件写入后校验失败");
        }
        for file in staged {
            file.commit()?;
        }
        if let Some(path) = recovered_hosts {
            let _ = fs::remove_file(path);
        }
        if legacy_credentials::cleanup(&mut data, &protected, system) && vault.save(&data).is_err()
        {
            eprintln!("本地密码已保存，旧凭据清理进度将在下次启动时复核");
        }
        *ready = true;
        Ok(())
    }

    /// 验证迁移已完成并保持读写互斥。
    fn lock_ready(&self) -> Result<MutexGuard<'_, bool>> {
        let guard = self.ready.lock().map_err(|_| anyhow!("持久化状态异常"))?;
        ensure!(*guard, "本地数据尚未完成升级");
        Ok(guard)
    }

    /// 业务写入前再次核对磁盘版本，防止覆盖运行期间恢复的其他版本文件。
    fn current_document(&self, kind: Document) -> Result<Value> {
        ensure!(kind != Document::KnownHosts, "主机密钥仅允许原生模块访问");
        let doc = disk::read(&self.directory.join(kind.filename()))?
            .context("数据文件已移动，请重启软件")?;
        require_current(&doc, &self.current)?;
        validate::document(kind, &doc)?;
        Ok(doc)
    }

    /// 业务层只读自己的数据键。
    fn load(&self, kind: Document) -> Result<Value> {
        let _guard = self.lock_ready()?;
        let mut doc = self.current_document(kind)?;
        let map = doc.as_object_mut().context("数据根节点应为对象")?;
        map.retain(|key, _| kind.keys().contains(&key.as_str()));
        Ok(doc)
    }

    /// 在锁内合并同一次业务变更，与版本标记一起提交。
    fn save(&self, kind: Document, changes: Map<String, Value>) -> Result<()> {
        let _guard = self.lock_ready()?;
        ensure!(
            changes.keys().all(|k| kind.keys().contains(&k.as_str())),
            "变更包含非业务字段"
        );
        let mut doc = self.current_document(kind)?;
        doc.as_object_mut()
            .context("数据根节点应为对象")?
            .extend(changes);
        validate::document(kind, &doc)?;
        match kind {
            Document::Connections => {
                validate::proxy_references(&doc, &self.current_document(Document::Proxies)?)?
            }
            Document::Proxies => {
                validate::proxy_references(&self.current_document(Document::Connections)?, &doc)?
            }
            _ => {}
        }
        PreparedWrite::stage(&self.directory.join(kind.filename()), &doc)?.commit()
    }
}

/// 复制配置或尚未完成的旧保存操作可能留下失效标记，启动时用同一份密码快照核对。
fn reconcile_password_flags(
    kind: Document,
    records: &mut [Value],
    vault: &vault::VaultData,
) -> Result<bool> {
    let mut changed = false;
    for record in records {
        for &(flag, category) in kind.credential_flags() {
            if record[flag] != true {
                continue;
            }
            let account =
                credential_account(category, record["id"].as_str().context("缺少凭据所属标识")?)?;
            if !vault.entries.contains_key(&account) {
                record[flag] = false.into();
                changed = true;
            }
        }
    }
    Ok(changed)
}

/// 已运行的应用发现其他版本的数据时，交给下次启动重新评估。
pub(crate) fn require_current(doc: &Value, current: &str) -> Result<()> {
    ensure!(
        doc["appVersion"].as_str() == Some(current),
        "数据的软件版本与当前程序不同，请重启并检查软件版本"
    );
    Ok(())
}

/// 软件启动和普通持久化操作只接受主窗口请求。
fn main_window(window: &WebviewWindow) -> Result<(), String> {
    if window.label() != "main" {
        return Err("请在主窗口访问本地数据".into());
    }
    Ok(())
}

/// 后台执行同步文件操作，避免凭据库等待或磁盘等待阻塞界面线程。
async fn run<T: Send + 'static>(
    work: impl FnOnce() -> Result<T> + Send + 'static,
) -> Result<T, String> {
    spawn_blocking(work)
        .await
        .map_err(|_| "本地数据任务中断".to_string())?
        .map_err(|e| format!("{e:#}"))
}

/// 启动主界面前执行一次完整的迁移链。
#[tauri::command]
pub async fn persistence_prepare(window: WebviewWindow, app: AppHandle) -> Result<(), String> {
    main_window(&window)?;
    run(move || {
        let releases: Vec<Release> =
            serde_json::from_str(REGISTRY).context("迁移登记表配置错误")?;
        let storage = app.state::<Persistence>();
        storage.prepare(&releases, &SystemKeyring::default())?;
        app.manage(CredentialManager::new(Vault::new(
            &storage.directory,
            &storage.current,
        )));
        app.manage(HostKeyStore::with_version(
            storage.directory.join(Document::KnownHosts.filename()),
            storage.current.clone(),
        ));
        Ok(())
    })
    .await
}

/// 读取当前格式的业务快照。
#[tauri::command]
pub async fn persistence_load(
    window: WebviewWindow,
    app: AppHandle,
    document: Document,
) -> Result<Value, String> {
    main_window(&window)?;
    run(move || {
        app.state::<Persistence>()
            .load(document)
            .with_context(|| document.filename())
    })
    .await
}

/// 保存固定文档中的业务字段。
#[tauri::command]
pub async fn persistence_save(
    window: WebviewWindow,
    app: AppHandle,
    document: Document,
    changes: Map<String, Value>,
) -> Result<(), String> {
    main_window(&window)?;
    run(move || {
        app.state::<Persistence>()
            .save(document, changes)
            .with_context(|| document.filename())
    })
    .await
}
