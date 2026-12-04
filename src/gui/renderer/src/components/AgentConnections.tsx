import { useState } from 'react';
import { Action, Surface } from './Workspace';
import { Icon } from './Icons';

type Client = 'claude-code' | 'codex' | 'vscode' | 'json';

const CLIENTS: Array<{ id: Client; label: string; where: string }> = [
  { id: 'claude-code', label: 'Claude Code', where: 'Run once in a terminal.' },
  { id: 'codex', label: 'Codex', where: 'Add to ~/.codex/config.toml.' },
  { id: 'vscode', label: 'VS Code', where: 'Add to the user or workspace mcp.json (MCP: Open User Configuration).' },
  { id: 'json', label: 'Other clients', where: 'Cursor (~/.cursor/mcp.json), Claude Desktop (claude_desktop_config.json), Gemini CLI (~/.gemini/settings.json) and most other clients use this shape.' },
];

export function mcpSnippet(client: Client, command: string): string {
  const quoted = JSON.stringify(command);
  switch (client) {
    case 'claude-code':
      return `claude mcp add --scope user blackbox -- "${command}" --mcp`;
    case 'codex':
      return `[mcp_servers.blackbox]\ncommand = '${command}'\nargs = ["--mcp"]`;
    case 'vscode':
      return `{\n  "servers": {\n    "blackbox": {\n      "type": "stdio",\n      "command": ${quoted},\n      "args": ["--mcp"]\n    }\n  }\n}`;
    default:
      return `{\n  "mcpServers": {\n    "blackbox": {\n      "command": ${quoted},\n      "args": ["--mcp"]\n    }\n  }\n}`;
  }
}

interface Props {
  info: Record<string, unknown> | null;
  output: Record<string, unknown> | null;
  exportDir: string;
  harnessInstalled: boolean;
  skillPath: string;
  onExport: () => void;
  onRefresh: () => void;
  onInstallSkill: () => void;
  onRemoveSkill: () => void;
  onToggleSubmissions: (enabled: boolean) => void;
}

export function AgentConnections({ info, output, exportDir, harnessInstalled, skillPath, onExport, onRefresh, onInstallSkill, onRemoveSkill, onToggleSubmissions }: Props) {
  const [client, setClient] = useState<Client>('claude-code');
  const [copied, setCopied] = useState(false);
  const mcp = (info?.mcp && typeof info.mcp === 'object' ? info.mcp : {}) as Record<string, unknown>;
  const command = String(mcp.command || 'blackbox');
  const snippet = mcpSnippet(client, command);
  const selected = CLIENTS.find(entry => entry.id === client) || CLIENTS[0];
  const submissionsOn = Boolean(info?.agentSubmissions);

  async function copy() {
    try {
      await navigator.clipboard.writeText(snippet);
      setCopied(true);
      window.setTimeout(() => setCopied(false), 1600);
    } catch {
      setCopied(false);
    }
  }

  return (
    <section className="view" data-testid="agent-panel">
      <Surface className="panel agent-panel">
        <div className="surface-intro">
          <div>
            <h2>Agent connections</h2>
            <p>Coding agents connect to Blackbox through the Model Context Protocol (MCP). They use the credentials, course filter and download folder saved in this app; the window does not need to be open.</p>
          </div>
          <span className={`state-badge ${info?.configured ? 'state-good' : 'state-warn'}`}>{info?.configured ? 'Configured' : 'Setup needed'}</span>
        </div>

        <div className="agent-summary">
          <div><span>MCP command</span><strong className="mono" data-testid="mcp-command">{command}</strong></div>
          <div><span>Arguments · transport</span><strong className="mono">--mcp · stdio</strong></div>
        </div>

        <div className="mcp-config">
          <div className="client-tabs" role="tablist" aria-label="MCP client">
            {CLIENTS.map(entry => (
              <button key={entry.id} type="button" role="tab" aria-selected={client === entry.id} className={client === entry.id ? 'is-on' : ''} onClick={() => { setClient(entry.id); setCopied(false); }}>{entry.label}</button>
            ))}
          </div>
          <p className="mcp-where">{selected.where}</p>
          <div className="code-block mcp-snippet">
            <pre data-testid="mcp-snippet">{snippet}</pre>
            <Action className="btn-secondary btn-copy" onClick={copy}><Icon name={copied ? 'check' : 'terminal'} size={15} /> {copied ? 'Copied' : 'Copy'}</Action>
          </div>
        </div>

        <label className="toggle-row">
          <input type="checkbox" data-testid="agent-submissions-toggle" checked={submissionsOn} onChange={event => onToggleSubmissions(event.target.checked)} />
          <span>
            <strong>Allow agents to submit assignments</strong>
            <small>Off by default. When on, an agent must first show a preview and receive a confirmation token; files changed after the preview are refused.</small>
          </span>
        </label>

        <div className="integration-row">
          <div>
            <strong>Agent skill</strong>
            <p>Install a managed skill in <code>~/.agents/skills</code> that tells compatible harnesses how to use the MCP tools and the read-only export.</p>
            {skillPath && <span className="mono">{skillPath}</span>}
          </div>
          <div className="integration-actions">
            <span className={`state-badge ${harnessInstalled ? 'state-good' : 'state-neutral'}`}>{harnessInstalled ? 'Installed' : 'Not installed'}</span>
            {harnessInstalled
              ? <Action className="btn-danger" onClick={onRemoveSkill}><Icon name="x" size={16} /> Remove skill</Action>
              : <Action className="btn-secondary" onClick={onInstallSkill}><Icon name="check" size={16} /> Install skill</Action>}
          </div>
        </div>

        <div className="integration-row">
          <div>
            <strong>Read-only export</strong>
            <p>Write course content, assignments and announcements as Markdown with a manifest. Agents read it as files or as <code>blackbox://export/</code> resources.</p>
            <span className="mono">{exportDir}</span>
          </div>
          <div className="integration-actions">
            <span className="state-badge state-neutral">{info?.busy ? 'Busy' : 'Idle'}</span>
            <Action className="btn-secondary" onClick={onRefresh}><Icon name="refresh" size={16} /> Refresh</Action>
            <Action className="btn-primary" onClick={onExport} disabled={Boolean(info?.busy) || !info?.configured}><Icon name="cloud-download" size={16} /> Build export</Action>
          </div>
        </div>

        {output && <div className="code-block"><pre>{JSON.stringify(output, null, 2)}</pre></div>}
      </Surface>
    </section>
  );
}
