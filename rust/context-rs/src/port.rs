//! The Rust port of `packages/engine/src/context.ts`: `estimateTokens` and `fitCommentThread`,
//! with everything `fitCommentThread` reaches. The three `assemble*` functions stay in
//! TypeScript, because their inputs carry functions.
//!
//! A faithful translation: the values are read with JS semantics (`eo_js`), so an input the
//! types never promised answers as the original answers it. Comments are kept by their index in
//! the sorted thread, but every map and set is keyed by `comment.id`, as the original's are, so
//! two comments sharing an id still behave as one key.

#![forbid(unsafe_code)]

use eo_js::{Js, Kind};
use serde_json::{Value, json};
use std::borrow::Cow;
use std::cell::RefCell;
use std::collections::HashMap;

// recorded-literal: the constant EO_TOOL_PREFIX from @eo/core
const EO_TOOL_PREFIX: &str = "mcp__eo__";
/// What a thread renders under when the caller says nothing else.
const COMMENT_THREAD_HEADING: &str = "## Comments";
/// The most replies one `comment_read` answers with (KAN-101).
const RETRIEVABLE_REPLY_LIMIT: usize = 50;
/// Where V8 would run out of stack on a reply chain that loops through a shared id.
const MAX_DEPTH: usize = 5_000;

/// Port of `eoToolName` (`packages/core/src/agent-capabilities.ts`).
fn eo_tool_name(name: &str) -> String {
    format!("{EO_TOOL_PREFIX}{name}")
}

/// A JS value as a `Map`/`Set` key: SameValueZero, objects by identity.
#[derive(Clone, PartialEq, Eq, Hash)]
enum Key {
    Undefined,
    Null,
    Bool(bool),
    Num(u64),
    Str(String),
    Units(Vec<u16>),
    Obj(usize),
}

fn key(v: &Js<'_>) -> Key {
    match v.kind() {
        Kind::Undefined => Key::Undefined,
        Kind::Null => Key::Null,
        Kind::Bool(b) => Key::Bool(b),
        Kind::Number(n) if n.is_nan() => Key::Num(f64::NAN.to_bits()),
        Kind::Number(n) => Key::Num(if n == 0.0 { 0 } else { n.to_bits() }),
        Kind::String(u) => String::from_utf16(&u).map_or(Key::Units(u), Key::Str),
        Kind::Array(_) | Kind::Object(_) => {
            Key::Obj(v.json().map_or(0, |j| std::ptr::from_ref(j) as usize))
        }
    }
}

/// `c[field]` when it is a plain JSON string: a fast path for the shape every comment has.
fn plain_str<'v>(c: &'v Value, field: &str) -> Option<&'v str> {
    c.get(field)?.as_str()
}

fn key_of(c: &Value, field: &str) -> Result<Key, String> {
    if let Some(s) = plain_str(c, field) {
        return Ok(Key::Str(s.to_owned()));
    }
    Ok(key(&Js::of(c).get(field)?))
}

/// `c[field] === literal`.
fn is(c: &Value, field: &str, literal: &str) -> Result<bool, String> {
    if let Some(s) = plain_str(c, field) {
        return Ok(s == literal);
    }
    Ok(Js::of(c).get(field)?.is_str(literal))
}

fn truthy(c: &Value, field: &str) -> Result<bool, String> {
    if let Some(s) = plain_str(c, field) {
        return Ok(!s.is_empty());
    }
    Ok(Js::of(c).get(field)?.truthy())
}

/// `${c[field]}`.
fn text(c: &Value, field: &str) -> Result<String, String> {
    if let Some(s) = plain_str(c, field) {
        return Ok(s.to_owned());
    }
    Ok(Js::of(c).get(field)?.to_js_string())
}

/// `c.attachments.length === 0`.
fn no_attachments(c: &Value) -> Result<bool, String> {
    let this = Js::of(c);
    let attachments = this.get("attachments")?;
    Ok(attachments.get("length")?.strict_eq(&Js::owned(json!(0))))
}

