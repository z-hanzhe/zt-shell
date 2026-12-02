// @ts-nocheck

import "../scripts/test/register-ts-imports.mjs";
import assert from "node:assert/strict";
import test from "node:test";
import { createPinia, setActivePinia } from "pinia";
import { mockIPC } from "@tauri-apps/api/mocks";

const { exportConnectionFile, importConnectionFile } = await import("./connectionFiles.ts");
const { useConnectionsStore } = await import("./stores/connections.ts");
const { useProxiesStore } = await import("./stores/proxies.ts");

/** 构造两条连接，其中一条复用已有密码代理，另一条使用新代理。 */
function connectionFile() {
  const proxies = ["a", "b"].map((ref) => ({
    ref, name: ref, proxyType: "socks5", host: `${ref}.invalid`, port: 1080, username: "tester", password: "测试代理密码",
  }));
  const connections = proxies.map(({ ref }, order) => ({
    ref: `连接-${ref}`, name: `连接-${ref}`, host: "host.invalid", port: 22, username: "tester", authType: "password",
    password: "测试连接密码", privateKeyPath: null, passphrase: null, proxyRef: ref, remark: null, tunnels: [], parentRef: null, order,
  }));
  return JSON.stringify({ format: "ztshell-connections", version: 1, exportedAt: "2026-01-01T00:00:00Z", folders: [], connections, proxies });
}

/** 用隔离的 Store 和内存凭据测试文件操作，原生选择框由 IPC 结果代替。 */
async function setup({ content = connectionFile(), failConnectionSave = false, acceptSave = true } = {}) {
  setActivePinia(createPinia());
  globalThis.window = { crypto: globalThis.crypto };
  const existing = { id: "已有代理", name: "已有代理", proxyType: "socks5", host: "A.INVALID", port: 1080, username: "tester", hasPassword: true };
  const stores = new Map([[1, new Map()], [2, new Map([["proxies", [existing]]])]]);
  const credentials = new Map([[existing.id, "测试代理密码"]]);
  const calls = [];
  mockIPC((command, args) => {
    calls.push({ command, args });
    switch (command) {
      case "plugin:store|load": return args.path === "connections.json" ? 1 : 2;
      case "plugin:store|get": return [stores.get(args.rid).get(args.key), stores.get(args.rid).has(args.key)];
      case "plugin:store|set": stores.get(args.rid).set(args.key, args.value); return;
      case "plugin:store|save":
        if (failConnectionSave && args.rid === 1) {
          failConnectionSave = false;
          throw new Error("模拟连接保存失败");
        }
        return;
      case "credentials_check_many": return args.keys.map(({ id }) => credentials.has(id));
      case "credentials_match_many": return args.changes.map(({ id, value }) => credentials.get(id) === value);
      case "credentials_set_many":
        for (const { id, value } of args.changes) credentials.set(id, value);
        return;
      case "credentials_delete_many":
        for (const { id } of args.keys) credentials.delete(id);
        return;
      case "pick_connection_import_file": return content;
      case "save_connection_export_file": return acceptSave;
      default: throw new Error(`意外的测试命令：${command}`);
    }
  });
  const connections = useConnectionsStore();
  const proxies = useProxiesStore();
  await connections.init();
  await proxies.init();
  calls.length = 0;
  return { connections, proxies, existing, credentials, calls, stores };
}

test("取消选择导入文件时立即返回", async () => {
  const { calls } = await setup({ content: null });
  assert.equal(await importConnectionFile(), null);
  assert.deepEqual(calls.map(({ command }) => command), ["pick_connection_import_file"]);
});

test("取消原生保存框时不返回导出完成信息", async () => {
  const { calls } = await setup({ acceptSave: false });
  assert.equal(await exportConnectionFile({ kind: "all" }), null);
  assert.deepEqual(calls.map(({ command }) => command), ["save_connection_export_file"]);
});

test("导入复用匹配的凭据代理，导出只向原生层传凭据引用", async () => {
  const { calls, existing, connections, proxies } = await setup();
  const summary = await importConnectionFile();
  assert.equal(summary.connectionCount, 2);
  assert.equal(summary.addedProxyCount, 1);
  assert.equal(summary.reusedProxyCount, 1);
  const first = connections.connections[0];
  assert.equal(first.proxyId, existing.id);
  assert.equal(proxies.proxies.length, 2);
  assert.deepEqual(calls.find(({ command }) => command === "credentials_match_many").args.changes, [
    { kind: "proxyPassword", id: existing.id, value: "测试代理密码" },
  ]);
  const counts = await exportConnectionFile({ kind: "connection", id: first.id });
  assert.deepEqual(counts, { connectionCount: 1, folderCount: 0, proxyCount: 1 });
  const { content, credentialSources, defaultFileName } = calls.at(-1).args;
  const file = JSON.parse(content);
  assert.equal(file.connections[0].password, null);
  assert.equal(file.proxies[0].password, null);
  assert.deepEqual(credentialSources, {
    connections: [{ exportRef: first.id, sourceId: first.id }],
    proxies: [{ exportRef: existing.id, sourceId: existing.id }],
  });
  assert.match(defaultFileName, /^ztshell-连接-a-\d{8}\.json$/);
});

test("连接保存失败只撤销本批新增代理，再次导入仍可成功", async () => {
  const { existing, connections, proxies, credentials, stores } = await setup({ failConnectionSave: true });
  await assert.rejects(importConnectionFile(), /模拟连接保存失败/);
  assert.deepEqual(connections.connections, []);
  assert.deepEqual(proxies.proxies, [existing]);
  assert.deepEqual(stores.get(1).get("connections"), []);
  assert.deepEqual(stores.get(2).get("proxies"), [existing]);
  assert.deepEqual([...credentials], [[existing.id, "测试代理密码"]]);
  assert.equal((await importConnectionFile()).connectionCount, 2);
});
