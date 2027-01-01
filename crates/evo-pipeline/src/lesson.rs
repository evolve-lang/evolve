//! RFC 0002-compliant `evo.lesson/v0` Lessons emitted by pipeline stages.
//!
//! Lessons carry SHA-256 input fingerprints by default (never raw samples unless opted
//! in) and writing a Lesson never fails the pipeline (RFC 0002).

use std::{
    fs::OpenOptions,
    io::Write,
    path::PathBuf,
    sync::{
        Mutex,
        atomic::{AtomicU64, Ordering},
    },
    time::{SystemTime, UNIX_EPOCH},
};

use evo_runtime::live::Origin;
use serde::Serialize;
use sha2::{Digest, Sha256};

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct LessonSite {
    pub module: String,
    pub function: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub gene: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub variant: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct LessonInput {
    pub name: String,
    #[serde(rename = "type")]
    pub value_type: String,
    pub fingerprint: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct LessonRedaction {
    pub policy: String,
    pub fields_redacted: Vec<String>,
}

/// A structured Lesson conforming to `spec/lesson.schema.json` (`evo.lesson/v0`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct PipelineLesson {
    pub schema: &'static str,
    pub id: String,
    pub time: String,
    pub project: String,
    pub origin: Origin,
    pub kind: String,
    pub message: String,
    pub site: LessonSite,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub inputs: Vec<LessonInput>,
    pub recorded: bool,
    pub severity: &'static str,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub tags: Vec<String>,
    pub redaction: LessonRedaction,
}

impl PipelineLesson {
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        project: impl Into<String>,
        origin: Origin,
        kind: impl Into<String>,
        severity: &'static str,
        message: impl Into<String>,
        site: LessonSite,
        inputs: Vec<LessonInput>,
        tags: Vec<String>,
    ) -> Self {
        let mut dedup_tags = Vec::new();
        for tag in tags {
            if !dedup_tags.contains(&tag) {
                dedup_tags.push(tag);
            }
        }
        Self {
            schema: "evo.lesson/v0",
            id: ulid(),
            time: now_rfc3339(),
            project: project.into(),
            origin,
            kind: kind.into(),
            message: truncate(message.into(), 4096),
            site,
            inputs,
            recorded: true,
            severity,
            tags: dedup_tags,
            redaction: LessonRedaction {
                policy: "default".to_string(),
                fields_redacted: vec!["inputs.sample".to_string()],
            },
        }
    }
}

/// Destination for pipeline Lessons. Must never fail the program (RFC 0002).
pub trait PipelineLessonSink: Send + Sync {
    fn record(&self, lesson: PipelineLesson);
}

/// In-memory Lesson sink for tests, demos, and local runs.
#[derive(Default)]
pub struct MemoryLessonSink {
    lessons: Mutex<Vec<PipelineLesson>>,
}

impl MemoryLessonSink {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn lessons(&self) -> Vec<PipelineLesson> {
        self.lessons.lock().map(|l| l.clone()).unwrap_or_default()
    }
}

impl PipelineLessonSink for MemoryLessonSink {
    fn record(&self, lesson: PipelineLesson) {
        if let Ok(mut guard) = self.lessons.lock() {
            guard.push(lesson);
        }
    }
}

/// Appends Lessons as JSON lines; I/O failures are ignored per RFC 0002.
pub struct JsonlLessonSink {
    path: PathBuf,
    lock: Mutex<()>,
}

impl JsonlLessonSink {
    pub fn new(path: impl Into<PathBuf>) -> Self {
        Self {
            path: path.into(),
            lock: Mutex::new(()),
        }
    }
}

impl PipelineLessonSink for JsonlLessonSink {
    fn record(&self, lesson: PipelineLesson) {
        let Ok(line) = serde_json::to_string(&lesson) else {
            return;
        };
        let _guard = self.lock.lock();
        if let Ok(mut file) = OpenOptions::new()
            .create(true)
            .append(true)
            .open(&self.path)
        {
            let _ = writeln!(file, "{line}");
        }
    }
}

/// Lowercase hex SHA-256 digest of bytes (used for input fingerprints and lineage).
pub fn sha256_hex(bytes: &[u8]) -> String {
    let digest = Sha256::digest(bytes);
    let mut out = String::with_capacity(64);
    for b in digest {
        use std::fmt::Write as _;
        let _ = write!(out, "{b:02x}");
    }
    out
}

/// Lowercase hex SHA-256 digest of canonical JSON serialization of a value.
pub fn digest_json<T: Serialize>(value: &T) -> String {
    match serde_json::to_vec(value) {
        Ok(bytes) => sha256_hex(&bytes),
        Err(_) => sha256_hex(b"<unserializable>"),
    }
}

fn truncate(mut text: String, max: usize) -> String {
    if text.chars().count() > max {
        text = text.chars().take(max).collect();
    }
    text
}

/// Crockford Base32 26-character ULID conforming to `spec/lesson.schema.json`.
pub fn ulid() -> String {
    static COUNTER: AtomicU64 = AtomicU64::new(0);
    const ALPHABET: &[u8; 32] = b"0123456789ABCDEFGHJKMNPQRSTVWXYZ";
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default();
    let millis = (now.as_millis() as u64) & ((1 << 48) - 1);
    let seed = format!(
        "evo-pipeline:{}:{}:{}",
        now.as_nanos(),
        std::process::id(),
        COUNTER.fetch_add(1, Ordering::Relaxed)
    );
    let hash = sha256_hex(seed.as_bytes());
    let random = u128::from_str_radix(&hash[..20], 16).unwrap_or(0);
    let value: u128 = (u128::from(millis) << 80) | random;
    (0..26)
        .rev()
        .map(|i| ALPHABET[((value >> (i * 5)) & 31) as usize] as char)
        .collect()
}

/// Current UTC time formatted as RFC 3339 (`YYYY-MM-DDTHH:MM:SSZ`).
pub fn now_rfc3339() -> String {
    let secs = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    let (days, rem) = (secs / 86_400, secs % 86_400);
    let (y, m, d) = civil_from_days(days as i64);
    format!(
        "{y:04}-{m:02}-{d:02}T{:02}:{:02}:{:02}Z",
        rem / 3600,
        rem % 3600 / 60,
        rem % 60
    )
}

fn civil_from_days(z: i64) -> (i64, u32, u32) {
    let z = z + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let m = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    let y = yoe + era * 400 + i64::from(m <= 2);
    (y, m, d)
}
