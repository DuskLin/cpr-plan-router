// @env browser
import type { PluginHost } from '@/api/host'
import type { Snapshot } from '@/api/modules/models'
import type { RecordQuery, RecordStats, RequestRow } from '@/api/modules/records'
import { applyTheme, createTheme } from '@codex-proxy/ui/theme'

function previewRecords(filter: RecordQuery) {
  const now = Date.now()
  const day = 86_400_000
  const today = now - (now + 8 * 3_600_000) % day
  const scoped = Array.from({ length: 24 }, (_, i): RequestRow => {
    const plan = i % 3 !== 1
    const action = plan
      ? (i % 2
          ? 'allowed'
          : 'fallback')
      : (i % 2
          ? 'pass'
          : 'allowed')
    const requested = action === 'fallback'
      ? 'swift-code'
      : action === 'pass'
        ? 'atlas-max'
        : plan ? 'atlas-pro' : 'swift-mini'
    const routed = action === 'fallback'
      ? 'atlas-max'
      : requested
    const failed = i % 9 === 3
    return {
      id: `demo-${String(i + 1).padStart(3, '0')}`,
      clientKeyId: i % 3 === 0
        ? 'dev'
        : 'team',
      startedAt: i < 8
        ? Math.max(today, now - 108_000 * i)
        : today - (i - 8) * day / 2 - 108_000,
      endpoint: '/v1/responses',
      decision: {
        requested,
        routed,
        plan,
        action,
        effort: plan ? 'high' : 'medium',
      },
      outcome: i === 5
        ? null
        : {
            status: failed ? 'failed' : 'succeeded',
            code: failed ? 503 : 200,
            upstream: routed,
            input: failed
              ? null
              : 1830 + i * 472,
            output: failed
              ? null
              : 372 + i * 86,
            latencyMs: failed
              ? 245
              : 8930 - i * 250,
          },
    }
  }).filter(row => (filter.plan === null || row.decision.plan === filter.plan)
    && (!filter.clientKeyId || row.clientKeyId === filter.clientKeyId))
  function counts(start: number, end = today + day) {
    const matches = scoped.filter(row => row.startedAt >= start && row.startedAt < end)
    const plan = matches.filter(row => row.decision.plan).length
    return {
      inbound: matches.length,
      plan,
      nonPlan: matches.length - plan,
      converted: matches.filter(row => row.decision.action === 'fallback').length,
    }
  }
  const rows = scoped.filter(row => [row.decision.requested, row.decision.routed, row.id]
    .some(value => value.includes(filter.search.toLowerCase())))
  const { pageSize } = filter
  const page = Math.min(filter.page, Math.max(1, Math.ceil(rows.length / pageSize)))
  return {
    items: rows.slice((page - 1) * pageSize, page * pageSize),
    page,
    total: rows.length,
    stats: {
      last30Days: counts(today - 29 * day),
      last7Days: counts(today - 6 * day),
      yesterday: counts(today - day, today),
      today: counts(today),
    } satisfies RecordStats,
    missedUpdates: 0,
  }
}

export function installPreviewHost() {
  if (!import.meta.env.DEV || window.codexProxyPlugin)
    return false
  const query = new URLSearchParams(location.search)
  applyTheme(document.documentElement, createTheme({
    scheme: query.has('dark')
      ? 'dark'
      : 'light',
  }))
  let snapshot: Snapshot = JSON.parse(sessionStorage.getItem('preview-ranges') ?? 'null') ?? { version: null, models: null }
  const host: PluginHost = {
    version: 2,
    async request({ method, path, body }) {
      let status = 200
      let result: unknown = snapshot
      if (path === 'api/records') {
        if (query.has('offline')) {
          status = 503
          result = {
            error: { message: '请求记录暂不可用，请检查插件数据目录的写入权限和磁盘空间' },
          }
        }
        else {
          result = previewRecords(JSON.parse(body!))
        }
      }
      if (path === 'api/keys') {
        result = {
          keys: [
            { id: 'dev', name: '个人开发', enabled: true },
            { id: 'team', name: '工程团队', enabled: true },
            { id: 'qa', name: '验收环境', enabled: true },
            { id: 'old', name: '旧项目', enabled: false },
          ],
        }
      }
      if (path === 'api/accounts') {
        result = {
          accounts: query.has('manual')
            ? []
            : [
                { id: 'demo', name: '示例', provider: 'openai' },
              ],
        }
      }
      if (path === 'api/catalog') {
        result = {
          models: [
            'atlas-pro',
            'atlas-max',
            'swift-code',
            'swift-mini',
            'nova-code',
          ],
        }
      }
      if (path === 'api/settings' && method === 'POST') {
        const next = JSON.parse(body!) as Snapshot
        if (next.version !== snapshot.version || query.has('conflict')) {
          status = 409
          result = {
            error: { message: '其他页面已更改模型，请重新加载后再保存' },
          }
        }
        else {
          snapshot = { ...next, version: (snapshot.version ?? 0) + 1 }
          sessionStorage.setItem('preview-ranges', JSON.stringify(snapshot))
          result = snapshot
        }
      }
      return { status, contentType: 'application/json', body: new TextEncoder().encode(JSON.stringify(result)).buffer }
    },
  }
  Object.defineProperty(window, 'codexProxyPlugin', { value: host })
  return true
}
