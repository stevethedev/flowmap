One use case, `use-case.json`, over `src/`, and `groups.toml` as a project's `.flowmap/groups.toml` would hold it: `data/`
and `cache/` named "Persistence" (spec: Rule 10.6), and a group whose member is gone. Used by tests/groups.rs; named
`use-case.json` so the fixture walks pass it by.
