//! A run's events (`db/repos/runEventsRepo.ts`, `db/repos/runEventBuffer.ts`): the durability
//! substrate, and append-only (invariant 3). Nothing here updates or deletes a row of
//! `run_events`; the one way a row goes is its item being deleted, which is not the store's.

use std::collections::HashMap;

use rusqlite::Connection;
use rusqlite::types::Value as Sql;
use serde_json::{Value, json};

use crate::ported::js;

use super::sql::{all, bind, bound, first, js as js_value, json_column, json_text};
use super::{Outcome, Store};

/// `max(seq)` of a run's events, or -1 for a run with none.
fn highest(connection: &Connection, run_id: &str) -> rusqlite::Result<f64> {
    let row = first(
        connection,
        "SELECT max(seq) FROM run_events WHERE run_events.run_id = ?1",
        &[bound(run_id)],
    )?;
    Ok(match row.as_deref() {
        Some([Sql::Integer(seq)]) => *seq as f64,
        Some([Sql::Real(seq)]) => *seq,
        _ => -1.0,
    })
}

/// One event, as `RunEventSchema`'s row is written.
fn insert(
    connection: &Connection,
    run_id: &Value,
    seq: f64,
    ts: &Value,
    kind: &Value,
    payload: &Value,
) -> rusqlite::Result<()> {
    connection.execute(
        "INSERT INTO run_events (run_id, seq, ts, type, payload, device_id, arrival) VALUES (?1, ?2, ?3, ?4, ?5, NULL, NULL)",
        rusqlite::params_from_iter([
            bind(run_id),
            bind(&js::number(seq)),
            bind(ts),
            bind(kind),
            json_text(payload),
        ]),
    )?;
    Ok(())
}

/// `listRunEvents(db, runId)`: in `seq` order.
pub fn list_run_events(store: &Store, run_id: &str) -> Outcome<Value> {
    store.read(|connection| {
        Ok(Value::Array(
            all(
                connection,
                "SELECT run_id, seq, ts, type, payload FROM run_events WHERE run_events.run_id = ?1 ORDER BY run_events.seq ASC",
                &[bound(run_id)],
            )?
            .iter()
            .map(|row| {
                Ok(json!({
                    "runId": js_value(&row[0]),
                    "seq": js_value(&row[1]),
                    "ts": js_value(&row[2]),
                    "type": js_value(&row[3]),
                    "payload": json_column(&row[4], "run_events.payload")?,
                }))
            })
            .collect::<rusqlite::Result<_>>()?,
        ))
    })
}

/// `appendRunEvent(db, runId, type, payload)`: the next `seq`, now.
pub fn append_run_event(store: &Store, run_id: &str, kind: &Value, payload: &Value) -> Outcome<()> {
    store.write(|transaction| {
        let seq = highest(transaction, run_id)? + 1.0;
        insert(
            transaction,
            &json!(run_id),
            seq,
            &json!(store.now()),
            kind,
            payload,
        )
    })
}

/// `appendRunEventAt(db, runId, { seq, ts }, type, payload)`: at the position given, unless the
/// run has already gone past it, when it is the next one.
pub fn append_run_event_at(
    store: &Store,
    run_id: &str,
    at: &Value,
    kind: &Value,
    payload: &Value,
) -> Outcome<()> {
    let wanted = js::to_number(at.get("seq").unwrap_or(&Value::Null));
    let ts = at.get("ts").cloned().unwrap_or(Value::Null);
    store.write(|transaction| {
        let next = highest(transaction, run_id)? + 1.0;
        // `Math.max`: NaN wins.
        let seq = if wanted.is_nan() {
            f64::NAN
        } else {
            wanted.max(next)
        };
        insert(transaction, &json!(run_id), seq, &ts, kind, payload)
    })
}

/// `appendSyncedRunEvents(db, runId, deviceId, events)`: events another device recorded, at
/// their own positions, each new one stamped with one arrival after everything already in the
/// feed (EO-618). How many were new.
pub fn append_synced_run_events(
    store: &Store,
    run_id: &str,
    device_id: &str,
    events: &Value,
) -> Outcome<usize> {
    let events = events.as_array().cloned().unwrap_or_default();
    if events.is_empty() {
        return Ok(0);
    }
    store.write(|transaction| {
        let head = match first(
            transaction,
            "SELECT coalesce(arrival, ts) FROM run_events ORDER BY coalesce(arrival, ts) DESC LIMIT 1",
            &[],
        )?
        .as_deref()
        {
            Some([Sql::Integer(position)]) => *position as f64,
            Some([Sql::Real(position)]) => *position,
            _ => -1.0,
        };
        #[allow(clippy::cast_precision_loss)]
        let arrival = (store.now() as f64).max(head + 1.0);
        let mut appended = 0;
        for event in &events {
            let get = |key: &str| event.get(key).cloned().unwrap_or(Value::Null);
            appended += transaction.execute(
                "INSERT INTO run_events (run_id, seq, ts, type, payload, device_id, arrival) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7) ON CONFLICT DO NOTHING",
                rusqlite::params_from_iter([
                    bound(run_id),
                    bind(&get("seq")),
                    bind(&get("ts")),
                    bind(&get("type")),
                    json_text(&get("payload")),
                    bound(device_id),
                    bind(&js::number(arrival)),
                ]),
            )?;
        }
        Ok(appended)
    })
}

