import React from "react";
import { useMarker } from "./useMarker";

export function Page({ name }: { name: string }) {
  const { last, mark } = useMarker();
  return <button onClick={() => mark(name)}>{last}</button>;
}
