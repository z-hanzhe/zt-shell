// @ts-nocheck
import assert from "node:assert/strict";
import "../scripts/test/register-ts-imports.mjs";
import test from "node:test";
import { createPinia, setActivePinia } from "pinia";
import { mockIPC } from "@tauri-apps/api/mocks";

const { useAiProviders } = await import("./stores/aiProviders.ts");
const { useSessionsStore } = await import("./stores/sessions.ts");
const { useConnectionsStore } = await import("./stores/connections.ts");
const { useAiChat } = await import("./stores/aiChat.ts");
const { interruptPendingTurns, conversationScope } = await import("./ai.ts");
const { modelChoices, normalizeBaseUrl, keyEndpoint } = await import("./aiProvider.ts");
const { DEFAULT_PROMPT, defaultProfile, defaultAgentSettings, normalizeSettings, normalizeProfile } = await import("./agentConfig.ts");
const { contextUsage, prepareContext } = await import("./aiContext.ts");
const options = { prompt: DEFAULT_PROMPT, thinking: null, capabilities: [], autoApprove: false };
const provider = {
  id: "p", name: "本机模型", baseUrl: "http://gateway.example/team",
  keys: [{ id: "default", name: "主 KEY", protocol: "responses", suffix: "/v1/responses", keyRef: "原引用" }],
  models: ["a", "b"].map(id => ({ id, name: id, modelId: id, keyId: "default", ...defaultProfile() })),
};
const route = modelChoices(provider)[0].route;

/** 用独立内存存储和测试通道验证持久化与请求边界。 */
function setup(handler = () => undefined, saved = new Map()) {
  setActivePinia(createPinia());
  globalThis.window = { crypto: globalThis.crypto };
  globalThis.isTauri = true;
  const calls = [];
  if (!saved.has("agentConfig")) saved.set("agentConfig", { providers: [], selection: "", thinkingSelections: {} });
  if (!saved.has("agentHistory")) saved.set("agentHistory", { conversations: [] });
  mockIPC(async (command, args) => {
    calls.push({ command, args });
    const response = handler(command, args);
    if (response !== undefined) return response;
    if (command === "persistence_load") return structuredClone(saved.get(args.document));
    if (command === "persistence_save") {
      assert.ok(saved.has(args.document));
      Object.assign(saved.get(args.document), JSON.parse(JSON.stringify(args.changes)));
    }
  });
  const sessions = useSessionsStore(), connections = useConnectionsStore();
  const config = { id: "连接甲", name: "仅本地可见" };
  connections.connections.push(config);
  for (const id of ["会话甲", "会话乙", "会话丙"]) sessions.sessions.push({ id, name: config.name, config, status: "connected" });
  sessions.activeId = "会话甲";
  return { providers: useAiProviders(), chat: useAiChat(), sessions, connections, saved, calls };
}

test("每个模型通过关联的 KEY 路由，重启保留模型选择与密钥引用", async () => {
  const saved = new Map([["agentConfig", { providers: [provider], selection: JSON.stringify(["p", "b"]), thinkingSelections: {} }]]);
  const { providers } = setup(cmd => cmd === "ai_save_key" ? "新引用" : undefined, saved);
  await providers.init();
  assert.equal(providers.selected.route.modelId, "b");
  assert.equal(providers.selected.route.endpoint, "http://gateway.example/team/v1/responses");
  const next = { ...provider, baseUrl:"http://gateway2.example/api/v1/", keys:[...provider.keys,{id:"two",name:"备用",protocol:"anthropicMessages",suffix:"/v1/messages",keyRef:null}], models:[...provider.models,{id:"alias",name:"展示名",modelId:"真实模型",keyId:"two",...defaultProfile()}] };
  await providers.save(next, new Map([["two", "测试密钥"]]));
  assert.equal(providers.selected.route.keyRef, "原引用");
  assert.ok(!JSON.stringify(saved.get("agentConfig").providers).includes("测试密钥"));
  await providers.choose(providers.choices[2].value);
  const restart = setup(undefined, saved);
  await restart.providers.init();
  const selected = restart.providers.selected;
  assert.equal(selected.route.modelId, "真实模型");
  assert.equal(selected.route.endpoint, "http://gateway2.example/api/v1/messages");
  assert.equal(selected.route.protocol, "anthropicMessages");
  assert.equal(selected.route.keyRef, "新引用");
  assert.equal(selected.label, "本机模型 · 展示名");
  await restart.providers.save(restart.providers.providers[0], new Map([["default", ""]]));
  assert.equal(saved.get("agentConfig").providers[0].keys[0].keyRef, null);
  assert.ok(restart.calls.some(c => c.command === "ai_delete_key" && c.args.keyRef === "原引用"));
});

