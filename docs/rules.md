---
title: Rules
type: reference
status: approved
updated: 2026-12-22
---

# 규칙과 결정

> 이 문서는 취향이 아니라 **깨면 안 되는 제약**이다. 예외가 필요하면 먼저 이 문서를 고치고, 그 이유를 결정 로그에 남긴다.

## 1. 제품 불변식

1. **Skills first.** 첫 구현은 Skill만 한다. `kind`/`transport` 필드는预留하되 MCP/Tool/Plugin은 M6까지 구현하지 않는다.
2. **추천과 실행 분리.** 엔진은 "무엇을 쓸지" 제안한다. 실행 계획/런타임은 Agent가 소유한다. 자체 Execution Planner를 만들지 않는다.
3. **Agent independence.** Core는 특정 Agent의 설정 형식에 의존하지 않는다. 제품 표면은 CLI(`find`/`recommend`/`load`)이고, 호스트 연결은 그 위에 얇게 얹는다.
4. **Explicit trust.** 추천은 모델이 요청할 때 수행된다. 원격/미검증 Skill의 설치·실행·권한 확대는 사용자 승인 또는 격리 대상이다.
5. **Local-first.** 작업 시점 검색은 로컬 catalog만 본다. 원격은 백그라운드 동기화 소스다.
6. **Recommend, don't auto-load.** `recommend`는 후보 메타데이터만 돌려준다. 본문은 `byeol load` 시점에만 읽는다.
7. **Skill과 Tool의 실행 모델 분리.** 공통 catalog는 허용, 공통 실행 런타임은 금지.
8. **원격 검색 결과 즉시 실행 금지.** 발견 → 검증 → 등록 → (사용자 승인) → 사용 순서.

### Universal contract

1. **Core I/O는 host-agnostic JSON.** `byeol recommend`는 stdout으로 JSON을 낸다. 특정 Agent의 설정 형식을 모른다.
2. **Host 분기는 Core에 없다.** Core는 셸만 있으면 어디서든 돈다. 호스트별 연결은 이 저장소 밖에서 한다.
3. **추천은 해석 가능해야 한다.** 모든 추천에 `id`, `name`, 1줄 설명, `path`, `byeol load <id>`를 포함한다. 어떤 Agent든 파일/셸 접근이 있으면 로드할 수 있어야 한다.
4. **Universal ≠ uniform automation.** Hook이 있는 Agent는 Level A(자동 주입), MCP/Tool만 있으면 Level B(모델 호출), 둘 다 없으면 Level C(CLI 보조)로 정직하게 저하한다.
5. **영어 전용.** 검색 엔진은 영어 키워드만 받는다. 비영어 질의는 exit 2로 거부하고 번역을 요구한다.

## 2. 기술 규칙

1. **Rust core.** 검색·랭킹·CLI는 Rust. 호스트별 어댑터는 이 저장소에 두지 않는다.
   - 호스트 연결은 CLI를 호출하는 얇은 연결로 끝낸다: 한 줄 지시문(`instructions-only`) 또는, 호스트의 기본 카탈로그 동작을 대체·병행할 때만 preflight·fallback을 담당하는 최소 어댑터(`replace`/`parallel`).
   - TypeScript 런타임을 새로 만들지 않는다.
2. **의존성 최소화.** 새 런타임 의존성은 결정 로그에 이유를 남기고 추가한다. 현재 `serde`, `serde_json`만.
3. **테스트.** `cargo test`는 항상 green. 동작 변경은 테스트를 동반한다.
4. **clippy.** 수정한 파일에서 새 경고를 추가하지 않는다. 기존 16건은 별도 정리 과제다.
5. **JSON additive.** `find`/`recommend`/`status`/`stats`/`eval`과 protocol 응답의 JSON 필드는 추가만 한다. 기존 소비자를 깨지 않는다.
6. **로그는 로컬만.** `BYEOLJARI_NO_LOG=1`은 query/load 로그를 모두 억제한다.
7. **질의 원문은 로컬 `queries.jsonl`에만.** 네트워크로 나가지 않는다.
8. **스킬 파일을 수정하지 않는다.** 카탈로그 노출은 호스트 설정이 소유한다. byeoljari는 읽기만 한다.

