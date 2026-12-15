//! What the read tools answer with: `renderItem`, `renderCommentSubtree`, the search's
//! rendering, the memory listings and the configuration views of `eoServer.mjs`, line for line.
//!
//! Every renderer returns `Err(Threw)` wherever the original would throw — a query that fails,
//! and also a value that is not the type the original assumes (`body.split` on a number,
//! `spec.acceptance_criteria` on `null`) — because every caller catches both the same way.

use crate::db::{Db, DbError, Param, Row, Val};
use crate::js;
use crate::json::{self, Json};
use crate::jsstr::JsStr;

/// Something the original would have thrown inside a `try`.
#[derive(Debug)]
pub struct Threw;

impl From<DbError> for Threw {
    fn from(_: DbError) -> Self {
        Threw
    }
}

pub type Rendered<T> = Result<T, Threw>;

/// `MEMORY_LISTING_LINE`.
const MEMORY_LISTING_LINE: usize = 160;
/// `MAX_SUBTREE_REPLIES`.
const MAX_SUBTREE_REPLIES: usize = 50;
/// `MAX_SEARCH_MATCHES`.
const MAX_SEARCH_MATCHES: usize = 30;
/// `SEARCH_EXCERPT_RADIUS`.
const SEARCH_EXCERPT_RADIUS: usize = 120;
/// `MAX_SEARCH_BODY`.
pub const MAX_SEARCH_BODY: usize = 20_000;

// ── Dates ─────────────────────────────────────────────────────

/// `new Date(ms).toISOString()`, or None where the instant is out of `Date`'s range.
pub fn iso_string(ms: f64) -> Option<String> {
    if !ms.is_finite() || ms.abs() > 8.64e15 {
        return None;
    }
    // TimeClip: toward zero, and never -0.
    #[allow(clippy::cast_possible_truncation)]
    let time = ms.trunc() as i64;
    let days = time.div_euclid(86_400_000);
    let in_day = time.rem_euclid(86_400_000);
    // Howard Hinnant's civil_from_days.
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + i64::from(month <= 2);
    let year_text = if (0..=9999).contains(&year) {
        format!("{year:04}")
    } else if year < 0 {
        format!("-{:06}", -year)
    } else {
        format!("+{year:06}")
    };
    let hours = in_day / 3_600_000;
    let minutes = in_day / 60_000 % 60;
    let seconds = in_day / 1000 % 60;
    let millis = in_day % 1000;
    Some(format!(
        "{year_text}-{month:02}-{day:02}T{hours:02}:{minutes:02}:{seconds:02}.{millis:03}Z"
    ))
}

/// `commentTimestamp`: to the second, or None where the stored value is not a usable instant.
fn comment_timestamp(created_at: &Val) -> Option<JsStr> {
    let Val::Num(written) = created_at else {
        return None;
    };
    let iso = iso_string(*written)?;
    Some(JsStr::from(format!(
        "{}Z",
        iso.chars().take(19).collect::<String>()
    )))
}

/// `memoryWritten`: `new Date(createdAt).toISOString().slice(0, 10)`, which throws for an
/// instant `Date` cannot hold.
fn memory_written(created_at: &Val) -> Rendered<JsStr> {
    let ms = match created_at {
        Val::Null => 0.0,
        Val::Num(ms) => *ms,
        // A string is `Date.parse`d by the original; EO writes these columns as integers.
        Val::Undefined | Val::Str(_) | Val::Bytes(_) => return Err(Threw),
    };
    let iso = iso_string(ms).ok_or(Threw)?;
    Ok(JsStr::from(iso.chars().take(10).collect::<String>()))
}

// ── Comments ──────────────────────────────────────────────────

/// `COMMENT_SELECT`.
const COMMENT_SELECT: &str = "SELECT c.*, a.name AS author_name, a.role AS author_role
       FROM comments c
       LEFT JOIN agents a ON a.id = c.author_id";

fn describe_author(comment: &Row) -> JsStr {
    let author_type = comment.get("author_type");
    let author = if author_type.is_str("human") {
        JsStr::from("you")
    } else if author_type.is_str("engine") {
        JsStr::from("EO")
    } else if author_type.is_str("module") {
        JsStr::from("a module")
    } else {
        comment.get("author_name").or_display("unknown agent")
    };
    let role = comment.get("author_role");
    if role.truthy() {
        js![&author, " (", &role.display(), ")"]
    } else {
        author
    }
}

fn attachment_metadata(attachment: &Row, indent: &JsStr) -> JsStr {
    let origin = if attachment.get("managed").truthy() {
        "eo"
    } else {
        "legacy"
    };
    js![
        indent,
        "- ID: ",
        &attachment.str("id"),
        "; name: ",
        &attachment.str("name"),
        "; MIME type: ",
        &attachment.str("mime_type"),
        "; size: ",
        &attachment.str("size"),
        " bytes; origin: ",
        origin,
        "; synchronization state: local"
    ]
}

/// `attachmentsByComment`: a `Map` from `comment_id` to its attachments, in insertion order.
pub struct ByComment(Vec<(Val, Vec<Row>)>);

impl ByComment {
    pub fn get(&self, key: &Val) -> &[Row] {
        self.0
            .iter()
            .find(|(existing, _)| existing.same_value_zero(key))
            .map_or(&[], |(_, rows)| rows.as_slice())
    }
}

