window.__ModuleLoader__.load({ id: "jayos-open", factory: () => ({
  name: "jayos-open",
  inject: ["uiWorkspace", "workspaces"],
  apply(ctx) {
    if (location.protocol !== "dsh-app:") return
    ctx.effect(() => {
      const stop = new AbortController()
      const pause = (ms) => new Promise((resolve) => setTimeout(resolve, ms))
      let after = 0
      const show = async ({ session, at }) => {
        for (let tries = 0; tries < 80 && after === at && !stop.signal.aborted; tries++) {
          const list = ctx.workspaces.list.getSnapshot()
          if (list.phase === "ready") {
            if (list.archivedSessionIds.includes(session)) return
            try {
              ctx.uiWorkspace.openSession(session)
              return
            } catch {}
          }
          await pause(250)
        }
      }
      const listen = async () => {
        while (!stop.signal.aborted) {
          try {
            const response = await fetch(`jayos-open/next?after=${after}`, { signal: stop.signal, cache: "no-store" })
            if (!response.ok) throw new Error(response.statusText)
            const next = await response.json()
            if (next.session) {
              after = next.at
              void show(next)
            }
          } catch {
            await pause(3000)
          }
        }
      }
      void listen()
      return () => stop.abort()
    }, "jayos-open: listen")
  },
}) })
