//! 本机模拟模型提供商及两条独立 SSH 连接，验证工具作用域、确认和重连。
use super::*;
use crate::ssh::{
    host_keys::HostKeyStore,
    monitor,
    types::{ConnectOutcome, ConnectionConfig, HostKeyApproval},
};
use russh::{
    keys::ssh_key::private::Ed25519Keypair,
    server::{self, Auth, Msg, Session},
    Channel as SshChannel, ChannelId, Error as SshError,
};
use serde_json::from_value;
use std::{
    env::temp_dir,
    sync::{
        atomic::{AtomicUsize, Ordering},
        Arc,
    },
};
use tokio::time::{timeout, Duration};
use uuid::Uuid;

#[derive(Clone, Default)]
pub(super) struct MetricsServer {
    samples: Arc<AtomicUsize>,
    operations: Arc<AtomicUsize>,
}

impl server::Handler for MetricsServer {
    type Error = SshError;
    /// 只接受本次测试配置的身份。
    async fn auth_password(&mut self, user: &str, password: &str) -> Result<Auth, SshError> {
        assert_eq!((user, password), ("fixture-account", "fixture-password"));
        Ok(Auth::Accept)
    }
    /// 提供普通 SSH 会话通道。
    async fn channel_open_session(
        &mut self,
        _: SshChannel<Msg>,
        _: &mut Session,
    ) -> Result<bool, SshError> {
        Ok(true)
    }
    /// 固定监控包及运维结果，不调用本机或远端的真实安装程序。
    async fn exec_request(
        &mut self,
        channel: ChannelId,
        cmd: &[u8],
        session: &mut Session,
    ) -> Result<(), SshError> {
        let command = std::str::from_utf8(cmd).unwrap();
        let mut status = 0;
        let data = if command.contains("__ZT_MONITOR_COLLECTOR__") {
            let n = self.samples.fetch_add(1, Ordering::SeqCst) + 1;
            format!("###HOST###\nfixture-host\n###CPUCOUNT###\n4\n###NETTIME###\n{n}.0\n###STAT###\ncpu {n} 0 0 {n} 0 0 0 0\n###MEM###\nMemTotal: 1000 kB\nMemAvailable: 600 kB\n###NET###\nfixture-interface: 10 0 0 0 0 0 0 0 20 0 0 0 0 0 0 0\n###END###\n")
        } else if command.contains("printf current-result") {
            self.operations.fetch_add(1, Ordering::SeqCst);
            "current-result\n".into()
        } else if command.contains("printf other-result") {
            self.operations.fetch_add(1, Ordering::SeqCst);
            "other-result\n".into()
        } else if command.contains("uname -a") {
            self.operations.fetch_add(1, Ordering::SeqCst);
            "Linux fixture 6.1 aarch64\n".into()
        } else if command.contains("systemctl is-active docker") {
            status = 3;
            self.operations.fetch_add(1, Ordering::SeqCst);
            "inactive\n".into()
        } else {
            self.operations.fetch_add(1, Ordering::SeqCst);
            "3\n".into()
        };
        session.channel_success(channel)?;
        session.data(channel, data.into_bytes().into())?;
        session.eof(channel)?;
        session.exit_status_request(channel, status)?;
        session.close(channel)
    }
}

/// 建立并认证一条独立的本地测试连接。
pub(super) async fn connect(manager: &SessionManager, id: &str) -> MetricsServer {
    connect_named(manager, id, id, true).await
}

