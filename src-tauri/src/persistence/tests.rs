//! 使用临时目录、合成历史记录和替身凭据库验证实际升级入口。

mod agent;
mod credentials;

use std::{
    cell::{Cell, RefCell},
    collections::BTreeMap,
    fs, thread,
};

use anyhow::{bail, Result};
use serde_json::{json, Value};
use uuid::Uuid;

use super::{
    chain,
    chain::{Migration, Release},
    disk,
    legacy_credentials::LegacyKeyring,
    Document, Persistence, Vault, REGISTRY,
};

/// 空存储替身要求迁移后的日常启动完全绕过系统密码读写。
impl LegacyKeyring for () {
    fn read(&self, _: &str) -> Result<Option<String>> {
        panic!("意外读取系统凭据")
    }
    fn owned_accounts(&self) -> Result<Vec<String>> {
        Ok(Vec::new())
    }
    fn remove(&self, _: &str) -> Result<()> {
        panic!("意外删除系统凭据")
    }
}

/// 允许独立模拟系统读取失败、删除失败及两次提交之间的磁盘故障。
#[derive(Default)]
struct OldStore<'a> {
    entries: RefCell<BTreeMap<String, String>>,
    before_read: Option<Box<dyn Fn() -> Result<()> + 'a>>,
    refuse_cleanup: Cell<bool>,
}

impl OldStore<'_> {
    /// 写入本测试拥有的旧条目。
    fn put(&self, account: &str, value: &str) {
        self.entries
            .borrow_mut()
            .insert(account.into(), value.into());
    }
}

impl LegacyKeyring for OldStore<'_> {
    fn read(&self, account: &str) -> Result<Option<String>> {
        if let Some(hook) = &self.before_read {
            hook()?;
        }
        Ok(self.entries.borrow().get(account).cloned())
    }
    fn owned_accounts(&self) -> Result<Vec<String>> {
        Ok(self.entries.borrow().keys().cloned().collect())
    }

    fn remove(&self, account: &str) -> Result<()> {
        if self.refuse_cleanup.get() {
            bail!("模拟系统拒绝删除");
        }
        self.entries.borrow_mut().remove(account);
        Ok(())
    }
}

impl Persistence {
    /// SSH 集成测试通过与主窗口相同的迁移入口读取隔离的旧明文配置。
    pub(crate) fn prepare_without_system_for_test(&self) -> Result<()> {
        self.prepare(&serde_json::from_str::<Vec<Release>>(REGISTRY)?, &())
    }
}

struct Profile(std::path::PathBuf);

impl Profile {
    /// 每个用例独占一个本地目录。
    fn new() -> Self {
        let dir = std::env::temp_dir().join(format!("ztshell-migration-{}", Uuid::new_v4()));
        fs::create_dir(&dir).unwrap();
        Self(dir)
    }

    /// 创建与应用启动相同的持久化实例。
    fn app(&self, version: &str) -> Persistence {
        Persistence::new(self.0.clone(), version.into(), "测试下载目录".into())
    }

    /// 模拟旧软件、恢复备份或手工写入的文件。
    fn put(&self, file: &str, data: &Value) {
        fs::write(self.0.join(file), data.to_string()).unwrap();
    }

    /// 读取真实磁盘内容，避免只验证内存快照。
    fn get(&self, file: &str) -> Value {
        disk::read(&self.0.join(file)).unwrap().unwrap()
    }
}

