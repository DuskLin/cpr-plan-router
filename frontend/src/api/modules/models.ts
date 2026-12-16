import { isRecord } from '@/utils/guards'
import request from '../request'

export interface Policy {
  allowed: string[]
  outside: { action: 'pass' } | { action: 'fallback', model: string }
}
export interface Models { clientKeyIds: string[] | null, plan: Policy, nonPlan: Policy }

export function emptyPolicy(): Policy {
  return {
    allowed: [],
    outside: { action: 'pass' },
  }
}
export function policyError(value: Policy) {
  if (value.allowed.length > 256)
    return '最多选择 256 个模型'
  if (value.outside.action === 'fallback' && !value.allowed.includes(value.outside.model)) {
    return value.allowed.length ? '请从已选范围中选择回退模型' : '请先选择模型范围，或改为原样放行'
  }
  return ''
}
function readPolicy(raw: unknown): Policy {
  if (!isRecord(raw) || !Array.isArray(raw.allowed) || !raw.allowed.every(id => typeof id === 'string' && id.length > 0) || !isRecord(raw.outside))
    throw new Error('插件返回的模型范围无效')
  if (raw.outside.action === 'pass') {
    return {
      allowed: raw.allowed,
      outside: { action: 'pass' },
    }
  }
  if (raw.outside.action === 'fallback' && typeof raw.outside.model === 'string' && raw.allowed.includes(raw.outside.model)) {
    return {
      allowed: raw.allowed,
      outside: { action: 'fallback', model: raw.outside.model },
    }
  }
  throw new Error('插件返回的范围外处理方式无效')
}
export interface Snapshot { version: number | null, models: Models | null }
export interface Account { id: string, name: string, provider: string }

export async function settings(draft?: Snapshot): Promise<Snapshot> {
  const data = await request({
    method: draft ? 'POST' : 'GET',
    url: 'api/settings',
    data: draft,
  })
  if (!isRecord(data))
    throw new Error('无法读取当前模型设置')
  if (data.version === null && data.models === null)
    return { version: null, models: null }
  if (typeof data.version !== 'number' || !Number.isSafeInteger(data.version) || !isRecord(data.models))
    throw new Error('插件返回的模型设置无效')
  const ids = data.models.clientKeyIds
  if (ids !== null && (!Array.isArray(ids) || !ids.length || !ids.every(id => typeof id === 'string' && id.length > 0)))
    throw new Error('插件返回的 Client Key 范围无效')
  return {
    version: data.version,
    models: {
      clientKeyIds: ids,
      plan: readPolicy(data.models.plan),
      nonPlan: readPolicy(data.models.nonPlan),
    },
  }
}
export async function accounts(): Promise<Account[]> {
  const data = await request({ method: 'GET', url: 'api/accounts' })
  if (!isRecord(data) || !Array.isArray(data.accounts))
    throw new Error('无法读取目录账号')
  return data.accounts
}
export async function catalog(accountId: string): Promise<string[]> {
  const data = await request({
    method: 'POST',
    url: 'api/catalog',
    data: { accountId },
  })
  if (!isRecord(data) || !Array.isArray(data.models) || !data.models.every(id => typeof id === 'string'))
    throw new Error('无法读取模型目录')
  return data.models
}

export interface ClientKey { id: string, name: string, enabled: boolean }
export async function keys(): Promise<ClientKey[]> {
  const data = await request({ method: 'GET', url: 'api/keys' })
  if (!isRecord(data) || !Array.isArray(data.keys))
    throw new Error('无法读取 Client Key')
  return data.keys
}