/// 按显示名和监控设置建立真实的独立 SSH 测试连接。
async fn connect_named(
    manager: &SessionManager,
    id: &str,
    name: &str,
    monitor: bool,
) -> MetricsServer {
    let _ = default_provider().install_default();
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let server = MetricsServer::default();
    let handler = server.clone();
    tokio::spawn(async move {
        let config = Arc::new(server::Config {
            keys: vec![Ed25519Keypair::from_seed(&[42; 32]).into()],
            ..Default::default()
        });
        for _ in 0..2 {
            let (stream, _) = listener.accept().await.unwrap();
            let (config, handler) = (config.clone(), handler.clone());
            tokio::spawn(async move {
                let _ = server::run_stream(config, stream, handler).await;
            });
        }
    });
    let config: ConnectionConfig = from_value(json!({"id":id,"name":name,"monitorEnabled":monitor,"host":"127.0.0.1","port":port,"authType":"password","username":"fixture-account","password":"fixture-password","hasPassword":true,"hasPassphrase":false,"remark":"","sftpEnabled":false,"tunnels":[]})).unwrap();
    let trust = HostKeyStore::new(temp_dir().join(Uuid::new_v4().to_string()));
    let ConnectOutcome::HostKeyConfirmationRequired { challenge } =
        manager.connect(&config, &trust, None).await.unwrap()
    else {
        panic!("应当核验主机身份")
    };
    let approval = HostKeyApproval {
        public_key: challenge.public_key,
        replace_existing: false,
        persist: false,
    };
    manager
        .connect(&config, &trust, Some(&approval))
        .await
        .unwrap();
    server
}

/// 创建只请求一个指定能力的本机模型，捕获实际返回给它的工具数据。
async fn provider(
    capability: Capability,
    args: Value,
) -> (ChatRequest, tokio::task::JoinHandle<Value>) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let server = tokio::spawn(async move {
        let (socket, _, request) = receive(&listener).await;
        let tool = request["tools"]
            .as_array()
            .unwrap()
            .iter()
            .find(|tool| tool["name"] == capability.name())
            .unwrap();
        assert!(!request.to_string().contains("专属屏幕文本"));
        assert_eq!(request["stream"], true);
        assert!(!request.to_string().contains("fixture-account"));
        assert!(!request.to_string().contains("fixture-password"));
        assert!(tool["parameters"]["required"]
            .as_array()
            .unwrap()
            .contains(&json!("title")));
        let mut args = args;
        args["title"] = json!("查看当前运行的容器");
        if capability.other() {
            assert_eq!(
                tool["parameters"]["properties"]["sessionId"]["enum"],
                json!(["fixture-other"])
            );
            args["sessionId"] = json!("fixture-other");
        } else {
            assert!(!request.to_string().contains("fixture-other"));
        }
        let decision = json!({"output":[{"type":"function_call","name":capability.name(),"call_id":"one","arguments":args.to_string()}]});
        respond(socket, "application/json", &decision.to_string()).await;
        let (socket, _, request) = receive(&listener).await;
        assert!(!request.to_string().contains("fixture-password"));
        assert!(!request.to_string().contains("fixture-account"));
        let item = &request["input"][2];
        assert_eq!(item["call_id"], "one");
        let result = serde_json::from_str(item["output"].as_str().unwrap()).unwrap();
        respond(socket,"text/event-stream", "data: {\"type\":\"response.output_text.delta\",\"delta\":\"已分析\"}\n\ndata: {\"type\":\"response.completed\"}\n\n").await;
        result
    });
    (
        ChatRequest {
            id: "request".into(),
            endpoint: format!("http://{address}/v1/responses"),
            protocol: Protocol::Responses,
            key_ref: None,
            model: "模型".into(),
            prompt: "诊断服务器".into(),
            thinking: None,
            context_limit: 32_768,
            messages: vec![Message {
                role: Role::User,
                content: "检查".into(),
            }],
            capabilities: vec![capability],
            auto_approve: false,
            terminal_screen: None,
            current_session_id: "fixture-main".into(),
            other_session_ids: vec![
                "fixture-other".into(),
                "fixture-main".into(),
                "已断开".into(),
            ],
        },
        server,
    )
}

