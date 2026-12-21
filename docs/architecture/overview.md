---
title: Architecture Overview
type: architecture
status: approved
updated: 2026-12-21
---

# 아키텍처 (As-Is)

> 현재 구현된 `byeoljari` v0.7.1의 구조. 미래 설계는 [`Universal Skill Engine`](../design/universal-skill-engine.md)을 본다. 이 문서의 모든 서술은 `src/*.rs` 9개 모듈(7,810줄)과 `tests/` 3개 통합 테스트(1,111줄)를 읽고 확인한 것이며, 기준 버전은 `Cargo.toml`의 `0.7.1`, 기준 상태는 debt A+B(`05ea262`)와 v5 어휘 정규화를 통합한 `feat/v5-integration` worktree다.

## 1. 한 줄 정의

**에이전트의 스킬 카탈로그를 프롬프트에서 숨기고, 작업이 들어오면 로컬에서 검색해 필요한 1~2개만 로드하게 하는 라우터.**

- 카탈로그가 3,000개를 넘어도 모델은 검색 결과 상위 몇 개만 본다. 검색은 네트워크/모델 없이 로컬에서 돈다.
- 스킬 파일은 읽기만 한다. 어떤 스킬을 호스트가 노출할지는 호스트 설정이 소유하고, 이 도구는 그 상태를 관찰해 보고한다(`visibility.rs`).
- 숨겨진 스킬도 설치는 유지되고 ID로 로드할 수 있다. `load`는 본문과 지원 파일 경로만 돌려주고, 로드 자체는 호스트 모델이 결정한다.

## 2. 저장소 구조

```
byeoljari/
├── src/               9개 모듈, 총 7,810줄
│   ├── main.rs        CLI 디스패치, 명령 핸들러, JSONL 로깅, broken-pipe 처리, help
│   ├── search.rs      발견·토크나이즈·쿼리 계획·동의어 확장·스코어링·SKILL.md 파싱
│   ├── opencode_config.rs  opencode.json(c)의 skills 경로 읽기·경고
│   ├── recommend.rs   find의 에이전트용 JSON (후보·커버리지 공백·동률)
│   ├── judge.rs       외부 명령을 자식 프로세스로 실행하는 2차 재정렬기
│   ├── eval.rs        지표 계산, 데이터셋 메타, 리포트 JSON
│   ├── label.rs       트래픽 정규화·키·라벨 저장·그룹핑·export
│   ├── catalog.rs     가시 카탈로그 수와 FNV-1a 64 식별 해시
│   └── visibility.rs  status (읽기 전용 카탈로그 관찰)
├── aliases/           default.json (스킬별 인덱스 alias), synonyms.json (질의측 동의어 사전)
├── eval/              11개 manifest 항목(내장 10세트 400케이스 + candidate 1), reports/
├── scripts/           judge 래퍼, 설치, e2e, release-check
├── tests/             CLI 통합 테스트 3개 (broken_pipe_cli, opencode_config_cli, save_report_cli)
├── js/                v0.1.0에서 동결된 참조 포트
├── .github/workflows/ ci.yml, release.yml
└── Cargo.toml / README.md / CHANGELOG.md / docs/
```

Rust 2024. 런타임 의존성은 `serde`, `serde_json` 둘뿐이다. CLI 파서, 검색, JSONC 스캐너, 설정 로더, 날짜 변환(`label.rs:utc_rfc3339`)까지 직접 구현했다. 테스트는 202개다: 단위 테스트 184개(search 57, label 37, main 30, eval 15, judge 12, opencode_config 12, catalog 9, recommend 9, visibility 3) + `tests/` 통합 테스트 18개(broken_pipe_cli 3, opencode_config_cli 14, save_report_cli 1).

## 3. 실행 흐름

두 경로가 있다. `find`는 사람이 읽는 표, `recommend`는 에이전트가 읽는 JSON이다.

```
byeol find "dark mode colors contrast"
  → default_roots_with_warnings()
       6개 디렉터리 루트 + opencode.json(c)의 skills 로컬 경로
       깨진 설정은 stderr 경고 1회 후 계속 (명령 실패 아님)
  → load_skills()        SKILL.md 파싱 → ID 중복 제거(뒤 루트 승리)
  → build_query()        어간/약어 확장 + 질의측 동의어 확장 + 쿼리 단위 분해
  → bm25_rank()          IDF 가중 필드 스코어링
  → top-N 출력            + queries.jsonl 로그
  → 모델 판단             byeol load <스킬-id> 또는 호스트 skill 도구
```

