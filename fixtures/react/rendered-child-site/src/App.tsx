import React from "react";
import { Child } from "./Child";

// The site is in a component App renders: the walk collects its handler there (Rule 6.17).
export function App({ drawing }: { drawing: Blob }) {
  return (
    <main>
      <Child drawing={drawing} />
    </main>
  );
}
