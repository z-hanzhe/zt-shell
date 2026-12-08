//! Agent 的当前磁盘契约。提供商文件只接受非秘密元数据，对话按创建时的连接归档。

use std::collections::HashSet;

use anyhow::{ensure, Context, Result};
use reqwest::Url;
use serde::Deserialize;
use serde_json::Value;
use uuid::Uuid;

use crate::ai::{endpoint, Capability, Protocol, Thinking, ToolNote};

/// 读取当前结构中的必需数组。
fn list<'a>(record: &'a Value, key: &str) -> Result<&'a Vec<Value>> {
    record[key]
        .as_array()
        .with_context(|| format!("Agent 字段 {key} 应为列表"))
}

/// 读取必填的非空文本。
fn text<'a>(record: &'a Value, key: &str) -> Result<&'a str> {
    record[key]
        .as_str()
        .filter(|v| !v.trim().is_empty())
        .with_context(|| format!("Agent 字段 {key} 为空或格式错误"))
}

/// 配置行只保存列出的元数据，密码框等临时字段不能进入 JSON。
fn fields(record: &Value, allowed: &[&str]) -> Result<()> {
    ensure!(
        record
            .as_object()
            .is_some_and(|obj| obj.keys().all(|key| allowed.contains(&key.as_str()))),
        "Agent 记录包含未声明的字段"
    );
    Ok(())
}

/// 模型与预设使用同一种上下文预算和思考级别。
fn profile(item: &Value) -> Result<()> {
    text(item, "name")?;
    ensure!(
        item["contextLimit"]
            .as_u64()
            .is_some_and(|n| (1024..=4_000_000).contains(&n)),
        "模型上下文上限无效"
    );
    for level in list(item, "thinkingLevels")? {
        Thinking::deserialize(level)
            .ok()
            .context("模型思考级别无效")?;
    }
    Ok(())
}

/// 聊天与默认设置共享授权契约，缺失授权不能静默恢复为默认值。
fn permissions(item: &Value) -> Result<()> {
    ensure!(item["autoApprove"].is_boolean(), "对话设置格式错误");
    for cap in list(item, "capabilities")? {
        Capability::deserialize(cap)
            .ok()
            .context("Agent 能力无效")?;
    }
    Ok(())
}

/// 校验提供商、密钥引用、模型路由和整组可选偏好。
pub(super) fn config(doc: &Value) -> Result<HashSet<Uuid>> {
    let mut providers = HashSet::new();
    let mut refs = HashSet::new();
    for item in list(doc, "providers")? {
        fields(item, &["id", "name", "baseUrl", "keys", "models"])?;
        ensure!(providers.insert(text(item, "id")?), "提供商标识重复");
        text(item, "name")?;
        endpoint(text(item, "baseUrl")?).map_err(anyhow::Error::msg)?;
        let mut keys = HashSet::new();
        for key in list(item, "keys")? {
            fields(key, &["id", "name", "protocol", "suffix", "keyRef"])?;
            ensure!(keys.insert(text(key, "id")?), "KEY 标识重复");
            text(key, "name")?;
            Protocol::deserialize(&key["protocol"])
                .ok()
                .context("KEY 协议无效")?;
            let suffix = key["suffix"].as_str().context("KEY 路径格式错误")?.trim();
            ensure!(
                !suffix.starts_with("//") && !suffix.contains('\\') && Url::parse(suffix).is_err(),
                "KEY 后缀须为相对路径"
            );
            let reference = key.get("keyRef").context("缺少 KEY 凭据引用")?;
            if !reference.is_null() {
                let id = Uuid::parse_str(text(key, "keyRef")?)
                    .ok()
                    .context("AI 密钥引用无效")?;
                ensure!(refs.insert(id), "AI 密钥引用重复");
            }
        }
        let mut models = HashSet::new();
        for model in list(item, "models")? {
            fields(
                model,
                &[
                    "id",
                    "name",
                    "modelId",
                    "keyId",
                    "contextLimit",
                    "thinkingLevels",
                ],
            )?;
            ensure!(
                models.insert(text(model, "id")?) && keys.contains(text(model, "keyId")?),
                "模型标识重复或关联的 KEY 不存在"
            );
            ensure!(text(model, "modelId")?.len() <= 256, "模型 ID 过长");
            profile(model)?;
        }
        ensure!(!models.is_empty(), "提供商需要至少一个模型");
    }
    ensure!(doc["selection"].is_string(), "模型选择无效");
    for level in doc["thinkingSelections"]
        .as_object()
        .context("思考级别选择无效")?
        .values()
    {
        Thinking::deserialize(level)
            .ok()
            .context("思考级别选择无效")?;
    }
    if let Some(settings) = doc.get("agentSettings") {
        fields(
            settings,
            &["prompt", "capabilities", "autoApprove", "presets"],
        )?;
        ensure!(
            text(settings, "prompt")?.encode_utf16().count() <= 16_000,
            "内置提示词过长"
        );
        permissions(settings)?;
        let mut ids = HashSet::new();
        let mut names = HashSet::new();
        for preset in list(settings, "presets")? {
            fields(preset, &["id", "name", "contextLimit", "thinkingLevels"])?;
            ensure!(
                ids.insert(text(preset, "id")?) && names.insert(text(preset, "name")?),
                "模型预设重复"
            );
            profile(preset)?;
        }
    }
    Ok(refs)
}

/// 校验生成状态、每轮接收方和工具记录；摘要游标不能跨过已有轮次。
pub(super) fn history(doc: &Value) -> Result<()> {
    let mut ids = HashSet::new();
    for chat in list(doc, "conversations")? {
        ensure!(ids.insert(text(chat, "id")?), "对话标识重复");
        for key in [
            "scope",
            "connectionId",
            "sessionName",
            "providerName",
            "model",
        ] {
            text(chat, key)?;
        }
        permissions(chat)?;
        ensure!(
            chat["created"].is_u64() && chat.get("tokenAdjustment").is_none_or(Value::is_i64),
            "对话时间或上下文估算无效"
        );
        let turns = list(chat, "turns")?;
        if let Some(summary) = chat.get("summary") {
            ensure!(
                summary["through"]
                    .as_u64()
                    .is_some_and(|n| n <= turns.len() as u64)
                    && summary["text"].is_string(),
                "历史摘要无效"
            );
        }
        for turn in turns {
            for key in ["question", "providerName", "model"] {
                text(turn, key)?;
            }
            ensure!(
                turn["answer"].is_string()
                    && turn["notice"].is_string()
                    && matches!(
                        turn["status"].as_str(),
                        Some("pending" | "complete" | "failed" | "stopped")
                    ),
                "对话轮次格式错误"
            );
            for note in list(turn, "notes")? {
                ToolNote::deserialize(note)
                    .ok()
                    .context("工具记录格式错误")?;
            }
        }
    }
    Ok(())
}