```
byeol recommend "review jwt" [--judge]
  → search()             후보 pool = max(--limit, --judge-topk, 2)
  → 임계값 필터           MIN_COVERAGE / MIN_TOP_SCORE (judge가 있으면 전부 통과)
  → judge::judge()       stdin/stdout JSON으로 재정렬, 실패하면 BM25 순서 유지
  → missing_units()      카탈로그가 못 덮는 쿼리 단어
  → needs_clarification  상위 2개 점수 차 < MIN_SCORE_GAP
  → queries.jsonl + judge.jsonl
```

`find`(검색)와 `load`(로드)의 분리가 핵심이다. 검색은 후보만 주고, 최종 선택은 모델이 한다. `recommend`는 여기에 "카탈로그에 없다"와 "상위 둘이 구분되지 않는다"는 두 신호를 더한다 — 에이전트가 스스로 계산할 수 없는 정보만 싣는다.

## 4. 모듈

### `search.rs` — 1947줄

**루트 발견 (`default_roots_with_warnings` / `default_roots`)**

OpenCode와 동일한 우선순위(낮음→높음):

1. `~/.claude/skills`
2. `<ancestor>/.claude/skills`
3. `~/.agents/skills`
4. `<ancestor>/.agents/skills`
5. `~/.config/opencode/skills`
6. `<ancestor>/.opencode/skills`
7. `opencode.json` / `opencode.jsonc`의 `skills` 로컬 경로 (`opencode_config.rs`가 append)

`BYEOLJARI_SKILLS` 또는 `--root`가 있으면 발견을 대체한다. 존재하는 디렉터리만, 중복 없이 담는다. 설정 파일이 깨졌거나 읽을 수 없으면 `ConfigWarning`에 모아 `status --json`의 `warnings`와 stderr로 내보내고, 경고를 제외한 발견은 계속 진행한다.

**스킬 발견 (`discover_skill_files` / `walk_skill_dir`)**

- 최대 6단계 깊이
- 루트 바로 아래 `*.md`는 플랫 스킬, 하위 디렉터리의 `SKILL.md`는 디렉터리명을 ID로 사용
- 숨김 디렉터리, `node_modules`, 심볼릭 링크는 건너뜀
- 같은 ID는 `load_skills`에서 나중 루트가 이김
- `count_skill_files`는 `status`용으로, 발견이 건너뛰는 캐시까지 세는 별도 워커

**토크나이저 (`tokenize`)**

| 처리 | 예 |
|---|---|
| 소문자·구분자 정규화 | `docs/에` → `docs` |
| 영어 어간 | `planning` → `plan`, `parsing` → `parse` |
| 복수/과거형 | `vulnerabilities` → `vulnerability` |
| 알파넘 분리 | `last30days` → `last`, `30`, `days` |

`STOP` 53개(영어 관사·대명사 + 한국어 조사)는 버린다. 2글자 미만도 버린다.

**쿼리 계획 (`build_query`)**

- `QueryUnit` 단위로 쿼리 단어를 분해. 어형 변이는 대안 토큰으로 붙인다.
- `ABBREVIATIONS`: 영어 약어 13쌍 (`ppt` → pptx/slides/presentation/deck 등)
- `CAPABILITY_LABELS`: 17개. `security: ...` 형태의 접두 라벨은 0.6 소프트 사전확률이 되고 coverage unit에서는 빠진다.
- `GENERIC_TERMS`: 17개. `best`, `practices` 같은 마케팅 단어는 점수를 못 받는다.
- **질의측 동의어 확장 (`apply_synonym_expansions`)**: `aliases/synonyms.json`을 `include_str!`로 내장하고 `OnceLock`으로 한 번 파싱한다. 각 그룹은 `SynonymRelation { Equivalent, Related, Variant }` 중 하나이며 `active()`는 `Equivalent | Variant`만 활성화한다(현재 활성 5그룹: equivalent 1 + variant 4, `related` 12그룹은 비활성). 그룹당 최대 4멤버·멤버당 최대 4단어, 확장은 사전 스냅샷 기준 **한 홉**, 최장 구 우선·비겹침, 새 토큰에 `SYNONYM_WEIGHT_BUDGET = 0.55`를 균등 분할한다. 확장 토큰도 coverage에 반영된다.
  - v5 승인 범위: `variant`는 철자·약어·교체 표기 및 같은 어근 파생/POS 변형(`automate/automated/automation`만 추가). `automatic`/`automatically`, `automation ↔ workflow` 같은 의미 관련어는 넣지 않았다.

