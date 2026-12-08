//! 验证工具首轮的真实增量交付及三种协议的分片还原。
use super::*;
use crate::ai::{decision_stream::DecisionStream, transport::Transport};
use tokio::{
    sync::oneshot,
    time::{timeout, Duration},
};

/// 模拟提供商收到客户端的首段展示通知后才发结尾，避免用一次性整包冒充流式。
#[tokio::test]
async fn tool_enabled_text_arrives_before_the_response_finishes() {
    let _ = default_provider().install_default();
    let cases = [
        (
            Protocol::ChatCompletions,
            vec![json!({"choices":[{"delta":{"content":"第一段"}}]})],
            vec![json!({"choices":[{"delta":{"content":"第二段"},"finish_reason":"stop"}]})],
        ),
        (
            Protocol::Responses,
            vec![json!({"type":"response.output_text.delta","delta":"第一段"})],
            vec![
                json!({"type":"response.output_text.delta","delta":"第二段"}),
                json!({"type":"response.completed","response":{"output":[{"type":"message","content":[{"type":"output_text","text":"第一段第二段"}]}]}}),
            ],
        ),
        (
            Protocol::AnthropicMessages,
            vec![
                json!({"type":"content_block_start","index":0,"content_block":{"type":"text","text":""}}),
                json!({"type":"content_block_delta","index":0,"delta":{"type":"text_delta","text":"第一段"}}),
            ],
            vec![
                json!({"type":"content_block_delta","index":0,"delta":{"type":"text_delta","text":"第二段"}}),
                json!({"type":"content_block_stop","index":0}),
                json!({"type":"message_stop"}),
            ],
        ),
    ];
    for (protocol, first, last) in cases {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = endpoint(&format!("http://{}/model", listener.local_addr().unwrap())).unwrap();
        let (gate, displayed) = oneshot::channel();
        let server = tokio::spawn(async move {
            let (mut socket, headers, request) = receive(&listener).await;
            assert!(headers.contains("text/event-stream"));
            assert_eq!(request["stream"], true);
            assert_eq!(request["tools"].as_array().unwrap().len(), 1);
            socket.write_all(b"HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nConnection: close\r\n\r\n").await.unwrap();
            for item in first {
                socket
                    .write_all(format!("data: {item}\n\n").as_bytes())
                    .await
                    .unwrap();
            }
            timeout(Duration::from_secs(3), displayed)
                .await
                .unwrap()
                .unwrap();
            for item in last {
                socket
                    .write_all(format!("data: {item}\n\n").as_bytes())
                    .await
                    .unwrap();
            }
            if protocol == Protocol::ChatCompletions {
                socket.write_all(b"data: [DONE]\n\n").await.unwrap();
            }
        });
        let body = protocol.request(
            "模型",
            &[],
            "系统提示",
            None,
            &[Capability::ReadCurrent.definition(&[])],
        );
        let mut chunks = Vec::new();
        let mut gate = Some(gate);
        let first = Transport::new(url, protocol, None)
            .unwrap()
            .decision(body, |chunk| {
                chunks.push(chunk);
                if let Some(gate) = gate.take() {
                    gate.send(()).unwrap();
                }
                Ok(())
            })
            .await
            .unwrap();
        let Plan::Answer(answer) = protocol.plan(first, &[Capability::ReadCurrent]).unwrap() else {
            panic!("应直接回答")
        };
        assert_eq!(chunks, ["第一段", "第二段"]);
        assert_eq!(answer, chunks.concat());
        server.await.unwrap();
    }
}

/// 工具参数即使跨多个事件到达，也只在结束后进入原有授权检查，推理和参数都不进入回答区。
#[test]
fn validates_reassembled_tool_calls_across_protocols() {
    let name = Capability::ReadOther.name();
    let args = r#"{"sessionId":"乙"}"#;
    let cases = [
        (
            Protocol::ChatCompletions,
            vec![
                json!({"choices":[{"delta":{"tool_calls":[{"index":0,"id":"one","type":"function","function":{"name":name,"arguments":"{\"session"}}]}}]}),
                json!({"choices":[{"delta":{"tool_calls":[{"index":0,"function":{"arguments":"Id\":\"乙\"}"}}]},"finish_reason":"tool_calls"}]}),
            ],
        ),
        (
            Protocol::Responses,
            vec![
                json!({"type":"response.output_item.done","item":{"type":"reasoning","encrypted_content":"签名"}}),
                json!({"type":"response.output_item.done","item":{"type":"function_call","call_id":"one","name":name,"arguments":args}}),
                json!({"type":"response.completed"}),
            ],
        ),
        (
            Protocol::AnthropicMessages,
            vec![
                json!({"type":"content_block_start","index":0,"content_block":{"type":"tool_use","id":"one","name":name,"input":{}}}),
                json!({"type":"content_block_delta","index":0,"delta":{"type":"input_json_delta","partial_json":"{\"session"}}),
                json!({"type":"content_block_delta","index":0,"delta":{"type":"input_json_delta","partial_json":"Id\":\"乙\"}"}}),
                json!({"type":"content_block_stop","index":0}),
                json!({"type":"message_stop"}),
            ],
        ),
    ];
    for (protocol, frames) in cases {
        let mut stream = DecisionStream::new(protocol);
        let mut done = false;
        for frame in frames {
            done = stream
                .push(&frame.to_string(), &mut |_| panic!("不应展示工具参数"))
                .unwrap();
        }
        if protocol == Protocol::ChatCompletions {
            done = stream.push("[DONE]", &mut |_| Ok(())).unwrap();
        }
        assert!(done);
        let reply = stream.finish().unwrap();
        assert!(protocol
            .plan(reply.clone(), &[Capability::ReadCurrent])
            .is_err());
        let Plan::Tool { call, id, .. } = protocol.plan(reply, &[Capability::ReadOther]).unwrap()
        else {
            panic!("应有工具调用")
        };
        assert_eq!(id, "one");
        assert_eq!(call.session_id.as_deref(), Some("乙"));
    }
}
