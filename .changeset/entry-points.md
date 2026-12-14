---
"flowmap": minor
---

Find use cases now also finds cron and node-schedule jobs, tRPC procedures, Next.js route handlers and DOM events, from
`[[entry_point]]` catalog entries. Teach a call your team uses to register work (`registerJob(name, fn)`) as "Registers a
function that runs later", and Find use cases lists each function it registers. A call an entry point names is no longer
listed as unknown.
