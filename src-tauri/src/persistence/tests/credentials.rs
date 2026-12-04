//! 覆盖旧系统条目的所有权、本地密文损坏以及每次连接时的凭据读取。

use std::fs;

use anyhow::Result;
use serde_json::json;

use super::{first_connection, steps, OldStore, Profile};
use crate::credentials::{
    CredentialCopy, CredentialKey, CredentialKind, CredentialManager, CredentialMatch,
    CredentialWrite,
};
use crate::persistence::{Document, Vault};
use crate::ssh::types::{AuthType, ConnectionConfig};

/// 读取失败和副本冲突都不允许删除旧值，纯明文旧版不依赖系统服务。
#[test]
fn differing_copies_abort_before_creating_the_vault() {
    let profile = Profile::new();
    let mut conn = first_connection();
    conn["hasPassword"] = true.into();
    let original = json!({"connections":[conn]});
    profile.put("connections.json", &original);
    let system = OldStore::default();
    system.put("v1:connection-password:c", "单独修改过的密码");
    let error = profile
        .app("1.0.0")
        .prepare(&steps(&["1.0.0"]), &system)
        .unwrap_err();
    assert!(!error.to_string().contains("单独修改过的密码"));
    assert_eq!(profile.get("connections.json"), original);
    assert_eq!(system.entries.borrow().len(), 1);
    assert!(!profile.0.join("credentials").exists());
}

/// 无法删除时照常使用本地密码，再次启动只处理原服务中仍然相同的条目。
#[test]
fn cleanup_retries_exact_migrated_values_only() -> Result<()> {
    let profile = Profile::new();
    let mut conn = first_connection();
    conn["hasPassword"] = true.into();
    conn["password"] = "".into();
    conn["hasPassphrase"] = true.into();
    profile.put("connections.json", &json!({"connections":[conn]}));
    let system = OldStore::default();
    system.put("v1:connection-password:c", "旧密码");
    system.put("v1:connection-passphrase:c", "旧口令");
    system.put("v1:connection-password:另一个配置", "独立条目");
    system.refuse_cleanup.set(true);
    let registry = steps(&["1.0.0"]);
    profile.app("1.0.0").prepare(&registry, &system)?;
    let vault = Vault::new(&profile.0, "1.0.0");
    let mut data = vault.read()?;
    assert_eq!(data.pending_cleanup.len(), 2);
    assert_eq!(data.entries["v1:connection-password:c"], "旧密码");
    assert_eq!(
        profile.get("connections.json")["connections"][0]["hasPassword"],
        true
    );
    data.entries
        .insert("v1:connection-password:c".into(), "新版中修改的密码".into());
    vault.save(&data)?;
    system.put("v1:connection-passphrase:c", "旧条目已被修改");
    system.refuse_cleanup.set(false);
    profile.app("1.0.0").prepare(&registry, &system)?;
    let data = vault.read()?;
    assert!(data.pending_cleanup.is_empty());
    assert_eq!(data.entries["v1:connection-password:c"], "新版中修改的密码");
    assert!(!data
        .entries
        .contains_key("v1:connection-password:另一个配置"));
    assert_eq!(
        system.entries.borrow().len(),
        if cfg!(windows) { 1 } else { 2 }
    );
    assert_eq!(
        system.entries.borrow()["v1:connection-passphrase:c"],
        "旧条目已被修改"
    );
    profile.app("1.0.0").prepare(&registry, &())?;
    Ok(())
}

/// 已经升级过的同版本密码库也会补做清理，旧账户不进入重新导入的连接。
#[cfg(windows)]
#[test]
fn sweeps_orphans_in_existing_v1_profile() -> Result<()> {
    let profile = Profile::new();
    profile.put(
        "connections.json",
        &json!({"connections":[first_connection()]}),
    );
    let steps = steps(&["1.0.0"]);
    profile.app("1.0.0").prepare(&steps, &())?;
    let vault = Vault::new(&profile.0, "1.0.0");
    let mut previous = vault.read()?;
    previous.windows_cleanup_complete = false;
    vault.save(&previous)?;
    let system = OldStore::default();
    system.put("v1:connection-password:旧标识", "旧值");
    profile.app("1.0.0").prepare(&steps, &system)?;
    assert!(system.entries.borrow().is_empty());
    let saved = vault.read()?;
    assert!(saved.windows_cleanup_complete);
    assert_eq!(saved.entries, previous.entries);
    Ok(())
}

