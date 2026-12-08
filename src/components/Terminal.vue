<script setup lang="ts">
/**
 * SSH 终端组件：封装 xterm，负责渲染远端输出并回传用户输入，
 * 提供右键菜单（复制/粘贴/查找/全选/清空缓存）、查找高亮与 clear 软清屏
 */
import { onBeforeUnmount, onMounted, reactive, ref, shallowRef, watch } from "vue";
import { Terminal } from "@xterm/xterm";
import { FitAddon } from "@xterm/addon-fit";
import { SearchAddon } from "@xterm/addon-search";
import "@xterm/xterm/css/xterm.css";
import { Channel } from "@tauri-apps/api/core";
import { listen, type UnlistenFn } from "@tauri-apps/api/event";
import { getCurrentWebview } from "@tauri-apps/api/webview";
import { readText, writeText } from "@tauri-apps/plugin-clipboard-manager";
import Icon from "./Icon.vue";
import AppDialog from "./AppDialog.vue";
import { terminalOpen, terminalWrite, terminalResize, pathIsDir, transferUpload } from "../api";
import { snapshotTerminal, type TerminalScreen } from "../terminalScreen";
import { useSettingsStore } from "../stores/settings";
import { useEscClose } from "../composables/useEscClose";

const props = defineProps<{
  /** 会话标识 */
  sessionId: string;
  /** 会话是否已连接（连接成功后再开启终端） */
  connected: boolean;
  /** 是否允许当前会话使用 SFTP 上传 */
  sftpEnabled: boolean;
  /** 该终端是否为当前激活选项卡（用于未读输出提示与自动聚焦） */
  active?: boolean;
}>();

const emit = defineEmits<{
  /** 连接被关闭（远端 exit、网络断开等），供上层更新选项卡状态 */
  (e: "closed"): void;
  /** 未激活时收到新输出，供上层显示未读提示 */
  (e: "activity"): void;
}>();

// 未激活时收到输出只提示一次，激活后重置，避免每个数据块都触发事件
let activityNotified = false;

const settings = useSettingsStore();

/** 终端挂载容器 */
const container = ref<HTMLDivElement>();
// 终端实例存于 shallowRef，避免被 Vue 响应式代理干扰内部实现
const term = shallowRef<Terminal>();
let fitAddon: FitAddon;
let searchAddon: SearchAddon;
let unlistenClose: UnlistenFn | null = null;
let resizeObserver: ResizeObserver | null = null;
let opened = false;
let instanceId = "";
let channelGeneration = 0;
// 原地重连期间抑制旧通道关闭事件，避免误将刚重连的会话标记为掉线
let suppressClose = false;
let pwdBuffer = "";
let terminalCommandQueue: Promise<void> = Promise.resolve();
const textEncoder = new TextEncoder();
const outputDecoder = new TextDecoder();
const pendingPwdRequests = new Map<string, (path: string) => void>();

/** 右键菜单状态 */
const contextMenu = reactive({ open: false, x: 0, y: 0 });
/** 查找栏状态 */
const search = reactive({ open: false, keyword: "", current: 0, total: 0 });
/** 查找输入框引用 */
const searchInput = ref<HTMLInputElement>();

// 菜单优先消费 Escape，关闭后归还终端焦点；模态弹窗仍优先处理。
useEscClose(
  () => contextMenu.open,
  () => {
    closeContextMenu();
    term.value?.focus();
  },
  () => -1
);

/** 系统文件拖入终端上传的悬停提示（仅单文件时显示） */
const dropHover = ref(false);
/** 系统文件拖拽事件反注册函数 */
let unlistenDragDrop: (() => void) | null = null;
// 记录当前拖拽是否为单文件（over 事件不带 paths，需在 enter 时判定后沿用）
let dragSingleFile = false;

