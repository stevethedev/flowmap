declare module "node:http" {
  export class ServerResponse {
    statusCode: number;
    setHeader(name: string, value: string | number): this;
    getHeader(name: string): string | number | undefined;
    write(chunk: string): boolean;
    end(chunk?: string): this;
  }
}
declare function require(id: string): any;
declare var module: { exports: any };
declare var exports: any;