/// The string a `.split` is called on, or the error calling it on anything else throws.
fn splittable(v: &Js<'_>, name: &str) -> Result<String, String> {
    match v.as_string() {
        Some(s) => Ok(s),
        None => {
            v.get("split")?;
            Err(format!("TypeError: {name}.split is not a function"))
        }
    }
}

fn plural(n: usize, one: &'static str, many: &'static str) -> &'static str {
    if n == 1 { one } else { many }
}

/// JS `string.length`: UTF-16 code units.
fn js_len(s: &str) -> usize {
    // One unit per character, two for those outside the BMP (a four-byte UTF-8 lead).
    s.bytes()
        .map(|b| usize::from(b & 0xC0 != 0x80) + usize::from(b >= 0xF0))
        .sum()
}

fn tokens(text: &str) -> f64 {
    (js_len(text) as f64 / 4.0).ceil()
}

/// Port of `estimateTokens` (`packages/engine/src/context.ts:462`).
pub fn estimate_tokens(text: String) -> Result<f64, String> {
    Ok(tokens(&text))
}

/// `this.localeCompare(that)`, where `name` is how the original spells `this`.
fn locale_compare(this: &Js<'_>, that: &Js<'_>, name: &str) -> Result<f64, String> {
    this.get("localeCompare")?;
    match this.as_string() {
        Some(a) => Ok(collate(&a, &that.to_js_string())),
        None => Err(format!("TypeError: {name}.localeCompare is not a function")),
    }
}

/// Accented letters and the base and combining mark they decompose to (NFD), per mark.
const COMPOSED: [(char, &str, &str); 8] = [
    ('\u{300}', "AEIOUaeiou", "ÀÈÌÒÙàèìòù"),
    (
        '\u{301}',
        "AEIOUYaeiouyΑΕΗΙΟΥΩαεηιουω",
        "ÁÉÍÓÚÝáéíóúýΆΈΉΊΌΎΏάέήίόύώ",
    ),
    ('\u{302}', "AEIOUaeiou", "ÂÊÎÔÛâêîôû"),
    ('\u{303}', "ANOano", "ÃÑÕãñõ"),
    ('\u{307}', "I", "İ"),
    ('\u{308}', "AEIOUaeiouyΙΥιυ", "ÄËÏÖÜäëïöüÿΪΫϊϋ"),
    ('\u{30A}', "Aa", "Åå"),
    ('\u{327}', "Cc", "Çç"),
];
/// Whitespace, then punctuation and ASCII symbols, in CLDR root order.
const VARIABLE: &str = "\t\n\u{b}\u{c}\r\u{85} \u{a0}_-,;:!?.'\"()[]{}@*/\\&#%`^+<=>|~";
/// The combining marks whose secondary order is not their code point order.
const MARKS: &str = "\u{301}\u{300}\u{306}\u{302}\u{30C}\u{30A}\u{308}\u{30B}\u{303}\u{307}";
const COMMON: u32 = 5;

