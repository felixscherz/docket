// Several machines in one page (docs/specs/machines.md, "The page"): two dockets on this one, linked by a command.
const { test, expect } = require('@playwright/test');
const fs = require('node:fs');
const path = require('node:path');
const { Docket } = require('./harness');

let laptop;
let server;

const name = (d, n) => fs.appendFileSync(path.join(d.root, 'config/config.toml'), `\n[machine]\nname = "${n}"\n`);
const link = (d, n, to) => fs.appendFileSync(path.join(d.root, 'config/config.toml'),
  `\n[machines.${n}]\nlink = ["env", "DOCKET_SOCKET=${path.join(to.root, 'state/dk.sock')}", "${to.dkBin}", "__link"]\n`);

test.beforeEach(async () => {
  laptop = new Docket();
  server = new Docket();
  name(laptop, 'laptop');
  name(server, 'server');
  link(laptop, 'server', server);
  await Promise.all([laptop.startServe(), server.startServe()]);
  laptop.setUpWorkspace();
  server.setUpWorkspace();
  await laptop.startWeb();
});
test.afterEach(() => { laptop.stop(); server.stop(); });

const on = (page, m) => page.getByTestId(`machine-${m}`);

test('each machine has its section, and the same names in both stay apart', async ({ page }) => {
  await page.goto(laptop.url);
  await expect(page.getByTestId('machine-heading')).toHaveText([/laptop/, /server/]);
  const mine = laptop.dk(['session', 'new', 'w', '--project', laptop.project]);
  const theirs = server.dk(['session', 'new', 'w', '--project', server.project]);
  await expect(on(page, 'laptop').getByTestId(`session-${mine}`)).toBeVisible();
  await on(page, 'server').getByTestId(`session-server|${theirs}`).click();
  await expect(page.getByTestId('chat-header').getByTestId('machine')).toHaveText('server');
  await expect(page.getByTestId('tab').filter({ hasText: 'server' })).toHaveCount(1);
  await page.getByTestId('prompt').fill('hello there');
  await page.getByTestId('send').click();
  await expect(page.getByTestId('chat')).toContainText('echo: hello there');
  expect(server.dk(['session', 'read', theirs])).toContain('echo: hello there');
  // A workspace of the same project and name on each has its own tab.
  await on(page, 'laptop').getByTestId('ws-w').click();
  await expect(page.getByTestId('workspace-view')).toContainText(laptop.root);
  await on(page, 'server').getByTestId('ws-w').click();
  const view = page.getByTestId('workspace-view').filter({ hasText: server.root });
  await expect(view.getByTestId('machine')).toHaveText('server');
  // Tabs come back after a reload.
  await page.reload();
  await expect(page.getByTestId('workspace-view').filter({ hasText: server.root })).toBeVisible();
});

test('what I make in a section is made on that machine', async ({ page }) => {
  await page.goto(laptop.url);
  const section = on(page, 'server');
  await section.getByTestId('new-bot-button').click();
  await section.getByTestId('bot-name').fill('nightly');
  await section.getByTestId('bot-role').fill('Checks things at night.');
  await expect(section.getByTestId('new-folder')).toContainText(server.root);
  await section.getByRole('button', { name: 'Create bot' }).click();
  await expect(section.getByTestId('bot-nightly')).toBeVisible();
  expect(server.dk(['bot', 'ls'])).toContain('nightly');
  expect(laptop.dk(['bot', 'ls'])).not.toContain('nightly');
  await section.getByTestId('bot-nightly').hover();
  await section.getByTestId('bot-nightly').getByRole('button', { name: 'Start' }).click();
  await expect(page.getByTestId('chat-where')).toContainText('nightly');
  await expect(page.getByTestId('chat-state')).toContainText('active');

  // A workspace, with a session and a terminal in it.
  await section.getByTestId('project-proj').hover();
  await section.getByTestId('new-workspace-button').click();
  await section.getByTestId('ws-slug').fill('fix');
  await section.getByRole('button', { name: 'Create workspace' }).click();
  await expect(section.getByTestId('ws-fix')).toBeVisible();
  expect(server.dk(['ws', 'ls'])).toContain('fix');
  await expect(section.getByTestId('new-workspace')).toHaveCount(0);
  await section.getByTestId('ws-fix').hover();
  await section.getByTestId('ws-fix').getByTitle('New session').click();
  await section.getByRole('button', { name: 'Start session' }).click();
  await expect(page.getByTestId('chat-where').filter({ hasText: 'fix' })).toBeVisible();
  await section.getByTestId('ws-fix').hover();
  await section.getByTestId('ws-fix').getByTestId('new-terminal').click();
  await expect(page.getByTestId('terminal-status')).toHaveText('up');
  await page.keyboard.type('echo $PWD > made-here\n');
  const file = path.join(server.project, 'workspaces/fix/made-here');
  await expect.poll(() => fs.existsSync(file) && fs.readFileSync(file, 'utf8')).toContain(server.root);
});

