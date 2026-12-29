# Building and running the app on an Intel Mac

The **Mac app** workflow (`.github/workflows/mac-app.yml`) builds `SoundCraft.app` and
`soundcraft-cli` for x86_64 (macOS 11 or later). The build is signed ad hoc, not with a developer
identity and not notarized, so macOS blocks a downloaded copy until you clear its quarantine flag.

## Turn Actions on

1. Open the fork on GitHub, go to **Actions** and confirm that you want to run workflows.
2. Optional: the fork also carries the upstream project's workflows. Disable the ones you don't
   need (select the workflow, then **...** > **Disable workflow**), or with the GitHub CLI:

   ```sh
   gh workflow disable "Platform tests" --repo OWNER/REPO
   ```

   Leave scheduled workflows off.

The build runs only by hand: **Actions** > **Mac app** >
**Run workflow**. A newer run of the same branch cancels the one in progress.

A run that ends after 15 minutes with "The job was not acquired by Runner" never started: no hosted
Mac was free. Run it again.

## Download

Open a finished run and download the `soundcraft-mac-x86_64` artifact (kept for 30 days). It is a
zip inside a zip: unpack both. The folder `soundcraft-mac-x86_64` holds:

- `SoundCraft.app`, which also contains a copy of the CLI at `Contents/MacOS/soundcraft-cli`
- `cli/`, the CLI on its own, with the licence files

## Install and run

Quit any running copy, move `SoundCraft.app` to `/Applications`, then in Terminal clear the
extended attributes, the quarantine flag among them, and open it:

```sh
xattr -cr /Applications/SoundCraft.app
open /Applications/SoundCraft.app
```

If you use the CLI from `cli/`, run `xattr -cr` on that folder too.

macOS asks for microphone access the first time you record. It can ask again after you install a
new build, because each ad-hoc signature is different.

## Let an agent use it

The MCP server is the `mcp` subcommand of `soundcraft-cli`. Your agent's MCP client starts it; you
don't run it yourself. [docs/mcp.md](../mcp.md) has the details.

**Headless, limited to chosen folders** (no window needed). Both folders must exist. For Claude
Code:

```sh
mkdir -p ~/Music/agent/out
claude mcp add soundcraft -- /Applications/SoundCraft.app/Contents/MacOS/soundcraft-cli mcp \
  --automation-read-root ~/Music/agent --automation-write-root ~/Music/agent/out
```

For a client with a JSON configuration (use absolute paths; `~` is not expanded there):

```json
{"mcpServers": {"soundcraft": {
  "command": "/Applications/SoundCraft.app/Contents/MacOS/soundcraft-cli",
  "args": ["mcp",
    "--automation-read-root", "/Users/YOU/Music/agent",
    "--automation-write-root", "/Users/YOU/Music/agent/out"]}}}
```

**In the open window**, so the agent works on the session you see:

1. In the app, open **Setup** > **Preferences** > **AI Agents**, turn on **Let AI agents use this
   window** and leave **Allow Agent Control** on.
2. Register the server with no other arguments:

   ```sh
   claude mcp add soundcraft -- /Applications/SoundCraft.app/Contents/MacOS/soundcraft-cli mcp
   ```

Use one of the two under the name `soundcraft`, or give them different names. Without the folder
flags, and while the app does not let agents in, `mcp` runs headless with no file limits.
