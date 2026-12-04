import type { Assignment } from './components/Submissions';
export type DemoCourse = { id: string; name: string; url: string; path: string };

export type DemoFile = {
  name: string;
  url: string;
  courseName: string;
  sectionName: string;
  savePath: string;
  size?: number;
  fileType?: string;
};

const courseNames = [
  'ACCT 101 - Financial Accounting and Reporting',
  'ARCH 204 - History of East Asian Architecture',
  'BIOL 220 - Cellular Biology and Laboratory Methods',
  'CHEM 115 - General Chemistry: Structure and Reactivity',
  'COMP 312 - Distributed Systems and Cloud Computing',
  'ECON 201 - Microeconomics and Public Policy Analysis',
  'EDUC 301 - Learning Design for Digital Classrooms',
  'ENG 180 - Academic Writing and Research Communication',
  'FIN 330 - Corporate Finance, Valuation and Risk',
  'HIST 242 - Modern China: Society, Culture and Change',
  'INFO 205 - Information Architecture and User Experience',
  'LAW 110 - Legal Systems, Reasoning and Public Institutions',
  'MATH 241 - Applied Statistics for Social Research',
  'MKT 208 - Consumer Behaviour and Brand Strategy',
  'PHYS 130 - Physics of Materials and Everyday Systems',
  'PSYC 210 - Cognitive Psychology and Human Memory',
  'STAT 305 - Data Analysis with Regression Models',
  'WRIT 410 - Capstone Seminar: Evidence, Argument and Style',
];

export const DEMO_COURSES: DemoCourse[] = courseNames.map((name, index) => ({
  id: `demo-course-${index + 1}`,
  name,
  url: `https://blackboard.invalid/course/${index + 1}`,
  path: name.toLowerCase().replace(/[^a-z0-9]+/g, '-'),
}));

const fileSeeds = [
  { name: 'Week 01 - Orientation and assessment guide.pdf', type: 'PDF', size: 812_000 },
  { name: 'Week 02 - Core reading notes and lecture slides.pptx', type: 'PPTX', size: 2_640_000 },
  { name: 'Week 03 - Seminar questions and preparation worksheet.docx', type: 'DOCX', size: 428_000 },
  { name: 'Week 04 - Required articles and annotated bibliography.pdf', type: 'PDF', size: 1_340_000 },
  { name: 'Week 05 - Midterm review examples and marking rubric.pdf', type: 'PDF', size: 3_120_000 },
  { name: 'Week 06 - Group project brief and submission checklist.docx', type: 'DOCX', size: 618_000 },
  { name: 'Week 07 - Workshop data set and analysis template.xlsx', type: 'XLSX', size: 1_080_000 },
  { name: 'Week 08 - Reference pack for final presentation.pptx', type: 'PPTX', size: 4_280_000 },
];

export const DEMO_FILES: DemoFile[] = DEMO_COURSES.slice(0, 9).flatMap((course, courseIndex) =>
  fileSeeds.map((seed, fileIndex) => ({
    ...seed,
    url: `https://blackboard.invalid/file/${courseIndex + 1}/${fileIndex + 1}`,
    courseName: course.name,
    sectionName: fileIndex % 2 === 0 ? 'Course Materials' : 'Assessment and Submission Resources',
    savePath: `C:\\Users\\demo\\Downloads\\Blackbox\\${course.path}`,
  })),
);

export const DEMO_SUMMARY = {
  coursesDiscovered: DEMO_COURSES.length,
  coursesSelected: 9,
  filesDiscovered: DEMO_FILES.length,
  filesSelected: DEMO_FILES.length,
  filesDownloaded: 58,
  filesSkipped: 9,
  filesRejected: 0,
  filesFailed: 5,
  instructionCoursesSelected: 9,
  instructionsDiscovered: 42,
  instructionsDownloaded: 42,
  instructionWarnings: [],
  failedFiles: [
    { name: 'Week 04 - Required articles and annotated bibliography.pdf', reason: 'Server did not return the file body' },
    { name: 'Week 07 - Workshop data set and analysis template.xlsx', reason: 'Timed out after 3 attempts' },
  ],
};

export const DEMO_DOCTOR_ROWS = [
  { status: 'pass' as const, message: 'Electron runtime available (offline demo)' },
  { status: 'pass' as const, message: 'GUI build output is present' },
  { status: 'pass' as const, message: 'Automation browser available', required: false },
  { status: 'pass' as const, message: 'Application settings available' },
  { status: 'pass' as const, message: 'Blackboard credentials configured' },
  { status: 'pass' as const, message: 'Download directory writable' },
  { status: 'pass' as const, message: 'Log directory writable' },
  { status: 'pass' as const, message: 'Database directory writable' },
  { status: 'warn' as const, message: 'Blackboard reachability not checked in offline demo', required: false },
  { status: 'warn' as const, message: 'Login test not run in offline demo', required: false },
];

