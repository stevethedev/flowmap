---
"flowmap": minor
---

Flowmap now checks every use case when a project opens and after each save. Use cases whose function or site moved are
marked in the picker ("2 use cases need attention"), with where they may have gone, found only from names in the code:
the same function in another file, the one method left in its class, or the same key elsewhere. Preview a repair on the
canvas before re-pointing, pick the function yourself through search, or remove the use case. A use case found by line is
offered, once, the key of the call it is handed to, which survives edits above it.
