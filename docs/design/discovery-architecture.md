---
title: Discovery Architecture v1
type: design
status: proposed
updated: 2026-12-22
---

# Discovery Architecture v1

> **Status: Proposed (계약).** 이 문서는 데이터 모델과 계약의 구현 명세이며 구현 완료 선언이 아니다. 구현 순서와 작업 단위는 별도 `docs/plans/` 문서로 분리한다.
>
> 관련 문서: [ADR-0005](../architecture/decisions/0005-agent-independent-core.md) ·
> [ADR-0003](../architecture/decisions/0003-recommend-only.md) ·
> [ADR-0004](../architecture/decisions/0004-kind-vs-transport.md) ·
> [Universal Skill Engine](universal-skill-engine.md) ·
> [Rules](../rules.md)

## 0. 한 줄 정의

**수천 개의 Skill을 어떤 Agent에서든 찾고·탐색하고·해석하고·필요한 만큼만 로드할 수 있도록
검색 엔진 위에 계층적 발견(discovery) 계약을 얹는다.** 카테고리는 검색 랭킹을 대체하지
않으며, discovery는 오케스트레이터가 아니라 질의 표면(contract)이다.

### Non-goals (v1에서 하지 않는다)

- 기존 검색 랭킹·스코어링 변경. v5 검색 동작을 그대로 보존한다.
- Skill 디렉터리 이동, `SKILL.md` 수정, 파일 재작성.
- 자동 로드/자동 오케스트레이션. [ADR-0003](../architecture/decisions/0003-recommend-only.md)을 유지한다.
- Core에 host별 분기·설정 형식·host 이름.
- **새 기본 skill 루트 추가.** v1의 기본 발견 루트 목록과 layout은 현행(모두 `flat`)을 유지한다.
  구조화된(categorized) 루트는 사용자가 `config.json`으로 명시할 때만 활성화한다(§1.4).
- 자동 분류 결과의 랭킹 반영. 별도 A/B 검증 이후의 결정 사항이다.
- 원격 catalog/sync. [ADR-0002](../architecture/decisions/0002-local-first-m0.md)의 local-first를 유지한다.
- host 어댑터 코드의 이 저장소 편입. `rules.md` §2.1에 따라 어댑터는 저장소 밖에 둔다.

### 용어

| 용어 | 의미 |
|---|---|
| Skill | `SKILL.md`를 가진 로컬 지침 단위. v1에서는 `kind=skill, transport=local`만 다룬다 (ADR-0004) |
| Catalog | Skill 메타데이터의 집합 |
| **Category** | 탐색·브라우징을 위한 **영역(area) 분류**. Skill당 대표 1개(primary) |
| **Capabilities** | Skill이 수행할 수 있는 **행동(action)의 다중 라벨**. 폐쇄 어휘 |
| **Tags** | 검색·필터 보조용 자유 키워드 |
| Discovery | `find`/`recommend`/`browse`/`inspect`/`load`/`status`를 아우르는 계약 |
| Protocol | Agent-independent 요청·응답 계약 (§4) |
| Adapter | host가 Core/Protocol을 호출하도록 연결하는 저장소 밖 계층 (§5) |

---

## 1. 데이터 모델

### 1.1 Category · Capability · Tag 분리

카테고리와 capability는 **다른 개념**이다. 섞지 않는다.

| Skill | Category (영역, 1개) | Capabilities (행동, 다중) | Tags (자유) |
|---|---|---|---|
| `jwt-security-review` | `security` | `review`, `debugging` | `jwt`, `auth` |
| `react-accessibility` | `frontend` | `accessibility`, `review` | `react`, `a11y` |
| `project-docs` | `documentation` | `writing`, `planning` | `docs`, `readme` |
| `database-migration` | `database` | `refactor`, `architecture` | `sql`, `migration` |

- `category`: 대표 1개. 없으면 생략하지 않고 `unclassified`로 명시한다.
- `capabilities`: 폐쇄 어휘에서 0개 이상, 정렬·중복 제거.
- `tags`: 자유 형식(소문자 권장). 검색/필터 보조일 뿐 지시문으로 해석하지 않는다(`rules.md` §4.5).

> 북극성 문서 [Universal Skill Engine](universal-skill-engine.md) §5의 manifest 예시는
> `capabilities`를 자유 형식으로 보여준다. v1은 도메인 영역을 `category`로, Skill이 수행하는
> 행동을 폐쇄 `capabilities` 어휘로 분리한다. manifest 호환 매핑은 구현 단계에서 정의한다.

