// docs/specs/projects.md in the page: workspace states, setup through New workspace, and the project's repositories.
const { test, expect } = require('@playwright/test');
const fs = require('node:fs');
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

function setSetup(command) {
  const toml = path.join(d.project, 'docket.toml');
  const text = fs.readFileSync(toml, 'utf8').replace(/^setup = .*\n/m, '');
  fs.writeFileSync(toml, `setup = ${JSON.stringify(command)}\n${text}`);
}

test('New workspace waits for setup and shows its failure', async ({ page }) => {
  const flag = path.join(d.root, 'fail');
  setSetup(`echo checking; test ! -e '${flag}'`);
  fs.writeFileSync(flag, '');
  await page.goto(d.url);
  await page.getByTestId('project-proj').getByTestId('new-workspace-button').click();
  const form = page.getByTestId('new-workspace');
  await form.getByTestId('ws-slug').fill('broken');
  await form.getByRole('button', { name: 'Create workspace' }).click();
  await expect(form).toContainText('setup failed; fix it and run dk ws setup broken, or dk ws rm broken');
  const row = page.getByTestId('ws-broken');
  await expect(row.getByTestId('ws-state')).toHaveText('setup failed');
  // Sessions and terminals start in setup_failed.
  await expect(row.getByTitle('New session')).toBeVisible();

  fs.rmSync(flag);
  await form.getByTestId('ws-slug').fill('fine');
  await form.getByRole('button', { name: 'Create workspace' }).click();
  await expect(form).toHaveCount(0);
  await expect(page.getByTestId('ws-fine')).toBeVisible();
  await expect(page.getByTestId('ws-fine').getByTestId('ws-state')).toHaveCount(0);
});

test('a workspace setting up is marked and offers no session', async ({ page }) => {
  const hold = path.join(d.root, 'hold');
  fs.writeFileSync(hold, '');
  setSetup(`while [ -e '${hold}' ]; do sleep 0.05; done`);
  d.dk(['ws', 'new', 'slow', '--no-wait']);
  await page.goto(d.url);
  const row = page.getByTestId('ws-slow');
  await expect(row.getByTestId('ws-state')).toHaveText('setting up');
  await expect(row.getByTitle('New session')).toHaveCount(0);
  fs.rmSync(hold);
  await expect(row.getByTestId('ws-state')).toHaveCount(0);
  await expect(row.getByTitle('New session')).toBeVisible();
});

test('the project tab lists its repositories, and an unreadable project says why', async ({ page }) => {
  await page.goto(d.url);
  await page.getByTestId('project-proj').click();
  const view = page.getByTestId('project-view');
  const api = view.getByTestId('repo-api');
  await expect(api).toContainText(path.join(d.project, 'repositories/api'));
  await expect(api).toContainText('api.git');
  await expect(api).not.toContainText('(not cloned)');
  fs.appendFileSync(path.join(d.project, 'docket.toml'), '\nfrobnicate = 1\n');
  await view.getByRole('button', { name: 'Reload' }).click();
  await expect(view.getByTestId('project-unreadable')).toContainText('frobnicate');
});