/// 只向模型返回授权目标的完整监控结构，额外采样不会推进侧栏基线。
#[tokio::test]
async fn full_monitor_on_selected_session() {
    let manager = SessionManager::default();
    let first = connect(&manager, "fixture-main").await;
    let other = connect(&manager, "fixture-other").await;
    for (id, cap) in [
        ("fixture-main", Capability::ReadCurrent),
        ("fixture-other", Capability::ReadOther),
    ] {
        monitor::collect(&manager, id).await.unwrap();
        let source = manager.monitor_state(id).unwrap();
        let (request, provider) = provider(cap, json!({})).await;
        let reply = timeout(
            Duration::from_secs(8),
            run(None, None, &request, &manager, &Requests::default(), |_| {
                Ok(())
            }),
        )
        .await
        .unwrap()
        .unwrap();
        let snapshot = provider.await.unwrap();
        assert_eq!(snapshot["hostname"], "fixture-host");
        assert_eq!(snapshot["netInterfaces"][0]["name"], "fixture-interface");
        assert_eq!(snapshot["cpuUsage"], 50.0);
        assert_eq!(snapshot["memAvailable"], 600 * 1024);
        assert_eq!(reply.text, "已分析");
        assert_eq!(reply.notes[0].capability, cap);
        if cap.other() {
            manager.disconnect(id);
            assert!(monitor::sample(&manager, id, &source, false).await.is_err());
        }
    }
    assert_eq!(first.samples.load(Ordering::SeqCst), 2);
    assert_eq!(other.samples.load(Ordering::SeqCst), 2);
}

/// 确认必须绑定当前请求和随机令牌，拒绝的操作不打开任何执行通道。
#[tokio::test]
async fn operation_requires_one_approval_on_bound_connection() {
    let manager = SessionManager::default();
    let first = connect(&manager, "fixture-main").await;
    let other = connect(&manager, "fixture-other").await;
    for (cap, command, allow) in [
        (Capability::OperateCurrent, "uptime", false),
        (Capability::OperateOther, "uptime", false),
        (Capability::OperateCurrent, "df -h", false),
        (Capability::OperateOther, "df -h", false),
        (Capability::OperateCurrent, "uname -a", false),
        (Capability::OperateOther, "uname -a", false),
        (Capability::OperateOther, "docker ps -q | wc -l", false),
        (Capability::OperateCurrent, "docker ps -q | wc -l", true),
        (Capability::OperateOther, "docker ps -q | wc -l", true),
    ] {
        let (request, provider) = provider(cap, json!({"command":command})).await;
        let approvals = AtomicUsize::new(0);
        let target = if cap.other() { &other } else { &first };
        let before = target.operations.load(Ordering::SeqCst);
        let control = Requests::default();
        let reply = timeout(
            Duration::from_secs(8),
            run(None, None, &request, &manager, &control, |event| {
                if let Progress::Approval { approval } = event {
                    approvals.fetch_add(1, Ordering::SeqCst);
                    assert_eq!(target.operations.load(Ordering::SeqCst), before);
                    assert_eq!(approval.command, command);
                    assert!(approval.target.contains(if cap.other() {
                        "fixture-other"
                    } else {
                        "fixture-main"
                    }));
                    assert!(control.resolve("old", &approval.token, true).is_err());
                    assert!(control.resolve(&request.id, "invalid", true).is_err());
                    control
                        .resolve(&request.id, &approval.token, allow)
                        .unwrap();
                    assert!(control.resolve(&request.id, &approval.token, true).is_err());
                }
                Ok(())
            }),
        )
        .await
        .unwrap()
        .unwrap();
        assert_eq!(approvals.load(Ordering::SeqCst), 1);
        assert_eq!(
            target.operations.load(Ordering::SeqCst),
            before + usize::from(allow)
        );
        let note = &reply.notes[0];
        assert_eq!(note.title, "查看当前运行的容器");
        assert_eq!(
            note.target,
            if cap.other() {
                "fixture-other"
            } else {
                "fixture-main"
            }
        );
        assert_eq!(
            note.status,
            if allow {
                ToolStatus::Success
            } else {
                ToolStatus::Cancelled
            }
        );
        let result = provider.await.unwrap();
        if allow {
            assert_eq!(result["exitStatus"], 0);
            assert_eq!(result["stdout"], "3\n");
        } else {
            assert_eq!(result["executed"], false);
        }
    }
    assert_eq!(first.operations.load(Ordering::SeqCst), 1);
    assert_eq!(other.operations.load(Ordering::SeqCst), 1);
}