/// The collation elements of one character, as `[primary, secondary, tertiary]`.
fn weights(c: char, out: &mut Vec<[u32; 3]>) {
    let cp = u32::from(c);
    if matches!(cp, 0..=8 | 0xE..=0x1F | 0x7F..=0x84 | 0x86..=0x9F | 0x200B..=0x200F | 0x2060..=0x2064 | 0xFEFF)
    {
        return; // ignorable: controls and format characters, the byte order mark among them
    }
    if (0x300..=0x36F).contains(&cp) {
        let rank = MARKS
            .chars()
            .position(|m| m == c)
            .map_or(0x40 + cp - 0x300, |i| 0x20 + i as u32);
        out.push([0, rank, COMMON]);
        return;
    }
    for (mark, bases, composed) in if c.is_ascii() { &[][..] } else { &COMPOSED } {
        if let Some(i) = composed.chars().position(|x| x == c) {
            weights(bases.chars().nth(i).unwrap_or(c), out);
            weights(*mark, out);
            return;
        }
    }
    if c == 'ß' {
        out.extend([[0x30_0000 + 18 * 2, COMMON, COMMON + 2]; 2]);
        return;
    }
    let lower = c.to_lowercase().next().unwrap_or(c);
    let tertiary = match c {
        'ς' => COMMON + 2,
        _ if lower == c => COMMON,
        _ => COMMON + 1,
    };
    let lc = u32::from(lower);
    let primary = if lower.is_ascii_lowercase() {
        0x30_0000 + (lc - u32::from('a')) * 2
    } else if c.is_ascii_digit() {
        0x20_0000 + cp
    } else if let Some(i) = VARIABLE.chars().position(|x| x == c) {
        1 + i as u32
    } else if c == '$' {
        0x1F_0000 // currency: after the other symbols
    } else if (0x3B1..=0x3C9).contains(&lc) {
        0x31_0000 + if lc == 0x3C2 { 0x3C3 } else { lc }
    } else if (0x3041..=0x3096).contains(&cp) || (0x30A1..=0x30F6).contains(&cp) {
        let kana = if cp >= 0x30A1 { cp - 0x60 } else { cp };
        out.push([
            0x32_0000 + kana,
            COMMON,
            if cp >= 0x30A1 { COMMON + 1 } else { COMMON },
        ]);
        return;
    } else if c.is_alphanumeric() {
        0x40_0000 + lc
    } else {
        0x1000 + cp // other symbols, emoji among them: after punctuation, before digits
    };
    out.push([primary, COMMON, tertiary]);
}

/// `a.localeCompare(b)` in V8's default locale: an approximation of the ICU root collation
/// (non-ignorable punctuation; letters by base, then accents, then case) for the scripts EO's
/// comment ids and kinds are written in — Latin, Greek, kana, Han, digits, ASCII punctuation
/// and emoji.
fn collate(a: &str, b: &str) -> f64 {
    let plain = |s: &str| {
        s.bytes()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit())
    };
    if plain(a) && plain(b) {
        return match a.cmp(b) {
            std::cmp::Ordering::Less => -1.0,
            std::cmp::Ordering::Equal => 0.0,
            std::cmp::Ordering::Greater => 1.0,
        }; // digits, then letters, with nothing at the lower levels: byte order is the order
    }
    let elements = |s: &str| {
        let mut out = Vec::new();
        s.chars().for_each(|c| weights(c, &mut out));
        out
    };
    let (x, y) = (elements(a), elements(b));
    for level in 0..3 {
        let order = x
            .iter()
            .map(|w| w[level])
            .filter(|&w| w != 0)
            .cmp(y.iter().map(|w| w[level]).filter(|&w| w != 0));
        match order {
            std::cmp::Ordering::Less => return -1.0,
            std::cmp::Ordering::Greater => return 1.0,
            std::cmp::Ordering::Equal => {}
        }
    }
    0.0
}

fn too_deep(depth: usize) -> Result<(), String> {
    if depth > MAX_DEPTH {
        return Err("RangeError: Maximum call stack size exceeded".into());
    }
    Ok(())
}

/// The thread as a tree (`ReplyTree`), over the comments in time order.
struct Tree<'v> {
    sorted: Vec<&'v Value>,
    /// Each comment's `id`, as the slot of the first comment carrying it: what the
    /// original's maps and sets, keyed by id, are indexed by here.
    ids: Vec<usize>,
    replies_by_parent: Vec<Vec<usize>>,
    top_level: Vec<usize>,
    /// Each comment's rendering at a depth, unsuffixed: the same every time it is asked
    /// for, so each candidate count re-renders only what changed.
    rendered: RefCell<HashMap<(usize, usize), String>>,
}

impl Tree<'_> {
    /// `renderAttributedComment(comment, "> ".repeat(depth), suffix)`.
    fn render(&self, comment: usize, depth: usize, suffix: &str) -> Result<String, String> {
        let indent = "> ".repeat(depth);
        if !suffix.is_empty() {
            return render_attributed_comment(self.sorted[comment], &indent, suffix);
        }
        if let Some(text) = self.rendered.borrow().get(&(comment, depth)) {
            return Ok(text.clone());
        }
        let text = render_attributed_comment(self.sorted[comment], &indent, "")?;
        self.rendered
            .borrow_mut()
            .insert((comment, depth), text.clone());
        Ok(text)
    }

    fn replies(&self, comment: usize) -> &[usize] {
        &self.replies_by_parent[self.ids[comment]]
    }

    fn slots(&self) -> usize {
        self.replies_by_parent.len()
    }
}

