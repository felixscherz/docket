// The page in docket's Mac app (docs/specs/app.md, "The window and the page"): opened with `#app=<key>`, its banner
// has a "Start" link the app catches, carrying the key; the app shows lines in the banner through
// window.docketApp.notice. The app's side of the links is tested in docket-app.
const { test, expect } = require('@playwright/test');
const { Docket } = require('./harness');

const KEY = '0123456789abcdef0123456789abcdef';

let d;
test.beforeEach(async () => {
  d = new Docket();
  await d.startServe();
  d.setUpWorkspace();
  await d.startWeb();
});
test.afterEach(() => d.stop());

test('in the app, the banner says dk serve stopped and offers Start with the key', async ({ page }) => {
  await page.goto(`${d.url}#app=${KEY}`);
  // Connected: the sidebar lists the workspace.
  await expect(page.getByTestId('ws-w')).toBeVisible();
  // The key leaves the address.
  await expect.poll(() => page.evaluate(() => location.hash)).toBe('');
  d.killServe();
  const banner = page.getByTestId('banner');
  await expect(banner).toContainText('dk serve stopped.');
  await expect(banner.getByTestId('start-serve')).toHaveAttribute('href', `docket-app://start?k=${KEY}`);
  // It stays for a reload of the tab.
  await page.reload();
  await expect(banner).toContainText('dk serve is not running.');
  await expect(banner.getByTestId('start-serve')).toHaveAttribute('href', `docket-app://start?k=${KEY}`);
  await d.startServe();
  await expect(banner).toHaveText('');
});

test('in the browser, the banner has no Start', async ({ page }) => {
  await page.goto(d.url);
  await expect(page.getByTestId('ws-w')).toBeVisible();
  d.killServe();
  await expect(page.getByTestId('banner')).toHaveText('dk serve is not running; start it with dk serve');
  await expect(page.getByTestId('start-serve')).toHaveCount(0);
});

test('a key that is not one is ignored', async ({ page }) => {
  await page.goto(`${d.url}#app=x"><b>`);
  await expect(page.getByTestId('ws-w')).toBeVisible();
  d.killServe();
  await expect(page.getByTestId('banner')).toHaveText('dk serve is not running; start it with dk serve');
});

test('the app puts lines in the banner, which I can dismiss', async ({ page }) => {
  // A line given before the page has drawn is shown too.
  await page.addInitScript(() => {
    window.addEventListener('DOMContentLoaded', () => window.docketApp.notice('early <b>line</b>'));
  });
  await page.goto(`${d.url}#app=${KEY}`);
  const notes = page.getByTestId('app-notice');
  await expect(notes).toHaveCount(1);
  await expect(notes.first()).toContainText('early <b>line</b>');
  await page.evaluate(() => window.docketApp.notice('dk serve is another build'));
  await expect(notes).toHaveCount(2);
  await notes.first().locator('.x').click();
  await expect(notes).toHaveCount(1);
  await expect(notes.first()).toContainText('dk serve is another build');
});

// ---------- notifications: the app calls window.docketApp, and shows them itself ----------

const state = (page, allowed = true) => page.evaluate((a) => window.docketApp.state(a), allowed);
const inProject = (...args) => d.dk(['session', 'new', 'project:proj', ...args]);

test('a click on a notification opens its session, also before the page has connected', async ({ page }) => {
  const id = inProject('--prompt', 'permission');
  await page.addInitScript((s) => {
    window.addEventListener('DOMContentLoaded', () => { if (!sessionStorage.getItem('went')) window.docketApp.open(s); sessionStorage.setItem('went', '1'); });
  }, id);
  await page.goto(`${d.url}#app=${KEY}`);
  await expect(page.getByText('Run rm -rf build').first()).toBeVisible();
  await expect.poll(async () => (await state(page)).looking).toBe(id);
  // Again, from another tab.
  await page.getByTestId('needs-row').click();
  await expect.poll(async () => (await state(page)).looking).toBe(null);
  await page.evaluate((s) => window.docketApp.open(s), id);
  await expect.poll(async () => (await state(page)).looking).toBe(id);
});

test('a click for a session that is gone opens Needs you, which says so', async ({ page }) => {
  await page.goto(`${d.url}#app=${KEY}`);
  await page.getByTestId('office-row').click();
  await page.evaluate(() => window.docketApp.open('0123456789ab'));
  await expect(page.getByTestId('session-gone')).toContainText('gone');
  await expect(page.getByTestId('needs-row')).toHaveClass(/active/);
  // An event without a session opens Needs you and has nothing to say.
  await page.getByTestId('office-row').click();
  await page.evaluate(() => window.docketApp.open(null));
  await expect(page.getByTestId('needs-row')).toHaveClass(/active/);
  await expect(page.getByTestId('session-gone')).toHaveCount(0);
});

test('the page tells the app the number on Needs you and what I dismissed there', async ({ page }) => {
  await page.goto(`${d.url}#app=${KEY}`);
  await expect(page.getByTestId('ws-w')).toBeVisible();
  expect(await state(page)).toEqual({ looking: null, needs: 0, dismissed: [] });
  inProject('--prompt', 'permission');
  d.dk(['notify', 'look', 'here']);
  await expect(page.getByTestId('needs-count')).toHaveText('2');
  expect((await state(page)).needs).toBe(2);
  await page.getByTestId('needs-row').click();
  await page.getByTestId('notice').getByRole('button', { name: 'Dismiss' }).click();
  await expect.poll(async () => (await state(page)).needs).toBe(1);
  // The key the app makes of the same event (event_key in docket-app/src/notify.rs).
  expect((await state(page)).dismissed).toEqual([expect.stringMatching(/^notify\|\d{4}-[^|]+Z\|\|user:[^|]+\|look here$/)]);
});

test('while macOS allows no notifications, Needs you says so, in the app only', async ({ page }) => {
  await page.goto(`${d.url}#app=${KEY}`);
  await page.getByTestId('needs-row').click();
  const off = page.getByTestId('notifications-off');
  await expect(off).toHaveCount(0);
  await state(page, false);
  await expect(off).toContainText('Notifications are off.');
  await expect(off.getByRole('link')).toHaveAttribute('href', `docket-app://notifications?k=${KEY}`);
  await state(page, true);
  await expect(off).toHaveCount(0);
  await page.evaluate(() => sessionStorage.clear());
  await page.goto(d.url);
  await page.getByTestId('needs-row').click();
  await state(page, false);
  await expect(off).toHaveCount(0);
});