/** 上传相关弹窗状态（复用 AppDialog，风格与文件管理一致） */
const uploadDialog = reactive<{
  open: boolean;
  type: "info" | "confirm";
  title: string;
  message: string;
  confirmText: string;
  confirmDanger: boolean;
  resolve?: (value: boolean) => void;
}>({ open: false, type: "info", title: "", message: "", confirmText: "确定", confirmDanger: false });

/** 显示覆盖确认弹窗，返回用户是否确认 */
function confirmOverwrite(message: string): Promise<boolean> {
  return new Promise((resolve) => {
    Object.assign(uploadDialog, {
      open: true,
      type: "confirm",
      title: "覆盖确认",
      message,
      confirmText: "覆盖",
      confirmDanger: true,
      resolve,
    });
  });
}

/** 显示纯提示弹窗（拒绝上传、上传失败等，仅一个确定按钮） */
function showUploadInfo(title: string, message: string) {
  Object.assign(uploadDialog, {
    open: true,
    type: "info",
    title,
    message,
    confirmText: "确定",
    confirmDanger: false,
    resolve: undefined,
  });
}

/** 上传弹窗确认 */
function onUploadDialogConfirm() {
  const resolve = uploadDialog.resolve;
  uploadDialog.open = false;
  resolve?.(true);
}

/** 上传弹窗取消 */
function onUploadDialogCancel() {
  const resolve = uploadDialog.resolve;
  uploadDialog.open = false;
  resolve?.(false);
}

/** 查找高亮配色（命中蓝框、当前项橙底） */
const searchDecorations = {
  matchBackground: "#3b4a6b",
  matchBorder: "#7aa2f7",
  matchOverviewRuler: "#7aa2f7",
  activeMatchBackground: "#e0af68",
  activeMatchBorder: "#e0af68",
  activeMatchColorOverviewRuler: "#e0af68",
};

/**
 * xterm 主题：Tokyo Night 配色
 * 完整 16 色 ANSI 调色板，使 ls --color、日志高亮等 ANSI 转义色正确渲染
 * 背景用不透明纯色，WebView 下透明会渲染成纯黑
 */
const theme = {
  background: "#1a1b26",
  foreground: "#c0caf5",
  cursor: "#c0caf5",
  cursorAccent: "#1a1b26",
  selectionBackground: "#28344a",
  // 标准色
  black: "#15161e",
  red: "#f7768e",
  green: "#9ece6a",
  yellow: "#e0af68",
  blue: "#7aa2f7",
  magenta: "#bb9af7",
  cyan: "#7dcfff",
  white: "#a9b1d6",
  // 亮色
  brightBlack: "#414868",
  brightRed: "#f7768e",
  brightGreen: "#9ece6a",
  brightYellow: "#e0af68",
  brightBlue: "#7aa2f7",
  brightMagenta: "#bb9af7",
  brightCyan: "#7dcfff",
  brightWhite: "#c0caf5",
};

/** 将路径转为 POSIX shell 单引号参数 */
function shellQuote(value: string): string {
  return `'${value.replace(/'/g, `'"'"'`)}'`;
}

/** 将终端开启、输入与尺寸变更串行发送，保持远端处理顺序 */
function enqueueTerminalCommand(command: () => Promise<void>): Promise<void> {
  const result = terminalCommandQueue.then(command);
  terminalCommandQueue = result.catch(() => {});
  return result;
}

/** 按序写入终端字节 */
function writeToTerminal(data: string): Promise<void> {
  const bytes = Array.from(textEncoder.encode(data));
  return enqueueTerminalCommand(() => terminalWrite(props.sessionId, bytes));
}

/** 从输出中捕获专用 OSC 当前目录标记 */
function capturePwdMarkers(bytes: Uint8Array) {
  const text = outputDecoder.decode(bytes, { stream: true });
  pwdBuffer = (pwdBuffer + text).slice(-4096);
  const marker = /\x1b\]6973;ZTSHELL_PWD=([^:]+):([^\x07]*)\x07/g;
  let match: RegExpExecArray | null;
  while ((match = marker.exec(pwdBuffer))) {
    pendingPwdRequests.get(match[1])?.(match[2]);
    pendingPwdRequests.delete(match[1]);
  }
  if (!pwdBuffer.includes("\x1b]")) pwdBuffer = "";
}

