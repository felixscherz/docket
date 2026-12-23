// The office (docs/specs/office.md): through its buttons, and by clicking on the canvas.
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

async function openOffice(page) {
  const errors = [];
  page.on('pageerror', (e) => errors.push(e.message));
  await page.goto(d.url);
  await page.getByTestId('office-row').click();
  await expect(page.getByTestId('office-counts')).toContainText('1 room · 1 table');
  return errors;
}
const locate = (page, id) => page.locator('.office canvas').evaluate((c, i) => c.office.locate(i) || null, id);
const person = (page, id) => page.getByTestId(`office-person-${id}`);
const talk = (page) => page.getByTestId('office-talk');

test('bots, projects, workspaces and sessions are in the office, with their state', async ({ page }) => {
  d.dk(['bot', 'new', '--name', 'po', path.join(d.root, 'po')]);
  const id = d.dk(['session', 'new', 'w', '--prompt', 'permission']);
  const inFolder = d.dk(['session', 'new', `project:${d.project}`]);
  const errors = await openOffice(page);
  await expect(page.getByTestId('office-bot-bot:po')).toHaveText('Bot po: switched off');
  await expect(page.getByTestId(`office-room-project:${d.project}`)).toHaveText('Project proj');
  await expect(page.getByTestId(`office-table-ws:${d.project}/w`)).toHaveText('Workspace w in proj: active');
  await expect(person(page, id)).toContainText('in proj / w: waiting');
  await expect(person(page, inFolder)).toContainText('in the folder of proj: idle');
  const main = d.dk(['bot', 'start', 'po']);
  await expect(page.getByTestId('office-bot-bot:po')).toHaveCount(0);
  await expect(page.getByRole('button', { name: /in bot po: idle/, includeHidden: true })).toHaveCount(1);
  expect(main).toBeTruthy();
  // The tab is remembered.
  await page.reload();
  await expect(page.getByTestId('office-counts')).toContainText('1 bot');
  expect(errors).toEqual([]);
});

test('a new session walks in and an ended one walks out', async ({ page }) => {
  await openOffice(page);
  const id = d.dk(['session', 'new', 'w']);
  await expect.poll(async () => (await locate(page, id))?.seated).toBe(false);
  await expect.poll(async () => (await locate(page, id))?.seated).toBe(true);
  await person(page, id).focus();
  await page.keyboard.press('Enter');
  await expect(talk(page)).toBeVisible();
  d.dk(['session', 'stop', id]);
  await expect(talk(page)).toHaveCount(0);
  await expect.poll(async () => (await locate(page, id))?.leaving).toBe(true);
  await expect.poll(() => locate(page, id)).toBe(null);
});

test('nobody walks while the tab is hidden or with reduced motion', async ({ page }) => {
  await openOffice(page);
  await page.getByTestId('needs-row').click();
  const a = d.dk(['session', 'new', 'w']);
  await expect.poll(async () => (await locate(page, a))?.seated).toBe(true);
  d.dk(['session', 'stop', a]);
  await expect.poll(() => locate(page, a)).toBe(null);
  await page.emulateMedia({ reducedMotion: 'reduce' });
  await page.reload();
  await page.getByTestId('office-row').click();
  await expect(page.getByTestId('office-counts')).toContainText('0 of 0 working');
  const b = d.dk(['session', 'new', 'w']);
  await expect.poll(async () => (await locate(page, b))?.seated).toBe(true);
});

test('clicking a person shows what it said, and opens its chat', async ({ page }) => {
  const id = d.dk(['session', 'new', 'w', '--prompt', 'hello office']);
  await openOffice(page);
  await expect(person(page, id)).toContainText('idle');
  const at = await locate(page, id);
  await page.locator('.office canvas').click({ position: { x: at.x, y: at.y } });
  await expect(talk(page)).toContainText(`proj › w › ${id.slice(0, 4)}`);
  await expect(talk(page)).toContainText('idle · fake · Fake Small · started by me');
  await expect(page.getByTestId('office-said')).toContainText('echo: hello office');
  await page.keyboard.press('Escape');
  await expect(talk(page)).toHaveCount(0);
  await page.locator('.office canvas').click({ position: { x: at.x, y: at.y } });
  await page.getByTestId('office-open').click();
  await expect(page.getByTestId('chat').locator('visible=true')).toContainText('echo: hello office');
});

test('a request is answered in the dialogue', async ({ page }) => {
  const id = d.dk(['session', 'new', 'w', '--prompt', 'permission']);
  await openOffice(page);
  await page.getByTestId('office-needs').click();
  const card = talk(page).getByTestId('request');
  await expect(card).toContainText('Run rm -rf build');
  await card.getByTestId('option').filter({ hasText: 'Allow' }).click();
  await expect(talk(page).getByTestId('resolved-by')).toHaveText('answered');
  await expect(page.getByTestId('office-said')).toContainText('permission: allow');
  await expect(page.getByTestId('office-needs')).toHaveCount(0);
  // The next request replaces the card, and one answered elsewhere takes its card with it.
  d.dk(['session', 'send', id, 'question']);
  await expect(card.getByTestId('field')).toBeVisible();
  await expect(talk(page).getByTestId('resolved-by')).toHaveCount(0);
  d.dk(['session', 'answer', id, 'blue']);
  await expect(card).toHaveCount(0);
});

test('a failed answer shows the error on the card, and a failed read shows it as words', async ({ page }) => {
  const id = d.dk(['session', 'new', 'w', '--prompt', 'permission']);
  await openOffice(page);
  await page.route('**/api/op', (route) => {
    const what = route.request().postDataJSON().op;
    if (what === 'session_answer') return route.fulfill({ json: { ok: false, error: 'that request was already answered' } });
    if (what === 'session_read') return route.fulfill({ json: { ok: false, error: 'cannot read the log' } });
    return route.continue();
  });
  await expect(page.getByTestId('office-needs')).toBeVisible();
  await page.keyboard.press('n');
  await expect(page.getByTestId('office-said')).toHaveText('cannot read the log');
  await talk(page).getByTestId('option').first().click();
  await expect(talk(page).getByTestId('request-error')).toHaveText('that request was already answered');
  d.dk(['session', 'answer', id, '1']);
  await expect(person(page, id)).toContainText('idle');
  await expect(talk(page).getByTestId('request-error')).toBeVisible();
});

test('tables and rooms open their tabs', async ({ page }) => {
  await openOffice(page);
  await page.getByTestId(`office-table-ws:${d.project}/w`).focus();
  await page.keyboard.press('Enter');
  await expect(talk(page)).toContainText('active · created by me · 0 at the table · api');
  await page.getByTestId('office-open').click();
  await expect(page.locator('.tab.active')).toContainText('w');
  await page.getByTestId('office-row').click();
  await page.getByTestId(`office-room-project:${d.project}`).focus();
  await page.keyboard.press('Enter');
  await page.getByTestId('office-open').click();
  await expect(page.locator('.tab.active')).toContainText('proj');
});

test('when dk serve dies the office stays, and answering is disabled', async ({ page }) => {
  const id = d.dk(['session', 'new', 'w', '--prompt', 'permission']);
  await openOffice(page);
  await page.getByTestId('office-needs').click();
  await expect(talk(page).getByTestId('option').first()).toBeEnabled();
  d.killServe();
  await expect(page.getByTestId('banner')).toContainText('dk serve is not running');
  await expect(talk(page).getByTestId('option').first()).toBeDisabled();
  expect(await locate(page, id)).toMatchObject({ seated: true });
  await d.startServe();
  await expect(page.getByTestId('banner')).toHaveText('');
});
