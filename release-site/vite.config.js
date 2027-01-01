import { defineConfig } from "vite";

export default defineConfig({
  root: "web",
  oxc: {
    jsx: {
      runtime: "automatic",
      importSource: "preact",
    },
  },
  build: {
    outDir: "../build",
    emptyOutDir: false,
    cssCodeSplit: false,
    assetsInlineLimit: 0,
    sourcemap: false,
    rollupOptions: {
      input: "web/main.jsx",
      output: {
        format: "es",
        entryFileNames: "app-script.js",
        assetFileNames: (asset) => (asset.names?.some((name) => name.endsWith(".css")) ? "app.css" : "[name][extname]"),
        codeSplitting: false,
      },
    },
  },
});
