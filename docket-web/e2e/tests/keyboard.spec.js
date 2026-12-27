// The page with the keyboard only (docs/specs/app.md, "Keyboard"): the commands the app's menu calls through
// window.docketApp.commands, "Go to", answering a request, and ⌘ keys in a terminal. That each shortcut is an item of
// the menu is tested in docket-app.
const { test, expect } = require('@playwright/test');
const fs = require('node:fs');
const path = require('node:path');
const { Docket } = require('./harness');

const KEY = '0123456789abcdef0123456789abcdef';

let d;
test.beforeEach(async () => {
  d = new Docket();
  d.env.SHELL = '/bin/sh';
  await d.startServe();
  d.setUpWorkspace();
  await d.startWeb();
});
test.afterEach(() => d.stop());

// As the app's menu does.
const run = (page, name, ...args) => page.evaluate(([n, a]) => window.docketApp.commands[n](...a) ?? null, [name, args]);
const inW = (...args) => d.dk(['session', 'new', 'w', ...args]);
const tabs = (page) => page.getByTestId('tab');
const active = (page) => page.locator('.tab.active');
const waits = (page, n) => expect(page.getByTestId('needs-count')).toHaveText(String(n));
const inApp = async (page) => {
  await page.goto(`${d.url}#app=${KEY}`);
  await expect(page.getByTestId('ws-w')).toBeVisible();
};
const said = (id) => d.dk(['session', 'read', id]);

test('Go to finds a place by part of its name and opens it', async ({ page }) => {
  const id = inW();
  await page.goto(d.url);
  await expect(page.getByTestId(`session-${id}`)).toBeVisible();
  // In the browser ⌘K opens it too.
  await page.keyboard.press('Meta+k');
  await expect(page.getByTestId('goto')).toBeFocused();
  const places = page.getByTestId('place');
  await expect(places).toHaveCount(3);
  await expect(places.first()).toContainText('proj');
  await page.keyboard.type('PRO w');
  await expect(places).toHaveCount(2);
  await expect(places.first()).toHaveAttribute('aria-selected', 'true');
  await expect(places.first()).toContainText('proj › w');
  await page.keyboard.press('ArrowDown');
  await expect(places.nth(1)).toHaveAttribute('aria-selected', 'true');
  await expect(places.nth(1)).toContainText('session');
  await page.keyboard.press('Enter');
  await expect(page.getByTestId('popup')).toHaveCount(0);
  await expect(page.getByTestId('chat-where')).toContainText('proj › w');
  // I can type at once.
  await expect(page.getByTestId('prompt')).toBeFocused();

  // Escape puts the focus back; a name nothing has says so.
  await page.keyboard.press('Meta+k');
  await page.keyboard.type('nothing like it');
  await expect(page.getByTestId('popup')).toContainText('Nothing has that name.');
  await page.keyboard.press('Enter');
  await page.keyboard.press('Escape');
  await expect(page.getByTestId('popup')).toHaveCount(0);
  await expect(page.getByTestId('prompt')).toBeFocused();

  // A name's own start comes before a name in the path.
  await page.keyboard.press('Meta+k');
  await page.keyboard.type('w');
  await expect(places.first()).toContainText('workspace');
  await page.keyboard.press('Enter');
  await expect(page.getByTestId('workspace-view')).toBeVisible();
});

test('Go to starts a bot that has no main session, and opens it', async ({ page }) => {
  d.dk(['bot', 'new', 'po']);
  await inApp(page);
  await expect(page.getByTestId('bot-po')).toBeVisible();
  await run(page, 'goTo');
  await page.keyboard.type('po');
  await expect(page.getByTestId('place').first()).toContainText('starts its main session');
  await page.keyboard.press('Enter');
  await expect(page.getByTestId('chat-where')).toHaveText(/^po/);
  await expect(page.getByTestId('prompt')).toBeFocused();
});