/// Port of `buildReplyTree`.
fn build_reply_tree(sorted: Vec<&Value>) -> Result<Tree<'_>, String> {
    let mut present: HashMap<Key, usize> = HashMap::new();
    let mut ids = Vec::with_capacity(sorted.len());
    for comment in &sorted {
        let next = present.len();
        ids.push(*present.entry(key_of(comment, "id")?).or_insert(next));
    }
    let mut replies_by_parent = vec![Vec::new(); present.len()];
    let mut top_level = Vec::new();
    for (i, comment) in sorted.iter().enumerate() {
        let this = Js::of(comment);
        let parent = this.get("parentId")?;
        match present.get(&key(&parent)) {
            Some(&slot) if !parent.is_null() => replies_by_parent[slot].push(i),
            _ => top_level.push(i),
        }
    }
    Ok(Tree {
        sorted,
        ids,
        replies_by_parent,
        top_level,
        rendered: RefCell::default(),
    })
}

/// One thing the thread can give up (`TruncationStep`): a drop, or a collapse.
struct Step {
    collapse: bool,
    comment: usize,
    removes: Vec<usize>,
}

/// What `planTruncation`'s walk learns: what is an answer, and whose.
struct Plan {
    size_by_id: Vec<Option<usize>>,
    under_question: Vec<bool>,
    answers_by_question: Vec<Vec<usize>>,
}

impl Plan {
    /// How many comments hang below one — what a fetch by its id has to reach.
    fn subtree_size(
        &mut self,
        tree: &Tree<'_>,
        comment: usize,
        depth: usize,
    ) -> Result<usize, String> {
        too_deep(depth)?;
        if let Some(cached) = self.size_by_id[tree.ids[comment]] {
            return Ok(cached);
        }
        let mut total = 0;
        for &reply in tree.replies(comment) {
            total += 1 + self.subtree_size(tree, reply, depth + 1)?;
        }
        self.size_by_id[tree.ids[comment]] = Some(total);
        Ok(total)
    }

    fn walk(
        &mut self,
        tree: &Tree<'_>,
        siblings: &[usize],
        owner: Option<usize>,
        depth: usize,
    ) -> Result<(), String> {
        too_deep(depth)?;
        for &comment in siblings {
            if let Some(owner) = owner {
                self.under_question[tree.ids[comment]] = true;
                if !is(tree.sorted[comment], "kind", "question")? {
                    self.answers_by_question[tree.ids[owner]].push(comment);
                }
            }
            let question = is(tree.sorted[comment], "kind", "question")?;
            self.walk(
                tree,
                tree.replies(comment),
                if question { Some(comment) } else { owner },
                depth + 1,
            )?;
        }
        Ok(())
    }
}

fn all(
    items: &[usize],
    mut pred: impl FnMut(usize) -> Result<bool, String>,
) -> Result<bool, String> {
    for &item in items {
        if !pred(item)? {
            return Ok(false);
        }
    }
    Ok(true)
}

