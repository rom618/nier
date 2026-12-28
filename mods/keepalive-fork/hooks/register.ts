import type { Hook, Register, Timer } from 'claude-code'

type Api = Parameters<Hook<'session.start'>>[0]

const POLL_MS = 5000
const WARM_ENOUGH_MS = 10 * 60 * 1000

let timer: Timer | undefined
let busy = false
let handled = -1

// Why no fork may be sent now: the cache is cold, someone else just warmed it, or the plan limits Nier asks to respect are not met.
async function refusal($: Api, maxUsed: number | undefined) {
  const { promptCache, rateLimits } = await $.session.usage()
  const now = await $.clock.now()
  const until = promptCache?.expiresAt
  if (until !== undefined && until <= now) return { reason: 'cache cold' }
  if (until !== undefined && until - now > WARM_ENOUGH_MS) return { reason: 'already warm', expires_at: until }
  if (maxUsed === undefined) return undefined
  const used = rateLimits
    .filter(w => (w.kind === 'five_hour' || w.kind === 'seven_day') && !(w.resetsAt && Date.parse(w.resetsAt) <= now))
    .map(w => w.percentUsed)
  if (used.length > 0 && used.every(p => p < maxUsed)) return undefined
  return { reason: 'limits unknown or too high' }
}

async function answer($: Api, dir: string) {
  if (busy) return
  busy = true
  try {
    const sid = await $.session.id()
    const req = `${dir}/${sid}.request`
    if (!(await $.fs.exists(req))) return
    let id = -1
    let notAfter = Infinity
    let maxUsed: number | undefined
    try {
      const body = JSON.parse(await $.fs.read(req))
      id = Number(body.id)
      if (body.not_after !== undefined) notAfter = Number(body.not_after)
      if (body.max_used !== undefined) maxUsed = Number(body.max_used)
    } catch {
      return
    }
    if (!Number.isFinite(id) || id === handled) return
    handled = id
    if (Date.now() / 1000 > notAfter) return
    const no = await refusal($, maxUsed)
    if (no) {
      await $.fs.write(`${dir}/${sid}.answer`, JSON.stringify({ id, ok: false, ...no }) + '\n')
      return
    }
    await $.fs.write(`${dir}/${sid}.taken`, JSON.stringify({ id }) + '\n')
    const r = await $.model.fork({ prompt: 'Reply with only: ok', effort: 'low' })
    const reply = r.isAnswered
      ? { id, ok: true, cache_read: r.usage.cache_read_input_tokens, input: r.usage.input_tokens, output: r.usage.output_tokens }
      : { id, ok: false, reason: r.reason }
    await $.fs.write(`${dir}/${sid}.answer`, JSON.stringify(reply) + '\n')
  } catch {
    return
  } finally {
    busy = false
  }
}

async function start($: Api) {
  if (timer) return
  const runtime = (await $.env.get('XDG_RUNTIME_DIR')) || ''
  if (!runtime || timer) return
  const dir = `${runtime}/cache-keepalive-fork`
  timer = $.clock.every(POLL_MS, () => {
    void answer($, dir)
  })
}

export const register: Register = (on) => {
  on('session.start', async ($, e, next) => {
    const result = await next(e)
    await start($)
    return result
  })

  on('turn.complete', async ($, e, next) => {
    const result = await next(e)
    if (!e.agentId) await start($)
    return result
  })
}
