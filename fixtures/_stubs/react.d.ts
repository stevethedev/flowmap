declare module "react" {
  export interface ReactElement { type: unknown; props: unknown }
  type Component<P> = (props: P) => ReactElement | null;
  export function memo<P>(c: Component<P>): Component<P>;
  export function useMemo<T>(f: () => T, deps: unknown[]): T;
  export function useState<S>(init: S): [S, (next: S) => void];
  export function createElement(type: unknown, props: unknown, ...children: unknown[]): ReactElement;
  const React: { createElement: typeof createElement };
  export default React;
}
declare namespace JSX {
  interface Element { type: unknown; props: unknown }
  interface IntrinsicElements { [tag: string]: Record<string, unknown> }
}