pub fn attachments_by_comment(db: &Db, item_id: &Val) -> Rendered<ByComment> {
    let mut by_comment: Vec<(Val, Vec<Row>)> = Vec::new();
    for attachment in db.all(
        "SELECT * FROM attachments WHERE item_id = ? ORDER BY created_at, id",
        &[Param::Value(item_id)],
    )? {
        let key = attachment.get("comment_id");
        match by_comment
            .iter_mut()
            .find(|(existing, _)| existing.same_value_zero(&key))
        {
            Some((_, rows)) => rows.push(attachment),
            None => by_comment.push((key, vec![attachment])),
        }
    }
    Ok(ByComment(by_comment))
}

/// `commentBlock`.
fn comment_block(
    comment: &Row,
    owned: &[Row],
    indent: &JsStr,
    timestamp: bool,
) -> Rendered<Vec<JsStr>> {
    let pin = if comment.get("pinned").truthy() {
        " [pinned]"
    } else {
        ""
    };
    let written = if timestamp {
        comment_timestamp(&comment.get("created_at"))
    } else {
        None
    };
    let when = written.map_or_else(JsStr::new, |written| js![" — ", &written]);
    let blank = indent.trim_end();
    let body = comment.get("body");
    let body = if body.truthy() {
        // `body.split` exists only on a string.
        body.as_str().cloned().ok_or(Threw)?
    } else {
        JsStr::from("(attachment only)")
    };
    let mut lines = vec![
        js![
            indent,
            "### ",
            &describe_author(comment),
            " — ",
            &comment.str("kind"),
            pin,
            &when
        ],
        blank.clone(),
    ];
    lines.extend(body.split_newlines().iter().map(|line| js![indent, line]));
    if !owned.is_empty() {
        lines.push(blank);
        lines.push(js![indent, "Attachments:"]);
        lines.extend(
            owned
                .iter()
                .map(|attachment| attachment_metadata(attachment, indent)),
        );
    }
    Ok(lines)
}

// ── Items ─────────────────────────────────────────────────────

/// `shippedResult`: the validated half of a run's result, pretty-printed.
fn shipped_result(result: &Val) -> JsStr {
    let text = match result {
        Val::Str(text) => Ok(text.clone()),
        Val::Num(number) => json::stringify(&Json::Num(*number)),
        Val::Bytes(bytes) => {
            let mut object = json::Obj::new();
            for (index, byte) in bytes.iter().enumerate() {
                object.insert(&index.to_string(), Json::Num(f64::from(*byte)));
            }
            json::stringify(&Json::Obj(object))
        }
        Val::Null => Ok(JsStr::from("null")),
        Val::Undefined => Err(json::Thrown(String::new())),
    };
    let pretty = text
        .and_then(|text| json::parse(&text))
        .and_then(
            |persisted| match persisted.as_obj().and_then(|object| object.get("parsed")) {
                Some(parsed) => json::stringify_pretty(parsed),
                None => json::stringify_pretty(&persisted),
            },
        );
    pretty.unwrap_or_else(|_| JsStr::from("(unreadable)"))
}

fn item_line(row: &Row) -> JsStr {
    js![
        "- ",
        &row.str("key"),
        " (",
        &row.str("step_id"),
        ") — ",
        &row.str("title")
    ]
}

