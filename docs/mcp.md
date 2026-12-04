# Blackbox MCP Server

Blackbox includes a [Model Context Protocol](https://modelcontextprotocol.io) (MCP) server. Any MCP client, including Claude Code, Codex, Cursor, VS Code, Claude Desktop and Gemini CLI, can use it to read BlackboardChina courses, download course files, list assignments and, when the user allows it, submit assignments.

The server is the installed Blackbox program started with the `--mcp` argument. It communicates over stdio, opens no window and runs only while the client keeps it open. It uses the same settings as the app: the saved username and password, the course filter, blocked courses and the download folder.

## Requirements

- Blackbox 2.1.1 or later, installed.
- Credentials saved once in the app under **Settings → Credentials**. The MCP server signs in over HTTP only. An account whose sign-in requires the browser window must sign in from the app; the server then reports `authentication_required`.

## Registration

The **Agents** tab in Blackbox shows the exact command path and a ready-to-copy configuration for each client. The default installation paths are:

| Platform | Command |
| --- | --- |
| Windows | `%LOCALAPPDATA%\Blackbox\blackbox.exe` |
| macOS | `/Applications/Blackbox.app/Contents/MacOS/blackbox` |

The argument is always `--mcp`. The examples below use the Windows path for a user named `me`.

### Claude Code

```powershell
claude mcp add --scope user blackbox -- "C:\Users\me\AppData\Local\Blackbox\blackbox.exe" --mcp
```

### Codex

`~/.codex/config.toml`:

```toml
[mcp_servers.blackbox]
command = 'C:\Users\me\AppData\Local\Blackbox\blackbox.exe'
args = ["--mcp"]
```

### VS Code

User or workspace `mcp.json` (command **MCP: Open User Configuration**):

```json
{
  "servers": {
    "blackbox": {
      "type": "stdio",
      "command": "C:\\Users\\me\\AppData\\Local\\Blackbox\\blackbox.exe",
      "args": ["--mcp"]
    }
  }
}
```

### Cursor, Claude Desktop, Gemini CLI and other clients

Cursor (`~/.cursor/mcp.json`), Claude Desktop (`claude_desktop_config.json`), Gemini CLI (`~/.gemini/settings.json`) and most other clients use the `mcpServers` shape:

```json
{
  "mcpServers": {
    "blackbox": {
      "command": "C:\\Users\\me\\AppData\\Local\\Blackbox\\blackbox.exe",
      "args": ["--mcp"]
    }
  }
}
```

## Tools

Every tool returns a JSON object both as text content and as `structuredContent`. Course and file ids come from earlier tool results.

| Tool | Effect | Arguments |
| --- | --- | --- |
| `get_status` | Reports readiness: saved credentials, download folder, course filter, whether a workflow or submission is running, whether agent submissions are enabled, and the export location. Makes no network request. | none |
| `list_courses` | Signs in and lists every course on the account with its id, and whether it is blocked or excluded by the course filter. | none |
| `list_files` | Walks the chosen courses and lists downloadable files with id, course, section, type, size and whether each file is already saved. Downloads nothing. | `course_ids?`, `include_saved?` |
| `download_files` | Downloads files into the download folder and returns the run summary. Files already saved are skipped. | `course_ids?`, `file_ids?`, `layout?` (`hierarchy` or `flat`), `include_instructions?` |
| `export_course_content` | Writes the read-only Markdown export (course content, assignments, announcements) with a manifest; optionally downloads attachments. | `include_files?` |
| `cancel` | Stops a running file listing, download, export or assignment scan. | none |
| `list_assignments` | Scans the filtered courses for upload assignments and reports status, due date, points, grade and submitted files. Results are cached until `refresh` is set or a submission is made. | `course_ids?`, `status?`, `refresh?` |
| `get_assignment` | Returns one assignment with its instructions and attached file names. | `course_id`, `assignment_id` |
| `prepare_submission` | Checks the files and the assignment's upload form without submitting. Returns a preview and a confirmation token valid for 10 minutes. | `course_id`, `assignment_id`, `files` (absolute paths), `comment?`, `new_attempt?` |
| `submit_assignment` | Uploads the previewed submission and reads the assignment again to verify it. | `token`, `confirm` (must be `true`) |

When `course_ids` is omitted, the tools use every course that passes the course filter in Blackbox Settings. Blocked courses are never used.

Assignment states are `open`, `overdue`, `draft`, `submitted`, `graded` and `unavailable`.

## Submission Safeguards

Submitting coursework is guarded at three points.

1. **User opt-in.** Both submission tools fail with `submission_disabled` until the user turns on **Allow agents to submit assignments** in the Agents tab. The setting is off by default and takes effect immediately, including for a running server.
2. **Preview and token.** `prepare_submission` returns the assignment, the files with their sizes and SHA-256 hashes, and the comment. The agent is expected to show this preview to the user and obtain explicit approval. `submit_assignment` accepts only a token from that preview, once, within 10 minutes, and requires `confirm: true`.
3. **Unchanged files.** The files are hashed again before upload. A file that changed after the preview is refused with `files_changed`.

After uploading, Blackbox reads the assignment page again. The result reports `verified: true` only when Blackboard lists the new attempt with every file name.

## Resources

After `export_course_content` (or **Build export** in the app), the export is available as read-only resources:

- `blackbox://export/manifest.json`: the index of courses, items and attachments.
- `blackbox://export/courses/<course>/<section>/<item>.md`: one Markdown file per content item.

Only files inside the export folder can be read.

## Errors

A failed tool call sets `isError: true` and returns `{ "ok": false, "code": "...", "message": "..." }`.

| Code | Meaning |
| --- | --- |
| `authentication_required` | Credentials are missing or rejected, or the account needs the browser sign-in available only in the app. |
| `busy` | A workflow is already running in the app window or another agent session. Blackbox runs one download workflow and one submission at a time across all its processes. |
| `invalid_argument` | An id, path or option is not valid. |
| `not_found` | The assignment is not in the courses that pass the course filter. |
| `submission_disabled` | Agent submissions are turned off in the app. |
| `confirmation_required` | `submit_assignment` was called without `confirm: true`. |
| `invalid_token`, `token_expired` | The token is unknown, already used or older than 10 minutes. |
| `files_changed` | A file changed after the preview. |
| `cancelled` | The work was cancelled. |
| `failed` | Any other failure; the message gives the reason. |

## Agent Skill

The Agents tab can also install a managed skill at `~/.agents/skills/blackbox/SKILL.md`. Harnesses that read Agent Skills discover it automatically. It describes the tools, the export location and the submission rules above.

## Logs and Diagnostics

The server writes to the same log as the app (`%APPDATA%\blackbox\data\logs\blackbox.log` on Windows), with lines marked `[mcp]`. Nothing except protocol messages is written to stdout.

To test the server by hand, run the [MCP Inspector](https://github.com/modelcontextprotocol/inspector):

```powershell
npx @modelcontextprotocol/inspector "C:\Users\me\AppData\Local\Blackbox\blackbox.exe" --mcp
```

## Protocol Details

- Transport: stdio, newline-delimited JSON-RPC 2.0.
- Protocol versions: `2025-11-25`, `2025-06-18`, `2025-03-26` and `2024-11-05`; the server answers with the client's version when supported.
- Capabilities: `tools` and `resources`. Long tool calls send `notifications/progress` when the client supplies a progress token. `notifications/cancelled` stops running work.