/// Port of `planTruncation`: everything the thread may give up, least valuable first.
fn plan_truncation(tree: &Tree<'_>) -> Result<Vec<Step>, String> {
    let mut plan = Plan {
        size_by_id: vec![None; tree.slots()],
        under_question: vec![false; tree.slots()],
        answers_by_question: vec![Vec::new(); tree.slots()],
    };
    plan.walk(tree, &tree.top_level, None, 0)?;

    let mut collapsible = Vec::new();
    for (i, &comment) in tree.sorted.iter().enumerate() {
        if !is(comment, "kind", "question")? {
            continue;
        }
        let answers = plan.answers_by_question[tree.ids[i]].clone();
        if answers.is_empty() || plan.subtree_size(tree, i, 0)? > RETRIEVABLE_REPLY_LIMIT {
            continue;
        }
        let keep = all(&answers, |a| {
            let answer = tree.sorted[a];
            Ok(!truthy(answer, "pinned")? && no_attachments(answer)?)
        })?;
        if keep {
            collapsible.push((i, answers));
        }
    }

    let mut steps = Vec::new();
    for (i, &comment) in tree.sorted.iter().enumerate() {
        let chatter = !is(comment, "authorType", "human")?
            && !truthy(comment, "pinned")?
            && no_attachments(comment)?
            && !is(comment, "kind", "question")?
            && !is(comment, "kind", "output")?
            && !plan.under_question[tree.ids[i]];
        if chatter {
            steps.push(Step {
                collapse: false,
                comment: i,
                removes: vec![i],
            });
        }
    }
    steps.extend(collapsible.into_iter().map(|(comment, removes)| Step {
        collapse: true,
        comment,
        removes,
    }));
    Ok(steps)
}

/// Port of `attachmentLine`.
fn attachment_line(attachment: &Value, indent: &str) -> Result<String, String> {
    let f = |field| text(attachment, field);
    Ok(format!(
        "{indent}- ID: {}; name: {}; MIME type: {}; size: {} bytes; origin: {}; synchronization state: {}",
        f("id")?,
        f("name")?,
        f("mimeType")?,
        f("size")?,
        f("origin")?,
        f("synchronizationState")?
    ))
}

/// Port of `renderOutputInstead`: what an output comment says where its body would go.
fn render_output_instead(comment: &Value) -> Result<String, String> {
    let this = Js::of(comment);
    let body = this.get("body")?;
    let lines = if body.is_str("") {
        0
    } else {
        splittable(&body, "comment.body")?.split('\n').count()
    };
    Ok(format!(
        "(An output, {lines} line{} long, not repeated here — read it with `{}` on {}. The latest output on this ticket is the ticket's current one.)",
        plural(lines, "", "s"),
        eo_tool_name("comment_read"),
        text(comment, "id")?
    ))
}

/// Port of `renderAttributedComment`.
fn render_attributed_comment(
    comment: &Value,
    indent: &str,
    head_suffix: &str,
) -> Result<String, String> {
    let who = if truthy(comment, "authorRole")? {
        format!(
            "{} ({})",
            text(comment, "authorName")?,
            text(comment, "authorRole")?
        )
    } else {
        text(comment, "authorName")?
    };
    let pin = if truthy(comment, "pinned")? {
        " [pinned]"
    } else {
        ""
    };
    let head = format!(
        "{indent}**{who}** — {}{pin}{head_suffix}",
        text(comment, "kind")?
    );
    let output = is(comment, "kind", "output")?;
    let body = if output {
        Some(render_output_instead(comment)?)
    } else {
        None
    };
    let this = Js::of(comment);
    let raw = this.get("body")?;
    let body = match (
        body.or_else(|| plain_str(comment, "body").map(str::to_owned)),
        indent.is_empty(),
    ) {
        (Some(text), true) => text,
        (None, true) if raw.is_nullish() => String::new(), // `join` writes nullish as nothing
        (None, true) => raw.to_js_string(),
        (text, false) => {
            let text = match text {
                Some(text) => text,
                None => splittable(&raw, "text")?,
            };
            text.split('\n')
                .map(|line| format!("{indent}{line}"))
                .collect::<Vec<_>>()
                .join("\n")
        }
    };
    let this = Js::of(comment);
    let attachments = this.get("attachments")?;
    let attachment_lines = attachments
        .array_for("map", "comment.attachments")?
        .iter()
        .map(|attachment| attachment_line(attachment, indent))
        .collect::<Result<Vec<_>, _>>()?;
    let mut lines = vec![head, body];
    if !attachment_lines.is_empty() {
        lines.push(format!(
            "{indent}Attachments (metadata only; use `{}` for content):",
            eo_tool_name("attachment_read")
        ));
        lines.extend(attachment_lines);
    }
    Ok(lines.join("\n"))
}

