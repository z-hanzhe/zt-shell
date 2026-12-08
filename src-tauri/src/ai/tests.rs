mod command_loop;
mod diagnostic;
mod streamed;

use super::protocol::{Plan, Role};
use super::stream::{delta, Decoder};
use super::*;
use rustls::crypto::ring::default_provider;
use serde_json::{json, Value};
use std::sync::Mutex;
use tokio::net::TcpStream;
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::TcpListener,
};

/// 三个协议的工具请求和结果必须关联原调用，而且不能接受模型提供的 SSH 目标或命令。
#[test]
fn tool_round_trips_are_closed_to_extra_arguments() {
    let cases = [
        (
            Protocol::ChatCompletions,
            json!({"choices":[{"message":{"role":"assistant","tool_calls":[{"type":"function","id":"call","function":{"name":"read_current_state","arguments":"{}"}}]}}]}),
            "/choices/0/message/tool_calls/0/function/arguments",
            "/messages/3/tool_call_id",
        ),
        (
            Protocol::Responses,
            json!({"output":[{"type":"reasoning","id":"r","encrypted_content":"test"},{"type":"function_call","call_id":"call","name":"read_current_state","arguments":"{}"}]}),
            "/output/1/arguments",
            "/input/3/call_id",
        ),
        (
            Protocol::AnthropicMessages,
            json!({"content":[{"type":"tool_use","id":"call","name":"read_current_state","input":{}}]}),
            "/content/0/input",
            "/messages/2/content/0/tool_use_id",
        ),
    ];
    for (protocol, mut reply, path, result_id) in cases {
        let mut body = protocol.request(
            "模型",
            &[Message {
                role: Role::User,
                content: "卡顿".into(),
            }],
            "自定义系统提示",
            None,
            &[Capability::ReadCurrent.definition(&[])],
        );
        assert!(body["tools"].is_array());
        let Plan::Tool {
            id,
            assistant,
            call:
                tools::ToolCall {
                    capability: Capability::ReadCurrent,
                    command: None,
                    session_id: None,
                    ..
                },
        } = protocol
            .plan(reply.clone(), &[Capability::ReadCurrent])
            .unwrap()
        else {
            panic!("应当请求采样")
        };
        protocol.continue_with(&mut body, id, assistant, json!({"cpuPercent":13}));
        assert_eq!(body.pointer(result_id), Some(&json!("call")));
        assert_eq!(body["stream"], true);
        *reply.pointer_mut(path).unwrap() = if protocol == Protocol::AnthropicMessages {
            json!({"command":"任意命令"})
        } else {
            json!("{\"command\":\"任意命令\"}")
        };
        assert!(protocol.plan(reply, &[Capability::ReadCurrent]).is_err());
    }
}

/// 不配置思考级别时不改变网关行为，显式配置则落到各协议的原生字段。
#[test]
fn encodes_reasoning_levels_and_usage() {
    let levels = [
        Thinking::Off,
        Thinking::Minimal,
        Thinking::Low,
        Thinking::Medium,
        Thinking::High,
        Thinking::Xhigh,
        Thinking::Max,
    ];
    for protocol in [
        Protocol::ChatCompletions,
        Protocol::Responses,
        Protocol::AnthropicMessages,
    ] {
        let base = protocol.request("模型", &[], "提示词", None, &[]);
        assert!(
            base.get("thinking").is_none()
                && base.get("reasoning_effort").is_none()
                && base.get("reasoning").is_none()
        );
        for level in levels {
            let body = protocol.request("模型", &[], "提示词", Some(level), &[]);
            let effort = if level == Thinking::Off {
                json!("none")
            } else {
                json!(level)
            };
            match protocol {
                Protocol::ChatCompletions => assert_eq!(body["reasoning_effort"], effort),
                Protocol::Responses => assert_eq!(body["reasoning"]["effort"], effort),
                Protocol::AnthropicMessages if level == Thinking::Off => {
                    assert_eq!(body["thinking"]["type"], "disabled")
                }
                Protocol::AnthropicMessages if level == Thinking::Minimal => {
                    assert_eq!(body["thinking"]["budget_tokens"], 1024)
                }
                Protocol::AnthropicMessages => assert_eq!(body["output_config"]["effort"], effort),
            }
        }
    }
    for (protocol, event) in [
        (
            Protocol::ChatCompletions,
            json!({"choices":[],"usage":{"prompt_tokens":101}}),
        ),
        (
            Protocol::Responses,
            json!({"type":"response.completed","response":{"usage":{"input_tokens":101}}}),
        ),
        (
            Protocol::AnthropicMessages,
            json!({"type":"message_start","message":{"usage":{"input_tokens":1,"cache_read_input_tokens":80,"cache_creation_input_tokens":20}}}),
        ),
    ] {
        assert_eq!(delta(protocol, &event.to_string()).unwrap().2, Some(101));
    }
}

