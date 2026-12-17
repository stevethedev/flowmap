declare module "lodash-es" {
  export function kebabCase(s: string): string;
}
declare module "mime-types" {
  export function lookup(path: string): string | false;
}
declare module "slugify-lite" {
  export function slugify(s: string): string;
}
declare module "http-sdk" {
  export const client: { fetch(path: string): Promise<string> };
}
declare module "rest-api" {
  const api: { get(path: string): string };
  export default api;
}
declare module "sql-tag" {
  export function sql(strings: TemplateStringsArray, ...values: unknown[]): string;
}
declare module "store-sdk" {
  export class Store {
    get(key: string): Promise<string>;
  }
}
declare module "cache-sdk" {
  export default class Cache {
    read(key: string): string;
  }
}
