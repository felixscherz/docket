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