/// 越权的会话范围和未知参数会被拒绝，授权范围内的命令文本按原样保留。
#[test]
fn rejects_out_of_scope_operations() {
    let name = json!("operate_other_session");
    let legitimate = json!({"sessionId":"会话乙","command":"docker ps -q | wc -l"});
    assert!(tools::parse_call(&name, legitimate.clone(), &[Capability::OperateCurrent]).is_err());
    assert_eq!(
        tools::parse_call(&name, legitimate, &[Capability::OperateOther])
            .unwrap()
            .command
            .unwrap(),
        "docker ps -q | wc -l"
    );
    for invalid in [
        json!({"command":""}),
        json!({"command":"echo 额外", "action":"installDocker"}),
        json!({"sessionId":"其他","command":"docker ps", "host":"另一台"}),
        json!({"sessionId":"会话乙","command":"uptime", "autoApprove":true}),
        json!({"command":"docker ps"}),
    ] {
        assert!(tools::parse_call(&name, invalid, &[Capability::OperateOther]).is_err());
    }
}

/// 本轮审批模式必须由前端明确传入布尔值，缺失或类型错误不能隐式获得授权。
#[test]
fn validates_request_approval_mode() {
    let mut request = json!({
        "id":"request", "endpoint":"http://localhost", "protocol":"responses", "model":"模型",
        "prompt":"提示词", "messages":[{"role":"user","content":"检查状态"}],
        "contextLimit":32768, "capabilities":["operateCurrent"],
        "currentSessionId":"主会话", "otherSessionIds":[]
    });
    assert!(serde_json::from_value::<ChatRequest>(request.clone()).is_err());
    for value in [true, false] {
        request["autoApprove"] = json!(value);
        let parsed = serde_json::from_value::<ChatRequest>(request.clone()).unwrap();
        assert_eq!(parsed.auto_approve, value);
    }
    for invalid in [Value::Null, json!("true"), json!(1)] {
        request["autoApprove"] = invalid;
        assert!(serde_json::from_value::<ChatRequest>(request.clone()).is_err());
    }
}

/// 读取本机模拟提供商接收到的完整请求。
async fn receive(listener: &TcpListener) -> (TcpStream, String, Value) {
    let (mut connection, _) = listener.accept().await.unwrap();
    let mut received = Vec::new();
    let mut buffer = [0; 2048];
    while !received.windows(4).any(|w| w == b"\r\n\r\n") {
        let count = connection.read(&mut buffer).await.unwrap();
        assert!(count > 0);
        received.extend_from_slice(&buffer[..count]);
    }
    let headers_end = received.windows(4).position(|w| w == b"\r\n\r\n").unwrap() + 4;
    let headers = String::from_utf8_lossy(&received[..headers_end]).to_ascii_lowercase();
    let length: usize = headers
        .lines()
        .find_map(|line| line.strip_prefix("content-length: "))
        .unwrap()
        .parse()
        .unwrap();
    let read = received.len();
    received.resize(headers_end + length, 0);
    connection.read_exact(&mut received[read..]).await.unwrap();
    let request: Value = serde_json::from_slice(&received[headers_end..]).unwrap();
    (connection, headers, request)
}

