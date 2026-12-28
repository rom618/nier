import { expect, mock, test } from 'claude-code/testing'

const NOW = Date.parse('2026-01-01T12:00:00Z')
const MIN = 60_000
const DIR = '/run/cache-keepalive-fork'

const both = (percentUsed: number) => [
  { kind: 'five_hour', percentUsed },
  { kind: 'seven_day', percentUsed },
]
const forked = { ok: true, cache_read: 1000, input: 14, output: 4 }
const refused = { ok: false, reason: 'limits unknown or too high' }
const oneReset = [
  { kind: 'five_hour', percentUsed: 99, resetsAt: new Date(NOW - MIN).toISOString() },
  { kind: 'seven_day', percentUsed: 20 },
]

const cases = [
  { name: 'a cache about to expire is forked', left: 3, limits: both(20), maxUsed: 80, forks: 1, answer: forked },
  { name: 'a cache someone else just warmed gets nothing', left: 30, limits: both(20), maxUsed: 80, forks: 0, answer: { ok: false, reason: 'already warm', expires_at: NOW + 30 * MIN } },
  { name: 'a cache already cold is left alone', left: -1, limits: both(20), maxUsed: 80, forks: 0, answer: { ok: false, reason: 'cache cold' } },
  { name: 'missing limits refuse', left: 3, limits: [], maxUsed: 80, forks: 0, answer: refused },
  { name: 'high limits refuse', left: 3, limits: both(80), maxUsed: 80, forks: 0, answer: refused },
  { name: 'a window that has reset no longer counts', left: 3, limits: oneReset, maxUsed: 80, forks: 1, answer: forked },
  { name: 'without a ceiling the limits are not read', left: 3, limits: [], maxUsed: undefined, forks: 1, answer: forked },
]

for (const c of cases) {
  test(c.name, async ($, on) => {
    const clock = mock.clock(on, { now: NOW })
    mock.env(on, { XDG_RUNTIME_DIR: '/run' })
    const files = new Map([[`${DIR}/s1.request`, JSON.stringify({ id: 1, max_used: c.maxUsed })]])
    let forks = 0
    on('session.start', (_, e) => ({ cwd: e.cwd }))
    on('session.id', () => ({ value: 's1' }))
    on('session.usage', () => ({
      value: { startedAt: NOW, context: { window: 1_000_000 }, rateLimits: c.limits, promptCache: { isWarm: true, ttl: '1h', expiresAt: NOW + c.left * MIN } },
    }))
    on('fs.exists', (_, e) => ({ value: files.has(e.path) }))
    on('fs.read', (_, e) => ({ value: files.get(e.path) ?? '' }))
    on('fs.write', (_, e) => {
      files.set(e.path, e.text)
      return { value: undefined }
    })
    on('model.fork', () => {
      forks += 1
      return { value: { isAnswered: true, text: 'ok', usage: { input_tokens: 14, output_tokens: 4, cache_read_input_tokens: 1000, cache_creation_input_tokens: 0 } } }
    })
    await $.session.start({ cwd: '/work', surface: null, isInteractive: false })
    await clock.advance(5000)
    expect(forks).toBe(c.forks)
    expect(JSON.parse(files.get(`${DIR}/s1.answer`) ?? '{}')).toEqual({ id: 1, ...c.answer })
  })
}
