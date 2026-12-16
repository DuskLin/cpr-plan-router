<script setup lang="ts">
import type { Snapshot } from '@/api/modules/models'
import { ZAlert, ZButton, ZCard, ZConfigProvider, ZSelect } from '@codex-proxy/ui'
import { zhHans } from '@codex-proxy/ui/locale'
import { Check, Save } from '@lucide/vue'
import { computed, onMounted, shallowRef } from 'vue'
import { settings } from './api/modules/models'
import ModelField from './components/ModelField.vue'
import { useCatalog } from './composables/useCatalog'

defineProps<{ preview: boolean }>()
const { models, options, selected, loading, warning } = useCatalog()
const current = shallowRef<Snapshot>()
const plan = shallowRef<string>()
const nonPlan = shallowRef<string>()
const saving = shallowRef(false)
const reading = shallowRef(false)
const problem = shallowRef('')
const busy = computed(() => saving.value || reading.value)
const dirty = computed(() => plan.value !== current.value?.models?.plan || nonPlan.value !== current.value?.models?.nonPlan)
const invalid = computed(() => {
  if (!plan.value || !nonPlan.value)
    return '请为两种模式各选择一个模型'
  if (plan.value === nonPlan.value)
    return 'Plan 和非 Plan 请选择不同的模型'
  return ''
})
async function update(save: boolean) {
  if (busy.value)
    return
  let draft: Snapshot | undefined
  if (save) {
    if (!current.value || invalid.value || !dirty.value || !plan.value || !nonPlan.value)
      return
    draft = {
      version: current.value.version,
      models: { plan: plan.value, nonPlan: nonPlan.value },
    }
    saving.value = true
  }
  else {
    reading.value = true
  }
  problem.value = ''
  try {
    const snapshot = await settings(draft)
    current.value = snapshot
    plan.value = snapshot.models?.plan
    nonPlan.value = snapshot.models?.nonPlan
  }
  catch (err) {
    problem.value = err instanceof Error
      ? err.message
      : '操作失败，请重试'
  }
  finally {
    saving.value = false
    reading.value = false
  }
}
onMounted(() => update(false))
</script>

<template>
  <ZConfigProvider :locale="zhHans">
    <main class="flex min-w-0 flex-col gap-4 font-sans text-z-text" :class="{ 'mx-auto max-w-5xl p-4 md:p-6': preview }">
      <div v-if="preview" class="flex flex-wrap items-center justify-between gap-2">
        <h1 class="m-0 text-z-xl font-heavy">
          Plan 模式路由
        </h1>
        <span class="rounded-z bg-z-warning-container px-3 py-1.5 text-z-xs text-z-warning-on-container">独立预览 · 模拟数据</span>
      </div>
      <ZCard header="模型选择" description="只切换模型，思考强度和其他请求参数跟随客户端">
        <template #actions>
          <span v-if="current?.models && !dirty" class="inline-flex items-center gap-1 text-z-sm text-z-success-text" role="status"><Check class="size-4" />已应用</span>
          <span v-else-if="dirty" role="status" class="text-z-sm text-z-text-secondary">尚未保存</span>
        </template>
        <div class="grid min-w-0 gap-5">
          <ZAlert v-if="problem" type="error" :closable="false" show-icon>
            {{ problem }}
            <template #action>
              <ZButton type="primary" variant="link" size="small" :disabled="busy" @click="update(false)">
                重新加载
              </ZButton>
            </template>
          </ZAlert>
          <span v-if="reading" class="text-z-sm text-z-text-secondary" role="status">正在读取模型设置…</span>
          <template v-if="current">
            <div class="grid min-w-0 gap-5 md:grid-cols-2">
              <ModelField v-model="plan" :models="models" :disabled="busy" plan />
              <ModelField v-model="nonPlan" :models="models" :disabled="busy" />
            </div>
            <div v-if="options.length > 1 || warning || loading" class="flex min-w-0 flex-wrap items-center gap-2 text-z-xs text-z-text-secondary">
              <template v-if="options.length > 1">
                <span>候选模型来源</span>
                <ZSelect v-model="selected" size="small" aria-label="候选模型来源" filterable :options="options" :disabled="busy" class="min-w-0 max-w-72 flex-1" />
              </template>
              <span v-if="loading" role="status">正在读取目录…</span>
              <span v-else-if="warning" role="status">{{ warning }}</span>
              <span v-else>只影响候选列表，账号仍由 CPR 选择</span>
            </div>
            <div class="flex min-w-0 flex-wrap items-center justify-between gap-3 border-0 border-t border-solid border-z-border-secondary pt-4">
              <span v-if="invalid && dirty" role="status" class="text-z-sm text-z-warning-text">{{ invalid }}</span>
              <span v-else class="text-z-sm text-z-text-secondary">保存后对 CPR「高级设置」范围内的请求生效，范围留空时适用全部</span>
              <ZButton type="primary" :icon="Save" class="ml-auto" :loading="saving" :disabled="busy || !!invalid || !dirty" @click="update(true)">
                保存并应用
              </ZButton>
            </div>
          </template>
        </div>
      </ZCard>
    </main>
  </ZConfigProvider>
</template>
