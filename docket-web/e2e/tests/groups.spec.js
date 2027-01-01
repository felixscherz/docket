// Groups in the page (docs/specs/groups.md, "The page").
const { test, expect } = require('@playwright/test');
const { execFileSync } = require('node:child_process');
const fs = require('node:fs');
const path = require('node:path');
const { Docket } = require('./harness');

let d;
test.beforeEach(async () => {
  d = new Docket();
  fs.appendFileSync(path.join(d.root, 'config/config.toml'), '\n[people.anna]\nname = "Anna K."\n');
  await d.startServe();
  for (const b of ['backend', 'frontend', 'docs']) d.dk(['bot', 'new', b, '--in', path.join(d.root, 'bots')]);
  await d.startWeb();
});
test.afterEach(() => d.stop());

const entries = (page) => page.getByTestId('group-entry');
const session = (bot) => JSON.parse(d.dk(['group', 'show', 'api', '--json'])).members.find((m) => m.name === bot).session;
const postAs = (bot, text) => execFileSync(d.dkBin, ['send', 'group:api', text],
  { cwd: d.project, env: { ...d.env, DOCKET_SESSION: session(bot) }, encoding: 'utf8' });

test('I make a group, see whom a message wakes before I send it, and read what the bots post', async ({ page }) => {
  await page.goto(d.url);
  await page.getByTestId('new-group-button').click();
  await page.getByTestId('group-name').fill('api');
  const form = page.getByTestId('new-group');
  await expect(form.getByRole('button', { name: 'Create group' })).toBeDisabled();
  await form.getByLabel('backend').check();
  await form.getByLabel('frontend').check();
  await form.getByRole('button', { name: 'Create group' }).click();
  await expect(page.locator('.tab.active')).toContainText('api');

  const box = page.getByTestId('group-prompt');
  const wakes = page.getByTestId('group-wakes');
  await box.fill('The old endpoint stays.');
  await expect(wakes).toHaveText('wakes nobody');
  await box.press('Enter');
  await expect(entries(page)).toHaveCount(1);
  await expect(box).toHaveValue('');
  expect(session('backend')).toBeNull();

  // `@` offers the members, everyone and the other people.
  await box.pressSequentially('Move, @');
  await expect(page.getByTestId('mention')).toHaveText(['@backend bot', '@frontend bot', '@all every bot', '@anna Anna K.']);
  await box.pressSequentially('b');
  await expect(page.getByTestId('mention')).toHaveText(['@backend bot']);
  await expect(wakes).toHaveText('wakes nobody');
  await box.press('Enter');
  await expect(box).toHaveValue('Move, @backend ');
  await expect(wakes).toHaveText('wakes backend');
  await box.pressSequentially('and @anna, `@frontend` and @who');
  await expect(wakes).toHaveText('wakes backend · tells anna · @who is nobody in this group');
  await box.press('Enter');
  await expect(entries(page)).toHaveCount(2);
  await expect(entries(page).nth(1).getByTestId('entry-woke')).toHaveText('woke backend');
  await expect.poll(() => session('backend')).not.toBeNull();
  await expect.poll(() => JSON.parse(d.dk(['group', 'show', 'api', '--json'])).members[0].activity).toBe('idle');

  // What a bot posts is Markdown, with its name; nothing in it runs.
  postAs('backend', 'Done: **moved** <img src=x onerror="window.bad = 1">');
  const post = entries(page).nth(2);
  await expect(post.locator('b')).toHaveText('backend');
  await expect(post.locator('strong')).toHaveText('moved');
  await expect(post.getByTestId('icon')).toBeVisible();
  expect(await page.evaluate(() => window.bad)).toBeUndefined();

  // Its session for the group is one click away, and leads back.
  await page.getByTestId('member-backend').getByRole('button', { name: /^.*backend/ }).first().click();
  await expect(page.getByTestId('chat-where')).toHaveText('backend › in api');
  await page.getByTestId('msg-from').getByRole('link', { name: 'group:api' }).first().click();
  await expect(page.getByTestId('group-header')).toBeVisible();
  await page.reload();
  await expect(entries(page)).toHaveCount(3);
});

test('the sidebar marks what I have not seen, and Needs you names the group', async ({ page }) => {
  d.dk(['group', 'new', 'api', 'backend', 'frontend']);
  await page.goto(d.url);
  const row = page.getByTestId('group-api');
  await expect(row).toBeVisible();
  d.dk(['send', 'group:api', '@backend\npermission']);
  const entry = page.getByTestId('needs-entry');
  await page.getByTestId('needs-row').click();
  await expect(entry).toContainText('backend in api');
  // What I wrote myself is not news.
  await expect(row.getByTestId('group-news')).toHaveCount(0);
  await row.click();
  await expect(page.getByTestId('member-backend')).toContainText('waiting for an answer');
  await page.getByTestId('needs-row').click();
  postAs('backend', 'I need an answer');
  await expect(row.getByTestId('group-news')).toBeVisible();
  await row.click();
  await expect(row.getByTestId('group-news')).toHaveCount(0);
  await page.getByTestId('needs-row').click();
  await page.reload();
  await expect(row).toBeVisible();
  await expect(row.getByTestId('group-news')).toHaveCount(0);
});

test('members come and go, and a group is closed, opened again and deleted', async ({ page }) => {
  d.dk(['group', 'new', 'api', 'backend', 'frontend']);
  await page.goto(d.url);
  await page.getByTestId('group-api').click();
  await page.getByTestId('group-add').selectOption('docs');
  await expect(page.getByTestId('member-docs')).toBeVisible();
  const head = page.getByTestId('group-header');
  await head.getByRole('button', { name: 'Take frontend out' }).click();
  await page.locator('dialog.ask').getByRole('button', { name: 'Take out' }).click();
  await expect(page.getByTestId('member-frontend')).toHaveCount(0);

  await head.getByRole('button', { name: 'Close' }).click();
  await page.locator('dialog.ask').getByRole('button', { name: 'Close' }).click();
  await expect(page.getByTestId('group-note')).toContainText('closed');
  await expect(page.getByTestId('group-prompt')).toBeDisabled();
  await expect(page.getByTestId('closed-groups')).toContainText('1 closed');
  await head.getByRole('button', { name: 'Reopen' }).click();
  await expect(page.getByTestId('group-prompt')).toBeEnabled();

  await head.getByRole('button', { name: 'Delete' }).click();
  await page.locator('dialog.ask').getByRole('button', { name: 'Delete' }).click();
  await expect(page.getByTestId('group-api')).toHaveCount(0);
  await expect(page.locator('.tab', { hasText: 'api' })).toHaveCount(0);
  expect(d.dk(['group', 'ls', '--all'])).toBe('');
});