### 1.2 Skill 메타데이터 (additive)

Skill별 메타데이터는 새 `list`/`inspect` 표면과 Protocol 응답(`§4`)에 노출한다.
기존 `status --json`은 집계만 담고 Skill별 항목을 갖지 않으므로 per-skill 필드를
`status --json`에 넣지 않는다. 기존 `recommend` 항목에는 아래 필드를 additive로 추가한다.

```json
{
  "id": "jwt-security-review",
  "name": "JWT Security Review",
  "description": "Review JWT validation and authentication code",
  "path": "/path/to/skills/jwt-security-review/SKILL.md",
  "load": "byeol load jwt-security-review",
  "category": "security",
  "category_source": "rule",
  "category_confidence": "medium",
  "capabilities": ["debugging", "review"],
  "capabilities_source": "rule",
  "tags": ["auth", "jwt"]
}
```

| 필드 | 값 | 비고 |
|---|---|---|
| `category` | 문자열 또는 `"unclassified"` | 대표 1개 |
| `category_source` | `author` \| `override` \| `path` \| `rule` \| `unclassified` | 자동 분류의 출처 추적 |
| `category_confidence` | `high` \| `medium` \| `low` | author/override/path는 `high` |
| `capabilities` | 문자열 배열 | 폐쇄 어휘, 정렬 |
| `capabilities_source` | `author` \| `override` \| `rule` | 다중 라벨의 출처 |
| `tags` | 문자열 배열 | 자유 키워드 |

`category_source`와 `category_confidence`는 자동 분류 개선 시 무엇이 틀렸는지 추적하기 위한
필수 필드다. 모든 추천 응답은 `rules.md`의 추천 필수 필드(`id`, `name`, 1줄 설명, `path`,
`byeol load <id>`)를 포함한다.

### 1.3 분류 우선순위

같은 입력이면 항상 같은 결과를 낸다(deterministic, offline, 모델 호출 없음).
우선순위는 **전체 순서(total order)**다:

1. **override**: 사용자 `overrides.json`의 명시적 지정
2. **author**: Skill frontmatter의 `metadata.category` (또는 `category`)
3. **path**: 구조화된 루트(categorized layout)의 첫 경로 세그먼트
4. **rule**: 결정론적 자동 분류 규칙
5. **unclassified**

- 사용자가 직접 지정한 `override`가 항상 최우선이다. Skill 작성자(자동 제공자 포함)의
  `metadata.category`는 사용자 override가 없을 때의 기본값이며, 사용자 카탈로그의 분류를
  덮어쓰지 않는다.
- `category_source`/`category_confidence`를 기록한다. `author`/`override`/`path`는 `high`.
- 규칙은 `SKILL.md`를 수정하지 않는다(`rules.md` §2.8).

### 1.4 구조화된 루트 vs flat 루트

flat 루트의 첫 경로 세그먼트는 **Skill ID**이지 카테고리가 아니다.
경로 기반 카테고리는 layout이 `categorized`으로 **명시된** 루트에서만 허용한다.

| layout | 예 | 경로 → category |
|---|---|---|
| `flat` (기본) | `~/.agents/skills/<skill>/SKILL.md` | **금지** (추론하지 않음) |
| `categorized` (설정) | `<configured-root>/<category>/<skill>/SKILL.md` | 첫 세그먼트 |

- v1은 **새 기본 루트를 추가하지 않는다.** 현행 기본 루트(`search.rs:default_roots`)는 모두
  `flat`이다.
- `<configured-root>`는 사용자가 `config.json`의 `roots["<path>"].layout`을 `"categorized"`로
  지정한 경로다. Core는 host 이름을 모른다.
- `categorized` 루트 바로 아래에 스킬이 있는 경우(`root/<skill>/SKILL.md`) 경로
  카테고리는 없다 → 다음 우선순위(`rule`)로 넘어간다.
- 기존 발견 규칙(최대 6단계, 숨김 디렉터리·`node_modules`·심링크 건너뜀)은 유지한다.

### 1.5 자동 분류 규칙

- 입력: `id`, `name`, `description` (기존 인덱스 토큰).
- 출력: `category`, `category_source="rule"`, `category_confidence`.
- 임계값 미만/동률은 `unclassified`로 둔다.
- 규칙 버전을 기록하고 `taxonomy_hash`에 포함한다.
- v1에서는 분류 결과가 **검색 점수에 영향을 주지 않는다**.

