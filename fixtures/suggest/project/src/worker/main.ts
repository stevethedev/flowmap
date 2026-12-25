declare const worker: any

// Stage events: what runs when a stage's job ends. `cache.on("ready", …)` is not one.
export function main(): void {
  const handlers = { deliveryCompleted: (): void => undefined }
  worker
    .on('delivery:completed', handlers.deliveryCompleted)
    .on('delivery:failed', () => undefined)
    .on('ready', () => undefined)
}
