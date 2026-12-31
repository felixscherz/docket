// The pull requests of a workspace in the page (docs/specs/prs.md, "The page"), with a fake gh.
const { test, expect } = require('@playwright/test');
const fs = require('node:fs');
const path = require('node:path');
const { Docket } = require('./harness');

let d;
// `gh pr list` prints list.json, `gh pr view <url>` view-<number>.json, and no run was started by hand. It fails while `down` is there.
const GH = (dir) => `#!/bin/sh
cd '${dir}' || exit 9
if [ -f down ]; then echo 'gh: not logged in' >&2; exit 4; fi
case "$1 $2" in
  "pr list") cat list.json;;
  "pr view") cat "view-\${3##*/}.json";;
  *) echo '[]';;
esac
`;

const link = (n) => `https://github.com/o/api/pull/${n}`;
const pr = (n, more = {}) => ({
  number: n, title: `Change ${n}`, state: 'OPEN', url: link(n), isDraft: false, headRefName: 'w', headRefOid: `head${n}`,
  createdAt: `2999-01-${String(n).padStart(2, '0')}T00:00:00Z`, ...more,
});
const checks = (conclusion) => ({ statusCheckRollup: [{ status: 'COMPLETED', conclusion }] });
const forge = (name, v) => fs.writeFileSync(path.join(d.root, 'forge', name), v === undefined ? '' : JSON.stringify(v));
const look = (...prs) => { forge('list.json', prs); d.dk(['pr', 'ls', 'w', '--refresh']); };

test.beforeEach(async () => {
  d = new Docket();
  fs.mkdirSync(path.join(d.root, 'forge'));
  fs.writeFileSync(path.join(d.root, 'bin/gh'), GH(path.join(d.root, 'forge')), { mode: 0o755 });
  d.env.PATH = `${path.join(d.root, 'bin')}:${d.env.PATH}`;
  fs.appendFileSync(path.join(d.root, 'config/config.toml'), '[forge]\ninterval = 0\n');
  forge('list.json', []);
  await d.startServe();
  d.setUpWorkspace();
  const toml = path.join(d.project, 'docket.toml');
  fs.writeFileSync(toml, `forge = "gh"\n${fs.readFileSync(toml, 'utf8')}`);
  await d.startWeb();
});
test.afterEach(() => d.stop());

