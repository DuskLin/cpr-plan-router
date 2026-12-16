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

export interface RecordStats {
  inbound: number
  plan: number
  nonPlan: number
  converted: number
}

export async function records(data: RecordQuery) {
  const result = await request({ method: 'POST', url: 'api/records', data })
  if (!isRecord(result) || !Array.isArray(result.items)
    || typeof result.total !== 'number' || typeof result.page !== 'number' || typeof result.missedUpdates !== 'number'
    || typeof result.planCount !== 'number' || typeof result.convertedCount !== 'number'
    || !result.items.every(row => isRecord(row) && isRecord(row.decision) && (row.outcome === null || isRecord(row.outcome)))) {
    throw new Error('无法读取请求记录')
  }
  return {
    items: result.items as RequestRow[],
    stats: {
      inbound: result.total,
      plan: result.planCount,
      nonPlan: result.total - result.planCount,
      converted: result.convertedCount,
    } satisfies RecordStats,
    page: result.page,
    missedUpdates: result.missedUpdates,
  }
}
