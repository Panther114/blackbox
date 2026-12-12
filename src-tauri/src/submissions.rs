//! Assignment submissions: find the upload assignments in each course, read
//! their submission state, and hand in files the way Blackboard's own upload
//! page does (a multipart POST to `uploadAssignment?action=submit`, verified by
//! reading the assignment page again afterwards).

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use futures_util::stream::{self, StreamExt};
use regex::Regex;
use scraper::{ElementRef, Html, Selector};
use serde::Serialize;
use serde_json::{json, Value};
use tokio_util::sync::CancellationToken;

use crate::blackboard::{describe, BbClient};
use crate::downloader::Emit;
use crate::model::{BlockedCourse, Course};
use crate::parse::{parse_courses, parse_subfolders};
use crate::pipeline::{Credentials, Pipeline};
use crate::timeutil::now_millis;

/// Blackboard China shows times in China Standard Time.
const SITE_UTC_OFFSET_MS: i64 = 8 * 3_600_000;
const MAX_FOLDER_DEPTH: usize = 8;
/// Blackboard refuses attachment names longer than this.
const MAX_FILE_NAME: usize = 125;
const PAGE_CONCURRENCY: usize = 6;
const COURSE_CONCURRENCY: usize = 3;

fn sel(css: &str) -> Selector {
    Selector::parse(css).unwrap_or_else(|_| panic!("invalid selector: {css}"))
}

