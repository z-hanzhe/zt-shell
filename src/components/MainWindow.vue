<script setup lang="ts">
/** 主窗口启动入口，准备好本地数据后才挂载工作区和业务 Store。 */
import { defineAsyncComponent, onMounted, ref } from "vue";
import { isTauri } from "@tauri-apps/api/core";
import { prepareLocalData } from "../api";
import TitleBar from "./TitleBar.vue";

const Workspace = defineAsyncComponent(() => import("../App.vue"));
const ready = ref(!isTauri());
const pending = ref(false);
const error = ref("");

/** 首次加载和用户重试使用同一个启动入口。 */
async function prepare() {
  if (ready.value || pending.value) return;
  pending.value = true;
  error.value = "";
  try {
    await prepareLocalData();
    ready.value = true;
  } catch (reason) {
    error.value = String(reason);
  } finally {
    pending.value = false;
  }
}
onMounted(prepare);
</script>

<template>
  <Workspace v-if="ready" />
  <div v-else class="startup">
    <TitleBar :show-settings="false" />
    <section aria-live="polite">
      <template v-if="error">
        <h2>本地数据准备失败</h2>
        <p>{{ error }}</p>
        <button class="btn btn-primary" @click="prepare">重试</button>
      </template>
      <p v-else>正在准备本地数据…</p>
    </section>
  </div>
</template>

<style scoped>
.startup section { margin: 3rem; }
</style>
