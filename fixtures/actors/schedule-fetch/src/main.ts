import { Queue } from 'bullmq'

// The worker asks the Server for the digest's settings when it starts, and schedules the
// digest with them: that request is part of the schedule (Rule 6.18). Its health check is
// startup work no add uses, and stays out.
export async function main(): Promise<void> {
  const settings = await fetch('/settings')
  await fetch('/health')
  const digests = new Queue('digest')
  await digests.add('send', { settings }, { repeat: { pattern: '0 7 * * *' } })
}