### 1.6 Taxonomy와 설정 파일

기존 설정 위치 `~/.config/byeoljari/`(`aliases_path()` — `aliases.json`)와 같은
디렉터리를 쓴다. 런타임 의존성을 늘리지 않기 위해 v1 설정은 **JSON**을 쓴다
(`rules.md` §2.2: 현재 런타임 의존성은 `serde`, `serde_json` 둘뿐). TOML은 파서 의존성
결정(ADR) 없이는 도입하지 않는다.

```text
~/.config/byeoljari/
├── aliases.json      (기존)
├── categories.json   taxonomy + capability 어휘
├── overrides.json    Skill별 사용자 지정
└── config.json       분류 정책·루트 layout
```

**`categories.json`** — taxonomy와 폐쇄 어휘:

```json
{
  "version": 1,
  "capabilities": [
    "accessibility", "analysis", "architecture", "debugging",
    "planning", "refactor", "review", "writing"
  ],
  "categories": [
    {
      "id": "security",
      "title": "Security",
      "description": "Authentication, vulnerability analysis, secrets, security review"
    },
    {
      "id": "development",
      "title": "Development",
      "description": "Frontend, backend, database, testing, debugging"
    },
    {
      "id": "frontend",
      "title": "Frontend",
      "description": "UI, accessibility, browser",
      "parent": "development"
    },
    {
      "id": "backend",
      "title": "Backend",
      "description": "APIs, services, databases",
      "parent": "development"
    },
    {
      "id": "database",
      "title": "Database",
      "description": "Schema, queries, migrations",
      "parent": "development"
    },
    {
      "id": "documentation",
      "title": "Documentation",
      "description": "Docs, guides, references"
    },
    {
      "id": "operations",
      "title": "Operations",
      "description": "Deployment, infrastructure, monitoring"
    },
    {
      "id": "deployment",
      "title": "Deployment",
      "description": "CI/CD, release, rollout",
      "parent": "operations"
    }
  ]
}
```

**`overrides.json`** — Skill 원본 디렉터리를 옮기지 않고 분류를 지정한다:

```json
{
  "jwt-security-review": {
    "category": "security"
  }
}
```

**`config.json`** — 정책과 루트 layout:

```json
{
  "classification": {
    "rules": true,
    "confidence_threshold": "medium"
  },
  "roots": {
    "~/skills-categorized": { "layout": "categorized" }
  }
}
```

- 루트 경로는 절대 경로 또는 `~`로 시작할 수 있다. 상대 경로는 `config.json`이 있는
  디렉터리 기준으로 해석한다(기존 OpenCode config 경로 규칙과 동일한 원칙).
- 없거나 읽을 수 없는 설정은 번들 기본 정책(분류 규칙 on, 임계값 `medium`, taxonomy 미정의 시
  `unclassified`)으로 진행하고 경고 1줄을 남긴다(명령은 성공).
  taxonomy 기본값 번들 제공 여부는 §8의 열린 질문 1이다.
- 환경변수: `BYEOLJARI_CATEGORIES`, `BYEOLJARI_OVERRIDES`, `BYEOLJARI_CONFIG`.

---

## 2. 정체성과 해시

세 해시의 책임과 변경 조건을 분리한다.

| 해시 | 대상 | 변경되는 조건 | 용도 |
|---|---|---|---|
| `catalog_hash` | 가시 Skill의 `id`/`name`/`description` (기존 `byeol-catalog-v1\0` FNV-1a) | Skill 추가·삭제 또는 id/name/description 변경 | 검색·평가 baseline 정체성 |
| `taxonomy_hash` | taxonomy 어휘·정책·규칙 버전과 유효 분류(아래 직렬화) | taxonomy·규칙·override·유효 분류 변경 또는 분류 대상 Skill 추가·삭제 | 탐색 캐시, 분류 리포트 |
| `scoring_hash` | 랭킹에 영향을 주는 설정(가중치, prior, 임계값, 알고리즘 버전) | 랭킹 관련 변경 시 | 평가 비교, A/B |

### 2.1 canonical 직렬화

`catalog_hash`는 `src/catalog.rs:37-50`의 기존 정의(`byeol-catalog-v1\0`, 필드 길이 접두
`u64`, visible Skill을 id로 정렬)를 **그대로** 유지한다. category는 넣지 않는다.

