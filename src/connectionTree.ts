/** 连接管理器与导入导出共用的文件夹范围和同级显示顺序。 */
import type { ConnectionFolder } from "./types";

/** 参与同级排序的连接或文件夹。 */
export interface ConnectionTreeItem {
  kind: "folder" | "conn";
  name: string;
  order: number;
  parentId: string | null;
}

/** 搜索列表和同级项目使用相同的中文自然排序。 */
export const compareConnectionNames = new Intl.Collator("zh-Hans-CN", { numeric: true, sensitivity: "base" }).compare;

/** 先按保存的序号排序，同序号时文件夹在前，同类型按名称排列。 */
export function compareSiblings(a: ConnectionTreeItem, b: ConnectionTreeItem): number {
  if (a.order !== b.order) return a.order - b.order;
  if (a.kind !== b.kind) return a.kind === "folder" ? -1 : 1;
  return compareConnectionNames(a.name, b.name);
}

/** 按父级建立子项索引，每一层只排序一次。 */
export function indexSiblings<T extends ConnectionTreeItem>(items: readonly T[]): Map<string | null, T[]> {
  const byParent = new Map<string | null, T[]>();
  for (const item of items) {
    const siblings = byParent.get(item.parentId);
    if (siblings) siblings.push(item);
    else byParent.set(item.parentId, [item]);
  }
  for (const siblings of byParent.values()) siblings.sort(compareSiblings);
  return byParent;
}

/** 收集指定文件夹及全部后代，父子记录可以按任意顺序存放。 */
export function collectFolderSubtree(rootId: string, folders: readonly ConnectionFolder[]): Set<string> {
  const children = new Map<string, string[]>();
  for (const { id, parentId } of folders) {
    if (parentId === null) continue;
    const siblings = children.get(parentId);
    if (siblings) siblings.push(id);
    else children.set(parentId, [id]);
  }
  const ids = new Set([rootId]);
  // Set 的迭代会访问本轮新加入的子文件夹，每个标识只处理一次。
  for (const id of ids) {
    for (const child of children.get(id) ?? []) ids.add(child);
  }
  return ids;
}
