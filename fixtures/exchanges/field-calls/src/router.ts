export class Simple {
  routes: string[] = []

  match(path: string): string | undefined {
    const hit = this.routes.find((r) => r === path)
    return hit
  }
}