/// `renderItem`: None where no item has the key.
pub fn render_item(db: &Db, requested_key: &JsStr, with_thread: bool) -> Rendered<Option<JsStr>> {
    let Some(item) = db.one(
        "SELECT t.*, it.slug AS type, ws.is_terminal
       FROM items t
       JOIN item_types it ON it.id = t.type_id
       LEFT JOIN pipeline_steps ws ON ws.id = t.step_id
      WHERE t.key = ?",
        &[Param::Text(&requested_key.trim())],
    )?
    else {
        return Ok(None);
    };
    let item_id = item.get("id");

    let active = db.one("SELECT 1 AS active FROM runs WHERE item_id = ? AND status IN ('queued', 'running') LIMIT 1", &[Param::Value(&item_id)])?;
    let step_id = item.get("step_id");
    let is_terminal = item.get("is_terminal").truthy();
    let step = if step_id.is_null() {
        JsStr::from("none — sits above the pipeline; its stories carry the steps")
    } else {
        js![
            &step_id.display(),
            if is_terminal { " (terminal)" } else { "" }
        ]
    };
    let mut lines = vec![
        js!["# ", &item.str("key"), " — ", &item.str("title")],
        JsStr::new(),
        js!["- type: ", &item.str("type")],
        js!["- step: ", &step],
        js!["- priority: ", &item.str("priority")],
    ];
    if !item.get("archived_at").is_null() {
        lines.push(JsStr::from("- archived: yes"));
    }
    if active.is_some() {
        lines.push(JsStr::from(
            "- **a run is in progress on this ticket** — its content cannot be amended right now",
        ));
    }
    if is_terminal {
        lines.push(JsStr::from(
            "- **finished** — propose a follow-up rather than an amendment",
        ));
    }
    if let Val::Str(body) = item.get("body")
        && !body.trim().is_empty()
    {
        lines.extend([
            JsStr::new(),
            JsStr::from("## Description"),
            JsStr::new(),
            body,
        ]);
    }

    let spec = match item.get("spec") {
        Val::Str(text) => json::parse(&text).unwrap_or(Json::Obj(json::Obj::new())),
        Val::Undefined | Val::Null => Json::Obj(json::Obj::new()),
        Val::Num(number) => Json::Num(number),
        Val::Bytes(_) => Json::Arr(Vec::new()),
    };
    // `spec.acceptance_criteria` on `null` is a TypeError.
    if matches!(spec, Json::Null) {
        return Err(Threw);
    }
    let criteria: Vec<JsStr> = match spec.prop("acceptance_criteria") {
        Some(Json::Arr(items)) => items
            .iter()
            .filter_map(|item| item.as_str().cloned())
            .collect(),
        _ => Vec::new(),
    };
    if !criteria.is_empty() {
        lines.extend([
            JsStr::new(),
            JsStr::from("## Acceptance criteria"),
            JsStr::new(),
        ]);
        lines.extend(criteria.iter().map(|criterion| js!["- ", criterion]));
    }

    let files = db.all("SELECT * FROM attachments WHERE item_id = ? AND comment_id IS NULL ORDER BY created_at, id", &[Param::Value(&item_id)])?;
    if !files.is_empty() {
        lines.extend([
            JsStr::new(),
            JsStr::from("## Files"),
            JsStr::new(),
            JsStr::from("Part of the item itself. Read one with `attachment_read`."),
            JsStr::new(),
        ]);
        lines.extend(
            files
                .iter()
                .map(|file| attachment_metadata(file, &JsStr::new())),
        );
    }

    let parent_id = item.get("parent_id");
    if !parent_id.is_null() {
        let parent = db.one("SELECT t.key, it.slug AS type, t.step_id, t.title FROM items t JOIN item_types it ON it.id = t.type_id WHERE t.id = ?", &[Param::Value(&parent_id)])?;
        if let Some(parent) = parent {
            lines.extend([
                JsStr::new(),
                JsStr::from("## Parent"),
                JsStr::new(),
                js![
                    &parent.str("key"),
                    " (",
                    &parent.str("type"),
                    ", ",
                    &parent.str("step_id"),
                    ") — ",
                    &parent.str("title")
                ],
            ]);
        }
    }

    let children = db.all(
        "SELECT t.key, it.slug AS type, t.step_id, t.title FROM items t JOIN item_types it ON it.id = t.type_id WHERE t.parent_id = ? ORDER BY t.created_at, t.id",
        &[Param::Value(&item_id)],
    )?;
    if !children.is_empty() {
        lines.extend([JsStr::new(), JsStr::from("## Children"), JsStr::new()]);
        lines.extend(children.iter().map(|child| {
            js![
                "- ",
                &child.str("key"),
                " (",
                &child.str("type"),
                ", ",
                &child.str("step_id"),
                ") — ",
                &child.str("title")
            ]
        }));
    }

    let waits_for = db.all("SELECT t.key, t.step_id, t.title FROM item_deps d JOIN items t ON t.id = d.depends_on_id WHERE d.item_id = ?", &[Param::Value(&item_id)])?;
    let blocks = db.all("SELECT t.key, t.step_id, t.title FROM item_deps d JOIN items t ON t.id = d.item_id WHERE d.depends_on_id = ?", &[Param::Value(&item_id)])?;
    if !waits_for.is_empty() {
        lines.extend([JsStr::new(), JsStr::from("## Waits for"), JsStr::new()]);
        lines.extend(waits_for.iter().map(item_line));
    }
    if !blocks.is_empty() {
        lines.extend([JsStr::new(), JsStr::from("## Blocks"), JsStr::new()]);
        lines.extend(blocks.iter().map(item_line));
    }

    let shipped = db.one(
        "SELECT result FROM runs
      WHERE item_id = ? AND status = 'succeeded' AND result IS NOT NULL AND dry_run = 0
      ORDER BY ended_at DESC, id DESC
      LIMIT 1",
        &[Param::Value(&item_id)],
    )?;
    if let Some(shipped) = shipped {
        lines.extend([
            JsStr::new(),
            JsStr::from("## What it shipped"),
            JsStr::new(),
            JsStr::from("```json"),
            shipped_result(&shipped.get("result")),
            JsStr::from("```"),
        ]);
    }

    if with_thread {
        let comments = db.all(
            &format!("{COMMENT_SELECT} WHERE c.item_id = ? ORDER BY c.created_at, c.id"),
            &[Param::Value(&item_id)],
        )?;
        let by_comment = attachments_by_comment(db, &item_id)?;
        if !comments.is_empty() {
            lines.extend([JsStr::new(), JsStr::from("## Comments"), JsStr::new()]);
            for comment in &comments {
                lines.extend(comment_block(
                    comment,
                    by_comment.get(&comment.get("id")),
                    &JsStr::new(),
                    false,
                )?);
                lines.push(JsStr::new());
            }
        }
    } else {
        lines.extend([JsStr::new(), JsStr::from("The discussion is not here. Search it with `comment_search`, and open an exchange with `comment_read`.")]);
    }

    Ok(Some(JsStr::join(&lines, "\n").trim_end()))
}