/**
 * 创建终端输出的有序二进制 Channel：原始字节直接交给 xterm，
 * 并在捕获目录标记的同时，为未激活选项卡首个输出触发一次未读提示
 */
function createDataChannel(t: Terminal, generation: number): Channel<ArrayBuffer> {
  return new Channel<ArrayBuffer>((payload) => {
    if (generation !== channelGeneration) return;
    const bytes = new Uint8Array(payload);
    capturePwdMarkers(bytes);
    t.write(bytes);
    // 非激活选项卡收到输出时提示一次未读，效仿 xshell 叹号提示
    if (!props.active && !activityNotified) {
      activityNotified = true;
      emit("activity");
    }
  });
}

/** 打开输出通道后将当前视口绑定到原生连接实例。 */
async function openChannel(t: Terminal): Promise<void> {
  const generation = ++channelGeneration;
  instanceId = "";
  const id = await terminalOpen(props.sessionId, t.cols, t.rows, createDataChannel(t, generation));
  if (generation === channelGeneration) instanceId = id;
}

/** 提取当前选项卡已呈现的文本，供本轮用户授权的状态工具读取。 */
function readScreen(): TerminalScreen | null {
  if (!props.connected || !instanceId || !term.value || suppressClose) return null;
  return snapshotTerminal(term.value, props.sessionId, instanceId);
}

/** 初始化终端并绑定事件 */
async function setup() {
  if (!container.value || opened) return;
  opened = true;

  const t = new Terminal({
    fontFamily: settings.settings.fontFamily,
    fontSize: settings.settings.fontSize,
    lineHeight: 1.25,
    letterSpacing: 0,
    cursorBlink: settings.settings.cursorBlink,
    theme,
    scrollback: 5000,
    // clear 的 ESC[2J 将当前屏推入回滚区，配合下方拦截 ESC[3J 完整保留历史
    scrollOnEraseInDisplay: true,
    // SearchAddon 的 decorations 高亮依赖 registerDecoration（proposed API）
    allowProposedApi: true,
  });
  fitAddon = new FitAddon();
  searchAddon = new SearchAddon();
  t.loadAddon(fitAddon);
  t.loadAddon(searchAddon);
  t.open(container.value);
  fitAddon.fit();
  term.value = t;

  // 仅在主屏拦截 ESC[3J 以保留回滚历史，备用屏与其他清屏序列走 xterm 原生处理
  t.parser.registerCsiHandler({ final: "J" }, (params) => {
    if (params[0] === 3 && t.buffer.active.type === "normal") return true;
    return false;
  });

  // 查找结果变化时更新计数
  searchAddon.onDidChangeResults((e) => {
    search.total = e.resultCount;
    search.current = e.resultCount === 0 ? 0 : e.resultIndex + 1;
  });

  // 快捷键：Ctrl+Shift+C/V/F/A、F3 与有选区时 Alt+Insert，拦截后跳过终端原始按键输入
  t.attachCustomKeyEventHandler((event) => {
    if (event.type !== "keydown") return true;
    if (
      event.key === "F3" &&
      !event.ctrlKey &&
      !event.metaKey &&
      !event.altKey &&
      !event.shiftKey
    ) {
      event.preventDefault();
      if (search.open && search.keyword) findNext();
      else openSearch();
      return false;
    }
    if (
      event.altKey &&
      !event.ctrlKey &&
      !event.metaKey &&
      !event.shiftKey &&
      event.key === "Insert" &&
      t.getSelection()
    ) {
      event.preventDefault();
      copyAndPasteSelection().catch(() => {});
      return false;
    }
    if (event.ctrlKey && event.shiftKey) {
      const key = event.key.toLowerCase();
      if (key === "c") {
        event.preventDefault();
        copySelection();
        return false;
      }
      if (key === "v") {
        event.preventDefault();
        pasteClipboard();
        return false;
      }
      if (key === "f") {
        event.preventDefault();
        openSearch();
        return false;
      }
      if (key === "a") {
        event.preventDefault();
        t.selectAll();
        return false;
      }
    }
    // 查找栏打开时 Esc 关闭查找
    if (event.key === "Escape" && search.open) {
      closeSearch();
      return false;
    }
    return true;
  });

  const closeEvent = `terminal://close//${props.sessionId}`;
  unlistenClose = await listen(closeEvent, () => {
    // 重连过程中旧通道会发出关闭事件，此时不提示也不上报，避免误标记掉线
    if (suppressClose) return;
    t.write("\r\n\x1b[33m[连接已关闭]\x1b[0m\r\n");
    // 通知上层将选项卡状态置为断开，更新绿点
    emit("closed");
  });

  // 用户输入回传后端
  t.onData((data) => {
    writeToTerminal(data).catch(() => {});
  });

  // 尺寸变更与输入共用队列，防止旧尺寸覆盖新尺寸或滚动输入抢先到达远端
  t.onResize(({ cols, rows }) => {
    enqueueTerminalCommand(() => terminalResize(props.sessionId, cols, rows)).catch((error) => {
      console.warn("同步终端尺寸失败", error);
    });
  });

  await enqueueTerminalCommand(() => openChannel(t));

  // 尺寸自适应
  resizeObserver = new ResizeObserver(() => doFit());
  resizeObserver.observe(container.value);

  // 终端就绪后若为激活选项卡则自动聚焦，打开会话即可直接输入
  if (props.active) requestAnimationFrame(() => t.focus());
}

