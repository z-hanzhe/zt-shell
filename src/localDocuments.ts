/** 各个本地文档向业务层提供的当前格式，软件版本由原生层负责。 */
import type { AgentSettings, ThinkingLevel } from "./agentConfig";
import type { Conversation } from "./ai";
import type { AiProvider } from "./aiProvider";
import type { ConnectionConfig, ConnectionFolder, ProxyConfig, UpdatePreferences } from "./types";

/** 应用设置项 */
export interface AppSettings {
  /** 相对于系统 DPI 缩放的界面比例 */
  uiScale: number;
  /** 终端字号 */
  fontSize: number;
  /** 文本编辑器基础字号 */
  editorFontSize: number;
  /** 终端字体 */
  fontFamily: string;
  /** 光标闪烁 */
  cursorBlink: boolean;
  /** 本地下载目录 */
  downloadPath: string;
  /** 监控采集间隔（秒） */
  monitorInterval: number;
}

/** 传输面板路径列的显示偏好 */
export interface TransferPathColumns {
  /** 显示本地路径 */
  localPath: boolean;
  /** 显示远程路径 */
  remotePath: boolean;
}

/** 允许主窗口访问的业务文档。 */
export interface LocalDocuments {
  connections: { connections: ConnectionConfig[]; folders: ConnectionFolder[]; expandedFolderIds: string[] };
  proxies: { proxies: ProxyConfig[] };
  settings: { settings?: AppSettings; transferPathColumns?: TransferPathColumns };
  updater: { preferences?: UpdatePreferences; skippedVersion?: string };
  agentConfig: { providers: AiProvider[]; selection: string; thinkingSelections: Record<string, ThinkingLevel>; agentSettings?: AgentSettings };
  agentHistory: { conversations: Conversation[] };
}
