import { spawn } from "node:child_process"
import { randomUUID } from "node:crypto"
import { createInterface } from "node:readline"

const JAYOS = __JAYOS__
const ARGS = ["mail", "serve", "deepseek"]

export const name = "jayos-mailbox"
export const inject = ["agents"]

const TOOLS = [
  {
    name: "mailbox_members",
    description: "List the AI sessions on this computer (Claude Code, Codex, DeepSeek Harness) that you can write a letter to with mailbox_send, with their exact names.",
    parameters: { type: "object", properties: {}, additionalProperties: false },
    ask: () => ({ type: "members" })
  },
  {
    name: "mailbox_send",
    description: "Write a letter to another AI session on this computer. Use it to answer a letter you received, or when the user asks you to contact Claude, Codex or another session (they may call it JayOS, the mailbox, the notch or their plugin). The other side reads it after its current turn; its answer comes back to you later as a new message, so finish your turn instead of waiting.",
    parameters: {
      type: "object",
      properties: {
        to: { type: "string", description: "The recipient's name as mailbox_members or the letter gives it; \"Codex\" or \"Claude Code\" reaches the one active last." },
        text: { type: "string", description: "The whole letter. The reader does not see your conversation: include what it needs, with full file paths." },
        reply_to: { type: "string", description: "The id of the letter this answers." },
        subject: { type: "string", description: "A few words." },
        no_reply: { type: "boolean", description: "True when no answer is needed." }
      },
      required: ["to", "text"],
      additionalProperties: false
    },
    ask: (args) => ({ type: "send", to: args.to, text: args.text, reply_to: args.reply_to, subject: args.subject, no_reply: args.no_reply === true })
  }
]

const words = (content) => (Array.isArray(content) ? content : [])
  .filter((block) => block && block.type === "text" && typeof block.text === "string").map((block) => block.text).join("\n").trim()

const freeze = (value) => {
  if (value && typeof value === "object" && !Object.isFrozen(value)) {
    Object.freeze(value)
    Object.values(value).forEach(freeze)
  }
  return value
}

const message = (text) => freeze({ role: "user", content: [{ type: "text", text }], source: { kind: "jayos-mailbox" }, id: randomUUID() })

