import { expect, mock, test } from 'claude-code/testing'

const usage = (tokens?: number, percentage = 25) => ({
  startedAt: 0,
  context: { window: 1_000_000, ...(tokens !== undefined && { tokens, percent: 5 }), breakdown: { percentage, rawMaxTokens: 200_000, totalTokens: tokens ?? 30_000 } },
  rateLimits: [],
})

function nier($on: any, answers: { exitCode: number }[] = []) {
  const heard: unknown[] = []
  let now: any = usage()
  mock.env($on, { NIER_EXE: '/opt/nier' })
  $on('session.start', (_: unknown, e: any) => ({ cwd: e.cwd }))
  $on('session.measure', () => ({ changed: [] }))
  $on('session.usage', (_: unknown, e: any) => ({ value: e.breakdown === 'summary' ? now : { ...now, context: { ...now.context, breakdown: undefined } } }))
  $on('process.run', (_: unknown, e: any) => {
    expect(e.argv).toEqual(['/opt/nier', 'hook', 'context'])
    heard.push(JSON.parse(e.init.stdin))
    return { value: { exitCode: 0, stdout: '', stderr: '', ...answers.shift() } }
  })
  return { heard, set: (v: unknown) => (now = v) }
}

const start = { cwd: '/work', surface: null, isInteractive: false } as const
const settle = async () => { for (let i = 0; i < 20; i++) await new Promise(r => setTimeout(r, 0)) }
const measured = { context: { window: 1_000_000 }, rateLimits: [], changed: [] } as any

test('the percentage is the one of /context, not of the whole window, and an unchanged one is not said twice', async ($, on) => {
  const { heard, set } = nier(on)
  await $.session.start(start)
  await settle()
  expect(heard).toEqual([{ tokens: null, window: 1_000_000, percent: null }])
  set(usage(50_287))
  await $.session.measure(measured)
  await settle()
  await $.session.measure(measured)
  await settle()
  expect(heard.slice(1)).toEqual([{ tokens: 50_287, window: 1_000_000, percent: 25 }])
})

test('a figure Nier did not take is said again', async ($, on) => {
  const { heard, set } = nier(on, [{ exitCode: 1 }])
  set(usage(50_287))
  await $.session.start(start)
  await settle()
  await $.session.measure(measured)
  await settle()
  expect(heard).toEqual([usage(50_287), usage(50_287)].map(() => ({ tokens: 50_287, window: 1_000_000, percent: 25 })))
})

test('a Claude Code that gives no breakdown says nothing', async ($, on) => {
  const { heard, set } = nier(on)
  set({ startedAt: 0, context: { window: 1_000_000, tokens: 5, percent: 1 }, rateLimits: [] })
  await $.session.start(start)
  await settle()
  expect(heard).toEqual([])
})
