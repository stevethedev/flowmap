export interface BusinessCard { name: string; email: string; phone?: string }

export function makeCard(name: string, email: string, phone?: string): BusinessCard {
  return { name, email, phone };
}