/** 适配容器尺寸，实际行列变化由 onResize 按序同步到后端 */
function doFit() {
  if (!term.value || !fitAddon || !container.value) return;
  // 容器不可见（display:none）时尺寸为 0，跳过以免 fit 成 0 行导致视口错乱
  if (container.value.offsetHeight === 0 || container.value.offsetWidth === 0) {
    return;
  }
  try {
    fitAddon.fit();
  } catch {
    // 容器不可见时忽略
  }
}

/**
 * 选项卡重新激活时调用：重新适配尺寸并刷新 xterm 视口
 * 修复隐藏（display:none）后再显示时滚动条错位、需手动滚到顶部才恢复的问题
 */
function activate() {
  // 激活后重置未读提示标记，允许下次切走时再次提示
  activityNotified = false;
  if (!term.value) return;
  // 等布局生效后再刷新，确保容器已有真实尺寸
  requestAnimationFrame(() => {
    doFit();
    const t = term.value;
    if (!t) return;
    // 强制重绘全部可见行并滚动到底部，同步视口滚动状态
    t.refresh(0, t.rows - 1);
    t.scrollToBottom();
    // 自动聚焦终端，打开/切换会话后可直接输入
    t.focus();
  });
}

/**
 * 在保留现有 xterm 缓冲（历史输出）的前提下重开后端终端通道，
 * 用于网络波动等场景下的原地重连
 */
async function reopen() {
  const t = term.value;
  if (!t) {
    // 终端尚未初始化（罕见），退回常规启动流程
    startTerminal();
    return;
  }
  activityNotified = false;
  // 抑制旧通道断开引发的关闭提示与掉线上报
  suppressClose = true;
  t.write("\r\n\x1b[33m[正在重连…]\x1b[0m\r\n");
  try {
    await enqueueTerminalCommand(() => openChannel(t));
    doFit();
    t.focus();
  } catch (error) {
    const message = error instanceof Error ? error.message : String(error);
    t.write(`\r\n\x1b[31m[重连失败：${message}]\x1b[0m\r\n`);
  } finally {
    // 新通道已建立，恢复后续真实断开的响应
    suppressClose = false;
  }
}

