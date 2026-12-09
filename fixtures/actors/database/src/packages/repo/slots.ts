import type { PrismaClient } from "@prisma/client";

// A field typed by its constructor's parameter property (Rule 1.15).
export class SlotRepo {
  constructor(private db: PrismaClient) {}

  async taken(uid: string) {
    const slot = await this.db.slot.findFirst({ where: { uid } });
    return slot;
  }
}
