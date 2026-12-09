import type { PrismaClient } from "@prisma/client";
import type { NextApiResponse } from "next";

import { SlotRepo } from "@acme/repo/slots";

// A workspace package by name (Rule 1.14), written types and the catalog's Database and
// Client (Rules 1.15, 6.7, 6.8), and optional chaining.
interface Options {
  ctx: { db: PrismaClient; res?: NextApiResponse };
  input: { uid: string };
}

export const reserve = async ({ ctx, input }: Options) => {
  const { db, res } = ctx;
  const { uid } = input;
  const repo = new SlotRepo(db);
  const taken = await repo.taken(uid);
  if (!taken) {
    await db.slot.create({ data: { uid } });
  }
  res?.setHeader("Set-Cookie", uid);
  return { uid };
};
