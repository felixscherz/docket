// "New bot" and "New project" (docs/specs/onboarding.md, "The GUI").
const { test, expect } = require('@playwright/test');
const fs = require('node:fs');
const path = require('node:path');
const { Docket } = require('./harness');

let d;
test.beforeEach(async () => {
  d = new Docket({ installed: true });
  await d.startServe();
  await d.startWeb();
});
test.afterEach(() => d.stop());

const home = (...p) => path.join(d.root, 'home', ...p);

// A bare remote with a commit on `main`; its URL.
function remote(name) {
  const src = path.join(d.root, `src-${name}`);
  fs.mkdirSync(src);
  d.git(['init', '-q', '-b', 'main'], src);
  fs.writeFileSync(path.join(src, 'README.md'), `# ${name}\n`);
  d.git(['add', '.'], src);
  d.git(['commit', '-q', '-m', 'init'], src);
  fs.mkdirSync(path.join(d.root, 'remotes'), { recursive: true });
  const bare = path.join(d.root, `remotes/${name}.git`);
  d.git(['clone', '-q', '--bare', src, bare], d.root);
  return `file://${bare}`;
}

test('from an empty page, a name and a role make a bot that can be started', async ({ page }) => {
  await page.goto(d.url);
  await page.getByTestId('first-bot').click();
  const form = page.getByTestId('new-bot');
  const create = form.getByRole('button', { name: 'Create bot' });
  await expect(create).toBeDisabled();
  await form.getByTestId('bot-name').fill('Product Owner');
  await expect(form.getByTestId('no-role')).toBeVisible();
  await expect(form.getByTestId('new-folder')).toHaveText(home('.docket/bots/product-owner'));
  await form.getByTestId('bot-role').fill('You look after the backlog.\n\nAsk me first.');
  await expect(form.getByTestId('no-role')).toHaveCount(0);
  await create.click();
  await expect(form).toHaveCount(0);
  await expect(page.getByTestId('bot-product-owner').getByRole('button', { name: 'Start' })).toHaveCount(1);
  expect(fs.readFileSync(home('.docket/bots/product-owner/AGENTS.md'), 'utf8'))
    .toContain('## Role\n\nYou look after the backlog.\n\nAsk me first.\n');
});

test('bots in the default folder that are not listed are offered, and added one by one', async ({ page }) => {
  for (const name of ['ada', 'po']) {
    fs.mkdirSync(home('.docket/bots', name), { recursive: true });
    fs.writeFileSync(home('.docket/bots', name, 'bot.toml'), `name = "${name}"\n`);
  }
  await page.goto(d.url);
  const found = page.getByTestId('found-bots');
  await expect(found.locator('summary')).toHaveText('2 bots not added yet');
  await expect(page.getByTestId('first-bot')).toHaveCount(0);
  // One that cannot be added says why and stays.
  const toml = home('.docket/bots/po/bot.toml');
  fs.renameSync(toml, `${toml}.away`);
  await page.getByTestId('found-po').getByRole('button', { name: 'Add' }).click();
  await expect(found.locator('.state')).toContainText('bot.toml');
  fs.renameSync(`${toml}.away`, toml);
  await page.getByTestId('found-ada').getByRole('button', { name: 'Add' }).click();
  await expect(page.getByTestId('bot-ada').getByRole('button', { name: 'Start' })).toHaveCount(1);
  // The list stays open while I add the rest, and goes with the last one.
  await expect(found.locator('summary')).toHaveText('1 bot not added yet');
  await page.getByTestId('found-po').getByRole('button', { name: 'Add' }).click();
  await expect(page.getByTestId('bot-po')).toHaveCount(1);
  await expect(found).toHaveCount(0);
  // With bots in the inventory, the list starts folded.
  d.dk(['bot', 'rm', 'po']);
  await page.reload();
  await expect(found.locator('summary')).toHaveText('1 bot not added yet');
  await expect(page.getByTestId('found-po')).toBeHidden();
});

test('New bot takes another folder, a project and the harnesses a bot can use, and keeps what was typed', async ({ page }) => {
  d.dk(['init']);
  fs.appendFileSync(path.join(d.project, 'docket.toml'), '[launchers]\nonly-here = ["x"]\n');
  d.dk(['bot', 'new', 'taken']);
  await page.goto(d.url);
  await page.getByTestId('new-bot-button').click();
  const form = page.getByTestId('new-bot');
  await form.getByText('More').click();
  const harness = form.getByTestId('harness');
  await expect(harness.locator('option').first()).toHaveText('Default: fake');
  await expect(harness.locator('option', { hasText: 'claude (builtin)' })).toHaveCount(1);
  await expect(harness.locator('option', { hasText: 'only-here' })).toHaveCount(0);
  const create = form.getByRole('button', { name: 'Create bot' });
  await form.getByTestId('bot-name').fill('Taken');
  await form.getByTestId('bot-role').fill('Helps.');
  await form.getByTestId('bot-folder').fill('bots');
  await form.getByTestId('bot-project').selectOption({ label: 'proj' });
  await harness.selectOption('fake');
  await create.click();
  await expect(form.locator('.state')).toContainText('already in the inventory');
  await expect(form.getByTestId('bot-role')).toHaveValue('Helps.');
  await form.getByTestId('bot-name').fill('ada');
  await expect(form.getByTestId('new-folder')).toHaveText('bots/ada');
  await create.click();
  await expect(form).toHaveCount(0);
  await expect(page.getByTestId('bot-ada')).toHaveCount(1);
  const toml = fs.readFileSync(home('bots/ada/bot.toml'), 'utf8');
  expect(toml).toContain('name = "ada"');
  expect(toml).toContain(`project = "${d.project}"`);
  expect(toml).toContain('harness = "fake"');
});

