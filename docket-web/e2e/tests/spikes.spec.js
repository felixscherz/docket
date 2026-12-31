// The spike of terminals (docs/spikes/terminal.md).
const { test, expect } = require('@playwright/test');
const fs = require('node:fs');
const path = require('node:path');
const { Docket } = require('./harness');

let d;
test.beforeEach(async () => {
  d = new Docket();
  d.env.SHELL = '/bin/sh';
  await d.startServe();
  d.setUpWorkspace();
  await d.startWeb();
});
test.afterEach(() => d.stop());

test('a terminal opens in a tab, runs commands in the workspace and survives a reload', async ({ page }) => {
  const ws = path.join(d.project, 'workspaces/w');
  await page.goto(d.url);
  await page.getByTestId('ws-w').hover();
  await page.getByTestId('ws-w').getByTestId('new-terminal').click();
  await expect(page.getByTestId('terminal-status')).toHaveText('up');
  await expect(page.locator('.side [data-testid^="terminal-"]')).toHaveCount(1);
  // The text is drawn on a canvas, so the shell leaves a file to check.
  await page.waitForTimeout(500);
  await page.keyboard.type('echo "$DOCKET_NAME $(stty size)" > marker.txt\n');
  await expect.poll(() => fs.existsSync(path.join(ws, 'marker.txt')) && fs.readFileSync(path.join(ws, 'marker.txt'), 'utf8')).toMatch(/^w \d+ \d+/);
  const [, rows, cols] = fs.readFileSync(path.join(ws, 'marker.txt'), 'utf8').trim().split(' ').map(Number);
  expect(cols).toBeGreaterThan(80);
  expect(rows).toBeGreaterThan(24);
  await page.keyboard.type('ls --color=never; echo done\n');
  await page.waitForTimeout(500);
  await page.screenshot({ path: path.join(__dirname, '../test-results/terminal.png') });

  // The terminal outlives the page: after a reload its tab attaches again.
  await page.reload();
  await expect(page.getByTestId('terminal-status')).toHaveText('up');
  await page.keyboard.type('echo again > marker2.txt\n');
  await expect.poll(() => fs.existsSync(path.join(ws, 'marker2.txt'))).toBe(true);

  // Exiting the shell ends the terminal and leaves the sidebar.
  await page.keyboard.type('exit\n');
  await expect(page.getByTestId('terminal-status')).toHaveText('exited');
  await expect(page.locator('.side [data-testid^="terminal-"]')).toHaveCount(0);
});

test('a terminal opens in the project folder, from the sidebar and from the project tab', async ({ page }) => {
  await page.goto(d.url);
  const row = page.getByTestId('project-proj');
  const terminals = page.locator('.side [data-testid^="terminal-"]');
  await row.hover();
  await row.getByTestId('new-terminal').click();
  await expect(page.getByTestId('terminal-status')).toHaveText('up');
  await expect(terminals).toHaveCount(1);
  await expect(page.locator('.tabs')).toContainText('proj · terminal');
  await page.waitForTimeout(500);
  await page.keyboard.type('echo "$DOCKET_KIND $DOCKET_NAME $(pwd -P)" > marker.txt\n');
  const marker = path.join(d.project, 'marker.txt');
  await expect.poll(() => fs.existsSync(marker) && fs.readFileSync(marker, 'utf8')).toBe(`project proj ${d.project}\n`);

  await row.click();
  await page.getByTestId('project-view').getByTestId('new-terminal').click();
  await expect(terminals).toHaveCount(2);
});
