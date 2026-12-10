import { PrismaClient } from '@prisma/client'

// The transaction runs its function with tx, a client like prisma, so tx's queries are
// the Database's to answer; the call gives back what the function returns (Rule 6.11).
export async function reserve(prisma: PrismaClient, uid: string) {
  const slot = await prisma.$transaction(async (tx) => {
    const taken = await tx.slot.findFirst({ where: { uid } })
    if (taken) return taken
    return await tx.slot.create({ data: { uid } })
  })
  return slot
}