test("非秘密元数据保存失败会恢复原配置并清理刚创建的凭据", async () => {
  let fail = false;
  const { providers, saved, calls } = setup(command => {
    if (command === "ai_save_key") return "新引用";
    if (command === "persistence_save" && fail) return Promise.reject(new Error("磁盘已满"));
  });
  await providers.init();
  await providers.save(provider, new Map());
  fail = true;
  await assert.rejects(providers.save({ ...provider, name: "修改" }, new Map([["default", "测试"]])), /磁盘已满/);
  assert.equal(providers.providers[0].name, provider.name);
  assert.equal(saved.get("agentConfig").providers[0].name, provider.name);
  assert.equal(calls.at(-1).args.keyRef, "新引用");
});

test("历史按稳定连接归档，在不同 SSH 会话继续时只绑定本轮目标", async () => {
  const { chat, calls, saved, sessions } = setup(command => command === "ai_chat" ? { text: "观测结果", notes: [] } : undefined);
  await chat.init();
  await chat.send(undefined, route, "问题甲", { ...options, capabilities: ["readCurrent"] });
  const item = chat.conversations[0];
  await chat.setCapabilities(item, ["readOther"]);
  sessions.activeId = "会话乙";
  await chat.send(item, route, "继续", options);
  const requests = calls.filter(c => c.command === "ai_chat").map(c => c.args.request);
  assert.deepEqual(requests.map(r => r.capabilities), [["readCurrent"], ["readOther"]]);
  assert.equal(requests[1].currentSessionId, "会话乙");
  assert.deepEqual(requests.map(r => r.otherSessionIds), [[], ["会话甲", "会话丙"]]);
  assert.equal(item.connectionId, "连接甲");
  assert.deepEqual(requests[1].messages.map(m => m.content), ["问题甲", "观测结果", "继续"]);
  assert.ok(!JSON.stringify(requests).includes("仅本地可见"));
  for (const diff of [{ modelId: "b" }, { endpoint: "https://other.example/v1" }, { protocol: "chatCompletions" }, { providerId: "q" }, { keyId: "two" }]) {
    await chat.changeRoute(item, { ...route, ...diff });
    assert.equal(item.scope, conversationScope({ ...route, ...diff }));
  }
  const restart = setup(undefined, saved);
  await restart.chat.init();
  assert.deepEqual(restart.chat.conversations[0].capabilities, ["readOther"]);
  assert.equal(restart.chat.conversations[0].turns.length, 2);
  await restart.chat.remove(item.id);
  assert.deepEqual(saved.get("agentHistory").conversations, []);
});

test("发送须关联在线标签与保存的连接，校验通过前不创建记录", async () => {
  const { chat, sessions, connections, calls } = setup(cmd => cmd === "ai_chat" ? { text: "完成", notes: [], inputTokens: null } : undefined);
  await chat.init();
  const session = sessions.activeSession;
  sessions.activeId = "";
  await assert.rejects(chat.send(undefined, route, "问题", options), /连接/);
  sessions.activeId = session.id;
  session.status = "disconnected";
  await assert.rejects(chat.send(undefined, route, "问题", options), /连接/);
  session.status = "connected";
  connections.connections = [];
  await assert.rejects(chat.send(undefined, route, "问题", options), /连接/);
  assert.equal(chat.conversations.length, 0);
  assert.ok(!calls.some(c => c.command === "ai_chat"));
  connections.connections.push(session.config);
  await chat.send(undefined, route, "  ", options);
  await assert.rejects(chat.send(undefined, route, "长".repeat(8001), options), /8000/);
  assert.equal(chat.conversations.length, 0);
  const readTerminal = id => ({sessionId:id,instanceId:"实例",text:id + " 的控制台",truncated:false});
  await chat.send(undefined, route, "提问", {...options,capabilities:["readCurrent"],readTerminal});
  const record = chat.conversations[0];
  assert.equal(record.connectionId, session.config.id);
  assert.equal(record.autoApprove,false);
  await chat.setAutoApprove(record, true);
  sessions.activeId = "会话乙";
  await chat.send(record,route,"继续",{...options,readTerminal});
  await chat.setCapabilities(record, ["readOther"]);
  await chat.setAutoApprove(record, false);
  await chat.send(record,route,"其他会话",{...options,readTerminal});
  const sent = calls.filter(c => c.command === "ai_chat").map(c => c.args.request);
  assert.deepEqual(sent.map(r => r.terminalScreen?.text), ["会话甲 的控制台","会话乙 的控制台",undefined]);
  assert.deepEqual(sent.map(r => r.autoApprove), [false, true, false]);
  assert.equal(chat.conversations.length, 1);
  assert.ok(!JSON.stringify(record).includes("的控制台"));
});