/// 免审批对两个命令入口一致生效，命令内容与结构不改变审批模式。
#[tokio::test]
async fn auto_approval_runs_commands_on_both_targets() {
    let manager = SessionManager::default();
    let main = connect(&manager, "fixture-main").await;
    let other = connect(&manager, "fixture-other").await;
    // 测试 SSH 服务只返回固定结果，不会在本机实际执行这些命令。
    for capability in [Capability::OperateCurrent, Capability::OperateOther] {
        let target = if capability.other() { &other } else { &main };
        for command in [
            "uptime",
            "df -h",
            "uname -a",
            "printf result > /tmp/agent-result",
            "printf result | wc -c",
            "  printf first\nprintf second  \n",
        ] {
            let (mut request, provider) = provider(capability, json!({"command":command})).await;
            request.auto_approve = true;
            let before = target.operations.load(Ordering::SeqCst);
            let reply = timeout(
                Duration::from_secs(8),
                run(
                    None,
                    None,
                    &request,
                    &manager,
                    &Requests::default(),
                    |event| {
                        assert!(
                            !matches!(event, Progress::Approval { .. }),
                            "免审批模式不应发送确认卡片"
                        );
                        Ok(())
                    },
                ),
            )
            .await
            .unwrap()
            .unwrap();
            assert_eq!(target.operations.load(Ordering::SeqCst), before + 1);
            assert_eq!(reply.notes[0].status, ToolStatus::Success);
            assert_eq!(reply.notes[0].capability, capability);
            let result = provider.await.unwrap();
            assert_eq!(result["command"], command);
            assert_eq!(result["exitStatus"], 0);
        }
    }
}

/// 审批模式下逐条等待确认，首尾空白与多行正文原样交给用户和 SSH。
#[tokio::test]
async fn approved_command_preserves_text_and_output() {
    let manager = SessionManager::default();
    let ssh = connect(&manager, "fixture-main").await;
    let command = "  uname -a\n  ";
    let (request, provider) =
        provider(Capability::OperateCurrent, json!({"command":command})).await;
    let control = Requests::default();
    let approvals = AtomicUsize::new(0);
    let reply = timeout(
        Duration::from_secs(8),
        run(None, None, &request, &manager, &control, |event| {
            if let Progress::Approval { approval } = event {
                assert_eq!(ssh.operations.load(Ordering::SeqCst), 0);
                assert_eq!(approval.command, command);
                approvals.fetch_add(1, Ordering::SeqCst);
                control.resolve(&request.id, &approval.token, true)?;
            }
            Ok(())
        }),
    )
    .await
    .unwrap()
    .unwrap();
    assert_eq!(approvals.load(Ordering::SeqCst), 1);
    assert_eq!(reply.text, "已分析");
    assert_eq!(ssh.operations.load(Ordering::SeqCst), 1);
    let result = provider.await.unwrap();
    assert_eq!(result["command"], command);
    assert_eq!(result["stdout"], "Linux fixture 6.1 aarch64\n");
}