/** 复制当前选中内容到剪贴板（走原生剪贴板，避免 WebView 权限弹窗） */
async function copySelection() {
  const text = term.value?.getSelection();
  if (!text) return;
  try {
    await writeText(text);
  } catch {
    // 剪贴板不可用时忽略
  }
}

/**
 * 将当前选区复制到系统剪贴板，并把同一内容立即写入终端
 * 经 xterm paste 归一化换行，避免多行内容产生空行
 */
async function copyAndPasteSelection() {
  const text = term.value?.getSelection();
  if (!text) return;
  try {
    await writeText(text);
  } catch {
    // 剪贴板不可用不影响选区内容继续写入终端
  }
  term.value?.paste(text);
}

/**
 * 从剪贴板粘贴到终端（走原生剪贴板，避免 WebView 权限弹窗）
 *
 * 必须交由 xterm paste 处理而非直接写字节：它会把 \r\n 归一化为 \r
 * 并按终端当前模式补上括号粘贴标记，否则 Windows 剪贴板的多行内容
 * 会因 \r\n 被 PTY 当成两次换行而每行之间多出空行
 */
async function pasteClipboard() {
  try {
    const text = await readText();
    if (text) term.value?.paste(text);
  } catch {
    // 剪贴板为空或不可用时忽略
  }
}

/** 全选终端内容 */
function selectAll() {
  term.value?.selectAll();
}

/** 清空终端屏幕与回滚缓存区 */
function clearBuffer() {
  term.value?.clear();
}

/** 打开查找栏 */
function openSearch() {
  search.open = true;
  requestAnimationFrame(() => {
    searchInput.value?.focus();
    searchInput.value?.select();
  });
}

/** 关闭查找栏并清除高亮 */
function closeSearch() {
  search.open = false;
  search.keyword = "";
  search.current = 0;
  search.total = 0;
  searchAddon?.clearDecorations();
  term.value?.focus();
}

/** 执行查找：向后查找下一处 */
function findNext() {
  if (!search.keyword) {
    searchAddon?.clearDecorations();
    return;
  }
  searchAddon?.findNext(search.keyword, { decorations: searchDecorations });
}

/** 执行查找：向前查找上一处 */
function findPrevious() {
  if (!search.keyword) return;
  searchAddon?.findPrevious(search.keyword, { decorations: searchDecorations });
}

/** 关键字变化时从头增量查找 */
function onSearchInput() {
  if (!search.keyword) {
    searchAddon?.clearDecorations();
    search.current = 0;
    search.total = 0;
    return;
  }
  searchAddon?.findNext(search.keyword, { decorations: searchDecorations, incremental: true });
}

/** 打开右键菜单（边缘收敛不超出视口） */
function onContextMenu(event: MouseEvent) {
  event.preventDefault();
  const MENU_W = 152;
  const MENU_H = menuItems.length * 24 + 8;
  contextMenu.open = true;
  contextMenu.x = Math.min(event.clientX, window.innerWidth - MENU_W - 8);
  contextMenu.y = Math.min(event.clientY, window.innerHeight - MENU_H - 8);
}

/** 关闭右键菜单 */
function closeContextMenu() {
  contextMenu.open = false;
}

/** 右键菜单项：快捷键统一通过悬停提示说明 */
const menuItems = [
  { action: "copy", label: "复制", tooltip: "Ctrl + Shift + C / Ctrl + Insert" },
  { action: "paste", label: "粘贴", tooltip: "Ctrl + Shift + V / Shift + Insert" },
  { action: "find", label: "查找", tooltip: "Ctrl + Shift + F / F3" },
  { action: "selectAll", label: "全选", tooltip: "Ctrl + Shift + A" },
  { action: "clear", label: "清空屏幕缓存区", tooltip: "" },
] as const;

