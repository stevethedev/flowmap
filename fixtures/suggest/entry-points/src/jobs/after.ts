import { registerAfter } from '@acme/jobs'
import { sendDigest } from './send'

// Visible when it runs: it asks the Server.
function before(): Promise<Response> {
  return fetch('/before')
}

async function digest(): Promise<void> {
  await sendDigest()
}

// Argument 2 is the job: `before` is not it.
export function startAfter(): void {
  registerAfter('digest', before, digest)
}

// Inline handlers: argument 2 is the job, not the first function made in the call.
export function startInline(): void {
  registerAfter('inline-digest', () => before(), () => digest())
}

// A first argument with a space is no key: the site is the job's line, and still argument 2.
export function startSpaced(): void {
  registerAfter('digest job', () => before(), () => digest())
}

// A handler behind a type-only wrapper is still argument 2, inline or named.
export function startWrappedJob(): void {
  registerAfter('wrapped-job', () => before(), (() => digest()) as () => Promise<void>)
}

export function startWrappedNamed(): void {
  registerAfter('wrapped-named', before, digest as () => Promise<void>)
}