/// 启动准备只清除失效标记，保留可用密码和未关联的独立条目。
#[test]
fn reconciles_flags_before_loading_stores() -> Result<()> {
    let profile = Profile::new();
    let mut conn = first_connection();
    conn["hasPassphrase"] = true.into();
    profile.put("connections.json", &json!({"connections":[conn]}));
    profile.put("proxies.json", &json!({"proxies":[{"id":"p","name":"代理","proxyType":"http","host":"proxy.invalid","port":8080,"hasPassword":true}]}));
    let registry = steps(&["1.0.0"]);
    let app = profile.app("1.0.0");
    app.prepare(&registry, &OldStore::default())?;
    let record = &app.load(Document::Connections)?["connections"][0];
    assert_eq!(record["hasPassword"], true);
    assert_eq!(record["hasPassphrase"], false);
    assert_eq!(
        app.load(Document::Proxies)?["proxies"][0]["hasPassword"],
        false
    );
    let vault = Vault::new(&profile.0, "1.0.0");
    let mut data = vault.read()?;
    data.entries.remove("v1:connection-password:c");
    data.entries
        .insert("v1:proxy-password:p".into(), "独立条目".into());
    vault.save(&data)?;
    profile.app("1.0.0").prepare(&registry, &())?;
    assert_eq!(
        profile.get("connections.json")["connections"][0]["hasPassword"],
        false
    );
    assert_eq!(
        profile.get("proxies.json")["proxies"][0]["hasPassword"],
        false
    );
    Ok(())
}

/// 复制、编辑、导出读取、代理匹配和按保存标识建连均使用加密文件。
#[tokio::test]
async fn normal_operations_use_the_persisted_snapshot() -> Result<()> {
    let profile = Profile::new();
    let app = profile.app("1.0.0");
    profile.put(
        "connections.json",
        &json!({"connections":[first_connection()]}),
    );
    app.prepare(&steps(&["1.0.0"]), &())?;
    let manager = CredentialManager::new(Vault::new(&profile.0, "1.0.0"));
    let login = CredentialKey {
        kind: CredentialKind::ConnectionPassword,
        id: "c".into(),
    };
    let proxy = CredentialKey {
        kind: CredentialKind::ProxyPassword,
        id: "p".into(),
    };
    let phrase = CredentialKey {
        kind: CredentialKind::ConnectionPassphrase,
        id: "c".into(),
    };
    let write = |key: &CredentialKey, value: &str| CredentialWrite {
        kind: key.kind,
        id: key.id.clone(),
        value: value.into(),
    };
    tokio::try_join!(
        manager.set_many(vec![write(&proxy, "共享代理密码")]),
        manager.set_many(vec![write(&phrase, "本地私钥口令")])
    )?;
    assert!(manager
        .set_many(vec![
            write(&login, "应当撤销"),
            CredentialWrite {
                kind: login.kind,
                id: " ".into(),
                value: "失败值".into()
            }
        ])
        .await
        .is_err());
    assert_eq!(
        manager
            .get_many(vec![phrase.clone(), proxy.clone()])
            .await?,
        [Some("本地私钥口令".into()), Some("共享代理密码".into())]
    );
    let candidate = |value: &str| CredentialMatch {
        kind: proxy.kind,
        id: proxy.id.clone(),
        value: value.into(),
    };
    assert_eq!(
        manager
            .match_many(vec![candidate("其他值"), candidate("共享代理密码")])
            .await?,
        [false, true]
    );
    manager
        .copy_many(vec![CredentialCopy {
            kind: login.kind,
            source_id: "c".into(),
            target_id: "copy".into(),
        }])
        .await?;
    assert_eq!(
        manager.get_optional(login.kind, "copy").await?.as_deref(),
        Some("虚构登录密码")
    );
    let mut config: ConnectionConfig =
        serde_json::from_value(app.load(Document::Connections)?["connections"][0].clone())?;
    config.id = "本次会话标识".into();
    config.proxy = Some(serde_json::from_value(
        json!({"id":"p","name":"代理","host":"localhost","port":8080,"proxyType":"http","hasPassword":true,"password":"过期输入"}),
    )?);
    config.password = Some("过期输入".into());
    manager
        .inject_connection_credentials(&mut config, login.id.clone(), Some(proxy.id.clone()))
        .await?;
    assert_eq!(config.password.as_deref(), Some("虚构登录密码"));
    assert_eq!(
        config.proxy.as_ref().unwrap().password.as_deref(),
        Some("共享代理密码")
    );
    config.auth_type = AuthType::PrivateKey;
    config.has_passphrase = true;
    manager
        .inject_connection_credentials(&mut config, login.id.clone(), Some(proxy.id.clone()))
        .await?;
    assert_eq!(config.passphrase.as_deref(), Some("本地私钥口令"));
    assert!(config.password.is_none());
    config.has_passphrase = false;
    manager
        .inject_connection_credentials(&mut config, login.id.clone(), Some(proxy.id.clone()))
        .await?;
    assert!(config.passphrase.is_none());
    config.proxy = None;
    let empty_profile = Profile::new();
    let empty = CredentialManager::new(Vault::new(&empty_profile.0, "1.0.0"));
    empty
        .inject_connection_credentials(&mut config, login.id.clone(), None)
        .await?;
    assert!(empty.get_many(Vec::new()).await?.is_empty());
    manager
        .delete_many(vec![login.clone(), proxy.clone()])
        .await?;
    let reopened = CredentialManager::new(Vault::new(&profile.0, "1.0.0"));
    assert_eq!(
        reopened.get_many(vec![login, proxy, phrase]).await?,
        [None, None, Some("本地私钥口令".into())]
    );
    Ok(())
}