**스코어링 (`bm25_rank`)**

이름과 달리 고전 BM25는 아니다. IDF 가중 합 + 휴리스틱이다.

```
idf(t)      = ln(1 + N / df(t))
field hit   = id 3.0 (3글자 이하면 1.8) > name 2.6 > alias 2.2 > description 1.0
desc 정규화 = 1 / sqrt(1 + desc_tokens/30)
phrase 보너스 = 설명 3.5 / ID 4.0 (5글자 이상 phrase만)
다중 매칭     = 0.6 × (matched - 1)
coverage     = 0.55 + 0.45 × (매칭된 unit / 전체 unit)
포맷 보너스   = xlsx/docx/pptx/pdf ID 정확 일치 시 +12
번역 스킬     = `-ko`, `-ja` 등 접미사 ID는 ×0.25
```

판정 상수는 `MIN_COVERAGE = 0.5`, `MIN_TOP_SCORE = 3.0`, `MIN_SCORE_GAP = 0.05`다. `ensure_english`는 한글이 섞인 쿼리를 거부한다(exit code 2) — 카탈로그와 라벨이 영어라 번역 없이 매칭하면 결과가 나쁘고, 조용히 틀리는 것보다 실패가 낫다.

**공개 진입점**: `default_roots_with_warnings`, `default_roots`, `tokenize`, `bm25_rank`, `search`, `load_skills`, `load_skill`, `discover_skill_files`, `count_skill_files`, `frontmatter_range`, `frontmatter_body`, `is_hidden`, `contains_hangul`, `ensure_english`, `missing_units`, `query_unit_count`, `MIN_COVERAGE`, `MIN_TOP_SCORE`, `MIN_SCORE_GAP`.

### `opencode_config.rs` — 480줄

OpenCode 설정 파일에서 추가 스킬 루트를 읽는다. 설정 탐색 순서(낮음→높음): 전역 `~/.config/opencode/opencode.json[c]` → 프로젝트 루트→cwd의 `opencode.json[c]` → 각 프로젝트의 `.opencode/opencode.json[c]`. 시스템 설정(`/etc/opencode`, macOS `/Library/Application Support/opencode`)은 읽지 않는다.

- `skills`는 문자열 배열 또는 폐기된 객체 형식 `{"paths": [...]}`를 읽는다. 경로는 절대/`~/`/상대(cwd 기준)를 지원하고 존재하는 디렉터리만 append한다. `http://`/`https://` 항목과 폐기된 `urls` 키는 네트워크 접근 없이 무시한다.
- JSONC 스캐너(`strip_jsonc`)는 의존성 없이 주석·후행 쉼표를 제거하고 문자열 내용은 보존한다. UTF-8 BOM은 파일 맨 앞에서만 제거한다.
- `append_roots_with(roots, home, ancestors, warn)`가 `ConfigWarning { file, reason }`을 콜백으로 전달하고, `append_roots` 래퍼는 stderr에 한 줄로 출력한다. 깨진 설정은 명령을 실패시키지 않는다. `resolve`/`lexical_normalize`/`same_dir`이 중복 루트와 표시 경로를 결정한다.

**공개 진입점**: `ConfigWarning`, `append_roots`, `append_roots_with`.

### `main.rs` — 2566줄

CLI 디스패치와 8개 `run_*` 핸들러(`find`, `recommend`, `load`, `status`, `eval`, `stats`, `misses`, `label`) + `print_help`가 전부 여기 있다. `validate_args`가 허용 옵션/값 필요 옵션/위치 인자를 검사하고, `limit_from`·`judge_from`·`roots_from_with_warnings`이 각각 숫자, judge 설정, 루트/설정 경고를 해석한다. `main`은 broken-pipe 패닉을 감지해 정상 종료(0)로 바꾼다.

