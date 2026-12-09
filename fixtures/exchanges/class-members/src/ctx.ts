// Private members, a getter that returns a function, a setter, and a constructor
// (Rules 1.7, 1.11).
export class Ctx {
  #status = 200
  #res: string | undefined

  constructor(status: number) {
    this.#status = status
  }

  get text() {
    return (body: string) => this.#make(body)
  }

  get res(): string | undefined {
    return this.#res
  }

  set res(r: string | undefined) {
    this.#res = r
  }

  #make(body: string): string {
    const line = `${this.#status} ${body}`
    return line
  }
}