`taxonomy_hash`는 같은 FNV-1a 64와 길이 접두 방식을 따르며 직렬화를 고정한다:

- 도메인 접두: `byeol-taxonomy-v1\0`
- taxonomy 파일의 canonical 내용: categories를 `id`로 정렬하고 각
  `id`/`title`/`description`/`parent`를 길이 접두 필드로, capability 어휘는 정렬된 목록으로.
- 규칙 버전과 분류 정책 임계값(`confidence_threshold`, `rules`).
- Skill별 유효 분류: Skill을 `id`로 정렬해 각
  `id`, `category`, `category_source`, `category_confidence`, `capabilities`(정렬),
  `capabilities_source`를 길이 접두 필드로.
- 인코딩 고정: 선택 필드 `parent`는 부재 시 길이 0의 빈 필드로 인코딩하고,
  `capabilities` 목록은 `u64` LE 개수 뒤에 각 항목을 길이 접두 필드로 인코딩한다.
  `categories.json`의 알 수 없는 키는 해시 대상에서 제외한다.
- 골든 해시 벡터(golden vector) 테스트를 둔다.

### 2.2 보장

- taxonomy/분류 변경은 `catalog_hash`와 `scoring_hash`를 바꾸지 않는다.
  (Skill 추가·삭제는 `catalog_hash`와 `taxonomy_hash`를 함께 바꿀 수 있다 — 각 해시의
  대상이 다를 뿐이다.)
- v1은 랭킹을 변경하지 않으므로 `scoring_hash`는 예약된 필드로 도입한다(동작 영향 없음).
- 랭킹에 category prior 등을 반영하려면 `scoring_hash`를 갱신하고 **별도의 측정·결정**
  (Phase 3 A/B)을 거쳐야 한다.
- 기본 발견 루트 목록을 바꾸지 않으므로 v1에서 `catalog_hash`는 변하지 않는다.

---

## 3. Discovery 모델

### 3.1 질의 표면

검색과 브라우징을 경쟁시키지 않는다. Agent가 상황에 맞는 표면을 고른다.
(`find`/`recommend`/`load`/`status`는 기존 CLI, `list`/`inspect`는 v1에서 추가되는 표면)

| 표면 | 명령 | 반환 |
|---|---|---|
| 검색 | `find` / `recommend` | 후보 메타데이터 + `match`·`score`·`missing`/`needs_clarification`·`judge` |
| 브라우징 | `list` (카테고리), `list <category>` | 카테고리(수) 또는 해당 카테고리의 Skill 메타데이터 |
| 해석 | `inspect <id>` | Skill 메타데이터 상세(본문 제외) |
| 로드 | `load <id>` | 선택한 Skill 본문(+ 참조 파일 경로) |
| 상태 | `status` | 엔진/프로토콜 버전, 집계, 해시, 지원 기능, 루트(집계) |

- `list`는 브라우징 전용 표면이다. 검색어를 몰라도 탐색할 수 있게 한다
  (예: `operations → deployment → deployment-review` 흐름을 `parent`/하위 카테고리로 표현).
- v1의 `categories.json`은 `parent`를 허용한다. 계층 탐색은 상위 카테고리 → 하위
  카테고리 → Skill 순으로 좁혀가되, 한 레벨부터 시작하는 것을 기본으로 한다.
- `status --json`은 집계 필드만 유지한다(현행: `skills`, `definitions`, `hidden`, `visible`,
  `catalog_hash`, `roots`, `duplicates`). 여기에 `taxonomy_hash`, `scoring_hash`,
  `protocol_version`, `features`, `limits`, 루트별 `layout`을 additive로 추가한다.

### 3.2 검색 vs 탐색 라우팅 (계약, 오케스트레이션 아님)

엔진은 자동으로 라우팅하지 않는다. **Agent가 읽는 계약**만 정의한다.

- `recommend` 결과가 명확(강한 후보, 동률 없음) → 해당 `id`를 `load` (0–2개, ADR-0003).
- 다음 신호가 있으면 `list`/브라우징으로 좁히거나 질의를 다듬는다:
  - `missing` 비어 있지 않음 — 카탈로그가 덮지 못한 쿼리 단어. 카탈로그가 비어 있을 때는
    `[]`이며 이는 발견 공백이 아니라 환경(카탈로그 없음) 문제다.
  - `needs_clarification` 비어 있지 않음 — 상위 2개 후보의 상대 점수 차
    `(top1 - top2) / top1 < MIN_SCORE_GAP` (현재 0.05).
  - 또는 강한 후보가 없음.