/** 执行右键菜单动作，操作完成后焦点归还终端便于继续输入 */
function runMenuAction(action: (typeof menuItems)[number]["action"]) {
  closeContextMenu();
  switch (action) {
    case "copy":
      copySelection();
      break;
    case "paste":
      pasteClipboard();
      break;
    case "find":
      openSearch();
      return;
    case "selectAll":
      selectAll();
      break;
    case "clear":
      clearBuffer();
      break;
  }
  term.value?.focus();
}

/** 点击任意非菜单区域关闭右键菜单 */
function onGlobalPointerDown(event: PointerEvent) {
  if (!contextMenu.open) return;
  const target = event.target as HTMLElement;
  if (target.closest(".term-context-menu")) return;
  closeContextMenu();
}

/** 将交互终端当前目录切换到指定路径 */
function cdTo(path: string) {
  if (!term.value || !props.connected) return Promise.resolve();
  return writeToTerminal(`cd -- ${shellQuote(path)}\r`);
}

/** 请求交互终端回传当前目录 */
function requestCwd(): Promise<string> {
  if (!term.value || !props.connected) return Promise.reject(new Error("终端未连接"));
  const token = `${Date.now()}-${Math.random().toString(36).slice(2)}`;
  return new Promise((resolve, reject) => {
    const timer = window.setTimeout(() => {
      pendingPwdRequests.delete(token);
      reject(new Error("获取终端路径超时"));
    }, 3000);
    pendingPwdRequests.set(token, (path) => {
      window.clearTimeout(timer);
      resolve(path || "/");
    });
    writeToTerminal(`printf '\\033]6973;ZTSHELL_PWD=${token}:%s\\007' "$PWD"\r`).catch((e) => {
      window.clearTimeout(timer);
      pendingPwdRequests.delete(token);
      reject(e);
    });
  });
}

/** 判断窗口物理坐标是否落在终端区域内 */
function isInTerminal(position: { x: number; y: number }): boolean {
  const rect = container.value?.getBoundingClientRect();
  if (!rect) return false;
  // Tauri 拖拽事件坐标为物理像素，需按缩放比转换为 CSS 像素
  const scale = window.devicePixelRatio || 1;
  const x = position.x / scale;
  const y = position.y / scale;
  return x >= rect.left && x <= rect.right && y >= rect.top && y <= rect.bottom;
}

/**
 * 处理拖入终端的文件：仅允许单个文件（多文件与文件夹拒绝），
 * 上传至终端当前所在目录，目标存在同名文件时弹窗确认覆盖
 */
async function handleFileDrop(paths: string[]) {
  if (!props.connected) return;
  if (!props.sftpEnabled) {
    showUploadInfo("无法上传", "SFTP 功能未开启");
    return;
  }
  if (paths.length !== 1) {
    showUploadInfo("无法上传", "仅支持拖拽单个文件上传，请勿一次拖入多个文件");
    return;
  }
  const localPath = paths[0];
  try {
    // 文件夹不允许上传
    if (await pathIsDir(localPath)) {
      showUploadInfo("无法上传", "仅支持拖拽单个文件上传，不支持文件夹");
      return;
    }
    // 取终端当前目录作为上传目标
    const remoteDir = await requestCwd();
    let overwrite = false;
    for (;;) {
      const result = await transferUpload(props.sessionId, [localPath], remoteDir, true, overwrite);
      if (result.existNames.length > 0) {
        const name = result.existNames[0];
        if (!(await confirmOverwrite(`目标目录已存在同名文件 [ ${name} ] ，是否覆盖？`))) return;
        overwrite = true;
        continue;
      }
      break;
    }
  } catch (e) {
    const message = e instanceof Error ? e.message : String(e);
    showUploadInfo("上传失败", message);
  }
}