/// `renderCommentSubtree`: None where no comment has the id.
pub fn render_comment_subtree(db: &Db, requested_id: &JsStr) -> Rendered<Option<JsStr>> {
    let Some(root) = db.one(
        &format!("{COMMENT_SELECT} WHERE c.id = ?"),
        &[Param::Text(&requested_id.trim())],
    )?
    else {
        return Ok(None);
    };
    let root_item = root.get("item_id");
    let item = db.one(
        "SELECT key FROM items WHERE id = ?",
        &[Param::Value(&root_item)],
    )?;
    let thread = db.all(
        &format!("{COMMENT_SELECT} WHERE c.item_id = ? ORDER BY c.created_at, c.id"),
        &[Param::Value(&root_item)],
    )?;
    let by_comment = attachments_by_comment(db, &root_item)?;

    let mut replies_by_parent: Vec<(Val, Vec<usize>)> = Vec::new();
    for (index, comment) in thread.iter().enumerate() {
        let parent = comment.get("parent_id");
        if parent.is_null() {
            continue;
        }
        match replies_by_parent
            .iter_mut()
            .find(|(existing, _)| existing.same_value_zero(&parent))
        {
            Some((_, siblings)) => siblings.push(index),
            None => replies_by_parent.push((parent, vec![index])),
        }
    }

    // The original's recursive walk, kept in its order with an explicit stack.
    let mut ordered: Vec<(usize, usize)> = Vec::new();
    let mut seen: Vec<Val> = vec![root.get("id")];
    let children_of = |id: &Val| -> Vec<usize> {
        replies_by_parent
            .iter()
            .find(|(existing, _)| existing.same_value_zero(id))
            .map(|(_, siblings)| siblings.clone())
            .unwrap_or_default()
    };
    let mut stack: Vec<(Vec<usize>, usize, usize)> = vec![(children_of(&root.get("id")), 0, 1)];
    while let Some((siblings, next, depth)) = stack.last_mut() {
        let Some(&reply) = siblings.get(*next) else {
            stack.pop();
            continue;
        };
        *next += 1;
        let depth = *depth;
        let id = thread[reply].get("id");
        if seen.iter().any(|existing| existing.same_value_zero(&id)) {
            continue;
        }
        seen.push(id.clone());
        ordered.push((reply, depth));
        stack.push((children_of(&id), 0, depth + 1));
    }

    let key = item.map(|item| item.get("key")).unwrap_or(Val::Undefined);
    let shown = &ordered[..ordered.len().min(MAX_SUBTREE_REPLIES)];
    let mut lines = vec![
        js![
            "# A comment on ",
            &key.or_display("an item"),
            " and the replies under it"
        ],
        JsStr::new(),
    ];
    lines.extend(comment_block(
        &root,
        by_comment.get(&root.get("id")),
        &JsStr::new(),
        true,
    )?);
    lines.push(JsStr::new());
    for (reply, depth) in shown {
        let comment = &thread[*reply];
        lines.extend(comment_block(
            comment,
            by_comment.get(&comment.get("id")),
            &JsStr::repeat_str("> ", *depth),
            true,
        )?);
        lines.push(JsStr::new());
    }

    let omitted = ordered.len() - shown.len();
    if ordered.is_empty() {
        lines.push(JsStr::from("It has no replies."));
    } else if omitted > 0 {
        lines.push(js![
            "[",
            &omitted.to_string(),
            " further ",
            if omitted == 1 { "reply" } else { "replies" },
            " not shown. Read ",
            &key.or_display("the item"),
            " with item_detail for the whole thread.]"
        ]);
    }
    Ok(Some(JsStr::join(&lines, "\n").trim_end()))
}

// ── comment_search ────────────────────────────────────────────

/// What `renderCommentSearch` reads before it matches: everything the answer is made of.
pub struct SearchInput {
    pub item_key: JsStr,
    comments: Vec<Row>,
    by_comment: ByComment,
    pub bodies: Vec<JsStr>,
    truncated: usize,
}

/// The reads half of `renderCommentSearch`: None where no item has the key.
pub fn read_comment_search(db: &Db, requested_key: &JsStr) -> Rendered<Option<SearchInput>> {
    let Some(item) = db.one(
        "SELECT id, key FROM items WHERE key = ?",
        &[Param::Text(&requested_key.trim())],
    )?
    else {
        return Ok(None);
    };
    let item_id = item.get("id");
    let comments = db.all(
        &format!("{COMMENT_SELECT} WHERE c.item_id = ? ORDER BY c.created_at DESC, c.id DESC"),
        &[Param::Value(&item_id)],
    )?;
    let by_comment = attachments_by_comment(db, &item_id)?;
    let full: Vec<JsStr> = comments
        .iter()
        .map(|comment| comment.get("body").or_display(""))
        .collect();
    let bodies: Vec<JsStr> = full
        .iter()
        .map(|body| body.slice(0, MAX_SEARCH_BODY))
        .collect();
    let truncated = full
        .iter()
        .zip(&bodies)
        .filter(|(whole, searched)| whole.len() > searched.len())
        .count();
    Ok(Some(SearchInput {
        item_key: item.str("key"),
        comments,
        by_comment,
        bodies,
        truncated,
    }))
}

