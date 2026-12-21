# 별자리 (byeoljari)

> 흩어진 스킬(별)을 이어, 지금 작업에 필요한 별을 찾습니다.

[![crates.io](https://img.shields.io/crates/v/byeoljari.svg)](https://crates.io/crates/byeoljari)
[![ci](https://github.com/choidaruhan/byeoljari/actions/workflows/ci.yml/badge.svg)](https://github.com/choidaruhan/byeoljari/actions/workflows/ci.yml)

A local skill search engine for coding agents, written in Rust. It indexes
every installed skill, finds the few that fit a task, and lets the model load
only those. Turning the host's always-on catalog off is a host setting, not
this tool's job.

- **99% fewer always-on tokens.** 3,087 visible skill descriptions (~330k tokens at
  ~106 tokens each) → 6 core skills ≈ 780.
- **~20 ms per search.** Native binary, no model, no network.
- **Load, don't list.** Hidden skills stay installed and loadable by ID.
- **AI judges.** The router returns up to five candidates; the model picks 0–2.

## Install

```bash
brew install choidaruhan/tap/byeoljari         # macOS arm64, Linux x86_64
cargo install byeoljari                        # any platform with a Rust toolchain
byeol status
```

From source: `cargo install --path .`, or download a platform archive from
[releases](https://github.com/choidaruhan/byeoljari/releases). If `~/.cargo/bin`
is not on your `PATH`, install into a directory that is:
`cargo install --path . --root ~/.local`.

## Discovery

`byeol` searches the same skill sources as OpenCode, low to high precedence:

1. `~/.claude/skills`
2. `.claude/skills`, from the filesystem root to the current directory
3. `~/.agents/skills`
4. `.agents/skills`, from the filesystem root to the current directory
5. `~/.config/opencode/skills`
6. `.opencode/skills`, from the filesystem root to the current directory
7. Local paths in the `skills` setting of `opencode.json` / `opencode.jsonc`:
   `~/.config/opencode` first, then project files and `.opencode/` files from
   the filesystem root to the current directory. The retired object form
   `{"paths": [...]}` is also read.

Config paths may be absolute, start with `~/`, or be relative; relative paths
resolve against the current directory, not the config file. Non-existent paths
and `http://`/`https://` entries are ignored. A malformed or unreadable config
prints one warning on stderr and never fails the command. System configs
(`/etc/opencode`, macOS `/Library/Application Support/opencode`) are not read.

Later sources win when two sources define the same skill ID. Root-level `*.md`
files and nested `SKILL.md` files (up to six directories deep) are both valid.
Hidden directories, `node_modules`, and symlinked skill directories are skipped
so `byeol` never reads through a link.

Override discovery with a path list in `BYEOLJARI_SKILLS` or repeatable
`--root <path>` flags. `byeol status` prints every source it found.

## Usage

```bash
byeol find "refactor 300 line function split simplify" --limit 5
byeol load security-audit      # print the chosen skill body + base dir + files
byeol recommend "review jwt validation logic"   # candidates + gaps, machine-readable
byeol find "review jwt" --root ~/team-skills   # extra or override roots
byeol status           # effective skills, per-root counts, duplicates
byeol status --json    # machine-readable catalog, including catalog_hash
byeol eval --set heldout-en   # routing quality
byeol eval --set real-en-40 --save /tmp/byeol-report.json  # reproducible report
byeol stats                   # local query log summary
byeol label --stats            # label coverage: ready / unlabeled / conflicted
byeol label <event_id> --verdict bad --issue ranking_failure --skills <id>  # judge a real search
```

`find` returns candidates; `load` opens the chosen ID. This works without an
agent-specific skill tool, so the same workflow runs in OpenCode, Claude Code,
Codex, or any agent with a shell:

```text
Before a task, ask yourself: "Is there a skill for this?"
If yes, byeol find "<task in English>" --limit 5, then byeol load <id>. At most 2.
If no match, proceed without a skill.
```

**Search in English keywords.** The skill descriptions are English, so the
agent translates the task before searching:

| Task | Query |
| --- | --- |
| 코드가 자꾸 터져요 | `code keeps crashing debugging failure` |
| 함수가 300줄이에요 쪼개줘 | `refactor 300 line function split simplify` |
| 다크모드 색이 이상해요 | `dark mode colors wrong theme contrast` |

## How it works

```
user task
  → the model turns the task into English keywords
  → byeol discovers OpenCode skill roots and dedupes by ID (later root wins)
  → byeol find scores every effective skill
       tokenize (English stems, plurals, alnum splits)
       abbreviations (ppt → pptx, ui → design)
       query-side synonyms from aliases/synonyms.json
         (equivalent/variant groups, 0.55 budget per unit, one hop)
       IDF + id/name/alias/description weights + length normalization
       coverage by query word (all words count)
       generic marketing terms score zero, phrase bonuses
  → top 5 candidates
  → model judges, loads 0-2 with `byeol load <id>` or the host's skill tool
```

| Module | Role |
| --- | --- |
| `src/search.rs` | root discovery, tokenizer, query planning, synonym expansion, IDF scoring, ranking |
| `src/opencode_config.rs` | OpenCode `opencode.json(c)` skill root discovery and config warnings |
| `src/visibility.rs` | catalog status: roots, self-hidden counts, duplicates |
| `src/catalog.rs` | visible catalog count and FNV-1a catalog hash |
| `src/recommend.rs` | `recommend` JSON: candidates, gaps, ambiguity |
| `src/judge.rs` | optional external judge: JSON stdin/stdout, BM25 fallback |
| `src/eval.rs` | p@1 / r@3 / r@5 / MRR / nDCG@5 and reproducible reports |
| `src/label.rs` | real-traffic labeling, grouping, and eval export |
| `src/main.rs` | CLI dispatch and command handlers |

## Turning the catalog off

This tool does not edit `SKILL.md` files. If the host advertises every installed
skill in its prompt, turn that off in the host:

```jsonc
// opencode.jsonc
{ "permissions": [{ "action": "skill", "resource": "*", "effect": "deny" }] }
```

Hosts without such a setting can still use `byeol find` / `byeol load`; the
catalog stays in their prompt and this tool cannot change that.

## Optional judge

`recommend` is lexical and offline by default: 20ms, no process, no network. A
judge is an optional second stage that re-orders the BM25 candidates and can say
whether each one can actually do the task.

```bash
byeol recommend "review jwt validation logic"                    # BM25 only, 20ms
byeol recommend "review jwt validation logic" --judge            # judge on top of BM25
byeol recommend "review jwt validation logic" --judge --judge-log run.jsonl
```

Resolution order, most explicit first:

1. `--judge-cmd <command>`
2. `BYEOL_JUDGE_CMD`
3. `byeol-judge-jev` on `PATH`
4. `byeol-judge-local` on `PATH`

If none is available, `--judge` fails with instructions; without `--judge` the
lexical path always works. If the judge crashes or times out, `recommend` falls
back to BM25 order, exits 0, and reports `"judge": {"applied": false, "error": ...}`.

### The two wrappers

`scripts/install-judge-wrappers.sh` links both into `~/.local/bin` by absolute
path.

| wrapper | needs | latency (20 candidates) | offline |
|---|---|---:|---|
| `byeol-judge-jev` | OpenCode Console key (Go path) | ~950ms | no |
| `byeol-judge-local` | `strands-decider` server, 4.5GB model | ~5s | **yes** |

The local wrapper talks to a running server, because loading the model per query
takes minutes:

```bash
strands-decider serve StrandsAgents/strands-decider-2B-qwen3.5-v1-2610 \
    --device mps --port 8765
```

Jev reads `OPENCODE_API_KEY`, or the macOS keychain item that OpenCode uses, and
calls the **Go** endpoint (`/inference/go/systemone/v1/systemone`) with
`jev-1.14`. The free `jev-1.13-free` model is not part of Go; to use it, point
`BYEOL_JEV_URL` at `/inference/systemone/v1/systemone` and set
`BYEOL_JEV_MODEL=jev-1.13-free`. At the time of writing `jev-1.14` cost $0.042
per 1M input tokens, roughly $0.0001 per query at 20 candidates.

### Judge I/O

The judge is any command: JSON on stdin, JSON on stdout.

```jsonc
// stdin
{"query": "...", "candidates": [{"id": "...", "name": "...", "description": "..."}]}

// stdout, either shape
{"order": ["best", "second"], "none": 0.12}
{"results": [{"id": "best", "capable": true, "relevance": 0.83}], "none": 0.05}
```

Unknown ids are dropped, duplicates collapse, missing ids keep their BM25 order
behind the judge's ranking, and ties keep BM25 order. `none` is the judge's own
gap signal; `none_from_candidates` is `1 - best relevance` from the same
evidence, and `contradiction` flags the case where they disagree (observed in
about 20% of runs).

### Measured

| dataset | BM25 | local 2B | Jev |
|---|---:|---:|---:|
| real-en-40 (broad labels) p@1 | 75.0% | 82.5% | **85.0%** |
| blind-16 (strict labels) p@1 | 81.2% | 75.0% | **87.5%** |

Conditions, biases and raw runs: [docs/benchmarks/2026-12-09-judge.md](docs/benchmarks/2026-12-09-judge.md).
Small samples: read this as "Jev is not worse and is faster", not as a ranking.

## Quality

| set | precision@1 | recall@3 | recall@5 |
| --- | ---: | ---: | ---: |
| held-out English, 100 | 96.0% | 100% | 100% |
| dev English, 50 | 96.0% | 100% | 100% |
| val English, 50 | 96.0% | 100% | 100% |
| fresh blind English, 50 | 50.0% | 74.0% | 74.0% |
| fresh2 English, 20 — plain | 45.0% | 75.0% | 75.0% |
| fresh2 English, 20 — capability label | 65.0% | 80.0% | 90.0% |
| fresh3 English, 20 — plain | 35.0% | 55.0% | 65.0% |
| fresh3 English, 20 — capability label | 65.0% | 80.0% | 90.0% |
| held-out English, 30 | 100% | 100% | 100% |

Measured at v0.3.2 on the maintainer's 380-skill library.

Current catalog baseline (2026-12-21, 3,134 skills, catalog hash
`bb4383e82a40bb87`): `real-en-40` P@1 45.0%, R@3 65.0%, R@5 80.0%, MRR
0.579583, nDCG@5 0.548824. Catalog size and hidden skills change these absolute
numbers; compare runs only with the same catalog hash.

End-to-end selection below was measured at v0.1.1; the v0.2.0 search changes
have not been re-judged.

| set | selection accuracy | oracle |
| --- | ---: | ---: |
| fresh blind, 50 | 35/50 (70%) | 37/50 |
| fresh2, 20 (labels) | 17/20 (85%) | 18/20 |
| fresh3, 20 (labels) | 19/20 (95%) | 19/20 |
| fresh2 + fresh3, 40 | 36/40 (90%) | 37/40 |

fresh3 was written after the label work and measured once, without tuning. It is
the current unbiased number; the only miss is a retrieval gap (`trial to paid
conversion` → `cro`/`paywalls` were not in the top 5). The model picked
correctly in 19/19 cases where a correct skill was available.

Caveats: 20 cases give roughly a ±10% confidence interval, and the dev/val rows
are optimistic because aliases were written after inspecting seen failures.

## Capability labels

Skill descriptions are English and miss colloquial intent (`flaky`, `focus
ring`, `jwt`). The agent prepends a capability label:

```
byeol find "security: review jwt validation logic"
byeol find "accessibility: focus ring is invisible"
byeol find "debugging: flaky test fails one in ten runs"
```

Labels: `debugging`, `security`, `accessibility`, `design`, `animation`,
`documents`, `research`, `marketing`, `science`, `browser`, `planning`,
`refactor`, `review`, `performance`, `data`, `architecture`, `skill`.

The label is a **soft prior** (weight 0.6): a specific keyword in the task can
still outrank it. On the same 20 cases: plain queries 70% recall@5, labelled
queries 90%, and end-to-end 85%.

## Watching quality

```bash
byeol stats     # retrieval counts + judge health
byeol misses    # queries that found nothing, or only weak matches
byeol label --list             # unlabeled search groups ready to judge
```

`stats` splits the two pipelines so the denominators stay honest:

```
log: ~/.local/share/byeoljari/queries.jsonl (902 queries, 137 unique, 1.2% no match)
loads: 3

judge:
  total:         120
  applied:       112 (93.3%)
  fallback:      8 (6.7% of runs)
  contradiction: 12 (10.7% of applied)
  median latency: 953ms
```

`fallback` is a share of **judge runs**, `contradiction` a share of **applied**
runs, and a run that predates logging is not counted as a failure.

`misses` separates the two kinds of bad result, because they need different
fixes: nothing matched at all, or something matched weakly (`top1 < 5`).

```
runs: 902
zero-result: 10
low-score (top1 < 5): 2

  [low]   review jwt  (x2)  top1=code-review 4.6
  [zero]  PPT  (x1)
```

Both `find` and `recommend` write `queries.jsonl`, with a `command` field so the
two paths can be measured separately.

`byeol misses --json` emits the same list for labelling. Labelled misses go in
`labels.jsonl` next to the raw logs, written by `byeol label`:

```bash
byeol label --list                                   # search groups worth judging
byeol label <event_id> --verdict bad --issue ranking_failure --skills <id>
byeol label --stats                                  # ready / unlabeled / conflicted
```

### Log files

| file | written by | contents |
|---|---|---|
| `queries.jsonl` | `find`, `recommend` | command, query, result count, top1, scores |
| `judge.jsonl` | `recommend --judge` | applied, fallback, contradiction, none, latency, ranking |
| `labels.jsonl` | `label` | human-verified answers for misses |

Statistics are computed from these files, so a changed metric can be recomputed
over old data. `BYEOLJARI_NO_LOG=1` disables all of them, and `--judge-log <path>`
overrides the judge file.

## Logging

`byeol find` appends one JSON line per query to
`$XDG_DATA_HOME/byeoljari/queries.jsonl` (default `~/.local/share/byeoljari/`).
Fields: `ts`, `query`, `results`, `top1`, `top1_score`, `top5`, `scores`.
Nothing leaves the machine. Old log lines without the newer fields still load.

`byeol stats` reports the zero-result rate, average top1 score, top picks,
grouped no-match queries, and recent queries. The JSON payload includes
`zero`, `zeroRate`, `avgTop1Score`, and `misses`.

```bash
byeol stats          # zero-result rate, avg top1 score, top picks, no-match
byeol stats --json
```

Disable with `BYEOLJARI_NO_LOG=1`; redirect with `XDG_DATA_HOME`.

## Aliases

Skill descriptions are vendor copy and miss common vocabulary. `aliases/default.json`
maps a skill id to extra capability terms (`reddit` → `last30days`, `memory leak`
→ `diagnosing-bugs`, `bypass` → `security-audit`). Aliases are indexed with a
weight between the name and the description.

```jsonc
// ~/.config/byeoljari/aliases.json adds to the bundled defaults
{ "my-skill": ["internal-tool", "billing-service"] }
```

Disable them for an A/B run with `BYEOLJARI_NO_ALIASES=1`.

### Query-side synonyms (v5 lexical normalization)

`aliases/synonyms.json` is a typed query-side lexicon, embedded in the binary
with `include_str!`. It is separate from `aliases/default.json`: default aliases
are indexed per skill, while synonyms expand query units before scoring.

- 17 groups: 5 active (1 `equivalent`: categorize/categorise/classify/label;
  4 `variant`: color/colour, authentication/auth, accessibility/a11y,
  automate/automated/automation) and 12 inactive `related` groups.
- Only `equivalent` and `variant` are active. `variant` covers spelling
  variants, abbreviations, and same-root derivational/POS forms
  (`automate/automated/automation` only). `automatic`/`automatically` and
  semantic relatedness such as `automation ↔ workflow` are excluded.
- Expansion is one hop from pre-expansion unit snapshots, longest span wins and
  spans do not overlap, groups are capped at 4 members and terms at 4 words, and
  each unit splits a 0.55 weight budget across its newly added tokens.
- Limits are tracked explicitly: `automate` expansion affects 175
  automation-related catalog skills (set count, not per-skill score deltas),
  `fresh3-en` carries a small inherited
  regression, and unrelated automation skills can enter the top 5 for browser
  automation queries (see Limitations).

## Development

```bash
cargo test                                   # 202 tests (184 unit + 18 integration)
cargo run -- status                          # discovered roots and counts
cargo run -- find "review jwt" --root ~/.agents/skills
cargo run -- load security-audit             # full skill body + supporting files
cargo run -- eval                            # dev-en
cargo run -- eval --set heldout-en           # English held-out
cargo run -- eval --set dev-en               # tuning half
cargo run -- eval --set val-en               # sealed half
cargo run -- eval --set fresh-en             # fresh blind set (new phrasings)
cargo run -- eval --set fresh2-en            # capability labels
cargo run -- eval --set fresh2-plain         # same cases without labels
cargo run -- eval --set real-en-40           # historical baseline set
cargo run -- eval --file eval/live-2026-12-10.json   # external candidate set
cargo run -- eval --set dev-en --save /tmp/byeol-report.json  # reproducible report
cargo install --path . --root ~/.local       # install the local build
```

The original JavaScript implementation is kept under `js/` for reference.

## Limitations

- Lexical retrieval. A bad translation produces a bad search; the top-1 numbers
  measure retrieval, not the agent's translation quality.
- Near-duplicate skills (three TDD variants, four design skills) still cause
  ambiguity; the model's judgment covers most of it.
- Query-side synonym expansion is deliberately narrow. Only the 5 approved
  active groups expand; the 12 `related` groups stay inactive. The inherited
  `fresh3-en` auth query regression (R@5 14→13, MRR −0.010, nDCG@5 −0.011860)
  remains, and `log into website verify browser automation` now places two
  unrelated automation skills in the top 5 (metrics unchanged because the
  expected skill stays top 1). `scrape product prices daily automation` top 5
  is unchanged. Both items are monitored and require separate approval to
  change.
- HTTP skill catalogs are not discovered. `http://`/`https://` entries in an
  OpenCode `skills` config, and the retired `urls` key, are ignored: only local
  directories are searched and `byeol` never makes network requests.
- `npx skills check` reports hidden skills as "modified" because the frontmatter
  flag changes the content hash. Updates still work.
- On Unix, a subcommand whose stdout reader exits early (for example
  `byeol misses | head`) exits 0 instead of panicking. The fix silences the
  `BrokenPipe` panic rather than restoring `SIGPIPE`, so the exit code is 0
  and not 141. If **stderr** is the closed pipe, a failing command can report 0
  instead of its error code; that case is still open.

## Documentation

- [Architecture](docs/architecture/overview.md) — what is implemented today
- [Roadmap](docs/project/roadmap.md) — M0–M6 and decision gates
- [Rules](docs/rules.md) — invariants, eval hygiene, security boundaries
- [M0 plan](docs/plans/m0-invisible-router/README.md) — current work
- [Universal Skill Engine](docs/design/universal-skill-engine.md) — north star

## Changelog

See [CHANGELOG.md](CHANGELOG.md) for release notes.

## License

MIT
