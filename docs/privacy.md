# Privacy

Nimbeam has no telemetry and no account. Conversations are plain files on your computer. On a Mac they are in `~/Library/Application Support/Nimbeam`.

## Requests by Nimbeam

- **Usage** checks DeepSeek balances at `api.deepseek.com` and OpenCode Go limits at `opencode.ai` with the corresponding key saved under Settings → Agents, or the environment variable `DEEPSEEK_API_KEY` or `OPENCODE_API_KEY`. Both checks work without a CLI. Local OpenCode chat and model discovery use the same Go key via the child process environment. An enabled OpenCode CLI can also supply local token and cost statistics.
- **Model scores** for workflows and Orchestra are public rankings from Hugging Face. They are read again when the saved ones are older than a day.
- **Computer use** downloads its driver from GitHub when you turn it on.
- **Updates** asks GitHub for the newest release once an hour. Turn it off in Settings → About. A new version is only downloaded when you click it.
- **Changes** asks the GitHub CLI for the pull request of your branch if it is installed and signed in. Nimbeam never sees its token.

## Agents

The agents are separate programs. They connect to their makers under your own accounts and follow their own privacy settings. MCP servers you add are started or contacted by the agents. Nimbeam stores the names of their environment variables and never the values.

Nimbeam never changes your `CLAUDE.md` or `AGENTS.md`. Imported conversations are only read.

## Keys

Keys you save go to Keychain on macOS, Credential Manager on Windows or Secret Service on Linux.

## Phones and other computers

They can connect only after you add one. This computer then listens on your local network for the devices you paired. The relay is off by default. It passes on encrypted packets and cannot read them. See [Phones and other computers](phones.md).

## Hosts over SSH

Nimbeam copies a small helper program to `~/.nimbeam` on the host and uses your own `ssh` and its configuration. Files you attach are copied to the host. Passwords and passphrases go straight to `ssh` and are not stored.

An agent goes on when the connection is lost, and Nimbeam picks it up again. It ends after a day without a connection, or at once if you choose that in Settings. On Linux hosts that end all programs at the logout, Nimbeam turns on lingering for your account.
