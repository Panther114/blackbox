# Blackbox MCP Server

Blackbox includes a [Model Context Protocol](https://modelcontextprotocol.io) (MCP) server. Any MCP client, including Claude Code, Codex, Cursor, VS Code, Claude Desktop and Gemini CLI, can use it to read BlackboardChina courses, download course files, list assignments and, when the user allows it, submit assignments.

The server is the installed Blackbox program started with the `--mcp` argument. It communicates over stdio, opens no window and runs only while the client keeps it open. It uses the same settings as the app: the saved username and password, the course filter, blocked courses and the download folder.

## Requirements

- Blackbox 2.1.1 or later, installed. Coverage, refresh status, publication dates, scoped export, busy details, partial results and the not-needed mark require 2.1.2.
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
| `get_status` | Reports readiness: saved credentials, download folder, course filter, whether a workflow or submission is running (`running`, with progress), the last run that stopped early (`lastStoppedRun`), the number of assignments marked as not needed, whether agent submissions are enabled, and the export location. Makes no network request. | none |
| `list_courses` | Signs in and lists every course on the account with its id, and whether it is blocked or excluded by the course filter. | none |
| `list_files` | Walks the chosen courses and lists downloadable files with id, course, section, type, size, `updatedAt` and whether each file is already saved. Downloads nothing. | `course_ids?`, `include_saved?` |
| `download_files` | Downloads files into the download folder and returns the run summary. Files already saved are skipped. | `course_ids?`, `file_ids?`, `layout?` (`hierarchy` or `flat`), `include_instructions?` |
| `export_course_content` | Writes the read-only Markdown export (course content, assignments, announcements) with a manifest; optionally downloads attachments. With `course_ids`, only those courses are read and the others keep their previous export. | `course_ids?`, `include_files?` |
| `cancel` | Stops a running file listing, download, export or assignment scan. | none |
| `list_assignments` | Scans the filtered courses (or the given courses) for upload assignments and reports status, due date with its UTC offset, points, grade, submitted files, attempt count, publication dates and the not-needed mark. Results are cached per course until `refresh` is set or a submission is made. | `course_ids?`, `status?`, `not_needed?` (`include`, `exclude` or `only`), `refresh?` |
| `get_assignment` | Returns one assignment in a fixed schema (`schemaVersion: 2`) for every course, described below. | `course_id`, `assignment_id` |
| `prepare_submission` | Checks the files and the assignment's upload form without submitting. Returns a preview and a confirmation token valid for 10 minutes. | `course_id`, `assignment_id`, `files` (absolute paths), `comment?`, `new_attempt?` |
| `submit_assignment` | Uploads the previewed submission and reads the assignment again to verify it. | `token`, `confirm` (must be `true`) |

When `course_ids` is omitted, the tools use every course that passes the course filter in Blackbox Settings. Blocked courses are never used.

Assignment states are `open`, `overdue`, `draft`, `submitted`, `graded` and `unavailable`.

All fields from earlier versions are kept; the fields below were added in 2.1.2.

### Course Coverage

`list_files`, `download_files`, `export_course_content` and `list_assignments` return a `coverage` list with one entry for every course on the account:

| Field | Meaning |
| --- | --- |
| `id`, `name` | The course. |
| `status` | `complete`: every page was read. `partial`: some pages could not be opened, the course menu had no content areas, or the run was cancelled inside the course. `skipped`: not requested, excluded by the course filter, not on the account, or cancelled before the course was reached. `blocked`: blocked in Blackbox Settings. `failed`: the course page could not be opened. |
| `reason` | Why the status is not `complete`; empty otherwise. |
| counters | `pagesRead`, `pagesFailed`, and `assignments` or `files` and `items`. |

An item missing from a course whose status is not `complete` may simply not have been checked.

### Refresh Status

`list_assignments` reports whether Blackboard was queried during the call:

| Field | Meaning |
| --- | --- |
| `refreshRequested` | The call passed `refresh: true`. |
| `refreshed` | At least one course was read from Blackboard in this call. |
| `refreshedAt` | When that scan finished (ISO 8601 UTC); null when everything came from the cache. |
| `fromCache` | Every course came from the cache. |
| `courseStatus` | Per scanned course: `status` (`fetched` in this call, `cached`, or `failed`), `fetchedAt` and the number of assignments. |

With `course_ids` and `refresh: true`, only those courses are scanned, so re-checking one course is fast. A course that was never scanned is scanned on first request even without `refresh`.

### Publication Dates

Files, content items, announcements and assignments carry `publishedAt` and `updatedAt` when Blackboard shows them. For content, announcements and assignments they come from the labels Blackboard prints next to an item ("Posted on", "Last edited" and the Chinese equivalents) and are written in ISO 8601 with the site's `+08:00` offset. For files, `updatedAt` is the `Last-Modified` time Blackboard sends (ISO 8601 UTC); Blackboard does not show a posting date for files, so `publishedAt` is null. A null value means Blackboard did not show the date. The local save time is never used.

### Assignment Schema

`get_assignment` returns every field of the scan plus:

| Field | Meaning |
| --- | --- |
| `schemaVersion` | `2`. |
| `dueAt`, `due` | Unix milliseconds and Blackboard's text, as before. |
| `dueAtIso`, `dueAtUtc`, `utcOffset`, `timeZone` | The due date as `2026-12-04T23:59:00+08:00` and in UTC, with `+08:00` and `Asia/Shanghai`. |
| `submission` | `state` (`not_submitted`, `draft`, `submitted`, `graded` or `unknown`), `attemptCount`, `lastAttemptAt`, `lastAttemptAtIso`, `files`, `grade`, `pointsPossible`, `canSubmit`, `newAttemptAllowed`. |
| `attachmentNames` | Names of the files the teacher attached. |
| `publishedAt`, `updatedAt` | See Publication Dates. |
| `notNeeded`, `notNeededAt` | The user's not-needed mark, below. |
| `actionRequired` | True when the assignment is open, overdue or a draft and not marked as not needed. |

### Assignments Marked as Not Needed

Teachers sometimes post a notice as an upload assignment. In the Submissions tab, the user can mark such an open, draft or overdue assignment as **Not needed**; it then leaves To do and Past due and appears under the Not needed tab, where **Restore** removes the mark. Marks are stored in `assignment-marks.json` in the data folder and never change anything on Blackboard. Agents see `notNeeded: true` and `actionRequired: false` on these assignments; `list_assignments` can leave them out (`not_needed: "exclude"`). The export manifest lists them under `notNeededAssignments`, and their Markdown front matter carries `not_needed: true`.

### Busy State

When another run holds the lock, the `busy` error also returns `running`: for each run, the `operation`, the `process` (`app` or `agent`), `startedAt`, `phase`, `progress` (`completed`, `total`, `current`), `estimatedFinishAt` and `estimatedSecondsLeft`. `retryAfterSeconds` suggests when to try again. The estimate covers the current phase only.

### Partial Results

A listing, download, export or assignment scan that is cancelled (by `cancel`, by `notifications/cancelled` or when the client closes the server) reports what it finished in `partial`:

- `download_files`: `partial.saved` (id, name, folder), `partial.remainingFileIds` and `partial.failed`. Calling again resumes, because saved files are skipped.
- `export_course_content`: `partial.coursesRead`. The export is written with the courses read; the others keep their previous export.
- `list_assignments`: the courses that finished are cached; `partial.remainingCourseIds` lists the rest.
- `list_files`: the files found in the courses that were read.

The last such run is also kept on disk and returned by `get_status` as `lastStoppedRun`, so an agent whose call timed out can see what was saved.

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
| `busy` | A workflow is already running in the app window or another agent session. Blackbox runs one download workflow and one submission at a time across all its processes. The answer includes `running` and `retryAfterSeconds`. |
| `invalid_argument` | An id, path or option is not valid. |
| `not_found` | The assignment is not in the courses that pass the course filter. |
| `submission_disabled` | Agent submissions are turned off in the app. |
| `confirmation_required` | `submit_assignment` was called without `confirm: true`. |
| `invalid_token`, `token_expired` | The token is unknown, already used or older than 10 minutes. |
| `files_changed` | A file changed after the preview. |
| `cancelled` | The work was cancelled. `partial` lists what was finished. |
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
