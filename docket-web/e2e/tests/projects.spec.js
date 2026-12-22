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
  await page.getByTestId('project-proj').hover();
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

// docs/specs/project-sessions.md, "The GUI".
test('New session from the project tab starts a session in the project folder', async ({ page }) => {
  await page.goto(d.url);
  await page.getByTestId('project-proj').click();
  const view = page.getByTestId('project-view');
  await view.getByTestId('new-project-session').click();
  const form = view.getByTestId('new-session');
  await expect(form.getByTestId('harness')).toContainText('Default: fake');
  await form.getByPlaceholder('Prompt (optional)').fill('hello there');
  await form.getByRole('button', { name: 'Start session' }).click();
  await expect(page.getByTestId('chat')).toContainText('echo: hello there');
  const records = fs.readdirSync(path.join(d.project, '.docket/sessions')).filter((f) => f.endsWith('.toml'));
  expect(records).toHaveLength(1);
});

test('a project session sits under its project, above the workspaces, and in Needs you', async ({ page }) => {
  const id = d.dk(['session', 'new', 'project:proj']);
  await page.goto(d.url);
  const row = page.getByTestId(`session-${id}`);
  await expect(row).toBeVisible();
  // Above the project's workspaces.
  const rowBox = await row.boundingBox();
  const wsBox = await page.getByTestId('ws-w').boundingBox();
  expect(rowBox.y).toBeLessThan(wsBox.y);
  const project = page.getByTestId('project-proj');
  await expect(project.locator('.act')).not.toHaveClass(/waiting|working/);
  d.dk(['session', 'send', id, 'permission']);
  // The project's row shows its session waiting.
  await expect(project.locator('.act.waiting')).toHaveCount(1);
  await page.getByTestId('needs-row').click();
  const entry = page.getByTestId('needs-entry');
  await expect(entry).toContainText('proj · ');
  await expect(entry).toContainText('Permission: Run rm -rf build');
  await entry.click();
  await expect(page.getByTestId('request')).toContainText('Run rm -rf build');
});

test('the project row ranks a working session above an idle one', async ({ page }) => {
  d.dk(['session', 'new', 'project:proj']);
  const busy = d.dk(['session', 'new', 'project:proj']);
  await page.goto(d.url);
  const project = page.getByTestId('project-proj');
  await expect(project.locator('.act')).not.toHaveClass(/waiting|working/);
  d.dk(['session', 'send', busy, 'sleep 3']);
  await expect(project.locator('.act.working')).toHaveCount(1);
  await expect(project.locator('.act')).not.toHaveClass(/working/, { timeout: 10000 });
});
