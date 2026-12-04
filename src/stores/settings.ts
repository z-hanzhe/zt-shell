/**
 * 应用设置 store：终端、监控与下载相关偏好，持久化到本地
 */

import { defineStore } from "pinia";
import { ref } from "vue";
import { isTauri } from "@tauri-apps/api/core";
import { downloadDir } from "@tauri-apps/api/path";
import type { AppSettings, TransferPathColumns } from "../localDocuments";
import { loadLocalData, saveLocalData } from "../api";
import { DEFAULT_UI_SCALE, normalizeUiScale } from "../uiScale";
import {
  DEFAULT_EDITOR_FONT_SIZE,
  normalizeEditorFontSize,
} from "../editorProtocol";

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

/** 加载和保存应用设置时使用相同的字号、缩放和路径规范。 */
function normalizeSettings(value: AppSettings): AppSettings {
  return {
    ...value,
    uiScale: normalizeUiScale(value.uiScale),
    editorFontSize: normalizeEditorFontSize(value.editorFontSize),
    downloadPath: value.downloadPath.trim(),
  };
}

export const useSettingsStore = defineStore("settings", () => {
  /** 当前设置 */
  const settings = ref<AppSettings>(defaults());
  /** 路径列默认全部显示，独立于常规设置表单保存 */
  const transferPathColumns = ref<TransferPathColumns>({ localPath: true, remotePath: true });

  let initialized = false;
  /** 串行保存路径列偏好，避免快速切换时旧状态覆盖新状态 */
  let pathColumnSaveQueue: Promise<void> = Promise.resolve();

  /** 加载设置 */
  async function init() {
    const defaultSettings = await createDefaultAppSettings();
    settings.value = defaultSettings;
    const data = await loadLocalData("settings");
    transferPathColumns.value = data.transferPathColumns ?? { localPath: true, remotePath: true };
    if (data.settings) settings.value = normalizeSettings(data.settings);
    initialized = true;
  }

  /** 更新并持久化设置 */
  async function update(next: AppSettings) {
    const normalized = normalizeSettings(next);
    if (initialized) await saveLocalData("settings", { settings: normalized });
    else if (isTauri()) throw new Error("应用设置尚未加载");
    settings.value = normalized;
  }

  /** 立即切换路径列显示状态，并按操作顺序持久化 */
  async function toggleTransferPathColumn(key: keyof TransferPathColumns): Promise<void> {
    const next = { ...transferPathColumns.value, [key]: !transferPathColumns.value[key] };
    transferPathColumns.value = next;
    if (!initialized) {
      if (isTauri()) throw new Error("应用设置尚未加载");
      return;
    }
    const operation = pathColumnSaveQueue.then(() => saveLocalData("settings", { transferPathColumns: next }));
    pathColumnSaveQueue = operation.catch(() => undefined);
    await operation;
  }

  return { settings, transferPathColumns, init, update, toggleTransferPathColumn };
});
