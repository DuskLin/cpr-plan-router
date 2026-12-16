<script setup lang="ts">
import { ZSelect } from '@codex-proxy/ui'
import { ClipboardList, Play } from '@lucide/vue'
import { computed, shallowRef } from 'vue'

const props = defineProps<{ plan?: boolean, models: string[], disabled: boolean }>()
const model = defineModel<string>()
const search = shallowRef('')
const label = computed(() => props.plan ? 'Plan 模型' : '非 Plan 模型')
const options = computed(() => {
  const ids = new Set(props.models)
  if (model.value)
    ids.add(model.value)
  const list = Array.from(ids, id => ({ label: id, value: id, description: '' }))
  const id = search.value.trim()
  if (id && !ids.has(id))
    list.push({ label: id, value: id, description: '使用此 ID' })
  return list
})
</script>

<template>
  <div class="grid min-w-0 content-start gap-2.5">
    <div class="flex items-center gap-2.5">
      <span class="grid size-9 shrink-0 place-items-center rounded-z" :class="plan ? 'bg-z-purple-container text-z-purple-on-container' : 'bg-z-cyan-container text-z-cyan-on-container'">
        <ClipboardList v-if="plan" class="size-4.5" />
        <Play v-else class="size-4.5" />
      </span>
      <div>
        <div class="text-z font-emphasis">
          {{ label }}
        </div>
        <div class="text-z-xs text-z-text-secondary">
          {{ plan ? '客户端已进入 Plan 模式' : '已退出 Plan 或未提供模式标记' }}
        </div>
      </div>
    </div>
    <ZSelect v-model="model" :aria-label="label" :options="options" :disabled="disabled" filterable clearable placeholder="搜索或输入模型 ID" no-data-text="输入模型 ID 后选择" @query-change="search = $event" @visible-change="search = ''" />
  </div>
</template>