/** 启动终端并在当前终端内显示初始化错误 */
function startTerminal() {
  setup().catch((error) => {
    const message = error instanceof Error ? error.message : String(error);
    term.value?.write(`\r\n\x1b[31m[终端启动失败：${message}]\x1b[0m\r\n`);
  });
}

// 连接成功后再初始化终端
watch(
  () => props.connected,
  (v) => {
    if (v) startTerminal();
  }
);

onMounted(async () => {
  window.addEventListener("pointerdown", onGlobalPointerDown);
  if (props.connected) startTerminal();
  // 注册系统文件拖入上传（仅 Tauri 环境有效，浏览器预览下静默失败）
  try {
    unlistenDragDrop = await getCurrentWebview().onDragDropEvent((event) => {
      const payload = event.payload;
      // 仅处理落在本终端区域内的拖拽，未连接或非激活选项卡不响应
      if (!props.connected || !props.active) {
        dropHover.value = false;
        return;
      }
      if (payload.type === "enter") {
        // 仅单文件拖拽显示悬停提示（多文件时不提示，落下再拒绝）
        dragSingleFile = payload.paths.length === 1;
        dropHover.value = isInTerminal(payload.position) && dragSingleFile;
      } else if (payload.type === "over") {
        dropHover.value = isInTerminal(payload.position) && dragSingleFile;
      } else if (payload.type === "drop") {
        const inside = isInTerminal(payload.position);
        dropHover.value = false;
        if (inside && payload.paths.length > 0) handleFileDrop(payload.paths);
      } else {
        dropHover.value = false;
      }
    });
  } catch (e) {
    console.warn("注册终端文件拖拽失败（可能非 Tauri 环境）", e);
  }
});

onBeforeUnmount(() => {
  instanceId = "";
  channelGeneration++;
  resizeObserver?.disconnect();
  unlistenClose?.();
  unlistenDragDrop?.();
  window.removeEventListener("pointerdown", onGlobalPointerDown);
  term.value?.dispose();
  pendingPwdRequests.clear();
});

// 暴露刷新方法供父组件在切换选项卡后调用
defineExpose({ fit: doFit, activate, reopen, cdTo, requestCwd, readScreen });
</script>

<template>
  <div class="terminal-wrap">
    <div ref="container" class="terminal-body" @contextmenu="onContextMenu"></div>

    <!-- 查找栏 -->
    <div v-if="search.open" class="term-search" @keydown.stop>
      <input
        ref="searchInput"
        v-model="search.keyword"
        class="ts-input"
        placeholder="查找"
        @input="onSearchInput"
        @keydown.f3.prevent="findNext"
        @keydown.enter.prevent="$event.shiftKey ? findPrevious() : findNext()"
        @keydown.esc.prevent="closeSearch"
      />
      <span class="ts-count">{{ search.total ? `${search.current}/${search.total}` : "无结果" }}</span>
      <button class="ts-btn" title="上一个 (Shift+Enter)" @click="findPrevious">
        <Icon name="arrowUp" :size="13" />
      </button>
      <button class="ts-btn" title="下一个 (Enter)" @click="findNext">
        <Icon name="arrowDown" :size="13" />
      </button>
      <button class="ts-btn" title="关闭 (Esc)" @click="closeSearch">
        <Icon name="close" :size="13" />
      </button>
    </div>

    <!-- 右键菜单（与全局浅色菜单风格一致） -->
    <div
      v-if="contextMenu.open"
      class="term-context-menu"
      :style="{ left: `${contextMenu.x}px`, top: `${contextMenu.y}px` }"
      @click.stop
    >
      <button
        v-for="item in menuItems"
        :key="item.action"
        :title="item.tooltip || undefined"
        @click="runMenuAction(item.action)"
      >
        {{ item.label }}
      </button>
    </div>

    <!-- 拖拽单文件上传悬停提示 -->
    <div v-if="dropHover" class="term-drop-overlay">
      {{ sftpEnabled ? "松开鼠标上传到终端当前目录" : "SFTP 功能未开启" }}
    </div>

    <!-- 上传相关弹窗（覆盖确认 / 提示） -->
    <AppDialog
      :open="uploadDialog.open"
      :type="uploadDialog.type"
      :title="uploadDialog.title"
      :message="uploadDialog.message"
      :confirm-text="uploadDialog.confirmText"
      :confirm-danger="uploadDialog.confirmDanger"
      @confirm="onUploadDialogConfirm"
      @cancel="onUploadDialogCancel"
    />
  </div>