export const DEMO_AGENT_STATUS = {
  configured: true,
  busy: false,
  downloadDir: 'C:\\Users\\demo\\Downloads\\Blackbox',
  harnessInstalled: false,
  harnessSkillPath: 'C:\\Users\\demo\\.agents\\skills\\blackbox',
  agentSubmissions: false,
  mcp: { command: 'C:\\Users\\demo\\AppData\\Local\\Blackbox\\blackbox.exe', args: ['--mcp'], name: 'blackbox' },
};

export const DEMO_AGENT_OUTPUT = {
  manifestPath: 'C:\\Users\\demo\\Downloads\\Blackbox\\agent-export\\manifest.json',
  courses: 9,
  items: 42,
  attachments: 72,
  downloadedFiles: 0,
  warnings: [],
};

const day = 86_400_000;
const demoNow = Date.now();
const assignment = (id: string, courseId: string, courseName: string, title: string, status: Assignment['status'], dueOffsetDays: number, extra: Partial<Assignment> = {}): Assignment => {
  const dueAt = Math.round((demoNow + dueOffsetDays * day) / 60_000) * 60_000;
  return {
    id, courseId, courseName, section: 'Content', title, url: '', status,
    canSubmit: status === 'open' || status === 'overdue' || status === 'draft', newAttempt: false,
    due: new Date(dueAt).toLocaleString('en-US'), dueAt, points: '10', grade: null, attemptAt: null,
    submittedFiles: [], assignmentFiles: [], instructions: '', ...extra,
  };
};

/** Offline demo assignments for the Submissions screens. */
export const DEMO_ASSIGNMENTS: Assignment[] = [
  assignment('_a1', '_c1', 'ENG 180 - Academic Writing and Research Communication', 'Synthesis essay: final draft', 'open', 1.2, { section: 'Content / Unit 4', points: '20', instructions: 'Submit the complete synthesis essay in MLA format. Use at least three of the provided sources and include a works-cited page.', assignmentFiles: ['Synthesis prompt.pdf', 'Source pack.docx'] }),
  assignment('_a2', '_c2', 'STAT 305 - Data Analysis with Regression Models', 'Problem set 7: residual analysis', 'open', 2.6, { section: 'Content / Homework', instructions: 'Complete questions 3, 7 and 12 from chapter 9. Show every step of the residual diagnostics.' }),
  assignment('_a3', '_c3', 'PHYS 130 - Physics of Materials and Everyday Systems', 'Lab report: thermal expansion', 'draft', 4.1, { section: 'Content / Labs', points: '25', instructions: 'Upload the report with data tables and the uncertainty analysis.' }),
  assignment('_a4', '_c4', 'COMP 312 - Distributed Systems and Cloud Computing', 'Design document: consensus service', 'open', 6.4, { section: 'Content / Project', points: '30', instructions: 'Describe the replication protocol, failure handling and test plan.' }),
  assignment('_a5', '_c2', 'STAT 305 - Data Analysis with Regression Models', 'Problem set 6: multiple regression', 'overdue', -2.2, { section: 'Content / Homework' }),
  assignment('_a6', '_c1', 'ENG 180 - Academic Writing and Research Communication', 'Rhetorical analysis outline', 'submitted', -1.1, { attemptAt: '12/2/26 9:34 AM', submittedFiles: ['Rhetorical analysis outline.docx'], instructions: 'Outline the claim, evidence and reasoning of the assigned speech.' }),
  assignment('_a7', '_c3', 'PHYS 130 - Physics of Materials and Everyday Systems', 'Problem set: waves and sound', 'graded', -6, { grade: '9', attemptAt: '11/27/26 10:12 PM', submittedFiles: ['Waves problem set.pdf'], instructions: 'Answer all free-response questions.' }),
  assignment('_a8', '_c4', 'COMP 312 - Distributed Systems and Cloud Computing', 'Lab 3: message queues', 'graded', -11, { grade: '28', points: '30', attemptAt: '11/22/26 6:40 PM', submittedFiles: ['lab3.zip'], newAttempt: true, canSubmit: true }),
  assignment('_a9', '_c1', 'ENG 180 - Academic Writing and Research Communication', 'Argument essay', 'graded', -18, { grade: '18', points: '20', attemptAt: '11/15/26 8:02 PM', submittedFiles: ['Argument essay.docx'] }),
  assignment('_a10', '_c2', 'STAT 305 - Data Analysis with Regression Models', 'Problem set 5: inference for slope', 'graded', -9, { grade: '10', attemptAt: '11/24/26 7:55 AM', submittedFiles: ['PS5.pdf'] }),
];
