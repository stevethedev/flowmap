import { QueueName } from '@acme/queue'

export class CoverageExportStage {
  readonly name = QueueName.CoverageExport

  async handle(job: { data: object }) {
    return { exported: job.data }
  }
}
