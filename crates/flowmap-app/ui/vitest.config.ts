import { defineConfig } from "vitest/config";

// Pure modules run in Node; a component test asks for jsdom with `// @vitest-environment jsdom`.
// CSS is left empty in tests, except tokens.css, which tokens.test.ts reads for its colours, and bars.css, whose
// toolbar widths bars.test.ts checks.
export default defineConfig({
  test: {
    environment: "node",
    include: ["src/**/*.test.{ts,tsx}"],
    css: { include: [/tokens\.css/, /bars\.css/] },
  },
});
