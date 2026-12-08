<script setup lang="ts">
/** 模型表单和预设表单编辑相同的预算与思考选项。 */
import { useId } from "vue";
import { MAX_CONTEXT, MIN_CONTEXT, THINKING_LEVELS, type ModelProfile } from "../agentConfig";
const props = withDefaults(defineProps<{ profile: ModelProfile; showLoadPreset?: boolean }>(), { showLoadPreset: false });
const emit = defineEmits<{ loadPreset: [] }>();
const fieldId = useId();
</script>
<template>
  <label :for="fieldId">上下文大小（token）</label>
  <div class="agent-profile-context">
    <input :id="fieldId" v-model.number="props.profile.contextLimit" class="input" type="number" :min="MIN_CONTEXT" :max="MAX_CONTEXT" step="1" required />
    <button v-if="props.showLoadPreset" class="btn" type="button" @click="emit('loadPreset')">载入预设</button>
  </div>
  <span :id="fieldId + '-levels'" class="dialog-form-label">支持的思考级别</span>
  <div class="dialog-form-control" role="group" :aria-labelledby="fieldId + '-levels'">
    <div class="agent-levels">
      <label v-for="level in THINKING_LEVELS" :key="level"><input v-model="props.profile.thinkingLevels" type="checkbox" :value="level" />{{ level }}</label>
    </div>
    <small class="dialog-form-hint">off 表示关闭思考。全部留空时使用提供商默认行为。</small>
  </div>
</template>
<style scoped>
.agent-profile-context { display: flex; align-items: center; gap: 8px; min-width: 0; }
.agent-profile-context .btn { flex: none; }
.agent-levels { display: grid; grid-template-columns: repeat(4, minmax(0, 1fr)); gap: 3px 8px; }
.agent-levels label { display: flex; align-items: center; gap: 5px; min-height: 24px; }
.agent-levels input { margin: 0; accent-color: var(--accent); }
@media (max-width: 380px) {
  .agent-levels { grid-template-columns: repeat(2, minmax(0, 1fr)); }
}
</style>
