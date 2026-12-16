//! 单线程顺序写入独立 SQLite 库，按请求开始时间清理 30 天前的记录

use super::{Job, Outcome, Query, RETENTION_MS, Row, now};
use rusqlite::{Connection, OpenFlags, ToSql, params};
use serde_json::{Value, json};
use std::{
    fs,
    os::unix::fs::DirBuilderExt,
    path::PathBuf,
    sync::{
        atomic::{AtomicU64, Ordering},
        mpsc::{Receiver, RecvTimeoutError},
    },
    time::{Duration, Instant},
};

const CLEAN_INTERVAL: Duration = Duration::from_hours(24);
const REOPEN_INTERVAL: Duration = Duration::from_secs(60);

// CPR 的工作目录为 <runtime_data_dir>/plugins/plugin-<随机值>，临时解包目录在卸载进程时删除
fn database(instance: &str) -> Result<PathBuf, ()> {
    if instance.is_empty()
        || instance.len() > 128
        || !instance
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
    {
        return Err(());
    }
    let cwd = std::env::current_dir().map_err(|_| ())?;
    let plugins = cwd.parent().ok_or(())?;
    if !cwd
        .file_name()
        .and_then(|s| s.to_str())
        .is_some_and(|s| s.starts_with("plugin-"))
        || plugins.file_name().is_none_or(|s| s != "plugins")
    {
        return Err(());
    }
    let directory = plugins.parent().ok_or(())?.join("dusklin.plan-router");
    if !directory.exists() {
        fs::DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(&directory)
            .map_err(|_| ())?;
    }
    if !fs::symlink_metadata(&directory).map_err(|_| ())?.is_dir() {
        return Err(());
    }
    Ok(directory.join(format!("{instance}.sqlite3")))
}

fn open(instance: &str) -> Result<Connection, ()> {
    let db = Connection::open_with_flags(
        database(instance)?,
        OpenFlags::SQLITE_OPEN_READ_WRITE
            | OpenFlags::SQLITE_OPEN_CREATE
            | OpenFlags::SQLITE_OPEN_NOFOLLOW,
    )
    .map_err(|_| ())?;
    db.busy_timeout(Duration::from_secs(2)).map_err(|_| ())?;
    db.execute_batch("PRAGMA journal_mode=WAL;
        PRAGMA synchronous=NORMAL;
        PRAGMA trusted_schema=OFF;
        CREATE TABLE IF NOT EXISTS requests(
          id TEXT PRIMARY KEY NOT NULL, client_key_id TEXT NOT NULL, started_at INTEGER NOT NULL,
          endpoint TEXT NOT NULL, plan INTEGER NOT NULL CHECK(plan IN (0,1)), decision TEXT NOT NULL,
          outcome TEXT
        );
        CREATE INDEX IF NOT EXISTS requests_time ON requests(started_at DESC,id DESC);
        CREATE INDEX IF NOT EXISTS requests_mode ON requests(plan,started_at DESC,id DESC);
        CREATE INDEX IF NOT EXISTS requests_key ON requests(client_key_id,started_at DESC,id DESC);").map_err(|_|())?;
    cleanup(&db)?;
    Ok(db)
}
fn cleanup(db: &Connection) -> Result<(), ()> {
    db.execute(
        "DELETE FROM requests WHERE started_at < ?1",
        [now() - RETENTION_MS],
    )
    .map_err(|_| ())?;
    Ok(())
}

fn insert(db: &Connection, row: Row) -> Result<(), ()> {
    db.execute(
        "INSERT INTO requests(id,client_key_id,started_at,endpoint,plan,decision)
        VALUES(?1,?2,?3,?4,?5,?6) ON CONFLICT(id) DO NOTHING",
        params![
            row.id,
            row.client_key_id,
            row.started_at,
            row.endpoint,
            row.decision.plan,
            serde_json::to_string(&row.decision).map_err(|_| ())?
        ],
    )
    .map_err(|_| ())?;
    Ok(())
}

fn finish(db: &Connection, id: &str, client: &str, outcome: Outcome) -> Result<(), ()> {
    // 终态事件只补齐同一请求、同一 Key 已存在的记录，范围外请求无法创建记录
    db.execute(
        "UPDATE requests SET outcome=?1 WHERE id=?2 AND client_key_id=?3 AND outcome IS NULL",
        params![serde_json::to_string(&outcome).map_err(|_| ())?, id, client],
    )
    .map_err(|_| ())?;
    Ok(())
}

fn list(db: &mut Connection, query: Query) -> Result<Value, ()> {
    let tx = db.transaction().map_err(|_| ())?;
    let start = now() - RETENTION_MS;
    let search = query.search.trim();
    // 仅拼接固定 SQL 片段，筛选值单独绑定，便于 SQLite 直接使用模式与 Key 的时间索引
    let mut filter = String::from(" FROM requests WHERE started_at >= ?");
    let mut args: Vec<&dyn ToSql> = vec![&start];
    if let Some(plan) = &query.plan {
        filter.push_str(" AND plan = ?");
        args.push(plan);
    }
    if let Some(client) = &query.client_key_id {
        filter.push_str(" AND client_key_id = ?");
        args.push(client);
    }
    if !search.is_empty() {
        filter.push_str(
            " AND (instr(lower(json_extract(decision,'$.requested')),lower(?))>0
            OR instr(lower(json_extract(decision,'$.routed')),lower(?))>0
            OR instr(lower(json_extract(outcome,'$.upstream')),lower(?))>0
            OR instr(id,?)>0)",
        );
        args.extend([&search as &dyn ToSql; 4]);
    }
    // 统计与列表共用筛选条件及读事务，只有插件实际回退的请求计为转换
    let counts = format!(
        "SELECT COUNT(*), COUNT(*) FILTER (WHERE plan = 1),
         COUNT(*) FILTER (WHERE json_extract(decision, '$.action') = 'fallback'){filter}"
    );
    let (total, plan, converted): (i64, i64, i64) = tx
        .query_row(&counts, args.as_slice(), |row| {
            Ok((row.get(0)?, row.get(1)?, row.get(2)?))
        })
        .map_err(|_| ())?;
    let size = i64::from(query.page_size);
    let page = i64::from(query.page).min(((total + size - 1) / size).max(1));
    let offset = (page - 1) * size;
    args.push(&size);
    args.push(&offset);
    let sql = format!(
        "SELECT id,client_key_id,started_at,endpoint,decision,outcome{filter}
        ORDER BY started_at DESC,id DESC LIMIT ? OFFSET ?"
    );
    let mut stmt = tx.prepare(&sql).map_err(|_| ())?;
    let mut values = stmt.query(args.as_slice()).map_err(|_| ())?;
    let mut items = Vec::new();
    while let Some(row) = values.next().map_err(|_| ())? {
        let decision: String = row.get(4).map_err(|_| ())?;
        let outcome: Option<String> = row.get(5).map_err(|_| ())?;
        items.push(Row {
            id: row.get(0).map_err(|_| ())?,
            client_key_id: row.get(1).map_err(|_| ())?,
            started_at: row.get(2).map_err(|_| ())?,
            endpoint: row.get(3).map_err(|_| ())?,
            decision: serde_json::from_str(&decision).map_err(|_| ())?,
            outcome: outcome
                .as_deref()
                .map(serde_json::from_str)
                .transpose()
                .map_err(|_| ())?,
        });
    }
    Ok(json!({
        "items": items,
        "page": page,
        "total": total,
        "planCount": plan,
        "convertedCount": converted,
    }))
}

