# Flowmap

Data flow maps from your code. Flowmap reads a TypeScript codebase without running it and draws what each part
exchanges with the others: `Exchange {Click} For {blob}`, down to the function that makes the blob.

Status: scaffold and test harness. See `CLAUDE.md` for the plan and `docs/` for the design and analyzer spec.

```sh
cargo test --workspace
```
