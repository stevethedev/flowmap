---
"flowmap": minor
---

Find use cases now suggests a Scheduler use case for each repeatable job your code registers: a BullMQ `queue.add(name, job,
{ repeat })`, or your own queue client's add once its catalog entry names the options argument (`repeat_arg = 2`). The diagram
shows the Scheduler starting the function that adds the job, and the system view links the queue to the stage that runs from
it. A catalog entry on an interface's method now also covers your classes that implement it, and subpath exports such as
`@acme/queue/memory` resolve to their source.
