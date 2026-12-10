import { CreateDealCommand, type CrmClient } from '@acme/crm'

interface StageConfig {
  readonly crm: CrmClient
}

// The client comes in a config object typed by an interface: destructured from the
// field, crm is a CrmClient (Rule 1.15). Each return gives status; the Queue gets the
// output's fields once each, not one status per return (Rule 2.13).
export class DeliveryStage {
  readonly #config: StageConfig

  constructor(config: StageConfig) {
    this.#config = config
  }

  async handle(job: { name: string; skip: boolean }) {
    const { crm } = this.#config
    if (job.skip) return { status: 'skipped', reason: 'asked' }
    const deal = await crm.execute(new CreateDealCommand(job.name))
    return { status: 'delivered', dealId: deal.id }
  }
}
