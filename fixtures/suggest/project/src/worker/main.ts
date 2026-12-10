declare const worker: any
declare const handlers: { deliveryCompleted: () => void }

// Stage events: what runs when a stage's job ends. `cache.on("ready", …)` is not one.
export function main(): void {
  worker
    .on('delivery:completed', handlers.deliveryCompleted)
    .on('delivery:failed', () => undefined)
    .on('ready', () => undefined)
}