/// SSH 成功返回非零退出码时，模型仍获得真实结果，卡片单独标记失败。
#[tokio::test]
async fn nonzero_exit_marks_tool_failed_and_preserves_answer() {
    let manager = SessionManager::default();
    connect(&manager, "fixture-main").await;
    let (request, server) = provider(
        Capability::OperateCurrent,
        json!({"command":"systemctl is-active docker"}),
    )
    .await;
    let control = Requests::default();
    let reply = timeout(
        Duration::from_secs(8),
        run(None, None, &request, &manager, &control, |event| {
            if let Progress::Approval { approval } = event {
                assert_eq!(approval.command, "systemctl is-active docker");
                control.resolve(&request.id, &approval.token, true)?;
            }
            Ok(())
        }),
    )
    .await
    .unwrap()
    .unwrap();
    assert_eq!(reply.text, "已分析");
    let note = &reply.notes[0];
    assert_eq!(note.status, ToolStatus::Failed);
    assert!(note.detail.contains("退出状态 3"));
    assert!(note.detail.contains("systemctl is-active docker"));
    assert_eq!(server.await.unwrap()["exitStatus"], 3);
}

/// 名单允许从多条在线会话中选择，拒绝主会话、失效标识以及断开后重建的同名会话。
#[tokio::test]
async fn roster_is_scoped_to_authenticated_instances() {
    let manager = SessionManager::default();
    for id in ["主机甲", "主机乙", "主机丙"] {
        connect(&manager, id).await;
    }
    let mut request: ChatRequest = from_value(json!({
        "id":"test", "endpoint":"http://localhost", "protocol":"responses", "model":"模型", "messages":[],
        "prompt":"运维", "contextLimit":32768, "capabilities":["readOther"], "autoApprove":true,
        "currentSessionId":"主机甲", "otherSessionIds":["主机甲","主机乙","主机丙","关闭的会话"]
    })).unwrap();
    let targets = targets::Targets::bind(&request, &manager).unwrap();
    let schema = targets.definition(Capability::ReadOther).unwrap();
    let ids = schema["parameters"]["properties"]["sessionId"]["enum"]
        .as_array()
        .unwrap();
    assert_eq!(ids.len(), 2);
    for id in ["主机乙", "主机丙", "主机甲", "关闭的会话"] {
        let call = tools::parse_call(
            &json!("read_other_monitor"),
            json!({"sessionId":id}),
            &[Capability::ReadOther],
        )
        .unwrap();
        assert_eq!(targets.resolve(&call).is_ok(), ids.contains(&json!(id)));
    }
    let prompt = targets.prompt("提示", &[Capability::ReadOther], true);
    assert!(prompt.contains("主机甲") && prompt.contains("主机乙") && prompt.contains("主机丙"));
    assert!(!prompt.contains("fixture-account"));
    manager.disconnect("主机乙");
    connect(&manager, "主机乙").await;
    let call = tools::parse_call(
        &json!("read_other_monitor"),
        json!({"sessionId":"主机乙"}),
        &[Capability::ReadOther],
    )
    .unwrap();
    assert!(targets.resolve(&call).is_err());
    request.capabilities = vec![Capability::ReadCurrent];
    let private = targets::Targets::bind(&request, &manager).unwrap();
    assert!(private.definition(Capability::ReadOther).is_none());
    assert!(!private
        .prompt("提示", &request.capabilities, false)
        .contains("主机丙"));
}

/// 审批模式下参数、重定向和多行命令都走同一确认入口，拒绝后不打开执行通道。
#[tokio::test]
async fn other_commands_still_require_exact_approval() {
    let manager = SessionManager::default();
    connect(&manager, "fixture-main").await;
    let ssh = connect(&manager, "fixture-other").await;
    for command in [
        "df -h /",
        "uptime > report.txt",
        "uname -a; uptime",
        "uname -a\nid",
    ] {
        let (request, provider) =
            provider(Capability::OperateOther, json!({"command":command})).await;
        let control = Requests::default();
        let reply = timeout(
            Duration::from_secs(8),
            run(None, None, &request, &manager, &control, |event| {
                if let Progress::Approval { approval } = event {
                    assert_eq!(approval.command, command);
                    assert!(approval.target.contains("fixture-other"));
                    control.resolve(&request.id, &approval.token, false)?;
                }
                Ok(())
            }),
        )
        .await
        .unwrap()
        .unwrap();
        assert_eq!(reply.notes[0].status, ToolStatus::Cancelled);
        assert_eq!(provider.await.unwrap()["executed"], false);
    }
    assert_eq!(ssh.operations.load(Ordering::SeqCst), 0);
}

