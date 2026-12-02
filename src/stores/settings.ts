/**
 * 应用设置 store：终端、监控与下载相关偏好，持久化到本地
 */

import { defineStore } from "pinia";
import { ref } from "vue";
import { isTauri } from "@tauri-apps/api/core";
import { downloadDir } from "@tauri-apps/api/path";
import { load, type Store } from "@tauri-apps/plugin-store";
import { DEFAULT_UI_SCALE, normalizeUiScale } from "../uiScale";
import {
  DEFAULT_EDITOR_FONT_SIZE,
  normalizeEditorFontSize,
} from "../editorProtocol";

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

/** 生成默认设置 */
function defaults(downloadPath = ""): AppSettings {
  return {
    uiScale: DEFAULT_UI_SCALE,
    fontSize: 14,
    editorFontSize: DEFAULT_EDITOR_FONT_SIZE,
    fontFamily: '"Consolas", "Cascadia Mono", "Courier New", monospace',
    cursorBlink: true,
    downloadPath,
    monitorInterval: 3,
  };
}

/** 解析当前系统的标准下载目录，浏览器预览或系统不支持时返回空 */
async function resolveDefaultDownloadPath(): Promise<string> {
  if (!isTauri()) return "";
  try {
    return await downloadDir();
  } catch (error) {
    console.warn("读取系统下载目录失败", error);
    return "";
  }
}

/** 解析包含当前系统下载目录的完整默认设置 */
export async function createDefaultAppSettings(): Promise<AppSettings> {
  return defaults(await resolveDefaultDownloadPath());
}

const STORE_FILE = "settings.json";
const STORE_KEY = "settings";
const TRANSFER_PATH_COLUMNS_KEY = "transferPathColumns";

/** 校验并规范化当前版本的应用设置 */
function readCurrentSettings(value: AppSettings): AppSettings {
  if (
    typeof value.uiScale !== "number" ||
    typeof value.fontSize !== "number" ||
    typeof value.editorFontSize !== "number" ||
    typeof value.fontFamily !== "string" ||
    typeof value.cursorBlink !== "boolean" ||
    typeof value.downloadPath !== "string" ||
    typeof value.monitorInterval !== "number"
  ) {
    throw new Error("应用设置格式不正确");
  }
  return {
    ...value,
    uiScale: normalizeUiScale(value.uiScale),
    editorFontSize: normalizeEditorFontSize(value.editorFontSize),
    downloadPath: value.downloadPath.trim(),
  };
}

/** 校验当前版本的传输面板列设置 */
function readCurrentTransferPathColumns(value: TransferPathColumns): TransferPathColumns {
  if (typeof value.localPath !== "boolean" || typeof value.remotePath !== "boolean") {
    throw new Error("传输面板列设置格式不正确");
  }
  return value;
}

export const useSettingsStore = defineStore("settings", () => {
  /** 当前设置 */
  const settings = ref<AppSettings>(defaults());
  /** 路径列默认全部显示，独立于常规设置表单保存 */
  const transferPathColumns = ref<TransferPathColumns>({ localPath: true, remotePath: true });

  let store: Store | null = null;
  /** 串行保存路径列偏好，避免快速切换时旧状态覆盖新状态 */
  let pathColumnSaveQueue: Promise<void> = Promise.resolve();

  /** 加载设置 */
  async function init() {
    const defaultSettings = await createDefaultAppSettings();
    settings.value = defaultSettings;
    store = await load(STORE_FILE, { defaults: {}, autoSave: true });
    const savedPathColumns = await store.get<TransferPathColumns>(TRANSFER_PATH_COLUMNS_KEY);
    transferPathColumns.value = savedPathColumns
      ? readCurrentTransferPathColumns(savedPathColumns)
      : { localPath: true, remotePath: true };
    const saved = await store.get<AppSettings>(STORE_KEY);
    if (saved) settings.value = readCurrentSettings(saved);
  }

  /** 更新并持久化设置 */
  async function update(next: AppSettings) {
    const normalized = {
      ...next,
      uiScale: normalizeUiScale(next.uiScale),
      editorFontSize: normalizeEditorFontSize(next.editorFontSize),
      downloadPath: next.downloadPath.trim(),
    };
    if (store) {
      await store.set(STORE_KEY, normalized);
      await store.save();
    }
    settings.value = normalized;
  }

  /** 立即切换路径列显示状态，并按操作顺序持久化 */
  async function toggleTransferPathColumn(key: keyof TransferPathColumns): Promise<void> {
    const next = { ...transferPathColumns.value, [key]: !transferPathColumns.value[key] };
    transferPathColumns.value = next;
    const currentStore = store;
    if (!currentStore) return;
    const operation = pathColumnSaveQueue.then(async () => {
      await currentStore.set(TRANSFER_PATH_COLUMNS_KEY, next);
      await currentStore.save();
    });
    pathColumnSaveQueue = operation.catch(() => undefined);
    await operation;
  }

  return { settings, transferPathColumns, init, update, toggleTransferPathColumn };
});
