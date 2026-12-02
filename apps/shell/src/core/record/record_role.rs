//! Whose an item is (`projectsRepo.ts`'s `movedToTheRecord`, `onTheRecord`,
//! `projectMovedToTheRecord`, `itemsOnMovedProjects`, `locallyScheduledItemIds`), and
//! `db/recordRole.ts`: that these tables are a copy of the record rather than the record, which is
//! what keeps a replica from pushing to anybody's tracker (EO-324, EO-325).
//!
//! A project somebody moved is the record's for ever: what a missing transport costs is reach,
//! never ownership. An item on no project at all is the record's while this machine has one.

use std::rc::Rc;

use rusqlite::Connection;
use rusqlite::types::Value as Sql;

use crate::core::store::sql::{all, bound, first};
use crate::core::store::{Outcome, Store};

/// `movedToTheRecord(db, itemId)`: the item is on a project somebody handed over.
pub fn moved_to_the_record(connection: &Connection, item_id: &str) -> rusqlite::Result<bool> {
    let row = first(
        connection,
        "SELECT projects.managed_at FROM items INNER JOIN projects ON projects.id = items.project_id \
         WHERE items.id = ?1",
        &[bound(item_id)],
    )?;
    Ok(matches!(row.as_deref(), Some([managed]) if *managed != Sql::Null))
}

/// `onTheRecord(db, itemId)`: on a moved project, on none, or not here at all.
pub fn on_the_record(connection: &Connection, item_id: &str) -> rusqlite::Result<bool> {
    let row = first(
        connection,
        "SELECT items.project_id, projects.managed_at FROM items LEFT JOIN projects ON projects.id = items.project_id \
         WHERE items.id = ?1",
        &[bound(item_id)],
    )?;
    Ok(match row.as_deref() {
        None => true,
        Some([project, managed]) => *project == Sql::Null || *managed != Sql::Null,
        Some(_) => true,
    })
}

/// `projectMovedToTheRecord(db, projectId)`.
pub fn project_moved_to_the_record(
    connection: &Connection,
    project_id: &str,
) -> rusqlite::Result<bool> {
    let row = first(
        connection,
        "SELECT managed_at FROM projects WHERE projects.id = ?1",
        &[bound(project_id)],
    )?;
    Ok(matches!(row.as_deref(), Some([managed]) if *managed != Sql::Null))
}

fn ids(connection: &Connection, statement: &str) -> rusqlite::Result<Vec<String>> {
    let mut found: Vec<String> = Vec::new();
    for row in all(connection, statement, &[])? {
        if let Some(Sql::Text(id)) = row.into_iter().next()
            && !found.contains(&id)
        {
            found.push(id);
        }
    }
    Ok(found)
}

/// `itemsOnMovedProjects(db)`.
pub fn items_on_moved_projects(connection: &Connection) -> rusqlite::Result<Vec<String>> {
    ids(
        connection,
        "SELECT items.id FROM items INNER JOIN projects ON projects.id = items.project_id \
         WHERE projects.managed_at is not null",
    )
}

/// `locallyScheduledItemIds(db)`: the items of the projects this machine kept.
pub fn locally_scheduled_item_ids(connection: &Connection) -> rusqlite::Result<Vec<String>> {
    ids(
        connection,
        "SELECT items.id FROM items INNER JOIN projects ON projects.id = items.project_id \
         WHERE (projects.managed_at IS NULL AND projects.adopting_at IS NULL)",
    )
}

/// What decides whose an item is: whether this process is the record, and whether this machine
/// has a record elsewhere to reach (`remote.linked()`), asked per use and only where the answer
/// turns on it. Never asked inside a read or a transaction: reading the sign-in reads the
/// database too.
pub struct RecordRole {
    pub is_the_record: bool,
    pub linked: Rc<dyn Fn() -> bool>,
}

/// `theRecordOwns` on a connection already held, the link asked beforehand.
pub fn owned_on(
    connection: &Connection,
    is_the_record: bool,
    linked: bool,
    item_id: &str,
) -> rusqlite::Result<bool> {
    if is_the_record {
        return Ok(false);
    }
    Ok(
        moved_to_the_record(connection, item_id)?
            || (linked && on_the_record(connection, item_id)?),
    )
}

impl RecordRole {
    /// `theRecordOwns(itemId)` (`deviceRecord.ts`).
    pub fn owns(&self, db: &Store, item_id: &str) -> Outcome<bool> {
        if self.is_the_record {
            return Ok(false);
        }
        if db.read(|connection| moved_to_the_record(connection, item_id))? {
            return Ok(true);
        }
        Ok((self.linked)() && db.read(|connection| on_the_record(connection, item_id))?)
    }

    /// The device record's `markReplica` predicate: `isReplica(db, itemId)`, `None` asking about
    /// the desktop as a whole.
    pub fn is_replica(&self, db: &Store, item_id: Option<&str>) -> Outcome<bool> {
        match item_id {
            None => Ok((self.linked)()),
            Some(item_id) => self.owns(db, item_id),
        }
    }

    /// …and `isProjectReplica(db, projectId)`.
    pub fn is_project_replica(&self, db: &Store, project_id: Option<&str>) -> Outcome<bool> {
        if self.is_the_record {
            return Ok(false);
        }
        match project_id {
            None => Ok((self.linked)()),
            Some(project_id) => {
                db.read(|connection| project_moved_to_the_record(connection, project_id))
            }
        }
    }
}
