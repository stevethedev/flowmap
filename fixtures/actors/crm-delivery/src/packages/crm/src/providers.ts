// The package's one seam to the CRM: commands call providers.crm.<method>. The
// project catalog names it by package and type, `@acme/crm` Providers.crm.*, though
// commands import it as ./providers.js (Rule 1.15).
export interface CrmApi {
  createDeal(input: { name: string }): Promise<{ id: string }>
}

export class Providers {
  readonly crm: CrmApi

  constructor(api: CrmApi) {
    this.crm = api
  }
}
