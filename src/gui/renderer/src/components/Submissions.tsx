import React, { useCallback, useDeferredValue, useEffect, useMemo, useRef, useState } from 'react';
import { Icon, AppIcon, type IconName } from './Icons';
import { Action, Surface, ProgressBar, CountSummary } from './Workspace';
import { toGuiErrorMessage } from '../../../errorMessage';

export type Assignment = {
  id: string;
  courseId: string;
  courseName: string;
  section: string;
  title: string;
  url: string;
  status: 'open' | 'overdue' | 'draft' | 'submitted' | 'graded' | 'unavailable';
  canSubmit: boolean;
  newAttempt: boolean;
  due?: string | null;
  dueAt?: number | null;
  points?: string | null;
  grade?: string | null;
  attemptAt?: string | null;
  submittedFiles: string[];
  assignmentFiles: string[];
  instructions: string;
  /** Marked by the user as a notice that needs no submission; kept out of To do and Past due. */
  notNeeded?: boolean;
  notNeededAt?: string | null;
};
type PickedFile = { path: string; name: string; size: number };
type ScanProgress = { phase: 'login' | 'courses' | 'done'; completed: number; total: number; found: number; currentCourse?: string };
type SubmitStep = 'connect' | 'attempt' | 'upload' | 'verify' | 'done' | 'failed';
type SubmitResult = { ok: boolean; verified: boolean; message: string; status?: Assignment['status']; attemptAt?: string | null; submittedFiles?: string[]; canSubmit?: boolean; newAttempt?: boolean };
type Filter = 'todo' | 'pastdue' | 'submitted' | 'graded' | 'notneeded' | 'all';

const DEMO = typeof window !== 'undefined' && new URLSearchParams(window.location.search).get('demo') === '1';
const delay = (ms: number) => new Promise(resolve => setTimeout(resolve, ms));

/** "2026I 11年级AP英语语言(AP English Language and Composition) AP N" reads as "AP English Language and Composition". */
export function shortCourseName(name: string): string {
  const english = name.match(/\(([^()]*[A-Za-z][^()]*)\)/);
  if (english) return english[1].trim();
  return name.replace(/^\s*\d{4}[A-Z]?\s+/, '').replace(/^\d+年级\s*/, '').replace(/^G\d+\s+/, '').trim() || name;
}

const STATUS: Record<Assignment['status'], { label: string; tone: string; icon: IconName }> = {
  open: { label: 'Open', tone: 'is-open', icon: 'clock' },
  draft: { label: 'Draft saved', tone: 'is-draft', icon: 'file' },
  overdue: { label: 'Past due', tone: 'is-late', icon: 'warning' },
  submitted: { label: 'Submitted', tone: 'is-done', icon: 'check-circle' },
  graded: { label: 'Graded', tone: 'is-graded', icon: 'check-circle' },
  unavailable: { label: 'Closed', tone: 'is-closed', icon: 'lock' },
};

const NOT_NEEDED = { label: 'Not needed', tone: 'is-skipped', icon: 'eye-off' as IconName };
const statusMeta = (assignment: Assignment) => (assignment.notNeeded ? NOT_NEEDED : STATUS[assignment.status]);
/** Only work still to hand in can be marked as not needed. */
const canMarkNotNeeded = (assignment: Assignment) => assignment.status === 'open' || assignment.status === 'draft' || assignment.status === 'overdue';

const relative = new Intl.RelativeTimeFormat('en', { numeric: 'auto' });
function relativeDue(dueAt: number | null | undefined, now: number): string {
  if (!dueAt) return 'No due date';
  const minutes = Math.round((dueAt - now) / 60000);
  const abs = Math.abs(minutes);
  if (abs < 60) return relative.format(minutes, 'minute');
  if (abs < 60 * 36) return relative.format(Math.round(minutes / 60), 'hour');
  if (abs < 60 * 24 * 45) return relative.format(Math.round(minutes / 1440), 'day');
  return relative.format(Math.round(minutes / (1440 * 30)), 'month');
}
function absoluteDue(assignment: Assignment): string {
  if (assignment.dueAt) return new Date(assignment.dueAt).toLocaleString('en-US', { weekday: 'short', month: 'short', day: 'numeric', hour: 'numeric', minute: '2-digit' });
  return assignment.due || 'No due date';
}
const formatBytes = (bytes: number): string => {
  if (!Number.isFinite(bytes) || bytes <= 0) return '0 B';
  const units = ['B', 'KB', 'MB', 'GB'];
  const i = Math.min(Math.floor(Math.log(bytes) / Math.log(1024)), units.length - 1);
  return `${(bytes / 1024 ** i).toFixed(i === 0 ? 0 : 1)} ${units[i]}`;
};

