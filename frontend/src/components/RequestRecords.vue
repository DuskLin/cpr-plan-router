<script setup lang="ts">
import type { TableColumn } from '@codex-proxy/ui'
import type { RequestRow, StatsPeriod } from '@/api/modules/records'
import { ZAlert, ZButton, ZCard, ZInput, ZPagination, ZSegmented, ZSelect, ZTable, ZTag } from '@codex-proxy/ui'
import { Activity, ArrowRightLeft, ClipboardList, CornerDownRight, Play, RefreshCw, Search } from '@lucide/vue'
import { shallowRef } from 'vue'
import { useRecords } from '@/composables/useRecords'

const refreshInterval = defineModel<string>('refreshInterval', { required: true })
const intervals = [
  { label: '每 5 秒', value: '5' },
  { label: '每 15 秒', value: '15' },
  { label: '每 30 秒', value: '30' },
  { label: '每 1 分钟', value: '60' },
  { label: '每 5 分钟', value: '300' },
  { label: '关闭自动刷新', value: '0' },
]
const { mode, client, search, options, names, items, page, size, total, stats, missed, loading, polling, error, keyError, load, refresh } = useRecords(refreshInterval)
const period = shallowRef<StatsPeriod>('last30Days')
const periods = [
  { label: '最近 30 天', value: 'last30Days' },
  { label: '最近 7 天', value: 'last7Days' },
  { label: '昨天', value: 'yesterday' },
  { label: '今天', value: 'today' },
] satisfies { label: string, value: StatsPeriod }[]
const metrics = [
  {
    key: 'inbound',
    label: '入站请求数',
    icon: Activity,
    tone: 'bg-z-blue-container text-z-blue-on-container',
  },
  {
    key: 'plan',
    label: 'Plan 请求数',
    icon: ClipboardList,
    tone: 'bg-z-purple-container text-z-purple-on-container',
  },
  {
    key: 'nonPlan',
    label: '非 Plan 请求数',
    icon: Play,
    tone: 'bg-z-cyan-container text-z-cyan-on-container',
  },
  {
    key: 'converted',
    label: '转换请求数',
    icon: ArrowRightLeft,
    tone: 'bg-z-orange-container text-z-orange-on-container',
  },
] as const
const modes = [
  { label: '全部', value: 'all' },
  { label: 'Plan', value: 'plan' },
  { label: '非 Plan', value: 'normal' },
]
const columns: TableColumn<RequestRow>[] = [
  {
    key: 'time',
    label: '请求时间',
    kind: 'custom',
    width: 106,
  },
  {
    key: 'model',
    label: '请求模型',
    kind: 'custom',
    width: 195,
  },
  {
    key: 'client',
    label: 'Client Key',
    kind: 'custom',
    width: 122,
  },
  {
    key: 'action',
    label: '路由',
    kind: 'custom',
    width: 88,
  },
  {
    key: 'effort',
    label: '思考强度',
    kind: 'custom',
    width: 96,
  },
  {
    key: 'status',
    label: '状态',
    kind: 'custom',
    width: 110,
  },
  {
    key: 'tokens',
    label: '输入 / 输出',
    kind: 'custom',
    width: 125,
    align: 'right',
  },
  {
    key: 'latency',
    label: '耗时',
    kind: 'custom',
    width: 91,
    align: 'right',
  },
  {
    key: 'upstream',
    label: '上游模型',
    kind: 'custom',
    width: 170,
  },
  {
    key: 'endpoint',
    label: '端点',
    kind: 'mono',
    width: 195,
  },
  {
    key: 'id',
    label: '请求 ID',
    kind: 'mono',
    width: 300,
  },
]
const actions = { allowed: '范围内', pass: '放行', fallback: '回退' }
const statuses = {
  succeeded: { text: '成功', type: 'success' },
  failed: { text: '失败', type: 'danger' },
  rejected: { text: '拒绝', type: 'danger' },
  cancelled: { text: '取消', type: 'info' },
  incomplete: { text: '未完成', type: 'warning' },
} as const
const timeZone = 'Asia/Shanghai'
const date = new Intl.DateTimeFormat('zh-CN', { timeZone, month: '2-digit', day: '2-digit' })
const time = new Intl.DateTimeFormat('zh-CN', {
  timeZone,
  hour: '2-digit',
  minute: '2-digit',
  second: '2-digit',
  hour12: false,
})
function latency(ms?: number | null) {
  if (ms == null)
    return '—'
  return ms < 1000
    ? `${ms} ms`
    : `${(ms / 1000).toFixed(2)} s`
}
</script>

