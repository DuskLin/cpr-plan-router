<script setup lang="ts">
import type { Snapshot } from '@/api/modules/models'
import { ZAlert, ZButton, ZCard, ZConfigProvider, ZSegmented, ZSelect } from '@codex-proxy/ui'
import { zhHans } from '@codex-proxy/ui/locale'
import { Check, List, Save, Settings2 } from '@lucide/vue'
import { computed, onMounted, shallowRef } from 'vue'
import { emptyPolicy, policyError, settings } from './api/modules/models'
import KeyScope from './components/KeyScope.vue'
import ModelField from './components/ModelField.vue'
import RequestRecords from './components/RequestRecords.vue'
import { useCatalog } from './composables/useCatalog'

defineProps<{ preview: boolean }>()
const { models, options, selected, loading, warning } = useCatalog()
const tab = shallowRef('settings')
const refreshInterval = shallowRef('5')
const tabs = [
  { label: '路由设置', value: 'settings', icon: Settings2 },
  { label: '请求记录', value: 'records', icon: List },
]
const current = shallowRef<Snapshot>()
const clientKeyIds = shallowRef<string[] | null>([])
const plan = shallowRef(emptyPolicy())
const nonPlan = shallowRef(emptyPolicy())
const saving = shallowRef(false)
const reading = shallowRef(false)
const problem = shallowRef('')
const busy = computed(() => saving.value || reading.value)
const original = shallowRef('')
const dirty = computed(() => !!current.value && original.value !== JSON.stringify([clientKeyIds.value, plan.value, nonPlan.value]))
const invalid = computed(() => clientKeyIds.value?.length === 0 || !!policyError(plan.value) || !!policyError(nonPlan.value))
async function update(save: boolean) {
  if (busy.value)
    return
  let draft: Snapshot | undefined
  if (save) {
    if (!current.value || invalid.value || !dirty.value)
      return
    draft = {
      version: current.value.version,
      models: { clientKeyIds: clientKeyIds.value, plan: plan.value, nonPlan: nonPlan.value },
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
    clientKeyIds.value = snapshot.models
      ? snapshot.models.clientKeyIds
      : []
    plan.value = snapshot.models?.plan ?? emptyPolicy()
    nonPlan.value = snapshot.models?.nonPlan ?? emptyPolicy()
    original.value = JSON.stringify([clientKeyIds.value, plan.value, nonPlan.value])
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
    <main class="flex min-w-0 flex-col gap-4 font-sans text-z-text" :class="{ 'mx-auto max-w-6xl p-4 md:p-6': preview }">
      <div v-if="preview" class="flex flex-wrap items-center justify-between gap-2">
        <h1 class="m-0 text-z-xl font-heavy">
          Plan 模式路由
        </h1>
        <span class="rounded-z bg-z-warning-container px-3 py-1.5 text-z-xs text-z-warning-on-container">独立预览 · 模拟数据</span>
      </div>
      <ZSegmented v-model="tab" aria-label="插件页面" :options="tabs" class="self-start" />
      <ZCard v-show="tab === 'settings'" header="模型范围" description="范围内沿用客户端请求的模型。超出范围时，按当前模式的设置处理。">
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
            <KeyScope v-model="clientKeyIds" :disabled="busy" />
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
              <span class="text-z-sm text-z-text-secondary">仅处理 CPR「高级设置」中匹配的请求，保留客户端思考强度</span>
              <ZButton type="primary" :icon="Save" class="ml-auto" :loading="saving" :disabled="busy || invalid || !dirty" @click="update(true)">
                保存并应用
              </ZButton>
            </div>
          </template>
        </div>
      </ZCard>
      <RequestRecords v-if="tab === 'records'" v-model:refresh-interval="refreshInterval" />
    </main>
  </ZConfigProvider>
</template>
