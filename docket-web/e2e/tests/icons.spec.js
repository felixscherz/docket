// Icons, the chat header and quieter rows (docs/specs/icons.md, "The page").
const { test, expect } = require('@playwright/test');
const fs = require('node:fs');
const path = require('node:path');
const { Docket } = require('./harness');

const PNG = Buffer.from('iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mNk+M9QDwADhgGAWjR9awAAAABJRU5ErkJggg==', 'base64');

let d;
let bot;
test.beforeEach(async () => {
  d = new Docket();
  await d.startServe();
  d.setUpWorkspace();
  bot = path.join(d.root, 'bots/helper');
  d.dk(['bot', 'new', bot, '--name', 'helper']);
  await d.startWeb();
});
test.afterEach(() => d.stop());

const iconOf = (loc) => loc.getByTestId('icon');
const opacity = (loc) => loc.evaluate((el) => getComputedStyle(el).opacity);

test('bots are round and projects square, with their text on their colour, and a change recolours the page', async ({ page }) => {
  await page.goto(d.url);
  const b = iconOf(page.getByTestId('bot-helper'));
  const p = iconOf(page.getByTestId('project-proj'));
  await expect(b).toHaveText('H');
  await expect(p).toHaveText('P');
  await expect(b).toHaveClass(/\bbot\b/);
  await expect(p).toHaveClass(/\bproject\b/);
  await expect(b).toHaveCSS('border-radius', '50%');
  await expect(p).not.toHaveCSS('border-radius', '50%');
  await expect(iconOf(page.getByTestId('ws-w'))).toHaveCount(0);

  d.dk(['bot', 'icon', 'helper', '--color', '#ffee00', '--text', 'HQ']);
  await expect(b).toHaveCSS('background-color', 'rgb(255, 238, 0)');
  await expect(b).toHaveCSS('color', 'rgb(0, 0, 0)');
  await expect(b).toHaveText('HQ');
  // White wherever it reaches 4.5:1, olive included.
  d.dk(['bot', 'icon', 'helper', '--color', 'olive']);
  await expect(b).toHaveCSS('background-color', 'rgb(119, 123, 13)');
  await expect(b).toHaveCSS('color', 'rgb(255, 255, 255)');
});

test('an image is shown, and a deleted one falls back to the text with a dot saying why', async ({ page }) => {
  fs.writeFileSync(path.join(bot, 'me.png'), PNG);
  d.dk(['bot', 'icon', 'helper', '--image', path.join(bot, 'me.png')]);
  await page.goto(d.url);
  const b = iconOf(page.getByTestId('bot-helper'));
  await expect(b.locator('img')).toHaveCount(1);
  await expect.poll(() => b.locator('img').evaluate((i) => i.naturalWidth)).toBe(1);
  await expect(b.getByTestId('icon-problem')).toHaveCount(0);
  fs.rmSync(path.join(bot, 'me.png'));
  await page.reload();
  await expect(b).toHaveText('H');
  await expect(b.getByTestId('icon-problem')).toHaveCount(1);
  await expect(b).toHaveAttribute('title', 'icon image me.png: not found');
});

test('an image that fails to load falls back to the text', async ({ page }) => {
  fs.writeFileSync(path.join(bot, 'me.png'), PNG);
  d.dk(['bot', 'icon', 'helper', '--image', path.join(bot, 'me.png')]);
  await page.route('**/api/icon*', (r) => r.fulfill({ status: 404 }));
  await page.goto(d.url);
  await expect(iconOf(page.getByTestId('bot-helper'))).toHaveText('H');
});

test('tabs, Needs you and the chat header show whose session it is, and where', async ({ page }) => {
  const inWs = d.dk(['session', 'new', 'w']);
  const inProject = d.dk(['session', 'new', 'project:proj']);
  const main = d.dk(['bot', 'start', 'helper']);
  d.dk(['session', 'send', inWs, 'permission']);
  await page.goto(d.url);
  await page.getByTestId('needs-row').click();
  await expect(iconOf(page.getByTestId('needs-entry'))).toHaveClass(/\bproject\b/);
  // A notification from the bot has the bot's.
  d.dk(['session', 'send', main, `sh ${path.resolve(__dirname, '../../../target/debug/dk')} notify look`]);
  await expect(iconOf(page.getByTestId('notice'))).toHaveClass(/\bbot\b/);

  for (const [id, row, where, kind] of [
    [inWs, `session-${inWs}`, 'proj › w › ', 'project'],
    [inProject, `session-${inProject}`, 'proj › ', 'project'],
    [main, 'bot-helper', 'helper › ', 'bot'],
  ]) {
    await page.getByTestId(row).click();
    const header = page.locator('[data-testid="chat-header"]:visible');
    await expect(header.getByTestId('chat-where')).toHaveText(new RegExp(`^${where}${id.slice(0, 4)}\\w*$`));
    await expect(iconOf(header)).toHaveClass(new RegExp(`\\b${kind}\\b`));
    await expect(iconOf(page.locator('.tab.active'))).toHaveClass(new RegExp(`\\b${kind}\\b`));
    await expect(header.getByTestId('chat-state')).toContainText(id === inWs ? 'active · waiting' : 'active');
  }
});