/// `wholeCharBoundary`.
fn whole_char_boundary(text: &JsStr, index: usize) -> usize {
    match text.units().get(index) {
        Some(unit) if (0xDC00..=0xDFFF).contains(unit) => index + 1,
        _ => index,
    }
}

/// `excerptAround`.
fn excerpt_around(body: &JsStr, at: usize) -> JsStr {
    let from = whole_char_boundary(body, at.saturating_sub(SEARCH_EXCERPT_RADIUS));
    let to = whole_char_boundary(body, body.len().min(at + SEARCH_EXCERPT_RADIUS));
    js![
        if from > 0 { "…" } else { "" },
        &body.slice(from, to).trim(),
        if to < body.len() { "…" } else { "" }
    ]
}

fn plural_was(count: usize) -> &'static str {
    if count == 1 { " was" } else { "s were" }
}

/// The rendering half of `renderCommentSearch`, given what the worker answered.
pub fn render_comment_search(input: &SearchInput, offsets: Option<&[i64]>) -> JsStr {
    let Some(offsets) = offsets else {
        return js![
            "That pattern did not finish within 2 seconds on ",
            &input.item_key,
            " and was abandoned. Patterns with nested repetition — `(a+)+`, `(\\w+\\s*)+` — can take effectively forever; search for a literal phrase instead."
        ];
    };
    let matched: Vec<(&Row, JsStr)> = offsets
        .iter()
        .enumerate()
        .filter_map(|(index, at)| {
            let at = usize::try_from(*at).ok()?;
            Some((
                input.comments.get(index)?,
                excerpt_around(input.bodies.get(index)?, at),
            ))
        })
        .collect();

    if matched.is_empty() {
        let caveat = if input.truncated > 0 {
            format!(
                " {} comment{} long enough to be matched only in part.",
                input.truncated,
                plural_was(input.truncated)
            )
        } else {
            String::new()
        };
        return js![
            "No comment on ",
            &input.item_key,
            " matches that pattern.",
            &caveat
        ];
    }

    let shown = &matched[..matched.len().min(MAX_SEARCH_MATCHES)];
    let mut lines = vec![
        js![
            "# ",
            &matched.len().to_string(),
            " comment",
            if matched.len() == 1 { "" } else { "s" },
            " on ",
            &input.item_key,
            " match that pattern"
        ],
        JsStr::new(),
    ];
    for (comment, excerpt) in shown {
        let written = comment_timestamp(&comment.get("created_at"));
        let pinned = if comment.get("pinned").truthy() {
            " [pinned]"
        } else {
            ""
        };
        let when = written.map_or_else(JsStr::new, |written| js![" — ", &written]);
        lines.push(js![
            "### ",
            &describe_author(comment),
            " — ",
            &comment.str("kind"),
            pinned,
            &when
        ]);
        lines.push(js!["ID: ", &comment.str("id")]);
        let parent = comment.get("parent_id");
        if parent.truthy() {
            lines.push(js![
                "A reply — read the exchange with `comment_read` on ",
                &parent.display()
            ]);
        }
        lines.extend([JsStr::new(), excerpt.clone(), JsStr::new()]);
        let attachments = input.by_comment.get(&comment.get("id"));
        lines.extend(
            attachments
                .iter()
                .map(|attachment| attachment_metadata(attachment, &JsStr::new())),
        );
        if !attachments.is_empty() {
            lines.push(JsStr::new());
        }
    }
    let further = matched.len() - shown.len();
    if further > 0 {
        lines.push(js![
            "[",
            &further.to_string(),
            " further match",
            if further == 1 { "" } else { "es" },
            " not shown — narrow the pattern.]"
        ]);
    }
    if input.truncated > 0 {
        lines.push(js![
            "[",
            &input.truncated.to_string(),
            " comment",
            plural_was(input.truncated),
            " long enough that only the first ",
            &MAX_SEARCH_BODY.to_string(),
            " characters were searched.]"
        ]);
    }
    JsStr::join(&lines, "\n").trim_end()
}

// ── Memory ────────────────────────────────────────────────────

/// One scope a turn may read, from `EO_MCP_MEMORY_SCOPES`.
#[derive(Clone, Debug)]
pub struct Scope {
    pub kind: JsStr,
    pub id: JsStr,
    pub name: JsStr,
}

fn scope_title(scope: &Scope) -> JsStr {
    let kind = if scope.kind.eq_str("project") {
        "Project"
    } else if scope.kind.eq_str("workspace") {
        "Workspace"
    } else {
        "Container"
    };
    js![kind, ": ", &scope.name, " (scope ", &scope.id, ")"]
}

fn entries_word(count: &Val) -> &'static str {
    if matches!(count, Val::Num(number) if *number == 1.0) {
        "entry"
    } else {
        "entries"
    }
}

pub fn render_memory_scopes(db: &Db, scopes: &[Scope]) -> Rendered<JsStr> {
    let mut lines = vec![JsStr::from("Memory you may read:"), JsStr::new()];
    for scope in scopes {
        let row = db.one(
            "SELECT count(*) AS count FROM memories WHERE scope_kind = ? AND scope_id = ? AND retired_at IS NULL",
            &[Param::Text(&scope.kind), Param::Text(&scope.id)],
        )?;
        let count = row.map_or(Val::Undefined, |row| row.get("count"));
        let count = if count.is_nullish() {
            Val::Num(0.0)
        } else {
            count
        };
        lines.push(js![
            "- ",
            &scope_title(scope),
            " — ",
            &count.display(),
            " ",
            entries_word(&count)
        ]);
    }
    lines.extend([
        JsStr::new(),
        JsStr::from("List one with `scope`, and read an entry with `entryId`."),
    ]);
    Ok(JsStr::join(&lines, "\n"))
}