<template>
  <section aria-label="请求统计" :aria-busy="loading" class="grid min-w-0 grid-cols-2 gap-3 md:grid-cols-4">
    <div class="col-span-full flex min-w-0 flex-wrap items-center justify-between gap-2">
      <ZSegmented v-model="period" aria-label="统计时段" size="small" :options="periods" />
      <span class="text-z-xs text-z-text-secondary">北京时间 · 按模式和 Key 统计 · 转换仅计模型回退</span>
    </div>
    <ZCard v-for="metric in metrics" :key="metric.key" as="article" padding="compact" class="min-w-0">
      <div class="flex min-w-0 flex-col gap-2 sm:flex-row sm:items-center sm:gap-3">
        <span class="inline-flex size-9 shrink-0 items-center justify-center rounded-z" :class="metric.tone">
          <component :is="metric.icon" class="size-4.5" aria-hidden="true" />
        </span>
        <div class="min-w-0">
          <span class="block text-z-sm font-emphasis text-z-text-secondary">{{ metric.label }}</span>
          <strong class="mt-1 block break-all font-mono text-xl leading-tight font-heavy text-z-text tabular-nums lg:text-2xl">{{ stats?.[period][metric.key].toLocaleString('zh-CN') ?? '—' }}</strong>
        </div>
      </div>
    </ZCard>
  </section>
  <ZCard header="请求记录" description="最近 30 天内最新的 9,999 条 · 搜索仅筛选明细">
    <template #actions>
      <div class="flex items-center gap-2">
        <ZButton :icon="RefreshCw" :loading="loading || polling" size="small" @click="refresh">
          刷新
        </ZButton>
        <ZSelect v-model="refreshInterval" size="small" aria-label="自动刷新间隔" class="w-32" :options="intervals" />
      </div>
    </template>
    <div class="grid min-w-0 gap-4">
      <div class="flex min-w-0 flex-wrap items-center gap-2.5">
        <ZSegmented v-model="mode" aria-label="请求模式" :options="modes" />
        <ZSelect v-model="client" aria-label="筛选 Client Key" :options="options" clearable filterable placeholder="全部 Key" class="min-w-0 basis-48 grow md:grow-0" />
        <ZInput v-model="search" clearable :maxlength="80" aria-label="搜索模型或请求 ID" placeholder="搜索模型或请求 ID" :prefix-icon="Search" class="min-w-0 basis-52 grow" @keydown.enter="load(1)" />
      </div>
      <ZAlert v-if="error" type="error" :closable="false" show-icon>
        {{ error }}
      </ZAlert>
      <template v-else>
        <ZAlert v-if="keyError" type="warning" :closable="false" show-icon>
          暂时无法更新 Key 名称，未找到的名称以 ID 显示
        </ZAlert>
        <ZAlert v-if="missed" type="warning" :closable="false" show-icon>
          本次启动以来有 {{ missed }} 次记录写入未成功，部分记录可能缺失
        </ZAlert>
        <ZTable :columns="columns" :data="items" :loading="loading" row-key="id" empty-text="暂无符合条件的请求记录" show-header-when-empty>
          <template #time="{ row }">
            <div class="tabular-nums">
              {{ time.format(row.startedAt) }}<div class="text-z-xs text-z-text-secondary">
                {{ date.format(row.startedAt) }}
              </div>
            </div>
          </template>
          <template #client="{ row }">
            <div class="truncate" :title="row.clientKeyId">
              {{ names.get(row.clientKeyId) ?? row.clientKeyId }}
            </div>
          </template>
          <template #model="{ row }">
            <div class="min-w-0">
              <div class="flex items-center gap-1.5">
                <span class="truncate font-mono font-emphasis" :title="row.decision.requested">{{ row.decision.requested }}</span>
                <ZTag v-if="row.decision.plan" type="primary" size="small" class="shrink-0">
                  Plan
                </ZTag>
              </div>
              <div v-if="row.decision.action === 'fallback'" class="mt-1 flex items-center gap-1 font-mono text-z-xs text-z-text-secondary">
                <CornerDownRight class="size-3.5 shrink-0 text-z-primary-text" />
                <span class="truncate" :title="row.decision.routed">{{ row.decision.routed }}</span>
              </div>
            </div>
          </template>
          <template #action="{ row }">
            <span :class="row.decision.action === 'fallback' ? 'text-z-primary-text' : 'text-z-text-secondary'">{{ actions[row.decision.action] }}</span>
          </template>
          <template #effort="{ row }">
            {{ row.decision.effort ?? '—' }}
          </template>
          <template #status="{ row }">
            <span v-if="row.outcome" class="inline-flex items-center gap-1.5">
              <ZTag :type="statuses[row.outcome.status].type" size="small">{{ statuses[row.outcome.status].text }}</ZTag>
              <span v-if="row.outcome.code && row.outcome.code >= 400" class="text-z-xs text-z-text-secondary">{{ row.outcome.code }}</span>
            </span>
            <ZTag v-else type="info" size="small">
              待确认
            </ZTag>
          </template>
          <template #tokens="{ row }">
            <span class="font-mono text-z-xs">{{ row.outcome?.input?.toLocaleString() ?? '—' }} / {{ row.outcome?.output?.toLocaleString() ?? '—' }}</span>
          </template>
          <template #latency="{ row }">
            {{ latency(row.outcome?.latencyMs) }}
          </template>
          <template #upstream="{ row }">
            <div class="truncate font-mono" :title="row.outcome?.upstream ?? undefined">
              {{ row.outcome?.upstream ?? '—' }}
            </div>
          </template>
        </ZTable>
        <ZPagination v-if="total" v-model:page-size="size" :current-page="page" :page-sizes="[10, 20, 50, 100]" :total="total" :disabled="loading" @current-change="load" />
      </template>
    </div>
  </ZCard>
</template>
