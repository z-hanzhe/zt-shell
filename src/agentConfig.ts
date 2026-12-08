/** Agent 设置中的默认授权、模型参数与可复用预设。 */
export const CAPABILITIES = [
  { id: "readCurrent", label: "当前会话状态读取", detail: "允许模型按需查看当前 SSH 标签的终端可见文本、系统信息和性能指标" },
  { id: "operateCurrent", label: "当前会话命令执行", detail: "在当前服务器的独立 SSH 通道执行模型提交的任意命令" },
  { id: "readOther", label: "其他会话状态读取", detail: "按聊天中指定的目标，读取其他已连接会话的监控快照" },
  { id: "operateOther", label: "其他会话命令执行", detail: "向模型列出在线会话，在指定服务器的独立 SSH 通道执行任意命令" },
] as const;
export type Capability = NonNullable<(typeof CAPABILITIES)[number]>["id"];

export const THINKING_LEVELS = ["off", "minimal", "low", "medium", "high", "xhigh", "max"] as const;
export type ThinkingLevel = typeof THINKING_LEVELS[number];
export const DEFAULT_CAPABILITIES: Capability[] = ["readCurrent", "operateCurrent"];
export const DEFAULT_CONTEXT = 32_768;
export const MIN_CONTEXT = 1024;
export const MAX_CONTEXT = 4_000_000;
export const DEFAULT_PROMPT = "你是运行在 ZTShell 中的运维助手";

export interface ModelProfile { contextLimit: number; thinkingLevels: ThinkingLevel[] }
export interface ModelPreset extends ModelProfile { id: string; name: string }
export interface AgentSettings {
  prompt: string;
  capabilities: Capability[];
  /** 新对话是否跳过命令审批，默认关闭。 */
  autoApprove: boolean;
  presets: ModelPreset[];
}

/** 创建独立的模型草稿，预设与模型可以分别编辑。 */
export function defaultProfile(): ModelProfile {
  return { contextLimit: DEFAULT_CONTEXT, thinkingLevels: [] };
}

/** 尚未设置时使用的新对话偏好。 */
export function defaultAgentSettings(): AgentSettings {
  return { prompt: DEFAULT_PROMPT, capabilities: [...DEFAULT_CAPABILITIES], autoApprove: false, presets: [] };
}

/** 只声明本次选择的已知能力，并按照界面顺序去重。 */
export function normalizeCapabilities(values: readonly Capability[]): Capability[] {
  return CAPABILITIES.map(item => item.id).filter(id => values.includes(id));
}

/** 校验当前模型配置的上下文上限与思考级别。 */
export function normalizeProfile(profile: ModelProfile): ModelProfile {
  const { contextLimit, thinkingLevels } = profile;
  if (!Number.isSafeInteger(contextLimit) || contextLimit < MIN_CONTEXT || contextLimit > MAX_CONTEXT) {
    throw new Error(`上下文大小须为 ${MIN_CONTEXT} 至 ${MAX_CONTEXT} 之间的整数`);
  }
  return { contextLimit, thinkingLevels: THINKING_LEVELS.filter(level => thinkingLevels.includes(level)) };
}

/** 校验并复制非秘密设置，模型获得预设的副本，之后可以独立修改。 */
export function normalizeSettings(value: AgentSettings): AgentSettings {
  const prompt = value.prompt.trim();
  if (!prompt || prompt.length > 16_000) throw new Error("内置提示词须为 1 至 16000 个字符");
  const presets = value.presets.map(preset => ({ id: preset.id, name: preset.name.trim(), ...normalizeProfile(preset) }));
  if (presets.some(p => !p.name || !p.id) || new Set(presets.map(p => p.name)).size !== presets.length) {
    throw new Error("请为每个预设填写不同的名称");
  }
  return { prompt, capabilities: normalizeCapabilities(value.capabilities), autoApprove: value.autoApprove, presets };
}