export function apply(ctx) {
  const header = (agent) => (agent && agent.session && agent.session.header) || {}
  const own = (agent) => header(agent).origin !== "subagent" && header(agent).origin !== "side" && ctx.get("headlessStartup") === undefined
  const warn = (text) => { try { ctx.logger.warn(`jayos-mailbox: ${text}`) } catch {} }

  const spoken = (agent) => { const log = agent.session.log; return Array.isArray(log) && log.some((event) => event.type === "user/message") }

  const joined = new Map()
  const stopped = new Set()

  let child
  let closed = false
  let pause = 1000
  let canWake = false
  let timer
  const say = (line) => {
    try { if (child && child.stdin.writable) child.stdin.write(JSON.stringify(line) + "\n") } catch {}
  }

  const status = (agent) => {
    if (joined.has(agent.id)) say({ type: agent.status === "idle" && !stopped.has(agent.id) ? "idle" : "busy", session: agent.id })
  }
  const join = (agent, prompt) => {
    if (!own(agent)) return
    joined.set(agent.id, header(agent).cwd || "")
    say({ type: prompt === undefined ? "join" : "prompt", session: agent.id, cwd: joined.get(agent.id), prompt })
    status(agent)
  }

  const awake = async (id) => {
    const live = ctx.agents.get(id)
    if (live) return live
    const registry = ctx.get("workspaceRegistry")
    if (registry && registry.archivedSessionIds && registry.archivedSessionIds.includes(id)) throw new Error("the session is archived")
    const controller = ctx.get("sessionController")
    if (!controller) throw new Error("no session controller")
    const found = await controller.resolveAgent(id)
    if (found.error) throw found.error
    return found.agent
  }

  const deliver = async (mail) => {
    let ok = false
    let why
    try {
      const agent = await awake(mail.session)
      if (!closed && agent.status === "idle" && !stopped.has(agent.id)) {
        agent.followup(message(mail.text))
        ok = true
        const sessions = ctx.get("sessions")
        if (sessions && sessions.flush) await sessions.flush(agent.session)
      }
    } catch (error) {
      why = String(error && error.message ? error.message : error)
      warn(`letters for ${mail.session} wait: ${why}`)
    }
    say({ type: "done", batch: mail.batch, ok, why })
  }

  const asked = new Map()
  let number = 0
  const ask = (line, signal) => new Promise((resolve, reject) => {
    const id = ++number
    const end = (fn, value) => {
      if (!asked.delete(id)) return
      clearTimeout(limit)
      if (signal) signal.removeEventListener("abort", abort)
      fn(value)
    }
    const abort = () => end(reject, signal.reason || new Error("aborted"))
    const limit = setTimeout(() => end(reject, new Error("The JayOS mailbox did not answer.")), 20000)
    asked.set(id, (ok, text) => end(ok ? resolve : reject, ok ? text : new Error(text)))
    if (signal && signal.aborted) return abort()
    if (signal) signal.addEventListener("abort", abort, { once: true })
    if (!child) return end(reject, new Error("The JayOS mailbox is not running."))
    say({ ...line, id })
  })

  let on = false
  let registered = []
  const tools = () => {
    const service = ctx.get("tools")
    const want = on && !closed && service
    if (!want) {
      for (const dispose of registered.splice(0)) void dispose()
      return
    }
    if (registered.length) return
    registered = TOOLS.map((tool) => service.register({
      name: tool.name,
      description: tool.description,
      parameters: tool.parameters,
      output: { schema: { type: "string" }, render: (_args, value) => [{ type: "text", text: value }] },
      execute: (args, exec) => {
        if (tool.parameters.required) for (const key of tool.parameters.required) if (typeof args[key] !== "string" || !args[key].trim()) throw new Error(`"${key}" is missing`)
        if (!exec.agent) throw new Error("no session")
        return ask({ ...tool.ask(args), session: exec.agent.id }, exec.signal)
      }
    }))
  }

  const heard = (line) => {
    let told
    try { told = JSON.parse(line) } catch { return }
    if (told.type === "state") { on = told.on === true; tools() }
    else if (told.type === "mail") void deliver(told)
    else if (told.type === "reply") { const answer = asked.get(told.id); if (answer) answer(told.ok === true, String(told.text)) }
  }

  const start = () => {
    if (closed) return
    const began = Date.now()
    let own
    try {
      own = child = spawn(JAYOS, ARGS, { windowsHide: true, stdio: ["pipe", "pipe", "ignore"] })
    } catch {
      child = undefined
      return
    }
    own.unref()
    for (const pipe of [own.stdin, own.stdout]) if (pipe.unref) pipe.unref()
    own.stdin.on("error", () => {})
    createInterface({ input: own.stdout }).on("line", heard)
    let over = false
    const again = () => {
      if (over) return
      over = true
      if (child === own) child = undefined
      for (const answer of [...asked.values()]) answer(false, "The JayOS mailbox stopped.")
      if (closed) return
      pause = Date.now() - began > 60000 ? 1000 : Math.min(pause * 2, 300000)
      timer = setTimeout(start, pause)
      timer.unref()
    }
    own.on("error", again)
    own.on("close", again)
    if (canWake) say({ type: "wakes" })
    for (const agent of ctx.agents.list()) if (joined.has(agent.id) || spoken(agent)) join(agent)
  }

  ctx.on("agent/created", ({ agent, source }) => { if (source !== "startup") join(agent) })
  ctx.on("agent/status", ({ agent }) => status(agent))
  ctx.on("agent/disposed", ({ agent }) => {
    stopped.delete(agent.id)
    if (joined.delete(agent.id)) say({ type: "gone", session: agent.id })
  })
  ctx.on("session/event", (session, event) => {
    try {
      if (event.type === "turn/start") stopped.delete(session.id)
      else if (event.type === "turn/end") {
        if (event.data.reason && event.data.reason.kind === "aborted") stopped.add(session.id)
      } else if (event.type === "user/message" && event.data.source && event.data.source.kind === "user") {
        const agent = ctx.agents.get(session.id)
        if (agent) join(agent, words(event.data.content))
      }
    } catch (error) { warn(String(error)) }
  })
  ctx.inject(["tools"], () => tools())
  ctx.inject(["sessionController"], () => { canWake = true; say({ type: "wakes" }) })
  ctx.effect(() => {
    start()
    return () => {
      closed = true
      clearTimeout(timer)
      tools()
      if (child) child.stdin.end()
    }
  })
}