test('in the app, ⌘K is left to the menu', async ({ page }) => {
  await inApp(page);
  await page.evaluate(() => addEventListener('keydown', (e) => { if (e.key === 'k') window.left = !e.defaultPrevented; }));
  await page.keyboard.press('Meta+k');
  expect(await page.evaluate(() => window.left)).toBe(true);
  await expect(page.getByTestId('popup')).toHaveCount(0);
});

test('the tab commands switch and close tabs', async ({ page }) => {
  await inApp(page);
  await page.getByTestId('ws-w').click();
  await page.getByTestId('project-proj').click();
  await expect(tabs(page)).toHaveText([/Needs you/, /w/, /proj/]);
  await run(page, 'tab', 1);
  await expect(active(page)).toContainText('Needs you');
  await run(page, 'tab', 8); // there is none
  await expect(active(page)).toContainText('Needs you');
  await run(page, 'lastTab');
  await expect(active(page)).toContainText('proj');
  await run(page, 'left');
  await expect(page.getByTestId('workspace-view')).toBeVisible();
  await run(page, 'right');
  await run(page, 'right');
  await expect(active(page)).toContainText('Needs you');
  await run(page, 'left');
  await expect(active(page)).toContainText('proj');

  // Closing says whether there was a tab; without one the app closes the window. "Go to" closes first.
  await run(page, 'goTo');
  await expect(page.getByTestId('popup')).toBeVisible();
  expect(await run(page, 'closeTab')).toBe(true);
  await expect(page.getByTestId('popup')).toHaveCount(0);
  await expect(tabs(page)).toHaveCount(3);
  for (const left of [2, 1, 0]) {
    expect(await run(page, 'closeTab')).toBe(true);
    await expect(tabs(page)).toHaveCount(left);
  }
  expect(await run(page, 'closeTab')).toBe(false);
  await run(page, 'needs');
  await expect(active(page)).toContainText('Needs you');
});

test('while the page asks something, a command does nothing', async ({ page }) => {
  await inApp(page);
  await page.getByTestId('ws-w').click();
  await page.getByTestId('ws-delete').click();
  await expect(page.getByTestId('dialog')).toBeVisible();
  expect(await run(page, 'closeTab')).toBe(true);
  await run(page, 'goTo');
  await expect(tabs(page)).toHaveCount(2);
  await expect(page.getByTestId('popup')).toHaveCount(0);
  await expect(page.getByTestId('dialog-cancel')).toBeFocused();
});

test('the next entry of Needs you takes the focus, and the arrows and Enter answer it', async ({ page }) => {
  const a = inW('--prompt', 'permission');
  const b = inW('--prompt', 'permission');
  await inApp(page);
  await waits(page, 2);
  const card = page.getByTestId('request').filter({ visible: true });
  await run(page, 'next');
  await expect(card).toBeFocused();
  const first = await page.evaluate(() => window.docketApp.state(true).looking);
  // Nothing is chosen, so Enter answers nothing.
  await page.keyboard.press('Enter');
  await page.waitForTimeout(300);
  await waits(page, 2);

  // From its request, the next one; and round again.
  await run(page, 'next');
  await expect.poll(() => page.evaluate(() => window.docketApp.state(true).looking)).toBe(first === a ? b : a);
  await expect(card).toBeFocused();
  await run(page, 'next');
  await expect.poll(() => page.evaluate(() => window.docketApp.state(true).looking)).toBe(first);
  // The focus follows the tab a moment later.
  await expect(card).toBeFocused();

  // In a chat that waits, from elsewhere in it, its own request.
  await page.getByTestId('prompt').filter({ visible: true }).focus();
  await run(page, 'next');
  await expect(card).toBeFocused();
  expect(await page.evaluate(() => window.docketApp.state(true).looking)).toBe(first);

  const options = card.getByTestId('option');
  const n = await options.count();
  expect(n).toBeGreaterThan(1);
  await page.keyboard.press('ArrowUp');
  await expect(options.nth(n - 1)).toBeFocused();
  await page.keyboard.press('ArrowDown');
  await expect(options.first()).toBeFocused();
  await page.keyboard.press('ArrowRight');
  await page.keyboard.press('ArrowLeft');
  await expect(options.first()).toBeFocused();
  await page.keyboard.press('Enter');
  await expect(page.getByTestId('request-closed')).toBeVisible();
  await waits(page, 1);
  // The answered one is gone from the list, and the other is next. Tab from here reaches the text box.
  await page.keyboard.press('Tab');
  await expect(page.getByTestId('prompt').filter({ visible: true })).toBeFocused();
  await run(page, 'next');
  await expect(card).toBeFocused();
});