/// 发送一条已知长度的本机测试响应。
async fn respond(mut connection: TcpStream, kind: &str, body: &str) {
    let reply = format!("HTTP/1.1 200 OK\r\nContent-Type: {kind}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len());
    connection.write_all(reply.as_bytes()).await.unwrap();
}

/// 模拟三类本机接口，覆盖实际 HTTP 请求、SSE 分帧、中文增量及正常结束。
#[tokio::test]
async fn streams_three_wire_protocols_over_http() {
    let _ = default_provider().install_default();
    let manager = SessionManager::default();
    diagnostic::connect(&manager, "测试主会话").await;
    let cases = [
        (Protocol::ChatCompletions, "{\"choices\":[{\"delta\":{\"content\":\"收到\"}}]}", "[DONE]"),
        (Protocol::Responses, "{\"type\":\"response.output_text.delta\",\"delta\":\"收到\"}", "{\"type\":\"response.completed\"}"),
        (Protocol::AnthropicMessages, "{\"type\":\"content_block_delta\",\"delta\":{\"type\":\"text_delta\",\"text\":\"收到\"}}", "{\"type\":\"message_stop\"}"),
    ];
    for (protocol, part, end) in cases {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        let server = tokio::spawn(async move {
            let (connection, headers, request) = receive(&listener).await;
            assert_eq!(request["stream"], true);
            assert!(request.get("tools").is_none());
            assert!(request.to_string().contains("你好"));
            assert!(request.to_string().contains("我的提示词"));
            let body = format!(": 心跳\r\n\r\ndata: {part}\r\n\r\ndata: {end}\n\n");
            respond(connection, "text/event-stream", &body).await;
            assert!(headers.starts_with("post /test "));
            assert!(!headers.contains("authorization:"));
            assert_eq!(
                headers.contains("anthropic-version: 2023-06-01"),
                protocol == Protocol::AnthropicMessages
            );
        });
        let request = ChatRequest {
            id: "test".into(),
            endpoint: format!("http://{address}/test"),
            protocol,
            key_ref: None,
            model: "local".into(),
            messages: vec![Message {
                role: Role::User,
                content: "你好".into(),
            }],
            prompt: "我的提示词".into(),
            thinking: None,
            context_limit: 32_768,
            capabilities: vec![],
            auto_approve: false,
            current_session_id: "测试主会话".into(),
            terminal_screen: None,
            other_session_ids: vec![],
        };
        let parts = Mutex::new(String::new());
        let reply = run(
            None,
            None,
            &request,
            &manager,
            &Requests::default(),
            |event| {
                if let Progress::Text { text } = event {
                    parts.lock().unwrap().push_str(&text);
                }
                Ok(())
            },
        )
        .await
        .unwrap();
        server.await.unwrap();
        assert_eq!(reply.text, "收到");
        assert_eq!(*parts.lock().unwrap(), reply.text);
        assert!(reply.notes.is_empty());
    }
}

/// 中文和 CRLF 可跨任意分块，多行数据只能在完整事件边界发布。
#[test]
fn decodes_bytewise_and_rejects_stream_errors() {
    let mut decoder = Decoder::default();
    let mut events = Vec::new();
    for byte in ": 心跳\r\ndata: 第一行\r\ndata: 第二行\r\n\r\n".as_bytes() {
        decoder
            .push(&[*byte], |data| {
                events.push(data.to_owned());
                Ok(false)
            })
            .unwrap();
    }
    assert_eq!(events, ["第一行\n第二行"]);
    assert!(delta(Protocol::Responses, r#"{"type":"response.failed"}"#).is_err());
    assert!(delta(Protocol::AnthropicMessages, "<html>").is_err());
}

/// 自建网关可使用完整的 HTTP 地址，非网络协议在发起请求前被拒绝。
#[test]
fn validates_provider_endpoints() {
    for url in [
        "无效地址",
        "file:///tmp/test",
        "https://test:password@example.org",
    ] {
        assert!(endpoint(url).is_err());
    }
    for url in [
        "https://example.org/custom",
        "http://192.168.1.20:8080/v1/responses",
        "http://gateway.example/test?version=1",
        "http://127.0.0.1:11434/v1/chat/completions",
        "http://[::1]:8000/v1/responses",
    ] {
        assert!(endpoint(url).is_ok());
    }
}
