import { isRecord } from '@/utils/guards'
import request from '../request'

export interface Models { plan: string, nonPlan: string }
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
  if (typeof data.version !== 'number' || !Number.isSafeInteger(data.version) || !isRecord(data.models) || typeof data.models.plan !== 'string' || typeof data.models.nonPlan !== 'string')
    throw new Error('插件返回的模型设置无效')
  return {
    version: data.version,
    models: { plan: data.models.plan, nonPlan: data.models.nonPlan },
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