impl Drop for Profile {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

/// 构造连续的真实发布节点，可以跳过从未发布的版本号。
fn steps(versions: &[&str]) -> Vec<Release> {
    versions
        .iter()
        .enumerate()
        .map(|(index, version)| Release {
            version: (*version).into(),
            migration: if index == 0 {
                Migration::LegacyV0
            } else {
                Migration::Unchanged
            },
        })
        .collect()
}

/// v0.1.1 和 v0.1.2 的连接数组没有分组及系统凭据标记。
fn first_connection() -> Value {
    json!({"id":"c", "name":"测试连接", "host":"host.invalid", "port":22, "username":"tester", "authType":"password", "password":"虚构登录密码"})
}

/// 构建系统的当前版本必须有对应的可执行迁移，不能只修改版本号。
#[test]
fn registered_releases_match_build() {
    let releases: Vec<Release> = serde_json::from_str(REGISTRY).unwrap();
    chain::check_registry(&releases, env!("CARGO_PKG_VERSION")).unwrap();
}

/// 不同标签共享相同的写入路径，按发生变化的标签构造对应的磁盘样本。
#[test]
fn upgrades_tagged_v0_layouts_without_intermediate_installations() {
    for (i, tag) in [
        "0.1.1", "0.1.2", "0.1.3", "0.2.1", "0.2.2", "0.2.3", "0.2.4", "0.2.5", "0.2.6", "0.2.7",
        "0.2.8", "0.2.9", "0.2.10",
    ]
    .iter()
    .enumerate()
    {
        let profile = Profile::new();
        let mut conn = first_connection();
        let mut doc = json!({});
        let mut settings =
            json!({"fontSize":18,"fontFamily":"测试字体","cursorBlink":false,"monitorInterval":8});
        if i >= 2 {
            doc["folders"] = json!([{"id":"f","name":"组","parentId":null,"order":7},{"id":"empty","name":"空组","parentId":"f","order":4}]);
            conn["parentId"] = "f".into();
            conn["order"] = 6.into();
        }
        if i >= 3 {
            conn["proxyId"] = "p".into();
            conn["remark"] = "备注".into();
            conn["tunnels"] = json!([{"id":"t","name":"转发","tunnelType":"local","enabled":true,"localOnly":false,"listenPort":5000,"targetHost":"db.invalid","targetPort":3306}]);
            let mut proxy = json!({"id":"p","name":"代理","proxyType":"http","host":"proxy.invalid","port":8080,"username":"tester"});
            if i < 5 {
                proxy["password"] = "虚构代理密码".into();
            } else {
                proxy["hasPassword"] = true.into();
            }
            profile.put("proxies.json", &json!({"proxies":[proxy]}));
        }
        if i >= 5 {
            conn.as_object_mut().unwrap().remove("password");
            conn["hasPassword"] = true.into();
            conn["hasPassphrase"] = false.into();
            doc["expandedFolderIds"] = json!(["f"]);
            profile.put("known_hosts.json", &json!({"version":1,"hosts":[]}));
        }
        if i >= 8 {
            settings["uiScale"] = json!(1.25);
            settings["editorFontSize"] = 19.into();
            settings["downloadPath"] = "自定义下载目录".into();
        }
        if i >= 9 {
            conn["monitorEnabled"] = false.into();
            conn["sftpEnabled"] = false.into();
        }
        if i >= 10 {
            let mut prefs = json!({"source":"github","useProxy":true,"proxyUrl":"https://proxy.invalid","proxyUsername":"tester","proxyCredentialId":"updater-proxy:测试"});
            if i >= 11 {
                prefs["autoCheck"] = false.into();
            }
            if i == 12 {
                prefs["source"] = "ghfast.top".into();
            }
            profile.put(
                "updater.json",
                &json!({"preferences":prefs,"skippedVersion":"0.2.9"}),
            );
        }
        if i == 12 {
            // v0.2.10 的导入流程会省略空备注以及仅保存在本机的开关。
            let record = conn.as_object_mut().unwrap();
            for key in ["remark", "monitorEnabled", "sftpEnabled"] {
                record.remove(key);
            }
        }
        doc["connections"] = json!([conn]);
        profile.put("connections.json", &doc);
        profile.put("settings.json", &json!({"settings":settings}));
        let system = OldStore::default();
        if i >= 5 {
            system.put("v1:connection-password:c", "虚构登录密码");
            system.put("v1:proxy-password:p", "虚构代理密码");
        }
        if i >= 10 {
            system.put("v1:proxy-password:updater-proxy:测试", "虚构更新密码");
        }
        profile
            .app("1.0.0")
            .prepare(&steps(&["1.0.0"]), &system)
            .unwrap();
        let saved = Vault::new(&profile.0, "1.0.0").read().unwrap();
        assert_eq!(
            saved.entries["v1:connection-password:c"], "虚构登录密码",
            "{tag}"
        );
        assert_eq!(
            saved.entries.len(),
            1 + usize::from(i >= 3) + usize::from(i >= 10),
            "{tag}"
        );
        assert!(system.entries.borrow().is_empty());
        let data = profile.get("connections.json");
        let result = &data["connections"][0];
        assert_eq!(result["id"], "c");
        assert_eq!(result["hasPassword"], true);
        assert!(result.get("password").is_none());
        assert_eq!(result["monitorEnabled"], i < 9 || i == 12);
        assert_eq!(result["sftpEnabled"], i < 9 || i == 12);
        assert_eq!(result["order"], if i < 2 { 0 } else { 6 });
        if i >= 2 {
            assert_eq!(data["folders"], doc["folders"]);
        }
        if i >= 3 {
            assert_eq!(result["tunnels"], doc["connections"][0]["tunnels"]);
            assert_eq!(result["proxyId"], "p");
            let proxies = profile.get("proxies.json");
            assert!(proxies["proxies"][0].get("password").is_none());
            assert_eq!(proxies["proxies"][0]["hasPassword"], true);
        }
        if i >= 5 {
            assert_eq!(data["expandedFolderIds"], json!(["f"]));
        }
        let prefs = profile.get("settings.json");
        assert_eq!(prefs["settings"]["fontSize"], 18);
        assert_eq!(
            prefs["settings"]["downloadPath"],
            if i < 8 {
                "测试下载目录"
            } else {
                "自定义下载目录"
            }
        );
        if i >= 10 {
            let updater = profile.get("updater.json");
            assert_eq!(updater["skippedVersion"], "0.2.9");
            assert_eq!(updater["preferences"]["autoCheck"], i < 11);
            assert_eq!(
                updater["preferences"]["proxyCredentialId"],
                "updater-proxy:测试"
            );
        }
        for kind in Document::ALL {
            if kind != Document::KnownHosts || i >= 5 {
                assert_eq!(profile.get(kind.filename())["appVersion"], "1.0.0", "{tag}");
            }
        }
    }
}

/// 纯转换按相邻发行版顺序运行，空步骤也有明确位置；当中报错不打完成标记。
#[test]
fn chains_real_and_noop_steps_in_semantic_order() {
    let versions = steps(&["1.0.0", "1.0.9", "1.0.10", "1.2.0"]);
    chain::check_registry(&versions, "1.2.0").unwrap();
    let mut calls = Vec::new();
    let original = json!({"appVersion":"1.0.0","a":5});
    let (doc, changed) = chain::upgrade(original.clone(), &versions, "1.2.0", |release, data| {
        calls.push(release.version.clone());
        match release.version.as_str() {
            "1.0.9" => data["b"] = data["a"].as_u64().unwrap().into(),
            "1.2.0" => data["c"] = (data["b"].as_u64().unwrap() + 1).into(),
            _ => {}
        }
        Ok(())
    })
    .unwrap();
    assert!(changed);
    assert_eq!(calls, ["1.0.9", "1.0.10", "1.2.0"]);
    assert_eq!(doc, json!({"appVersion":"1.2.0", "a":5,"b":5,"c":6}));
    assert!(chain::upgrade(original, &versions, "1.2.0", |step, _| {
        if step.version == "1.0.10" {
            bail!("模拟步骤失败")
        } else {
            Ok(())
        }
    })
    .is_err());
    assert!(chain::check_registry(&steps(&["1.0.0", "1.0.10", "1.0.9"]), "1.0.9").is_err());
}

/// 新安装、手动覆盖和部分文件已升级的恢复路径都同步版本；同版不重新格式化文件。
#[test]
fn upgrades_each_document_even_when_only_the_app_version_changes() {
    let profile = Profile::new();
    let baseline = ["1.0.0"];
    profile
        .app("1.0.0")
        .prepare(&steps(&baseline), &())
        .unwrap();
    let path = profile.0.join("updater.json");
    let untouched = br#"{ "appVersion": "1.0.0", "skippedVersion": "0.2.8" }"#;
    fs::write(&path, untouched).unwrap();
    profile
        .app("1.0.0")
        .prepare(&steps(&baseline), &())
        .unwrap();
    assert_eq!(fs::read(&path).unwrap(), untouched);
    profile.put(
        "known_hosts.json",
        &json!({"version":1, "hosts":[], "appVersion":"1.0.0"}),
    );
    profile.put(
        "settings.json",
        &json!({"transferPathColumns":{"localPath":false,"remotePath":true}, "appVersion":"1.0.9"}),
    );
    let app = profile.app("1.0.10");
    app.prepare(&steps(&["1.0.0", "1.0.9", "1.0.10"]), &())
        .unwrap();
    for kind in Document::ALL {
        assert_eq!(profile.get(kind.filename())["appVersion"], "1.0.10");
    }
    assert_eq!(
        app.load(Document::Updater).unwrap(),
        json!({"skippedVersion":"0.2.8"})
    );
    assert_eq!(profile.get("known_hosts.json")["version"], 1);
    assert_eq!(
        profile.get("credentials/vault.json")["appVersion"],
        "1.0.10"
    );
    assert_eq!(
        profile.get("settings.json")["transferPathColumns"]["localPath"],
        false
    );
}

/// 任一文件损坏、来自未来或无法识别时，所有输入保持原字节且业务写入被阻止。
#[test]
fn refuses_invalid_inputs_before_any_side_effects() {
    let profile = Profile::new();
    let source = json!({"connections":[first_connection()]}).to_string();
    fs::write(profile.0.join("connections.json"), &source).unwrap();
    let app = profile.app("1.0.0");
    for invalid in [
        "{",
        "null",
        "[]",
        r#"{"unexpected":true}"#,
        r#"{"preferences":{}}"#,
        r#"{"appVersion":null}"#,
        r#"{"appVersion":100}"#,
        r#"{"appVersion":"v1.0"}"#,
        r#"{"appVersion":"0.2.10"}"#,
        r#"{"appVersion":"1.0.1"}"#,
    ] {
        fs::write(profile.0.join("updater.json"), invalid).unwrap();
        assert!(app.prepare(&steps(&["1.0.0"]), &()).is_err());
        assert!(app.load(Document::Connections).is_err());
        assert!(app.save(Document::Updater, Default::default()).is_err());
        assert_eq!(
            fs::read(profile.0.join("connections.json")).unwrap(),
            source.as_bytes()
        );
        assert_eq!(
            fs::read(profile.0.join("updater.json")).unwrap(),
            invalid.as_bytes()
        );
        assert_eq!(fs::read_dir(&profile.0).unwrap().count(), 2);
    }
}

/// 凭据提交失败后旧文件仍可完整读取，下一次从原文件生成相同的计划。
#[test]
fn retries_failed_credential_import_without_losing_secrets() {
    let profile = Profile::new();
    let mut record = first_connection();
    record["hasPassphrase"] = true.into();
    profile.put("connections.json", &json!({"connections":[record]}));
    let path = profile.0.join("connections.json");
    let original = fs::read(&path).unwrap();
    let app = profile.app("1.0.0");
    let registry = steps(&["1.0.0"]);
    let system = OldStore {
        before_read: Some(Box::new(|| bail!("模拟凭据库锁定"))),
        ..Default::default()
    };
    assert!(app.prepare(&registry, &system).is_err());
    assert_eq!(fs::read(&path).unwrap(), original);
    assert_eq!(fs::read_dir(&profile.0).unwrap().count(), 1);
    let system = OldStore::default();
    system.put("v1:connection-passphrase:c", "虚构私钥口令");
    app.prepare(&registry, &system).unwrap();
    let saved = Vault::new(&profile.0, "1.0.0").read().unwrap();
    assert_eq!(saved.entries["v1:connection-passphrase:c"], "虚构私钥口令");
    assert_eq!(saved.entries["v1:connection-password:c"], "虚构登录密码");
    let result = app.load(Document::Connections).unwrap();
    let conn = &result["connections"][0];
    assert_eq!(conn["hasPassphrase"], true);
    assert!(conn.get("password").is_none() && conn.get("passphrase").is_none());
}

/// 模拟最后一个文件替换失败；已提交的文件不重复搬运凭据，剩余文件可以安全重试。
#[test]
fn resumes_after_a_partial_file_commit() {
    let profile = Profile::new();
    let mut conn = first_connection();
    conn["hasPassword"] = true.into();
    profile.put("connections.json", &json!({"connections":[conn]}));
    let updater = br#"{ "skippedVersion" : "0.2.10" }"#;
    let path = profile.0.join("updater.json");
    fs::write(&path, updater).unwrap();
    let app = profile.app("1.0.0");
    let registry = steps(&["1.0.0"]);
    let system = OldStore {
        before_read: Some(Box::new(|| {
            // 在全部文档通过校验后让更新文件的原子替换失败。
            fs::rename(&path, profile.0.join("updater.backup"))?;
            fs::create_dir(&path)?;
            Ok(())
        })),
        ..Default::default()
    };
    system.put("v1:connection-password:c", "虚构登录密码");
    let result = app.prepare(&registry, &system);
    assert_eq!(system.entries.borrow().len(), 1);
    assert!(result.is_err());
    assert!(app.load(Document::Connections).is_err());
    assert_eq!(profile.get("connections.json")["appVersion"], "1.0.0");
    fs::remove_dir(&path).unwrap();
    fs::rename(profile.0.join("updater.backup"), &path).unwrap();
    assert_eq!(fs::read(&path).unwrap(), updater);
    let system = OldStore {
        before_read: None,
        ..system
    };
    app.prepare(&registry, &system).unwrap();
    assert!(system.entries.borrow().is_empty());
    assert!(Vault::new(&profile.0, "1.0.0")
        .read()
        .unwrap()
        .pending_cleanup
        .is_empty());
    assert_eq!(profile.get("updater.json")["skippedVersion"], "0.2.10");
    assert_eq!(profile.get("updater.json")["appVersion"], "1.0.0");
}

/// 检查结构损坏和跨文件引用，完整校验前保留原始字节及系统凭据。
#[test]
fn rejects_invalid_trees_and_dangling_proxy_references() {
    let profile = Profile::new();
    let mut conn = first_connection();
    conn["proxyId"] = "missing".into();
    for doc in [
        json!({"connections":[conn]}),
        json!({"connections":[],"folders":["无效"]}),
        json!({"connections":[],"folders":[{"id":"a","parentId":"a","name":"循环"}]}),
        json!({"connections":[first_connection(),first_connection()]}),
    ] {
        profile.put("connections.json", &doc);
        let app = profile.app("1.0.0");
        let err = app.prepare(&steps(&["1.0.0"]), &()).unwrap_err();
        assert!(!format!("{err:#}").contains("虚构登录密码"));
        assert_eq!(
            fs::read_to_string(profile.0.join("connections.json")).unwrap(),
            doc.to_string()
        );
    }
}

/// 读改写以文档为单位串行，前端不能写入版本或主机信任记录。
#[test]
fn serializes_writes_and_rechecks_the_on_disk_version() -> Result<()> {
    let profile = Profile::new();
    let app = profile.app("1.0.0");
    let registry = steps(&["1.0.0"]);
    thread::scope(|scope| {
        for _ in 0..4 {
            scope.spawn(|| app.prepare(&registry, &()).unwrap());
        }
    });
    let prefs = json!({"source":"github","useProxy":false,"autoCheck":false,"proxyUrl":"","proxyUsername":"","proxyCredentialId":null});
    thread::scope(|scope| {
        for patch in [
            json!({"preferences":prefs}),
            json!({"skippedVersion":"1.0.1"}),
        ] {
            let app = &app;
            scope.spawn(move || {
                app.save(Document::Updater, patch.as_object().unwrap().clone())
                    .unwrap()
            });
        }
    });
    let before = profile.get("updater.json");
    assert_eq!(
        before,
        json!({"appVersion":"1.0.0", "preferences":prefs,"skippedVersion":"1.0.1"})
    );
    for patch in [
        json!({"appVersion":"4.0.0"}),
        json!({"skippedVersion":false}),
    ] {
        assert!(app
            .save(Document::Updater, patch.as_object().unwrap().clone())
            .is_err());
        assert_eq!(profile.get("updater.json"), before);
    }
    assert!(app.load(Document::KnownHosts).is_err());
    assert!(app.save(Document::KnownHosts, Default::default()).is_err());
    let future = json!({"appVersion":"2.0.0"});
    profile.put("updater.json", &future);
    assert!(app.save(Document::Updater, Default::default()).is_err());
    assert_eq!(profile.get("updater.json"), future);
    Ok(())
}

/// 先解除引用再删除代理，每个成功的业务提交都可被下次启动读取。
#[test]
fn saves_referenced_documents_in_dependency_order() {
    let profile = Profile::new();
    let mut conn = first_connection();
    conn["proxyId"] = "p".into();
    profile.put("connections.json", &json!({"connections":[conn]}));
    profile.put("proxies.json", &json!({"proxies":[{"id":"p","name":"代理","host":"proxy.invalid","port":1080,"proxyType":"socks5"}]}));
    let app = profile.app("1.0.0");
    app.prepare(&steps(&["1.0.0"]), &()).unwrap();
    let deletion = json!({"proxies":[]}).as_object().unwrap().clone();
    assert!(app.save(Document::Proxies, deletion.clone()).is_err());
    assert_eq!(profile.get("proxies.json")["proxies"][0]["id"], "p");
    let mut connections = app.load(Document::Connections).unwrap();
    connections["connections"][0]["proxyId"] = Value::Null;
    app.save(
        Document::Connections,
        connections.as_object().unwrap().clone(),
    )
    .unwrap();
    app.save(Document::Proxies, deletion).unwrap();
    profile
        .app("1.0.0")
        .prepare(&steps(&["1.0.0"]), &())
        .unwrap();
}

/// 恢复 v0 中断写入的主机信任文件，不把损坏的恢复记录当作首次连接。
#[test]
fn recovers_known_hosts_before_opening_the_workspace() {
    let profile = Profile::new();
    let temp = profile.0.join("known_hosts.json.tmp");
    fs::write(&temp, "{}").unwrap();
    let app = profile.app("1.0.0");
    assert!(app.prepare(&steps(&["1.0.0"]), &()).is_err());
    assert!(!profile.0.join("known_hosts.json").exists());
    let hosts = json!([{"host":"host.invalid","port":22,"algorithm":"ssh-ed25519","fingerprint":"测试指纹","publicKey":"测试公钥"}]);
    profile.put("known_hosts.json.tmp", &json!({"version":1,"hosts":hosts}));
    app.prepare(&steps(&["1.0.0"]), &()).unwrap();
    assert_eq!(
        profile.get("known_hosts.json"),
        json!({"appVersion":"1.0.0","version":1,"hosts":hosts})
    );
    assert!(!temp.exists());
}
