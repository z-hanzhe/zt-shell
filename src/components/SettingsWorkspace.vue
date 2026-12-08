<script setup lang="ts">
/** 单例设置工作区，导航和内容区域共享工具页生命周期。 */
import { computed, ref, watch } from "vue";
import Icon from "./Icon.vue";
import GeneralSettings from "./GeneralSettings.vue";
import UpdateSettings from "./UpdateSettings.vue";
import AiSettings from "./AiSettings.vue";
import { storeToRefs } from "pinia";
import { useWorkspacesStore } from "../stores/workspaces";
import { useUpdatesStore } from "../stores/updates";
import type { AppSettings } from "../localDocuments";

defineProps<{ active: boolean; saveSettings: (settings: AppSettings) => Promise<void> }>();
const emit = defineEmits<{
  (event: "preview-ui-scale", scale: number): void;
  (event: "install-update"): void;
}>();
const { settingsSection: section } = storeToRefs(useWorkspacesStore());
const updates = useUpdatesStore();
const contentRef = ref<HTMLElement | null>(null);
const agentPage = ref<"root" | "provider">("root");
const agentBackRequest = ref(0);
const generalDirty = ref(false);
const pageTitle = computed(() => {
  if (section.value === "general") return { title: "设置", description: "让每一次连接，都更合你的习惯。" };
  if (section.value === "updates") return { title: "检查更新", description: "新功能与改进，在这里与你见面。" };
  return agentPage.value === "provider"
    ? { title: "模型提供商", description: "维护提供商地址、访问密钥和可用模型。" }
    : { title: "Agent 设置", description: "配置右侧 Agent 面板的模型、提示词和默认能力。" };
});
/** 从提供商编辑页返回 Agent 设置。 */
function goBackFromAgent(): void { agentBackRequest.value += 1; }


watch(section, () => {
  contentRef.value?.scrollTo({ top: 0 });
  if (section.value !== "ai") agentPage.value = "root";
});
</script>

<template>
  <div class="settings-workspace">
    <nav class="settings-nav" aria-label="设置菜单">
      <div class="settings-nav-title">偏好与更新</div>
      <button :class="{ selected: section === 'general' }" :aria-current="section === 'general' ? 'page' : undefined" @click="section = 'general'"><Icon name="settings" :size="16" />设置</button>
      <button :class="{ selected: section === 'ai' }" :aria-current="section === 'ai' ? 'page' : undefined" @click="section = 'ai'"><Icon name="aiChat" :size="16" />Agent 设置</button>
      <button :class="{ selected: section === 'updates' }" :aria-current="section === 'updates' ? 'page' : undefined" @click="section = 'updates'"><Icon name="refresh" :size="16" />检查更新<span v-if="updates.hasUpdate" class="update-dot" role="img" aria-label="有新版本"></span></button>
      <div class="settings-nav-footer">ZTShell<span v-if="updates.currentVersion">v{{ updates.currentVersion }}</span></div>
    </nav>
    <main class="settings-content">
      <header class="settings-titlebar">
        <div class="settings-page-header">
          <div>
            <div class="settings-title-wrap">
              <button v-if="section === 'ai' && agentPage === 'provider'" class="settings-back" type="button" title="返回 Agent 设置" aria-label="返回 Agent 设置" @click="goBackFromAgent"><Icon name="chevronLeft" :size="19" /></button>
              <h1>{{ pageTitle.title }}</h1>
            </div>
            <p>{{ pageTitle.description }}</p>
          </div>
          <span v-if="section === 'general' && generalDirty" class="settings-badge">未保存</span>
          <span v-else-if="section === 'updates'" class="settings-badge">稳定版</span>
        </div>
      </header>
      <div ref="contentRef" class="settings-scroll">
      <div v-show="section === 'general'">
        <GeneralSettings :active="active && section === 'general'" :save-settings="saveSettings" @preview-ui-scale="emit('preview-ui-scale', $event)" @dirty-change="generalDirty = $event" />
      </div>
      <AiSettings v-if="section === 'ai'" :back-request="agentBackRequest" @page-change="agentPage = $event" />
      <UpdateSettings v-show="section === 'updates'" @install-update="emit('install-update')" />
      </div>
    </main>
  </div>
</template>

<style src="../styles/settings.css"></style>