- **설정 경고**: `roots_from_with_warnings`가 반환한 `ConfigWarning`을 각 명령이 stderr에 출력하고, `status --json`은 `warnings` 배열을 payload에 싣는다.
- **로깅**: `log_pairs`가 `queries.jsonl`, `log_load`가 `loads.jsonl`, `log_judge`가 `judge.jsonl`에 append-only JSONL을 쓴다. 한 줄은 `log_entry`가 만든다(`ts`, `command`, `query`, `event_id`, `query_key`, `query_norm`, `results`, `top1`, `top1_score`, `top5`, `scores`).
- **judge 해석(`judge_from`)**: `--judge-cmd` → `BYEOL_JUDGE_CMD` → PATH의 `byeol-judge-jev` → `byeol-judge-local` 순. `--judge`만 주면 이 체인을 쓴다.
- **eval 세트**: `EVAL_SETS` 10개 이름과 `eval_text` 매핑이 여기 있고, 데이터는 `include_str!`로 바이너리에 내장된다.
- **status 부가 정보**: `unmanaged_sources`가 `.hermes/skills`, `.claude/plugins`, `.cache/opencode/npm`(ephemeral)을 따로 센다.
- **stats/misses 집계**: `summarize`, `summarize_loads`, `summarize_judge`, `classify_misses`(zero-result / low-score / non-english, `LOW_SCORE = 5.0`).

**공개 진입점**: `main`, `run_find`/`run_recommend`/`run_load`/`run_status`/`run_eval`/`run_stats`/`run_misses`/`run_label`, `validate_args`, `EVAL_SETS`, `eval_text`.

### `label.rs` — 1234줄

검색 트래픽을 라벨링 가능한 단위로 바꾼다. 단위는 개별 줄이 아니라 `query_key` 그룹(`command` + 정규화 쿼리)이다.

- `Event`: `queries.jsonl` 한 줄. `event_id`/`command`가 없는 옛 줄은 원문에서 안정적인 ID를 합성해 `legacy`로 표시한다.
- `Label`: `labels.jsonl` 한 줄. `verdict`는 `good`/`bad`/`unanswerable`/`ambiguous`, `scope`는 `event`/`group`.
- `group_events` → `Unlabeled` / `Ready` / `Conflicted`. 같은 그룹에 상충 라벨이 있으면 `Conflicted`.
- `export_cases`가 라벨 그룹을 eval `Case`로 바꾸고, `dedupe_against_eval`이 이미 eval에 있는 쿼리를 뺀다(`--include-duplicates`로 해제).
- `fnv1a64`/`query_key`/`normalize_query`는 해시와 키를 만든다. `mode_from`이 `label` 서브모드(`Mode` 6종)를 가른다.

**공개 진입점**: `Event`, `Label`, `read_events`, `read_labels`, `append_label`, `validate_label`, `label_for_event`, `group_events`, `summarize`, `export_cases`, `dedupe_against_eval`, `mode_from`, `parse_verdict`, `normalize_query`, `query_key`, `fnv1a64`.

### `eval.rs` — 511줄

- 지표: precision@1, recall@3, recall@5, MRR, nDCG@5
- `expect`는 단일 정답이 아니라 허용 가능한 스킬 집합이다. `hit_at`이 top-k 안의 교집합을 본다.
- `case_metrics`가 케이스별 MRR과 nDCG@5를 계산하고, `run`이 도메인별 `DomainStat`까지 모은다.
- `dataset_meta`가 `eval/manifest.json`의 `status`/`frozen`/`version`을 붙인다.
- `report_json`이 재현 가능한 리포트를 만든다: 툴 버전, `evaluated_at`, `catalog {skill_count,total,hidden,hash}`, 데이터셋 메타, 지표, 케이스별 결과.
- 설치되지 않은 기대 스킬은 `unknown_expectations`가 경고한다.

**공개 진입점**: `Case`, `Row`, `EvalResult`, `Metrics`, `run`, `cases_from_json`, `dataset_meta`, `dataset_meta_from_json`, `report_json`, `hit_at`, `case_metrics`, `unknown_expectations`.

### `recommend.rs` — 376줄

`find`의 에이전트용 형태. BM25 후보를 받아 `Candidate { id, score, match_level }`로 바꾸고 세 가지를 더한다.

