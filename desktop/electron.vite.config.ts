import { resolve } from "node:path";
import tailwindcss from "@tailwindcss/vite";
import react from "@vitejs/plugin-react";
import { defineConfig } from "electron-vite";

// Output layout: out/main/{index,hostlink}.js, out/preload/index.js and
// out/renderer. The hostlink utility process is a second entry of the main
// build. Main and preload are CommonJS: a sandboxed preload cannot be ESM.
export default defineConfig({
  main: {
    build: {
      rollupOptions: {
        input: { index: resolve("src/main/index.ts"), hostlink: resolve("src/hostlink/main.ts") },
      },
    },
  },
  preload: {
    build: {
      rollupOptions: { input: { index: resolve("src/preload/index.ts") } },
    },
  },
  renderer: {
    resolve: {
      alias: {
        "@": resolve("src"),
      },
    },
    build: {
      minify: true,
      // Local Electron app bundles a lazy 2.1 MB Shiki highlight worker and 778 kB C++ grammar on disk.
      chunkSizeWarningLimit: 2500,
      rolldownOptions: {
        onwarn(warning, defaultHandler) {
          if (
            warning.code === "MODULE_LEVEL_DIRECTIVE" &&
            warning.message.includes('"use no memo"') &&
            (warning.id ?? warning.message).includes("react-compiler-runtime")
          ) {
            return;
          }
          defaultHandler(warning);
        },
      },
    },
    plugins: [react(), tailwindcss()],
  },
});
