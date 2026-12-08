<script setup lang="ts">
/** 展示原生层绑定的目标、命令原文与本次确认入口。 */
import type { Approval } from "../ai";

defineProps<{ approval: Approval; busy: boolean }>();
const emit = defineEmits<{ decide: [allow: boolean, token: string] }>();
</script>

<template>
  <div class="operation-card" role="group" aria-label="确认运维操作">
    <strong>{{ approval.action }}</strong><div>{{ approval.target }}</div>
    <pre>{{ approval.command }}</pre><p>确认后，退出状态和限长输出将发送给本轮模型。</p>
    <button class="btn" :disabled="busy" @click="emit('decide', false, approval.token)">取消操作</button>
    <button class="btn btn-primary" :disabled="busy" @click="emit('decide', true, approval.token)">确认执行</button>
  </div>
</template>

<style scoped>
.operation-card { margin: 8px 0; padding: 11px 12px; overflow-wrap: anywhere; border: 2px solid var(--accent); border-radius: 8px; background: var(--bg-active); color: var(--text-secondary); }
.operation-card { position: absolute; z-index: 3; inset: 4px 10px auto; margin: 8px 0 0; max-height: calc(100% - 12px); overflow: auto; overscroll-behavior: contain; box-shadow: 0 4px 16px #20304026; }
.operation-card strong { display: block; margin-bottom: 4px; color: var(--accent); font-size: 13px; }
.operation-card p { margin: 6px 0 9px; font-size: 11px; }
.operation-card pre { margin: 7px 0; max-height: 150px; overflow: auto; padding: 8px; border: 1px solid var(--border); border-radius: 5px; background: var(--bg-window); white-space: pre-wrap; user-select: text; font-size: 11px; }
.operation-card .btn { margin-right: 5px; }
</style>
