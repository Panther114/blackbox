# Blackbox

A small Windows app that downloads your course documents from BlackboardChina and submits assignments. Pick courses, pick files, save them. Coding agents can use the same functions through the built-in MCP server.

![Choose files](docs/screenshots/files.png)

## Install

1. Download `Blackbox_<version>_x64-setup.exe` from [GitHub Releases](https://github.com/Panther114/blackbox/releases) and run it (about 2 MB).
2. Open **Settings → Credentials**, enter your username and password, choose a download folder and save. The password is kept in the Windows secure store.

Requires Windows 10 or 11 (WebView2, included with Windows).

## Use

1. **Downloads → Start a download** signs in and lists your courses.
2. Select courses and **Scan selected**. Cancel or **Exit** at any point before the transfer starts.
3. Choose files, optionally include each course's text (saved as Markdown), pick **Course folders** or **Flat files**, and download. **Cancel download** stops it and keeps what is already saved.

| Choose courses | Download |
| --- | --- |
| ![Courses](docs/screenshots/courses.png) | ![Download](docs/screenshots/download.png) |

Files already saved in the chosen layout are marked *Saved* and skipped. Only `pdf`, `ppt(x)`, `doc(x)` and `xls(x)` are saved; archives, images, media and other types are rejected.

### Submissions

**Submissions → Start a scan** signs in and reads every upload assignment in the courses that pass the course filter: due date, points, grade, the last attempt and the files handed in. The list is split into *To do*, *Past due*, *Submitted* and *Graded* and can be narrowed by course or text.

Select an assignment, choose one or more files, optionally add a comment for the teacher, and **Submit**. Blackbox uploads the files through the assignment's own upload form and then reads the assignment page again: the result reads *Submitted and verified* only when Blackboard lists the new attempt with every file. Assignments that allow more than one attempt can be submitted again; a new attempt is added and earlier ones are kept.

![Submissions](docs/screenshots/submissions.png)

### Agents (MCP)

Blackbox doubles as a [Model Context Protocol](https://modelcontextprotocol.io) server for coding agents such as Claude Code, Codex, Cursor and VS Code. Register the installed program with the argument `--mcp`; the **Agents** tab shows the exact command and a ready-to-copy configuration for each client. For example, in Claude Code:

```powershell
claude mcp add --scope user blackbox -- "$env:LOCALAPPDATA\Blackbox\blackbox.exe" --mcp
```

Agents can list courses and files, download files, export course text as Markdown, and list assignments. Submitting is off until **Allow agents to submit assignments** is turned on, and every upload then needs a preview the user has approved. The tab also installs an Agent Skill in `~/.agents/skills` and builds the read-only export. The full tool reference is in [docs/mcp.md](docs/mcp.md).

![Agents](docs/screenshots/agents.png)

**Settings** has course filters, diagnostics and updates.

![Settings](docs/screenshots/credentials.png)

**Headless** (default) signs in without a window. If sign-in fails, switch to **Visible** to watch what Blackboard asks for.

After each run, find `logs/blackbox.log` and `logs/latest-summary.txt` (open them from the footer) and `blackbox-run-report.json` in your download folder. See [TROUBLESHOOTING.md](TROUBLESHOOTING.md) for common problems.

## Development

Requires Node.js 22+, Rust, and the Windows WebView2 runtime.

```bash
npm install
npm test                  # unit tests
(cd src-tauri && cargo test --lib)
npm run tauri:build       # NSIS installer in src-tauri/target/release/bundle/nsis
```

Screenshots use offline fixture data: `node scripts/tauri-capture.mjs <blackbox.exe> <screen> out.png 1120x760` (screens such as `courses`, `files`, `download`, `credentials`). Releases are built by GitHub Actions when a `v*` tag is pushed; see [CHANGELOG.md](CHANGELOG.md).

## Disclaimer

Provided for educational, personal and technical purposes only. You are solely responsible for making sure your use complies with SHSID policies, platform terms and applicable law. The developer does not endorse or authorize misuse and disclaims all liability for it and its consequences, to the maximum extent permitted by law.