test("主会话先查询再写入时保留两张卡片，消息内确认只提交用户看到的命令令牌", async () => {
  let staged, resolveRequest;
  const waiting = new Promise(resolve => { staged = resolve; });
  const observed = { step:1, capability:"operateCurrent", target:"甲", title:"查询内核", status:"success", detail:"退出状态 0" };
  const writing = { step:2, capability:"operateCurrent", target:"甲", title:"创建文件", status:"pending", detail:"等待确认" };
  const { chat, calls, saved } = setup((cmd, args) => {
    if (cmd === "ai_chat") {
      args.onProgress.onmessage({type:"ready"});
      for (const note of [{ ...observed, status:"pending" }, observed, writing]) args.onProgress.onmessage({type:"tool",note});
      args.onProgress.onmessage({type:"approval",approval:{token:"原令牌",target:"甲",action:"创建文件",command:"示例命令"}});
      staged();
      return new Promise(resolve => { resolveRequest = resolve; });
    }
  });
  await chat.init();
  const finish = chat.send(undefined, route, "执行任务", {...options, capabilities:["operateCurrent"]});
  await waiting;
  assert.deepEqual(chat.conversations[0].turns[0].notes.map(n => n.status), ["success","pending"]);
  assert.equal(chat.active.approval.command, "示例命令");
  await chat.setAutoApprove(chat.conversations[0], true);
  assert.equal(chat.conversations[0].autoApprove, false);
  assert.equal(calls.find(c => c.command === "ai_chat").args.request.autoApprove, false);
  await chat.confirmOperation(true,"过期令牌");
  assert.ok(!calls.some(c => c.command === "ai_confirm_operation"));
  await chat.confirmOperation(true,"原令牌");
  assert.equal(calls.filter(c => c.command === "ai_confirm_operation").length, 1);
  resolveRequest({text:"操作完成", notes:[observed,{...writing,status:"success"}]});
  await finish;
  assert.deepEqual(saved.get("agentHistory").conversations[0].turns[0].notes.map(n=>n.status), ["success","success"]);
});

test("等待原生注册时停止，收到就绪通知后只取消原请求", async () => {
  let rejectRequest, channel, started;
  const registered = new Promise(resolve => { started = resolve; });
  const { chat, calls } = setup((command, args) => {
    if (command === "ai_chat") { channel = args.onProgress; started(); return new Promise((_, reject) => { rejectRequest = reject; }); }
    if (command === "ai_cancel") rejectRequest(new Error("已停止生成"));
  });
  await chat.init();
  const pending = chat.send(undefined, route, "你好", options);
  const item = chat.conversations[0];
  await registered;
  chat.stop();
  assert.equal(chat.active.stopping, true);
  assert.ok(!calls.some(c => c.command === "ai_cancel"));
  channel.onmessage({ type: "ready" });
  await pending;
  assert.equal(item.turns[0].status, "stopped");
  assert.equal(chat.active, null);
  assert.equal(calls.filter(c => c.command === "ai_cancel").length, 1);
  channel.onmessage({ type: "text", text: "迟到" });
  assert.equal(item.turns[0].answer, "");
});

test("重启后将未完轮次和工具标为中断，保留来源和已完成的工具", () => {
  const note = {step:1, capability:"readCurrent", target:"甲", title:"读取终端", detail:"等待", status:"pending"};
  const turn = {providerName:route.providerName, model:route.modelName, question:"问题", answer:"部分内容", notice:"", status:"pending", notes:[note, {...note,step:2,status:"success"}]};
  const chat = {id:"历史", connectionId:"连接甲", sessionName:"甲", scope:conversationScope(route), providerName:route.providerName, model:route.modelName, created:1, capabilities:[], autoApprove:false, turns:[turn]};
  interruptPendingTurns(chat);
  assert.equal(chat.connectionId, "连接甲");
  assert.equal(turn.status, "stopped");
  assert.equal(turn.answer, "部分内容");
  assert.deepEqual(turn.notes.map(n => n.status), ["cancelled", "success"]);
});

test("允许自建 HTTP 网关并拒绝无效的提供商地址", () => {
  for (const endpoint of ["http://192.168.1.20:8080/v1/responses", "http://gateway.example/test?version=1"]) assert.equal(keyEndpoint(normalizeBaseUrl(endpoint), ""), endpoint);
  for (const endpoint of ["file:///tmp/test", "无效地址", "https://test:password@example.org"]) assert.throws(() => normalizeBaseUrl(endpoint));
});

