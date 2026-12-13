import { resolve } from "node:path";
import { defineConfig } from "vitest/config";

// Tests run under Node, not Electron: the hostlink is tested against a fake
// host over a unix socket, the renderer logic through node's MessageChannel.
export default defineConfig({
  resolve: {
    alias: {
      "@": resolve("src"),
    },
  },
  test: {
    environment: "node",
    include: ["src/**/*.test.{ts,tsx}", "scripts/**/*.test.ts"],
    testTimeout: 20_000,
  },
});
