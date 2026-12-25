export class Stage {
  constructor(readonly name: string) {}

  async run(job: { id: string }): Promise<string> {
    return job.id;
  }
}
