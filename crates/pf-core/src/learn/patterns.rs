//! Pattern storage, near-duplicate merging, retrieval, scoring and decay.

use anyhow::{Context, Result, bail};
use chrono::{DateTime, Duration, Utc};
use rusqlite::{OptionalExtension, Row, params};

use super::{
    AddOutcome, DECAY_PER_WEEK, MERGE_SIMILARITY, MIN_RELEVANCE, MatchContext, NewPattern, Origin, PRUNE_BELOW,
    Pattern, PatternStatus, Scope,
};
use crate::embed::{self, to_blob};
use crate::model::new_id;
use crate::store::{Store, parse_col};

const COLS: &str = "p.id, p.trigger, p.guidance, p.scope, p.scope_value, p.confidence, p.status, p.origin, \
                    p.source_episode_ids, p.uses, p.last_used_at, p.created_at, p.updated_at";

/// Full text used to detect near-duplicates. The search index embeds only the
/// trigger, because queries describe situations, and so do triggers.
fn full_text(trigger: &str, guidance: &str) -> String {
    format!("{trigger}. {guidance}")
}

/// Triggers are shown as "When <trigger>: ...", so drop a leading "when"/"if"
/// and trailing punctuation that models and users often include.
fn normalize_trigger(t: &str) -> String {
    let t = t.trim();
    let lower = t.to_lowercase();
    let t = ["when ", "if "].iter().find(|p| lower.starts_with(*p)).map_or(t, |p| &t[p.len()..]);
    t.trim().trim_end_matches([',', ':', '.']).trim().to_string()
}

fn from_row(r: &Row<'_>) -> rusqlite::Result<Pattern> {
    let sources: String = r.get(8)?;
    Ok(Pattern {
        id: r.get(0)?,
        trigger: r.get(1)?,
        guidance: r.get(2)?,
        scope: parse_col(r, 3)?,
        scope_value: r.get(4)?,
        confidence: r.get(5)?,
        status: parse_col(r, 6)?,
        origin: parse_col(r, 7)?,
        source_episode_ids: serde_json::from_str(&sources).unwrap_or_default(),
        uses: r.get(9)?,
        last_used_at: r.get(10)?,
        created_at: r.get(11)?,
        updated_at: r.get(12)?,
    })
}

