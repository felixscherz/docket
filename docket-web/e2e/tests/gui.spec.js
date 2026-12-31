// The page against dk-web and dk serve with the fake agent (docs/specs/gui.md, "How it is verified").
const { test, expect } = require('@playwright/test');
const path = require('node:path');
const { Docket } = require('./harness');

const NOT_RUNNING = 'dk serve is not running; start it with dk serve';

let d;
test.beforeEach(async () => {
  d = new Docket();
  await d.startServe();
  d.setUpWorkspace();
  await d.startWeb();
});
test.afterEach(() => d.stop());

// A session in workspace `w`, opened in a tab.
async function openSession(page) {
  const id = d.dk(['session', 'new', 'w']);
  await page.goto(d.url);
  await page.getByTestId(`session-${id}`).click();
  await expect(page.getByTestId('prompt')).toBeEnabled();
  return id;
}

async function send(page, text) {
  await page.getByTestId('prompt').fill(text);
  await page.getByTestId('send').click();
}

test('the sidebar shows a spinner while a session works', async ({ page }) => {
  const id = await openSession(page);
  const ws = page.getByTestId('ws-w');
  await expect(ws.locator('.act.working')).toHaveCount(0);
  await send(page, 'sleep 2');
  await expect(ws.locator('.act.working')).toHaveCount(1);
  await expect(page.getByTestId(`session-${id}`).locator('.act.working')).toHaveCount(1);
  await expect(ws.locator('.act.working')).toHaveCount(0, { timeout: 20_000 });
});

test('a permission request is answered in place and listed under Needs you', async ({ page }) => {
  await openSession(page);
  await send(page, 'permission');
  const card = page.getByTestId('request');
  await expect(card).toContainText('Run rm -rf build');
  await expect(page.getByTestId('needs-count')).toHaveText('1');
  await expect(page.getByTestId('ws-w').locator('.act.waiting')).toHaveCount(1);
  await card.getByTestId('option').filter({ hasText: 'Allow' }).click();
  await expect(page.getByTestId('resolved-by')).toHaveText('answered');
  await expect(page.getByTestId('chat')).toContainText('permission: allow');
  await expect(page.getByTestId('needs-count')).toHaveCount(0);
});

test('Needs you lists a waiting session and opens it', async ({ page }) => {
  const id = d.dk(['session', 'new', 'w']);
  d.dk(['send', id, 'permission']);
  await page.goto(d.url);
  await page.getByTestId('needs-row').click();
  const entry = page.getByTestId('needs-entry');
  await expect(entry).toContainText('Permission: Run rm -rf build');
  await entry.click();
  await expect(page.getByTestId('request')).toContainText('Run rm -rf build');
});

test('a request answered from the CLI first closes with answered by', async ({ page }) => {
  const id = await openSession(page);
  d.dk(['send', id, 'permission']);
  await expect(page.getByTestId('request')).toBeVisible();
  d.dk(['session', 'answer', id, '2']);
  await expect(page.getByTestId('resolved-by')).toHaveText('answered by you');
  await expect(page.getByTestId('option')).toHaveCount(0);
  await expect(page.getByTestId('chat')).toContainText('permission: reject');
});

test('a prompt sent during a turn is shown as queued until its turn', async ({ page }) => {
  await openSession(page);
  await send(page, 'sleep 2');
  await expect(page.getByTestId('ws-w').locator('.act.working')).toHaveCount(1);
  await send(page, 'second');
  const second = page.getByTestId('user-msg').filter({ hasText: 'second' });
  await expect(second.getByTestId('queued')).toBeVisible();
  await expect(page.getByTestId('chat')).toContainText('echo: second', { timeout: 20_000 });
  await expect(second.getByTestId('queued')).toHaveCount(0);
});

test('the banner shows when dk serve dies, and the page reconnects when it is back', async ({ page }) => {
  await openSession(page);
  await send(page, 'hello');
  await expect(page.getByTestId('chat')).toContainText('echo: hello');
  d.killServe();
  await expect(page.getByTestId('banner')).toHaveText(NOT_RUNNING);
  await page.getByTestId('prompt').fill('kept while down');
  await expect(page.getByTestId('send')).toBeDisabled();
  await expect(page.getByTestId('chat')).toContainText('echo: hello');
  await d.startServe();
  await expect(page.getByTestId('banner')).toHaveText('');
  await expect(page.getByTestId('prompt')).toHaveValue('kept while down');
  await expect(page.getByTestId('send')).toBeEnabled();
  // The tab reattached and drew its replay again; the session resumes on the next prompt.
  await expect(page.getByTestId('chat')).toContainText('echo: hello');
  await page.getByTestId('send').click();
  await expect(page.getByTestId('chat')).toContainText('echo: kept while down');
});

test('a tab I just opened is there after a reload, however soon that comes', async ({ page }) => {
  await page.goto(d.url);
  await expect(page.getByTestId('ws-w')).toBeVisible();
  await Promise.all([page.waitForNavigation(), page.evaluate(() => {
    new MutationObserver(() => {
      if (document.querySelector('[data-testid=workspace-view]')) location.reload();
    }).observe(document.body, { childList: true, subtree: true });
    document.querySelector('[data-testid=ws-w]').click();
  })]);
  await expect(page.getByTestId('workspace-view')).toBeVisible();
});

test('a new session starts from the workspace and opens in a tab', async ({ page }) => {
  await page.goto(d.url);
  await page.getByTestId('ws-w').hover();
  await page.getByTestId('ws-w').getByRole('button', { name: '+' }).click();
  const form = page.getByTestId('new-session');
  await form.locator('textarea').fill('from the gui');
  await form.getByRole('button', { name: 'Start session' }).click();
  await expect(page.getByTestId('chat')).toContainText('echo: from the gui');
  await expect(page.getByTestId('tab')).toHaveCount(2);
});

test('an operation that fails shows the core error where I clicked', async ({ page }) => {
  await page.goto(d.url);
  await page.getByTestId('ws-w').hover();
  await page.getByTestId('ws-w').getByRole('button', { name: '+' }).click();
  const form = page.getByTestId('new-session');
  await form.getByTestId('harness').selectOption({ label: 'Other…' });
  await form.getByTestId('harness-other').fill('nosuchharness');
  await form.getByRole('button', { name: 'Start session' }).click();
  await expect(form.locator('.state')).toContainText('nosuchharness');
});

test('a development docket says so above the page, which still fits the window', async ({ page }) => {
  await page.goto(d.url);
  const bar = page.getByTestId('instance');
  await expect(bar).toHaveText(`development docket ${path.basename(d.root)}`);
  await expect(page).toHaveTitle(`${path.basename(d.root)} · development docket`);
  const layout = await page.locator('.layout').boundingBox();
  const bottom = (await bar.boundingBox()).height;
  expect(layout.y).toBe(bottom);
  expect(layout.y + layout.height).toBe(page.viewportSize().height);
});
