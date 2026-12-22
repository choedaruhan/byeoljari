---
title: Universal Skill Engine
type: design
status: draft
updated: 2026-12-22
---

# Universal Skill Engine (USE) — 설계 비전

> **Status: Proposed (북극성).** 구현 명세가 아니다. 현재 구현은 [`../architecture/overview.md`](../architecture/overview.md), 지금 할 일은 [`../plans/m0-invisible-router/README.md`](../plans/m0-invisible-router/README.md)를 본다.

## 1. 한 줄 정의

**어떤 AI Agent를 사용하든, 사용자가 어떤 작업을 요청하든, 필요한 능력을 로컬에서 먼저 찾아 연결하는 Agent-independent capability infrastructure.**

사용자는 Skill, MCP, Plugin, Tool의 존재를 몰라도 된다. 단, 원격/미검증 능력의 설치·실행·권한 확대는 사용자 통제 아래에 둔다.

## 2. 목표 / 비목표

### 목표

- Agent 독립적인 **Capability Catalog + Recommendation Engine**
- 로컬 우선, 원격은 백그라운드 동기화
- 관련 있을 때만 주입하는 **relevance gate**
- 출처/신뢰/권한을 분리한 **trust boundary**
- 새로운 Agent/Capability 형식을 adapter/provider로 확장

### 비목표 (지금)

- 모든 Skill을 미리 수집
- 작업 중 원격 Skill 자동 설치/실행
- 자체 실행 런타임/Execution Planner
- 중앙 Registry 서버
- 다중 Skill 자율 조합
- 자체 LLM 학습

## 3. 핵심 원칙

1. **Agent Independence** — Core는 Agent 설정에 의존하지 않는다.
2. **Capability Abstraction** — 공통 catalog, 분리된 실행 모델.
3. **Progressive Integration** — Agent가 지원하는 가장 강한 통합 방식을 쓰되, 지원 수준을 정직하게 표시한다.
4. **Lazy Loading** — 필요한 메타데이터만 먼저, 본문은 load 시점에.
5. **Hybrid Discovery** — 로컬 우선, 원격은 sync-time.
6. **Secure by Default** — 발견/신뢰/설치/실행을 분리.
7. **Invisible UX, Explicit Trust** — 일상 작업은 자동, 위험한 결정은 승인.
8. **Recommend, Don't Orchestrate** — 엔진은 선택을 돕고, 실행 계획은 Agent가 한다.

## 4. 계층

```
Integration Layer     Agent Adapter, Detector, Request Interceptor,
                      Context Extractor, Capability Injector

Intelligence Layer    Task Analyzer, Context Analyzer, Retriever,
                      Ranking, Recommendation

Discovery Layer       Local Registry, Remote Sync, Normalizer,
                      Index, Provenance/Version

Runtime & Security    Resolver, Injector, Permission, Trust,
                      Audit, Sandbox (later)
```

### 처리 흐름 (수정안)

```
User prompt
  → Agent Adapter (hook가 있으면 capture)
  → Task Analyzer (rule-first; LLM optional)
  → Local Catalog Search
  → Relevance Gate
  → Top 1–3 recommendation (metadata only)
  → Agent Adapter inject
  → Agent decides load/execute
  → Feedback log
```

**Remote Discovery는 이 흐름에 없다.** 별도 background sync가 Local Catalog를 갱신한다.

## 5. Capability Model — Kind vs Transport

현재 흔한 혼동은 MCP/Plugin/Extension을 Capability 종류로 보는 것이다. 이들은 **전달/통합 방식**이다.

| 구분 | 값 | 의미 |
|---|---|---|
| **Kind** | `skill` | 지침/지식 (instruction injection) |
| | `tool` | 호출 가능한 기능 (tool invocation) |
| | `workflow` | 여러 기능의 절차 (agent planning hint) |
| | `knowledge` | 참고 자료 (context retrieval) |
| **Transport** | `local` | 로컬 디렉터리 |
| | `git` | Git 저장소 |
| | `mcp` | MCP 서버 |
| | `http` | HTTP API |
| | `plugin` | 호스트 플러그인 패키지 |

최소 manifest:

```json
{
  "id": "security-audit",
  "name": "Security Audit",
  "kind": "skill",
  "transport": "local",
  "description": "Audit codebases and APIs for vulnerabilities",
  "source": { "type": "local", "path": "/Users/me/.agents/skills/security-audit" },
  "capabilities": ["security", "audit", "vulnerability"],
  "trust": "trusted",
  "version": "1.0.0"
}
```

`kind`/`transport`는 M0에서 `skill`/`local`만 채운다. 나머지는 M6.