pub fn render_memory_listing(db: &Db, scope: &Scope) -> Rendered<JsStr> {
    let rows = db.all(
        "SELECT id, body, created_at FROM memories WHERE scope_kind = ? AND scope_id = ? AND retired_at IS NULL ORDER BY created_at DESC, id DESC",
        &[Param::Text(&scope.kind), Param::Text(&scope.id)],
    )?;
    if rows.is_empty() {
        return Ok(js![&scope_title(scope), "\n\nThis scope holds no entries."]);
    }
    let mut lines = vec![
        js![
            &scope_title(scope),
            " — ",
            &rows.len().to_string(),
            " ",
            if rows.len() == 1 { "entry" } else { "entries" },
            ", newest first"
        ],
        JsStr::new(),
    ];
    for row in &rows {
        let body = row.get("body").to_js_string();
        let first = body.split_newlines().into_iter().next().unwrap_or_default();
        let line = if first.len() > MEMORY_LISTING_LINE {
            js![&first.slice(0, MEMORY_LISTING_LINE), "…"]
        } else {
            first
        };
        lines.push(js![
            "- ",
            &row.str("id"),
            " (written ",
            &memory_written(&row.get("created_at"))?,
            "): ",
            &line
        ]);
    }
    lines.extend([
        JsStr::new(),
        JsStr::from("Read one in full with `entryId`."),
    ]);
    Ok(JsStr::join(&lines, "\n"))
}

pub fn render_memory_entry(row: &Row, scope: &Scope) -> Rendered<JsStr> {
    let mut lines = vec![js![
        "Memory entry ",
        &row.str("id"),
        " — ",
        &scope_title(scope),
        ", written ",
        &memory_written(&row.get("created_at"))?
    ]];
    let retired_at = row.get("retired_at");
    if !retired_at.is_nullish() {
        lines.push(JsStr::new());
        lines.push(js![
            "Retired ",
            &memory_written(&retired_at)?,
            " (",
            &row.get("retired_reason").or_display("retired"),
            "): it is not delivered to runs any more."
        ]);
    }
    lines.push(JsStr::new());
    lines.push(row.get("body").to_js_string());
    Ok(JsStr::join(&lines, "\n"))
}

// ── Configuration ─────────────────────────────────────────────

/// `summarizeInstructions`.
fn summarize_instructions(instructions: &Val) -> Option<JsStr> {
    let text = if instructions.is_nullish() {
        JsStr::new()
    } else {
        instructions.to_js_string()
    };
    text.split_newlines()
        .into_iter()
        .map(|raw| raw.trim())
        .find(|line| {
            !line.is_empty() && !line.starts_with_str("<!--") && !line.starts_with_str("#")
        })
}

fn holds_work(db: &Db, pipeline_id: &Val) -> Rendered<bool> {
    let steps = db.all(
        "SELECT off_board FROM pipeline_steps WHERE pipeline_id = ?",
        &[Param::Value(pipeline_id)],
    )?;
    Ok(steps.is_empty() || steps.iter().any(|step| !step.get("off_board").truthy()))
}

pub fn render_pipeline_list(db: &Db) -> Rendered<JsStr> {
    let pipelines = db.all(
        "SELECT * FROM pipelines WHERE archived_at IS NULL ORDER BY position, id",
        &[],
    )?;
    let mut listed = Vec::new();
    for pipeline in pipelines {
        if holds_work(db, &pipeline.get("id"))? {
            listed.push(pipeline);
        }
    }
    if listed.is_empty() {
        return Ok(JsStr::from("There are no pipelines yet."));
    }
    let mut lines = vec![JsStr::from("# Pipelines"), JsStr::new()];
    for pipeline in &listed {
        let steps = db.all(
            "SELECT id FROM pipeline_steps WHERE pipeline_id = ? AND off_board = 0",
            &[Param::Value(&pipeline.get("id"))],
        )?;
        let entry = pipeline
            .get("entry_step_id")
            .or_display("nowhere — work cannot enter it");
        lines.push(js![
            "- `",
            &pipeline.str("id"),
            "` **",
            &pipeline.str("name"),
            "** — ",
            &steps.len().to_string(),
            " step(s); work enters at ",
            &entry
        ]);
    }
    Ok(JsStr::join(&lines, "\n"))
}

