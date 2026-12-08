//! 无软件版本号的 v0 文档只在此处转换为固定的 1.0.0 格式。

use std::collections::{HashMap, HashSet};

use anyhow::{bail, ensure, Context, Result};
use serde_json::{json, Map, Value};

use super::Document;
use crate::credentials::{CredentialKind, CredentialWrite};

/// 补入后来新增的字段，已有值（包括 false）留给格式校验处理。
fn fill(record: &mut Map<String, Value>, key: &str, value: Value) {
    record.entry(key).or_insert(value);
}

/// 提取旧明文并登记凭据写入，凭据标识和已迁移记录的标记保持稳定。
fn extract_secret(
    record: &mut Map<String, Value>,
    field: &str,
    flag: &str,
    kind: CredentialKind,
    writes: &mut Vec<CredentialWrite>,
) -> Result<()> {
    let Some(value) = record.remove(field) else {
        fill(record, flag, false.into());
        return Ok(());
    };
    let value = value.as_str().context("凭据字段类型错误")?;
    if !value.is_empty() {
        let id = record
            .get("id")
            .and_then(Value::as_str)
            .context("缺少凭据所属标识")?;
        writes.push(CredentialWrite {
            kind,
            id: id.to_owned(),
            value: value.to_owned(),
        });
    }
    // 混合旧数据可能同时有空表单值和真实的已保存标记。
    if value.is_empty() {
        fill(record, flag, false.into());
    } else {
        record.insert(flag.to_owned(), true.into());
    }
    Ok(())
}

/// 保留已有的同级排序，未分配序号的项目依照原文件顺序追加。
fn fill_orders(document: &mut Value) -> Result<()> {
    let mut last = HashMap::<Option<String>, u64>::new();
    for key in ["folders", "connections"] {
        for item in document[key]
            .as_array()
            .context("连接或文件夹列表格式错误")?
        {
            if let Some(order) = item.get("order") {
                let order = order.as_u64().context("项目排序格式错误")?;
                let max = last
                    .entry(item["parentId"].as_str().map(str::to_owned))
                    .or_default();
                *max = (*max).max(order);
            }
        }
    }
    for key in ["folders", "connections"] {
        for item in document[key]
            .as_array_mut()
            .context("连接或文件夹列表格式错误")?
        {
            if item.get("order").is_none() {
                let parent = item["parentId"].as_str().map(str::to_owned);
                let order = match last.get(&parent) {
                    Some(previous) => previous.checked_add(1).context("项目排序超出范围")?,
                    None => 0,
                };
                last.insert(parent, order);
                item["order"] = order.into();
            }
        }
    }
    Ok(())
}

/// 将各个正式 v0 格式归一化，全部转换和校验通过后才提交文件和凭据。
pub(super) fn to_v1(
    kind: Document,
    document: &mut Value,
    downloads: &str,
    writes: &mut Vec<CredentialWrite>,
) -> Result<()> {
    let root = document.as_object_mut().context("数据根节点应为对象")?;
    let v0_keys: &[&str] = match kind {
        Document::Connections => &["connections", "folders", "expandedFolderIds"],
        Document::Proxies => &["proxies"],
        Document::Settings => &["settings", "transferPathColumns"],
        Document::Updater => &["preferences", "skippedVersion"],
        Document::KnownHosts => &["version", "hosts"],
        Document::AgentConfig | Document::AgentHistory => bail!("Agent 文档缺少软件版本号"),
    };
    ensure!(
        root.is_empty() || root.keys().any(|k| v0_keys.contains(&k.as_str())),
        "无法识别无版本号的数据格式"
    );
    match kind {
        Document::Connections => {
            // 有实际内容的历史连接文件总是包含连接数组。
            ensure!(
                root.is_empty() || root.contains_key("connections"),
                "缺少连接列表"
            );
            for key in v0_keys {
                fill(root, key, json!([]));
            }
            for item in root["connections"]
                .as_array_mut()
                .context("连接列表格式错误")?
            {
                let record = item.as_object_mut().context("连接记录格式错误")?;
                extract_secret(
                    record,
                    "password",
                    "hasPassword",
                    CredentialKind::ConnectionPassword,
                    writes,
                )?;
                extract_secret(
                    record,
                    "passphrase",
                    "hasPassphrase",
                    CredentialKind::ConnectionPassphrase,
                    writes,
                )?;
                fill(record, "parentId", Value::Null);
                fill(record, "proxyId", Value::Null);
                fill(record, "tunnels", json!([]));
                fill(record, "remark", "".into());
                fill(record, "monitorEnabled", true.into());
                fill(record, "sftpEnabled", true.into());
            }
            let mut folder_ids = HashSet::new();
            for folder in root["folders"].as_array().context("文件夹列表格式错误")? {
                folder_ids.insert(folder["id"].as_str().context("缺少文件夹标识")?.to_owned());
            }
            let expanded = root["expandedFolderIds"]
                .as_array_mut()
                .context("展开状态格式错误")?;
            ensure!(expanded.iter().all(Value::is_string), "展开记录格式错误");
            // 沿用 v0 的展示语义，已删除的文件夹不会再次展开。
            expanded.retain(|value| value.as_str().is_some_and(|id| folder_ids.contains(id)));
            fill_orders(document)?;
        }
        Document::Proxies => {
            fill(root, "proxies", json!([]));
            for proxy in root["proxies"].as_array_mut().context("代理列表格式错误")? {
                extract_secret(
                    proxy.as_object_mut().context("代理记录格式错误")?,
                    "password",
                    "hasPassword",
                    CredentialKind::ProxyPassword,
                    writes,
                )?;
            }
        }
        Document::Settings => {
            if let Some(value) = root.get_mut("settings") {
                let settings = value.as_object_mut().context("应用设置格式不正确")?;
                fill(settings, "uiScale", 1.into());
                fill(settings, "editorFontSize", 13.into());
                fill(settings, "downloadPath", downloads.into());
                if settings["downloadPath"]
                    .as_str()
                    .is_some_and(|p| p.trim().is_empty())
                {
                    settings.insert("downloadPath".into(), downloads.into());
                }
            }
        }
        Document::Updater => {
            if let Some(value) = root.get_mut("preferences") {
                let prefs = value.as_object_mut().context("更新设置格式不正确")?;
                fill(prefs, "autoCheck", true.into());
                fill(prefs, "proxyUsername", "".into());
                fill(prefs, "proxyCredentialId", Value::Null);
            }
        }
        // 该文件从首个使用它的标签起就有自己的格式号及完整公钥。
        Document::KnownHosts | Document::AgentConfig | Document::AgentHistory => {}
    }
    Ok(())
}