> v1([Discovery Architecture v1](./discovery-architecture.md))은 도메인 영역을 `category`로,
> Skill이 수행하는 행동을 폐쇄 `capabilities` 어휘로 분리한다. 위 manifest의 `capabilities`
> 예시는 북극성 수준의 자유 형식이며, v1 manifest 매핑은 구현 단계에서 정의한다.

## 6. Agent Support Matrix

| Agent | 통합 방식 | 자동화 | 비고 |
|---|---|---|---|
| OpenCode V2 | `session.hook("prompt")` + `instructions.entry` | High | JS shim 필요 |
| Claude Code | `UserPromptSubmit` hook | High | shell |
| Codex/Cursor/Pi | hook 지원 여부 확인 | Medium/Limited | 없으면 MCP/CLI |
| 기타 | `byeol hook` stdin/stdout | Adapter별 | 공통 계약 |

**감지 ≠ 가로채기.** Agent가 설치되어 있다는 사실만으로 자동 주입이 불가능하다. Hook/미들웨어/wrapper가 없으면 "명시적 도구 모드"로 degrade한다.

**M0 implements OpenCode only.** The other rows are future adapter targets, not current commitments.

## 7. Discovery

- **Local-first**: `.agents/skills` + 기존 catalog.
- **Remote sync**: GitHub/skills.sh/Git provider가 백그라운드에서 메타데이터를 가져온다.
- **Task-time**: 로컬 catalog만 검색. 네트워크 없음.
- **Install**: 별도 명령 + 사용자 승인. 작업 중 자동 설치 금지.
- **Cache**: 검색 결과 short TTL, metadata medium TTL, 원본 checksum 기반.

## 8. Ranking

초기:

```
score = relevance + compatibility + provenance
```

- **Relevance**: 기존 lexical + capability label + coverage.
- **Compatibility**: Agent/OS/언어/프레임워크.
- **Provenance**: 공식/검증/미검증, 최근성.
- **Quality/Reliability/Feedback**: 데이터가 쌓인 뒤. 지금 15% 가중치를 주지 않는다.

Hard filter가 score보다 먼저다. **보안 정책 위반은 점수로 상쇄하지 않는다.**

## 9. Execution

- 엔진은 **추천**한다. 실행 계획/순서/런타임은 Agent가 소유한다.
- 다중 Skill은 "조합 힌트"까지만. 의존성/충돌 메타데이터가 없으면 조합하지 않는다.
- 자동 로드(엔진이 `load` 결정)는 M4 이후, 성공/실패 라벨이 쌓인 뒤.

## 10. Security

- **Trust level**: `trusted` / `reviewed` / `unverified` / `blocked`.
- **Permission**: filesystem/network/shell 최소 권한, 기본 deny.
- **Approval**: 새 코드 실행, 비밀 접근, 외부 전송.
- **Injection surface**: Skill description은 데이터. 본문/스크립트는 주입하지 않는다.
- **Scanner**: 보조. 프롬프트 인젝션 완전 탐지 가정 금지.
- **Sandbox**: 호스트 Agent의 권한 시스템 우선. 자체 sandbox는 후순위.

## 11. 기술 스택 (Rust-first)

| 영역 | 선택 |
|---|---|
| Core search/rank/CLI | **Rust (기존 `byeol`)** |
| Hook/gate | Rust |
| OpenCode adapter | JS shim (<100줄) |
| Other host adapters | shell/JS as required |
| Catalog | JSON/JSONL → SQLite FTS5 |
| Vector | lexical 한계 확인 후 |
| Daemon/API | 두 번째 소비자가 생길 때 |
| Dashboard | M4 이후 |

TypeScript monorepo로 전체를 재작성하지 않는다. 기존 Rust 자산과 eval을 유지한다.

## 12. 로드맵과의 관계

| 단계 | USE 요소 |
|---|---|
| M0 | Local invisible router, relevance gate |
| M1 | Local catalog + provenance |
| M2 | Background remote sync |
| M3 | Adapter framework + MCP fallback |
| M4 | Composition + learning |
| M5 | Trust & safety |
| M6 | Capability 확장 (kind/transport) |

상세: [`Roadmap`](../project/roadmap.md)

## 13. 열린 질문

1. OpenCode 외 Agent에서 hook 지원 범위는 어디까지인가?
2. 원격 catalog의 최소 신뢰 신호는 무엇인가(공식 org, audit, checksum, stars)?
3. Skill 간 의존성/충돌을 어떤 메타데이터로 표현할 것인가?
4. 성공/실패 라벨을 사용자 개입 없이 어떻게 얻을 것인가?
5. 개인정보/프롬프트 로그의 기본 정책은 무엇인가?
