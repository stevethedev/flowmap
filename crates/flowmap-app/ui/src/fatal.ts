/**
 * Whether an error event is a failure worth showing. Browsers report a ResizeObserver whose
 * callback changed sizes again as an error, though nothing failed: resizing the side panel
 * makes React Flow's observer do just that.
 */
export function isFatal(message: string): boolean {
  return !message.startsWith("ResizeObserver loop");
}
