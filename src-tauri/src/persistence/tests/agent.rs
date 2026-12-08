//! 用真实文档和加密库验证 Agent 的版本边界、凭据隔离及失败时的磁盘状态。

use std::fs;

use anyhow::Result;
use serde_json::{from_value, json, Value};

use super::{steps, Profile};
use crate::credentials::{CredentialKind, CredentialManager};
use crate::persistence::{Document, Vault};

/// 构造只包含当前模型结构及凭据引用的提供商。
fn provider(key_ref: Option<&str>) -> Value {
    json!({
        "id":"provider", "name":"测试网关", "baseUrl":"https://gateway.invalid/team",
        "keys":[{"id":"key", "name":"主密钥", "protocol":"responses", "suffix":"/v1/responses", "keyRef":key_ref}],
        "models":[{"id":"model", "name":"测试模型", "modelId":"m", "keyId":"key", "thinkingLevels":["high"], "contextLimit":32768}]
    })
}

/// 已有安装首次启用 Agent，之后跨版本重启时，归档与加密密钥能一同恢复。
#[tokio::test]
async fn agent_documents_and_vault_follow_the_release_chain() -> Result<()> {
    let profile = Profile::new();
    profile.put(
        "settings.json",
        &json!({"appVersion":"1.0.0","transferPathColumns":{"localPath":true,"remotePath":false}}),
    );
    let app = profile.app("1.0.0");
    app.prepare(&steps(&["1.0.0"]), &())?;
    assert_eq!(
        app.load(Document::AgentHistory)?,
        json!({"conversations":[]})
    );
    assert_eq!(
        app.load(Document::AgentConfig)?,
        json!({"providers":[],"selection":"","thinkingSelections":{}})
    );

    let credentials = CredentialManager::new(Vault::new(&profile.0, "1.0.0"));
    let secret = "test-provider-secret";
    let key = credentials.save_agent_key(secret.into()).await?;
    assert!(credentials
        .get_optional(CredentialKind::ConnectionPassword, &key)
        .await?
        .is_none());
    let providers = json!([provider(Some(&key))]);
    app.save(
        Document::AgentConfig,
        from_value(json!({"providers":providers}))?,
    )?;
    let conversations = json!([{
        "id":"chat", "scope":"[\"provider\",\"responses\",\"https://gateway.invalid/team/v1/responses\",\"m\",\"key\"]",
        "connectionId":"c", "sessionName":"开发机", "providerName":"测试网关", "model":"测试模型",
        "created":1, "capabilities":["readCurrent"], "autoApprove":false,
        "turns":[{"question":"检查负载", "answer":"已采样", "status":"complete", "notice":"", "providerName":"测试网关", "model":"测试模型",
            "notes":[{"step":1,"capability":"readCurrent","target":"开发机","title":"检查负载","status":"success","detail":"已采样"}]}]
    }]);
    app.save(
        Document::AgentHistory,
        from_value(json!({"conversations":conversations}))?,
    )?;
    for file in [
        "agent-config.json",
        "agent-history.json",
        "credentials/vault.json",
    ] {
        assert!(!fs::read_to_string(profile.0.join(file))?.contains(secret));
    }

    let next = profile.app("1.1.0");
    next.prepare(&steps(&["1.0.0", "1.1.0"]), &())?;
    assert_eq!(profile.get("agent-config.json")["appVersion"], "1.1.0");
    assert_eq!(profile.get("agent-history.json")["appVersion"], "1.1.0");
    assert_eq!(next.load(Document::AgentConfig)?["providers"], providers);
    assert_eq!(
        next.load(Document::AgentHistory)?["conversations"],
        conversations
    );
    let reopened = CredentialManager::new(Vault::new(&profile.0, "1.1.0"));
    assert_eq!(reopened.read_agent_key(&key).await?, secret);
    next.save(Document::AgentConfig, from_value(json!({"providers":[]}))?)?;
    reopened.delete_agent_key(&key).await?;
    reopened.delete_agent_key(&key).await?;
    assert!(reopened.read_agent_key(&key).await.is_err());
    Ok(())
}

/// 无效模型、明文 KEY、过时轮次结构和高版本文件均不得覆盖已保存文档。
#[test]
fn invalid_agent_snapshots_are_never_committed() -> Result<()> {
    let profile = Profile::new();
    let app = profile.app("1.0.0");
    app.prepare(&steps(&["1.0.0"]), &())?;
    let before = profile.get("agent-config.json");
    let mut with_secret = provider(None);
    with_secret["keys"][0]["secret"] = "测试明文".into();
    let mut missing_profile = provider(None);
    missing_profile["models"][0]
        .as_object_mut()
        .unwrap()
        .remove("thinkingLevels");
    let mut dangling_model = provider(None);
    dangling_model["models"][0]["keyId"] = "不存在".into();
    for invalid in [
        with_secret,
        missing_profile,
        dangling_model,
        json!({"endpoint":"http://gateway.invalid","models":["m"]}),
    ] {
        assert!(app
            .save(
                Document::AgentConfig,
                from_value(json!({"providers":[invalid]}))?
            )
            .is_err());
        assert_eq!(profile.get("agent-config.json"), before);
    }
    let invalid = json!({"id":"chat","scope":"模型","connectionId":"c","sessionName":"甲","providerName":"提供商","model":"m","created":1,"capabilities":[],"autoApprove":false,
        "turns":[{"question":"问题","answer":"答复","providerName":"提供商","model":"m","notice":"","status":"complete","note":{"detail":"结果"}}]});
    assert!(app
        .save(
            Document::AgentHistory,
            from_value(json!({"conversations":[invalid]}))?
        )
        .is_err());
    assert_eq!(
        app.load(Document::AgentHistory)?,
        json!({"conversations":[]})
    );
    let newer = json!({"appVersion":"2.0.0","conversations":[]});
    profile.put("agent-history.json", &newer);
    assert!(app
        .save(
            Document::AgentHistory,
            from_value(json!({"conversations":[]}))?
        )
        .is_err());
    assert!(profile
        .app("1.0.0")
        .prepare(&steps(&["1.0.0"]), &())
        .is_err());
    assert_eq!(profile.get("agent-history.json"), newer);
    Ok(())
}

/// 仅使用提供商密钥的安装也需要恢复原密码库，不能新建空库覆盖引用。
#[tokio::test]
async fn missing_vault_with_agent_keys_requires_restore() -> Result<()> {
    let profile = Profile::new();
    let app = profile.app("1.0.0");
    let releases = steps(&["1.0.0"]);
    app.prepare(&releases, &())?;
    let credentials = CredentialManager::new(Vault::new(&profile.0, "1.0.0"));
    let key = credentials.save_agent_key("test-secret".into()).await?;
    app.save(
        Document::AgentConfig,
        from_value(json!({"providers":[provider(Some(&key))]}))?,
    )?;
    let before = profile.get("agent-config.json");
    fs::rename(profile.0.join("credentials"), profile.0.join("backup"))?;
    assert!(profile.app("1.0.0").prepare(&releases, &()).is_err());
    assert!(!profile.0.join("credentials").exists());
    assert_eq!(profile.get("agent-config.json"), before);
    fs::rename(profile.0.join("backup"), profile.0.join("credentials"))?;
    profile.app("1.0.0").prepare(&releases, &())?;
    Ok(())
}
