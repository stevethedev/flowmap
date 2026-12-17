---
"flowmap": minor
---

Flowmap now lists the calls into outside packages that no catalog entry covers: `flowmap unknown <src> --entry …` prints each one with where it is called and the keys a catalog entry could take, with how many calls each would match. A `[[ignore]]` entry in `.flowmap/catalog.toml` marks a call as having no effect that matters. The app reads `.flowmap/*.toml` again when you edit them, so a catalog or use-case change shows without reopening the project.
