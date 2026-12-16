<script setup lang="ts">
import type { Policy } from '@/api/modules/models'
import { ZSegmented, ZSelect } from '@codex-proxy/ui'
import { ClipboardList, Play } from '@lucide/vue'
import { computed, shallowRef } from 'vue'
import { policyError } from '@/api/modules/models'

const props = defineProps<{ plan?: boolean, models: string[], disabled: boolean }>()
const policy = defineModel<Policy>({ required: true })
const search = shallowRef('')
const label = computed(() => props.plan ? 'Plan' : '非 Plan')
const actions = [
  { label: '原样放行', value: 'pass' },
  { label: '回退到指定模型', value: 'fallback' },
]
const options = computed(() => {
  const ids = new Set([
    ...props.models,
    ...policy.value.allowed,
  ])
  const list = Array.from(ids, id => ({ label: id, value: id, description: '' }))
  const id = search.value.trim()
  if (id && !ids.has(id))
    list.push({ label: id, value: id, description: '使用此 ID' })
  return list
})
const targets = computed(() => policy.value.allowed.map(id => ({ label: id, value: id })))
const error = computed(() => policyError(policy.value))

function changeAllowed(allowed: string[]) {
  const outside = policy.value.outside
  // 取消选中的回退模型后要求重新选择，避免静默切换到其他目标。
  policy.value = {
    allowed,
    outside: outside.action === 'fallback' && !allowed.includes(outside.model)
      ? { action: 'fallback', model: '' }
      : outside,
  }
  search.value = ''
}
function changeAction(action: string) {
  if (action === policy.value.outside.action)
    return
  const allowed = policy.value.allowed
  policy.value = {
    allowed,
    outside: action === 'pass'
      ? { action: 'pass' }
      : {
          action: 'fallback',
          model: allowed.length === 1
            ? allowed[0]!
            : '',
        },
  }
}
function chooseTarget(model?: string) {
  policy.value = {
    allowed: policy.value.allowed,
    outside: { action: 'fallback', model: model ?? '' },
  }
}
</script>

<template>
  <section class="grid min-w-0 content-start gap-4 rounded-z-lg border border-solid border-z-border-secondary p-4" :aria-label="label">
    <div class="flex items-center gap-2.5">
      <span class="grid size-9 shrink-0 place-items-center rounded-z" :class="plan ? 'bg-z-purple-container text-z-purple-on-container' : 'bg-z-cyan-container text-z-cyan-on-container'">
        <ClipboardList v-if="plan" class="size-4.5" />
        <Play v-else class="size-4.5" />
      </span>
      <div>
        <h3 class="m-0 text-z-lg font-emphasis">
          {{ label }}
        </h3>
        <div class="text-z-xs text-z-text-secondary">
          {{ plan ? '客户端已进入 Plan 模式' : '已退出 Plan 或未识别到模式' }}
        </div>
      </div>
    </div>
    <div class="grid min-w-0 gap-2">
      <div class="flex items-center justify-between gap-2 text-z-sm">
        <span class="font-emphasis">允许的模型</span>
        <span class="text-z-xs text-z-text-secondary">已选 {{ policy.allowed.length }} 个</span>
      </div>
      <ZSelect :model-value="policy.allowed" :aria-label="`${label} 允许的模型`" :options="options" :disabled="disabled" multiple :multiple-limit="256" filterable placeholder="搜索或输入模型 ID，可多选" no-data-text="输入模型 ID 后选择" @update:model-value="changeAllowed" @query-change="search = $event" @visible-change="search = ''" />
    </div>
    <div class="grid min-w-0 gap-2">
      <span class="text-z-sm font-emphasis">超出范围时</span>
      <ZSegmented :model-value="policy.outside.action" :aria-label="`${label} 超出范围时`" :options="actions" :disabled="disabled" @update:model-value="changeAction" />
      <p v-if="policy.outside.action === 'pass'" class="m-0 text-z-sm leading-relaxed text-z-text-secondary">
        {{ policy.allowed.length ? '范围外也沿用原模型，此模式下所有请求均原样转发。' : '当前模式不限制模型，所有请求均原样转发。' }}
      </p>
      <ZSelect v-else :aria-label="`${label} 回退模型`" :model-value="policy.outside.model || undefined" :options="targets" :disabled="disabled || !targets.length" filterable placeholder="从允许的模型中选择回退模型" @update:model-value="chooseTarget" />
      <span v-if="error" class="text-z-sm text-z-warning-text" role="status">{{ error }}</span>
    </div>
  </section>
</template>