- `missing`: 카탈로그 어디에도 없는 쿼리 단어(`missing_units`). 카탈로그가 비어 있으면 생략 — 환경 문제와 능력 공백을 구분한다.
- `needs_clarification`: 상위 두 후보의 상대 점수 차가 `MIN_SCORE_GAP` 미만이면 두 ID를 올린다. 자르기 전에 계산하므로 `--limit 1`이어도 동률을 알 수 있다.
- `JudgeReport`: judge가 적용됐는지(`applied`), `none`, `none_from_candidates`, `contradiction`, 후보별 verdict, 실패 사유.

`match_level`은 `Strong`/`Weak`. 단어 하나짜리 쿼리는 문맥이 없으므로 항상 `Weak`이고, 3/4 이상 커버해야 `Strong`이다.

**공개 진입점**: `recommend`, `to_json`, `MatchLevel`, `JudgeReport`, `Recommendation`, `Candidate`.

### `judge.rs` — 361줄

외부 명령을 자식 프로세스로 실행하는 2차 재정렬기. `sh -c`로 실행하므로 파이프·래퍼를 쓸 수 있다.

```
stdin  {"query": "...", "candidates": [{"id": ..., "name": ..., "description": ...}]}
stdout {"order": ["best", "second", ...], "none": 0.12}
```

- `JudgeConfig { command, timeout_ms: 10_000, topk: 20 }`
- `Verdict { id, capable, relevance }` — 후보별 독립 판정
- `Judgement { ordered, none, verdicts, none_from_candidates, contradiction }`. judge가 지어낸 ID는 호출자가 버린다.
- `contradiction`은 "아무것도 안 맞는다"는 답과 후보별 verdict가 어긋난 경우다. 배치 질문이 개별 질문보다 부실하게 읽히는 현상이 관측돼 따로 표시한다.

명령이 없거나, JSON이 깨지거나, 타임아웃이면 `Err`를 돌려주고 호출자는 BM25 순서를 유지한다. judge는 `eval` 경로에 들어가지 않는다 — 리포트 수치는 순수 lexical이다.

**공개 진입점**: `JudgeConfig`, `Verdict`, `Judgement`, `judge`.

### `catalog.rs` — 186줄

카탈로그 정체성. `CatalogInfo { skill_count, total, hidden, hash }`를 만들고, `hash_visible`이 FNV-1a 64 해시를 낸다.

- 해시 대상은 **가시** 스킬뿐: `id`, `name`, `description`을 길이 접두어와 함께 넣고 ID로 정렬한다. 루트 순서에 독립적이고, 다른 바이트열과 충돌하지 않도록 `byeol-catalog-v1\0` 접두어를 둔다.
- 숨겨진 스킬은 개수에는 들어가고 해시에는 안 들어간다. 다만 BM25의 df/IDF에는 여전히 기여하므로, 숨김 편집은 이 해시로 검증되지 않는다.
- `byeol status --json`과 `eval --save` 리포트가 같은 해시를 싣는다.

**공개 진입점**: `CatalogInfo`, `info`, `hash_visible`.

### `visibility.rs` — 149줄

**읽기 전용** 카탈로그 상태. `status()`는 각 루트의 `discover_skill_files` 결과를 세고, 각 파일의 frontmatter를 읽어 `disable-model-invocation: true` 또는 `opencode/autoinvoke: false`가 있는지만 본다.

- `Status { total, definitions, self_hidden, visible, roots, duplicates }`
- `SkillState`: `Visible` / `SelfHidden`. `RootStatus { path, skills }`.
- 중복 ID는 루트를 가로질러 세고, 마지막 루트의 상태가 이긴다(OpenCode 우선순위와 동일).
- 파일을 쓰지 않는다. `fs`를 쓰는 곳은 읽기(`read_to_string`)뿐이고, 스킬 노출을 바꾸는 기능은 v0.4.0에서 전부 제거됐다. 숨김은 스킬 자신의 frontmatter나 호스트 설정이 결정하고, 이 모듈은 그 결과를 보고만 한다.

`status` 명령은 여기에 `catalog::info`의 가시 수·해시와 `main.rs:unmanaged_sources`의 미관리 소스를 덧붙여 출력한다.

