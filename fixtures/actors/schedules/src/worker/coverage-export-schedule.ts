import type { AddJobOptions } from '@acme/queue'

// A stable id, so a restart updates the schedule in place.
export function buildCoverageExportScheduleJobOptions(cron: string): AddJobOptions {
  return { repeat: cron, jobId: 'coverage-export-schedule' }
}