function matchesFilter(assignment: Assignment, filter: Filter): boolean {
  if (filter === 'all') return true;
  if (filter === 'notneeded') return Boolean(assignment.notNeeded);
  if (filter === 'todo') return !assignment.notNeeded && (assignment.status === 'open' || assignment.status === 'draft');
  if (filter === 'pastdue') return !assignment.notNeeded && assignment.status === 'overdue';
  return assignment.status === filter;
}

/** Soonest deadline first for work still due; most recent first for everything else. */
function sortAssignments(list: Assignment[], filter: Filter): Assignment[] {
  const due = (a: Assignment) => a.dueAt ?? Number.MAX_SAFE_INTEGER;
  if (filter === 'todo') return [...list].sort((a, b) => due(a) - due(b));
  return [...list].sort((a, b) => (b.dueAt ?? 0) - (a.dueAt ?? 0));
}

function bridgeCall<T>(name: string, ...args: unknown[]): Promise<T> {
  const fn = (window.blackboxGui as unknown as Record<string, unknown>)?.[name];
  if (typeof fn !== 'function') return Promise.reject(new Error('Submissions need the Blackbox 2.1 desktop app.'));
  return (fn as (...a: unknown[]) => Promise<T>)(...args);
}

// ---------------------------------------------------------------------------
// State: kept by App so a scan survives switching tabs.
// ---------------------------------------------------------------------------

