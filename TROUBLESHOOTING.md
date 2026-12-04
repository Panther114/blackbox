# Troubleshooting

## The app does not open

Install the latest `Blackbox-<version>-x64.exe` from [GitHub Releases](https://github.com/Panther114/blackbox/releases). Reinstalling keeps your saved settings and files. If the problem persists, open the log from the footer (**Logs**) and share it.

## Login fails or Blackboard is unreachable

Run **Settings → Diagnostics** (with the login test) to see which step fails. Check your connection or VPN. Use **Visible** browser mode in Settings → Credentials to watch the sign-in, and confirm Microsoft Edge is installed (it ships with Windows).

## "A saved password cannot be unlocked"

The Windows secure store could not decrypt the saved password (for example after a profile change). Re-enter it in Settings → Credentials and save.

## Nothing new is downloaded

Files the selected layout already holds are marked *Saved* and skipped. Use **Show saved** in the file list, switch layout, or clear the download folder from Downloads.

## An agent cannot use Blackbox (MCP)

Check that the client starts the installed program with the argument `--mcp`; the **Agents** tab shows the exact command. Credentials must be saved in the app first. If tools report `authentication_required` while the app signs in normally, the account needs the browser sign-in, which only the app window can show. `busy` means the app window or another agent is running a download or submission; retry when it finishes. Submissions fail with `submission_disabled` until **Allow agents to submit assignments** is turned on. Server activity is logged in `blackbox.log` with lines marked `[mcp]`. See [docs/mcp.md](docs/mcp.md).

## Where is my data?

Settings, logs and run summaries live in `%APPDATA%\blackbox\data`. Downloaded files go to the folder chosen in Settings (default `Downloads\Blackbox`).
