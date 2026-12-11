import { useCallback, useState } from "react";

export function useMarker() {
  const [last, setLast] = useState<string | null>(null);
  const mark = useCallback((name: string) => setLast(name), []);
  return { last, mark };
}