test("提供商顺序、提示词、预设和各模型的思考选择跨启动保留", async () => {
  const { providers, saved } = setup();
  await providers.init();
  assert.equal(providers.settings.autoApprove, false);
  const model = { ...provider.models[0], contextLimit: 800000, thinkingLevels: ["high", "off"] };
  await providers.save({ ...provider, models: [model] }, new Map());
  await providers.save({ ...provider, id: "second" }, new Map());
  await providers.choose(providers.choices[0].value);
  await providers.reorder("second", "p");
  const preset = { id: "gpt", name:"GPT", ...normalizeProfile(model) };
  await providers.saveSettings({ prompt: "自定义提示", capabilities:["readCurrent"], autoApprove:true, presets:[preset] });
  await providers.chooseThinking("high");
  await providers.chooseThinking("max");
  const restart = setup(undefined, saved);
  await restart.providers.init();
  assert.equal(restart.providers.providers[0].id, "second");
  assert.equal(restart.providers.selected.route.contextLimit, 800000);
  assert.equal(restart.providers.thinking, "high");
  assert.deepEqual(restart.providers.settings, { prompt: "自定义提示", capabilities:["readCurrent"], autoApprove:true, presets:[preset] });
  assert.throws(() => normalizeProfile({ ...defaultProfile(), contextLimit: -1 }));
  assert.throws(() => normalizeSettings({ ...defaultAgentSettings(), presets: [preset, preset] }));
});

test("默认审批模式只应用于新对话，侧栏修改保存后跨重启保留", async () => {
  const { providers, chat, saved, calls } = setup(cmd => cmd === "ai_chat" ? { text: "完成", notes: [], inputTokens: null } : undefined);
  await Promise.all([providers.init(), chat.init()]);
  assert.equal(providers.settings.autoApprove, false);
  await chat.send(undefined, route, "首条", { ...options, capabilities: ["operateCurrent"], autoApprove: providers.settings.autoApprove });
  const first = chat.conversations[0];
  await providers.saveSettings({ ...providers.settings, autoApprove: true });
  await chat.send(first, route, "沿用已有对话", { ...options, autoApprove: providers.settings.autoApprove });
  await chat.send(undefined, route, "使用新默认值", { ...options, capabilities: ["operateOther"], autoApprove: providers.settings.autoApprove });
  const second = chat.conversations[0];
  await chat.setAutoApprove(first, true);
  await chat.send(first, route, "侧栏开启", options);
  await chat.setAutoApprove(first, false);
  await chat.send(first, route, "侧栏关闭", options);
  assert.deepEqual(calls.filter(c => c.command === "ai_chat").map(c => c.args.request.autoApprove), [false, false, true, true, false]);
  const restart = setup(undefined, saved);
  await Promise.all([restart.providers.init(), restart.chat.init()]);
  assert.equal(restart.providers.settings.autoApprove, true);
  assert.equal(restart.chat.conversations.find(c => c.id === first.id).autoApprove, false);
  assert.equal(restart.chat.conversations.find(c => c.id === second.id).autoApprove, true);
});

test("长对话分批通过同一模型摘要，排除失败轮次并保留全部原文", async () => {
  const shortRoute = { ...route, contextLimit: 1024 };
  const { chat, calls, saved } = setup((cmd, args) => cmd === "ai_chat" ? { text: args.request.prompt === options.prompt ? "最终回答" : "旧事实摘要" } : undefined);
  await chat.init();
  chat.conversations.push({ id:"历史", scope:conversationScope(shortRoute), connectionId:"连接甲", sessionName:"甲",
    providerName:route.providerName, model:route.modelName, created:1, capabilities:["readCurrent"], autoApprove:true, turns:[] });
  const record = chat.conversations[0];
  const receiver = { providerName:route.providerName, model:route.modelName, notes:[] };
  const first = { ...receiver, question:"原问题", answer:"内容".repeat(900), status:"complete", notice:"" };
  record.turns.push(first, {...receiver, question:"失败项",answer:"",status:"failed",notice:"错误"}, { ...receiver, question:"最近", answer:"答复", status:"complete", notice:"" });
  await chat.send(record, shortRoute, "继续", options);
  const requests = calls.filter(c => c.command === "ai_chat").map(c => c.args.request);
  assert.ok(requests.length > 2);
  for (const summary of requests.slice(0,-1)) {
    assert.deepEqual(summary.capabilities, []);
    assert.equal(summary.currentSessionId, "会话甲");
    assert.equal(summary.terminalScreen, null);
    assert.deepEqual(summary.otherSessionIds, []);
    assert.equal(summary.autoApprove, false);
    assert.equal(summary.endpoint, route.endpoint);
    assert.ok(!JSON.stringify(summary).includes("失败项"));
  }
  assert.deepEqual(requests.at(-1).messages.slice(-3).map(m => m.content), ["最近", "答复", "继续"]);
  assert.ok(JSON.stringify(requests.at(-1).messages).includes("旧事实摘要"));
  assert.deepEqual(record.turns[0], first);
  assert.deepEqual(saved.get("agentHistory").conversations[0].summary, record.summary);
  assert.ok(contextUsage(record, options.prompt, "", 1) < 1024);
  await assert.rejects(prepareContext(record, "满".repeat(1024), options.prompt, 1024, 0, async () => ""), /超过模型上下文/);
});
