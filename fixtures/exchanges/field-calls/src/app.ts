import { notFound } from './handlers'
import { Simple } from './router'

interface Router {
  match(path: string): string | undefined
}

// Calls through fields: the values the code assigns are callees, and a value from
// outside (a parameter) is a gap (Rule 1.11).
export class App {
  router: Router
  #notFound = notFound

  constructor(router?: Router) {
    this.router = router ?? new Simple()
  }

  onNotFound(h: (path: string) => string) {
    this.#notFound = h
  }

  handle(path: string): string {
    const found = this.router.match(path)
    const out = found ?? this.#notFound(path)
    return out
  }
}
