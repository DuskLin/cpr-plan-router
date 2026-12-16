import { isRecord } from '@/utils/guards'
import request from '../request'

export interface RecordQuery {
  page: number
  pageSize: number
  plan: boolean | null
  clientKeyId: string | null
  search: string
}

export interface RequestRow {
  id: string
  startedAt: number
  clientKeyId: string
  endpoint: string
  decision: {
    requested: string
    routed: string
    effort: string | null
    plan: boolean
    action: 'allowed' | 'pass' | 'fallback'
  }
  outcome: {
    status: 'succeeded' | 'failed' | 'rejected' | 'cancelled' | 'incomplete'
    code: number | null
    upstream: string | null
    input: number | null
    output: number | null
    latencyMs: number | null
  } | null
}

interface Counts {
  inbound: number
  plan: number
  nonPlan: number
  converted: number
}

export type StatsPeriod = 'last30Days' | 'last7Days' | 'yesterday' | 'today'
export type RecordStats = Record<StatsPeriod, Counts>

function isCounts(value: unknown): value is Counts {
  return isRecord(value) && typeof value.inbound === 'number' && typeof value.plan === 'number'
    && typeof value.nonPlan === 'number' && typeof value.converted === 'number'
}

function isStats(value: unknown): value is RecordStats {
  return isRecord(value) && isCounts(value.last30Days) && isCounts(value.last7Days)
    && isCounts(value.yesterday) && isCounts(value.today)
}

export async function records(data: RecordQuery) {
  const result = await request({ method: 'POST', url: 'api/records', data })
  if (!isRecord(result) || !Array.isArray(result.items)
    || typeof result.total !== 'number' || typeof result.page !== 'number' || typeof result.missedUpdates !== 'number'
    || !isStats(result.stats)
    || !result.items.every(row => isRecord(row) && isRecord(row.decision) && (row.outcome === null || isRecord(row.outcome)))) {
    throw new Error('无法读取请求记录')
  }
  return {
    items: result.items as RequestRow[],
    total: result.total,
    stats: result.stats,
    page: result.page,
    missedUpdates: result.missedUpdates,
  }
}
