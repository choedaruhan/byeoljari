---
title: "ADR-0005: Agent-independent core, host adapters at the edge"
type: adr
status: proposed
---

# ADR-0005: Agent-independent core, host adapters at the edge

- Date: 2026-12-22
- Status: proposed

## Context

The Universal Skill Engine needs hierarchical discovery and progressive
information disclosure. Host-specific tools (for example Pi's
`@howaboua/pi-better-skills-tool`) show three generally valuable ideas:

1. Hierarchical discovery when the exact query terms are unknown.
2. Progressive disclosure: never expose the whole catalog or a full skill body
   at once.
3. Replacing a host's default skill loading at the edge.

It is tempting to implement these as host-specific features in the core. Doing
so would violate the product invariant of agent independence and turn one host's
integration model into a de facto engine contract.

## Decision Drivers

- Universal Skill Engine principles: agent independence, invisible UX, explicit
  trust, recommend-but-don't-auto-load.
- Hosts expose different surfaces: a system-prompt catalog, a skill tool, slash
  commands, MCP, or only a shell.
- `rules.md` keeps host-specific adapters outside this repository.
- An agent session must keep working when byeoljari is absent, broken, or out of
  date.
- The existing v5 search quality baseline must not be coupled to taxonomy or
  host integration.
- Discovery improvements made for one host should benefit every host.

## Options Considered

### Option A: Put host-specific features in the core

Benefits: fastest path for a single host.
Costs: host config formats and host branches leak into the core; other hosts
diverge or regress; the universal contract is lost.

### Option B: Agent-independent core, versioned protocol, and edge adapters

Benefits: one engine and one contract for every host; adapters are replaceable;
host-specific behavior stays at the edge; a broken engine cannot break a host.
Costs: adapters need explicit preflight and fallback; the first integration is
slower.

### Option C: One engine variant per host

Benefits: tailored behavior for each host.
Costs: multiple sources of truth, inconsistent discovery results, duplicated
maintenance.

## Decision

Adopt the following Universal Principle:

1. Do not put features exclusive to one agent in the core.
2. Every agent uses the same search, classification, discovery, and load engine.
3. Agent-specific differences live only in adapters.
4. The common protocol is agent-independent.
5. A feature found in one host is checked for a host-neutral abstraction before
   any core adoption.
6. A capability a host cannot support is degraded or omitted without degrading
   other hosts' behavior.

Operational rules:

- **Core is host-agnostic.** No host names, host configuration formats, or
  host branches in the core. Host adapters live outside this repository, per
  `rules.md` §2.1.
- **Versioned universal protocol.** The protocol exposes agent-independent
  operations (`skill.find`, `skill.recommend`, `skill.browse`, `skill.inspect`,
  `skill.load`, `skill.status`) with a versioned request/response contract. The
  CLI is the reference implementation of that contract.
- **Capability negotiation.** `skill.status` reports supported operations,
  optional features (categories, capabilities, judge, continuation), protocol
  version, and limits.
- **Preflight before suppression.** An adapter must verify binary presence,
  compatible version, a successful `skill.status`, and tool registration before
  hiding or disabling a host's native skill catalog. On any failure it keeps
  the native skill loading and emits a warning.
- **Shared integration modes.** `replace` (suppress the native catalog),
  `parallel` (native plus byeoljari), and `instructions-only` (no hook; an
  instruction tells the model to run the CLI) are a shared policy matrix, not
  per-host inventions. They map to the Level A/B/C degradation in `rules.md`:
  `replace`/`parallel` use Level A or B and are thin adapters carrying only
  preflight and fallback; `instructions-only` is Level C and stays a one-line
  CLI instruction. This keeps the `rules.md` §2.1 intent: adapters stay thin
  and outside this repository.
- **Discovery recommends; it does not orchestrate.** Browsing is another query
  surface, not an automatic planner. ADR-0003 still applies: metadata only at
  recommendation time, the body only on load, and the model decides.
- **Metadata-only coherence.** Category and capabilities are skill metadata.
  They are not `kind` or `transport` values under ADR-0004.
- **No ranking change by default.** Classification and browsing do not alter
  search ranking in v1. A ranking change requires a separate measured decision.

## Consequences

### Positive

- One engine and one evaluation baseline serve every host.
- Host adapters stay small and replaceable.
- An absent or broken engine never leaves a session without skills: the adapter
  falls back to the host's native loading.
- A discovery improvement in one host generalizes to all hosts.

### Negative / Trade-offs

- Adapters need explicit preflight and fallback tests.
- Hosts without a hook can only use `instructions-only` mode.
- Protocol versioning adds contract maintenance.

### Risks and Follow-up

- Review every new protocol field for host-neutrality; reject host names and
  host config formats in the core.
- Keep adapter code and host packaging outside this repository unless
  `rules.md` changes.
- Test that identical requests produce identical responses across adapters
  (adapter conformance tests live outside this repository).
- Keep `catalog_hash`, `taxonomy_hash`, and `scoring_hash` separate so taxonomy
  changes do not invalidate the v5 search baseline.

## Related Decisions

- [ADR-0001: Keep the core in Rust](0001-rust-core.md)
- [ADR-0002: Local-first M0, remote as background sync](0002-local-first-m0.md)
- [ADR-0003: Recommend metadata, do not auto-load](0003-recommend-only.md)
- [ADR-0004: Separate capability kind from transport](0004-kind-vs-transport.md)
- [Discovery Architecture v1](../../design/discovery-architecture.md)
- [Universal Skill Engine](../../design/universal-skill-engine.md)
