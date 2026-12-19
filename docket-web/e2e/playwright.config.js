// Runs against target/debug/dk and target/debug/dk-web: run `cargo build --workspace` first.
const { defineConfig } = require('@playwright/test');

module.exports = defineConfig({
  testDir: './tests',
  timeout: 60_000,
  expect: { timeout: 15_000 },
  workers: 2,
  reporter: process.env.CI ? 'line' : 'list',
  use: { browserName: 'chromium', headless: true },
});
