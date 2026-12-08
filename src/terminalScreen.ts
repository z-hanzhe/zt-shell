/** Agent 仅在发送获准读取的提问时，快照指定终端视口里实际显示的文字。 */
import type { Terminal } from "@xterm/xterm";
import type { InjectionKey } from "vue";

export interface TerminalScreen { sessionId: string; instanceId: string; text: string; truncated: boolean }
export type ReadTerminalScreen = (sessionId: string) => TerminalScreen | null;
export const terminalScreenReader: InjectionKey<ReadTerminalScreen> = Symbol("终端可见文本");
const MAX_SCREEN_BYTES = 16 * 1024;

/** 合并自动折行、略过宽字符的占位格，并以空格保留隐藏字符的显示宽度。 */
export function snapshotTerminal(term: Pick<Terminal, "rows" | "cols" | "buffer">, sessionId: string, instanceId: string): TerminalScreen {
  const buffer = term.buffer.active;
  const end = Math.min(buffer.viewportY + term.rows, buffer.length);
  const cell = buffer.getNullCell();
  const lines: string[] = [];
  for (let y = buffer.viewportY; y < end; y++) {
    const line = buffer.getLine(y);
    if (!line) break;
    let row = "";
    for (let x = 0; x < Math.min(term.cols, line.length); x++) {
      const current = line.getCell(x, cell);
      if (current && current.getWidth()) row += current.isInvisible() ? " ".repeat(current.getWidth()) : current.getChars() || " ";
    }
    if (line.isWrapped && lines.length) lines[lines.length - 1] += row;
    else lines.push(row);
  }
  const text = lines.map(line => line.trimEnd()).join("\n").trimEnd();
  const bytes = new TextEncoder().encode(text);
  let start = Math.max(0, bytes.length - MAX_SCREEN_BYTES);
  while ((bytes[start] & 0xc0) === 0x80) start++;
  return { sessionId, instanceId, text: start ? new TextDecoder().decode(bytes.subarray(start)) : text, truncated: start > 0 };
}
