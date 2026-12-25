// "Done" ends a session from the page (docs/specs/gui.md, "Operations in the GUI": `session_stop`).
const { test, expect } = require('@playwright/test');
const path = require('node:path');
const { Docket } = require('./harness');

let d;
test.beforeEach(async () => {
  d = new Docket();
  await d.startServe();
  d.setUpWorkspace();
  await d.startWeb();
});
test.afterEach(() => d.stop());

const stateOf = (id) => d.dk(['session', 'ls', '--all']).split('\n').find((l) => l.includes(id.slice(0, 4))) || '';

test('Done in the chat ends an idle session without asking, closes its tab and drops it from the sidebar', async ({ page }) => {
  const id = d.dk(['session', 'new', 'w']);
  await page.goto(d.url);
  await page.getByTestId(`session-${id}`).click();
  await expect(page.getByTestId('prompt')).toBeEnabled();
  await page.getByTestId('done').click();
  await expect(page.getByTestId(`session-${id}`)).toHaveCount(0);
  await expect(page.getByTestId('chat')).toHaveCount(0);
  await expect(page.getByTestId('tab')).toHaveText(['Needs you×']);
  await expect(page.getByTestId('dialog')).toHaveCount(0);
  expect(stateOf(id)).toContain('ended');
});

test('Done on a waiting session asks first; cancelling keeps it', async ({ page }) => {
  const id = d.dk(['session', 'new', 'w']);
  d.dk(['send', id, 'permission']);
  await page.goto(d.url);
  const row = page.getByTestId(`session-${id}`);
  await expect(row.locator('.act.waiting')).toHaveCount(1);

  const dialog = page.getByTestId('dialog');
  await row.hover();
  await row.getByTestId('session-done').click();
  await expect(dialog).toContainText('waiting on an answer');
  // "Cancel" has the focus, so a stray Enter ends nothing; Escape does not either.
  await expect(page.getByTestId('dialog-cancel')).toBeFocused();
  await page.keyboard.press('Enter');
  await expect(dialog).toHaveCount(0);
  await row.hover();
  await row.getByTestId('session-done').click();
  await expect(dialog).toBeVisible();
  await page.keyboard.press('Escape');
  await expect(dialog).toHaveCount(0);
  await expect(row).toHaveCount(1);
  expect(stateOf(id)).not.toContain('ended');

  await row.hover();
  await row.getByTestId('session-done').click();
  await page.getByTestId('dialog-yes').click();
  await expect(row).toHaveCount(0);
  expect(stateOf(id)).toContain('ended');
});

test('Done on a working session asks first and cancels the turn', async ({ page }) => {
  const id = d.dk(['session', 'new', 'w']);
  await page.goto(d.url);
  await page.getByTestId(`session-${id}`).click();
  await page.getByTestId('prompt').fill('sleep 30');
  await page.getByTestId('send').click();
  await expect(page.getByTestId(`session-${id}`).locator('.act.working')).toHaveCount(1);
  await page.getByTestId('done').click();
  await expect(page.getByTestId('dialog')).toContainText('its turn will be lost');
  await page.getByTestId('dialog-yes').click();
  await expect(page.getByTestId(`session-${id}`)).toHaveCount(0);
  await expect(page.getByTestId('chat')).toHaveCount(0);
  expect(stateOf(id)).toContain('ended');
});

test("a bot's main session has no Done, its other sessions do", async ({ page }) => {
  const bot = path.join(d.root, 'bots/helper');
  d.dk(['bot', 'new', 'helper', '--in', path.dirname(bot)]);
  const main = d.dk(['bot', 'start', 'helper']);
  const side = d.dk(['session', 'new', 'bot:helper']);
  await page.goto(d.url);
  await page.getByTestId('bot-helper').click();
  await expect(page.getByTestId('chat-info')).toContainText('fake');
  await expect(page.getByTestId('done')).toHaveCount(0);
  await expect(page.getByTestId('bot-helper').getByTestId('session-done')).toHaveCount(0);
  await expect(page.getByTestId(`session-${side}`).getByTestId('session-done')).toHaveCount(1);
  expect(main).not.toBe(side);
});

// The Mac app's web view has no `confirm` or `alert`: a dialog of the browser's would answer "Cancel" unseen
// (docs/specs/app.md). Playwright answers them itself, so the tests would not notice.
test('the page asks and tells in dialogs of its own, never the browser\'s', async ({ page }) => {
  await page.addInitScript(() => {
    window.nativeDialogs = 0;
    window.confirm = () => { window.nativeDialogs++; return false; };
    window.alert = () => { window.nativeDialogs++; };
  });
  const id = d.dk(['session', 'new', 'w']);
  await page.route('**/api/op', (route) => (JSON.parse(route.request().postData()).op === 'session_stop'
    ? route.fulfill({ json: { ok: false, error: 'it <b>did not</b> end' } }) : route.continue()));
  await page.goto(d.url);
  const row = page.getByTestId(`session-${id}`);
  await row.hover();
  await row.getByTestId('session-done').click();
  await expect(page.getByTestId('dialog')).toContainText('it <b>did not</b> end');
  await expect(page.getByTestId('dialog-cancel')).toHaveCount(0);
  await page.getByTestId('dialog-yes').click();
  await expect(page.getByTestId('dialog')).toHaveCount(0);
  await expect(row).toHaveCount(1);
  expect(await page.evaluate(() => window.nativeDialogs)).toBe(0);
});
