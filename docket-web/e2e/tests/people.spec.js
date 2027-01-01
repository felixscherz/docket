// Several people on one docket (docs/specs/identities.md): the laptops of Felix and Anna, linked to one server.
const { test, expect } = require('@playwright/test');
const fs = require('node:fs');
const path = require('node:path');
const { Docket } = require('./harness');

const conf = (d) => path.join(d.root, 'config/config.toml');
const link = (d, to, as) => fs.appendFileSync(conf(d),
  `\n[machines.server]\nlink = ["env", "DOCKET_SOCKET=${path.join(to.root, 'state/dk.sock')}", "${to.dkBin}", "__link", "--as", "${as}"]\n`);
const name = (d, n, owner) => fs.appendFileSync(conf(d), `\n[machine]\nname = "${n}"\nowner = "${owner}"\n`);

let server;
let felix;
let anna;

test.beforeEach(async () => {
  [server, felix, anna] = [new Docket(), new Docket(), new Docket()];
  name(server, 'server', 'felix');
  name(felix, 'tower', 'felix');
  name(anna, 'laptop', 'anna');
  fs.appendFileSync(conf(server), '\n[people.anna]\nname = "Anna K."\n');
  link(felix, server, 'felix');
  link(anna, server, 'anna');
  await Promise.all([server, felix, anna].map((d) => d.startServe()));
  server.setUpWorkspace();
  await Promise.all([felix.startWeb(), anna.startWeb()]);
});
test.afterEach(() => { for (const d of [server, felix, anna]) d.stop(); });

const linked = (d) => expect.poll(() => d.dk(['machine', 'ls'], d.root)).toMatch(/server +connected/);

test('each sees whose work it is on a shared machine, and can look at their own only', async ({ page, browser }) => {
  await linked(anna);
  anna.dk(['ws', 'new', 'hers@server', '--project', 'proj'], anna.root);
  const id = anna.dk(['session', 'new', 'hers@server', '--project', 'proj'], anna.root).replace(/@server$/, '');
  await page.goto(felix.url);
  const on = page.getByTestId('machine-server');
  await expect(on.getByTestId('ws-hers').getByTestId('for')).toHaveText('Anna K.');
  await expect(on.getByTestId('ws-w')).toBeVisible();
  await expect(on.getByTestId('ws-w').getByTestId('for')).toHaveCount(0);
  await expect(on.getByTestId(`session-server|${id}`)).toContainText('Anna K.');
  await on.getByTestId('ws-hers').click();
  await expect(page.getByTestId('workspace-view')).toContainText('Anna K. on ');

  // "Mine" is remembered.
  await expect(on.getByRole('button', { name: 'Everyone’s' })).toHaveAttribute('aria-pressed', 'true');
  await on.getByRole('button', { name: 'Mine' }).click();
  await expect(on.getByTestId('ws-hers')).toHaveCount(0);
  await expect(on.getByTestId('ws-w')).toBeVisible();
  await page.reload();
  await expect(on.getByTestId('ws-w')).toBeVisible();
  await expect(on.getByTestId('ws-hers')).toHaveCount(0);
  await on.getByRole('button', { name: 'Everyone’s' }).click();
  await expect(on.getByTestId('ws-hers')).toBeVisible();

  // In the chat, what I wrote has no name, and what somebody else wrote has theirs.
  await on.getByTestId(`session-server|${id}`).click();
  await expect(page.getByTestId('chat-info')).toContainText('started by Anna K.');
  await page.getByTestId('prompt').fill('hello from the tower');
  await page.getByTestId('send').click();
  await expect(page.getByTestId('chat')).toContainText('echo: hello from the tower');
  const hers = await browser.newPage();
  await hers.goto(anna.url);
  await hers.getByTestId('machine-server').getByTestId(`session-server|${id}`).click();
  await expect(hers.getByTestId('chat-info')).toContainText('started by you');
  const msg = hers.getByTestId('user-msg').filter({ hasText: 'hello from the tower' });
  await expect(msg.getByTestId('msg-from')).toHaveText('from felix');
  await hers.getByTestId('prompt').fill('hello from the laptop');
  await hers.getByTestId('send').click();
  await expect(hers.getByTestId('chat')).toContainText('echo: hello from the laptop');
  await expect(hers.getByTestId('msg-from')).toHaveCount(1);
  await expect(page.getByTestId('user-msg').filter({ hasText: 'the laptop' }).getByTestId('msg-from')).toHaveText('from Anna K.');
  // The line for the agent is not in the text.
  await expect(hers.getByTestId('chat')).not.toContainText('[docket:');
  await page.reload();
  await expect(page.getByTestId('user-msg').filter({ hasText: 'hello from the tower' })).toHaveText('hello from the tower');
  await hers.close();
});

