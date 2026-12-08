export class App {
  onExport(doc: string) {
    return new Blob([doc]);
  }
}