fn squash(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Visible text only: Blackboard inlines `<script>` blocks inside item details.
fn text_of(element: ElementRef) -> String {
    let mut out = String::new();
    for node in element.descendants() {
        if let Some(text) = node.value().as_text() {
            let hidden = node.ancestors().filter_map(ElementRef::wrap).take_while(|e| e.id() != element.id()).any(|e| matches!(e.value().name(), "script" | "style" | "noscript" | "template"));
            if !hidden {
                out.push_str(text);
                out.push(' ');
            }
        }
    }
    squash(&out)
}

/// Blackboard's fallback text when an item has no description; the files are listed separately.
fn lists_only_files(text: &str) -> bool {
    text.starts_with("Attached Files:") || text.starts_with("附件")
}

fn absolute(href: &str, base: &str) -> String {
    let href = href.trim();
    if href.starts_with("http") {
        href.to_string()
    } else if href.starts_with('/') {
        format!("{base}{href}")
    } else {
        format!("{base}/{href}")
    }
}

fn query_value(url: &str, key: &str) -> Option<String> {
    let pattern = Regex::new(&format!(r"[?&]{}=([^&#]*)", regex::escape(key))).ok()?;
    pattern.captures(url).map(|c| c[1].to_string()).filter(|v| !v.is_empty())
}

/// The address Blackboard uses for an assignment's upload or review page.
pub fn assignment_url(base: &str, course_id: &str, content_id: &str) -> String {
    format!("{base}/webapps/assignment/uploadAssignment?content_id={content_id}&course_id={course_id}&group_id=&mode=view")
}

// ---------------------------------------------------------------------------
// Dates
// ---------------------------------------------------------------------------

fn days_from_civil(year: i64, month: u32, day: u32) -> i64 {
    let y = if month <= 2 { year - 1 } else { year };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let m = month as i64;
    let doy = (153 * (if m > 2 { m - 3 } else { m + 9 }) + 2) / 5 + day as i64 - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

fn month_number(name: &str) -> Option<u32> {
    const MONTHS: [&str; 12] = ["jan", "feb", "mar", "apr", "may", "jun", "jul", "aug", "sep", "oct", "nov", "dec"];
    let lower = name.to_lowercase();
    MONTHS.iter().position(|m| lower.starts_with(m)).map(|i| i as u32 + 1)
}

fn to_millis(year: i64, month: u32, day: u32, hour: u32, minute: u32, meridiem: Option<&str>) -> Option<i64> {
    if !(1..=12).contains(&month) || !(1..=31).contains(&day) || minute > 59 {
        return None;
    }
    let mut hour = hour;
    match meridiem.map(|m| m.to_uppercase()) {
        Some(m) if m == "PM" && hour < 12 => hour += 12,
        Some(m) if m == "AM" && hour == 12 => hour = 0,
        _ => {}
    }
    if hour > 23 {
        return None;
    }
    let local = days_from_civil(year, month, day) * 86_400_000 + hour as i64 * 3_600_000 + minute as i64 * 60_000;
    Some(local - SITE_UTC_OFFSET_MS)
}

/// A Blackboard date as Unix milliseconds: "Friday, December 4, 2026 11:59 PM", "December 2, 2026 10:00 AM" or "12/2/26 9:34 AM".
pub fn parse_site_date(text: &str) -> Option<i64> {
    static LONG: std::sync::OnceLock<Regex> = std::sync::OnceLock::new();
    static SHORT: std::sync::OnceLock<Regex> = std::sync::OnceLock::new();
    static CHINESE: std::sync::OnceLock<Regex> = std::sync::OnceLock::new();
    let text = squash(text);
    let long = LONG.get_or_init(|| Regex::new(r"(?i)([A-Za-z]{3,9})\.? (\d{1,2}), (\d{4})(?:\D+?(\d{1,2}):(\d{2})(?::\d{2})?\s*(AM|PM)?)?").unwrap());
    if let Some(c) = long.captures(&text) {
        if let Some(month) = month_number(&c[1]) {
            let (hour, minute) = match (c.get(4), c.get(5)) {
                (Some(h), Some(m)) => (h.as_str().parse().ok()?, m.as_str().parse().ok()?),
                _ => (23, 59),
            };
            return to_millis(c[3].parse().ok()?, month, c[2].parse().ok()?, hour, minute, c.get(6).map(|m| m.as_str()));
        }
    }
    let short = SHORT.get_or_init(|| Regex::new(r"(?i)(\d{1,2})/(\d{1,2})/(\d{2,4})\s+(\d{1,2}):(\d{2})(?::\d{2})?\s*(AM|PM)?").unwrap());
    if let Some(c) = short.captures(&text) {
        let mut year: i64 = c[3].parse().ok()?;
        if year < 100 {
            year += 2000;
        }
        return to_millis(year, c[1].parse().ok()?, c[2].parse().ok()?, c[4].parse().ok()?, c[5].parse().ok()?, c.get(6).map(|m| m.as_str()));
    }
    let chinese = CHINESE.get_or_init(|| Regex::new(r"(\d{4})年(\d{1,2})月(\d{1,2})日\D*?(上午|下午)?\s*(\d{1,2}):(\d{2})").unwrap());
    if let Some(c) = chinese.captures(&text) {
        let meridiem = c.get(4).map(|m| if m.as_str() == "下午" { "PM" } else { "AM" });
        return to_millis(c[1].parse().ok()?, c[2].parse().ok()?, c[3].parse().ok()?, c[5].parse().ok()?, c[6].parse().ok()?, meridiem);
    }
    None
}

/// Labels Blackboard puts before the date an item was posted.
const PUBLISHED_LABELS: &str = r"posted on|date posted|created on|发布时间|发布日期|发布于|张贴时间";
/// Labels before the date an item was last changed.
const UPDATED_LABELS: &str = r"last edited|edited on|last modified|modified on|last updated|updated on|修改时间|更新时间|编辑于";

/// The first date in `text` that follows one of the `labels` (a regex alternation), as Unix milliseconds.
pub fn labeled_date(text: &str, labels: &str) -> Option<i64> {
    let pattern = Regex::new(&format!(r"(?i)(?:{labels})\s*[:：]?\s*(.{{1,90}})")).ok()?;
    let found = pattern.captures_iter(text).find_map(|c| parse_site_date(&c[1]));
    found
}

/// When Blackboard says an item was posted and last edited, from the item's visible text.
pub fn posted_dates(text: &str) -> (Option<i64>, Option<i64>) {
    (labeled_date(text, PUBLISHED_LABELS), labeled_date(text, UPDATED_LABELS))
}

/// Blackboard China's UTC offset in minutes (China Standard Time).
pub const SITE_UTC_OFFSET_MINUTES: i64 = SITE_UTC_OFFSET_MS / 60_000;

/// A site time as ISO 8601 with its offset: `2026-12-04T23:59:00+08:00`.
pub fn site_iso(millis: i64) -> String {
    crate::timeutil::iso_with_offset(millis, SITE_UTC_OFFSET_MINUTES)
}

// ---------------------------------------------------------------------------
// Content lists
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AssignmentLink {
    pub content_id: String,
    pub title: String,
    pub url: String,
    pub instructions: String,
    pub published_at: Option<i64>,
    pub updated_at: Option<i64>,
}

/// Upload assignments listed on a content page.
pub fn parse_assignment_links(html: &str, base: &str) -> Vec<AssignmentLink> {
    let document = Html::parse_document(html);
    let anchors = sel("a[href*=\"uploadAssignment\"]");
    let details = sel(".details");
    let authored = sel(".vtbegenerated");
    let mut seen = HashSet::new();
    let mut links = Vec::new();
    for anchor in document.select(&anchors) {
        let href = anchor.value().attr("href").unwrap_or("");
        let Some(content_id) = query_value(href, "content_id") else { continue };
        let title = text_of(anchor);
        if title.is_empty() || !seen.insert(content_id.clone()) {
            continue;
        }
        let item = anchor.ancestors().filter_map(ElementRef::wrap).find(|e| e.value().name() == "li" || e.value().classes().any(|c| c == "liItem"));
        // Prefer the authored text block; the details box also lists attached files.
        let instructions = item
            .and_then(|li| li.select(&details).next())
            .map(|d| d.select(&authored).next().map(text_of).unwrap_or_else(|| text_of(d)))
            .unwrap_or_default();
        let (published_at, updated_at) = item.map(|li| posted_dates(&text_of(li))).unwrap_or_default();
        links.push(AssignmentLink { content_id, title, url: absolute(&href.replace("&amp;", "&"), base), instructions, published_at, updated_at });
    }
    links
}

/// Content areas in a course menu (every `listContent.jsp` entry).
pub fn parse_content_areas(html: &str, base: &str) -> Vec<(String, String)> {
    let document = Html::parse_document(html);
    let anchors = sel("#courseMenuPalette_contents li a[href]");
    let span = sel("span[title]");
    let mut seen = HashSet::new();
    let mut areas = Vec::new();
    for anchor in document.select(&anchors) {
        let href = anchor.value().attr("href").unwrap_or("");
        if !href.contains("listContent.jsp") {
            continue;
        }
        let title = anchor.select(&span).next().and_then(|s| s.value().attr("title")).map(str::to_string).unwrap_or_else(|| text_of(anchor));
        let url = absolute(href, base);
        if !title.is_empty() && seen.insert(url.clone()) {
            areas.push((title, url));
        }
    }
    areas
}

// ---------------------------------------------------------------------------
// Assignment pages
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FormField {
    Text(String, String),
    /// The n-th picked local file.
    File(usize),
}

/// Blackboard's upload form: where it posts and the fields a browser would send, in page order.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct UploadForm {
    pub action: String,
    pub fields: Vec<(String, String)>,
    /// Where rows for newly picked files go (the end of the attached-files table).
    pub file_rows_at: usize,
    /// The file-picker prefix (`newFile`).
    pub picker: String,
    pub max_upload_bytes: Option<u64>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PageKind {
    /// The upload form: nothing submitted yet in this attempt.
    Upload(UploadForm),
    /// "Review Submission History": submitted. Carries the new-attempt link when more attempts are allowed.
    Review { new_attempt_url: Option<String> },
    /// Anything else (not available, past the deadline, an error); carries the page's message.
    Other(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AssignmentPage {
    pub kind: PageKind,
    pub title: String,
    pub due: Option<String>,
    pub due_at: Option<i64>,
    pub points: Option<String>,
    pub grade: Option<String>,
    pub attempt_at: Option<String>,
    pub submitted_files: Vec<String>,
    pub assignment_files: Vec<String>,
    pub instructions: String,
    pub draft: bool,
    /// Attempts Blackboard shows as submitted; none when the page is neither the upload nor the review page.
    pub attempt_count: Option<u32>,
}

fn is_login_page(html: &str) -> bool {
    html.contains("name=\"user_id\"") && html.contains("name=\"password\"")
}

/// Every field the browser's `new FormData(form)` would carry, and where newly picked files belong.
pub fn parse_upload_form(html: &str, base: &str) -> Option<UploadForm> {
    let document = Html::parse_document(html);
    let form = document.select(&sel("form#uploadAssignmentFormId, form[name=\"uploadAssignmentForm\"]")).next()?;
    let action = absolute(form.value().attr("action").unwrap_or("/webapps/assignment/uploadAssignment?action=submit"), base);
    let picker = {
        let found = Regex::new(r"(\w+)_FilePickerObject\s*=\s*new widget\.FilePicker").unwrap();
        found.captures(html).map(|c| c[1].to_string()).unwrap_or_else(|| "newFile".into())
    };
    let table_body_id = format!("{picker}_table_body");
    let mut fields = Vec::new();
    let mut table_start: Option<usize> = None;
    let mut table_end: Option<usize> = None;
    for element in form.descendants().filter_map(ElementRef::wrap) {
        let tag = element.value().name();
        if tag == "tbody" && element.value().attr("id") == Some(table_body_id.as_str()) {
            table_start = Some(fields.len());
            continue;
        }
        let in_table = element.ancestors().filter_map(ElementRef::wrap).any(|a| a.value().attr("id") == Some(table_body_id.as_str()));
        let Some(name) = element.value().attr("name").filter(|n| !n.is_empty()) else { continue };
        if element.value().attr("disabled").is_some() {
            continue;
        }
        let value = match tag {
            "input" => {
                let kind = element.value().attr("type").unwrap_or("text").to_lowercase();
                if matches!(kind.as_str(), "button" | "submit" | "reset" | "image" | "file") {
                    continue;
                }
                if matches!(kind.as_str(), "checkbox" | "radio") && element.value().attr("checked").is_none() {
                    continue;
                }
                element.value().attr("value").unwrap_or(if kind == "checkbox" || kind == "radio" { "on" } else { "" }).to_string()
            }
            "textarea" => element.text().collect::<String>(),
            "select" => {
                let options: Vec<ElementRef> = element.select(&sel("option")).collect();
                let chosen = options.iter().find(|o| o.value().attr("selected").is_some()).or(options.first());
                match chosen {
                    Some(option) => option.value().attr("value").map(str::to_string).unwrap_or_else(|| text_of(*option)),
                    None => continue,
                }
            }
            _ => continue,
        };
        fields.push((name.to_string(), value));
        if in_table {
            table_end = Some(fields.len());
        }
    }
    let file_rows_at = table_end.or(table_start).unwrap_or(fields.len());
    let max_upload_bytes = Regex::new(r"FILE_MAX_UPLOAD_SIZE\s*=\s*(\d+)").unwrap().captures(html).and_then(|c| c[1].parse().ok());
    Some(UploadForm { action, fields, file_rows_at, picker, max_upload_bytes })
}

/// Read an assignment's upload or review page.
pub fn read_assignment_page(html: &str, base: &str) -> AssignmentPage {
    let document = Html::parse_document(html);
    let first_text = |css: &str| document.select(&sel(css)).next().map(text_of).filter(|t| !t.is_empty());
    let heading = first_text("#pageTitleText").unwrap_or_default();
    let title = heading.split_once(':').map(|(_, rest)| rest.trim().to_string()).filter(|_| heading.contains(':')).unwrap_or(heading.clone());

    let mut page = AssignmentPage { kind: PageKind::Other(String::new()), title, due: None, due_at: None, points: None, grade: None, attempt_at: None, submitted_files: Vec::new(), assignment_files: Vec::new(), instructions: String::new(), draft: false, attempt_count: None };

    if let Some(form) = parse_upload_form(html, base) {
        // Upload page: the metadata box holds "Due Date" and "Points Possible".
        for section in document.select(&sel(".metaSection")) {
            let label = section.select(&sel(".metaLabel")).next().map(text_of).unwrap_or_default().to_lowercase();
            let value = section.select(&sel(".metaField")).next().map(text_of).unwrap_or_default();
            if label.contains("due") && !value.is_empty() {
                page.due_at = parse_site_date(&value);
                page.due = Some(value);
            } else if label.contains("point") && !value.is_empty() {
                page.points = Some(value);
            }
        }
        page.instructions = first_text("li#instructions .vtbegenerated, #instructions .vtbegenerated").unwrap_or_default();
        page.assignment_files = document.select(&sel("li#assignmentFiles a, #assignmentFiles a")).map(text_of).filter(|t| !t.is_empty()).collect();
        page.draft = form.fields.iter().any(|(name, value)| name == "attempt_id" && !value.trim().is_empty());
        page.attempt_count = Some(0);
        page.kind = PageKind::Upload(form);
        return page;
    }

    if document.select(&sel("#currentAttempt, #aggregateGradeContainer")).next().is_some() || heading.to_lowercase().contains("review submission") {
        let info = document.select(&sel("#assignmentInfo")).next();
        if let Some(info) = info {
            let children: Vec<ElementRef> = info.children().filter_map(ElementRef::wrap).collect();
            for (index, child) in children.iter().enumerate() {
                if child.value().name() != "h3" {
                    continue;
                }
                let label = text_of(*child).to_lowercase();
                let next = children.get(index + 1);
                if label.contains("due") {
                    if let Some(value) = next.map(|n| text_of(*n)).filter(|v| !v.is_empty()) {
                        page.due_at = parse_site_date(&value);
                        page.due = Some(value);
                    }
                } else if label.contains("assignment files") {
                    if let Some(list) = next {
                        page.assignment_files = list.select(&sel("a")).map(text_of).filter(|t| !t.is_empty()).collect();
                    }
                }
            }
        }
        let grade = document.select(&sel("#aggregateGrade")).next().and_then(|g| g.value().attr("value")).map(|v| v.trim().to_string()).unwrap_or_default();
        let possible = first_text("#aggregateGrade_pointsPossible").unwrap_or_default();
        page.points = Some(possible.trim_start_matches('/').trim().to_string()).filter(|p| !p.is_empty());
        if !grade.is_empty() && grade != "-" {
            page.grade = Some(grade);
        }
        page.attempt_at = first_text("#currentAttempt_label .dateStamp, #currentAttempt_header .dateStamp");
        page.submitted_files = document.select(&sel("#currentAttempt_submissionList a.attachment, #currentAttempt_submissionList li > a")).map(text_of).filter(|t| !t.is_empty()).collect();
        page.submitted_files.dedup();
        page.instructions = first_text("#instructionId .vtbegenerated, #instructionId").unwrap_or_default();
        let new_attempt = Regex::new(r#"(/webapps/assignment/uploadAssignment\?action=newAttempt[^'"\s]*)"#).unwrap();
        let new_attempt_url = new_attempt.captures(html).map(|c| absolute(&c[1].replace("&amp;", "&"), base));
        // The attempt picker lists every attempt; a page without one shows only the current attempt.
        let listed = document.select(&sel("select[id*=\"ttempt\"] option, select[name*=\"ttempt\"] option, #attemptsList li, .attemptsList li")).filter(|e| !text_of(*e).is_empty()).count() as u32;
        page.attempt_count = Some(listed.max(1));
        page.kind = PageKind::Review { new_attempt_url };
        return page;
    }

    let message = first_text("#inlineReceipt_bad, .receipt, #bbNG\\.receiptTag_content, #containerdiv").map(|t| t.chars().take(300).collect()).unwrap_or_default();
    page.kind = PageKind::Other(message);
    page
}

/// The fields of a submit request: the page's own fields, one row per picked file, then the files.
pub fn submission_fields(form: &UploadForm, file_names: &[String], comment: &str, text: &str) -> Vec<FormField> {
    let picker = &form.picker;
    let mut fields: Vec<FormField> = Vec::new();
    for (index, (name, value)) in form.fields.iter().enumerate() {
        if index == form.file_rows_at {
            fields.extend(file_rows(picker, file_names));
        }
        let value = match name.as_str() {
            "dispatch" => "submit".to_string(),
            "student_commentstext" if !comment.trim().is_empty() => comment.to_string(),
            "studentSubmission.text" if !text.trim().is_empty() => text.to_string(),
            _ => value.clone(),
        };
        fields.push(FormField::Text(name.clone(), value));
    }
    if form.file_rows_at >= form.fields.len() {
        fields.extend(file_rows(picker, file_names));
    }
    if !fields.iter().any(|f| matches!(f, FormField::Text(n, _) if n == "dispatch")) {
        fields.push(FormField::Text("dispatch".into(), "submit".into()));
    }
    // The page's script appends a marker input before posting with XHR, then the picked files.
    fields.push(FormField::Text(format!("{picker}filePickerLastInput"), "dummyValue".into()));
    fields.extend((0..file_names.len()).map(FormField::File));
    fields
}

fn file_rows(picker: &str, file_names: &[String]) -> Vec<FormField> {
    let mut rows = Vec::new();
    for name in file_names {
        for (suffix, value) in [("attachmentType", "L"), ("fileId", "new"), ("artifactFileId", "undefined"), ("artifactType", "undefined"), ("artifactTypeResourceKey", "undefined")] {
            rows.push(FormField::Text(format!("{picker}_{suffix}"), value.into()));
        }
        rows.push(FormField::Text(format!("{picker}_linkTitle"), name.clone()));
    }
    rows
}

/// Compare file names the way Blackboard stores them (it replaces unusual characters).
fn same_file_name(a: &str, b: &str) -> bool {
    let key = |s: &str| s.chars().filter(|c| c.is_alphanumeric()).flat_map(char::to_lowercase).collect::<String>();
    key(a) == key(b)
}

fn mime_for(name: &str) -> &'static str {
    match name.rsplit('.').next().unwrap_or("").to_lowercase().as_str() {
        "pdf" => "application/pdf",
        "doc" => "application/msword",
        "docx" => "application/vnd.openxmlformats-officedocument.wordprocessingml.document",
        "ppt" => "application/vnd.ms-powerpoint",
        "pptx" => "application/vnd.openxmlformats-officedocument.presentationml.presentation",
        "xls" => "application/vnd.ms-excel",
        "xlsx" => "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet",
        "txt" => "text/plain",
        "rtf" => "application/rtf",
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "gif" => "image/gif",
        "zip" => "application/zip",
        "mp4" => "video/mp4",
        "mp3" => "audio/mpeg",
        "pages" => "application/vnd.apple.pages",
        "key" => "application/vnd.apple.keynote",
        "numbers" => "application/vnd.apple.numbers",
        _ => "application/octet-stream",
    }
}

// ---------------------------------------------------------------------------
// The scan and the submission
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct Assignment {
    pub id: String,
    pub course_id: String,
    pub course_name: String,
    pub section: String,
    pub title: String,
    pub url: String,
    /// open | overdue | draft | submitted | graded | unavailable
    pub status: String,
    pub can_submit: bool,
    /// Submitting starts a new attempt (the assignment allows more than one).
    pub new_attempt: bool,
    pub due: Option<String>,
    pub due_at: Option<i64>,
    pub points: Option<String>,
    pub grade: Option<String>,
    pub attempt_at: Option<String>,
    pub submitted_files: Vec<String>,
    pub assignment_files: Vec<String>,
    pub instructions: String,
    /// When Blackboard says the assignment was posted and last edited (ISO 8601 with the site's offset); none when it does not show it.
    pub published_at: Option<String>,
    pub updated_at: Option<String>,
    /// Submitted attempts Blackboard shows; none when the page could not be read.
    pub attempt_count: Option<u32>,
}

pub fn status_for(page: &AssignmentPage, now: i64) -> (&'static str, bool, bool) {
    match &page.kind {
        PageKind::Upload(_) if page.draft => ("draft", true, false),
        PageKind::Upload(_) if page.due_at.is_some_and(|due| due < now) => ("overdue", true, false),
        PageKind::Upload(_) => ("open", true, false),
        PageKind::Review { new_attempt_url } => (if page.grade.is_some() { "graded" } else { "submitted" }, new_attempt_url.is_some(), new_attempt_url.is_some()),
        PageKind::Other(_) => ("unavailable", false, false),
    }
}

#[derive(Debug)]
pub struct LocalFile {
    pub name: String,
    pub bytes: Vec<u8>,
}

/// Read and check the files the way the upload page would.
pub fn read_local_files(paths: &[PathBuf], max_bytes: Option<u64>) -> Result<Vec<LocalFile>, String> {
    if paths.is_empty() {
        return Err("Choose at least one file to submit.".into());
    }
    let mut names = HashSet::new();
    let mut files = Vec::new();
    for path in paths {
        let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).ok_or_else(|| format!("Not a file: {}", path.display()))?;
        let bytes = std::fs::read(path).map_err(|e| format!("{name} could not be read: {e}"))?;
        if bytes.is_empty() {
            return Err(format!("{name} is empty. Blackboard does not accept empty files."));
        }
        if name.chars().count() > MAX_FILE_NAME {
            return Err(format!("{name} has a name longer than {MAX_FILE_NAME} characters. Rename it and try again."));
        }
        if let Some(limit) = max_bytes {
            if bytes.len() as u64 > limit {
                return Err(format!("{name} is larger than the Blackboard upload limit."));
            }
        }
        if !names.insert(name.to_lowercase()) {
            return Err(format!("Two files are named {name}. Rename one of them."));
        }
        files.push(LocalFile { name, bytes });
    }
    Ok(files)
}

pub struct Submissions {
    emit: Emit,
    /// Folder of the lock shared with other Blackbox processes; none in unit tests.
    lock_dir: Option<PathBuf>,
    client: tokio::sync::Mutex<Option<BbClient>>,
    cancel: Mutex<CancellationToken>,
    busy: Mutex<bool>,
}

struct BusyGuard<'a>(&'a Mutex<bool>, #[allow(dead_code)] Option<std::fs::File>, Option<PathBuf>);
impl Drop for BusyGuard<'_> {
    fn drop(&mut self) {
        if let Some(dir) = &self.2 {
            crate::activity::end(dir, crate::runlock::SUBMISSIONS_LOCK);
        }
        *self.0.lock().unwrap() = false;
    }
}

fn http_error(error: reqwest::Error) -> String {
    describe(error)
}

impl Submissions {
    pub fn new(emit: Emit) -> Self {
        Self { emit, lock_dir: None, client: tokio::sync::Mutex::new(None), cancel: Mutex::new(CancellationToken::new()), busy: Mutex::new(false) }
    }

    /// Share the submission lock with other Blackbox processes through a file in `dir`.
    pub fn locked_in(mut self, dir: &Path) -> Self {
        self.lock_dir = Some(dir.to_path_buf());
        self
    }

    pub fn busy(&self) -> bool {
        *self.busy.lock().unwrap() || self.lock_dir.as_deref().is_some_and(|dir| crate::runlock::is_held(dir, crate::runlock::SUBMISSIONS_LOCK))
    }

    fn begin(&self, operation: &str) -> Result<BusyGuard<'_>, String> {
        let mut busy = self.busy.lock().unwrap();
        if *busy {
            return Err("A submission scan or upload is already running. Try again when it finishes.".into());
        }
        let lock = match &self.lock_dir {
            Some(dir) => Some(crate::runlock::acquire(dir, crate::runlock::SUBMISSIONS_LOCK, "A submission scan or upload is already running in another Blackbox process (the app window or an agent). Try again when it finishes.")?),
            None => None,
        };
        *busy = true;
        if let Some(dir) = &self.lock_dir {
            crate::activity::begin(dir, crate::runlock::SUBMISSIONS_LOCK, operation);
        }
        Ok(BusyGuard(&self.busy, lock, self.lock_dir.clone()))
    }

    pub fn cancel(&self) -> Value {
        let running = *self.busy.lock().unwrap();
        if running {
            self.cancel.lock().unwrap().cancel();
        }
        json!({ "cancelled": running })
    }

    async fn fetch(client: &BbClient, url: &str) -> Result<(String, String), String> {
        let mut last = String::new();
        for attempt in 0..2 {
            if attempt > 0 {
                tokio::time::sleep(Duration::from_millis(600)).await;
            }
            match client.http().get(url).timeout(Duration::from_secs(60)).send().await {
                Ok(response) if response.status().is_success() => {
                    let final_url = response.url().to_string();
                    return response.text().await.map(|html| (final_url, html)).map_err(http_error);
                }
                Ok(response) => last = format!("HTTP {} for {url}", response.status().as_u16()),
                Err(error) => last = http_error(error),
            }
        }
        Err(last)
    }

    /// Scan every course that passes the course filter (or the courses in `only`) for upload assignments and their state.
    /// The result's `coverage` lists every course on the account with what happened to it; a cancelled scan
    /// returns what it finished, with `cancelled: true`.
    pub async fn scan(&self, pipeline: &Pipeline, credentials: &Credentials, blocked: &[BlockedCourse], filter: &str, only: &[String]) -> Result<Value, String> {
        let _guard = self.begin("Assignment scan")?;
        let token = CancellationToken::new();
        *self.cancel.lock().unwrap() = token.clone();
        (self.emit)("submissions:scan", json!({ "phase": "login", "completed": 0, "total": 0, "found": 0 }));
        let (client, portal) = tokio::select! {
            result = pipeline.sign_in(credentials) => result?,
            _ = token.cancelled() => return Err("Cancelled.".into()),
        };
        let blocked_ids: HashSet<&str> = blocked.iter().map(|c| c.id.as_str()).collect();
        let pattern = Regex::new(filter.trim()).ok().filter(|_| !filter.trim().is_empty());
        let mut coverage: Vec<Value> = Vec::new();
        let mut courses: Vec<Course> = Vec::new();
        let account = parse_courses(&portal, client.base_url());
        for course in &account {
            let skip = |status: &str, reason: &str| json!({ "id": course.id, "name": course.name, "status": status, "reason": reason, "assignments": 0 });
            if !only.is_empty() && !only.contains(&course.id) {
                coverage.push(skip("skipped", "Not requested."));
            } else if blocked_ids.contains(course.id.as_str()) {
                coverage.push(skip("blocked", "Blocked in Blackbox Settings."));
            } else if only.is_empty() && !pattern.as_ref().map_or(true, |p| p.is_match(&course.name)) {
                coverage.push(skip("skipped", "Excluded by the course filter in Blackbox Settings."));
            } else {
                courses.push(course.clone());
            }
        }
        for id in only.iter().filter(|id| !account.iter().any(|c| &c.id == *id)) {
            coverage.push(json!({ "id": id, "name": Value::Null, "status": "skipped", "reason": "Not a course on this account.", "assignments": 0 }));
        }
        let total = courses.len();
        (self.emit)("submissions:scan", json!({ "phase": "courses", "completed": 0, "total": total, "found": 0 }));

        let completed = Arc::new(Mutex::new((0usize, 0usize)));
        let now = now_millis();
        let results: Vec<(Course, CourseScan)> = stream::iter(courses.iter().cloned())
            .map(|course| {
                let (client, token, completed, emit) = (client.clone(), token.clone(), completed.clone(), self.emit.clone());
                async move {
                    let result = scan_course(&client, &course, &token, now).await;
                    let (done, found) = {
                        let mut state = completed.lock().unwrap();
                        state.0 += 1;
                        state.1 += result.assignments.len();
                        *state
                    };
                    emit("submissions:scan", json!({ "phase": "courses", "completed": done, "total": total, "found": found, "currentCourse": course.name }));
                    (course, result)
                }
            })
            .buffer_unordered(COURSE_CONCURRENCY)
            .collect()
            .await;
        let cancelled = token.is_cancelled();
        let mut assignments = Vec::new();
        let mut warnings = Vec::new();
        let fetched_at = crate::timeutil::iso_from_millis(now_millis());
        for (course, scan) in results {
            coverage.push(json!({
                "id": course.id, "name": course.name, "status": scan.status, "reason": scan.reason, "assignments": scan.assignments.len(),
                "contentAreas": scan.content_areas, "pagesRead": scan.pages_read, "pagesFailed": scan.pages_failed, "fetchedAt": fetched_at,
            }));
            assignments.extend(scan.assignments);
            warnings.extend(scan.warnings);
        }
        // Keep course order, then due date (soonest first) inside each course.
        let order: Vec<&str> = account.iter().map(|c| c.id.as_str()).collect();
        let position = |id: &str| order.iter().position(|o| *o == id).unwrap_or(usize::MAX);
        assignments.sort_by_key(|a| (position(&a.course_id), a.due_at.unwrap_or(i64::MAX)));
        coverage.sort_by_key(|c| position(c["id"].as_str().unwrap_or("")));
        *self.client.lock().await = Some(client);
        (self.emit)("submissions:scan", json!({ "phase": "done", "completed": total, "total": total, "found": assignments.len() }));
        Ok(json!({ "courses": courses, "assignments": assignments, "warnings": warnings, "scannedAt": now, "coverage": coverage, "cancelled": cancelled }))
    }

    /// A signed-in client: the one from the last scan, or a fresh sign-in.
    async fn client(&self, pipeline: &Pipeline, credentials: &Credentials, fresh: bool) -> Result<BbClient, String> {
        if !fresh {
            if let Some(client) = self.client.lock().await.clone() {
                return Ok(client);
            }
        }
        let (client, _) = pipeline.sign_in(credentials).await?;
        *self.client.lock().await = Some(client.clone());
        Ok(client)
    }

    /// The assignment page, signing in again when the old session has expired.
    async fn open_page(&self, pipeline: &Pipeline, credentials: &Credentials, url: &str) -> Result<(BbClient, String), String> {
        let client = self.client(pipeline, credentials, false).await?;
        if let Ok((final_url, html)) = Self::fetch(&client, url).await {
            if !final_url.contains("/webapps/login") && !is_login_page(&html) {
                return Ok((client, html));
            }
        }
        let client = self.client(pipeline, credentials, true).await?;
        let (final_url, html) = Self::fetch(&client, url).await?;
        if final_url.contains("/webapps/login") || is_login_page(&html) {
            return Err("Blackboard asked to sign in again. Check your credentials and retry.".into());
        }
        Ok((client, html))
    }

    fn step(&self, step: &str, detail: Value) {
        let mut payload = json!({ "step": step });
        if let (Some(target), Some(extra)) = (payload.as_object_mut(), detail.as_object()) {
            for (k, v) in extra {
                target.insert(k.clone(), v.clone());
            }
        }
        (self.emit)("submission:progress", payload);
    }

    /// Hand in files for one assignment and confirm that Blackboard recorded them.
    pub async fn submit(&self, pipeline: &Pipeline, credentials: &Credentials, request: &Value) -> Result<Value, String> {
        let field = |key: &str| request.get(key).and_then(Value::as_str).unwrap_or("").trim().to_string();
        let (course_id, content_id) = (field("courseId"), field("contentId"));
        if course_id.is_empty() || content_id.is_empty() {
            return Err("No assignment was chosen.".into());
        }
        let paths: Vec<PathBuf> = request.get("files").and_then(Value::as_array).map(|a| a.iter().filter_map(Value::as_str).map(PathBuf::from).collect()).unwrap_or_default();
        let comment = request.get("comment").and_then(Value::as_str).unwrap_or("").to_string();
        let dry_run = request.get("dryRun").and_then(Value::as_bool).unwrap_or(false);
        let allow_new_attempt = request.get("allowNewAttempt").and_then(Value::as_bool).unwrap_or(false);

        let _guard = self.begin("Assignment submission")?;
        // Read the files first: nothing is sent if one of them is unusable.
        let files = read_local_files(&paths, None)?;
        self.step("connect", json!({}));
        let base = pipeline.base_url().to_string();
        let view_url = assignment_url(&base, &course_id, &content_id);
        let (client, html) = self.open_page(pipeline, credentials, &view_url).await?;
        let page = read_assignment_page(&html, &base);
        let form = match page.kind.clone() {
            PageKind::Upload(form) => form,
            PageKind::Review { new_attempt_url: Some(url) } => {
                if !allow_new_attempt {
                    return Err("This assignment is already submitted. Confirm a new attempt to submit again.".into());
                }
                if dry_run {
                    return Ok(json!({ "dryRun": true, "newAttemptUrl": url, "title": page.title }));
                }
                self.step("attempt", json!({}));
                let (_, attempt_html) = Self::fetch(&client, &url).await?;
                match read_assignment_page(&attempt_html, &base).kind {
                    PageKind::Upload(form) => form,
                    _ => return Err("Blackboard did not open a new attempt for this assignment.".into()),
                }
            }
            PageKind::Review { new_attempt_url: None } => return Err("This assignment is already submitted and Blackboard allows no further attempts.".into()),
            PageKind::Other(message) => return Err(if message.is_empty() { "Blackboard is not accepting submissions for this assignment.".into() } else { format!("Blackboard is not accepting submissions for this assignment: {message}") }),
        };
        if let Some(limit) = form.max_upload_bytes {
            if let Some(big) = files.iter().find(|f| f.bytes.len() as u64 > limit) {
                return Err(format!("{} is larger than the Blackboard upload limit.", big.name));
            }
        }
        let names: Vec<String> = files.iter().map(|f| f.name.clone()).collect();
        let fields = submission_fields(&form, &names, &comment, "");

        if dry_run {
            let listed: Vec<Value> = fields
                .iter()
                .map(|f| match f {
                    FormField::Text(name, value) => json!({ "name": name, "value": if name.contains("nonce") || name.ends_with("text_f") { "(from page)".to_string() } else { value.chars().take(120).collect::<String>() } }),
                    FormField::File(i) => json!({ "name": format!("{}_LocalFile{i}", form.picker), "file": names[*i], "bytes": files[*i].bytes.len() }),
                })
                .collect();
            return Ok(json!({ "dryRun": true, "action": form.action, "title": page.title, "fields": listed }));
        }

        let total_bytes: usize = files.iter().map(|f| f.bytes.len()).sum();
        self.step("upload", json!({ "bytes": total_bytes, "files": names }));
        let mut multipart = reqwest::multipart::Form::new().percent_encode_noop();
        let mut owned: Vec<Option<LocalFile>> = files.into_iter().map(Some).collect();
        for item in &fields {
            multipart = match item {
                FormField::Text(name, value) => multipart.text(name.clone(), value.clone()),
                FormField::File(index) => {
                    let file = owned[*index].take().ok_or("A file was listed twice.")?;
                    let mime = mime_for(&file.name);
                    let part = reqwest::multipart::Part::bytes(file.bytes).file_name(file.name).mime_str(mime).map_err(|e| e.to_string())?;
                    multipart.part(format!("{}_LocalFile{index}", form.picker), part)
                }
            };
        }
        let response = client
            .http()
            .post(&form.action)
            .header("X-Requested-With", "XMLHttpRequest")
            .header("Accept", "application/json, text/javascript, */*; q=0.01")
            .header("Origin", base.clone())
            .header("Referer", view_url.clone())
            .multipart(multipart)
            .timeout(Duration::from_secs(600))
            .send()
            .await
            .map_err(http_error)?;
        let status = response.status().as_u16();
        let body = response.text().await.unwrap_or_default();
        let reply: Value = serde_json::from_str(&body).unwrap_or(Value::Null);
        let errors: Vec<String> = reply.get("errorMap").and_then(Value::as_object).map(|m| m.iter().map(|(k, v)| format!("{k} {}", v.as_str().unwrap_or(""))).collect()).unwrap_or_default();
        if !errors.is_empty() {
            return Err(format!("Blackboard rejected the submission: {}", errors.join("; ")));
        }
        let destination = reply.get("destinationUrl").and_then(Value::as_str).map(|u| absolute(u, &base));

        // Confirm by reading the assignment page again.
        self.step("verify", json!({}));
        tokio::time::sleep(Duration::from_millis(800)).await;
        let (_, after_html) = Self::fetch(&client, &view_url).await?;
        let after = read_assignment_page(&after_html, &base);
        let (state, can_submit, new_attempt) = status_for(&after, now_millis());
        let submitted = matches!(after.kind, PageKind::Review { .. });
        let matched: Vec<String> = names.iter().filter(|n| after.submitted_files.iter().any(|s| same_file_name(n, s))).cloned().collect();
        let verified = submitted && matched.len() == names.len();
        let message = if verified {
            "Blackboard recorded the submission.".to_string()
        } else if submitted {
            "Blackboard shows a submission, but not every file name matched. Check the assignment in Blackboard.".to_string()
        } else if status >= 400 {
            format!("Blackboard answered HTTP {status} and the assignment still shows no submission.")
        } else {
            "Blackboard did not record the submission. The assignment still shows the upload form.".to_string()
        };
        let result = json!({
            "ok": submitted,
            "verified": verified,
            "message": message,
            "status": state,
            "canSubmit": can_submit,
            "newAttempt": new_attempt,
            "attemptAt": after.attempt_at,
            "submittedFiles": after.submitted_files,
            "grade": after.grade,
            "receiptUrl": destination.unwrap_or(view_url),
        });
        self.step(if submitted { "done" } else { "failed" }, json!({ "verified": verified }));
        if submitted {
            Ok(result)
        } else {
            Err(message)
        }
    }
}

/// One course's part of an assignment scan.
pub struct CourseScan {
    pub assignments: Vec<Assignment>,
    pub warnings: Vec<String>,
    /// complete | partial | failed | skipped
    pub status: &'static str,
    pub reason: String,
    pub content_areas: usize,
    pub pages_read: usize,
    pub pages_failed: usize,
}

fn iso(millis: Option<i64>) -> Option<String> {
    millis.map(site_iso)
}

/// Walk one course's content areas for upload assignments and read each one's page.
async fn scan_course(client: &BbClient, course: &Course, token: &CancellationToken, now: i64) -> CourseScan {
    let base = client.base_url().to_string();
    let mut scan = CourseScan { assignments: Vec::new(), warnings: Vec::new(), status: "complete", reason: String::new(), content_areas: 0, pages_read: 0, pages_failed: 0 };
    if token.is_cancelled() {
        scan.status = "skipped";
        scan.reason = "Cancelled before this course was scanned.".into();
        return scan;
    }
    let course_html = match Submissions::fetch(client, &course.url).await {
        Ok((_, html)) => html,
        Err(error) => {
            scan.status = "failed";
            scan.reason = format!("The course page could not be opened: {error}");
            scan.warnings.push(format!("Could not open {}: {error}", course.name));
            return scan;
        }
    };
    let mut links: Vec<(AssignmentLink, String)> = Vec::new();
    let mut seen_ids = HashSet::new();
    let areas = parse_content_areas(&course_html, &base);
    scan.content_areas = areas.len();
    for (area, url) in areas {
        let mut visited = HashSet::from([url.clone()]);
        let mut stack = vec![(url, vec![area.clone()], 0usize)];
        while let Some((page_url, path, depth)) = stack.pop() {
            if token.is_cancelled() {
                scan.status = "partial";
                scan.reason = "Cancelled while this course was being scanned.".into();
                return scan;
            }
            let html = match Submissions::fetch(client, &page_url).await {
                Ok((_, html)) => html,
                Err(_) => {
                    scan.pages_failed += 1;
                    scan.warnings.push(format!("Could not open {} / {}", course.name, path.join(" / ")));
                    continue;
                }
            };
            scan.pages_read += 1;
            for link in parse_assignment_links(&html, &base) {
                if seen_ids.insert(link.content_id.clone()) {
                    links.push((link, path.join(" / ")));
                }
            }
            if depth + 1 >= MAX_FOLDER_DEPTH {
                continue;
            }
            for folder in parse_subfolders(&html, &base).into_iter().rev() {
                if visited.insert(folder.url.clone()) {
                    let mut next = path.clone();
                    next.push(folder.title.clone());
                    stack.push((folder.url, next, depth + 1));
                }
            }
        }
    }

    let course_id = crate::parse::extract_course_id(&course.url);
    let read: Vec<Option<(Assignment, bool)>> = stream::iter(links)
        .map(|(link, section)| {
            let (client, base, course, course_id) = (client.clone(), base.clone(), course.clone(), course_id.clone());
            async move {
                if token.is_cancelled() {
                    return None;
                }
                let course_of_link = query_value(&link.url, "course_id").unwrap_or(course_id);
                let url = assignment_url(&base, &course_of_link, &link.content_id);
                let (page, opened) = match Submissions::fetch(&client, &url).await {
                    Ok((_, html)) => (read_assignment_page(&html, &base), true),
                    Err(error) => (AssignmentPage { kind: PageKind::Other(error), title: link.title.clone(), due: None, due_at: None, points: None, grade: None, attempt_at: None, submitted_files: Vec::new(), assignment_files: Vec::new(), instructions: String::new(), draft: false, attempt_count: None }, false),
                };
                let (status, can_submit, new_attempt) = status_for(&page, now);
                let instructions = [&page.instructions, &link.instructions].into_iter().find(|text| !text.is_empty() && !lists_only_files(text)).cloned().unwrap_or_default();
                Some((
                    Assignment {
                        id: link.content_id.clone(),
                        course_id: course_of_link,
                        course_name: course.name.clone(),
                        section,
                        title: link.title.clone(),
                        url,
                        status: status.into(),
                        can_submit,
                        new_attempt,
                        due: page.due,
                        due_at: page.due_at,
                        points: page.points,
                        grade: page.grade,
                        attempt_at: page.attempt_at,
                        submitted_files: page.submitted_files,
                        assignment_files: page.assignment_files,
                        instructions: instructions.chars().take(1200).collect(),
                        published_at: iso(link.published_at),
                        updated_at: iso(link.updated_at),
                        attempt_count: page.attempt_count,
                    },
                    opened,
                ))
            }
        })
        .buffer_unordered(PAGE_CONCURRENCY)
        .collect()
        .await;
    for (assignment, opened) in read.into_iter().flatten() {
        if !opened {
            scan.pages_failed += 1;
            scan.warnings.push(format!("Could not open the assignment {} in {}", assignment.title, course.name));
        }
        scan.assignments.push(assignment);
    }
    if token.is_cancelled() {
        scan.status = "partial";
        scan.reason = "Cancelled while this course was being scanned.".into();
    } else if scan.content_areas == 0 {
        scan.status = "partial";
        scan.reason = "No content areas were found in the course menu, so no assignment pages were checked.".into();
    } else if scan.pages_failed > 0 {
        scan.status = "partial";
        scan.reason = format!("{} page(s) could not be opened; assignments on them may be missing.", scan.pages_failed);
    }
    scan
}

/// Paths picked in the file dialog, with their sizes for the UI.
pub fn describe_paths(paths: &[PathBuf]) -> Value {
    json!(paths
        .iter()
        .map(|p| json!({ "path": p, "name": p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default(), "size": std::fs::metadata(p).map(|m| m.len()).unwrap_or(0) }))
        .collect::<Vec<_>>())
}

pub fn is_file(path: &Path) -> bool {
    path.is_file()
}

#[cfg(test)]
mod tests {
    use super::*;

    const UPLOAD: &str = r#"<html><body><span id="pageTitleText"> Upload Assignment: Completed USPS Essay </span>
<form enctype="multipart/form-data" method="post" name="uploadAssignmentForm" action="/webapps/assignment/uploadAssignment?action=submit" id="uploadAssignmentFormId">
<input type='hidden' name='blackboard.platform.security.NonceUtil.nonce' value='n-1'>
<input type="hidden" name="isAjaxSubmit" value="true" />
<input type="hidden" name="course_id" value="_7986_1" />
<input type="hidden" name="content_id" value="_258077_1" />
<input type="hidden" name="attempt_id" value="" />
<input type="hidden" name="dispatch" value="" />
<input type="hidden" name="recallUrl" value="/webapps/blackboard/content/listContent.jsp?content_id=_240175_1&amp;course_id=_7986_1" />
<div class="metaSection"><div class="metaLabel">Due Date</div><div class="metaField">Friday, December 4, 2026<span class="metaSubInfo"> 11:59 PM</span></div></div>
<div class="metaSection"><div class="metaLabel">Points Possible</div><div class="metaField"> 3<span class="metaSubInfo"></span></div></div>
<li id="instructions"><div class="vtbegenerated"><p>Print a copy.</p></div></li>
<textarea id="studentSubmission.text" name="studentSubmission.text"></textarea>
<input class="hiddenInput" type="file" multiple id="newFile_chooseLocalFile">
<input type="button" id="newFile_localBrowse" value="Browse Local Files">
<table id="newFile_table"><tbody id="newFile_table_body"></tbody></table>
<textarea id="student_commentstext" name="student_commentstext"></textarea>
<input class="button-2" type="button" name="bottom_Cancel" value="Cancel">
<input class="submit button-1" name="bottom_Submit" type="submit" value="Submit">
</form>
<script>fileUploadLimit.FILE_MAX_UPLOAD_SIZE=2684354560; newFile_FilePickerObject = new widget.FilePicker(x);</script></body></html>"#;

    const REVIEW: &str = r##"<span id="pageTitleText"> Review Submission History: Summer HW </span>
<div id="instructionId"><div class="vtbegenerated"><p>Please upload.</p></div></div>
<div class="attempt gradingPanelSection" id="assignmentInfo"><h3>Name</h3><p>Summer HW</p><h3>Due Date</h3><p>September 2, 2026 11:59 PM</p><h3>Assignment Files</h3><ul><li><a href="/x">AP Summer HW.docx</a></li></ul></div>
<div id="aggregateGradeContainer"><input id="aggregateGrade" type="text" value="10" readOnly><span class="pointsPossible" id="aggregateGrade_pointsPossible">/10</span></div>
<div id="currentAttempt"><div id="currentAttempt_header"><h3 id="currentAttempt_label"><label><span class="subHeader dateStamp"> 9/1/26 6:06 PM </span></label></h3></div>
<ul id="currentAttempt_submissionList" class="filesList"><li><a class="attachment genericFile" href="#"> Gavin Summer HW.docx </a></li></ul></div>
<input class="submit button-1" name="bottom_Start New" type="submit" value="Start New" onClick="document.location='/webapps/assignment/uploadAssignment?action=newAttempt&course_id=_7986_1&content_id=_241208_1';">"##;

    #[test]
    fn reads_dates_the_way_blackboard_writes_them() {
        // 2026-12-04 23:59 in China is 15:59 UTC.
        assert_eq!(parse_site_date("Friday, December 4, 2026 11:59 PM"), Some(1_796_399_940_000));
        assert_eq!(parse_site_date("December 2, 2026 10:00 AM"), Some(1_796_176_800_000));
        assert_eq!(parse_site_date("12/2/26 9:34 AM"), Some(1_796_175_240_000));
        assert_eq!(parse_site_date("2026年12月4日 星期五 下午11:59"), Some(1_796_399_940_000));
        assert_eq!(parse_site_date("no date"), None);
        // Announcements write seconds: "8:12:45 PM" is still the evening.
        assert_eq!(parse_site_date("Friday, December 4, 2026 11:59:30 PM CST"), Some(1_796_399_940_000));
    }

    #[test]
    fn finds_posted_and_edited_dates_next_to_their_labels() {
        let (posted, edited) = posted_dates("Posted on: Thursday, December 3, 2026 8:00:00 AM CST Last edited: December 4, 2026 9:30 AM Posted by: Ms. Li");
        assert_eq!(posted.map(site_iso).as_deref(), Some("2026-12-03T08:00:00+08:00"));
        assert_eq!(edited.map(site_iso).as_deref(), Some("2026-12-04T09:30:00+08:00"));
        assert_eq!(posted_dates("Due date: December 4, 2026 11:59 PM"), (None, None));
        assert_eq!(posted_dates("发布时间: 2026年12月3日 上午8:00").0.map(site_iso).as_deref(), Some("2026-12-03T08:00:00+08:00"));
    }

    #[test]
    fn reads_an_open_upload_page_and_its_form() {
        let page = read_assignment_page(UPLOAD, "https://bb");
        assert_eq!(page.title, "Completed USPS Essay");
        assert_eq!(page.due_at, Some(1_796_399_940_000));
        assert_eq!(page.points.as_deref(), Some("3"));
        assert_eq!(page.instructions, "Print a copy.");
        assert!(!page.draft);
        let PageKind::Upload(form) = &page.kind else { panic!("expected the upload form") };
        assert_eq!(form.action, "https://bb/webapps/assignment/uploadAssignment?action=submit");
        assert_eq!(form.max_upload_bytes, Some(2_684_354_560));
        let names: Vec<&str> = form.fields.iter().map(|(n, _)| n.as_str()).collect();
        assert_eq!(names, vec!["blackboard.platform.security.NonceUtil.nonce", "isAjaxSubmit", "course_id", "content_id", "attempt_id", "dispatch", "recallUrl", "studentSubmission.text", "student_commentstext"]);
        assert_eq!(form.fields[6].1, "/webapps/blackboard/content/listContent.jsp?content_id=_240175_1&course_id=_7986_1");
        // New file rows go where the (empty) attached-files table is: before the comments box.
        assert_eq!(form.file_rows_at, 8);
        assert_eq!(status_for(&page, 1_796_399_000_000).0, "open");
        assert_eq!(status_for(&page, 1_796_400_000_000).0, "overdue");
    }

    #[test]
    fn builds_the_request_a_browser_would_send() {
        let PageKind::Upload(form) = read_assignment_page(UPLOAD, "https://bb").kind else { panic!() };
        let fields = submission_fields(&form, &["Essay.docx".into()], "Printed copy tomorrow", "");
        let text = |name: &str| fields.iter().find_map(|f| match f { FormField::Text(n, v) if n == name => Some(v.as_str()), _ => None });
        assert_eq!(text("dispatch"), Some("submit"));
        assert_eq!(text("newFile_attachmentType"), Some("L"));
        assert_eq!(text("newFile_fileId"), Some("new"));
        assert_eq!(text("newFile_linkTitle"), Some("Essay.docx"));
        assert_eq!(text("student_commentstext"), Some("Printed copy tomorrow"));
        assert_eq!(text("blackboard.platform.security.NonceUtil.nonce"), Some("n-1"));
        let position = |name: &str| fields.iter().position(|f| matches!(f, FormField::Text(n, _) if n == name)).unwrap();
        assert!(position("studentSubmission.text") < position("newFile_attachmentType"));
        assert!(position("newFile_linkTitle") < position("student_commentstext"));
        assert_eq!(fields[fields.len() - 2], FormField::Text("newFilefilePickerLastInput".into(), "dummyValue".into()));
        assert_eq!(fields.last(), Some(&FormField::File(0)));
        assert!(!fields.iter().any(|f| matches!(f, FormField::Text(n, _) if n.starts_with("bottom_"))));
    }

    #[test]
    fn reads_a_review_page_with_a_grade_and_a_new_attempt_link() {
        let page = read_assignment_page(REVIEW, "https://bb");
        assert_eq!(page.title, "Summer HW");
        assert_eq!(page.grade.as_deref(), Some("10"));
        assert_eq!(page.points.as_deref(), Some("10"));
        assert_eq!(page.attempt_at.as_deref(), Some("9/1/26 6:06 PM"));
        assert_eq!(page.submitted_files, vec!["Gavin Summer HW.docx"]);
        assert_eq!(page.assignment_files, vec!["AP Summer HW.docx"]);
        assert_eq!(page.kind, PageKind::Review { new_attempt_url: Some("https://bb/webapps/assignment/uploadAssignment?action=newAttempt&course_id=_7986_1&content_id=_241208_1".into()) });
        assert_eq!(status_for(&page, 0), ("graded", true, true));
        assert_eq!(page.attempt_count, Some(1));
        assert_eq!(read_assignment_page(UPLOAD, "https://bb").attempt_count, Some(0));
        let ungraded = read_assignment_page(&REVIEW.replace("value=\"10\"", "value=\"-\"").replace("Start New", "OK").replace("action=newAttempt", "x"), "https://bb");
        assert_eq!(status_for(&ungraded, 0), ("submitted", false, false));
    }

    #[test]
    fn finds_assignments_and_content_areas() {
        let list = r#"<div id="content_listContainer"><li id="contentListItem:_1_1" class="clearfix liItem read"><div class="item clearfix"><h3><a href="/webapps/assignment/uploadAssignment?content_id=_258077_1&amp;course_id=_7986_1&amp;group_id=&amp;mode=view"><span>Completed USPS Essay</span></a></h3></div><div class="details"><ul class="attachments"><li>Attached Files: a.mp3<script>(function(){ var f = 1; })();</script></li></ul><div class="vtbegenerated">Print <script>var g = 2;</script>a copy.</div></div></li>
        <li class="liItem"><div class="item clearfix"><h3><a href="/webapps/blackboard/content/listContent.jsp?content_id=_9_1&course_id=_7986_1">Week 2</a></h3></div></li></div>"#;
        let links = parse_assignment_links(list, "https://bb");
        assert_eq!(links.len(), 1);
        assert_eq!((links[0].content_id.as_str(), links[0].title.as_str(), links[0].instructions.as_str()), ("_258077_1", "Completed USPS Essay", "Print a copy."));
        assert_eq!(links[0].published_at, None);
        let menu = r#"<div id="courseMenuPalette_contents"><ul><li><a href="/webapps/blackboard/content/launchLink.jsp?x"><span title="Home Page">Home</span></a></li><li><a href="/webapps/blackboard/content/listContent.jsp?course_id=_7986_1&content_id=_240175_1&mode=reset"><span title="Content">Content</span></a></li></ul></div>"#;
        assert_eq!(parse_content_areas(menu, "https://bb"), vec![("Content".to_string(), "https://bb/webapps/blackboard/content/listContent.jsp?course_id=_7986_1&content_id=_240175_1&mode=reset".to_string())]);
    }

    #[test]
    fn checks_files_before_sending_anything() {
        let dir = tempfile::tempdir().unwrap();
        let empty = dir.path().join("empty.docx");
        std::fs::write(&empty, b"").unwrap();
        assert!(read_local_files(&[empty], None).unwrap_err().contains("empty"));
        let long = dir.path().join(format!("{}.docx", "a".repeat(130)));
        std::fs::write(&long, b"x").unwrap();
        assert!(read_local_files(&[long], None).unwrap_err().contains("125"));
        let ok = dir.path().join("Essay.docx");
        std::fs::write(&ok, b"hello").unwrap();
        assert!(read_local_files(&[ok.clone()], Some(2)).unwrap_err().contains("limit"));
        assert_eq!(read_local_files(&[ok], None).unwrap()[0].name, "Essay.docx");
        assert!(read_local_files(&[], None).is_err());
        assert!(same_file_name("My stand: “On Birmingham”.docx", "My stand_ _On Birmingham_.docx"));
    }

    /// A small Blackboard stand-in: sign-in, one course, one assignment, and the submit endpoint.
    fn mock_site() -> (String, Arc<Mutex<Option<String>>>) {
        let server = tiny_http::Server::http("127.0.0.1:0").unwrap();
        let base = format!("http://127.0.0.1:{}", server.server_addr().to_ip().unwrap().port());
        let received: Arc<Mutex<Option<String>>> = Arc::new(Mutex::new(None));
        let store = received.clone();
        std::thread::spawn(move || {
            for mut request in server.incoming_requests() {
                let url = request.url().to_string();
                let cookie = request.headers().iter().find(|h| h.field.equiv("Cookie")).map(|h| h.value.to_string()).unwrap_or_default();
                let mut body = Vec::new();
                let _ = std::io::Read::read_to_end(request.as_reader(), &mut body);
                let body = String::from_utf8_lossy(&body).to_string();
                let header = |n: &str, v: &str| tiny_http::Header::from_bytes(n.as_bytes(), v.as_bytes()).unwrap();
                let signed_in = cookie.contains("session=ok");
                let path = url.split('?').next().unwrap_or("").to_string();
                let (status, html, extra): (u16, String, Vec<tiny_http::Header>) = match (request.method().as_str(), path.as_str()) {
                    ("GET", "/webapps/login/") => (200, r#"<form action="/webapps/login/" method="post"><input name="user_id"><input type="password" name="password"><input type="submit" name="login" value="Login"></form>"#.into(), vec![]),
                    ("POST", "/webapps/login/") => (302, String::new(), vec![header("Set-Cookie", "session=ok; Path=/"), header("Location", "/portal")]),
                    ("GET", "/portal") if signed_in => (200, r#"<ul class="portletList-img courseListing coursefakeclass"><li><a href="/webapps/blackboard/execute/launcher?type=Course&id=_7_1&url=">AP English</a></li></ul>"#.into(), vec![]),
                    ("GET", "/webapps/blackboard/execute/launcher") if signed_in => (200, r#"<div id="courseMenuPalette_contents"><ul><li><a href="/webapps/blackboard/content/listContent.jsp?course_id=_7_1&content_id=_1_1"><span title="Content">Content</span></a></li></ul></div>"#.into(), vec![]),
                    ("GET", "/webapps/blackboard/content/listContent.jsp") if signed_in => (200, r#"<ul id="content_listContainer"><li class="liItem"><div class="item clearfix"><h3><a href="/webapps/assignment/uploadAssignment?content_id=_9_1&course_id=_7_1&group_id=&mode=view"><span>Essay</span></a></h3></div><div class="details">Write it.</div></li></ul>"#.into(), vec![]),
                    ("GET", "/webapps/assignment/uploadAssignment") if signed_in => match store.lock().unwrap().as_ref() {
                        None => (200, UPLOAD.to_string(), vec![]),
                        Some(_) => (200, REVIEW.replace("value=\"10\"", "value=\"-\"").replace("Gavin Summer HW.docx", "Essay 论文.docx").replace("action=newAttempt", "x"), vec![]),
                    },
                    ("POST", "/webapps/assignment/uploadAssignment") if signed_in && url.contains("action=submit") => {
                        *store.lock().unwrap() = Some(body);
                        (200, r#"{"destinationUrl":"/webapps/assignment/uploadAssignment?content_id=_9_1&course_id=_7_1&mode=view"}"#.into(), vec![header("Content-Type", "application/json")])
                    }
                    _ => (302, String::new(), vec![header("Location", "/webapps/login/")]),
                };
                let mut response = tiny_http::Response::from_string(html).with_status_code(status);
                for h in extra {
                    response = response.with_header(h);
                }
                let _ = request.respond(response);
            }
        });
        (base, received)
    }

    #[tokio::test]
    async fn scans_then_submits_and_verifies_against_a_mock_site() {
        let (base, received) = mock_site();
        let data = tempfile::tempdir().unwrap();
        let paths = crate::pipeline::AppPaths { data_dir: data.path().into(), log_file: data.path().join("log.txt"), summary_file: data.path().join("s.txt") };
        let events = Arc::new(Mutex::new(Vec::<String>::new()));
        let sink = events.clone();
        let emit: Emit = Arc::new(move |name, payload| sink.lock().unwrap().push(format!("{name}:{}", payload.get("step").or(payload.get("phase")).and_then(Value::as_str).unwrap_or(""))));
        let pipeline = Pipeline::with_base_url(emit.clone(), paths, None, &base);
        let credentials = Credentials { username: "G1".into(), password: "pw".into(), visible_browser: false };
        let submissions = Submissions::new(emit);

        let scan = submissions.scan(&pipeline, &credentials, &[], "", &[]).await.unwrap();
        let assignments = scan["assignments"].as_array().unwrap();
        assert_eq!(assignments.len(), 1);
        assert_eq!((assignments[0]["id"].as_str(), assignments[0]["courseId"].as_str(), assignments[0]["canSubmit"].as_bool()), (Some("_9_1"), Some("_7_1"), Some(true)));
        assert_eq!(assignments[0]["attemptCount"], 0);
        assert_eq!(scan["coverage"][0]["status"], "complete", "{}", scan["coverage"]);
        assert_eq!(scan["coverage"][0]["assignments"], 1);
        assert_eq!(scan["cancelled"], false);

        // A scoped scan reports the other courses and unknown ids instead of leaving them out.
        let scoped = submissions.scan(&pipeline, &credentials, &[], "", &["_8_1".into()]).await.unwrap();
        assert!(scoped["assignments"].as_array().unwrap().is_empty());
        let statuses: Vec<(&str, &str)> = scoped["coverage"].as_array().unwrap().iter().map(|c| (c["id"].as_str().unwrap(), c["status"].as_str().unwrap())).collect();
        assert_eq!(statuses, vec![("_7_1", "skipped"), ("_8_1", "skipped")]);
        let blocked = submissions.scan(&pipeline, &credentials, &[BlockedCourse { id: "_7_1".into(), name: "AP English".into() }], "", &[]).await.unwrap();
        assert_eq!(blocked["coverage"][0]["status"], "blocked");

        let file = data.path().join("Essay 论文.docx");
        std::fs::write(&file, b"essay-bytes").unwrap();
        let request = json!({ "courseId": "_7_1", "contentId": "_9_1", "files": [file], "comment": "Printed copy tomorrow" });
        let dry = submissions.submit(&pipeline, &credentials, &json!({ "courseId": "_7_1", "contentId": "_9_1", "files": [file], "dryRun": true })).await.unwrap();
        assert_eq!(dry["dryRun"], true);
        assert!(received.lock().unwrap().is_none(), "a dry run sends nothing");

        let result = submissions.submit(&pipeline, &credentials, &request).await.unwrap();
        assert_eq!((result["ok"].as_bool(), result["verified"].as_bool(), result["status"].as_str()), (Some(true), Some(true), Some("submitted")));
        let body = received.lock().unwrap().clone().unwrap();
        assert!(body.contains("name=\"dispatch\"\r\n\r\nsubmit\r\n"));
        assert!(body.contains("name=\"newFile_LocalFile0\"; filename=\"Essay 论文.docx\""));
        assert!(body.contains("name=\"newFile_linkTitle\"\r\n\r\nEssay 论文.docx\r\n"));
        assert!(body.contains("name=\"student_commentstext\"\r\n\r\nPrinted copy tomorrow\r\n"));
        assert!(body.contains("essay-bytes"));
        assert!(body.contains("name=\"blackboard.platform.security.NonceUtil.nonce\"\r\n\r\nn-1"));
        let seen = events.lock().unwrap().clone();
        for step in ["submission:progress:connect", "submission:progress:upload", "submission:progress:verify", "submission:progress:done"] {
            assert!(seen.iter().any(|e| e == step), "missing {step}");
        }

        // Submitted, with no further attempts allowed: a second submit is refused before anything is sent.
        *received.lock().unwrap() = Some(String::new());
        let again = submissions.submit(&pipeline, &credentials, &request).await.unwrap_err();
        assert!(again.contains("no further attempts"), "{again}");
    }
}