/// 损坏、缺失、配错密钥或版本被篡改时，保留原配置供恢复。
#[test]
fn rejects_damaged_or_incomplete_vaults() -> Result<()> {
    let profile = Profile::new();
    profile.put(
        "connections.json",
        &json!({"connections":[first_connection()]}),
    );
    let registry = steps(&["1.0.0"]);
    profile.app("1.0.0").prepare(&registry, &())?;
    let doc = profile.get("credentials/vault.json");
    let key = profile.0.join("credentials/vault.key");
    let original_key = fs::read(&key)?;
    let metadata = profile.get("connections.json");
    assert!(!doc.to_string().contains("虚构登录密码"));
    let other = Profile::new();
    other.app("1.0.0").prepare(&registry, &())?;
    let other_key = fs::read(other.0.join("credentials/vault.key"))?;
    assert_ne!(original_key, other_key);
    fs::remove_file(&key)?;
    assert!(profile.app("1.0.0").prepare(&registry, &()).is_err());
    assert!(!key.exists());
    fs::write(&key, other_key)?;
    assert!(profile.app("1.0.0").prepare(&registry, &()).is_err());
    assert_eq!(profile.get("credentials/vault.json"), doc);
    fs::write(&key, original_key)?;
    let mut damaged = doc.clone();
    damaged["ciphertext"] = "AA==".into();
    profile.put("credentials/vault.json", &damaged);
    assert!(profile.app("1.0.0").prepare(&registry, &()).is_err());
    damaged = doc.clone();
    damaged["appVersion"] = "1.0.1".into();
    profile.put("credentials/vault.json", &damaged);
    assert!(profile
        .app("1.0.1")
        .prepare(&steps(&["1.0.0", "1.0.1"]), &())
        .is_err());
    profile.put("credentials/vault.json", &doc);
    let directory = profile.0.join("credentials");
    let backup = profile.0.join("备份");
    fs::rename(&directory, &backup)?;
    assert!(profile
        .app("1.0.0")
        .prepare(&registry, &OldStore::default())
        .is_err());
    assert!(!directory.exists());
    assert_eq!(profile.get("connections.json"), metadata);
    fs::rename(backup, directory)?;
    profile.app("1.0.0").prepare(&registry, &())?;
    Ok(())
}

/// 在真实桌面凭据库中仅使用本用例随机生成的测试标识，验证升级后的日常保存。
#[cfg(any(windows, target_os = "macos", target_os = "linux"))]
#[tokio::test]
#[ignore = "需要已解锁的桌面凭据库"]
async fn migrates_one_native_desktop_entry() -> Result<()> {
    use crate::persistence::legacy_credentials::SystemKeyring;
    use keyring::{Entry, Error};
    use uuid::Uuid;

    struct TestEntries(Vec<Entry>);
    impl Drop for TestEntries {
        /// 即使用例中途失败也只收回本次创建的测试条目。
        fn drop(&mut self) {
            for entry in &self.0 {
                let _ = entry.delete_credential();
            }
        }
    }
    let profile = Profile::new();
    let id = format!("migration-test-{}", Uuid::new_v4());
    let account = format!("v1:connection-password:{id}");
    let service = format!("site.hanzhe.zt-shell.test-{}", Uuid::new_v4());
    let entry = Entry::new(&service, &account)?;
    assert!(matches!(entry.get_password(), Err(Error::NoEntry)));
    entry.set_password("桌面测试值")?;
    let foreign_service = format!("other-service-{}", Uuid::new_v4());
    let foreign_same_account = Entry::new(&foreign_service, &account)?;
    foreign_same_account.set_password("其他服务值")?;
    let same_service_other_account =
        Entry::new(&service, &format!("v1:connection-password:other-{id}"))?;
    same_service_other_account.set_password("其他账户值")?;
    let entries = TestEntries(vec![
        entry,
        foreign_same_account,
        same_service_other_account,
    ]);
    let mut old = first_connection();
    old.as_object_mut().unwrap().remove("password");
    old["id"] = id.clone().into();
    old["hasPassword"] = true.into();
    profile.put("connections.json", &json!({"connections":[old]}));
    profile
        .app("1.0.0")
        .prepare(&steps(&["1.0.0"]), &SystemKeyring(&service))?;
    assert!(matches!(entries.0[0].get_password(), Err(Error::NoEntry)));
    assert_eq!(entries.0[1].get_password()?, "其他服务值");
    #[cfg(windows)]
    assert!(matches!(entries.0[2].get_password(), Err(Error::NoEntry)));
    #[cfg(not(windows))]
    assert_eq!(entries.0[2].get_password()?, "其他账户值");
    let manager = CredentialManager::new(Vault::new(&profile.0, "1.0.0"));
    let kind = CredentialKind::ConnectionPassword;
    assert_eq!(
        manager.get_optional(kind, &id).await?.as_deref(),
        Some("桌面测试值")
    );
    manager
        .set_many(vec![CredentialWrite {
            kind,
            id,
            value: "仅用于本地测试".into(),
        }])
        .await?;
    assert!(matches!(entries.0[0].get_password(), Err(Error::NoEntry)));
    Ok(())
}
