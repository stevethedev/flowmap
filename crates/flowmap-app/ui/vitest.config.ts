import { defineConfig } from "vitest/config";

// Pure modules run in Node; a component test asks for jsdom with `// @vitest-environment jsdom`.
export default defineConfig({
  test: {
    environment: "node",
    include: ["src/**/*.test.{ts,tsx}"],
  },
});
