import { add } from 'unseen-scheduler'

function before(): Promise<Response> {
  return fetch('/class-wrapped-before')
}

function job(): Promise<Response> {
  return fetch('/class-wrapped-job')
}

// The team's wrapper as a workspace class's method: the entry point names the call, so the job runs later.
class Scheduler {
  enqueueAfter(name: string, first: () => Promise<Response>, run: () => Promise<Response>): void {
    void first()
    add(name, run)
  }
}

export function startClassWrapped(): void {
  const scheduler = new Scheduler()
  scheduler.enqueueAfter('class-wrapped', before, job)
}

function heldBefore(): Promise<Response> {
  return fetch('/held-wrapped-before')
}

function heldJob(): Promise<Response> {
  return fetch('/held-wrapped-job')
}

// And as a function an object a function returns holds.
function makeJobs() {
  return {
    enqueueAfter: (name: string, first: () => Promise<Response>, run: () => Promise<Response>): void => {
      void first()
      add(name, run)
    },
  }
}

export function startHeldWrapped(): void {
  const jobs = makeJobs()
  jobs.enqueueAfter('held-wrapped', heldBefore, heldJob)
}
