// What the first test drive asked for (docs/feedback.md), in the page.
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

test('the chat shows the harness and the model the agent reports', async ({ page }) => {
  const id = d.dk(['session', 'new', 'w']);
  await page.goto(d.url);
  await page.getByTestId(`session-${id}`).click();
  await expect(page.getByTestId('chat-info')).toContainText('fake');
  await expect(page.getByTestId('chat-model')).toHaveText('Fake Small');
  await page.getByTestId('prompt').fill('model fake/large');
  await page.getByTestId('send').click();
  await expect(page.getByTestId('chat-model')).toHaveText('Fake Large');
});

test('the new session form lists the harnesses and shows the launcher of the choice', async ({ page }) => {
  await page.goto(d.url);
  await page.getByTestId('ws-w').hover();
  await page.getByTestId('ws-w').getByRole('button', { name: '+' }).click();
  const form = page.getByTestId('new-session');
  const select = form.getByTestId('harness');
  await expect(select.locator('option').first()).toHaveText('Default: fake');
  await expect(select.locator('option', { hasText: 'claude (builtin)' })).toHaveCount(1);
  await expect(form.getByTestId('launcher')).toContainText('fake-launcher');
  await select.selectOption('opencode');
  await expect(form.getByTestId('launcher')).toContainText('exec opencode acp');
});

test('clicking a project shows where it is configured', async ({ page }) => {
  await page.goto(d.url);
  await page.getByTestId('project-proj').click();
  const view = page.getByTestId('project-view');
  await expect(view.getByTestId('project-config')).toHaveText(path.join(d.project, 'docket.toml'));
  await expect(view.getByTestId('project-harness')).toHaveText('fake');
  await expect(view).toContainText('api.git');
});

test('a workspace is created from the project', async ({ page }) => {
  await page.goto(d.url);
  await page.getByTestId('project-proj').hover();
  await page.getByTestId('project-proj').getByTestId('new-workspace-button').click();
  const form = page.getByTestId('new-workspace');
  await form.getByTestId('ws-slug').fill('from-gui');
  await expect(form.getByRole('checkbox', { name: 'api' })).toBeChecked();
  await form.getByRole('button', { name: 'Create workspace' }).click();
  await expect(page.getByTestId('ws-from-gui')).toBeVisible();
  await expect(form).toHaveCount(0);
});

test('a bot gets more sessions, new or forked from its main session', async ({ page }) => {
  const bot = path.join(d.root, 'bots/helper');
  d.dk(['bot', 'new', 'helper', '--in', path.dirname(bot)]);
  d.dk(['bot', 'start', 'helper', '--prompt', 'remember PELICAN']);
  await page.goto(d.url);
  const botRow = page.getByTestId('bot-helper');
  await botRow.hover();
  await botRow.getByTestId('new-bot-session').click();
  let form = page.getByTestId('new-session');
  await form.locator('textarea').fill('a side thread');
  await form.getByRole('button', { name: 'Start session' }).click();
  await expect(page.getByTestId('chat')).toContainText('echo: a side thread');

  await botRow.hover();
  await botRow.getByTestId('new-bot-session').click();
  form = page.getByTestId('new-session');
  await form.getByTestId('fork-main').check();
  await expect(form.getByTestId('harness')).toHaveCount(0);
  await form.getByRole('button', { name: 'Start session' }).click();
  await expect(page.locator('[data-testid="chat"]:visible')).toContainText('remember PELICAN');
  // The main session plus two more, each in the sidebar.
  await expect(page.locator('.side .row.l2[data-testid^="session-"]')).toHaveCount(2);
});
