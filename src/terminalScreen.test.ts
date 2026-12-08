// @ts-nocheck
import assert from "node:assert/strict";
import test from "node:test";
import { createRequire } from "node:module";
import { snapshotTerminal } from "./terminalScreen.ts";

const { Terminal } = createRequire(import.meta.url)("@xterm/xterm");

/** 等待真实终端完成 ANSI 解析后再读取视口。 */
function write(term, source) { return new Promise(resolve => term.write(source, resolve)); }

test("两个同名标签独立读取各自视口，折行正确合并，隐藏单元格保持隐藏", async () => {
  const first = new Terminal({ cols: 10, rows: 4, allowProposedApi: true });
  const second = new Terminal({ cols: 30, rows: 4, allowProposedApi: true });
  try {
    await write(first, "旧输出\r\n下一行\r\nABCDEFGHIJ123\r\n文件甲\r\n$");
    await write(second, "文件乙\r\n\x1b[8m隐藏\x1b[0m可见");
    const a = snapshotTerminal(first, "标签甲", "实例甲");
    const b = snapshotTerminal(second, "标签乙", "实例乙");
    assert.equal(a.text, "ABCDEFGHIJ123\n文件甲\n$");
    assert.match(b.text, /文件乙/);
    assert.ok(!b.text.includes("隐藏") && !b.text.includes("文件甲"));
    assert.ok(b.text.includes("可见"));
    first.scrollToTop();
    assert.ok(snapshotTerminal(first, "标签甲", "实例甲").text.startsWith("旧输出"));
  } finally { first.dispose(); second.dispose(); }
});

test("备用屏按当前缓冲读取，超长视口在完整 UTF-8 字符边界截取", async () => {
  const term = new Terminal({ cols: 200, rows: 100, allowProposedApi:true });
  try {
    await write(term, "普通屏\x1b[?1049h\x1b[2J\x1b[H备用屏");
    assert.equal(snapshotTerminal(term,"a","i").text, "备用屏");
    await write(term, "界".repeat(7200));
    const screen = snapshotTerminal(term,"a","i");
    assert.equal(screen.truncated,true);
    assert.ok(!screen.text.includes("\uFFFD"));
    assert.ok(Buffer.byteLength(screen.text) <= 16 * 1024);
  } finally { term.dispose(); }
});
