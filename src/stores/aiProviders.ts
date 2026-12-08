/** 管理提供商元数据和当前模型选择，密钥由原生凭据库独立管理。 */
import { computed, ref } from "vue";
import { defineStore } from "pinia";
import { isTauri } from "@tauri-apps/api/core";
import { aiDeleteKey, aiSaveKey, loadLocalData, saveLocalData } from "../api";
import type { LocalDocuments } from "../localDocuments";
import { defaultAgentSettings, normalizeSettings, type AgentSettings, type ThinkingLevel } from "../agentConfig";
import { modelChoices, normalizeProvider, type AiProvider } from "../aiProvider";

export const useAiProviders = defineStore("aiProviders", () => {
  const providers = ref<AiProvider[]>([]);
  const preference = ref("");
  const settings = ref<AgentSettings>(defaultAgentSettings());
  const efforts = ref<Record<string, ThinkingLevel>>({});
  const ready = ref(false);
  const busy = ref(false);
  const error = ref("");
  let loading: Promise<void> | undefined;
  const choices = computed(() => providers.value.flatMap(modelChoices));
  const selected = computed(() => choices.value.find(c => c.value === preference.value) ?? choices.value[0]);

  const thinking = computed(() => {
    const choice = selected.value;
    if (!choice) return null;
    const saved = efforts.value[choice.value];
    return choice.route.thinkingLevels.includes(saved) ? saved : choice.route.thinkingLevels[0] ?? null;
  });

  /** 首次打开侧栏或设置时加载，失败后允许重试，浏览器预览只使用内存。 */
  function init(): Promise<void> {
    if (ready.value) return Promise.resolve();
    loading ??= (async () => {
      error.value = "";
      if (isTauri()) {
        const saved = await loadLocalData("agentConfig");
        providers.value = saved.providers;
        preference.value = saved.selection;
        settings.value = saved.agentSettings ?? defaultAgentSettings();
        efforts.value = saved.thinkingSelections;
      }
      ready.value = true;
    })().catch(reason => { error.value = `加载 AI 配置失败：${String(reason)}`; }).finally(() => { loading = undefined; });
    return loading;
  }

  /** 在原生层成功提交后更新内存中的提供商列表。 */
  async function commit(next: AiProvider[]): Promise<void> {
    if (isTauri()) await saveLocalData("agentConfig", { providers: next });
    providers.value = next;
  }

  /** 清理不再使用的凭据，失败时保留可见提示。 */
  async function release(keyRef: string): Promise<void> {
    try { await aiDeleteKey(keyRef); }
    catch { error.value = "配置已更新，本地密码库中的旧密钥清理失败"; }
  }

  /** 先分配改动的凭据，整份配置成功提交后再删除被替换或移除的凭据。 */
  async function save(value: AiProvider, changes: ReadonlyMap<string, string>): Promise<void> {
    if (!ready.value || busy.value) throw new Error("AI 配置尚未就绪");
    const next = normalizeProvider(value);
    const old = providers.value.find(p => p.id === next.id);
    const created: string[] = [];
    busy.value = true;
    error.value = "";
    try {
      for (const key of next.keys) {
        key.keyRef = old?.keys.find(k => k.id === key.id)?.keyRef ?? null;
        const change = changes.get(key.id)?.trim();
        if (change === undefined) continue;
        key.keyRef = null;
        if (change) {
          if (!isTauri()) throw new Error("请在桌面应用中保存 API 密钥");
          key.keyRef = await aiSaveKey(change);
          created.push(key.keyRef);
        }
      }
      await commit(old ? providers.value.map(p => p.id === old.id ? next : p) : [...providers.value, next]);
      for (const key of old?.keys ?? []) {
        if (key.keyRef && !next.keys.some(k => k.keyRef === key.keyRef)) await release(key.keyRef);
      }
    } catch (reason) {
      for (const ref of created) await release(ref);
      throw reason;
    } finally { busy.value = false; }
  }

  /** 删除配置，已保存的对话仍可从本机历史中查看。 */
  async function remove(id: string): Promise<void> {
    const old = providers.value.find(p => p.id === id);
    if (!ready.value || busy.value || !old) return;
    busy.value = true;
    error.value = "";
    try {
      await commit(providers.value.filter(p => p.id !== id));
      for (const key of old.keys) if (key.keyRef) await release(key.keyRef);
    } finally { busy.value = false; }
  }

  /** 统一串行保存偏好，成功后才更新内存。 */
  async function savePreference(changes: Partial<LocalDocuments["agentConfig"]>, apply: () => void): Promise<void> {
    if (!ready.value || busy.value) throw new Error("AI 配置尚未就绪");
    busy.value = true;
    error.value = "";
    try {
      if (isTauri()) await saveLocalData("agentConfig", changes);
      apply();
    } finally { busy.value = false; }
  }

  /** 保存内置提示词、新对话默认授权及模型预设。 */
  function saveSettings(value: AgentSettings): Promise<void> {
    const next = normalizeSettings(value);
    return savePreference({ agentSettings: next }, () => { settings.value = next; });
  }

  /** 仅接受当前列表中两个有效位置的排序操作。 */
  async function reorder(fromId: string, targetId: string): Promise<void> {
    const next = [...providers.value];
    const from = next.findIndex(p => p.id === fromId);
    const to = next.findIndex(p => p.id === targetId);
    if (from < 0 || to < 0 || from === to) return;
    next.splice(to, 0, next.splice(from, 1)[0]);
    await savePreference({ providers: next }, () => { providers.value = next; });
  }

  /** 为当前模型保存已声明支持的思考级别。 */
  async function chooseThinking(level: ThinkingLevel): Promise<void> {
    const choice = selected.value;
    if (!choice?.route.thinkingLevels.includes(level)) return;
    const next = { ...efforts.value, [choice.value]: level };
    try { await savePreference({ thinkingSelections: next }, () => { efforts.value = next; }); }
    catch (reason) { error.value = `保存思考级别失败：${String(reason)}`; }
  }

  /** 在配置持久化完成后切换模型，包含提供商标识以区分同名模型。 */
  async function choose(value: string): Promise<void> {
    if (busy.value || !choices.value.some(c => c.value === value)) return;
    try { await savePreference({ selection: value }, () => { preference.value = value; }); }
    catch { error.value = "保存模型选择失败"; }
  }

  return { providers, settings, ready, busy, error, choices, selected, thinking, init, save, remove, reorder, choose, chooseThinking, saveSettings };
});