/// Port of `summarizeDropped`: kinds and counts, kinds in locale order.
fn summarize_dropped(tree: &Tree<'_>, dropped: &[usize]) -> Result<String, String> {
    let mut counts: Vec<(Key, Value, usize)> = Vec::new();
    for &comment in dropped {
        let kind = Js::of(tree.sorted[comment]).get("kind")?.to_value();
        let k = key(&Js::of(&kind));
        match counts.iter_mut().find(|(seen, _, _)| *seen == k) {
            Some(entry) => entry.2 += 1,
            None => counts.push((k, kind, 1)),
        }
    }
    eo_js::sort(&mut counts, |(_, a, _), (_, b, _)| {
        locale_compare(&Js::of(a), &Js::of(b), "a")
    })?;
    Ok(counts
        .iter()
        .map(|(_, kind, count)| {
            format!(
                "{count} {}{}",
                Js::of(kind).to_js_string(),
                plural(*count, "", "s")
            )
        })
        .collect::<Vec<_>>()
        .join(", "))
}

/// What each applied step means to `renderCommentThread`.
struct Render<'t, 'v> {
    tree: &'t Tree<'v>,
    dropped_ids: Vec<bool>,
    hidden_ids: Vec<bool>,
    hidden_count_by_question: Vec<Option<usize>>,
}

impl Render<'_, '_> {
    /// `renderLevel`: one run of siblings, and everything filed under them.
    fn level(
        &self,
        siblings: &[usize],
        depth: usize,
        blocks: &mut Vec<String>,
    ) -> Result<(), String> {
        too_deep(depth)?;
        let tree = self.tree;
        let indent = "> ".repeat(depth);
        let mut i = 0;
        while i < siblings.len() {
            let comment = siblings[i];
            let id = tree.ids[comment];
            if self.hidden_ids[id] {
                self.level(tree.replies(comment), depth + 1, blocks)?;
                i += 1;
                continue;
            }
            if !self.dropped_ids[id] {
                let suffix = match self.hidden_count_by_question[id] {
                    None => String::new(),
                    Some(hidden) => format!(
                        " ({hidden} {} hidden to fit the budget — read them with `{}` on {})",
                        plural(hidden, "reply", "replies"),
                        eo_tool_name("comment_read"),
                        text(tree.sorted[comment], "id")?
                    ),
                };
                blocks.push(tree.render(comment, depth, &suffix)?);
                self.level(tree.replies(comment), depth + 1, blocks)?;
                i += 1;
                continue;
            }
            let mut j = i;
            while j < siblings.len() && self.dropped_ids[tree.ids[siblings[j]]] {
                j += 1;
            }
            let run = &siblings[i..j];
            blocks.push(format!(
                "{indent}[{} earlier agent comment{} omitted: {}]",
                run.len(),
                plural(run.len(), "", "s"),
                summarize_dropped(tree, run)?
            ));
            for &dropped in run {
                self.level(tree.replies(dropped), depth + 1, blocks)?;
            }
            i = j;
        }
        Ok(())
    }
}

/// Port of `renderCommentThread`.
fn render_comment_thread(
    tree: &Tree<'_>,
    applied: &[Step],
    heading: &str,
) -> Result<String, String> {
    if tree.sorted.is_empty() {
        return Ok(format!("{heading}\n\nNone yet."));
    }
    let mut render = Render {
        tree,
        dropped_ids: vec![false; tree.slots()],
        hidden_ids: vec![false; tree.slots()],
        hidden_count_by_question: vec![None; tree.slots()],
    };
    for step in applied {
        let id = tree.ids[step.comment];
        if !step.collapse {
            render.dropped_ids[id] = true;
            continue;
        }
        render.hidden_count_by_question[id] = Some(step.removes.len());
        for &answer in &step.removes {
            render.hidden_ids[tree.ids[answer]] = true;
        }
    }
    let mut blocks = Vec::new();
    render.level(&tree.top_level, 0, &mut blocks)?;
    Ok(format!("{heading}\n\n{}", blocks.join("\n\n")))
}

