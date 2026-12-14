---
"flowmap": minor
---

Teach Flowmap a call it cannot see into, from inside the app. Diagnostics lists the calls into outside packages that no catalog entry covers; Teach opens a panel where you say what the call does in plain words (sends data out, asks someone, reads or writes a store, runs a function, chains, or nothing that matters), click the argument it sends, and pick how widely the entry applies, with how many calls each choice covers across your use cases. Preview shows the change on the diagram, marked as Compare marks a commit, before anything is written; Save adds the entry to `.flowmap/catalog.toml` and redraws. The TOML the entry is written as can be seen and edited by hand.
