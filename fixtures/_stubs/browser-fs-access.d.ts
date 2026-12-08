declare module "browser-fs-access" {
  export function fileOpen(options?: { extensions?: string[] }): Promise<File>;
  export function fileSave(blob: Blob, options?: { fileName?: string }): Promise<FileSystemFileHandle | null>;
}