</template>

<style scoped>
.terminal-wrap {
  position: relative;
  width: 100%;
  height: 100%;
  background: #1a1b26;
  overflow: hidden;
}
.terminal-body {
  width: 100%;
  height: 100%;
}

/*
 * 终端留白放在 .xterm 自身而非外层容器：
 * 选区的 mousedown 绑定在 .xterm 上，且 xterm 换算坐标时会扣掉自身 padding
 * 并把越界值钳到最近的行列，故在留白区按下也能从行首正常框选；
 * 若把 padding 放到外层容器，留白区属于容器而非 .xterm，按下不触发选区
 */
.terminal-body :deep(.xterm) {
  width: 100%;
  height: 100%;
  box-sizing: border-box;
  padding: 6px 12px;
}
/* xterm.css 给 viewport 固定了纯黑底，会在留白处露出与终端底色不一致的黑边，置透明由外层统一着色 */
.terminal-body :deep(.xterm-viewport),
.terminal-body :deep(.xterm-scrollable-element) {
  background-color: transparent !important;
}

/* 拖拽单文件上传悬停提示：覆盖终端区域的虚线框 */
.term-drop-overlay {
  position: absolute;
  inset: 0;
  z-index: 15;
  display: flex;
  align-items: center;
  justify-content: center;
  border: 2px dashed #7aa2f7;
  background: rgba(122, 162, 247, 0.1);
  color: #c0caf5;
  font-size: 13px;
  pointer-events: none;
}

/* 查找栏：右上角浮层 */
.term-search {
  position: absolute;
  top: 8px;
  right: 16px;
  z-index: 20;
  display: flex;
  align-items: center;
  gap: 4px;
  padding: 5px 8px;
  border: 1px solid #2a2f45;
  border-radius: 6px;
  background: #1f2335;
  box-shadow: 0 4px 14px rgba(0, 0, 0, 0.4);
}
.ts-input {
  width: 160px;
  height: 24px;
  padding: 0 8px;
  border: 1px solid #33395a;
  border-radius: 4px;
  background: #16161e;
  color: #c0caf5;
  font-size: 12px;
  outline: none;
}
.ts-input:focus {
  border-color: #7aa2f7;
}
.ts-count {
  min-width: 44px;
  text-align: center;
  color: #8a94b8;
  font-size: 12px;
}
.ts-btn {
  display: inline-flex;
  align-items: center;
  justify-content: center;
  width: 24px;
  height: 24px;
  border: none;
  border-radius: 4px;
  background: transparent;
  color: #a9b1d6;
  cursor: pointer;
}
.ts-btn:hover {
  background: #2a2f45;
  color: #c0caf5;
}

/* 右键菜单：与文件管理等全局菜单同款浅色样式 */
.term-context-menu {
  position: fixed;
  z-index: 30;
  width: 152px;
  box-sizing: border-box;
  padding: 4px;
  border: 1px solid #b8c6d6;
  border-radius: 4px;
  background: #fff;
  box-shadow: 0 4px 14px rgba(0, 0, 0, 0.18);
}
.term-context-menu button {
  display: block;
  width: 100%;
  height: 24px;
  padding: 0 10px;
  border: none;
  border-radius: 3px;
  background: transparent;
  color: #333;
  font-size: 12px;
  text-align: left;
  cursor: pointer;
}
.term-context-menu button:hover {
  background: var(--row-hover);
  color: var(--accent);
}
</style>