**공개 진입점**: `SkillState`, `RootStatus`, `Status`, `status`.

## 5. CLI 명령

`main()`의 `match command` arm과 정확히 같은 10개다.

| 명령 | 별칭 | 역할 |
|---|---|---|
| `find` | `f` | 검색 결과 표/JSON + `queries.jsonl` 로그 |
| `recommend` | `r` | 후보 + `missing` + `needs_clarification` JSON, 선택적 judge |
| `load` | `l` | 본문 + base dir + 지원 파일 목록 |
| `status` | — | 루트별 개수, 자체 숨김, 가시 수, 중복 ID, 카탈로그 해시, 미관리 소스, 설정 경고 |
| `eval` | — | 내장/외부 세트 평가, `--verbose`/`--json`/`--save` |
| `stats` | — | 쿼리·로드·judge 로그 집계 (zero rate, top1 score, miss 그룹) |
| `misses` | — | zero-result / low-score / non-english 쿼리 목록 |
| `label` | — | `--list`/`--stats`/`--sample N`/`--export`/`--interactive` 또는 이벤트 ID 평가 |
| `version` | `-v`, `--version` | `CARGO_PKG_VERSION` 한 줄 |
| `help` | `-h`, `--help` | 사용법 + 현재 라이브러리 루트 |

잘못된 입력은 exit code 2다: 알 수 없는 명령/옵션, 값이 빠진 옵션, 위치 인자 오용, 알 수 없는 `--set`, `--set`과 `--file` 동시 지정, `--save` 없는 `--force`, `label` 모드 충돌. 루트를 못 찾은 `status`는 exit code 1이다. `--root`는 반복 지정할 수 있고, 없으면 `default_roots()`를 쓴다. 설정 파일 경고는 명령을 실패시키지 않고 stderr에 한 줄씩 출력되며, `status --json`에는 `warnings` 배열로 포함된다.

## 6. 데이터·설정 표면

| 표면 | 내용 |
|---|---|
| `BYEOLJARI_SKILLS` | 루트 경로 목록 (`std::env::split_paths`), 발견 대체 |
| `--root` | 반복 지정 가능한 루트, 발견 대체 |
| `BYEOLJARI_ALIASES` | 사용자 alias 파일 경로 |
| `BYEOLJARI_NO_ALIASES` | alias 병합 비활성화 |
| `BYEOLJARI_NO_LOG` | 모든 JSONL 쓰기 비활성화 |
| `BYEOL_JUDGE_CMD` | `--judge` 시 judge 명령 (PATH 체인보다 우선) |
| `XDG_DATA_HOME` | 로그 디렉터리 기준 (`$XDG_DATA_HOME/byeoljari`, 없으면 `~/.local/share/byeoljari`) |
| `~/.config/byeoljari/aliases.json` | 번들 alias에 **추가** 병합 |
| `aliases/synonyms.json` | 번들 질의측 동의어 사전(17그룹, `include_str!` 내장, 사용자 덮어쓰기 없음) |
| `opencode.json` / `opencode.jsonc` | 로컬 `skills` 경로(전역·프로젝트·`.opencode/`); 파싱 실패는 stderr 경고 + `status --json`의 `warnings` |

alias는 `aliases/default.json`(바이너리에 `include_str!`)에 사용자 파일을 이어 붙인다. 필드 가중치에서 alias는 name보다 낮고 description보다 높다. `aliases/synonyms.json`은 인덱스측 alias와 별개로 **질의 확장**에만 쓰이고, 깨진 JSON이나 잘못된 그룹은 조용히 건너뛴다. `opencode.json(c)`의 `skills`는 로컬 경로만 읽고 URL 항목은 무시한다.

로그는 append-only JSONL 4종이다. 모두 `data_dir()` 아래에 생긴다. 쿼리·로드·judge 로그 쓰기 실패는 명령을 실패시키지 않지만, 라벨 기록이 실패하면 exit code 2다.

| 파일 | 기록 시점 | 내용 |
|---|---|---|
| `queries.jsonl` | `find`, `recommend` | 쿼리, 결과 수, top1/top5, 점수, `event_id`, `query_key` |
| `loads.jsonl` | `load` | `ts`, 로드한 스킬 `id` |
| `judge.jsonl` | `recommend --judge` (`--judge-log`로 경로 변경) | applied/fallback, `none`, 후보 수, 지연, 최종 순위 |
| `labels.jsonl` | `label` (평가 저장 시) | verdict, issue, scope, expected/observed, evaluator, note |