test('a chip per PR: open ones first, older closed ones folded, with marks for checks and review', async ({ page }) => {
  look(pr(1, { state: 'MERGED' }), pr(2, { state: 'CLOSED' }), pr(3, { state: 'MERGED' }),
    pr(4, { ...checks('FAILURE'), reviewDecision: 'CHANGES_REQUESTED' }), pr(5, { isDraft: true }), pr(6, { ...checks('SUCCESS'), reviewDecision: 'APPROVED' }));
  await page.goto(d.url);
  const chips = page.getByTestId('pr');
  await expect(chips).toHaveText([/^#6\s*✓\s*👍$/, /^#5 draft$/, /^#4\s*✗\s*✎$/, /^#3 merged$/]);
  await expect(chips.first()).toHaveAttribute('href', link(6));
  await expect(chips.nth(2)).toHaveAttribute('title', /^Change 4\nopen, checks fail, changes requested\nseen .+/);
  await page.getByTestId('more-prs').click();
  await expect(chips).toHaveCount(6);
  await expect(chips.last()).toHaveText('#1 merged');
  await expect(page.getByTestId('more-prs')).toHaveText('−');
  await page.getByTestId('more-prs').click();
  await expect(page.getByTestId('more-prs')).toHaveText('+2');
});

test('a forge that does not answer is one mark on the project, and is named in its tab', async ({ page }) => {
  d.dk(['ws', 'new', 'w2', '--repo', 'api']);
  look(pr(7));
  await page.goto(d.url);
  await expect(page.getByTestId('pr')).toHaveCount(1);
  await expect(page.getByTestId('forge-error')).toHaveCount(0);
  forge('down');
  d.dk(['pr', 'ls', '--refresh']);
  const mark = page.getByTestId('project-proj').getByTestId('forge-error');
  await expect(mark).toHaveAttribute('title', /w \(api\), w2 \(api\): .*not logged in/);
  await expect(page.getByTestId('forge-error')).toHaveCount(1);
  await expect(page.getByTestId('pr')).toHaveCount(1);
  await page.getByTestId('project-proj').click();
  const cell = page.getByTestId('repo-api').getByTestId('forge');
  await expect(cell).toContainText('gh');
  await expect(cell).toContainText('not logged in');

  // Without a forge, the tab says why.
  const toml = path.join(d.project, 'docket.toml');
  fs.writeFileSync(toml, fs.readFileSync(toml, 'utf8').replace('forge = "gh"\n', ''));
  forge('view-7.json', pr(7));
  fs.rmSync(path.join(d.root, 'forge/down'));
  d.dk(['pr', 'ls', '--refresh']);
  await expect(page.getByTestId('forge-error')).toHaveCount(0);
  await page.getByTestId('project-view').getByText('Reload').click();
  await expect(cell).toContainText('cannot tell the forge');
});

test('a chip is dimmed once its PR was not seen for longer than it should have been', async ({ page }) => {
  look(pr(7), pr(8, { state: 'MERGED' }));
  const file = path.join(d.project, 'workspaces/w/.docket/prs.json');
  const seen = (minutes) => {
    const r = JSON.parse(fs.readFileSync(file, 'utf8'));
    for (const p of r.prs) p.seen = new Date(Date.now() - minutes * 60000).toISOString();
    fs.writeFileSync(file, JSON.stringify(r));
  };
  const config = path.join(d.root, 'config/config.toml');
  const chips = page.getByTestId('pr');
  // docket looks at least every 5 minutes, so 15 is the limit. Nothing is late while it does not look by itself.
  seen(16);
  await page.goto(d.url);
  await expect(chips).toHaveCount(2);
  await expect(page.locator('.pr.late')).toHaveCount(0);
  // An hour from now is when this docket would look again.
  forge('down');
  fs.writeFileSync(config, fs.readFileSync(config, 'utf8').replace('interval = 0', 'interval = 60'));
  await page.reload();
  await expect(page.locator('.pr.late')).toHaveText('#7');
  seen(14);
  await page.reload();
  await expect(chips).toHaveCount(2);
  await expect(page.locator('.pr.late')).toHaveCount(0);
});

test('the workspace tab lists the PRs, looks at once, and adds one and takes it back', async ({ page }) => {
  await page.goto(d.url);
  await page.getByTestId('ws-w').click();
  const view = page.getByTestId('workspace-prs');
  await expect(view).toContainText('None.');
  forge('list.json', [pr(7, checks('SUCCESS'))]);
  await view.getByTestId('look-now').click();
  await expect(view.getByTestId('pr-7')).toContainText('Change 7');
  await expect(view.getByTestId('pr-7')).toContainText('open, checks pass');
  await expect(view.getByTestId('pr-7').getByTestId('pr-rm')).toHaveCount(0);

  await view.getByTestId('add-pr-button').click();
  await view.getByTestId('pr-url').fill(link(9));
  await view.getByRole('button', { name: 'Add', exact: true }).click();
  await expect(view.getByTestId('pr-error')).toContainText(`cannot read ${link(9)}`);
  forge('view-9.json', pr(9, { headRefName: 'other' }));
  await view.getByRole('button', { name: 'Add', exact: true }).click();
  await expect(view.getByTestId('pr-9')).toContainText('other');
  await expect(page.getByTestId('pr')).toHaveCount(2);
  await page.screenshot({ path: path.join(__dirname, '../test-results/prs.png') });
  await view.getByTestId('pr-9').getByTestId('pr-rm').click();
  await expect(view.getByTestId('pr-9')).toHaveCount(0);
});

test('Go to finds a workspace by the number, title or link of its PR', async ({ page }) => {
  d.dk(['ws', 'new', 'w2', '--repo', 'api']);
  look(pr(7, { title: 'Fix the login' }), pr(17));
  await page.goto(d.url);
  await expect(page.getByTestId('pr')).toHaveCount(2);
  await page.keyboard.press('Meta+k');
  const places = page.getByTestId('place');
  for (const text of ['#7', '7', 'the login', 'proj login', `${link(7).replace('o/api', 'O/api')}/files#diff`]) {
    await page.getByTestId('goto').fill(text);
    await expect(places).toHaveCount(1);
    await expect(places).toContainText('proj › w');
    await expect(places).toContainText('#7 Fix the login');
  }
  for (const text of [link(70), link(1)]) {
    await page.getByTestId('goto').fill(text);
    await expect(places).toHaveCount(0);
  }
  await page.getByTestId('goto').fill('#17');
  await page.keyboard.press('Enter');
  await expect(page.getByTestId('workspace-view')).toBeVisible();
});
