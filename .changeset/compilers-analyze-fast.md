---
"flowmap": minor
---

Analyzing a codebase with a deep call graph, such as a compiler, no longer runs out of memory: a function reached the same way from many places is walked once, so Hedge's whole `hedge build` reads in about 16 seconds. Command-line programs now show the file system and the terminal as actors: what they read and write with `node:fs`, and what they print to `stdout` and `stderr`. Data made the same way from the same inputs on different paths are now one datum, so a few labels that were numbered apart (`decoded`, `decoded#2`) are now one.
