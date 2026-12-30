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
  await hers.close();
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
