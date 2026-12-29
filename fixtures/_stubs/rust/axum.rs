//! Just enough of axum for the Rust fixtures to compile (tests/compile.rs in flowmap-lang-rust).

pub mod extract {
    pub struct Path<T>(pub T);
}

pub mod routing {
    pub struct MethodRouter;

    pub fn get<H>(_handler: H) -> MethodRouter {
        MethodRouter
    }
}

pub struct Router;

impl Router {
    pub fn new() -> Self {
        Self
    }

    pub fn route(self, _path: &str, _method_router: routing::MethodRouter) -> Self {
        self
    }
}