- 브라우징에서 Skill을 선택해도 본문은 모델이 필요를 판단한 뒤에만 `load`한다.
- 즉 기존 `Recommendation`(`recommended`, `missing`, `needs_clarification`, `judge`, `pool`)의
  신호를 재사용한다. 새로운 랭킹·점수 계산을 추가하지 않는다.

### 3.3 점진적 정보 공개와 출력 예산

- `find`/`recommend`/`list`/`inspect`는 **메타데이터만** 반환한다. 본문은 `load`에서만.
- 큰 목록/본문은 상한(`limits.max_bytes`, 기본 49152)을 두고, 초과 시 truncation 표시 +
  `continuation` 요청을 반환한다(계약과 검증 기준은 §4.3, §4.4).
- `load`는 본문 없이 참조 파일만 읽는 선택자(reference-only)를 지원한다.
- **참조 파일 경로 안전 경계:** 참조 경로는 해당 Skill 디렉터리 안으로 정규화(canonicalize)
  한 상대 경로만 허용한다. 절대 경로, `..`로 디렉터리를 벗어나는 경로, 심링크 탈출은
  거부한다(기존 발견의 "심링크를 따라가지 않는다" 원칙과 동일). 출력에는 Skill 기준 상대
  경로만 담고, 참조 읽기에도 같은 출력 예산·truncation 계약을 적용한다.

### 3.4 기존 query label 문법 호환 (v5 보존)

현재 `<label>: <query>` 접두어(예: `security: jwt review`)는 `CAPABILITY_LABELS`
(`src/search.rs:215-233`)의 0.6 소프트 사전확률로 동작한다
(`split_label` `src/search.rs:235`, `build_query` `src/search.rs:309`, 가중치 루프
`src/search.rs:346-356`).

**v1은 이 문법과 동작을 그대로 유지한다.** 도메인/행동 어휘 분리는 *메타데이터 질의*
(category/capabilities)용이며, 기존 접두어 해석은 아래 17개 항목을 동결된
`LEGACY_LABEL_ALIASES` 표로 그대로 유지한다(확장 문자열과 0.6 가중치 포함).

| label | expansion (현행 그대로) |
|---|---|
| `debugging` | `debugging bug error crash` |
| `security` | `security audit vulnerability` |
| `accessibility` | `accessibility a11y` |
| `design` | `design ui` |
| `animation` | `animation motion` |
| `documents` | `docs documentation document` |
| `research` | `research literature` |
| `marketing` | `marketing growth` |
| `science` | `science scientific` |
| `browser` | `browser automation` |
| `planning` | `planning plan` |
| `refactor` | `refactor simplify` |
| `review` | `review` |
| `performance` | `performance optimization` |
| `data` | `data analysis` |
| `architecture` | `architecture codebase` |
| `skill` | `skill skills` |

- **하드 보장:** v1은 메타데이터와 탐색 표면만 추가하며, 기존 `find`/`recommend`의
  `build_query`·스코어링·랭킹 출력은 변하지 않는다.
- **회귀 테스트:** 17개 label 각각에 대해 `QueryPlan` 가중치와 상위 랭킹이 이전과 동일함을
  골든 테스트로 고정하고, 기존 평가 세트(`dev-en`, `val-en`, `heldout-en-30`, `fresh3-en`,
  `real-en-40`)의 결과가 변하지 않는지 확인한다.
- 분류 결과를 점수에 반영하는 것은 Phase 3 이후의 별도 결정이다(§6.5).

---

## 4. Universal Protocol v1 (계약)

Agent-independent JSON 계약. CLI가 참조 구현이다. Protocol envelope는 어댑터 계약이며,
CLI 참조 구현은 기존 JSON 필드를 유지하고 protocol 필드를 additive로 얹는다.

### 4.1 공통 envelope

```json
{ "method": "skill.find", "params": { "query": "review jwt", "limit": 5 }, "version": 1 }
```

```json
{
  "ok": true,
  "engine_version": "0.7.1",
  "protocol_version": 1,
  "catalog_hash": "0123456789abcdef",
  "taxonomy_hash": "fedcba9876543210",
  "scoring_hash": "reserved-v1"
}
```

- 메서드별 응답은 이 공통 필드에 결과 필드를 더한다(§4.2).
- 실패: `{"ok": false, "error": {"code": "...", "message": "..."}}`.
  코드 예: `invalid_query`, `non_english`, `not_found`, `unsupported_method`,
  `version_mismatch`.
