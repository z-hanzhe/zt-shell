/** 仅在 Node 测试进程中补全 Vite 源文件的无扩展名相对导入。 */
import { registerHooks } from "node:module";
import { extname } from "node:path";

registerHooks({
  /** 优先使用 Node 的解析结果，只有相对模块未找到时才尝试 TypeScript 后缀。 */
  resolve(specifier, context, nextResolve) {
    try {
      return nextResolve(specifier, context);
    } catch (error) {
      if (error.code === "ERR_MODULE_NOT_FOUND" && specifier.startsWith(".") && !extname(specifier)) {
        return nextResolve(`${specifier}.ts`, context);
      }
      throw error;
    }
  },
});
