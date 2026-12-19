import { Queue } from 'bullmq'

let payload: { to: string } | undefined

// What the digest's add is given comes from the worker's input through a store write
// (`payload = input`) and from the Server through an update (`job.settings = settings`): both
// are part of the schedule (Rule 6.18). The status write feeds no add and stays out.
export async function main(input: { to: string }, job: { settings?: unknown }, status: string): Promise<void> {
  payload = input
  lastStatus = status
  const settings = await fetch('/settings')
  job.settings = settings
  const digests = new Queue('digest')
  await digests.add('send', { payload, job }, { repeat: { pattern: '0 7 * * *' } })
}

let lastStatus = ''
