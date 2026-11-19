# Does memory help coding agents deliver faster and better work?

Commonshell research note, 2026-11-13. Draft for review.

## Abstract

Coding agents start each session with no memory of earlier sessions. They repeat
failed approaches, re-read the same files, and re-research answers they already
have. We review the published evidence that persistent, retrieved memory improves
agent speed and task quality, and set out what Commonshell has measured so far. The
published evidence is consistent: memory of past experience improves success
rates on benchmark tasks and can cut latency and tokens when retrieval is kept
small. Our own measurements are too few to show a speed-up. The main
question for Commonshell is therefore whether recalled learnings reduce requests,
tokens and failed attempts in real coding sessions. We describe the experiment
that would answer it.

## 1. The problem

An agent session pays for context every time it makes a request. Claude Code
re-reads the conversation, tool output and injected files on each request, so
anything that enters context early is paid for many times. The cost of a wrong
turn is therefore larger than the one step: it persists in context until the
session is compacted.

Three kinds of waste follow:

1. **Repeated failure.** The agent tries an approach that a previous session
   already found to fail, for example a test command that needs an environment
   variable.
2. **Repeated research.** The agent looks up an answer (an API detail, a
   version-specific flag) that an earlier session already fetched and checked.
3. **Repeated discovery.** The agent re-reads the project layout and conventions
   at the start of every session.

Memory addresses the first two directly. The third is partly covered by project
notes, but memory retrieval can also carry the convention without reading files.

## 2. What the literature shows

The systems below store experience outside the model's weights and retrieve it
into the prompt. Figures are as reported in each paper's abstract or in secondary
summaries; we have not yet checked every table against the source PDFs.

| System | Memory form | Reported result |
|---|---|---|
| Reflexion (Shinn et al., 2023) | Verbal self-reflections on failed episodes, kept in an episodic buffer | Improved success on coding and decision tasks without weight updates. |
| Voyager (Wang et al., 2023) | Growing library of executable skills | Reuse of verified skills let the agent learn Minecraft tasks faster than a baseline that started from scratch. |
| ExpeL (Zhao et al., AAAI 2024) | Experience pool of trajectories plus extracted insights | On HotpotQA, 39% success against 28% for ReAct. Insights alone (36%) beat retrieval of past trajectories alone (31%). |
| Generative Agents (Park et al., 2023) | Memory stream with retrieval by recency, importance and relevance | Believable, consistent behaviour over simulated days; the retrieval scoring is now common practice. |
| MemGPT (Packer et al., 2023) | Tiered memory managed by the model itself | Longer conversations than the context window allows, with tool-driven paging. |
| Mem0 (Chhikara et al., 2025) | Extracted facts with add, update and delete operations | On LOCOMO, about 26% relative gain in LLM-judged quality over OpenAI's memory feature; about 91% lower p95 latency and over 90% lower token cost than full-context prompting. |
| Zep / Graphiti (Rasmussen et al., 2025) | Temporal knowledge graph; facts carry validity periods | Up to 18.5% accuracy gain and about 90% lower latency on LongMemEval, with the largest gains on temporal and knowledge-update questions. |

Three points from this work bear on Commonshell:

- **Insights beat raw trajectories.** ExpeL's ablation is the clearest case: a
  short distilled lesson helped more than replaying a past run. Commonshell stores
  learnings (what worked, what failed, and why), not transcripts.
- **Retrieval must be selective.** Mem0's latency and token gains come from
  retrieving a small set of facts instead of the whole history. Gains disappear
  when the memory is pasted in full.
- **Stale facts hurt.** Zep's temporal model exists because facts change. A
  memory system needs a way to supersede or retire old answers.

Benchmark results do not transfer directly to coding work. Most published
numbers come from question answering, web navigation or simulated worlds, not from
repository changes with tests. We treat them as evidence that the mechanism works,
not as a forecast of Commonshell's gains.

## 3. What Commonshell does

Commonshell's learning memory records each learning (worked, failed, decision,
environment, note, procedure) as an append-only, content-hashed event. Learnings
are recalled at session start and on the first prompt, within a budget of 1,800
characters. Research answers carry their fetch date and are superseded, not
deleted, when newer research arrives. Trust rises with correct grades from the
hooks and falls on a wrong one. Procedures, such as a test command that needs a
variable set, are kept without an LLM call.

The design follows the findings above: distilled learnings rather than
transcripts, a small recall budget, and explicit supersession for stale facts.

