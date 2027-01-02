//! Local, session-only timings. No message contents, identifiers or credentials.
use serde::Serialize;
use std::{collections::{BTreeMap, VecDeque}, sync::{LazyLock, Mutex}, time::Instant};

const WINDOW: usize = 128;
static METRICS: LazyLock<Mutex<BTreeMap<&'static str, Stats>>> = LazyLock::new(|| Mutex::new(BTreeMap::new()));

#[derive(Default)]
struct Stats {
    active: u64,
    completed: u64,
    max_us: u64,
    last_us: u64,
    recent: VecDeque<u64>,
}
impl Stats {
    fn finish(&mut self, us: u64) {
        self.active = self.active.saturating_sub(1);
        self.completed = self.completed.saturating_add(1);
        self.max_us = self.max_us.max(us);
        self.last_us = us;
        if self.recent.len() == WINDOW { self.recent.pop_front(); }
        self.recent.push_back(us);
    }
    fn percentile(&self, percent: usize) -> Option<f64> {
        if self.recent.is_empty() { return None; }
        let mut sorted: Vec<_> = self.recent.iter().copied().collect();
        sorted.sort_unstable();
        let rank = (sorted.len() * percent).div_ceil(100).max(1);
        Some(sorted[rank - 1] as f64 / 1000.0)
    }
}

pub(super) struct Timer {
    name: &'static str,
    started: Instant,
}
pub(super) fn time(name: &'static str) -> Timer {
    let started = Instant::now();
    if let Ok(mut map) = METRICS.lock() {
        let row = map.entry(name).or_default();
        row.active = row.active.saturating_add(1);
    }
    Timer { name, started }
}
impl Drop for Timer {
    fn drop(&mut self) {
        let us = self.started.elapsed().as_micros().min(u64::MAX as u128) as u64;
        if let Ok(mut map) = METRICS.lock() {
            map.entry(self.name).or_default().finish(us);
        }
    }
}

#[derive(Serialize)]
struct Metric {
    operation: &'static str,
    active: u64,
    completed: u64,
    samples: usize,
    last_ms: Option<f64>,
    p50_ms: Option<f64>,
    p95_ms: Option<f64>,
    max_ms: Option<f64>,
}
fn metrics() -> Vec<Metric> {
    let Ok(map) = METRICS.lock() else { return Vec::new(); };
    map.iter().map(|(&operation, row)| Metric {
        operation, active: row.active, completed: row.completed, samples: row.recent.len(),
        last_ms: (row.completed > 0).then_some(row.last_us as f64 / 1000.0),
        p50_ms: row.percentile(50), p95_ms: row.percentile(95),
        max_ms: (row.completed > 0).then_some(row.max_us as f64 / 1000.0),
    }).collect()
}
#[derive(Serialize)]
struct QueueStatus { status: String, count: i64 }
#[derive(Serialize)]
struct Queue {
    queue: &'static str,
    statuses: Vec<QueueStatus>,
    available: bool,
}
fn queue(db: &rusqlite::Connection, name: &'static str, table: &str, sql: &str) -> Result<Queue,String> {
    let available: bool = db.query_row("SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type='table' AND name=?1)",[table],|r|r.get(0)).map_err(|e|e.to_string())?;
    let statuses = if available {
        let mut stmt = db.prepare(sql).map_err(|e|e.to_string())?;
        let rows = stmt.query_map([], |r| Ok(QueueStatus {status:r.get(0)?,count:r.get(1)?})).map_err(|e|e.to_string())?;
        rows.collect::<Result<Vec<_>,_>>().map_err(|e|e.to_string())?
    } else { Vec::new() };
    Ok(Queue { queue:name, statuses, available })
}
fn queues(db: &rusqlite::Connection) -> Result<Vec<Queue>,String> {
    [
        ("mime","processing_jobs","SELECT status,count(*) FROM processing_jobs WHERE kind='mime' AND version=1 GROUP BY status"),
        ("inn","processing_jobs","SELECT status,count(*) FROM processing_jobs WHERE kind='inn-identification' AND version=1 GROUP BY status"),
        ("documents","document_jobs","SELECT status,count(*) FROM document_jobs GROUP BY status"),
        ("crm_headers","crm_header_queue","SELECT status,count(*) FROM crm_header_queue GROUP BY status"),
        ("crm_originals","crm_extraction_queue","SELECT status,count(*) FROM crm_extraction_queue GROUP BY status"),
        ("outgoing","outgoing_operations","SELECT status,count(*) FROM outgoing_operations GROUP BY status"),
        ("moves","move_jobs","SELECT phase,count(*) FROM move_jobs GROUP BY phase"),
    ].into_iter().map(|(name,table,sql)|queue(db,name,table,sql)).collect()
}

#[derive(Serialize)]
pub(super) struct PerformanceSnapshot {
    metrics: Vec<Metric>,
    queues: Vec<Queue>,
    queue_error: bool,
    queue_read_ms: f64,
    foreground_pending: bool,
    recent_pending: bool,
}
#[tauri::command(async)]
pub(super) fn performance_snapshot(app_handle: tauri::AppHandle) -> Result<PerformanceSnapshot,String> {
    let started=Instant::now();
    let result=super::open_mail_read_cache(&super::cache_path(&app_handle)?).and_then(|db|queues(&db));
    let queue_read_ms=started.elapsed().as_secs_f64()*1000.0;
    let queue_error=result.is_err();
    Ok(PerformanceSnapshot {
        metrics:metrics(), queues:result.unwrap_or_default(), queue_error, queue_read_ms,
        foreground_pending:super::mail_sync::foreground_pending(),
        recent_pending:super::mail_sync::recent_pending(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn bounded_samples_keep_session_max_and_nearest_rank_percentiles() {
        let mut stats=Stats::default();
        stats.active=1;
        stats.finish(1_000_000);
        for n in 1..=200 { stats.finish(n*1000); }
        assert_eq!(stats.active,0);
        assert_eq!(stats.completed,201);
        assert_eq!(stats.recent.len(),128);
        assert_eq!(stats.percentile(50),Some(136.0));
        assert_eq!(stats.percentile(95),Some(194.0));
        assert_eq!(stats.max_us,1_000_000);
    }
    #[test]
    fn scope_timer_counts_active_and_completed() {
        let timer=time("test_scope");
        assert_eq!(metrics().into_iter().find(|m|m.operation=="test_scope").unwrap().active,1);
        drop(timer);
        let metric=metrics().into_iter().find(|m|m.operation=="test_scope").unwrap();
        assert_eq!((metric.active,metric.completed,metric.samples),(0,1,1));
    }
    #[test]
    fn queue_snapshot_reports_absent_lazy_tables_without_creating_them() {
        let db=super::super::open_cache(std::path::Path::new(":memory:")).unwrap();
        let rows=queues(&db).unwrap();
        assert_eq!(rows.len(),7);
        let doc=queue(&db,"missing","test_missing_table","SELECT status,count(*) FROM test_missing_table GROUP BY status").unwrap();
        assert!(!doc.available);
        assert!(doc.statuses.is_empty());
    }
}
