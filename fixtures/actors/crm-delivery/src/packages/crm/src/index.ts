import { Providers, type HubspotApi } from './providers.js'

export abstract class Command<T> {
  abstract invoke(providers: Providers): Promise<T>
}

export class CreateDealCommand extends Command<{ id: string }> {
  readonly #name: string

  constructor(name: string) {
    super()
    this.#name = name
  }

  async invoke(providers: Providers): Promise<{ id: string }> {
    return await providers.hubspot.createDeal({ name: this.#name })
  }
}

export class CrmClient {
  readonly #providers: Providers

  constructor(api: HubspotApi) {
    this.#providers = new Providers(api)
  }

  async execute<T>(command: Command<T>): Promise<T> {
    return await command.invoke(this.#providers)
  }
}