## 7. 현재 측정값 (2026-12-21, 3,134 스킬)

`feat/v5-integration` 통합 검증(2026-12-21) 기준. 카탈로그 **가시 3,087 / 전체 3,134 / 숨김 47**, 해시 `bb4383e82a40bb87`이며 debt-control과 v5 treatment가 동일하다.

### Working 32 (동결 `eval-cases.jsonl`)

| 지표 | Control (debt A+B) | Treatment (v5 통합) | Δ |
|---|---:|---:|---:|
| P@1 | 0.531250 | **0.562500** | +0.031250 |
| R@3 | 0.781250 | **0.812500** | +0.031250 |
| R@5 | 0.843750 | **0.875000** | +0.031250 |
| MRR | 0.659896 | **0.685937** | +0.026041 |
| nDCG@5 | 0.596789 | **0.623948** | +0.027159 |

- 각 실행 2회 byte-identical, 모든 exit 0.
- `never_returned`: control 14 → treatment 13 (`triage` 해소, 신규 없음).
- hard guardrail `real-en-40`, `heldout-en`, `heldout-en-30`: 5지표 모두 control 이상(PASS).
- 성능: Working 32 하니스 3회 교대 median 3.32s → 3.38s (1.018×, ≤1.20), max RSS −16KB (≤+5MB).
- `fresh3-en`은 v4에서 상속된 회귀가 그대로 남는다: P@1 40.0% / R@3 55.0% / R@5 65.0% (control 70.0%), MRR 0.499167→0.489167, nDCG@5 0.391447→0.379587.

### 내장 10세트 (2026-12-21, control → treatment)

- `heldout-en` 75/100 → 76/100 P@1, R@3 87→88, R@5 92→93; `dev-en` 37→38 / 44→45 / 47→48; `val-en`·`fresh-en`·`fresh2-*`·`fresh3-plain`·`heldout-en-30`·`real-en-40` 동일.
- `real-en-40`: P@1 45.0% (18/40), R@3 65.0% (26/40), R@5 80.0% (32/40), MRR 0.579583, nDCG@5 0.548824.
- `heldout-en-30`: P@1 76.7% (23/30), R@3 90.0% (27/30), R@5 96.7% (29/30), MRR 0.842778, nDCG@5 0.656926.

### 과거 기준선

[`eval/reports/2026-12-10-real-en-40.json`](../../eval/reports/2026-12-10-real-en-40.json)은 v0.7.1 시점 리포트다. 측정 시각 `2026-12-10T04:58:43Z`, 카탈로그 **가시 3,085 / 전체 3,132 / 숨김 47**, 해시 `0f826142da826a73`, `real-en-40` 19/40 (47.5%) / 27/40 (67.5%) / 33/40 (82.5%), MRR 0.600, nDCG@5 0.576. 카탈로그가 달라졌으므로 현재 수치와 직접 비교하지 말고 리포트의 `catalog` 블록을 함께 본다.

- 같은 규모(3,132 스킬)의 BM25 recall@20은 97.5%다([retrieval benchmark](../benchmarks/2026-12-09-retrieval.md)). 실패의 대부분은 후보 생성이 아니라 **상위 순위 정렬**이다.
- 내장 평가 세트는 10개 세트, 케이스 합계 400이다: heldout-en 100, dev-en 50, val-en 50, fresh-en 50, heldout-en-30 30, real-en-40 40, fresh2-en 20, fresh2-plain 20, fresh3-en 20, fresh3-plain 20. 기본 `--set`은 `dev-en`.
- `--file`로 외부 세트도 돌릴 수 있다(내장 아님). `eval/live-2026-12-10.json`이 현재 카탈로그용 candidate 세트다.

## 8. 현재 한계

