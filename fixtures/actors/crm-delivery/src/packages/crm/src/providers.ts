// The package's one seam to the CRM: commands call providers.hubspot.<method>. The
// project catalog names it by package and type, `@acme/crm` Providers.hubspot.*, though
// commands import it as ./providers.js (Rule 1.15).
export interface HubspotApi {
  createDeal(input: { name: string }): Promise<{ id: string }>
}

export class Providers {
  readonly hubspot: HubspotApi

  constructor(api: HubspotApi) {
    this.hubspot = api
  }
}