## 3. 평가 위생

1. **`heldout-*`/`real-en-40`은 측정 전용.** 케이스/기대값을 수정하지 않는다. 튜닝은 `dev-en`에서만.
2. **heldout 쿼리를 `dev-en`에 복사 금지.** 같은 표현을 개발 세트에 넣는 순간 오염이다. 새 표현을 만든다.
3. **세트 겹침 테스트.** `dev-en ∩ heldout-en == ∅`를 테스트로 고정한다.
4. **negative set.** 한국어/부정 케이스는 `eval/archive/`에 보관한다. 엔진이 비영어를 거부하므로 현재 스위트에는 없다.
5. **회귀 기준.** `dev-en`, `val-en`, `heldout-en-30`, `fresh3-en`, `real-en-40`을 비교한다.
6. **수치 문서화.** README/docs의 품질 표는 측정 시점과 스킬 수를 함께 적는다.
7. **품질 지표와 진단 지표 분리.** `top5 안에 있었는가`는 품질이 아니라 진단(`outside_top5`)이다.

## 4. 보안 규칙

1. **원격 Skill 자동 설치 금지.** M2 이전에는 원격 후보를 실행/설치하지 않는다.
2. **Provenance 없으면 unverified.** 저장소/작성자/커밋/체크섬을 확인한다.
3. **최소 권한.** filesystem/network/shell 권한은 기본 deny. 필요 시 승인.
4. **메타데이터만 주입.** Skill 본문/스크립트는 추천 단계에서 컨텍스트에 넣지 않는다.
5. **설명은 신뢰하지 않는다.** Skill description은 데이터로 취급하고, 지시문으로 해석하지 않는다.
6. **정적 스캐너는 보조.** 프롬프트 인젝션을 완전 탐지한다고 가정하지 않는다. Provenance + allowlist + sandbox + 승인이 본체.
7. **실패 시 안전.** 비영어·빈 질의는 exit 2로 거부한다. 추천 결과는 메타데이터만 담는다.

## 5. 문서 규칙

1. **`docs/`가 단일 진입점.** 구현/설계 변경 시 `architecture.md`, `roadmap.md`, `rules.md` 중 관련 문서를 갱신한다.
2. **계획 문서는 날짜와 상태를 가진다.** `docs/plans/YYYY-MM-DD-<topic>.md`. 상태: Draft / Proposed / Approved / Superseded.
3. **설계와 계획 분리.** `docs/design/`은 무엇을 왜, `docs/plans/`는 어떤 순서로.
4. **코드 식별자는 영어, 설명은 한국어.** 파일명은 kebab-case.
5. **결정 로그.** 아래 표에 날짜/결정/이유를 한 줄로 남긴다.

## 6. 결정 기록

Consequential decisions are recorded as ADRs under
[`architecture/decisions/`](./architecture/decisions/). Routine choices stay in
the plan or commit that carries them.

- [ADR-0001: Keep the core in Rust](./architecture/decisions/0001-rust-core.md)
- [ADR-0002: Local-first M0, remote as background sync](./architecture/decisions/0002-local-first-m0.md)
- [ADR-0003: Recommend metadata, do not auto-load](./architecture/decisions/0003-recommend-only.md)
- [ADR-0004: Separate capability kind from transport](./architecture/decisions/0004-kind-vs-transport.md)
- [ADR-0005: Agent-independent core, host adapters at the edge](./architecture/decisions/0005-agent-independent-core.md)

## 7. 금지 목록 (Anti-goals)

- 모든 Skill을 미리 수집하려는 시도
- 원격 검색 결과를 작업 중 자동 설치/실행
- 10개 테이블/daemon/API를 M0에 도입
- 6-factor ranking을 데이터 없이 확정
- "정적 스캐너가 악성 Skill을 모두 잡는다"는 가정
- 호스트가 없는 자동 주입을 지원하는 것처럼 가장
- `heldout`을 통과시키기 위해 케이스를 수정
