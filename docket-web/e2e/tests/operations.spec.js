// The workspace tab, "Add repositories", "Delete workspace", "Add repository" and "New bot"
// (docs/specs/gui.md, "Operations in the GUI").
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

// A bare remote with a commit on `main` and a branch `feat/x`; its URL.
function remote(name) {
  const src = path.join(d.root, `src-${name}`);
  fs.mkdirSync(src);
  d.git(['init', '-q', '-b', 'main'], src);
  fs.writeFileSync(path.join(src, 'README.md'), `# ${name}\n`);
  d.git(['add', '.'], src);
  d.git(['commit', '-q', '-m', 'init'], src);
  d.git(['branch', 'feat/x'], src);
  d.git(['clone', '-q', '--bare', src, path.join(d.root, `remotes/${name}.git`)], d.root);
  return `file://${path.join(d.root, `remotes/${name}.git`)}`;
}

function docketToml(prefix, suffix = '') {
  const f = path.join(d.project, 'docket.toml');
  fs.writeFileSync(f, `${prefix}\n${fs.readFileSync(f, 'utf8')}\n${suffix}\n`);
}

const dir = (slug) => path.join(d.project, 'workspaces', slug);

async function openWorkspace(page, slug = 'w') {
  await page.goto(d.url);
  await page.getByTestId(`ws-${slug}`).click();
  return page.getByTestId('workspace-view');
}

test('clicking a workspace shows its record, sessions and the end of setup.log', async ({ page }) => {
  docketToml('setup = "echo all set up"');
  d.dk(['ws', 'new', 'made', '--repo', 'api', '--title', 'The made one']);
  const id = d.dk(['session', 'new', 'made']);
  const view = await openWorkspace(page, 'made');
  await expect(view).toContainText('The made one');
  await expect(view).toContainText(dir('made'));
  await expect(view.getByTestId('ws-view-state')).toHaveText('active');
  await expect(view).toContainText('me on ');
  await expect(view.getByTestId('ws-repo-api')).toHaveText(/^api\s*api\s*made\s*main$/);
  await expect(view.getByTestId('setup-log')).toContainText('all set up');
  await expect(page.locator('.tab.active')).toContainText('made');
  await expect(page.getByTestId('ws-made')).toHaveClass(/active/);
  // The tab is still there after a reload, and its sessions open from it.
  await page.reload();
  await view.getByTestId(`session-${id}`).click();
  await expect(page.getByTestId('chat-where')).toContainText('proj › made › ');
});

test('an unreadable workspace shows the error of the core', async ({ page }) => {
  const view = await openWorkspace(page);
  await expect(view.getByTestId('ws-repo-api')).toBeVisible();
  fs.writeFileSync(path.join(dir('w'), '.docket/workspace.toml'), 'nonsense');
  await page.reload();
  await expect(view.getByTestId('ws-error')).not.toBeEmpty();
  await expect(view.getByTestId('ws-delete')).toBeVisible();
  await expect(view.getByTestId('ws-add-button')).toHaveCount(0);
});

test('Add repositories adds cloned ones, on a new or an existing branch', async ({ page }) => {
  d.dk(['repo', 'add', remote('web'), remote('docs')]);
  const view = await openWorkspace(page);
  await view.getByTestId('ws-add-button').click();
  const form = view.getByTestId('add-repos');
  await expect(form.getByRole('checkbox')).toHaveCount(2); // not api, which it has
  await expect(form.getByRole('button', { name: 'Add' })).toBeDisabled();
  await form.getByRole('checkbox', { name: 'web' }).check();
  await form.getByRole('checkbox', { name: 'docs' }).check();
  await form.getByTestId('branch-docs').fill('feat/x');
  await form.getByRole('button', { name: 'Add' }).click();
  await expect(form).toHaveCount(0);
  await expect(view.getByTestId('ws-repo-web')).toHaveText(/^web\s*web\s*w\s*main$/);
  await expect(view.getByTestId('ws-repo-docs')).toContainText('feat/x');
  expect(fs.existsSync(path.join(dir('w'), 'web/README.md'))).toBe(true);
});

test('Add repositories shows why it failed, and is not offered while setup runs', async ({ page }) => {
  d.dk(['repo', 'add', remote('web')]);
  const hold = path.join(d.root, 'hold');
  fs.writeFileSync(hold, '');
  const view = await openWorkspace(page);
  await view.getByTestId('ws-add-button').click();
  const form = view.getByTestId('add-repos');
  await form.getByRole('checkbox', { name: 'web' }).check();
  await form.getByTestId('branch-web').fill('no-such-branch');
  await form.getByRole('button', { name: 'Add' }).click();
  await expect(form.locator('.state')).toContainText('no-such-branch');
  await expect(view.getByTestId('ws-repo-web')).toHaveCount(0);

  docketToml(`setup = "while [ -e '${hold}' ]; do sleep 0.05; done; exit 1"`);
  await form.getByTestId('branch-web').fill('');
  await form.getByRole('button', { name: 'Add' }).click();
  await expect(view.getByTestId('ws-view-state')).toHaveText('setting up');
  await expect(view.getByTestId('ws-add-button')).toHaveCount(0);
  await expect(view.getByTestId('ws-delete')).toBeVisible();
  fs.rmSync(hold);
  await expect(form.locator('.state')).toContainText('setup failed');
  await expect(view.getByTestId('ws-view-state')).toHaveText('setup failed');
  await expect(view.getByTestId('ws-repo-web')).toBeVisible();
  await expect(view.getByTestId('ws-add-button')).toBeVisible();
});

