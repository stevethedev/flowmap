declare module "browser-fs-access" {
  export function fileSave(blob: Blob, options?: { fileName?: string }): Promise<FileSystemFileHandle | null>;
}
