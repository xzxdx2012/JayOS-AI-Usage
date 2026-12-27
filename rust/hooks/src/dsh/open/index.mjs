import { readFileSync, watch } from "node:fs"
import { fileURLToPath } from "node:url"

const FOLDER = fileURLToPath(new URL(".", import.meta.url))
const FRESH = 60000
const HOLD = 60000

export const name = "jayos-open"

function wanted(after) {
  try {
    const { session, at } = JSON.parse(readFileSync(FOLDER + "request.json", "utf8"))
    if (at > after && Date.now() - at < FRESH) return { session, at }
  } catch {}
}

export function apply(ctx) {
  ctx.inject(["webServer"], (web) => {
    web.effect(() => {
      const waiting = new Map()
      const reply = (res, body) => {
        clearTimeout(waiting.get(res)?.timer)
        waiting.delete(res)
        if (res.writableEnded || res.destroyed) return
        res.writeHead(200, { "content-type": "application/json", "cache-control": "no-store" })
        res.end(JSON.stringify(body))
      }
      const look = () => {
        for (const [res, { after }] of waiting) {
          const next = wanted(after)
          if (next) reply(res, next)
        }
      }
      const watcher = watch(FOLDER, look)
      watcher.on("error", () => {})
      const off = web.webServer.register({
        kind: "exact",
        path: "/jayos-open/next",
        auth: "required",
        handler(req, res, peer) {
          if (peer?.principal.kind !== "owner") {
            res.writeHead(403)
            res.end()
            return
          }
          const after = Number(new URL(req.url, "http://localhost").searchParams.get("after")) || 0
          waiting.set(res, { after, timer: setTimeout(reply, HOLD, res, {}) })
          res.on("close", () => reply(res, {}))
          look()
        },
      })
      return () => {
        off()
        watcher.close()
        for (const res of [...waiting.keys()]) reply(res, {})
      }
    }, "jayos-open: requests")
  })
}
