//! Reflector: turns an episode into 0-2 reusable patterns.

use anyhow::{Result, bail};
use serde::Deserialize;
use serde_json::{Value, json};

use super::{AddOutcome, Episode, EpisodeOutcome, MatchContext, NewPattern, Origin, PatternStatus, Scope, median};
use crate::llm::{JsonRequest, Purpose, Router};
use crate::store::Store;

const MAX_TEXT: usize = 400;
/// Learned patterns start inside this band; use and feedback move them later.
const LEARNED_CONFIDENCE: (f64, f64) = (0.3, 0.7);

#[derive(Debug, Deserialize)]
struct ReflectOutput {
    patterns: Vec<Proposed>,
}

#[derive(Debug, Deserialize)]
struct Proposed {
    trigger: String,
    guidance: String,
    scope: String,
    scope_value: String,
    confidence: f64,
}

fn schema() -> Value {
    json!({
        "type": "object",
        "properties": {
            "patterns": {
                "type": "array",
                "items": {
                    "type": "object",
                    "properties": {
                        "trigger": {"type": "string", "description": "The situation in which this applies"},
                        "guidance": {"type": "string", "description": "What to do in that situation"},
                        "scope": {"type": "string", "enum": ["global", "repo", "language", "site"]},
                        "scope_value": {"type": "string", "description": "Domain, repo name or language; empty for global"},
                        "confidence": {"type": "number"}
                    },
                    "required": ["trigger", "guidance", "scope", "scope_value", "confidence"],
                    "additionalProperties": false
                }
            }
        },
        "required": ["patterns"],
        "additionalProperties": false
    })
}

const SYSTEM_PROMPT: &str = "\
You review one episode of work in a personal task agent and extract reusable lessons (\"patterns\") that will improve future planning and execution.

Rules:
- Return 0, 1 or 2 patterns. Return none unless the lesson would change what the agent does next time. Most successful, uneventful episodes teach nothing.
- trigger: the specific situation in which the lesson applies, phrased so it can be recognised in a future goal or task.
- guidance: an imperative instruction. Keep the concrete specifics from the episode: exact selectors, commands, file names, flags, hosts.
- Never return two patterns that say the same thing. Never restate a pattern listed under \"Existing patterns\"; never propose anything similar to a rejected one.
- scope: \"site\" if it is about a particular website (scope_value = its domain, e.g. shop.example.com); \"repo\" if it is about one codebase (scope_value = repo name); \"language\" if it is about one programming language (scope_value = the language, lowercase); otherwise \"global\" with an empty scope_value.
- A failed automated web test is worth a lesson when the failure points at how the test was written: an assertion that saw placeholder or still-loading content (wait for what signals the content is ready on that site), or a locator that did not match (how to locate it instead). Use scope \"site\" with the domain.
- confidence: 0-1, how likely the lesson holds in general. User corrections and explicit user comments are strong evidence; a single unexplained failure is weak evidence.";

/// Whether an episode carries a learning signal worth an LLM call.
pub fn should_reflect(ep: &Episode) -> bool {
    if matches!(ep.outcome, EpisodeOutcome::Fail | EpisodeOutcome::Corrected | EpisodeOutcome::Down) {
        return true;
    }
    if ep.summary.contains("\nNotes: ") || ep.summary.contains("User's comment: ") {
        return true;
    }
    if ep.details["attempts"].as_array().is_some_and(|a| a.len() > 1) {
        return true;
    }
    // Took much longer than estimated or than similar tasks.
    if let Some(d) = ep.duration_secs {
        let est = ep.details["estimate_minutes"].as_i64().map(|m| m * 60);
        let similar: Vec<i64> =
            ep.details["similar_durations_secs"].as_array().into_iter().flatten().filter_map(Value::as_i64).collect();
        let slow = |base: i64| base > 0 && d > base * 2;
        if est.is_some_and(slow) || median(&similar).is_some_and(slow) {
            return true;
        }
    }
    false
}

fn check(out: &ReflectOutput) -> Result<()> {
    if out.patterns.len() > 2 {
        bail!("reflector returned {} patterns (max 2)", out.patterns.len());
    }
    for p in &out.patterns {
        let (t, g) = (p.trigger.trim(), p.guidance.trim());
        if t.is_empty() || g.is_empty() {
            bail!("pattern with empty trigger or guidance");
        }
        if t.len() > MAX_TEXT || g.len() > MAX_TEXT {
            bail!("pattern text longer than {MAX_TEXT} characters");
        }
        let scope: Scope = p.scope.parse()?;
        if scope != Scope::Global && p.scope_value.trim().is_empty() {
            bail!("{scope} pattern without scope_value");
        }
        if !(0.0..=1.0).contains(&p.confidence) {
            bail!("confidence {} outside 0..1", p.confidence);
        }
    }
    if let [a, b] = out.patterns.as_slice()
        && a.trigger.trim().eq_ignore_ascii_case(b.trigger.trim())
    {
        bail!("reflector returned two patterns with the same trigger");
    }
    Ok(())
}

pub(super) async fn reflect_episode(store: &mut Store, router: &Router, ep: &Episode) -> Result<Vec<AddOutcome>> {
    let goal = ep.goal_id.as_deref().map(|g| store.goal(g)).transpose()?;
    // Without a goal (e.g. a standalone web test), the summary itself names the site.
    let ctx = goal
        .as_ref()
        .map(MatchContext::for_goal)
        .unwrap_or_else(|| MatchContext { text: ep.summary.clone(), ..Default::default() });

    let mut user = format!("Episode:\n{}\n", ep.summary);
    if let Some(g) = &goal {
        if let Some(repo) = &g.repo {
            user.push_str(&format!("Repository: {repo}\n"));
        }
        if !g.languages.is_empty() {
            user.push_str(&format!("Languages: {}\n", g.languages.join(", ")));
        }
    }
    // Show nearby patterns, including rejected ones, so the reflector doesn't repeat them.
    let nearby = store.nearest_patterns(&crate::embed::embed(&ep.summary)?, 8)?;
    let nearby: Vec<_> = nearby
        .into_iter()
        .filter(|(p, sim)| *sim > 0.3 && (ctx.applies(p) || p.status == PatternStatus::Rejected))
        .collect();
    if !nearby.is_empty() {
        user.push_str("\nExisting patterns:\n");
        for (p, _) in &nearby {
            let tag = if p.status == PatternStatus::Rejected { " (rejected by the user)" } else { "" };
            user.push_str(&format!("- When {}: {}{tag}\n", p.trigger, p.guidance));
        }
    }

    let req = JsonRequest {
        purpose: Purpose::Reflect,
        system: SYSTEM_PROMPT.to_string(),
        user,
        schema: schema(),
        max_tokens: 2000,
        images: Vec::new(),
    };
    let out = router.run::<ReflectOutput>(store, &req, check).await?.value;

    let mut changes = Vec::new();
    for p in out.patterns {
        let scope: Scope = p.scope.parse()?;
        let outcome = store.add_pattern(&NewPattern {
            trigger: p.trigger.trim().to_string(),
            guidance: p.guidance.trim().to_string(),
            scope,
            scope_value: if scope == Scope::Global { String::new() } else { p.scope_value.trim().to_lowercase() },
            confidence: p.confidence.clamp(LEARNED_CONFIDENCE.0, LEARNED_CONFIDENCE.1),
            status: PatternStatus::Pending,
            origin: Origin::Learned,
            source_episode_ids: vec![ep.id],
        })?;
        changes.push(outcome);
    }
    store.mark_reflected(ep.id)?;
    Ok(changes)
}