pub fn render_pipeline(db: &Db, pipeline_id: &JsStr) -> Rendered<Option<JsStr>> {
    let Some(pipeline) = db.one(
        "SELECT * FROM pipelines WHERE id = ?",
        &[Param::Text(&pipeline_id.trim())],
    )?
    else {
        return Ok(None);
    };
    let id = pipeline.get("id");
    let steps = db.all(
        "SELECT s.*, a.name AS agent_name, a.role AS agent_role FROM pipeline_steps s LEFT JOIN agents a ON a.id = s.agent_id WHERE s.pipeline_id = ? AND s.off_board = 0 ORDER BY s.position, s.id",
        &[Param::Value(&id)],
    )?;
    let routes = db.all(
        "SELECT * FROM step_routes WHERE pipeline_id = ? ORDER BY from_step_id, position",
        &[Param::Value(&id)],
    )?;
    let mut counts: Vec<(Val, Val)> = Vec::new();
    for row in db.all("SELECT step_id, COUNT(*) AS n FROM items WHERE step_id IS NOT NULL AND archived_at IS NULL GROUP BY step_id", &[])? {
        let key = row.get("step_id");
        match counts.iter_mut().find(|(existing, _)| existing.same_value_zero(&key)) {
            Some(entry) => entry.1 = row.get("n"),
            None => counts.push((key, row.get("n"))),
        }
    }

    let mut lines = vec![
        js!["# ", &pipeline.str("name")],
        JsStr::new(),
        js!["- id: ", &pipeline.str("id")],
        js![
            "- work enters at: ",
            &pipeline
                .get("entry_step_id")
                .or_display("**nowhere — this pipeline cannot receive work**")
        ],
        JsStr::new(),
        JsStr::from("## Steps"),
        JsStr::new(),
    ];
    if steps.is_empty() {
        lines.push(JsStr::from("It has none."));
    }
    for step in &steps {
        let step_type = step.get("type");
        let action = step.get("entry_action").or_display("nothing");
        let owner = if step_type.is_str("user") {
            JsStr::from("waits for the person")
        } else if step_type.is_str("builtin") {
            js!["EO runs `", &action, "`"]
        } else if step.get("agent_name").is_nullish() {
            js!["nobody runs `", &action, "` — the step names no agent"]
        } else {
            js![
                "**",
                &step.str("agent_name"),
                "** (`",
                &step.str("agent_role"),
                "`) runs `",
                &action,
                "`"
            ]
        };
        let flags: Vec<&str> = [
            step.get("is_terminal").truthy().then_some("terminal"),
            step.get("plan_mode").truthy().then_some("plans first"),
        ]
        .into_iter()
        .flatten()
        .collect();
        let held = counts
            .iter()
            .find(|(key, _)| key.same_value_zero(&step.get("id")))
            .map(|(_, held)| held.clone())
            .filter(|held| !held.is_nullish())
            .unwrap_or(Val::Num(0.0));
        let flag_text = if flags.is_empty() {
            String::new()
        } else {
            format!(" ({})", flags.join(", "))
        };
        lines.push(js![
            "- `",
            &step.str("id"),
            "` **",
            &step.str("name"),
            "** — ",
            &owner,
            &flag_text
        ]);
        if matches!(held, Val::Num(number) if number > 0.0) {
            lines.push(js![
                "  - ",
                &held.display(),
                " ticket(s) sitting here right now"
            ]);
        }
        let summary = step.get("instructions_summary");
        if summary.truthy() {
            lines.push(js!["  - ", &summary.display()]);
        }
    }

    lines.extend([JsStr::new(), JsStr::from("## Routes"), JsStr::new()]);
    if routes.is_empty() {
        lines.push(JsStr::from(
            "It declares none, so nothing can move through it.",
        ));
    }
    for route in &routes {
        lines.push(js![
            "- `",
            &route.str("from_step_id"),
            "` / `",
            &route.str("result_key"),
            "` → `",
            &route.str("target"),
            "` (",
            &route.str("label"),
            ")"
        ]);
    }
    Ok(Some(JsStr::join(&lines, "\n")))
}

pub fn render_agents(db: &Db) -> Rendered<JsStr> {
    let agents = db.all(
        "SELECT * FROM agents WHERE archived_at IS NULL ORDER BY name",
        &[],
    )?;
    if agents.is_empty() {
        return Ok(JsStr::from(
            "There are no agents configured, so no step can be owned by a role.",
        ));
    }
    let steps = db.all("SELECT s.*, p.name AS pipeline_name FROM pipeline_steps s JOIN pipelines p ON p.id = s.pipeline_id WHERE s.off_board = 0", &[])?;
    let mut lines = vec![JsStr::from("# Agents"), JsStr::new()];
    for agent in &agents {
        let model = agent.get("model");
        let model = if model.truthy() {
            js!["/", &model.display()]
        } else {
            JsStr::new()
        };
        let state = if agent.get("enabled").truthy() {
            ""
        } else {
            ", **disabled**"
        };
        lines.extend([
            js!["## ", &agent.str("name")],
            JsStr::new(),
            js!["- role: `", &agent.str("role"), "`"],
            js!["- backend: ", &agent.str("provider"), &model, state],
        ]);
        let summary = summarize_instructions(&agent.get("instructions"))
            .unwrap_or_else(|| JsStr::from("nothing — it has no instructions yet"));
        lines.push(js!["- what it does: ", &summary]);
        let agent_id = agent.get("id");
        let owned: Vec<&Row> = steps
            .iter()
            .filter(|step| step.get("agent_id").strict_eq(&agent_id))
            .collect();
        if owned.is_empty() {
            lines.push(JsStr::from("- owns no steps"));
        } else {
            lines.push(JsStr::from("- owns:"));
            for step in owned {
                let action = step.get("entry_action");
                let action = if action.truthy() {
                    js![" (`", &action.display(), "`)"]
                } else {
                    JsStr::new()
                };
                lines.push(js![
                    "  - ",
                    &step.str("pipeline_name"),
                    " / ",
                    &step.str("name"),
                    &action
                ]);
            }
        }
        lines.push(JsStr::new());
    }
    lines.push(JsStr::from(
        "Use `agent_read` for an agent's full instructions before deciding it cannot do a job.",
    ));
    Ok(JsStr::join(&lines, "\n"))
}