/// Port of `floorStepCount`: the fewest steps that could conceivably fit the budget.
fn floor_step_count(
    tree: &Tree<'_>,
    steps: &[Step],
    whole: &str,
    token_budget: f64,
) -> Result<usize, String> {
    let over_chars = js_len(whole) as f64 - token_budget * 4.0;
    if over_chars <= 0.0 {
        return Ok(0);
    }
    let mut depth_by_id: Vec<Option<usize>> = vec![None; tree.slots()];
    let mut depths = 0;
    let mut frontier = tree.top_level.clone();
    let mut depth = 0;
    while !frontier.is_empty() {
        let mut next = Vec::new();
        for &comment in &frontier {
            if depth_by_id[tree.ids[comment]].is_some() {
                continue; // a parent cycle, if one ever existed
            }
            depth_by_id[tree.ids[comment]] = Some(depth);
            depths += 1;
            next.extend_from_slice(tree.replies(comment));
        }
        frontier = next;
        depth += 1;
    }
    if depths != tree.sorted.len() {
        return Ok(0);
    }
    let mut saved = 0.0;
    for (i, step) in steps.iter().enumerate() {
        if saved >= over_chars {
            return Ok(i);
        }
        for &removed in &step.removes {
            let depth = depth_by_id[tree.ids[removed]].unwrap_or(0);
            saved += (js_len(&tree.render(removed, depth, "")?) + 2) as f64;
        }
    }
    Ok(steps.len())
}

/// `[...comments]`: an array's elements, or a string's code points.
fn spread<'a>(comments: &'a Js<'_>) -> Result<Cow<'a, [Value]>, String> {
    match comments.kind() {
        Kind::Array(a) => Ok(Cow::Borrowed(a)),
        Kind::String(u) => Ok(Cow::Owned(
            char::decode_utf16(u)
                .map(|c| Value::String(c.map_or_else(|_| "\u{FFFD}".into(), String::from)))
                .collect(),
        )),
        _ => Err("TypeError: comments is not iterable".into()),
    }
}