test('without anything that waits, the next entry is Needs you itself', async ({ page }) => {
  await inApp(page);
  await page.getByTestId('ws-w').click();
  await run(page, 'next');
  await expect(active(page)).toContainText('Needs you');
  await expect(page.getByText('Nothing needs you.')).toBeVisible();
});

test('a notify event is an entry too, dismissed with the keyboard', async ({ page }) => {
  await inApp(page);
  await page.getByTestId('ws-w').click();
  d.dk(['notify', 'look', 'here']);
  await waits(page, 1);
  await run(page, 'next');
  await expect(page.getByTestId('notice')).toBeFocused();
  await page.keyboard.press('Enter');
  await expect(page.getByTestId('notice')).toHaveCount(1);
  await page.keyboard.press('Tab');
  await page.keyboard.press('Enter');
  await expect(page.getByTestId('notice')).toHaveCount(0);
});

test('a form is answered with Tab and Enter', async ({ page }) => {
  const id = inW('--prompt', 'question2');
  await inApp(page);
  await waits(page, 1);
  await run(page, 'next');
  await expect(page.getByTestId('request')).toBeFocused();
  const fields = page.getByTestId('field');
  await page.keyboard.press('Tab');
  await expect(fields.first()).toBeFocused();
  await page.keyboard.type('a.txt');
  await page.keyboard.press('Tab');
  await expect(fields.nth(1)).toBeFocused();
  await page.keyboard.type('12');
  await page.keyboard.press('Tab');
  await expect(page.getByTestId('answer')).toBeFocused();
  await page.keyboard.press('Enter');
  await expect(page.getByTestId('request-closed')).toBeVisible();
  await expect.poll(() => said(id)).toContain('"size":12');
});

test('Tab reaches a checkbox and a list too', async ({ page }) => {
  await inApp(page);
  await page.evaluate(() => {
    const div = document.createElement('div');
    div.innerHTML = '<input id="one"><input id="two" type="checkbox"><select id="three"><option>x</option></select><button id="four">y</button>';
    document.body.append(div);
    document.getElementById('one').focus();
  });
  for (const id of ['two', 'three', 'four']) {
    await page.keyboard.press('Tab');
    await expect(page.locator(`#${id}`)).toBeFocused();
  }
});

test('a clicked notification puts the focus on the request, a mouse click does not', async ({ page }) => {
  const id = inW('--prompt', 'permission');
  await inApp(page);
  await waits(page, 1);
  await page.getByTestId(`session-${id}`).click();
  await expect(page.getByTestId('request')).toBeVisible();
  await expect(page.getByTestId('request')).not.toBeFocused();
  await page.getByTestId('needs-row').click();
  await page.evaluate((s) => window.docketApp.open(s), id);
  await expect(page.getByTestId('request')).toBeFocused();
});

test('a new session and a new terminal start in the space of the tab', async ({ page }) => {
  await inApp(page);
  await page.getByTestId('ws-w').click();
  await run(page, 'newSession');
  await expect(page.getByTestId('popup')).toContainText('New session in w');
  await expect(page.getByTestId('popup').locator('textarea')).toBeFocused();
  await page.keyboard.type('hello');
  await page.keyboard.press('Tab');
  await expect(page.getByTestId('popup').getByTestId('harness')).toBeFocused();
  await page.keyboard.press('Tab');
  await page.keyboard.press('Enter');
  await expect(page.getByTestId('chat-where')).toContainText('proj › w');
  await expect(page.getByTestId('prompt')).toBeFocused();
  // From the session, a terminal in its workspace.
  await run(page, 'newTerminal');
  await expect(page.getByTestId('terminal-status')).toHaveText('up');
  await expect(active(page)).toContainText('w · terminal');
  // A tab without a space asks for one.
  await run(page, 'needs');
  await run(page, 'newSession');
  await expect(page.getByTestId('popup')).toContainText('New session in');
  await expect(page.getByTestId('place')).toHaveCount(2);
  await page.keyboard.type('proj');
  await page.keyboard.press('Enter');
  await expect(page.getByTestId('popup')).toContainText('New session in proj');
  await expect(page.getByTestId('popup').locator('textarea')).toBeFocused();
});

