/** 连接文件操作。协调原生文件选择、凭据比对与两个 Store 的批量保存。 */
import { credentialsMatchMany, pickConnectionImportFile, saveConnectionExportFile } from "./api";
import {
  buildConnectionExport,
  createProxyConfigFingerprint,
  parseConnectionExport,
  planConnectionImport,
  serializeConnectionExport,
  type ConnectionExportProxyV1,
  type ConnectionExportScope,
  type ConnectionImportSummary,
  type ConnectionTransferSnapshot,
} from "./connectionTransfer";
import { useConnectionsStore } from "./stores/connections";
import { useProxiesStore } from "./stores/proxies";
import type { CredentialMatch, ProxyConfig } from "./types";
import { genId } from "./utils";

/** 通过 Rust 比较系统凭据，为含密码的导入代理查找可复用本地代理。 */
async function matchSavedProxies(
  imported: readonly ConnectionExportProxyV1[],
  existing: readonly ProxyConfig[]
): Promise<Map<string, string>> {
  const candidates = new Map<string, string[]>();
  for (const proxy of existing) {
    if (!proxy.hasPassword) continue;
    const key = createProxyConfigFingerprint(proxy, "endpoint");
    const ids = candidates.get(key);
    if (ids) ids.push(proxy.id);
    else candidates.set(key, [proxy.id]);
  }

  const comparisons: Array<{ ref: string; credential: CredentialMatch }> = [];
  for (const proxy of imported) {
    if (!proxy.password || (proxy.proxyType !== "socks5" && proxy.proxyType !== "http")) continue;
    for (const id of candidates.get(createProxyConfigFingerprint(proxy, "endpoint")) ?? []) {
      comparisons.push({ ref: proxy.ref, credential: { kind: "proxyPassword", id, value: proxy.password } });
    }
  }
  const matched = new Map<string, string>();
  if (comparisons.length) {
    const results = await credentialsMatchMany(comparisons.map((item) => item.credential));
    comparisons.forEach(({ ref, credential }, index) => {
      if (results[index] && !matched.has(ref)) matched.set(ref, credential.id);
    });
  }
  return matched;
}

/** 导入用户选择的文件，连接提交失败时撤销本次新增的代理。取消选择返回 null。 */
export async function importConnectionFile(): Promise<ConnectionImportSummary | null> {
  const connections = useConnectionsStore();
  const proxies = useProxiesStore();
  const content = await pickConnectionImportFile();
  if (content === null) return null;
  const file = parseConnectionExport(content);
  const matchedProxyIds = await matchSavedProxies(file.proxies, proxies.proxies);
  const plan = planConnectionImport(file, {
    connections: connections.connections,
    folders: connections.folders,
    proxies: proxies.proxies,
  }, { idFactory: genId, matchedProxyIds });

  const added = await proxies.importBatch(plan.proxies);
  try {
    await connections.importBatch(plan.connections, plan.folders, plan.rootOrderIds);
  } catch (error) {
    try {
      await proxies.rollbackImported(added);
    } catch (rollbackError) {
      throw new Error(`导入连接失败：${String(error)}；撤销新增代理失败：${String(rollbackError)}`);
    }
    throw error;
  }
  return plan.summary;
}

/** 生成不含路径分隔符的连接导出默认文件名。 */
function defaultExportFileName(scope: ConnectionExportScope, snapshot: ConnectionTransferSnapshot): string {
  const date = new Date().toISOString().slice(0, 10).replace(/-/g, "");
  if (scope.kind === "all") return `ztshell-connections-${date}.json`;
  const items = scope.kind === "connection" ? snapshot.connections : snapshot.folders;
  const sourceName = items.find((item) => item.id === scope.id)?.name;
  const safeName = (sourceName ?? scope.kind)
    .replace(/[\\/:*?"<>|]/g, "_")
    .replace(/[. ]+$/g, "")
    .slice(0, 48) || scope.kind;
  return `ztshell-${safeName}-${date}.json`;
}

/** 用户确认明文导出后调用。向原生层传递无秘密文档和凭据映射，取消保存返回 null。 */
export async function exportConnectionFile(scope: ConnectionExportScope) {
  const { connections, folders } = useConnectionsStore();
  const snapshot = { connections, folders, proxies: useProxiesStore().proxies };
  const file = buildConnectionExport(scope, snapshot);
  const saved = await saveConnectionExportFile(serializeConnectionExport(file), defaultExportFileName(scope, snapshot), {
    connections: file.connections.map(({ ref }) => ({ exportRef: ref, sourceId: ref })),
    proxies: file.proxies.map(({ ref }) => ({ exportRef: ref, sourceId: ref })),
  });
  if (!saved) return null;
  return {
    connectionCount: file.connections.length,
    folderCount: file.folders.length,
    proxyCount: file.proxies.length,
  };
}
