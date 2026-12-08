//! Agent 运维审计日志，只记录工具调用元数据，不记录密钥和命令输出正文。
use serde_json::{json, Value};
use std::path::Path;
use std::{
    fs::OpenOptions,
    io::Write,
    time::{SystemTime, UNIX_EPOCH},
};
use tokio::task::spawn_blocking;

/// 追加一条本机 JSONL 记录，日志写入失败不阻断用户已经明确发起的运维操作。
pub async fn record(directory: Option<&Path>, event: &str, fields: Value) {
    let Some(directory) = directory.map(Path::to_owned) else {
        return;
    };
    let event = event.to_string();
    let _ = spawn_blocking(move || {
        if std::fs::create_dir_all(&directory).is_err() {
            return;
        }
        let path = directory.join("agent-audit.jsonl");
        let timestamp = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|value| value.as_secs())
            .unwrap_or_default();
        let line = json!({"timestamp": timestamp, "event": event, "fields": fields});
        let Ok(mut file) = OpenOptions::new().create(true).append(true).open(path) else {
            return;
        };
        let _ = writeln!(file, "{}", line);
    })
    .await;
}