pub fn render_agent(db: &Db, name: &JsStr) -> Rendered<Option<JsStr>> {
    let wanted = name.trim().to_lowercase();
    let mut found = None;
    for candidate in db.all("SELECT * FROM agents", &[])? {
        // `candidate.name.toLowerCase()` exists only on a string.
        let Val::Str(candidate_name) = candidate.get("name") else {
            return Err(Threw);
        };
        if candidate_name.to_lowercase() == wanted {
            found = Some(candidate);
            break;
        }
    }
    let Some(agent) = found else { return Ok(None) };
    let model = agent.get("model");
    let lines = [
        js!["# ", &agent.str("name")],
        JsStr::new(),
        js!["- role: `", &agent.str("role"), "`"],
        js![
            "- backend: ",
            &agent.str("provider"),
            &(if model.truthy() {
                js!["/", &model.display()]
            } else {
                JsStr::new()
            })
        ],
        js![
            "- enabled: ",
            if agent.get("enabled").truthy() {
                "yes"
            } else {
                "no"
            }
        ],
        JsStr::new(),
        JsStr::from("## Instructions"),
        JsStr::new(),
        agent.get("instructions").join_display(),
    ];
    Ok(Some(JsStr::join(&lines, "\n")))
}

pub fn render_runtimes(db: &Db, runtime_root: Option<&JsStr>) -> Rendered<JsStr> {
    let known: [(&str, &str, &[&str]); 2] = [
        (
            "claude",
            "Claude Code",
            &["claude@", "@anthropic-ai/claude-agent-sdk@"],
        ),
        ("codex", "Codex", &["codex@"]),
    ];
    let root = runtime_root.filter(|root| !root.is_empty());
    let entries: Vec<JsStr> = match root {
        Some(root) => std::fs::read_dir(root.to_lossy())
            .map(|read| {
                read.filter_map(Result::ok)
                    .map(|entry| JsStr::from(entry.file_name().to_string_lossy().as_ref()))
                    .collect()
            })
            .unwrap_or_default(),
        None => Vec::new(),
    };
    let mut lines = vec![
        JsStr::from("# Runtimes"),
        JsStr::new(),
        JsStr::from(
            "EO ships these and no others. Adding another is a change to EO itself, not configuration.",
        ),
        JsStr::new(),
    ];
    for (id, label, prefixes) in known {
        let installed = entries.iter().any(|entry| {
            prefixes.iter().any(|prefix| entry.starts_with_str(prefix))
                && !entry.ends_with_str(".partial")
        });
        let key = JsStr::from(format!("runtimes.enabled.{id}"));
        let setting = db.one(
            "SELECT value FROM app_settings WHERE key = ?",
            &[Param::Text(&key)],
        )?;
        let enabled = match setting {
            Some(setting) => {
                let value = setting.get("value");
                let text = if value.is_undefined() {
                    JsStr::from("undefined")
                } else {
                    value.to_js_string()
                };
                !matches!(json::parse(&text).map_err(|_| Threw)?, Json::Bool(false))
            }
            None => true,
        };
        let state = if root.is_none() {
            "cannot tell whether it is installed"
        } else if installed {
            if enabled {
                "installed and enabled"
            } else {
                "installed but disabled"
            }
        } else {
            "not installed"
        };
        lines.push(js!["- `", id, "` **", label, "** — ", state]);
    }
    lines.extend([JsStr::new(), JsStr::from("Installing one downloads it from npm and grants standing permission to update it, so propose it and let the person agree.")]);
    Ok(JsStr::join(&lines, "\n"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn writes_an_instant_as_date_does() {
        assert_eq!(iso_string(0.0).as_deref(), Some("1970-01-01T00:00:00.000Z"));
        assert_eq!(
            iso_string(1_767_225_600_123.9).as_deref(),
            Some("2026-01-01T00:00:00.123Z")
        );
        assert_eq!(
            iso_string(-1.5).as_deref(),
            Some("1969-12-31T23:59:59.999Z")
        );
        assert_eq!(
            iso_string(8.64e15).as_deref(),
            Some("+275760-09-13T00:00:00.000Z")
        );
        assert_eq!(
            iso_string(-8.64e15).as_deref(),
            Some("-271821-04-20T00:00:00.000Z")
        );
        assert_eq!(
            iso_string(-62_198_755_200_000.0).as_deref(),
            Some("-000001-01-01T00:00:00.000Z")
        );
        assert_eq!(iso_string(8.64e15 + 1.0), None);
        assert_eq!(iso_string(f64::NAN), None);
    }

    #[test]
    fn cuts_an_excerpt_off_a_surrogate_pair() {
        let mut body = JsStr::from("a".repeat(119).as_str());
        body.push_str("😀x");
        let excerpt = excerpt_around(&body, 240);
        assert!(!excerpt.has_lone_surrogate());
    }
}