test('needs you has what waits for me, and what waits for others below', async ({ page }) => {
  await linked(anna);
  await linked(felix);
  anna.dk(['ws', 'new', 'hers@server', '--project', 'proj'], anna.root);
  const hers = anna.dk(['session', 'new', 'hers@server', '--project', 'proj', '--prompt', 'permission'], anna.root);
  await page.goto(felix.url);
  await page.getByTestId('needs-row').click();
  const others = page.getByTestId('for-others');
  await expect(others.locator('summary')).toHaveText('For others (1)');
  await expect(page.getByText('Nothing needs you.')).toBeVisible();
  await expect(page.getByTestId('needs-count')).toHaveCount(0);
  anna.dk(['--on', 'server', 'notify', 'for me']);
  await expect(others.locator('summary')).toHaveText('For others (2)');
  anna.dk(['--on', 'server', 'notify', '--to', 'felix', 'look here']);
  await expect(page.getByTestId('needs-count')).toHaveText('1');
  await expect(page.getByTestId('notice').filter({ visible: true })).toContainText('look here');
  // Unfolded, it can be opened and answered.
  await others.locator('summary').click();
  await expect(others.getByTestId('notice')).toContainText('for Anna K.');
  // Dismissed by Felix, it still waits for Anna.
  await others.getByTestId('notice').getByRole('button', { name: 'Dismiss' }).click();
  await expect(others.getByTestId('notice')).toHaveCount(0);
  const annas = await page.context().newPage();
  await annas.goto(anna.url);
  await annas.getByTestId('needs-row').click();
  await expect(annas.getByTestId('notice').filter({ hasText: 'for me' })).toBeVisible();
  await annas.close();
  await others.getByTestId('needs-entry').click();
  await expect(page.getByTestId('chat-header')).toContainText('hers');

  // Felix goes on with her session: now it waits for Felix.
  const id = hers.replace(/@server$/, '');
  await page.getByRole('button', { name: 'Allow', exact: true }).first().click();
  await page.getByTestId('prompt').fill('permission');
  await page.getByTestId('send').click();
  await page.getByTestId('needs-row').click();
  await expect(page.getByTestId('needs-count')).toHaveText('2');

  // Ending what is hers asks first and names her.
  const row = page.getByTestId('machine-server').getByTestId(`session-server|${id}`);
  await row.hover();
  await row.getByTestId('session-done').click();
  await expect(page.locator('dialog.ask')).toContainText('is Anna K.’s');
  await page.locator('dialog.ask').getByRole('button', { name: 'Mark it done' }).click();
  await expect(row).toHaveCount(0);
  await page.getByTestId('machine-server').getByTestId('ws-hers').click();
  await page.getByTestId('workspace-view').getByRole('button', { name: 'Delete workspace' }).click();
  await expect(page.locator('dialog.ask')).toContainText('which is Anna K.’s');
  await page.locator('dialog.ask').getByRole('button', { name: 'Delete workspace' }).click();
  await expect(page.getByTestId('machine-server').getByTestId('ws-hers')).toHaveCount(0);
});

test('a docket with only its owner has no names and no switch', async ({ page }) => {
  const d = new Docket();
  try {
    await d.startServe();
    d.setUpWorkspace();
    const id = d.dk(['session', 'new', 'w']);
    await d.startWeb();
    await page.goto(d.url);
    await page.getByTestId(`session-${id}`).click();
    await expect(page.getByTestId('chat-info')).toContainText('started by you');
    await expect(page.getByTestId('for')).toHaveCount(0);
    await expect(page.getByTestId('whose')).toHaveCount(0);
    // A handler from before names what has to change.
    await expect(page.getByTestId('mistake')).toHaveCount(0);
    fs.appendFileSync(conf(d), '\n[[on]]\nevent = "notify"\nstarted_by = "me"\nrun = "true"\n');
    d.dk(['notify', 'look']);
    await expect(page.getByTestId('mistake')).toContainText('write "user:');
  } finally { d.stop(); }
});
