//! 校验当前持久化契约，校验期间保留原 JSON，以便写回时保留额外字段。

use std::collections::{HashMap, HashSet};

use anyhow::{ensure, Context, Result};
use serde::Deserialize;
use serde_json::Value;

use super::{agent, Document};
use crate::ssh::{
    host_keys::validate_known_hosts,
    types::{ConnectionConfig, ProxyConfig},
};
use crate::updater::{parse_proxy, UpdateSource};

/// 读取必需的列表。
fn list<'a>(doc: &'a Value, key: &str) -> Result<&'a Vec<Value>> {
    doc[key]
        .as_array()
        .with_context(|| format!("{key} 应为列表"))
}

/// 读取稳定标识，错误信息只包含字段名。
fn id(record: &Value) -> Result<&str> {
    record["id"]
        .as_str()
        .filter(|text| !text.trim().is_empty())
        .context("记录缺少有效标识")
}

/// 读取必须存在但允许为 null 的引用。
fn reference<'a>(record: &'a Value, key: &str) -> Result<Option<&'a str>> {
    let value = record.get(key).with_context(|| format!("缺少 {key}"))?;
    if value.is_null() {
        return Ok(None);
    }
    Ok(Some(
        value
            .as_str()
            .filter(|s| !s.trim().is_empty())
            .with_context(|| format!("{key} 引用无效"))?,
    ))
}

/// 校验凭据边界、连接树和隧道的当前布局。
fn connections(doc: &Value) -> Result<()> {
    let mut parents = HashMap::new();
    let mut ids = HashSet::new();
    let mut orders = HashSet::new();
    for item in list(doc, "folders")? {
        let key = id(item)?;
        ensure!(
            ids.insert(key) && item["name"].is_string(),
            "文件夹名称或标识无效"
        );
        parents.insert(key, reference(item, "parentId")?);
    }
    // 每个祖先链只访问一次，缺失父级和环都会阻止写入。
    let mut done = HashSet::new();
    for &key in parents.keys() {
        let mut path = HashSet::new();
        let mut next = Some(key);
        while let Some(current) = next {
            if done.contains(current) {
                break;
            }
            ensure!(path.insert(current), "文件夹层级存在循环");
            next = *parents.get(current).context("引用的父文件夹不存在")?;
        }
        done.extend(path);
    }
    for item in list(doc, "connections")? {
        ensure!(ids.insert(id(item)?), "连接或文件夹标识重复");
        ensure!(
            item.get("password").is_none()
                && item.get("passphrase").is_none()
                && item.get("proxy").is_none(),
            "连接元数据不能包含凭据或内嵌代理"
        );
        ConnectionConfig::deserialize(item)
            .ok()
            .context("连接或隧道字段格式错误")?;
        reference(item, "proxyId")?;
    }
    for item in list(doc, "folders")?
        .iter()
        .chain(list(doc, "connections")?)
    {
        let parent = reference(item, "parentId")?;
        ensure!(
            parent.is_none_or(|p| parents.contains_key(p)),
            "引用的父文件夹不存在"
        );
        let order = item["order"].as_u64().context("缺少有效的同级排序")?;
        ensure!(
            order <= 9_007_199_254_740_991 && orders.insert((parent, order)),
            "同级排序重复或超出范围"
        );
    }
    for value in list(doc, "expandedFolderIds")? {
        ensure!(
            value.as_str().is_some_and(|k| parents.contains_key(k)),
            "展开记录引用的文件夹不存在"
        );
    }
    Ok(())
}

/// 在标记升级完成之前检查每个文档能被当前业务模型读取。
pub(super) fn document(kind: Document, doc: &Value) -> Result<()> {
    ensure!(doc.is_object(), "数据根节点应为对象");
    match kind {
        Document::Connections => connections(doc)?,
        Document::Proxies => {
            let mut ids = HashSet::new();
            for proxy in list(doc, "proxies")? {
                ensure!(
                    ids.insert(id(proxy)?) && proxy.get("password").is_none(),
                    "代理标识重复或包含明文凭据"
                );
                ProxyConfig::deserialize(proxy)
                    .ok()
                    .context("代理数据格式不正确")?;
            }
        }
        Document::Settings => {
            if let Some(settings) = doc.get("settings") {
                ensure!(
                    ["uiScale", "fontSize", "editorFontSize", "monitorInterval"]
                        .iter()
                        .all(|key| settings[key].is_number())
                        && settings["fontFamily"].is_string()
                        && settings["cursorBlink"].is_boolean()
                        && settings["downloadPath"].is_string(),
                    "应用设置格式不正确"
                );
            }
            if let Some(columns) = doc.get("transferPathColumns") {
                ensure!(
                    columns["localPath"].is_boolean() && columns["remotePath"].is_boolean(),
                    "传输面板列设置格式不正确"
                );
            }
        }
        Document::Updater => {
            if let Some(prefs) = doc.get("preferences") {
                let username = prefs["proxyUsername"]
                    .as_str()
                    .context("更新代理用户名格式错误")?;
                let url = prefs["proxyUrl"]
                    .as_str()
                    .context("更新代理地址格式错误")?
                    .trim();
                let enabled = prefs["useProxy"]
                    .as_bool()
                    .context("更新代理开关格式错误")?;
                ensure!(
                    prefs["autoCheck"].is_boolean()
                        && UpdateSource::deserialize(&prefs["source"]).is_ok(),
                    "更新设置格式不正确"
                );
                ensure!(
                    !username.contains(':')
                        && reference(prefs, "proxyCredentialId")?.is_none_or(|k| k
                            .starts_with("updater-proxy:")
                            && !username.trim().is_empty()),
                    "更新代理凭据引用无效"
                );
                ensure!(
                    prefs.get("password").is_none() && prefs.get("proxyPassword").is_none(),
                    "更新设置不能包含明文密码"
                );
                if enabled || !url.is_empty() {
                    parse_proxy(url).map_err(anyhow::Error::msg)?;
                }
            }
            ensure!(
                doc.get("skippedVersion").is_none_or(Value::is_string),
                "跳过的版本记录格式错误"
            );
        }
        Document::AgentConfig => {
            agent::config(doc)?;
        }
        Document::AgentHistory => agent::history(doc)?,
        Document::KnownHosts => validate_known_hosts(doc)?,
    }
    Ok(())
}

/// 在任一文件提交之前，检查连接引用的共享代理均在最终结果中。
pub(super) fn proxy_references(connections: &Value, proxies: &Value) -> Result<()> {
    let ids: HashSet<_> = list(proxies, "proxies")?
        .iter()
        .map(id)
        .collect::<Result<_>>()?;
    ensure!(
        list(connections, "connections")?
            .iter()
            .filter_map(|item| item["proxyId"].as_str())
            .all(|key| ids.contains(key)),
        "连接引用的共享代理不存在"
    );
    Ok(())
}
