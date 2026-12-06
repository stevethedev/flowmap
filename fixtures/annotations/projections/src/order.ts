import { total } from "./sum";

export function summarize(order: { items: { price: number }[]; coupon?: string }) {
  const { items, coupon } = order;
  const t = total(items);
  const summary = { total: t, coupon };
  return summary;
}