- 버전 규칙: `protocol_version` 정수. 필드 추가는 additive(하위 호환), 파괴적 변경은
  major 증가. 알 수 없는 요청/응답 필드는 무시한다.

### 4.2 메서드별 스키마

`SkillSummary` = `{id, name, description, path, load, category, category_source,
category_confidence, capabilities, capabilities_source, tags?}`.
`load`는 `"byeol load <id>"` 문자열이다.

| method | params | 결과 필드 |
|---|---|---|
| `skill.find` | `{query, limit?}` | `results: SkillSummary[]` |
| `skill.recommend` | `{query, limit?, judge?: boolean}` | `recommended: (SkillSummary & {match, score})[]`, `missing: string[]`, `needs_clarification: string[]`, `judge?` |
| `skill.browse` | `{}` 또는 `{category}` | `{}`: `categories: [{id, title, description, parent?, count}]`; `{category}`: `skills: SkillSummary[]` |
| `skill.inspect` | `{id}` | `skill: SkillSummary` (본문 없음) |
| `skill.load` | `{id, reference?, max_bytes?}` | `id`, `base_dir`, `files: [{path}]`, `body?` 또는 `reference: {path, content}`, `truncated?`, `continuation?` |
| `skill.status` | `{}` | 기존 `status --json` 집계 필드 + `features`, `limits`, 루트별 `layout`, 해시, 버전 |

- `skill.recommend`는 기존 `to_json`(`src/recommend.rs:180-202`)의 `recommended`
  (`id`, `match`, `score`), `missing`, `needs_clarification`, `judge` 필드를 유지하고,
  `rules.md`가 요구하는 추천 필수 필드(`name`, 1줄 설명, `path`, `byeol load <id>`)와
  category 메타데이터를 additive로 더한다. `judge: true`인데 설정된 실행 가능 judge가
  없으면 `judge`에 `{applied: false, error: "..."}`를 담고 BM25 순서를 유지한다.
- CLI 참조 구현 매핑: `skill.find` → `find`, `skill.recommend` → `recommend`,
  `skill.browse` → `list`, `skill.inspect` → `inspect`, `skill.load` → `load`,
  `skill.status` → `status`. `list`/`inspect`는 v1에서 추가되는 표면이다.
- `skill.status`의 `features`: `categories`, `capabilities`, `judge`, `continuation`.
  `judge`는 **설정된 judge 명령이 있고 실행 가능할 때만** `true`다(내장 judge 없음).
- `features` 예시는 `skill.status` 응답 예시와 함께 §4.2 하단 참고.

```json
{
  "ok": true,
  "engine_version": "0.7.1",
  "protocol_version": 1,
  "catalog_hash": "0123456789abcdef",
  "taxonomy_hash": "fedcba9876543210",
  "scoring_hash": "reserved-v1",
  "skills": 3136,
  "definitions": 3140,
  "hidden": 47,
  "visible": 3089,
  "features": { "categories": true, "capabilities": true, "judge": false, "continuation": true },
  "limits": { "max_bytes": 49152 },
  "roots": [
    { "path": "~/.agents/skills", "layout": "flat", "skills": 3136 }
  ],
  "duplicates": []
}
```

(위 숫자는 예시이며 측정 리포트에는 측정 시점과 카탈로그 수를 병기한다 — `rules.md` §3.6.)

### 4.3 Truncation과 continuation

- 출력이 `limits.max_bytes`를 넘으면 응답은 `truncated: true`와 `continuation`을 포함한다.
- 요청은 `continuation`을 그대로 되돌려 보내 다음 구간을 받는다.
- `continuation`은 불투명(opaque) 값으로 취급하고, 클라이언트가 해석하지 않는다.
- UTF-8 문자 경계를 쪼개지 않는다.

### 4.4 검증 기준 (acceptance criteria)

이 절은 구현 전에 합의하는 계약 검증 기준이며, Phase 2/4 exit criteria에 포함한다.

1. **Capability negotiation**: `skill.status.features`가 실제 가용성과 일치한다
   (`judge`는 설정·실행 가능할 때만 `true`). 지원하지 않는 메서드는
   `unsupported_method` 에러를 낸다.
2. **Versioning**: 호환되지 않는 `version`은 `version_mismatch` 에러를 낸다. 알 수 없는
   필드는 요청/응답 모두 무시한다.
