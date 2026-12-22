---
title: Documentation
type: overview
status: approved
updated: 2026-12-22
---

# byeoljari Documentation

This directory is the entry point for **what is implemented, what is planned,
and why**. The root [README](../README.md) is the user-facing introduction;
this page is the documentation map.

## Current State

| Item | State |
|---|---|
| `byeol` | v0.7.1, Rust CLI |
| Skill library | 3,132 skills, local-first |
| Surface | CLI only (no host adapter) |
| Tests | 154 passing |
| Real queries | `real-en-40` p@1 47.5%, r@5 82.5% (3,132 skills); 380-skill historical: 72.5% / 97.5% |

## Start Here

| If you need to… | Read |
|---|---|
| Understand the project and its constraints | [Project context](overview/project-context.md) |
| Understand the current implementation | [Architecture overview](architecture/overview.md) |
| Know what comes next | [Roadmap](project/roadmap.md) |
| Know the rules before changing code | [Rules](rules.md) |
| See the current work | [M0 plan](plans/m0-invisible-router/README.md) |

## Architecture

- [Architecture overview](architecture/overview.md) — components, data flow,
  modules, current limits.
- [ADR-0001: Keep the core in Rust](architecture/decisions/0001-rust-core.md)
- [ADR-0002: Local-first M0](architecture/decisions/0002-local-first-m0.md)
- [ADR-0003: Recommend metadata, do not auto-load](architecture/decisions/0003-recommend-only.md)
- [ADR-0004: Separate kind from transport](architecture/decisions/0004-kind-vs-transport.md)
- [ADR-0005: Agent-independent core, host adapters at the edge](architecture/decisions/0005-agent-independent-core.md)

## Development

- [Setup](development/setup.md) — build, install, troubleshooting.
- [Testing and evaluation](development/testing.md) — test commands, eval sets,
  gate metrics, set hygiene.

## Project

- [Roadmap](project/roadmap.md) — M0–M6, decision gates, current baseline.
- [Changelog](../CHANGELOG.md) — release history.

## Plans

- [Plan index](plans/README.md)
- [M0 — Invisible Router](plans/m0-invisible-router/README.md) — current work.
  - [Task 1: Hit gate features](plans/m0-invisible-router/task-1-hit-features.md)
  - [Task 2: hook and relevance gate](plans/m0-invisible-router/task-2-hook-gate.md)
  - [Task 3: gate evaluation](plans/m0-invisible-router/task-3-gate-eval.md)
  - [Task 4: OpenCode adapter](plans/m0-invisible-router/task-4-opencode-adapter.md)
  - [Task 5: Load and adoption metrics](plans/m0-invisible-router/task-5-load-metrics.md)

## Design

- [Universal Skill Engine](design/universal-skill-engine.md) — north-star design.
  Proposed, not implemented.
- [Discovery Architecture v1](design/discovery-architecture.md) — category,
  capability, and discovery contract. Proposed, not implemented.

## Rules

- [Rules](rules.md) — product invariants, engineering constraints, eval hygiene,
  security boundaries, and decision index.

## Archive

- [Retrieval quality v1](archive/2026-12-08-retrieval-quality-v1.md) — deprecated
  draft, kept for history. Current work is the M0 plan.

## Maintenance

Update the affected page when behavior, interfaces, architecture, configuration,
or evaluation changes. Keep one authoritative page per fact and link to it
instead of copying it. Run the documentation validator after structural changes.
