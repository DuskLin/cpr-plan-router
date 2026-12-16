<script setup lang="ts">
import type { ClientKey } from '@/api/modules/models'
import { ZButton, ZCheckbox, ZSelect } from '@codex-proxy/ui'
import { KeyRound } from '@lucide/vue'
import { computed, onMounted, shallowRef } from 'vue'
import { keys } from '@/api/modules/models'

defineProps<{ disabled: boolean }>()
const ids = defineModel<string[] | null>({ required: true })
const previous = shallowRef<string[]>([])
const clients = shallowRef<ClientKey[]>([])
const loading = shallowRef(false)
const error = shallowRef('')
const options = computed(() => {
  const picked = ids.value ?? []
  const known = new Set(clients.value.map(k => k.id))
  const missing = picked.filter(id => !known.has(id))
  return [
    ...clients.value.map(k => ({
      value: k.id,
      label: (k.name || k.id) + (k.enabled ? '' : '（停用）'),
      description: k.id,
      disabled: !k.enabled && !picked.includes(k.id),
    })),
    ...missing.map(id => ({
      value: id,
      label: loading.value
        ? id
        : `未找到 · ${id}`,
    })),
  ]
})
async function load() {
  loading.value = true
  error.value = ''
  try {
    clients.value = await keys()
  }
  catch {
    error.value = '无法读取 Client Key 列表，已保留所选范围'
  }
  finally {
    loading.value = false
  }
}
function toggle(all: boolean) {
  if (all && ids.value)
    previous.value = ids.value
  ids.value = all ? null : previous.value
}
onMounted(load)
</script>

<template>
  <div class="grid min-w-0 gap-2">
    <div class="flex flex-wrap items-center justify-between gap-2 text-z-sm">
      <span class="flex items-center gap-1.5 font-emphasis"><KeyRound class="size-4 text-z-text-secondary" />适用的 Client Key</span>
      <ZCheckbox :disabled="disabled" :model-value="ids === null" label="全部 Key" @update:model-value="toggle" />
    </div>
    <ZSelect v-if="ids !== null" v-model="ids" aria-label="适用的 Client Key" multiple filterable :multiple-limit="256" :options="options" :loading="loading" :disabled="disabled" placeholder="按名称或 ID 搜索，可多选" no-data-text="暂无可用 Key" />
    <span v-if="ids === null" class="text-z-sm text-z-text-secondary">当前及以后新增的 Key 都会使用以下设置</span>
    <span v-else class="text-z-xs text-z-text-secondary">{{ ids.length ? '未选中的 Key 原样转发，不进入插件请求记录' : '请选择至少一个 Key，或勾选全部 Key' }}</span>
    <div v-if="error" class="flex items-center gap-2 text-z-sm text-z-error-text" role="alert">
      {{ error }}<ZButton variant="link" size="small" @click="load">
        重试
      </ZButton>
    </div>
  </div>
</template>