pub(super) fn run(rx: Receiver<Job>, instance: &str, dropped: &AtomicU64) {
    let mut connection = open(instance).ok();
    let mut last_check = Instant::now();
    loop {
        // 库不可用时独立重试连接，不让每日清理间隔延长故障恢复时间
        let interval = if connection.is_some() {
            CLEAN_INTERVAL
        } else {
            REOPEN_INTERVAL
        };
        let job = rx.recv_timeout(interval.saturating_sub(last_check.elapsed()));
        if last_check.elapsed() >= interval {
            if let Some(db) = &connection {
                if cleanup(db).is_err() {
                    connection = None;
                }
            } else {
                connection = open(instance).ok();
            }
            last_check = Instant::now();
        }
        let outcome = match job {
            Err(RecvTimeoutError::Disconnected) => return,
            Err(RecvTimeoutError::Timeout) => continue,
            Ok(Job::Shutdown(done)) => {
                drop(connection);
                let _ = done.send(());
                return;
            }
            Ok(Job::Start(row)) => connection.as_ref().ok_or(()).and_then(|db| insert(db, row)),
            Ok(Job::Finish {
                id,
                client,
                outcome,
            }) => connection
                .as_ref()
                .ok_or(())
                .and_then(|db| finish(db, &id, &client, outcome)),
            Ok(Job::List(_, reply)) if reply.is_closed() => continue,
            Ok(Job::List(query, reply)) => {
                let result = connection
                    .as_mut()
                    .ok_or(())
                    .and_then(|db| list(db, query))
                    .map(|mut v| {
                        v["missedUpdates"] = json!(dropped.load(Ordering::Relaxed));
                        v
                    });
                let _ = reply.send(result);
                continue;
            }
        };
        if outcome.is_err() {
            dropped.fetch_add(1, Ordering::Relaxed);
        }
    }
}