3. **Truncation/continuation**: `max_bytes` 초과 출력은 `truncated: true` + 불투명
   `continuation`을 반환한다. 되돌려 보내면 중복·누락 없는 다음 구간을 반환하고, 모든
   구간을 이어 붙이면 전체 출력과 바이트 단위로 일치한다. 변조/만료/불일치 `continuation`은
   명시적 에러를 낸다. UTF-8 문자는 쪼개지지 않는다.
4. **Error envelope**: 잘못된 쿼리·비영어 쿼리·없는 id·알 수 없는 메서드가 §4.1의 에러
   코드로 돌아온다.
5. **Status/hash**: `skill.status`에 `protocol_version`, `catalog_hash`, `taxonomy_hash`,
   `scoring_hash`, 루트별 `layout`이 포함된다.
6. **Preflight fail-closed**: 어댑터 preflight의 각 단계 실패 시 기본 카탈로그를 유지하고
   경고를 낸다(어댑터 conformance 테스트는 저장소 밖에서 수행).

---

## 5. Host Adapter 계약 (edge)

어댑터는 `rules.md` §2.1에 따라 이 저장소 밖에 둔다. 이 절은 어댑터가 지켜야 할 계약만
정의한다.

### 5.1 어댑터의 책임 (이것만)

1. Agent가 byeoljari를 호출하는 방법을 제공한다.
2. 결과를 Agent에 전달한다(툴 결과/주입 텍스트/instructions).
3. 선택한 Skill 본문을 Agent 컨텍스트에 넣는다.
4. Agent의 기존 Skill 자동 로딩과 충돌하지 않게 한다.

검색 알고리즘, 카테고리 정책, 랭킹 로직을 어댑터에 두지 않는다.

### 5.2 통합 모드 (공통 정책 매트릭스)

| 모드 | 설명 | `rules.md` Level 매핑 |
|---|---|---|
| `replace` | host의 기본 Skill 카탈로그를 숨기고 byeoljari surface로 대체 | Level A(hook 주입) 또는 Level B(tool/MCP 호출) |
| `parallel` | host 기본 로딩 유지 + byeoljari 병행 | Level A 또는 Level B + native 유지 |
| `instructions-only` | hook 없이 CLI 사용 지침만 제공 | Level C(CLI 보조) |

- `replace`/`parallel`은 §5.3 preflight를 통과한 **얇은 어댑터**다. 이는 `rules.md` §2.1의
  "호스트 연결은 CLI를 호출하는 얇은 연결" 원칙을 유지한다: `instructions-only`는 한 줄
  지시문이고, `replace`/`parallel`은 preflight·fallback만 담당하는 최소 어댑터다.
- 어댑터는 자신이 지원하는 모드를 선언한다.

### 5.3 Preflight와 Fallback (필수)

host의 기본 카탈로그를 숨기기 **전에** 순서대로 확인한다:

1. `byeol` 바이너리 존재·실행 가능
2. 버전 호환(`protocol_version`, 최소 `engine_version`)
3. `skill.status` 성공 및 필요한 메서드/기능 존재
4. 어댑터 도구 등록 성공

모두 통과한 경우에만 기본 카탈로그를 숨긴다. 하나라도 실패하면:

- host의 기본 Skill 로딩을 유지(또는 복구)하고 경고를 남긴다.
- byeoljari 때문에 세션이 Skill 없이 남는 상태를 만들지 않는다.

runtime 실패도 같은 원칙을 적용한다(native 로딩으로 복구).

---

## 6. 평가 기준

**1차 목표는 Agent의 실제 작업 효용이다.** 카테고리 분류 정확도는 수단이지 목표가 아니다.

### 6.1 회귀(필수, v1)

- 기존 평가 세트(`dev-en`, `val-en`, `heldout-en-30`, `fresh3-en`, `real-en-40`)에서
  검색 품질이 변하지 않는다(v5 보존). `catalog_hash` 불변.
- JSON 필드 추가는 additive로 기존 소비자를 깨지 않는다(`rules.md` §2.5).

### 6.2 분류 품질

- 로컬 카탈로그 전체 기준 `unclassified` 비율, 카테고리 분포, rule 신뢰도 분포.
  수치는 측정 시점과 카탈로그 수를 함께 기록한다(`rules.md` §3.6).
- 별도 라벨 표본에서 자동 분류 정확도(hygiene: 평가 쿼리 세트를 튜닝에 쓰지 않는다).

