import React, { memo, useMemo } from "react";

type Props = { items: string[]; onPick: (item: string) => void };

export const List = memo(function List({ items, onPick }: Props) {
  const sorted = useMemo(() => [...items].sort(), [items]);
  return <ul>{sorted.map((item) => <li onClick={() => onPick(item)}>{item}</li>)}</ul>;
});
