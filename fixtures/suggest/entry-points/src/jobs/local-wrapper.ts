import { add } from 'unseen-scheduler'

// The team's own wrapper, in the workspace: it hands the job to a scheduler nothing describes.
export function enqueueAfter(name: string, before: () => Promise<Response>, job: () => Promise<Response>): void {
  void before()
  add(name, job)
}
