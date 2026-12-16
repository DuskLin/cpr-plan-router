//! 每个实例独立限制明细行数，按北京时间和请求开始时间累计每日统计

use super::Query;
use rusqlite::{Connection, TransactionBehavior, params};
use serde_json::{Value, json};

const DETAIL_LIMIT: i64 = 9_999;
const DAY_MS: i64 = 86_400_000;
const UTC_OFFSET_MS: i64 = 8 * 3_600_000;

fn day(ms: i64) -> i64 {
    (ms + UTC_OFFSET_MS) / DAY_MS
}

pub(super) fn oldest_start(ms: i64) -> i64 {
    (day(ms) - 29) * DAY_MS - UTC_OFFSET_MS
}

pub(super) fn initialize(db: &mut Connection, ms: i64) -> rusqlite::Result<()> {
    // 同一实例切换版本时可能短暂存在两个进程，先取得写锁再判断是否需要回填
    let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let version: i64 = tx.query_row("PRAGMA user_version", [], |r| r.get(0))?;
    if version == 0 {
        tx.execute_batch(
            "CREATE TABLE daily_stats(
                day INTEGER NOT NULL, client_key_id TEXT NOT NULL, plan INTEGER NOT NULL,
                inbound INTEGER NOT NULL, converted INTEGER NOT NULL,
                PRIMARY KEY(day,client_key_id,plan)
             ) WITHOUT ROWID;",
        )?;
        // 先汇总全部仍有效的旧记录，再裁剪明细，任一步失败都回滚
        tx.execute(
            &format!(
                "INSERT INTO daily_stats(day,client_key_id,plan,inbound,converted)
                 SELECT (started_at + {UTC_OFFSET_MS}) / {DAY_MS},client_key_id,plan,
                        count(*),sum(json_extract(decision,'$.action')='fallback')
                 FROM requests WHERE started_at >= ? GROUP BY 1,2,3"
            ),
            [oldest_start(ms)],
        )?;
        tx.execute(
            "DELETE FROM requests WHERE (started_at,id) < (
                SELECT started_at,id FROM requests ORDER BY started_at DESC,id DESC LIMIT 1 OFFSET ?
             )",
            [DETAIL_LIMIT - 1],
        )?;
        // 只有实际插入的新请求才触发，重复 ID 和终态补写都不会重复计数
        tx.execute_batch(&format!(
            "CREATE TRIGGER record_request AFTER INSERT ON requests BEGIN
                INSERT INTO daily_stats(day,client_key_id,plan,inbound,converted)
                VALUES((NEW.started_at + {UTC_OFFSET_MS}) / {DAY_MS},NEW.client_key_id,NEW.plan,
                       1,json_extract(NEW.decision,'$.action')='fallback')
                ON CONFLICT(day,client_key_id,plan) DO UPDATE SET
                    inbound=inbound+1, converted=converted+excluded.converted;
                DELETE FROM requests WHERE rowid = (
                    SELECT rowid FROM requests ORDER BY started_at,id LIMIT 1
                ) AND (SELECT count(*) FROM requests) > {DETAIL_LIMIT};
             END;
             PRAGMA user_version=1;"
        ))?;
    }
    cleanup(&tx, ms)?;
    tx.commit()
}

pub(super) fn cleanup(db: &Connection, ms: i64) -> rusqlite::Result<()> {
    db.execute(
        "DELETE FROM requests WHERE started_at < ?",
        [oldest_start(ms)],
    )?;
    db.execute("DELETE FROM daily_stats WHERE day < ?", [day(ms) - 29])?;
    Ok(())
}

pub(super) fn stats(db: &Connection, query: &Query, ms: i64) -> rusqlite::Result<Value> {
    let today = day(ms);
    let mut stmt = db.prepare(
        "SELECT coalesce(sum(inbound),0), coalesce(sum(inbound * plan),0), coalesce(sum(converted),0)
         FROM daily_stats WHERE day BETWEEN ?1 AND ?2
         AND (?3 IS NULL OR client_key_id = ?3) AND (?4 IS NULL OR plan = ?4)",
    )?;
    let mut period = |start: i64, end: i64| {
        stmt.query_row(params![start, end, query.client_key_id, query.plan], |r| {
            let inbound: i64 = r.get(0)?;
            let plan: i64 = r.get(1)?;
            let converted: i64 = r.get(2)?;
            Ok(json!({
                "inbound": inbound, "plan": plan, "nonPlan": inbound - plan, "converted": converted
            }))
        })
    };
    Ok(json!({
        "last30Days": period(today - 29, today)?,
        "last7Days": period(today - 6, today)?,
        "yesterday": period(today - 1, today - 1)?,
        "today": period(today, today)?,
    }))
}
