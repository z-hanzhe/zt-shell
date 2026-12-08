//! 验证命令工具把模型提交的任意命令交给目标 SSH，并把结果继续回传给模型。
use std::sync::atomic::{AtomicUsize, Ordering};

use super::diagnostic::connect;
use super::*;
use tokio::time::{timeout, Duration};

/// 构造三类提供商协议都能识别的命令调用。
fn decision(protocol: Protocol, id: &str, name: &str, args: Value) -> Value {
    match protocol {
        Protocol::ChatCompletions => {
            json!({"choices":[{"message":{"role":"assistant","tool_calls":[{"type":"function","id":id,"function":{"name":name,"arguments":args.to_string()}}]}}]})
        }
        Protocol::Responses => {
            json!({"output":[{"type":"function_call","call_id":id,"name":name,"arguments":args.to_string()}]})
        }
        Protocol::AnthropicMessages => {
            json!({"content":[{"type":"tool_use","id":id,"name":name,"input":args}]})
        }
    }
}

/// 读取不同协议续传请求中最后一条工具结果。
fn last_result(protocol: Protocol, request: &Value) -> Value {
    let key = if protocol == Protocol::Responses {
        "input"
    } else {
        "messages"
    };
    let item = request[key].as_array().unwrap().last().unwrap();
    let text = match protocol {
        Protocol::ChatCompletions => &item["content"],
        Protocol::Responses => &item["output"],
        Protocol::AnthropicMessages => &item["content"][0]["content"],
    };
    serde_json::from_str(text.as_str().unwrap()).unwrap()
}

/// 三种协议的连续调用均使用本轮审批模式，两个目标分别回传真实结果。
#[tokio::test]
async fn command_loop_respects_approval_mode_on_both_sessions() {
    let manager = SessionManager::default();
    connect(&manager, "fixture-main").await;
    connect(&manager, "fixture-other").await;
    for (protocol, auto_approve) in [
        Protocol::ChatCompletions,
        Protocol::Responses,
        Protocol::AnthropicMessages,
    ]
    .into_iter()
    .flat_map(|protocol| [false, true].map(|enabled| (protocol, enabled)))
    {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        let server = tokio::spawn(async move {
            let (socket, _, request) = receive(&listener).await;
            assert!(request["tools"]
                .to_string()
                .contains("operate_current_session"));
            assert!(request["tools"]
                .to_string()
                .contains("operate_other_session"));
            assert_eq!(request["tools"].as_array().unwrap().len(), 2);
            respond(
                socket,
                "application/json",
                &decision(
                    protocol,
                    "current-call",
                    "operate_current_session",
                    json!({"command":"printf current-result","title":"读取当前结果"}),
                )
                .to_string(),
            )
            .await;

            let (socket, _, request) = receive(&listener).await;
            assert_eq!(
                last_result(protocol, &request)["stdout"],
                "current-result\n"
            );
            respond(
                socket,
                "application/json",
                &decision(
                    protocol,
                    "other-call",
                    "operate_other_session",
                    json!({"sessionId":"fixture-other","command":"printf other-result","title":"读取其他结果"}),
                )
                .to_string(),
            )
            .await;

            let (socket, _, request) = receive(&listener).await;
            assert_eq!(last_result(protocol, &request)["stdout"], "other-result\n");
            let answer = match protocol {
                Protocol::ChatCompletions => {
                    json!({"choices":[{"message":{"content":"两个会话均已完成"}}]})
                }
                Protocol::Responses => {
                    json!({"output":[{"type":"message","content":[{"type":"output_text","text":"两个会话均已完成"}]}]})
                }
                Protocol::AnthropicMessages => {
                    json!({"content":[{"type":"text","text":"两个会话均已完成"}]})
                }
            };
            respond(socket, "application/json", &answer.to_string()).await;
        });
        let request: ChatRequest = serde_json::from_value(json!({
            "id":"test",
            "endpoint":format!("http://{address}/model"),
            "protocol":protocol,
            "model":"测试模型",
            "prompt":"运维助手",
            "messages":[{"role":"user","content":"检查两个服务器"}],
            "contextLimit":32768,
            "capabilities":["operateCurrent","operateOther"],
            "autoApprove":auto_approve,
            "currentSessionId":"fixture-main",
            "otherSessionIds":["fixture-other"]
        }))
        .unwrap();
        let approvals = AtomicUsize::new(0);
        let control = Requests::default();
        let reply = timeout(
            Duration::from_secs(8),
            run(None, None, &request, &manager, &control, |event| {
                if let Progress::Approval { approval } = event {
                    assert!(!auto_approve, "免审批模式不应发送确认卡片");
                    let index = approvals.fetch_add(1, Ordering::SeqCst);
                    assert_eq!(
                        approval.command,
                        ["printf current-result", "printf other-result"][index]
                    );
                    assert!(approval
                        .target
                        .contains(["fixture-main", "fixture-other"][index]));
                    control.resolve(&request.id, &approval.token, true)?;
                }
                Ok(())
            }),
        )
        .await
        .unwrap()
        .unwrap();
        server.await.unwrap();
        assert_eq!(
            approvals.load(Ordering::SeqCst),
            if auto_approve { 0 } else { 2 }
        );
        assert_eq!(reply.text, "两个会话均已完成");
        assert_eq!(reply.notes.len(), 2);
        assert_eq!(reply.notes[0].target, "fixture-main");
        assert_eq!(reply.notes[1].target, "fixture-other");
    }
}

/// 命令工具只接受当前声明的能力和目标，命令文本本身不按业务关键词筛选。
#[test]
fn command_tool_accepts_arbitrary_command_text() {
    let name = json!("operate_other_session");
    let command = "  printf '%s\\n' '内容'  \n";
    let call = tools::parse_call(
        &name,
        json!({"sessionId":"会话乙","command":command,"title":"显示指定内容"}),
        &[Capability::OperateOther],
    )
    .unwrap();
    assert_eq!(call.command.as_deref(), Some(command));
    for invalid in [
        json!({"command":"echo 缺少目标"}),
        json!({"sessionId":"其他","command":"docker ps","host":"另一台"}),
        json!({"sessionId":"会话乙","command":""}),
        json!({"sessionId":"会话乙","command":" \n\t "}),
        json!({"sessionId":"会话乙","command":format!("{}x", " ".repeat(8192))}),
    ] {
        assert!(tools::parse_call(&name, invalid, &[Capability::OperateOther]).is_err());
    }
}