/// Port of `fitCommentThread` (`packages/engine/src/context.ts:1085`).
pub fn fit_comment_thread(
    comments: Value,
    token_budget: Value,
    options: Value,
) -> Result<Value, String> {
    let options = if Js::of(&options).is_undefined() {
        json!({})
    } else {
        options
    };
    let options = Js::of(&options);
    let heading = options.get("heading")?;
    let heading = if heading.is_nullish() {
        COMMENT_THREAD_HEADING.into()
    } else {
        heading.to_js_string()
    };
    let comments = Js::of(&comments);
    let items = spread(&comments)?;
    let (mut sorted, undefined): (Vec<&Value>, Vec<&Value>) =
        items.iter().partition(|c| !Js::of(c).is_undefined());
    eo_js::sort(&mut sorted, |a, b| {
        let by_time =
            Js::of(a).get("createdAt")?.to_number() - Js::of(b).get("createdAt")?.to_number();
        if by_time != 0.0 && !by_time.is_nan() {
            return Ok(by_time);
        }
        locale_compare(&Js::of(a).get("id")?, &Js::of(b).get("id")?, "a.id")
    })?;
    sorted.extend(undefined); // `sort` puts `undefined` last without comparing it
    let tree = build_reply_tree(sorted)?;
    let steps = plan_truncation(&tree)?;
    let budget = Js::of(&token_budget).to_number();

    let whole = render_comment_thread(&tree, &[], &heading)?;
    if tokens(&whole) <= budget {
        return Ok(json!({ "text": whole, "droppedCount": 0 }));
    }

    let exhaustive = options
        .get("skipImpossible")?
        .strict_eq(&Js::owned(json!(false)));
    let start = if exhaustive {
        0
    } else {
        floor_step_count(&tree, &steps, &whole, budget)?
    };
    for step_count in start..=steps.len() {
        let applied = &steps[..step_count];
        let text = render_comment_thread(&tree, applied, &heading)?;
        if tokens(&text) <= budget || step_count == steps.len() {
            let dropped: usize = applied.iter().map(|step| step.removes.len()).sum();
            return Ok(json!({ "text": text, "droppedCount": dropped }));
        }
    }
    Ok(json!({ "text": whole, "droppedCount": 0 }))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn comment(
        id: &str,
        parent: Option<&str>,
        author: &str,
        kind: &str,
        body: &str,
        at: i64,
    ) -> Value {
        json!({
            "id": id, "parentId": parent, "authorType": author, "authorName": author,
            "authorRole": if author == "agent" { json!("implementer") } else { Value::Null },
            "kind": kind, "body": body, "createdAt": at, "pinned": false, "attachments": [],
        })
    }

    fn fit(comments: Value, budget: f64) -> Value {
        fit_comment_thread(comments, json!(budget), eo_js::undefined_value()).unwrap()
    }

    #[test]
    fn estimate_counts_utf16_units() {
        assert_eq!(estimate_tokens("abcde".into()).unwrap(), 2.0);
        assert_eq!(estimate_tokens("😀😀".into()).unwrap(), 1.0);
        assert_eq!(estimate_tokens(String::new()).unwrap(), 0.0);
    }

    #[test]
    fn empty_thread_and_custom_heading() {
        let out = fit_comment_thread(json!([]), json!(1), json!({ "heading": "## New" })).unwrap();
        assert_eq!(
            out,
            json!({ "text": "## New\n\nNone yet.", "droppedCount": 0 })
        );
    }

    #[test]
    fn replies_nest_under_their_parent() {
        let thread = json!([
            comment("2", Some("1"), "agent", "note", "Will do.", 2),
            comment("1", None, "human", "note", "Please.", 1),
        ]);
        let out = fit(thread, 1000.0);
        assert_eq!(
            out["text"],
            json!(
                "## Comments\n\n**human** — note\nPlease.\n\n> **agent (implementer)** — note\n> Will do."
            )
        );
    }

    #[test]
    fn chatter_drops_oldest_first() {
        let long = "x".repeat(200);
        let thread = json!([
            comment("a", None, "agent", "note", &long, 1),
            comment("b", None, "agent", "decision", &long, 2),
            comment("c", None, "human", "note", "keep", 3),
        ]);
        let out = fit(thread, 90.0);
        assert_eq!(out["droppedCount"], json!(1));
        assert!(
            out["text"]
                .as_str()
                .unwrap()
                .starts_with("## Comments\n\n[1 earlier agent comment omitted: 1 note]")
        );
    }

    #[test]
    fn a_question_collapses_its_answers() {
        let long = "y".repeat(400);
        let thread = json!([
            comment("q", None, "agent", "question", "Which?", 1),
            comment("a", Some("q"), "human", "approval", &long, 2),
        ]);
        let out = fit(thread, 20.0);
        assert_eq!(out["droppedCount"], json!(1));
        assert!(
            out["text"]
                .as_str()
                .unwrap()
                .contains("(1 reply hidden to fit the budget")
        );
    }

    #[test]
    fn collation_follows_icu_root_order() {
        assert_eq!(collate("a", "A"), -1.0);
        assert_eq!(collate("e", "é"), -1.0);
        assert_eq!(collate("é", "e\u{301}"), 0.0);
        assert_eq!(collate(".x", "\u{feff}b"), -1.0);
        assert_eq!(collate("-", "0"), -1.0);
        assert_eq!(collate("9", "a"), -1.0);
        assert_eq!(collate("z", "Σ"), -1.0);
        assert_eq!(collate("note", "decision"), 1.0);
    }

    #[test]
    fn malformed_input_throws_as_js_does() {
        assert_eq!(
            fit_comment_thread(json!(0), json!(1), eo_js::undefined_value()).unwrap_err(),
            "TypeError: comments is not iterable"
        );
        assert!(fit_comment_thread(json!([]), json!(1), Value::Null).is_err());
        assert!(fit_comment_thread(json!("x"), json!(1), eo_js::undefined_value()).is_err());
        assert!(fit_comment_thread(json!([null]), json!(1), eo_js::undefined_value()).is_err());
    }
}
