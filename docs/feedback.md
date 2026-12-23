# Test-drive feedback

## 2026-12-19: Harness and model visibility

When setting up an ACME project, it was difficult to tell which OpenCode profile and model a session was using.
The harness field in the GUI is free text, so it is not clear which harnesses are available or what launcher a
choice will use. The project initially launched OpenCode with the wrong profile; the chat then used DeepSeek.
Configuring the launcher to select the ACME profile worked.

The chat does not show the selected model. The OpenCode ACP session reported its current model in a
`session/update` config option, but the GUI did not show it. Make the active harness and model easier to see,
and make available harness choices discoverable. Investigate using ACP's reported model where the agent provides it;
this feedback does not settle whether or how the GUI should let me change it.

## 2026-12-19: Project details

Clicking a project in the web UI should show its details, including its path, where it is configured, and the
launcher it uses. This would make it easier to understand a project and check its setup without leaving the UI.

## 2026-12-19: Separate bot sessions

The web UI only opens the bot's main chat. There is no way to start a separate session with the same bot from
the UI, even though a bot can have several sessions. It would be useful to start and switch between them.

## 2026-12-19: Create workspaces in the web UI

The web UI can start sessions in an existing workspace, but cannot create a workspace. It would be useful to create
one from the project in the UI instead of switching to the CLI.
