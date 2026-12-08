/** 供应商管理基础地址，模型通过稳定的 KEY 标识选择协议和接口路径。 */
import { normalizeProfile, type ModelProfile } from "./agentConfig";

export type AiProtocol = "chatCompletions" | "responses" | "anthropicMessages";
export const AI_PROTOCOLS = [
  { value: "chatCompletions", label: "OpenAI · Chat Completions", suffix: "/v1/chat/completions" },
  { value: "responses", label: "OpenAI · Responses", suffix: "/v1/responses" },
  { value: "anthropicMessages", label: "Anthropic · Messages", suffix: "/v1/messages" },
] as const;

export interface ProviderKey { id: string; name: string; protocol: AiProtocol; suffix: string; keyRef: string | null }
export interface ProviderModel extends ModelProfile { id: string; name: string; modelId: string; keyId: string }
export interface AiProvider { id: string; name: string; baseUrl: string; keys: ProviderKey[]; models: ProviderModel[] }
export interface AiRoute extends ModelProfile {
  providerId: string; providerName: string; modelName: string; modelId: string;
  keyId: string; protocol: AiProtocol; endpoint: string; keyRef: string | null;
}

/** 规范化供应商基础地址，只移除路径最后的 /v1，保留反向代理前缀。 */
export function normalizeBaseUrl(value: string): string {
  let url: URL;
  try { url = new URL(value.trim()); } catch { throw new Error("请填写完整的供应商地址"); }
  if (!["http:", "https:"].includes(url.protocol)) throw new Error("供应商地址须使用 HTTP 或 HTTPS");
  if (url.username || url.password) throw new Error("请在 KEY 中填写凭据，供应商地址不能包含用户名或密码");
  url.pathname = url.pathname.replace(/\/+$/, "").replace(/\/v1$/, "");
  if (url.pathname === "/" && !url.search && !url.hash) return url.href.slice(0, -1);
  return url.href;
}

/** 用供应商的主机和路径前缀拼接 KEY 后缀，支持自定义版本及查询参数。 */
export function keyEndpoint(baseUrl: string, suffix: string): string {
  const base = new URL(baseUrl);
  const path = suffix.trim();
  if (/^(?:[a-z][a-z\d+.-]*:|\/\/)/i.test(path) || path.includes("\\")) throw new Error("KEY 的 URL 后缀请填写相对路径");
  const result = new URL(base.href);
  result.pathname = base.pathname.replace(/\/+$/, "") + "/";
  const joined = path ? new URL("./" + path.replace(/^\/+/, ""), result) : base;
  if (!joined.search) joined.search = base.search;
  if (!joined.hash) joined.hash = base.hash;
  return joined.href;
}

/** 列出模型的实际请求目标。选择项使用配置标识，允许同一真实模型挂在不同 KEY 下。 */
export function modelChoices(provider: AiProvider) {
  return provider.models.map(model => {
    const key = provider.keys.find(item => item.id === model.keyId);
    if (!key) throw new Error(`请为模型「${model.name}」选择 KEY`);
    const route: AiRoute = { ...normalizeProfile(model), providerId: provider.id, providerName: provider.name, modelName: model.name, modelId: model.modelId,
      keyId: key.id, protocol: key.protocol, endpoint: keyEndpoint(provider.baseUrl, key.suffix), keyRef: key.keyRef };
    return { value: JSON.stringify([provider.id, model.id]), label: `${provider.name} · ${model.name}`, route };
  });
}

/** 只收集非秘密配置字段并验证行间引用，密码框中的文本不能进入配置文件。 */
export function normalizeProvider(value: AiProvider): AiProvider {
  const name = value.name.trim();
  if (!name) throw new Error("请填写提供商名称");
  const baseUrl = normalizeBaseUrl(value.baseUrl);
  const keys = value.keys.map(k => ({ id: k.id, name: k.name.trim(), protocol: k.protocol, suffix: k.suffix.trim(), keyRef: k.keyRef }));
  if (!keys.length || keys.some(k => !k.name || !AI_PROTOCOLS.some(p => p.value === k.protocol))) throw new Error("请填写 KEY 名称并选择协议");
  if (new Set(keys.map(k => k.name)).size !== keys.length) throw new Error("同一提供商下的 KEY 名称应当唯一");
  for (const k of keys) keyEndpoint(baseUrl, k.suffix);
  const models = value.models.map(m => ({ id: m.id, name: m.name.trim(), modelId: m.modelId.trim(), keyId: m.keyId, ...normalizeProfile(m) }));
  if (!models.length || models.some(m => !m.name || !m.modelId || new TextEncoder().encode(m.modelId).length > 256)) throw new Error("请填写模型显示名称和有效的真实 ID");
  if (models.some(m => !keys.some(k => k.id === m.keyId))) throw new Error("请为每个模型选择 KEY");
  return { id: value.id, name, baseUrl, keys, models };
}