export function useSubmissions() {
  const [phase, setPhase] = useState<'ready' | 'scanning' | 'list'>('ready');
  const [progress, setProgress] = useState<ScanProgress | null>(null);
  const [assignments, setAssignments] = useState<Assignment[]>([]);
  const [courseCount, setCourseCount] = useState(0);
  const [scannedAt, setScannedAt] = useState<number | null>(null);
  const [error, setError] = useState('');
  const [selectedId, setSelectedId] = useState<string | null>(null);
  const [files, setFiles] = useState<PickedFile[]>([]);
  const [comment, setComment] = useState('');
  const [step, setStep] = useState<SubmitStep | null>(null);
  const [result, setResult] = useState<SubmitResult | null>(null);
  /** Each scan gets a number; cancelling or starting another makes an older scan's answer stale. */
  const scanRun = useRef(0);

  useEffect(() => {
    if (!error) return undefined;
    const timer = window.setTimeout(() => setError(''), 6000);
    return () => window.clearTimeout(timer);
  }, [error]);

  useEffect(() => {
    if (DEMO || !window.blackboxGui?.onWorkflowEvent) return undefined;
    return window.blackboxGui.onWorkflowEvent(event => {
      const payload = (event.payload || {}) as Record<string, unknown>;
      if (event.type === 'submissions:scan') setProgress({ phase: (payload.phase as ScanProgress['phase']) || 'courses', completed: Number(payload.completed || 0), total: Number(payload.total || 0), found: Number(payload.found || 0), currentCourse: payload.currentCourse ? String(payload.currentCourse) : undefined });
      if (event.type === 'submission:progress') setStep(String(payload.step) as SubmitStep);
    });
  }, []);

  const select = useCallback((id: string | null) => {
    setSelectedId(id);
    setFiles([]);
    setComment('');
    setResult(null);
    setStep(null);
  }, []);

  const scan = useCallback(async () => {
    const run = ++scanRun.current;
    const stale = () => run !== scanRun.current;
    setError('');
    setPhase('scanning');
    setProgress({ phase: 'login', completed: 0, total: 0, found: 0 });
    try {
      let found: Assignment[];
      let courses: number;
      if (DEMO || !window.blackboxGui) {
        const { DEMO_ASSIGNMENTS } = await import('../demoData');
        const names = Array.from(new Set(DEMO_ASSIGNMENTS.map(a => a.courseName)));
        for (let i = 0; i <= names.length; i += 1) {
          await delay(160);
          setProgress({ phase: 'courses', completed: i, total: names.length, found: DEMO_ASSIGNMENTS.filter(a => names.slice(0, i).includes(a.courseName)).length, currentCourse: names[i - 1] });
        }
        found = DEMO_ASSIGNMENTS;
        courses = names.length;
      } else {
        const response = await bridgeCall<{ assignments: Assignment[]; courses: unknown[]; cancelled?: boolean }>('scanSubmissions', {});
        if (response.cancelled) return;
        found = response.assignments;
        courses = response.courses.length;
      }
      if (stale()) return;
      setAssignments(found);
      setCourseCount(courses);
      setScannedAt(Date.now());
      setPhase('list');
      setSelectedId(previous => (previous && found.some(a => a.id === previous) ? previous : null));
    } catch (problem) {
      if (stale()) return;
      setError(toGuiErrorMessage(problem));
      setPhase(assignments.length ? 'list' : 'ready');
    } finally {
      if (!stale()) setProgress(null);
    }
  }, [assignments.length]);

  const cancelScan = useCallback(async () => {
    scanRun.current += 1;
    setPhase(assignments.length ? 'list' : 'ready');
    setProgress(null);
    if (!DEMO && window.blackboxGui) await bridgeCall('cancelSubmissionScan').catch(() => undefined);
  }, [assignments.length]);

  const chooseFiles = useCallback(async () => {
    setResult(null);
    if (DEMO || !window.blackboxGui) {
      setFiles(previous => [...previous, { path: 'C:\\Users\\demo\\Documents\\Essay final draft.docx', name: 'Essay final draft.docx', size: 48_211 }]);
      return;
    }
    try {
      const picked = await bridgeCall<PickedFile[]>('chooseSubmissionFiles');
      if (!picked?.length) return;
      setFiles(previous => {
        const known = new Set(previous.map(f => f.path.toLowerCase()));
        return [...previous, ...picked.filter(f => !known.has(f.path.toLowerCase()))];
      });
    } catch (problem) { setError(toGuiErrorMessage(problem)); }
  }, []);

  const removeFile = useCallback((path: string) => setFiles(previous => previous.filter(f => f.path !== path)), []);

  const submit = useCallback(async (assignment: Assignment) => {
    setError('');
    setResult(null);
    setStep('connect');
    try {
      let outcome: SubmitResult;
      if (DEMO || !window.blackboxGui) {
        for (const next of ['connect', 'upload', 'verify'] as SubmitStep[]) { setStep(next); await delay(700); }
        outcome = { ok: true, verified: true, message: 'Blackboard recorded the submission.', status: 'submitted', attemptAt: new Date().toLocaleString('en-US', { month: 'numeric', day: 'numeric', year: '2-digit', hour: 'numeric', minute: '2-digit' }), submittedFiles: files.map(f => f.name), canSubmit: false, newAttempt: false };
      } else {
        outcome = await bridgeCall<SubmitResult>('submitAssignment', { courseId: assignment.courseId, contentId: assignment.id, files: files.map(f => f.path), comment, allowNewAttempt: assignment.newAttempt });
      }
      setStep('done');
      setResult(outcome);
      setFiles([]);
      setComment('');
      setAssignments(previous => previous.map(a => a.id === assignment.id && a.courseId === assignment.courseId ? { ...a, status: outcome.status || 'submitted', attemptAt: outcome.attemptAt ?? a.attemptAt, submittedFiles: outcome.submittedFiles ?? a.submittedFiles, canSubmit: outcome.canSubmit ?? false, newAttempt: outcome.newAttempt ?? false } : a));
    } catch (problem) {
      setStep('failed');
      setResult({ ok: false, verified: false, message: toGuiErrorMessage(problem) });
    }
  }, [files, comment]);

  const setNotNeeded = useCallback(async (assignment: Assignment, notNeeded: boolean) => {
    setError('');
    try {
      let mark: { notNeeded: boolean; notNeededAt: string | null };
      if (DEMO || !window.blackboxGui) mark = { notNeeded, notNeededAt: notNeeded ? new Date().toISOString() : null };
      else mark = await bridgeCall('setAssignmentNotNeeded', { courseId: assignment.courseId, contentId: assignment.id, title: assignment.title, notNeeded });
      setAssignments(previous => previous.map(a => a.id === assignment.id && a.courseId === assignment.courseId ? { ...a, notNeeded: mark.notNeeded, notNeededAt: mark.notNeededAt } : a));
    } catch (problem) { setError(toGuiErrorMessage(problem)); }
  }, []);

  return { phase, progress, assignments, courseCount, setCourseCount, scannedAt, setScannedAt, error, setError, selectedId, select, files, comment, setComment, step, result, setResult, scan, cancelScan, chooseFiles, removeFile, submit, setNotNeeded, setFiles, setAssignments, setPhase, setStep };
}

export type SubmissionsState = ReturnType<typeof useSubmissions>;

