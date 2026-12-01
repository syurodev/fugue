import { defineConfig } from "@playwright/test";

export default defineConfig({
  testDir: "./e2e",
  timeout: 30_000,
  fullyParallel: false,
  reporter: "list",
  use: {
    viewport: { width: 1280, height: 900 },
    deviceScaleFactor: 2,
  },
});