- **lexical retrieval**: 영어 번역이 나쁘면 검색도 나쁘다. 번역은 호스트 모델 몫이라 이 저장소에서 측정할 수 없다. 한글 쿼리는 `ensure_english`가 거부한다.
- **p@1 45.0%**: 3,134 스킬 카탈로그의 `real-en-40` 기준으로 top1 정확도가 후보 생성보다 훨씬 낮다. R@5 80.0%와의 격차가 순위 문제를 말해준다.
- **judge는 기본 경로가 아니다**: 외부 명령이 있어야 돌고, 실패하면 조용히 BM25로 돌아간다. 리포트 수치에도 들어가지 않는다.
- **near-duplicate**: TDD 3종, 디자인 4종, JWT 공격/구현 스킬 다수처럼 토큰이 겹치는 그룹이 상위를 차지한다.
- **v5 동의어 확장의 알려진 한계**: 활성 그룹은 승인된 5개뿐이고 `related` 12그룹은 비활성이다. `variant`는 `automate/automated/automation`까지로 제한했으며 `automatic`/`automatically`·`automation ↔ workflow`는 제외했다. 이 확장이 자동화 관련 카탈로그 스킬 175개(`automate` 138, `automated` 138, `automation` 50)와 연관된다(집합 크기 기준이며 스킬별 점수 변화량은 별도 기록하지 않음).
  - 잡음: `log into website verify browser automation`(dev-en/heldout-en)에서 무관한 자동화 스킬 2개(`implementing-soar-automation-with-phantom`, `detecting-aws-guardduty-findings-automation`)가 top5에 진입한다. 지표는 불변이지만 별도 모니터링 항목이다. `scrape product prices daily automation`의 top5는 control과 동일하다.
  - 회귀: `fresh3-en`의 `architecture: explain how billing and auth connect`가 R@5 True→False, MRR 0.2→0, nDCG@5 0.237198→0으로 내려간다(v4에서 상속, v5에서 악화되지 않음).
- **`main.rs` 비대**: 2,566줄에 CLI·로깅·stats/misses 집계·eval 로딩·label 명령이 모두 있다. 모듈 경계가 아니라 파일 경계가 커진 상태다.
- **broken pipe**: stdout이 먼저 닫히는 경우는 정상 종료(0)로 처리되지만, stderr가 닫힌 경우 실패 명령이 0으로 보고될 수 있는 케이스가 아직 열려 있다.

## 9. 변경 지점 가이드

| 하려는 일 | 보는 곳 |
|---|---|
| 검색 품질 | `search.rs`의 `build_query` → `bm25_rank` (가중치·상수 포함) |
| v5 동의어 사전 | `aliases/synonyms.json` + `search.rs:parse_synonyms`/`apply_synonym_expansions`/`SYNONYM_WEIGHT_BUDGET` |
| 판정 임계값 | `search.rs:MIN_COVERAGE` / `MIN_TOP_SCORE` / `MIN_SCORE_GAP` |
| OpenCode 설정 루트 | `opencode_config.rs` + `search.rs:default_roots_with_warnings` + `main.rs:roots_from_with_warnings` |
| 에이전트 출력 형태 | `recommend.rs`의 `recommend`/`to_json` |
| judge 연동 | `judge.rs`의 `judge` + `main.rs:judge_from` |
| 카탈로그 상태 | `visibility.rs`의 `status` + `catalog.rs:info` |
| CLI 명령 추가 | `main.rs`의 `main` match + `validate_args` + `print_help` |
| 평가 세트 추가 | `main.rs`의 `EVAL_SETS`/`eval_text` + `eval/manifest.json` |
| 라벨→eval 승격 | `label.rs`의 `export_cases`/`dedupe_against_eval` + `main.rs:cmd_export` |
| 로그 필드 추가 | `main.rs:log_entry` (리더는 모르는 필드를 무시한다) |

## 10. 관련 문서

- [Roadmap](../project/roadmap.md)
- [Rules](../rules.md)
- ADR: [Rust core](./decisions/0001-rust-core.md), [local-first M0](./decisions/0002-local-first-m0.md), [recommend-only](./decisions/0003-recommend-only.md), [kind vs transport](./decisions/0004-kind-vs-transport.md)
- 벤치마크: [retrieval (2026-12-09)](../benchmarks/2026-12-09-retrieval.md), [first live labels (2026-12-10)](../benchmarks/2026-12-10-live-labels.md)
- [M0 plan](../plans/m0-invisible-router/README.md)
- [Universal Skill Engine](../design/universal-skill-engine.md)
