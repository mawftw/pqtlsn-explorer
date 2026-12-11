import { defineConfig, type Plugin } from "vite";
import { readFileSync } from "node:fs";
import { fileURLToPath } from "node:url";

// The local program id changes on every `scripts/local-demo.sh` run: serve the current one from
// .local/program.id, so the page finds it without a rebuild.
const localProgram: Plugin = {
  name: "local-program-id",
  configureServer(server) {
    server.middlewares.use("/local/program.id", (_req, res) => {
      try {
        res.end(readFileSync(fileURLToPath(new URL("../.local/program.id", import.meta.url)), "utf8").trim());
      } catch {
        res.statusCode = 404;
        res.end("");
      }
    });
  },
};

export default defineConfig({
  plugins: [localProgram],
  // Relative asset paths, so the build works under any GitHub Pages subpath.
  base: "./",
  build: { rollupOptions: { input: { main: "index.html", stats: "stats.html" } } },
  server: { fs: { allow: [".."] } },
});