test('a terminal leaves ⌘ keys to the app and gets all others', async ({ page }) => {
  await inApp(page);
  await page.getByTestId('ws-w').click();
  await run(page, 'newTerminal');
  await expect(page.getByTestId('terminal-status')).toHaveText('up');
  await page.waitForTimeout(500);
  await page.evaluate(() => {
    window.seen = {};
    // On the window, before the terminal; looked at once every listener has had the key.
    addEventListener('keydown', (e) => setTimeout(() => { window.seen[e.code] = e.defaultPrevented; }), true);
  });
  const file = path.join(d.project, 'workspaces/w/keys.txt');
  await page.keyboard.type('cat > keys.txt\n');
  for (const k of ['j', 'w', '1', '0', 'Shift+BracketLeft']) await page.keyboard.press(`Meta+${k}`);
  await page.keyboard.type('plain\n');
  await page.keyboard.press('Control+d');
  await expect.poll(() => (fs.existsSync(file) ? fs.readFileSync(file, 'utf8') : '')).toBe('plain\n');
  await expect.poll(() => page.evaluate(() => window.seen.KeyD)).toBe(true);
  const seen = await page.evaluate(() => window.seen);
  for (const c of ['KeyJ', 'KeyW', 'Digit1', 'Digit0', 'BracketLeft']) expect(seen[c], c).toBe(false);
  // Back in it with a command, it has the focus.
  await run(page, 'tab', 1);
  await run(page, 'lastTab');
  await expect.poll(() => page.evaluate(() => !!document.activeElement.closest('.term'))).toBe(true);
  await page.keyboard.type('echo again > again.txt\n');
  await expect.poll(() => fs.existsSync(path.join(d.project, 'workspaces/w/again.txt'))).toBe(true);
});

test('from a terminal to a waiting session, its answer, a form, and a new session closed again, without the mouse', async ({ page }) => {
  await inApp(page);
  await run(page, 'goTo');
  await page.keyboard.type('w');
  await page.keyboard.press('Enter');
  await expect(page.getByTestId('workspace-view')).toBeVisible();
  await run(page, 'newTerminal');
  await expect(page.getByTestId('terminal-status')).toHaveText('up');
  inW('--prompt', 'permission');
  const q = inW('--prompt', 'question');
  await waits(page, 2);
  const card = page.getByTestId('request').filter({ visible: true });
  for (let i = 0; i < 2; i++) {
    await run(page, 'next');
    await expect(card).toBeFocused();
    if (await card.getByTestId('option').count()) {
      await page.keyboard.press('ArrowDown');
      await page.keyboard.press('Enter');
    } else {
      await page.keyboard.press('Tab');
      await page.keyboard.type('b.txt');
      await page.keyboard.press('Enter');
    }
    await expect(page.getByTestId('request-closed').filter({ visible: true })).toBeVisible();
  }
  await expect(page.getByTestId('needs-count')).toHaveCount(0);
  await expect.poll(() => said(q)).toContain('b.txt');
  const before = await tabs(page).count();
  await run(page, 'newSession');
  await expect(page.getByTestId('popup').locator('textarea')).toBeFocused();
  await page.keyboard.press('Tab');
  await page.keyboard.press('Tab');
  await page.keyboard.press('Enter');
  await expect(tabs(page)).toHaveCount(before + 1);
  await expect(page.getByTestId('prompt').filter({ visible: true })).toBeFocused();
  expect(await run(page, 'closeTab')).toBe(true);
  await expect(tabs(page)).toHaveCount(before);
});
