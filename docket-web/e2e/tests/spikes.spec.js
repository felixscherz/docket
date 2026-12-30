// PRs in the sidebar (docs/specs/prs.md) and the spike of terminals (docs/spikes/terminal.md).
const { test, expect } = require('@playwright/test');
const fs = require('node:fs');
const path = require('node:path');
const { Docket } = require('./harness');

let d;
test.beforeEach(async () => {
  d = new Docket();
  // A fake gh, first on dk serve's PATH, that prints gh-out.json and knows of no runs started by hand; and /bin/sh as the terminal's shell.
  fs.writeFileSync(path.join(d.root, 'bin/gh'), `#!/bin/sh\n[ "$1" = run ] && echo '[]' && exit\ncat '${d.root}/gh-out.json'\n`, { mode: 0o755 });
  d.env.PATH = `${path.join(d.root, 'bin')}:${d.env.PATH}`;
  d.env.SHELL = '/bin/sh';
  fs.appendFileSync(path.join(d.root, 'config/config.toml'), '[forge]\ninterval = 0\n');
  await d.startServe();
  d.setUpWorkspace();
  await d.startWeb();
});
test.afterEach(() => d.stop());

test('a workspace PR shows in the sidebar with its state and link', async ({ page }) => {
  const toml = path.join(d.project, 'docket.toml');
  fs.writeFileSync(toml, `forge = "gh"\n${fs.readFileSync(toml, 'utf8')}`);
  fs.writeFileSync(path.join(d.root, 'gh-out.json'), JSON.stringify([{
    number: 12, title: 'Add w', state: 'OPEN', url: 'https://github.com/o/api/pull/12', isDraft: false,
    statusCheckRollup: [{ status: 'COMPLETED', conclusion: 'FAILURE' }],
  }]));
  await page.goto(d.url);
  await expect(page.getByTestId('ws-w')).toBeVisible();
  d.dk(['pr', 'ls', 'w', '--refresh']);
  const pr = page.getByTestId('pr');
  await expect(pr).toHaveText(/#12 open/);
  await expect(pr).toHaveAttribute('href', 'https://github.com/o/api/pull/12');
  await expect(pr.locator('.checks.fail')).toHaveCount(1);

  fs.writeFileSync(path.join(d.root, 'gh-out.json'), JSON.stringify([{
    number: 12, title: 'Add w', state: 'MERGED', url: 'https://github.com/o/api/pull/12', isDraft: false,
  }]));
  d.dk(['pr', 'ls', 'w', '--refresh']);
  await expect(pr).toHaveText(/#12 merged/);
});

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