impl Store {
    /// Add a pattern, or merge it into an existing near-duplicate with the same scope.
    pub fn add_pattern(&mut self, p: &NewPattern) -> Result<AddOutcome> {
        let p = &NewPattern { trigger: normalize_trigger(&p.trigger), ..p.clone() };
        if p.trigger.is_empty() || p.guidance.is_empty() {
            bail!("pattern trigger and guidance must not be empty");
        }
        if p.scope != Scope::Global && p.scope_value.is_empty() {
            bail!("a {} pattern needs a scope value", p.scope);
        }
        let vector = embed::embed(&p.trigger)?;
        let full = embed::embed(&full_text(&p.trigger, &p.guidance))?;
        let now = Utc::now();

        let mut duplicate = None;
        for (q, _) in self.nearest_patterns(&vector, 5)? {
            if q.scope == p.scope
                && q.scope_value == p.scope_value
                && embed::cosine(&full, &embed::embed(&full_text(&q.trigger, &q.guidance))?) >= MERGE_SIMILARITY
            {
                duplicate = Some(q);
                break;
            }
        }
        if let Some(existing) = duplicate {
            if existing.status == PatternStatus::Rejected {
                return Ok(AddOutcome::Rejected(existing));
            }
            let mut sources = existing.source_episode_ids.clone();
            for id in &p.source_episode_ids {
                if !sources.contains(id) {
                    sources.push(*id);
                }
            }
            let confidence = (existing.confidence.max(p.confidence) + 0.05).min(1.0);
            // A rule the user writes replaces learned wording and counts as approval.
            if p.origin == Origin::User && existing.origin == Origin::Learned {
                self.conn.execute(
                    "UPDATE patterns SET trigger = ?2, guidance = ?3, origin = 'user', status = 'approved' WHERE id = ?1",
                    params![existing.id, p.trigger, p.guidance],
                )?;
                self.set_pattern_vector(&existing.id, &vector)?;
            }
            self.conn.execute(
                "UPDATE patterns SET confidence = ?2, source_episode_ids = ?3, updated_at = ?4 WHERE id = ?1",
                params![existing.id, confidence, serde_json::to_string(&sources)?, now],
            )?;
            return Ok(AddOutcome::Merged(self.pattern(&existing.id)?));
        }

        let id = loop {
            let id = new_id();
            let taken: bool =
                self.conn.query_row("SELECT EXISTS (SELECT 1 FROM patterns WHERE id = ?1)", [&id], |r| r.get(0))?;
            if !taken {
                break id;
            }
        };
        self.conn.execute(
            "INSERT INTO patterns (id, trigger, guidance, scope, scope_value, confidence, status, origin,
                                   source_episode_ids, last_decay_at, created_at, updated_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?10, ?10)",
            params![
                id,
                p.trigger,
                p.guidance,
                p.scope.as_str(),
                p.scope_value,
                p.confidence.clamp(0.0, 1.0),
                p.status.as_str(),
                p.origin.as_str(),
                serde_json::to_string(&p.source_episode_ids)?,
                now
            ],
        )?;
        self.set_pattern_vector(&id, &vector)?;
        Ok(AddOutcome::Added(self.pattern(&id)?))
    }

    pub fn pattern(&self, id: &str) -> Result<Pattern> {
        self.conn
            .query_row(&format!("SELECT {COLS} FROM patterns p WHERE p.id = ?1"), [id], from_row)
            .optional()?
            .with_context(|| format!("no pattern with id {id:?}"))
    }

    /// Patterns with the given statuses: pending first, then by confidence.
    pub fn patterns(&self, statuses: &[PatternStatus]) -> Result<Vec<Pattern>> {
        let wanted: Vec<&str> = statuses.iter().map(|s| s.as_str()).collect();
        let mut stmt = self.conn.prepare(&format!(
            "SELECT {COLS} FROM patterns p
             ORDER BY CASE p.status WHEN 'pending' THEN 0 WHEN 'approved' THEN 1 ELSE 2 END, p.confidence DESC, p.seq"
        ))?;
        let all = stmt.query_map([], from_row)?.collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(all.into_iter().filter(|p| wanted.contains(&p.status.as_str())).collect())
    }

    /// Edit text and/or scope. An edit by the user also approves the pattern.
    pub fn edit_pattern(
        &mut self,
        id: &str,
        trigger: Option<&str>,
        guidance: Option<&str>,
        scope: Option<(Scope, &str)>,
    ) -> Result<Pattern> {
        let old = self.pattern(id)?;
        let trigger = trigger.map(normalize_trigger).unwrap_or(old.trigger);
        let guidance = guidance.map(str::trim).unwrap_or(&old.guidance).to_string();
        let (scope, scope_value) =
            scope.map_or((old.scope, old.scope_value.clone()), |(s, v)| (s, v.trim().to_lowercase()));
        if trigger.is_empty() || guidance.is_empty() {
            bail!("pattern trigger and guidance must not be empty");
        }
        if scope != Scope::Global && scope_value.is_empty() {
            bail!("a {scope} pattern needs a scope value");
        }
        self.conn.execute(
            "UPDATE patterns SET trigger = ?2, guidance = ?3, scope = ?4, scope_value = ?5, status = 'approved',
                    updated_at = ?6 WHERE id = ?1",
            params![id, trigger, guidance, scope.as_str(), scope_value, Utc::now()],
        )?;
        self.set_pattern_vector(id, &embed::embed(&trigger)?)?;
        self.pattern(id)
    }

    pub fn set_pattern_status(&mut self, id: &str, status: PatternStatus) -> Result<Pattern> {
        let n = self.conn.execute(
            "UPDATE patterns SET status = ?2, updated_at = ?3 WHERE id = ?1",
            params![id, status.as_str(), Utc::now()],
        )?;
        if n == 0 {
            bail!("no pattern with id {id:?}");
        }
        self.pattern(id)
    }

    pub fn delete_pattern(&mut self, id: &str) -> Result<()> {
        let tx = self.conn.transaction()?;
        let seq: Option<i64> = tx.query_row("SELECT seq FROM patterns WHERE id = ?1", [id], |r| r.get(0)).optional()?;
        let Some(seq) = seq else { bail!("no pattern with id {id:?}") };
        tx.execute("DELETE FROM pattern_vec WHERE rowid = ?1", [seq])?;
        tx.execute("DELETE FROM patterns WHERE seq = ?1", [seq])?;
        tx.commit()?;
        Ok(())
    }

    /// Top `k` patterns relevant to `query` that apply in `ctx` (rejected ones excluded),
    /// ranked by similarity weighted by confidence.
    pub fn search_patterns(&self, query: &str, ctx: &MatchContext, k: usize) -> Result<Vec<(Pattern, f32)>> {
        let vector = embed::embed(query)?;
        let mut hits: Vec<(Pattern, f32)> = self
            .nearest_patterns(&vector, 50)?
            .into_iter()
            .filter(|(p, sim)| *sim >= MIN_RELEVANCE && p.status != PatternStatus::Rejected && ctx.applies(p))
            .collect();
        let rank = |(p, sim): &(Pattern, f32)| sim * (0.7 + 0.3 * p.confidence as f32);
        hits.sort_by(|a, b| rank(b).total_cmp(&rank(a)));
        hits.truncate(k);
        Ok(hits)
    }

    /// Nearest patterns by cosine similarity, any status or scope.
    pub(crate) fn nearest_patterns(&self, vector: &[f32], k: usize) -> Result<Vec<(Pattern, f32)>> {
        let mut stmt = self.conn.prepare(&format!(
            "SELECT {COLS}, v.distance
             FROM (SELECT rowid, distance FROM pattern_vec WHERE embedding MATCH ?1 AND k = ?2) v
             JOIN patterns p ON p.seq = v.rowid
             ORDER BY v.distance"
        ))?;
        let rows = stmt.query_map(params![to_blob(vector), k as i64], |r| {
            let distance: f64 = r.get(13)?;
            Ok((from_row(r)?, (1.0 - distance) as f32))
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    fn set_pattern_vector(&self, id: &str, vector: &[f32]) -> Result<()> {
        let seq: i64 = self.conn.query_row("SELECT seq FROM patterns WHERE id = ?1", [id], |r| r.get(0))?;
        self.conn.execute("DELETE FROM pattern_vec WHERE rowid = ?1", [seq])?;
        self.conn
            .execute("INSERT INTO pattern_vec (rowid, embedding) VALUES (?1, ?2)", params![seq, to_blob(vector)])?;
        Ok(())
    }

    /// Remember which patterns the planner was given for a goal (replacing any previous set).
    pub fn set_goal_patterns(&mut self, goal_id: &str, pattern_ids: &[String]) -> Result<()> {
        let tx = self.conn.transaction()?;
        tx.execute("DELETE FROM goal_patterns WHERE goal_id = ?1", [goal_id])?;
        for id in pattern_ids {
            tx.execute(
                "INSERT OR IGNORE INTO goal_patterns (goal_id, pattern_id) VALUES (?1, ?2)",
                params![goal_id, id],
            )?;
        }
        tx.commit()?;
        Ok(())
    }

    pub fn goal_patterns(&self, goal_id: &str) -> Result<Vec<String>> {
        let mut stmt =
            self.conn.prepare("SELECT pattern_id FROM goal_patterns WHERE goal_id = ?1 ORDER BY pattern_id")?;
        Ok(stmt.query_map([goal_id], |r| r.get(0))?.collect::<rusqlite::Result<_>>()?)
    }

    /// Shift confidence (clamped to 0..=1). `used` also counts a use, which resets decay.
    pub fn adjust_patterns(&mut self, ids: &[String], delta: f64, used: bool) -> Result<()> {
        let now = Utc::now();
        for id in ids {
            self.conn.execute(
                "UPDATE patterns SET confidence = MIN(1.0, MAX(0.0, confidence + ?2)),
                        uses = uses + ?3, last_used_at = CASE WHEN ?3 = 1 THEN ?4 ELSE last_used_at END,
                        updated_at = ?4
                 WHERE id = ?1",
                params![id, delta, used as i64, now],
            )?;
        }
        Ok(())
    }

    /// Weekly decay for patterns unused since their last decay, then prune
    /// non-approved patterns below the threshold. Returns `(decayed, pruned)`.
    pub fn maintain_patterns(&mut self, now: DateTime<Utc>) -> Result<(usize, usize)> {
        let rows: Vec<(String, f64, Option<DateTime<Utc>>, DateTime<Utc>)> = {
            let mut stmt = self.conn.prepare("SELECT id, confidence, last_used_at, last_decay_at FROM patterns")?;
            stmt.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))?
                .collect::<rusqlite::Result<_>>()?
        };
        let mut decayed = 0;
        for (id, confidence, last_used, last_decay) in rows {
            let reference = last_used.map_or(last_decay, |u| u.max(last_decay));
            let weeks = (now - reference).num_days() / 7;
            if weeks >= 1 {
                self.conn.execute(
                    "UPDATE patterns SET confidence = ?2, last_decay_at = ?3 WHERE id = ?1",
                    params![
                        id,
                        (confidence - DECAY_PER_WEEK * weeks as f64).max(0.0),
                        reference + Duration::weeks(weeks)
                    ],
                )?;
                decayed += 1;
            }
        }
        let doomed: Vec<String> = {
            let mut stmt =
                self.conn.prepare("SELECT id FROM patterns WHERE confidence < ?1 AND status <> 'approved'")?;
            stmt.query_map([PRUNE_BELOW], |r| r.get(0))?.collect::<rusqlite::Result<_>>()?
        };
        for id in &doomed {
            self.delete_pattern(id)?;
        }
        Ok((decayed, doomed.len()))
    }
}