## 4. What we have measured

All data below comes from the local token report (`cs memory research --stats
--tokens`) and the harness runs in `specs/research-reuse/`.

**Baseline usage (before the research-reuse rework), 2026-11-07 to 2026-11-12:**

- 3,338 main-thread requests across 305 typed prompts: 10.5 requests per prompt.
- 98.5% of context tokens read from the prompt cache.
- Research lookups skipped by Commonshell: 32 in total.

**Harness runs, same scenario before and after the rework:**

| Run | Requests | Prompts | Requests per prompt | Context read | Lookups skipped |
|---|---|---|---|---|---|
| Before | 47 | 15 | 2.7 | 0.93M tokens | 0 |
| After | 45 | 16 | 2.8 | 0.98M tokens | 0 |

**What this shows.** The harness runs do not show a speed-up. Requests per prompt
and context read are unchanged within noise, and no lookups were skipped in
either run, so the reuse path was not exercised by these scenarios. Earlier
end-to-end cases did show the intended behaviour: a proven research answer gave
zero lookups and cited its date and source, while an unproven answer was offered
and the agent still looked it up. That is a correctness result for the mechanism,
not a measure of time saved.

**Known gaps.** Research reaches the trusted level only when it is reused in
turns where tests pass, so most research stays at "offer", which means more
lookups than the earlier skip-by-default behaviour. Fresh-check requests grade
research as wrong even when the re-check confirms it. We do not yet measure
failed attempts avoided, which is the outcome that matters most.

## 5. What we will measure

The claim we want to test is: *with recalled learnings, a coding agent completes
the same tasks with fewer requests, fewer tokens and fewer repeated failures.*

**Design.** Paired runs on a fixed set of 20 to 30 repository tasks, each with
a test that defines success. Each task runs twice, with memory off and with
memory on, in random order, on the same commit. Same model and settings.

**Outcomes, in priority order:**

1. Task success (tests pass without a human fix).
2. Repeated failures: the same failing command or approach as an earlier session.
3. Requests and context tokens per completed task.
4. Wall-clock time to completion.

**Analysis.** Report paired differences with confidence intervals. Do not report
a speed-up unless the interval excludes zero. Report every task, including those
where memory did not help.

**Threats.** Tasks written by us favour memory, since the learnings come from the
same codebase. Use held-out tasks from a different repository for the claim
that matters commercially. Prompt caching makes token counts depend on timing, so
measure uncached input separately.

Until that experiment runs, Commonshell should not claim faster or better coding.
It can claim that learnings are recalled, research is reused with its date and
source, and failed approaches are remembered.

## 6. Limitations

- Published numbers are from abstracts and secondary summaries for some systems
  and have not been re-checked against the tables.
- Our baseline is one user's usage, not a population sample.
- The skip and grade signals come from hooks and can misclassify a turn.

## References

- Shinn, N., Cassano, F., Gopinath, A., Narasimhan, K., Yao, S. (2023). *Reflexion: Language Agents with Verbal Reinforcement Learning.*
- Wang, G., Xie, Y., Jiang, Y., Mandlekar, A., Xiao, C., Zhu, Y., Fan, L., Anandkumar, A. (2023). *Voyager: An Open-Ended Embodied Agent with Large Language Models.*
- Zhao, A., Huang, D., Xu, Q., Lin, M., Liu, Y.-J., Huang, G. (2024). *ExpeL: LLM Agents Are Experiential Learners.* AAAI 2024. arXiv:2308.10144.
- Park, J. S., O'Brien, J., Cai, C. J., Morris, M. R., Liang, P., Bernstein, M. S. (2023). *Generative Agents: Interactive Simulacra of Human Behavior.*
- Packer, C., Wooders, S., Lin, K., Fang, V., Patil, S. G., Stoica, I., Gonzalez, J. E. (2023). *MemGPT: Towards LLMs as Operating Systems.* arXiv:2310.08560.
- Chhikara, P., Khant, D., Aryan, S., Singh, T., Yadav, D. (2025). *Mem0: Building Production-Ready AI Agents with Scalable Long-Term Memory.* arXiv:2504.19413.
- Rasmussen, P., Paliychuk, P., Beauvais, T., Ryan, J., Chalef, D. (2025). *Zep: A Temporal Knowledge Graph Architecture for Agent Memory.* arXiv:2501.13956.