test('from an empty page, a name and URLs make a project and open it', async ({ page }) => {
  const [api, web] = [remote('api'), remote('web')];
  await page.goto(d.url);
  await page.getByTestId('first-project').click();
  const form = page.getByTestId('new-project');
  const create = form.getByRole('button', { name: 'Create project' });
  await expect(create).toBeDisabled();
  await form.getByTestId('project-name').fill('Acme');
  await expect(form.getByTestId('new-folder')).toHaveText(home('.docket/projects/acme'));
  await form.getByTestId('project-urls').fill(`${api}\n~/code/web\n`);
  await create.click();
  await expect(form.locator('.state')).toHaveText('Not a URL: ~/code/web');
  // A URL git cannot read: nothing is made, and the form keeps what was typed.
  await form.getByTestId('project-urls').fill(`${api}\nfile:///nowhere/x.git`);
  await create.click();
  await expect(form.locator('.state')).toContainText('git ls-remote file:///nowhere/x.git');
  await expect(form.getByTestId('project-name')).toHaveValue('Acme');
  expect(fs.existsSync(home('.docket'))).toBe(false);
  await form.getByTestId('project-urls').fill(`${api}\n\n  ${web}\n`);
  await create.click();
  await expect(form).toHaveCount(0);
  const view = page.getByTestId('project-view');
  await expect(view).toContainText(home('.docket/projects/acme'));
  await expect(view.getByTestId('repo-web')).toContainText('web.git');
  await expect(view.getByTestId('clone-web')).toHaveCount(0);
  await expect(page.getByTestId('project-acme')).toHaveClass(/active/);
});

test('a clone that failed shows in the project tab, and Clone finishes it', async ({ page }) => {
  const [api, web] = [remote('api'), remote('web')];
  // A git whose clone of web fails while <root>/fail exists.
  const real = require('node:child_process').execFileSync('sh', ['-c', 'command -v git'], { encoding: 'utf8' }).trim();
  const git = path.join(d.root, 'bin/git');
  fs.writeFileSync(git, `#!/bin/sh\ncase "$*" in clone*web.git*) if [ -e '${d.root}/fail' ]; then echo 'fatal: disk full' >&2; exit 128; fi;; esac\nexec '${real}' "$@"\n`, { mode: 0o755 });
  // macOS can take long to check a program it runs for the first time.
  require('node:child_process').execFileSync(git, ['--version']);
  fs.writeFileSync(path.join(d.root, 'fail'), '');
  d.dk(['serve', 'stop'], d.root);
  d.env.PATH = `${path.join(d.root, 'bin')}:${d.env.PATH}`;
  await d.startServe();
  await page.goto(d.url);
  await page.getByTestId('new-project-button').click();
  const form = page.getByTestId('new-project');
  await form.getByTestId('project-name').fill('acme');
  await form.getByTestId('project-urls').fill(`${api}\n${web}`);
  await form.getByRole('button', { name: 'Create project' }).click();
  await expect(form).toHaveCount(0);
  const view = page.getByTestId('project-view');
  await expect(view.getByTestId('clone-problem')).toContainText('web: fatal: disk full');
  await expect(view.getByTestId('repo-web')).toContainText('(not cloned)');
  await expect(view.getByTestId('clone-api')).toHaveCount(0);
  await view.getByTestId('clone-web').click();
  // The second failure's own text, not the first one's.
  await expect(view.getByTestId('clone-problem')).not.toContainText('the project is made');
  await expect(view.getByTestId('clone-problem')).toContainText('disk full');
  fs.rmSync(path.join(d.root, 'fail'));
  await view.getByTestId('clone-web').click();
  await expect(view.getByTestId('clone-problem')).toHaveCount(0);
  await expect(view.getByTestId('clone-web')).toHaveCount(0);
  expect(fs.existsSync(home('.docket/projects/acme/repositories/web/README.md'))).toBe(true);
});

test('a folder becomes a project where it is', async ({ page }) => {
  const url = remote('api');
  fs.mkdirSync(home('code/acme'), { recursive: true });
  d.git(['clone', '-q', url, home('code/acme/api')], d.root);
  await page.goto(d.url);
  await page.getByTestId('new-project-button').click();
  const form = page.getByTestId('new-project');
  await form.getByTestId('from-folder').check();
  await form.getByTestId('project-folder').fill('code/nope');
  await form.getByRole('button', { name: 'Create project' }).click();
  await expect(form.locator('.state')).toContainText('is not a folder');
  await expect(form.getByTestId('project-folder')).toHaveValue('code/nope');
  await form.getByTestId('project-folder').fill('code/acme');
  await form.getByRole('button', { name: 'Create project' }).click();
  await expect(form).toHaveCount(0);
  await expect(page.getByTestId('project-view').getByTestId('repo-api')).toContainText(home('code/acme/api'));
});
