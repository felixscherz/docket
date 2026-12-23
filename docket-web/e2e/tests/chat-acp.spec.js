// More of ACP in the chat (docs/specs/gui.md, revision 3): tool call content, stop reasons, slash commands.
const { test, expect } = require('@playwright/test');
const { Docket } = require('./harness');

let d;
test.beforeEach(async () => {
  d = new Docket();
  await d.startServe();
  d.setUpWorkspace();
  await d.startWeb();
});
test.afterEach(() => d.stop());

async function openSession(page) {
  const id = d.dk(['session', 'new', 'w']);
  await page.goto(d.url);
  await page.getByTestId(`session-${id}`).click();
  // Connected: Enter sends nothing before that, and the commands can come a moment earlier.
  await expect(page.getByTestId('prompt')).toHaveAttribute('placeholder', /^Message/);
  return id;
}

async function send(page, text) {
  await page.getByTestId('prompt').fill(text);
  await page.getByTestId('send').click();
}

test('a tool call is one line that expands to its diff, locations and output', async ({ page }) => {
  await openSession(page);
  await send(page, 'edit');
  await expect(page.getByTestId('chat')).toContainText('edited');
  const tool = page.getByTestId('tool').filter({ hasText: 'Edit src/lib.rs' });
  await expect(tool).toContainText('completed');
  await expect(tool).toContainText('1 file');
  const diff = tool.getByTestId('diff');
  await expect(diff).toBeHidden();
  await tool.locator('summary').click();
  await expect(diff).toContainText('/repo/src/lib.rs');
  await expect(diff.locator('.del')).toHaveText('-     old();');
  await expect(diff.locator('.add')).toHaveText('+     new();');
  await expect(tool.getByTestId('tool-details')).toContainText('/repo/src/lib.rs:3');
  await expect(tool.getByTestId('tool-details')).toContainText('1 line changed');
});

test('a permission request shows the diff of its tool call', async ({ page }) => {
  await openSession(page);
  await send(page, 'permission edit');
  const card = page.getByTestId('request');
  await expect(card).toContainText('Permission: Edit src/lib.rs');
  await expect(card.getByTestId('diff').locator('.add')).toHaveText('+     new();');
  await card.getByTestId('option').filter({ hasText: 'Allow' }).click();
  await expect(page.getByTestId('chat')).toContainText('permission: allow');
});

test('a turn that does not end normally says why, whoever sent it', async ({ page }) => {
  const id = await openSession(page);
  await send(page, 'hello');
  await expect(page.getByTestId('chat')).toContainText('echo: hello');
  await send(page, 'stop max_tokens');
  await expect(page.getByTestId('stop-reason')).toHaveText('Turn stopped: the agent reached its token limit.');
  d.dk(['session', 'send', id, 'stop refusal']);
  await expect(page.getByTestId('stop-reason').nth(1)).toHaveText('The agent refused to continue.');
  await send(page, 'sleep 30');
  await page.getByTestId('stop').click();
  await expect(page.getByTestId('stop-reason').nth(2)).toHaveText('Turn cancelled.');
  await expect(page.getByTestId('stop-reason')).toHaveCount(3);
});

test('slash commands are offered while typing / and completed', async ({ page }) => {
  await openSession(page);
  const promptBox = page.getByTestId('prompt');
  await promptBox.fill('/');
  await expect(page.getByTestId('command')).toHaveCount(2);
  await expect(page.getByTestId('commands')).toContainText('Review the changes');
  await promptBox.fill('/t');
  await expect(page.getByTestId('command')).toHaveCount(1);
  await promptBox.press('Enter');
  await expect(promptBox).toHaveValue('/test ');
  await expect(page.getByTestId('commands')).toHaveCount(0);
  await expect(page.getByTestId('command-hint')).toHaveText('/test takes: what to test');
  await promptBox.pressSequentially('api');
  await promptBox.press('Enter');
  await expect(page.getByTestId('user-msg').filter({ hasText: '/test api' })).toBeVisible();
  // The commands come back with the replay after a reload.
  await page.reload();
  await promptBox.fill('/');
  await expect(page.getByTestId('command')).toHaveCount(2);
  await promptBox.press('Escape');
  await expect(page.getByTestId('commands')).toHaveCount(0);
});

test('Enter sends all that was typed, also what the page has not rendered yet', async ({ page }) => {
  await openSession(page);
  await expect(page.getByTestId('prompt')).toHaveAttribute('placeholder', 'Message, or / for commands');
  await page.getByTestId('prompt').fill('quick');
  // The last letters and Enter in one go, before the page renders again.
  await page.getByTestId('prompt').evaluate((box) => {
    box.value = 'quick typing';
    box.dispatchEvent(new InputEvent('input', { bubbles: true }));
    const enter = () => box.dispatchEvent(new KeyboardEvent('keydown', { key: 'Enter', bubbles: true, cancelable: true }));
    enter();
    enter();
  });
  await expect(page.getByTestId('user-msg').filter({ hasText: 'quick typing' })).toHaveCount(1);
  await expect(page.getByTestId('user-msg').filter({ hasText: 'quick' })).toHaveCount(1);
  await expect(page.getByTestId('prompt')).toHaveValue('');
});