test("a bot's icon stands for its name on what it started", async ({ page }) => {
  const main = d.dk(['bot', 'start', 'helper']);
  const dk = path.resolve(__dirname, '../../../target/debug/dk');
  d.dk(['session', 'send', main, `sh ${dk} ws new made --project proj --repo api && ${dk} session new made --project proj`]);
  await page.goto(d.url);
  const ws = page.getByTestId('ws-made');
  await expect(iconOf(ws)).toHaveAttribute('title', 'bot:helper');
  const session = page.locator('.row.l3[data-testid^="session-"]');
  await expect(iconOf(session)).toHaveAttribute('title', 'bot:helper');
  await expect(session).not.toContainText('bot:helper');
});

test('the project tab shows its icon, its settings and any problem', async ({ page }) => {
  fs.appendFileSync(path.join(d.project, 'docket.toml'), '\n[icon]\ntext = "PJ"\ncolor = "mauve"\n');
  await page.goto(d.url);
  await page.getByTestId('project-proj').click();
  const view = page.getByTestId('project-view');
  await expect(iconOf(view.locator('h2'))).toHaveText('PJ');
  await expect(view.getByTestId('project-icon')).toContainText('icon color "mauve" is not a palette name or #rrggbb');
  await expect(view.getByTestId('project-icon')).toContainText('dk project icon');
});

test('row buttons show only on hover, keyboard focus or the active row', async ({ page }) => {
  const id = d.dk(['session', 'new', 'w']);
  await page.goto(d.url);
  for (const row of ['bot-helper', 'project-proj', 'ws-w', `session-${id}`]) {
    const acts = page.getByTestId(row).locator('.acts');
    await page.getByTestId('chat').or(page.locator('.pane')).first().hover();
    expect(await opacity(acts)).toBe('0');
    await page.getByTestId(row).hover();
    expect(await opacity(acts)).toBe('1');
  }
  await page.locator('.pane').hover();
  // Tab reaches a hidden button, which shows its row's.
  const acts = page.getByTestId('project-proj').locator('.acts');
  await page.getByTestId('bot-helper').getByTestId('new-bot-session').focus();
  await page.keyboard.press('Tab');
  await expect(page.getByTestId('project-proj').getByTestId('new-workspace-button')).toBeFocused();
  expect(await opacity(acts)).toBe('1');
  expect(await opacity(page.getByTestId('bot-helper').locator('.acts'))).toBe('0');
  await page.getByTestId('project-proj').click();
  await page.locator('.pane').hover();
  expect(await opacity(acts)).toBe('1');
});

test('Clear sends nothing until Yes', async ({ page }) => {
  const main = d.dk(['bot', 'start', 'helper']);
  const sent = [];
  page.on('request', (r) => { if (r.url().endsWith('/api/op')) sent.push(r.postDataJSON().op); });
  await page.goto(d.url);
  const row = page.getByTestId('bot-helper');
  const question = row.getByTestId('clear-question');
  const clear = row.getByRole('button', { name: 'Clear' });
  await row.hover();
  await clear.click();
  await expect(question).toHaveText('Clear main session?');
  await row.getByRole('button', { name: 'No' }).click();
  await expect(question).toHaveCount(0);
  // Leaving the row takes the question back.
  await clear.click();
  await expect(question).toHaveCount(1);
  await page.locator('.pane').hover();
  await expect(question).toHaveCount(0);
  // From the keyboard: the question stays while its buttons have the focus, and goes with it.
  await clear.focus();
  await page.keyboard.press('Enter');
  await expect(row.getByRole('button', { name: 'No' })).toBeFocused();
  await expect(question).toHaveCount(1);
  await page.getByTestId('project-proj').getByTestId('new-workspace-button').focus();
  await expect(question).toHaveCount(0);
  expect(sent).not.toContain('bot_clear');

  await row.hover();
  await clear.click();
  await row.getByRole('button', { name: 'Yes' }).click();
  await expect.poll(() => d.dk(['bot', 'ls'])).not.toContain(main);
  expect(sent.filter((o) => o === 'bot_clear')).toHaveLength(1);
});
