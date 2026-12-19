Vendored, unmodified, so the page needs no build step (docs/specs/gui.md).

| File | Package | License |
|---|---|---|
| preact-htm.js | htm 3.1.1, `htm/preact/standalone.module.js` (bundles Preact and its hooks) | Apache-2.0 (htm), MIT (Preact) |
| marked.js | marked 15.0.12, `lib/marked.esm.js` | MIT |
| purify.js | dompurify 3.5.1, `dist/purify.es.mjs` | Apache-2.0 or MPL-2.0 |
| ghostty-web.js, __vite-browser-external-2447137e.js | ghostty-web 0.4.0, `dist/` (the WASM of libghostty's VT parser is inlined); the second file is imported by the first only outside a browser | MIT |

To update one, `npm pack <package>@<version>`, copy the same file from the tarball, and update this table.
