import { defineConfig, type Plugin } from "vite";
import { readFileSync } from "node:fs";
import { fileURLToPath } from "node:url";

// The local program id changes on every `scripts/local-demo.sh` run: serve the current one from
// .local/demo/program.id, so the page finds it without a rebuild.
const localProgram: Plugin = {
  name: "local-program-id",
  configureServer(server) {
    server.middlewares.use("/local/program.id", (_req, res) => {
      try {
        res.end(readFileSync(fileURLToPath(new URL("../.local/demo/program.id", import.meta.url)), "utf8").trim());
      } catch {
        res.statusCode = 404;
        res.end("");
      }
    });
  },
};

// The published page runs and loads only its own files, and tells no other site who sent the reader.
// Build only: the dev server injects inline styles and opens a websocket.
const policy: Plugin = {
  name: "content-security-policy",
  apply: "build",
  transformIndexHtml: () =>
    process.env.PAGES
      ? [
          { tag: "meta", attrs: { "http-equiv": "Content-Security-Policy", content: "default-src 'none'; script-src 'self'; style-src 'self'; font-src 'self'; connect-src 'self'; base-uri 'none'; form-action 'none'" }, injectTo: "head-prepend" },
          { tag: "meta", attrs: { name: "referrer", content: "no-referrer" }, injectTo: "head-prepend" },
        ]
      : [],
};

export default defineConfig({
  plugins: [localProgram, policy],
  // Relative asset paths, so the build works under any GitHub Pages subpath.
  base: "./",
  // PAGES=1 (the GitHub Pages build) builds only the stats page: the live page needs the wasm decoder
  // and a local validator.
  build: { rollupOptions: { input: process.env.PAGES ? { stats: "stats.html" } : { main: "index.html", stats: "stats.html" } } },
  server: { fs: { allow: [".."] } },
});