/** Offline demo screens for review captures (`?demo=1&screen=submissions-*`). */
export function useSubmissionsDemo(state: SubmissionsState, screen: string | null) {
  useEffect(() => {
    if (!DEMO || !screen?.startsWith('submissions')) return;
    void import('../demoData').then(({ DEMO_ASSIGNMENTS }) => {
      if (screen === 'submissions-scan') { state.setPhase('scanning'); return; }
      if (screen === 'submissions') return;
      state.setAssignments(DEMO_ASSIGNMENTS);
      state.setCourseCount(4);
      state.setScannedAt(Date.now() - 4 * 60_000);
      state.setPhase('list');
      const open = DEMO_ASSIGNMENTS.find(a => a.status === 'open')!;
      if (screen === 'submissions-list') { state.select(open.id); state.setFiles([{ path: 'C:\\demo\\Essay final draft.docx', name: 'Essay final draft.docx', size: 48_211 }]); state.setComment('Printed copy will be handed in tomorrow.'); }
      if (screen === 'submissions-graded') state.select(DEMO_ASSIGNMENTS.find(a => a.status === 'graded')!.id);
      if (screen === 'submissions-notneeded') {
        const notice = DEMO_ASSIGNMENTS.find(a => a.status === 'overdue')!;
        state.setAssignments(DEMO_ASSIGNMENTS.map(a => a.id === notice.id ? { ...a, notNeeded: true, notNeededAt: new Date(Date.now() - 86_400_000).toISOString() } : a));
        state.select(notice.id);
      }
      if (screen === 'submissions-uploading') { state.select(open.id); state.setFiles([{ path: 'C:\\demo\\Essay final draft.docx', name: 'Essay final draft.docx', size: 48_211 }]); state.setStep('upload'); }
      if (screen === 'submissions-done') {
        state.select(open.id);
        state.setAssignments(DEMO_ASSIGNMENTS.map(a => a.id === open.id ? { ...a, status: 'submitted', attemptAt: '12/3/26 9:41 PM', submittedFiles: ['Essay final draft.docx'], canSubmit: false } : a));
        state.setStep('done');
        state.setResult({ ok: true, verified: true, message: 'Blackboard recorded the submission.', attemptAt: '12/3/26 9:41 PM', submittedFiles: ['Essay final draft.docx'] });
      }
    });
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [screen]);
}

// ---------------------------------------------------------------------------
// View
// ---------------------------------------------------------------------------

export function SubmissionsView({ state, hasCredentials, filteredCourses, onOpenCredentials }: { state: SubmissionsState; hasCredentials: boolean; filteredCourses: number; onOpenCredentials: () => void }) {
  const errorBanner = state.error ? <div className="banner banner-error" role="alert"><Icon name="alert" size={17} /><span><strong>Something went wrong</strong>{state.error}</span></div> : null;

  if (state.phase === 'scanning') {
    const p = state.progress;
    const percent = p && p.total > 0 ? (p.completed / p.total) * 100 : 6;
    return (
      <section className="view download-launch" aria-live="polite" data-testid="submissions-scan">
        <Surface className="panel launch-panel">
          <div className="launch-hero"><div className="launch-visual"><div className="launch-orbit"><AppIcon /></div></div><div className="launch-copy"><h2>Scanning assignments</h2><p>Reading every assignment in your courses and its submission state. Nothing is changed on Blackboard.</p></div></div>
          <ProgressBar label={!p || p.phase === 'login' ? 'Signing in to Blackboard' : 'Reading courses'} value={percent} indeterminate={!p || p.phase === 'login' || p.total === 0} detail={p && p.total > 0 ? `${p.completed} of ${p.total} courses` : 'Working'} subdetail={p?.currentCourse ? `${shortCourseName(p.currentCourse)} · ${p.found} assignments found` : undefined} />
          <div className="launch-stages">{['Sign in', 'Read courses', 'Review assignments'].map((label, index) => { const reached = !p || p.phase === 'login' ? 0 : 1; const state = reached > index ? 'done' : reached === index ? 'current' : 'todo'; return <div key={label} className={`launch-stage is-${state}`}><span className="stage-number">{state === 'done' ? <Icon name="check" size={14} /> : index + 1}</span><span>{label}</span></div>; })}</div>
          <div className="btn-row"><Action className="btn-ghost" data-testid="submissions-scan-cancel" onClick={state.cancelScan}><Icon name="x" size={16} /> Cancel</Action></div>
        </Surface>
      </section>
    );
  }

  if (state.phase === 'ready') {
    return (
      <section className="view">
        {errorBanner}
        <Surface className="panel ready-panel" data-testid="submissions-ready">
          <div className="ready-main"><span className="ready-icon"><Icon name="submit" size={24} /></span><div><h2>Ready to scan</h2><p>Find every assignment in your courses, see what is still due, and hand in files without leaving Blackbox.</p></div></div>
          <div className="ready-actions">
            <Action className="btn-primary btn-lg" data-testid="submissions-start" onClick={hasCredentials ? state.scan : onOpenCredentials}><Icon name={hasCredentials ? 'scan' : 'key'} size={17} />{hasCredentials ? 'Start a scan' : 'Open credentials'}</Action>
          </div>
          <dl className="ready-meta"><div><dt>Access</dt><dd>{hasCredentials ? 'Credentials ready' : 'Credentials required'}</dd></div><div><dt>Courses</dt><dd>{filteredCourses > 0 ? `All courses except ${filteredCourses} filtered out in Settings` : 'All courses (no course filter set)'}</dd></div></dl>
        </Surface>
      </section>
    );
  }

  return <AssignmentBoard state={state} errorBanner={errorBanner} />;
}

function AssignmentBoard({ state, errorBanner }: { state: SubmissionsState; errorBanner: React.ReactNode }) {
  const { assignments } = state;
  const now = Date.now();
  const counts = useMemo(() => ({
    todo: assignments.filter(a => matchesFilter(a, 'todo')).length,
    pastdue: assignments.filter(a => matchesFilter(a, 'pastdue')).length,
    submitted: assignments.filter(a => a.status === 'submitted').length,
    graded: assignments.filter(a => a.status === 'graded').length,
    notneeded: assignments.filter(a => a.notNeeded).length,
    all: assignments.length,
  }), [assignments]);
  const [filter, setFilter] = useState<Filter>(() => (counts.todo > 0 ? 'todo' : 'all'));
  const [course, setCourse] = useState('all');
  const [search, setSearch] = useState('');
  const query = useDeferredValue(search.trim().toLowerCase());
  const courses = useMemo(() => Array.from(new Map(assignments.map(a => [a.courseId, a.courseName])).entries()), [assignments]);
  const visible = useMemo(() => sortAssignments(assignments.filter(a => matchesFilter(a, filter) && (course === 'all' || a.courseId === course) && (!query || `${a.title} ${a.courseName} ${a.section}`.toLowerCase().includes(query))), filter), [assignments, filter, course, query]);
  const selected = assignments.find(a => a.id === state.selectedId) || null;
  const listRef = useRef<HTMLDivElement>(null);
  const busy = Boolean(state.step && state.step !== 'done' && state.step !== 'failed');

  // Select the first row when the filter changes or nothing is selected; a finished submission keeps its row selected.
  const filterKey = `${filter}|${course}|${query}`;
  const lastFilterKey = useRef(filterKey);
  useEffect(() => {
    const changed = lastFilterKey.current !== filterKey;
    lastFilterKey.current = filterKey;
    if (busy || visible.length === 0) return;
    const exists = selected && assignments.some(a => a.id === selected.id);
    if (!exists || (changed && !visible.some(a => a.id === selected!.id))) state.select(visible[0].id);
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [filterKey, visible.length === 0]);

  function onListKey(event: React.KeyboardEvent) {
    if (event.key !== 'ArrowDown' && event.key !== 'ArrowUp') return;
    event.preventDefault();
    const index = visible.findIndex(a => a.id === state.selectedId);
    const next = visible[Math.max(0, Math.min(visible.length - 1, index + (event.key === 'ArrowDown' ? 1 : -1)))];
    if (next) {
      state.select(next.id);
      listRef.current?.querySelector<HTMLElement>(`[data-id="${next.id}"]`)?.focus();
    }
  }

  const tabs: Array<{ id: Filter; label: string }> = [
    { id: 'todo', label: 'To do' },
    { id: 'pastdue', label: 'Past due' },
    { id: 'submitted', label: 'Submitted' },
    { id: 'graded', label: 'Graded' },
    { id: 'notneeded', label: 'Not needed' },
    { id: 'all', label: 'All' },
  ];
  return (
    <section className="view submissions-view">
      {errorBanner}
      <Surface className="panel selection-panel submissions-panel" data-testid="submissions-panel">
        <div className="selection-head">
          <div><h2>Assignments</h2><p>{state.scannedAt ? `Scanned ${new Date(state.scannedAt).toLocaleTimeString('en-US', { hour: 'numeric', minute: '2-digit' })} · ${state.courseCount || courses.length} courses` : 'Scanned courses'} · select an assignment to review or submit it.</p></div>
          <div className="submissions-head-actions">
            <CountSummary items={[`${counts.todo} to do`, `${counts.pastdue} past due`, `${counts.submitted + counts.graded} handed in`]} />
            <Action className="btn-secondary btn-compact" data-testid="submissions-rescan" disabled={busy} onClick={state.scan}><Icon name="refresh" size={14} /> Rescan</Action>
          </div>
        </div>
        <div className="toolbar submissions-toolbar">
          <div className="filter-tabs" role="tablist" aria-label="Assignment state">
            {tabs.map(tab => <Action key={tab.id} role="tab" aria-selected={filter === tab.id} className={filter === tab.id ? 'is-on' : ''} data-testid={`submissions-filter-${tab.id}`} onClick={() => setFilter(tab.id)}>{tab.label}<span className="filter-count">{counts[tab.id]}</span></Action>)}
          </div>
          <label className="search-field"><Icon name="search" size={16} /><input className="search" placeholder="Filter assignments" value={search} onChange={event => setSearch(event.target.value)} /></label>
          <select aria-label="Course" value={course} onChange={event => setCourse(event.target.value)} className="course-select">
            <option value="all">All courses</option>
            {courses.map(([id, name]) => <option key={id} value={id}>{shortCourseName(name)}</option>)}
          </select>
        </div>
        <div className="submissions-split">
          <div className="assignment-list" role="listbox" aria-label="Assignments" ref={listRef} onKeyDown={onListKey} data-testid="assignment-list">
            {visible.map(assignment => {
              const meta = statusMeta(assignment);
              const isSelected = assignment.id === state.selectedId;
              const dueSoon = assignment.status === 'open' && assignment.dueAt && assignment.dueAt - now < 36 * 3600_000;
              return (
                <button key={`${assignment.courseId}:${assignment.id}`} type="button" role="option" aria-selected={isSelected} data-id={assignment.id} tabIndex={isSelected || (!state.selectedId && assignment === visible[0]) ? 0 : -1} className={`assignment-row ${isSelected ? 'is-selected' : ''}`} onClick={() => state.select(assignment.id)}>
                  <span className={`status-glyph ${meta.tone}`} title={meta.label}><Icon name={meta.icon} size={15} /></span>
                  <span className="assignment-main">
                    <span className="assignment-title">{assignment.title}</span>
                    <span className="assignment-sub">{shortCourseName(assignment.courseName)}{assignment.section ? ` · ${assignment.section}` : ''}</span>
                  </span>
                  <span className="assignment-when">
                    <span className={`when-primary ${dueSoon && !assignment.notNeeded ? 'is-soon' : ''}`}>{assignment.notNeeded ? 'Not needed' : assignment.status === 'graded' && assignment.grade ? `${assignment.grade}${assignment.points ? ` / ${assignment.points}` : ''}` : assignment.status === 'submitted' ? 'Submitted' : relativeDue(assignment.dueAt, now)}</span>
                    <span className="when-secondary">{assignment.dueAt ? new Date(assignment.dueAt).toLocaleDateString('en-US', { month: 'short', day: 'numeric' }) : '—'}</span>
                  </span>
                </button>
              );
            })}
            {visible.length === 0 && (filter === 'notneeded' && !query && course === 'all'
              ? <div className="empty-state"><Icon name="eye-off" size={23} /><strong>No assignments marked as not needed</strong><span>Mark a notice that needs no submission from its detail pane.</span></div>
              : <div className="empty-state"><Icon name={filter === 'todo' ? 'check-circle' : 'search-x'} size={23} /><strong>{filter === 'todo' && !query && course === 'all' ? 'Nothing left to hand in' : 'No assignments match'}</strong><span>{filter === 'todo' && !query && course === 'all' ? 'Every open assignment has been submitted.' : 'Change the filter, course or search.'}</span></div>)}
          </div>
          {selected ? <AssignmentDetail key={`${selected.courseId}:${selected.id}`} assignment={selected} state={state} now={now} /> : <aside className="assignment-detail is-empty"><div className="empty-state"><Icon name="submit" size={23} /><strong>No assignment selected</strong><span>Choose an assignment from the list.</span></div></aside>}
        </div>
      </Surface>
    </section>
  );
}

function AssignmentDetail({ assignment, state, now }: { assignment: Assignment; state: SubmissionsState; now: number }) {
  const meta = statusMeta(assignment);
  const [confirming, setConfirming] = useState(false);
  const busy = Boolean(state.step && state.step !== 'done' && state.step !== 'failed');
  const totalBytes = state.files.reduce((sum, f) => sum + f.size, 0);
  const facts: Array<{ label: string; value: string; icon: IconName; tone?: string }> = [
    { label: 'Due', value: assignment.dueAt ? `${absoluteDue(assignment)} · ${relativeDue(assignment.dueAt, now)}` : absoluteDue(assignment), icon: 'calendar', tone: assignment.status === 'overdue' && !assignment.notNeeded ? 'is-late' : undefined },
    { label: 'Points', value: assignment.points || '—', icon: 'gauge' },
    { label: 'Grade', value: assignment.grade ? `${assignment.grade}${assignment.points ? ` / ${assignment.points}` : ''}` : assignment.status === 'submitted' ? 'Not graded yet' : '—', icon: 'check-square' },
    { label: 'Last attempt', value: assignment.attemptAt || 'None', icon: 'clock' },
  ];

  return (
    <aside className="assignment-detail" data-testid="assignment-detail" aria-busy={busy}>
      <div className="detail-scroll">
        <header className="detail-head">
          <span className="detail-course">{shortCourseName(assignment.courseName)}</span>
          <h3>{assignment.title}</h3>
          <div className="detail-tags">
            <span className={`status-pill ${meta.tone}`}><Icon name={meta.icon} size={13} />{meta.label}</span>
            {assignment.section && <span className="detail-section">{assignment.section}</span>}
            {canMarkNotNeeded(assignment) && !assignment.notNeeded && !busy && <Action className="btn-ghost btn-compact detail-mark" data-testid="submission-not-needed" title="Mark as a notice that needs no submission. It leaves To do and Past due, and agents stop treating it as missing work." onClick={() => void state.setNotNeeded(assignment, true)}><Icon name="eye-off" size={13} /> Not needed</Action>}
          </div>
        </header>
        <dl className="detail-facts">
          {facts.map(fact => <div key={fact.label} className={fact.tone || ''}><dt><Icon name={fact.icon} size={13} />{fact.label}</dt><dd>{fact.value}</dd></div>)}
        </dl>
        {assignment.instructions && <section className="detail-block"><h4>Instructions</h4><p className="detail-instructions">{assignment.instructions}</p></section>}
        {assignment.assignmentFiles.length > 0 && <section className="detail-block"><h4>Assignment files</h4><ul className="file-chips">{assignment.assignmentFiles.map(name => <li key={name}><Icon name="paperclip" size={13} /><span className="ellipsis">{name}</span></li>)}</ul></section>}
        {assignment.submittedFiles.length > 0 && <section className="detail-block"><h4>Your submission</h4><ul className="file-chips is-submitted">{assignment.submittedFiles.map(name => <li key={name}><Icon name="check" size={13} /><span className="ellipsis">{name}</span></li>)}</ul></section>}
      </div>

      {state.step && state.step !== 'failed' && state.step !== 'done' && <SubmitProgress step={state.step} newAttempt={assignment.newAttempt} />}
      {state.result && !busy && <SubmitOutcome result={state.result} onDismiss={() => { state.setResult(null); state.setStep(null); }} />}

      {assignment.notNeeded && !busy && (
        <div className="composer composer-closed is-not-needed" data-testid="submission-not-needed-note">
          <Icon name="eye-off" size={15} />
          <span>Marked as not needed{assignment.notNeededAt ? ` on ${new Date(assignment.notNeededAt).toLocaleDateString('en-US', { month: 'short', day: 'numeric' })}` : ''}. Hidden from To do and Past due; agents treat it as a notice.</span>
          <Action className="btn-secondary btn-compact composer-closed-action" data-testid="submission-restore" onClick={() => void state.setNotNeeded(assignment, false)}><Icon name="refresh" size={13} /> Restore</Action>
        </div>
      )}
      {assignment.canSubmit && !assignment.notNeeded && !busy && !(state.result?.ok) && (
        <div className="composer" data-testid="submission-composer">
          {assignment.newAttempt && <p className="composer-note"><Icon name="info" size={13} /> Blackboard allows another attempt. Submitting adds a new attempt; earlier ones are kept.</p>}
          {assignment.status === 'overdue' && <p className="composer-note is-late"><Icon name="warning" size={13} /> The due date has passed. Blackboard still accepts the upload, marked as late.</p>}
          {state.files.length > 0 && (
            <ul className="picked-files" aria-label="Files to submit">
              {state.files.map(file => <li key={file.path} title={file.path}><Icon name="file" size={14} /><span className="ellipsis">{file.name}</span><span className="mono">{formatBytes(file.size)}</span><Action className="icon-button" aria-label={`Remove ${file.name}`} onClick={() => state.removeFile(file.path)}><Icon name="x" size={13} /></Action></li>)}
            </ul>
          )}
          <div className="composer-row">
            <Action className={state.files.length ? 'btn-ghost btn-compact' : 'btn-secondary drop-target'} data-testid="submission-choose" onClick={state.chooseFiles}><Icon name="paperclip" size={15} /> {state.files.length ? 'Add files' : 'Choose files to submit'}</Action>
          </div>
          {state.files.length > 0 && <label className="comment-field"><span className="sr-only">Comment for the teacher</span><textarea rows={2} placeholder="Comment for the teacher (optional)" value={state.comment} onChange={event => state.setComment(event.target.value)} /></label>}
          <div className="composer-actions">
            <span className="composer-summary">{state.files.length ? `${state.files.length} file${state.files.length === 1 ? '' : 's'} · ${formatBytes(totalBytes)}` : 'No files chosen'}</span>
            <Action className="btn-primary" data-testid="submission-submit" disabled={state.files.length === 0} onClick={() => setConfirming(true)}><Icon name="send" size={15} /> Submit</Action>
          </div>
        </div>
      )}
      {!assignment.canSubmit && !assignment.notNeeded && !state.result && <div className="composer composer-closed"><Icon name={assignment.status === 'unavailable' ? 'lock' : 'check-circle'} size={15} /><span>{assignment.status === 'unavailable' ? 'Blackboard is not accepting submissions for this assignment.' : 'Submitted. Blackboard allows no further attempts.'}</span></div>}

      {confirming && (
        <div className="modal-overlay" role="dialog" aria-modal="true" data-testid="submission-confirm" onClick={() => setConfirming(false)}>
          <Surface className="modal-card panel" onClick={event => event.stopPropagation()}>
            <div className="surface-intro"><div><h2>Submit to Blackboard?</h2><p>{assignment.title} · {shortCourseName(assignment.courseName)}</p></div></div>
            <ul className="picked-files is-static">{state.files.map(file => <li key={file.path}><Icon name="file" size={14} /><span className="ellipsis">{file.name}</span><span className="mono">{formatBytes(file.size)}</span></li>)}</ul>
            <p className="field-help">{assignment.newAttempt ? 'This adds a new attempt. ' : ''}A submitted attempt cannot be withdrawn; only the teacher can clear it on Blackboard.</p>
            <div className="btn-row">
              <Action className="btn-primary" autoFocus data-testid="submission-confirm-submit" onClick={() => { setConfirming(false); void state.submit(assignment); }}><Icon name="send" size={16} /> Submit {state.files.length} file{state.files.length === 1 ? '' : 's'}</Action>
              <Action className="btn-ghost" onClick={() => setConfirming(false)}>Cancel</Action>
            </div>
          </Surface>
        </div>
      )}
    </aside>
  );
}

const STEPS: Array<{ id: SubmitStep; label: string }> = [
  { id: 'connect', label: 'Open the assignment' },
  { id: 'upload', label: 'Upload files' },
  { id: 'verify', label: 'Confirm with Blackboard' },
];

function SubmitProgress({ step, newAttempt }: { step: SubmitStep; newAttempt: boolean }) {
  const order = (s: SubmitStep) => (s === 'attempt' ? 0 : STEPS.findIndex(x => x.id === s));
  const current = order(step);
  return (
    <div className="submit-progress" aria-live="polite" data-testid="submission-progress">
      {STEPS.map((item, index) => {
        const state = index < current ? 'done' : index === current ? 'current' : 'todo';
        return <div key={item.id} className={`submit-step is-${state}`}><span className="step-mark">{state === 'done' ? <Icon name="check" size={12} /> : state === 'current' ? <span className="spinner" /> : index + 1}</span><span>{item.id === 'connect' && newAttempt ? 'Start a new attempt' : item.label}</span></div>;
      })}
    </div>
  );
}

function SubmitOutcome({ result, onDismiss }: { result: SubmitResult; onDismiss: () => void }) {
  const good = result.ok && result.verified;
  return (
    <div className={`submit-outcome ${good ? 'is-good' : result.ok ? 'is-warn' : 'is-bad'}`} role="status" data-testid="submission-result">
      <span className="outcome-icon"><Icon name={good ? 'check-circle' : result.ok ? 'warning' : 'x-circle'} size={20} /></span>
      <div className="outcome-copy">
        <strong>{good ? 'Submitted and verified' : result.ok ? 'Submitted, please check' : 'Not submitted'}</strong>
        <span>{good ? `Blackboard recorded the attempt${result.attemptAt ? ` at ${result.attemptAt}` : ''}${result.submittedFiles?.length ? ` with ${result.submittedFiles.join(', ')}` : ''}.` : result.message}</span>
      </div>
      {!result.ok && <Action className="btn-ghost btn-compact" onClick={onDismiss}>Try again</Action>}
    </div>
  );
}
