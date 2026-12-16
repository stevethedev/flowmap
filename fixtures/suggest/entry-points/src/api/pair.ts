// Two inline procedures on one line share its line site: only the first is offered.
export function makePair(t: any) {
  return t.router({ a: t.procedure.query(() => fetch('/a')), b: t.procedure.query(() => fetch('/b')) })
}
