// More of ACP in the chat (docs/specs/gui.md, revision 3): tool call content, stop reasons, slash commands.
const fs = require('node:fs');
const path = require('node:path');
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
  await expect(tool).toBeHidden();
  await page.getByTestId('tool-run-line').click();
  await expect(tool).toBeVisible();
  await expect(diff).toBeHidden();
  await tool.locator('summary').click();
  await expect(diff).toContainText('/repo/src/lib.rs');
  await expect(diff.locator('.del')).toHaveText('-     old();');
  await expect(diff.locator('.add')).toHaveText('+     new();');
  await expect(tool.getByTestId('tool-details')).toContainText('/repo/src/lib.rs:3');
  await expect(tool.getByTestId('tool-details')).toContainText('1 line changed');
});

// The fake agent's `work`: a message, three calls (with a thought, a failure and a plan among them), a wait for the
// gate file, a fourth call that asks for permission, a fifth, and a message.
async function startWork(page) {
  const id = await openSession(page);
  const gate = path.join(d.root, 'gate');
  await send(page, `work ${gate}`);
  return { id, openGate: () => fs.writeFileSync(gate, '') };
}

test('a run of tool calls is one line that says what the agent does now, then how many calls there were', async ({ page }) => {
  const { openGate } = await startWork(page);
  const chat = page.getByTestId('chat');
  const line = page.getByTestId('tool-run-line');
  // The thought and the plan do not break the run up, and the plan stays in sight.
  await expect(line).toHaveCount(1);
  await expect(line).toHaveText(/^\s*Run the tests\s*3 tool calls\s*1 failed\s*$/);
  await expect(line.locator('.act.working')).toHaveCount(1);
  await expect(chat.getByText('starting')).toBeVisible();
  await expect(chat.getByText('Fix the bug')).toBeVisible();
  await expect(chat.getByText('Thinking')).toBeHidden();
  await expect(page.getByTestId('tool')).toHaveCount(3);
  for (const t of await page.getByTestId('tool').all()) await expect(t).toBeHidden();

  // A pending permission request is never folded, and the line still names the call it is about.
  openGate();
  const card = page.getByTestId('request');
  await expect(card).toBeVisible();
  await expect(card).toContainText('Permission: Delete the build');
  await expect(line).toHaveText(/^\s*Delete the build\s*4 tool calls\s*1 failed\s*$/);
  await expect(line.locator('.act.waiting')).toHaveCount(1);
  await expect(chat.getByText('Fix the bug').filter({ visible: true })).toHaveCount(1);
  await card.getByTestId('option').click();

  await expect(chat.getByText('all done')).toBeVisible();
  await expect(page.getByTestId('resolved-by')).toBeVisible();
  await expect(line).toHaveText([/^\s*4 tool calls\s*1 failed\s*$/, /^\s*1 tool call\s*$/]);
  await expect(line.locator('.act')).toHaveCount(0);

  // The replay has no request, so the whole turn is one run after a reload.
  await page.reload();
  await expect(chat.getByText('all done')).toBeVisible();
  await expect(line).toHaveText([/^\s*5 tool calls\s*1 failed\s*$/]);
  for (const t of await page.getByTestId('tool').all()) await expect(t).toBeHidden();
  await line.click();
  await expect(page.getByTestId('tool').filter({ hasText: 'Write the notes' })).toBeVisible();
});

test('an expanded run and call stay expanded while updates arrive and after a reconnect', async ({ page }) => {
  const { openGate } = await startWork(page);
  const line = page.getByTestId('tool-run-line').first();
  const tool = (title) => page.getByTestId('tool').filter({ hasText: title });
  await expect(line).toContainText('Run the tests');
  // From the keyboard, as well as with a click.
  await line.focus();
  await line.press('Enter');
  await expect(tool('Read the code')).toBeVisible();
  await expect(tool('Search the docs')).toContainText('failed');
  await expect(page.getByTestId('chat').getByText('Thinking')).toBeVisible();
  await tool('Read the code').locator('summary').click();
  await expect(tool('Read the code').getByTestId('tool-details')).toBeVisible();

  openGate();
  await expect(tool('Delete the build')).toBeVisible();
  await page.getByTestId('option').click();
  await expect(page.getByTestId('chat')).toContainText('all done');
  await expect(tool('Run the tests')).toContainText('completed');
  await expect(tool('Read the code').getByTestId('tool-details')).toBeVisible();
  // The run after the request is another one, so it is collapsed.
  await expect(tool('Write the notes')).toBeHidden();

  d.killServe();
  await expect(page.getByTestId('banner')).not.toHaveText('');
  await d.startServe();
  await expect(page.getByTestId('banner')).toHaveText('');
  await expect(line).toContainText('5 tool calls');
  await expect(tool('Read the code')).toBeVisible();
  await line.press('Enter');
  await expect(tool('Read the code')).toBeHidden();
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
