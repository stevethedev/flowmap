---
"flowmap": minor
---

Flowmap now reads Rust. Point it at a crate or a Cargo workspace and a use case whose entry is a `.rs` function
(`src/main.rs#main`) draws the same data flow diagram as TypeScript: what goes in and out of each function, where data is renamed,
struct fields as parts, `&mut` changes through callees, statics as stores, and the file system, terminal, environment, HTTP
clients (`reqwest`), a database (`rusqlite`) and channels as actors. Find use cases lists each binary's `main`, axum and actix
routes and `tokio::spawn` tasks; a route's closure is its own use case, named by its line. Nothing in the crate is built or run:
no `cargo`, no build scripts, no macro expansion. A macro the catalog does not know makes its result from its arguments, as any
unknown call does. Rust is read at Tier 1 only. Also fixed for both languages: a value a route's setup read through a helper (a
file read before the route is registered) no longer shows that helper as unbalanced.