/// 两个同名标签可以独立读取视口；监控关闭或同时启用命令执行时仍可解释终端输出。
#[tokio::test]
async fn terminal_output_is_bound_to_exact_main_instance() {
    let manager = SessionManager::default();
    let first = connect_named(&manager, "标签一", "线上服务器", false).await;
    let second = connect_named(&manager, "标签二", "线上服务器", false).await;
    for id in ["标签一", "标签二"] {
        let (mut request, server) =
            provider(Capability::ReadCurrent, json!({"source":"terminal"})).await;
        request.current_session_id = id.into();
        request.capabilities.push(Capability::OperateCurrent);
        let text = format!("{id} 的专属屏幕文本");
        request.terminal_screen = Some(TerminalScreen {
            session_id: id.into(),
            instance_id: manager.agent_session(id).unwrap().instance_id,
            text: text.clone(),
            truncated: false,
        });
        let targets = targets::Targets::bind(&request, &manager).unwrap();
        assert_eq!(
            targets.definition(Capability::ReadCurrent).unwrap()["parameters"]["properties"]
                ["source"]["enum"],
            json!(["terminal"])
        );
        let reply = timeout(
            Duration::from_secs(8),
            run(None, None, &request, &manager, &Requests::default(), |_| {
                Ok(())
            }),
        )
        .await
        .unwrap()
        .unwrap();
        let note = &reply.notes[0];
        assert_eq!(note.target, "线上服务器");
        assert_eq!(note.status, ToolStatus::Success);
        assert!(!note.detail.contains(&text));
        assert_eq!(server.await.unwrap()["text"], text);
        request.terminal_screen.as_mut().unwrap().session_id = "另一个标签".into();
        assert!(targets::Targets::bind(&request, &manager)
            .unwrap()
            .screen
            .is_none());
        request.terminal_screen.as_mut().unwrap().session_id = id.into();
        manager.disconnect(id);
        assert!(targets::Targets::bind(&request, &manager).is_err());
        connect_named(&manager, id, "线上服务器", false).await;
        assert!(targets::Targets::bind(&request, &manager)
            .unwrap()
            .screen
            .is_none());
        request.terminal_screen.as_mut().unwrap().instance_id =
            manager.agent_session(id).unwrap().instance_id;
        request.capabilities = vec![Capability::ReadOther];
        assert!(targets::Targets::bind(&request, &manager)
            .unwrap()
            .screen
            .is_none());
    }
    assert_eq!(
        first.samples.load(Ordering::SeqCst) + second.samples.load(Ordering::SeqCst),
        0
    );
}

/// 待确认时断线或停止后，旧确认不能继续执行。
#[tokio::test]
async fn revoke_pending_operation() {
    let manager = SessionManager::default();
    let ssh = connect(&manager, "fixture-main").await;
    for disconnect in [false, true] {
        let (request, provider) = provider(
            Capability::OperateCurrent,
            json!({"command":"docker ps -q | wc -l"}),
        )
        .await;
        let control = Requests::default();
        let result = timeout(
            Duration::from_secs(8),
            run(None, None, &request, &manager, &control, |event| {
                if let Progress::Approval { .. } = event {
                    if disconnect {
                        manager.disconnect("fixture-main");
                    } else {
                        control.stop(&request.id)?;
                    }
                }
                Ok(())
            }),
        )
        .await
        .unwrap();
        assert!(result.is_err());
        provider.abort();
    }
    assert_eq!(ssh.operations.load(Ordering::SeqCst), 0);
}