### 6.3 발견 품질

- 기존 세트에서 p@1/recall@5 회귀 없음.
- 브라우징 성공률: 직접 검색어를 모르는 고정 작업 세트에서 `list`/브라우징으로
  올바른 Skill을 찾는 비율.
- `needs_clarification`/`missing` 신호가 실제로 도움이 되는지(탐색 전환 후 성공률).

### 6.4 Agent 작업 효용 (최종 기준)

- 고정 작업 세트로 (a) host native 전체 카탈로그, (b) byeoljari find/load,
  (c) byeoljari browse+find를 비교한다.
- 측정: 작업 성공률, 토큰(시스템 프롬프트 + 툴 출력 + 로드 본문), 지연, 추천→로드율.
- **Fallback 검증:** byeoljari가 없거나 실패할 때 native 경로로 작업이 완료된다.

### 6.5 랭킹 변경 gate

category prior 등 랭킹 변경은 Phase 3의 A/B 평가와 `scoring_hash` 분리 이후에만 결정한다.
평가 결과 없이 카테고리를 점수에 반영하지 않는다.

---

## 7. 구현 단계 (개요)

상세 작업·일정은 별도 `docs/plans/` 문서로 둔다. 이 문서의 단계는 계약과 exit criteria만
정의한다.

| Phase | 내용 | Exit criteria |
|---|---|---|
| 1 — Category Data Model | `category`/`capabilities`/`tags`, source·confidence, flat/categorized 루트(설정 기반), taxonomy·override, taxonomy_hash | 우선순위·layout·해시·canonical 직렬화 단위 테스트(골든 벡터 포함) 통과, `catalog_hash` 변화 없음 |
| 2 — Discovery CLI | `list`, `list <category>`, `inspect`, `find`/`recommend`의 category 필드, JSON, 탐색 테스트 | 하위 호환 테스트 통과, `LEGACY_LABEL_ALIASES` 골든 테스트·v5 회귀 없음, §4.4 계약 테스트(1–5) |
| 3 — Discovery Quality | 로컬 카탈로그 전체 분류 분석, unclassified 비율, 분류 정확도 평가, 필요 시 category prior A/B | 측정 리포트, 랭킹 변경은 별도 결정 |
| 4 — Host Adapter | 저장소 밖 어댑터, preflight + fallback, 실제 작업 효용 비교 | fallback 검증(§4.4-6), 작업 효용 측정 |
| 5 — Universal Host Integration | 다양한 host 어댑터가 동일 Protocol/Core 사용 (구체 대상은 별도 결정) | 어댑터 간 동일 입력 → 동일 응답 계약 테스트 |

Phase 4/5의 host 어댑터는 저장소 밖이며, 어떤 host를 먼저 지원할지는 별도 결정이다.
[Universal Skill Engine](universal-skill-engine.md)의 현재 약속(OpenCode 외는 미래 대상)을
바꾸지 않는다.

---

## 8. 호환성·위험·열린 질문

### 호환성

- v5 검색 동작 보존(§3.4), JSON additive(`rules.md` §2.5), `catalog_hash` 불변.
- Skill 원본 디렉터리·파일 미변경(`rules.md` §2.8).
- host 어댑터는 저장소 밖(`rules.md` §2.1). 이 문서는 어댑터 계약만 정의한다.
- v1 설정은 JSON(`serde_json`만 사용), 새 기본 루트 없음.
- 북극성 manifest와의 차이는 §1.1에 명시.

### 위험

- 자동 분류 오분류가 사용자 탐색 경험을 해칠 수 있다 → source/confidence 기록,
  override로 정정, `unclassified` 허용.
- 카테고리 계층이 과도하게 깊어지면 브라우징 비용이 커진다 → 대표 카테고리 중심,
  필요 시 `parent`로 점진 확장.
- host 카탈로그 숨김은 사용자 세션을 Skill 없이 만들 수 있다 → preflight + fallback 필수.
- 참조 파일 읽기는 경로 탈출 위험이 있다 → §3.3 경로 안전 경계 필수.

### 열린 질문

1. 기본 taxonomy(카테고리)를 번들로 제공할지, 사용자가 `categories.json`으로만 정의할지?
2. 자동 분류 규칙의 임계값과 `unclassified` 기준은 무엇인가?
3. 폐쇄 capability 어휘를 누가 확장·소유하는가(릴리스 절차)?
4. 각 host의 통합 모드 선택 기준은 무엇인가?
