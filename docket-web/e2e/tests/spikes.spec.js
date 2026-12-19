// The spikes in the page: PRs in the sidebar (docs/spikes/prs.md).
const { test, expect } = require('@playwright/test');
const fs = require('node:fs');
const path = require('node:path');
const { Docket } = require('./harness');

let d;
test.beforeEach(async () => {
  d = new Docket();
  // A fake gh, first on dk serve's PATH, that prints gh-out.json.
  fs.writeFileSync(path.join(d.root, 'bin/gh'), `#!/bin/sh\ncat '${d.root}/gh-out.json'\n`, { mode: 0o755 });
  d.env.PATH = `${path.join(d.root, 'bin')}:${d.env.PATH}`;
  fs.appendFileSync(path.join(d.root, 'config/config.toml'), '[forge]\ninterval = 0\n');
  await d.startServe();
  d.setUpWorkspace();
  await d.startWeb();
});
test.afterEach(() => d.stop());

test('a workspace PR shows in the sidebar with its state and link', async ({ page }) => {
  const toml = path.join(d.project, 'docket.toml');
  fs.writeFileSync(toml, `forge = "gh"\n${fs.readFileSync(toml, 'utf8')}`);
  fs.writeFileSync(path.join(d.root, 'gh-out.json'), JSON.stringify([{
    number: 12, title: 'Add w', state: 'OPEN', url: 'https://github.com/o/api/pull/12', isDraft: false,
    statusCheckRollup: [{ status: 'COMPLETED', conclusion: 'FAILURE' }],
  }]));
  await page.goto(d.url);
  await expect(page.getByTestId('ws-w')).toBeVisible();
  d.dk(['pr', 'ls', 'w', '--refresh']);
  const pr = page.getByTestId('pr');
  await expect(pr).toHaveText(/#12 open/);
  await expect(pr).toHaveAttribute('href', 'https://github.com/o/api/pull/12');
  await expect(pr.locator('.checks.fail')).toHaveCount(1);

  fs.writeFileSync(path.join(d.root, 'gh-out.json'), JSON.stringify([{
    number: 12, title: 'Add w', state: 'MERGED', url: 'https://github.com/o/api/pull/12', isDraft: false,
  }]));
  d.dk(['pr', 'ls', 'w', '--refresh']);
  await expect(pr).toHaveText(/#12 merged/);
});
