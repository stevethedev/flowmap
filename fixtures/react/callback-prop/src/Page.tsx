import React, { useState } from "react";
import { List } from "./List";

export function Page({ items }: { items: string[] }) {
  const [picked, setPicked] = useState<string | null>(null);
  return <List items={items} onPick={(item) => setPicked(item)} />;
}
