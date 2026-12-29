import type { Hook, Register } from 'claude-code'

type Api = Parameters<Hook<'session.start'>>[0]

let sent = ''
let busy = false
let again = false

// `context.percent` is of the model's window; /context and the status line count up to where Claude Code compacts, as the breakdown does.
async function figure($: Api) {
  const { context } = await $.session.usage({ breakdown: 'summary' })
  if (!context.breakdown) return ''
  const tokens = context.tokens ?? null
  return JSON.stringify({ tokens, window: context.window, percent: tokens === null ? null : context.breakdown.percentage })
}

async function report($: Api) {
  again = true
  if (busy) return
  busy = true
  try {
    const nier = await $.env.get('NIER_EXE')
    while (nier && again) {
      again = false
      const now = await figure($)
      if (!now || now === sent) continue
      sent = ''
      const { exitCode } = await $.process.run([nier, 'hook', 'context'], { stdin: now })
      if (exitCode === 0) sent = now
    }
  } catch {
    return
  } finally {
    busy = false
  }
}

export const register: Register = (on) => {
  on('session.start', async ($, e, next) => {
    const result = await next(e)
    void report($)
    return result
  })

  on('turn.step', async function* ($, e, next) {
    const result = yield* next(e)
    if (!e.agentId) void report($)
    return result
  })

  on('session.measure', async ($, e, next) => {
    const result = await next(e)
    void report($)
    return result
  })

  on('session.compact', async ($, e, next) => {
    const result = await next(e)
    if (!e.agentId) void report($)
    return result
  })
}