/// `highestRunEventSeq(db, runId)`: -1 for a run with no events.
pub fn highest_run_event_seq(store: &Store, run_id: &str) -> Outcome<Value> {
    store.read(|connection| Ok(js::number(highest(connection, run_id)?)))
}

/// One event waiting in a [`RunEventBuffer`].
struct Pending {
    run_id: String,
    seq: f64,
    ts: i64,
    kind: Value,
    payload: Value,
}

/// `createRunEventBuffer(db, options)`: a run's events batched, their `seq` allocated in memory
/// (rust/CORE.md §1.2, `activeEventBuffers`): read once from the table per run, then counted
/// here, so whoever holds the buffer is the one writer of that run's events.
///
/// The TypeScript flushes on its own `setInterval`; here the owner arms that timer on its own
/// clock (every [`RunEventBuffer::flush_interval_ms`], calling [`RunEventBuffer::tick`]) and stops
/// it when it disposes of the buffer, since a timer is the actor's and not the store's.
pub struct RunEventBuffer {
    max_batch_size: usize,
    flush_interval_ms: u64,
    pending: Vec<Pending>,
    next_seq_by_run: HashMap<String, f64>,
}

impl RunEventBuffer {
    /// `options.maxBatchSize ?? 500`, `options.flushIntervalMs ?? 200`.
    pub fn new(options: &Value) -> Self {
        let number = |key: &str, fallback: f64| match options.get(key) {
            None | Some(Value::Null) => fallback,
            Some(value) => js::to_number(value),
        };
        #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
        Self {
            max_batch_size: number("maxBatchSize", 500.0).max(0.0) as usize,
            flush_interval_ms: number("flushIntervalMs", 200.0).max(0.0) as u64,
            pending: Vec::new(),
            next_seq_by_run: HashMap::new(),
        }
    }

    /// How often the owner's timer flushes the buffer.
    pub fn flush_interval_ms(&self) -> u64 {
        self.flush_interval_ms
    }

    /// `allocateSeq`: the table's next `seq` the first time a run is seen, then one more each time.
    fn allocate_seq(&mut self, store: &Store, run_id: &str) -> Outcome<f64> {
        let next = match self.next_seq_by_run.get(run_id) {
            Some(next) => *next,
            None => store.read(|connection| Ok(highest(connection, run_id)? + 1.0))?,
        };
        self.next_seq_by_run.insert(run_id.to_owned(), next + 1.0);
        Ok(next)
    }

    /// `append(runId, type, payload)`: the event's `seq`. A full batch is flushed first, and a
    /// flush that fails fails the append.
    pub fn append(
        &mut self,
        store: &Store,
        run_id: &str,
        kind: &Value,
        payload: &Value,
    ) -> Outcome<Value> {
        let seq = self.allocate_seq(store, run_id)?;
        self.pending.push(Pending {
            run_id: run_id.to_owned(),
            seq,
            ts: store.now(),
            kind: kind.clone(),
            payload: payload.clone(),
        });
        if self.pending.len() >= self.max_batch_size {
            self.flush(store)?;
        }
        Ok(js::number(seq))
    }

    /// `flush()`: everything waiting, in one transaction. The batch is taken before it is written,
    /// so a write that fails loses it, as there.
    pub fn flush(&mut self, store: &Store) -> Outcome<()> {
        if self.pending.is_empty() {
            return Ok(());
        }
        let batch = std::mem::take(&mut self.pending);
        store.write(|transaction| {
            for event in &batch {
                insert(
                    transaction,
                    &json!(event.run_id),
                    event.seq,
                    &json!(event.ts),
                    &event.kind,
                    &event.payload,
                )?;
            }
            Ok(())
        })
    }

    /// The flush timer firing once.
    pub fn tick(&mut self, store: &Store) -> Outcome<()> {
        self.flush(store)
    }

    /// `dispose()`: the timer stopped (the owner's), then everything waiting flushed.
    pub fn dispose(mut self, store: &Store) -> Outcome<()> {
        self.flush(store)
    }
}
