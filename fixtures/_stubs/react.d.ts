declare module "react" {
  export interface ReactElement { type: unknown; props: unknown }
  type FunctionComponent<P> = (props: P) => ReactElement | null;
  export function memo<P>(c: FunctionComponent<P>): FunctionComponent<P>;
  export class Component<P = {}, S = {}> {
    constructor(props: P);
    props: P;
    state: S;
    setState(patch: Partial<S>): void;
  }
  export function useCallback<T>(f: T, deps: unknown[]): T;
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
