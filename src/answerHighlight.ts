/** 代码块共用一个按需创建的高亮线程，回复正文和滚动始终由界面线程处理。 */
let worker: Worker | undefined;
let unavailable = false;
let sequence = 0;
const pending = new Map<number, (html: string | null) => void>();

/** 线程不可用时结束所有等待，使对应的代码块继续显示原文。 */
function stopWorker(): void {
  unavailable = true;
  worker?.terminate();
  worker = undefined;
  for (const finish of pending.values()) finish(null);
  pending.clear();
}

/** 使用高亮库自带的语言或别名，返回值只包含库转义生成的代码标记。 */
export async function highlightAnswer(source: string, language: string): Promise<string | null> {
  if (unavailable || !language || !source) return null;
  try {
    if (!worker) {
      worker = new Worker(new URL("./answerHighlight.worker.ts", import.meta.url), { type: "module" });
      worker.onmessage = (event: MessageEvent<{ id: number; html: string | null }>) => {
        const { id, html } = event.data;
        pending.get(id)?.(html);
        pending.delete(id);
      };
      worker.onerror = stopWorker;
      worker.onmessageerror = stopWorker;
    }
    const id = ++sequence;
    const result = new Promise<string | null>(resolve => pending.set(id, resolve));
    worker.postMessage({ id, language, source });
    return result;
  } catch { stopWorker(); return null; }
}

if (import.meta.hot) import.meta.hot.dispose(stopWorker);