test('a waiting session on another machine needs me, and is answered here', async ({ page }) => {
  await page.goto(laptop.url);
  const id = server.dk(['session', 'new', 'w', '--project', server.project, '--prompt', 'permission']);
  await expect(page.getByTestId('needs-count')).toHaveText('1');
  await page.getByTestId('needs-row').click();
  const entry = page.getByTestId('needs-entry');
  await expect(entry.getByTestId('machine')).toHaveText('server');
  await entry.click();
  await page.getByTestId('option').first().click();
  await expect(page.getByTestId('request-closed')).toBeVisible();
  await expect(page.getByTestId('needs-count')).toHaveCount(0);
  expect(server.dk(['session', 'wait', id])).toBeDefined();
  // "Go to" finds things by their machine.
  await page.keyboard.press('Meta+k');
  await page.getByTestId('goto').fill('server proj w');
  await expect(page.getByTestId('place').first().getByTestId('machine')).toHaveText('server');
  await expect(page.getByTestId('place').filter({ hasText: 'session' })).toHaveCount(1);
});

test('a machine that is away keeps its rows, and its chats and terminals come back by themselves', async ({ page }) => {
  await page.goto(laptop.url);
  const section = on(page, 'server');
  const id = server.dk(['session', 'new', 'w', '--project', server.project, '--prompt', 'permission']);
  await expect(page.getByTestId('needs-count')).toHaveText('1');
  await section.getByTestId(`session-server|${id}`).click();
  await expect(page.getByTestId('request')).toBeVisible();
  server.killServe();
  await expect(section.getByTestId('machine-state')).toHaveText(/^away, \d/);
  await expect(section.getByTestId('machine-reason')).not.toBeEmpty();
  await expect(page.getByTestId('needs-count')).toHaveCount(0);
  await expect(page.getByTestId('chat-away')).toContainText('server is away');
  await expect(page.getByTestId('send')).toBeDisabled();
  // What the chat showed is still there, and the rows do nothing.
  await expect(page.getByTestId('request')).toBeVisible();
  await section.getByTestId('ws-w').click();
  await expect(page.getByTestId('workspace-view')).toHaveCount(0);
  // This machine goes on.
  await on(page, 'laptop').getByTestId('ws-w').click();
  await expect(page.getByTestId('workspace-view')).toContainText(laptop.root);
  // Still there after a reload, from what the daemon kept.
  await page.reload();
  await expect(section.getByTestId('ws-w')).toBeVisible();
  await page.getByTestId('tab').first().click();

  await server.startServe();
  await expect(section.getByTestId('machine-state')).toHaveCount(0);
  await expect(page.getByTestId('chat-away')).toHaveCount(0);
  await expect(page.getByTestId('chat-state')).not.toBeEmpty();
});

test('a section folds and says whether something in it waits', async ({ page }) => {
  await page.goto(laptop.url);
  const section = on(page, 'server');
  await section.getByTestId('machine-heading').click();
  await expect(section.getByTestId('ws-w')).toHaveCount(0);
  server.dk(['session', 'new', 'w', '--project', server.project, '--prompt', 'permission']);
  await expect(section.locator('.act.waiting')).toBeVisible();
  await page.reload();
  await expect(section.getByTestId('machine-heading')).toBeVisible();
  await expect(section.getByTestId('ws-w')).toHaveCount(0);
  // Without the link, the page has no sections.
  laptop.dk(['machine', 'rm', 'server']);
  await expect(page.getByTestId('machine-heading')).toHaveCount(0);
  await expect(page.getByTestId('ws-w')).toBeVisible();
});

test('a terminal comes back with its link, shell and all', async ({ page }) => {
  await page.goto(laptop.url);
  const section = on(page, 'server');
  await section.getByTestId('ws-w').hover();
  await section.getByTestId('ws-w').getByTestId('new-terminal').click();
  const status = page.getByTestId('terminal-status');
  await expect(status).toHaveText('up');
  await page.keyboard.type('MARK=kept\n');
  const config = path.join(laptop.root, 'config/config.toml');
  const text = fs.readFileSync(config, 'utf8');
  fs.writeFileSync(config, text.slice(0, text.indexOf('[machines.server]')));
  await expect(section).toHaveCount(0);
  await expect(status).toHaveText('down');
  fs.writeFileSync(config, text);
  await expect(status).toHaveText('up');
  await page.getByTestId('terminal').locator('.term').click();
  await page.keyboard.type('echo $MARK > mark\n');
  const file = path.join(server.project, 'workspaces/w/mark');
  await expect.poll(() => fs.existsSync(file) && fs.readFileSync(file, 'utf8')).toContain('kept');
});

test('what dk notify said on a machine waits there until I dismiss it', async ({ page }) => {
  // Said before there is a page, and with no link.
  server.dk(['notify', 'which database?']);
  laptop.dk(['notify', 'look here']);
  await page.goto(laptop.url);
  await expect(page.getByTestId('needs-count')).toHaveText('2');
  await page.getByTestId('needs-row').click();
  const there = page.getByTestId('notice').filter({ hasText: 'which database?' });
  await expect(there.getByTestId('machine')).toHaveText('server');
  await page.reload();
  await expect(there).toBeVisible();
  // While the server is away it is not counted, and cannot be dismissed.
  server.killServe();
  await expect(page.getByTestId('needs-count')).toHaveText('1');
  await expect(there.getByRole('button', { name: 'Dismiss' })).toBeDisabled();
  await server.startServe();
  await expect(page.getByTestId('needs-count')).toHaveText('2');
  await there.getByRole('button', { name: 'Dismiss' }).click();
  await expect(there).toHaveCount(0);
  await expect(page.getByTestId('needs-count')).toHaveText('1');
  await page.reload();
  await expect(page.getByTestId('notice')).toHaveText(/look here/);
  await expect(there).toHaveCount(0);
});