test('Delete workspace names its sessions, and closes its tabs once it is gone', async ({ page }) => {
  const id = d.dk(['session', 'new', 'w']);
  const other = d.dk(['session', 'new', 'project:proj']);
  await page.goto(d.url);
  await page.getByTestId(`session-${other}`).click();
  await page.getByTestId(`session-${id}`).click();
  await page.getByTestId('ws-w').hover();
  await page.getByTestId('ws-w').getByTestId('new-terminal').click();
  await expect(page.getByTestId('terminal')).toBeVisible();
  await page.getByTestId('ws-w').click();
  const view = page.getByTestId('workspace-view');
  await expect(page.getByTestId('tab')).toHaveCount(5);

  let message = '';
  page.once('dialog', (dlg) => { message = dlg.message(); dlg.dismiss(); });
  await view.getByTestId('ws-delete').click();
  expect(message).toContain(`Its sessions end: ${id.slice(0, 4)}`);
  expect(message).toContain('Unpushed and uncommitted work in it is lost.');
  expect(fs.existsSync(dir('w'))).toBe(true);

  page.once('dialog', (dlg) => dlg.accept());
  await view.getByTestId('ws-delete').click();
  await expect(page.getByTestId('ws-w')).toHaveCount(0);
  await expect(page.getByTestId('tab')).toHaveCount(2); // Needs you and the project's session
  await expect(page.locator('[data-testid="chat-where"]:visible')).toContainText('proj › ');
  expect(fs.existsSync(dir('w'))).toBe(false);
});

test('a deletion that fails says why in the tab', async ({ page }) => {
  docketToml('', '[[before_delete]]\nrun = "echo keep it >&2; exit 1"');
  const view = await openWorkspace(page);
  page.once('dialog', (dlg) => dlg.accept());
  await view.getByTestId('ws-delete').click();
  await expect(view.getByTestId('ws-delete-error')).toContainText('--force');
  await expect(view.getByTestId('ws-delete')).toBeEnabled();
  expect(fs.existsSync(dir('w'))).toBe(true);
});

test('Add repository clones a URL, and refuses a path and a name that is taken', async ({ page }) => {
  const url = remote('web');
  await page.goto(d.url);
  await page.getByTestId('project-proj').click();
  const view = page.getByTestId('project-view');
  await view.getByTestId('add-repo-button').click();
  const form = view.getByTestId('add-repo');
  const add = form.getByRole('button', { name: 'Add repository' });
  await form.getByTestId('repo-url').fill('~/code/web');
  await add.click();
  await expect(form.locator('.state')).toContainText('Not a URL');
  await form.getByTestId('repo-url').fill(url);
  await form.getByTestId('repo-name').fill('api');
  await add.click();
  await expect(form.locator('.state')).toContainText('already has a repository api');
  await form.getByTestId('repo-name').fill('site');
  await add.click();
  await expect(form).toHaveCount(0);
  await expect(view.getByTestId('repo-site')).toContainText('web.git');
  expect(fs.existsSync(path.join(d.project, 'repositories/site/README.md'))).toBe(true);
});

test('New bot makes a bot without starting it, with the harnesses a bot can use', async ({ page }) => {
  docketToml('', '[launchers]\nonly-here = ["x"]');
  await page.goto(d.url);
  await page.getByTestId('new-bot-button').click();
  const form = page.getByTestId('new-bot');
  const harness = form.getByTestId('harness');
  await expect(harness.locator('option').first()).toHaveText('Default: fake');
  await expect(harness.locator('option', { hasText: 'claude (builtin)' })).toHaveCount(1);
  await expect(harness.locator('option', { hasText: 'only-here' })).toHaveCount(0);
  const create = form.getByRole('button', { name: 'Create bot' });
  await form.getByTestId('bot-name').fill('Not A Name');
  await expect(create).toBeDisabled();
  await form.getByTestId('bot-folder').fill('bots/ada');
  await form.getByTestId('bot-project').selectOption({ label: 'proj' });
  await harness.selectOption('fake');
  await create.click();
  await expect(form.locator('.state')).toContainText('bot name');
  await form.getByTestId('bot-name').fill('ada');
  await create.click();
  await expect(form).toHaveCount(0);
  await expect(page.getByTestId('bot-ada').getByRole('button', { name: 'Start' })).toHaveCount(1);
  const toml = fs.readFileSync(path.join(d.root, 'home/bots/ada/bot.toml'), 'utf8');
  expect(toml).toContain('name = "ada"');
  expect(toml).toContain(`project = "${d.project}"`);
  expect(toml).toContain('harness = "fake"');
});
