export const api = {
  load: (id: string) => ({ id, title: `Record ${id}` }),
  describe(record: { id: string; title: string }) {
    return `${record.title} (${record.id})`;
  },
};
