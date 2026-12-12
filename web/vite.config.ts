import { defineConfig, type Plugin } from "vite";

// The published page runs and loads only its own files, and tells no other site who sent the reader.
// Build only: the dev server injects inline styles and opens a websocket.
const policy: Plugin = {
  name: "content-security-policy",
  apply: "build",
  transformIndexHtml: () => [
    { tag: "meta", attrs: { "http-equiv": "Content-Security-Policy", content: "default-src 'none'; script-src 'self'; style-src 'self'; font-src 'self'; connect-src 'self'; base-uri 'none'; form-action 'none'" }, injectTo: "head-prepend" },
    { tag: "meta", attrs: { name: "referrer", content: "no-referrer" }, injectTo: "head-prepend" },
  ],
};

export default defineConfig({
  plugins: [policy],
  // Relative asset paths, so the build works under any GitHub Pages subpath.
  base: "./",
  build: { rollupOptions: { input: { stats: "stats.html" } } },
});
