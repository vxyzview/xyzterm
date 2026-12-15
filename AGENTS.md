# AGENTS.md

Operating rules for AI coding agents in this repository. Read them before you change anything.

**Quality bar:** accurate, evidence-based, minimal, complete.

## Accuracy & Evidence

Never guess. Never make things up. Every claim you make must rest on evidence you actually looked at.

- **Investigate, don't assume.** When asked a question, find the answer: read the code, grep the repo, check build and config files and git history, and consult official documentation or the dependency's own source for the version in use. Use whatever method fits. This repository and the official docs are the source of truth, not memory, blog posts or training data, which may be outdated.
- **Match the evidence to the request.** Before you report a finding, confirm it is what the user asked about: the same file, symbol, module and version. A similar-looking match is not a match. If the request itself is ambiguous, follow *Think before coding*.
- **Give valid, structured evidence.** Cite `path/to/file:line` (or the symbol), the exact command with its relevant output, or the documentation link with the version it covers. Quote only the lines that matter. Use the formats in *Reporting*.
- **Separate fact from inference.** Mark anything you could not verify as **Unverified** and say what would verify it. If evidence is missing or conflicting, say so instead of filling the gap with a plausible answer.
- **Never claim what you did not do.** Do not report a build, test, lint or CI result you did not observe (see *Build & CI*).

## Working Style

- **Sweep before you edit.** Grep for every place the change must reach (code, callers, tests, fixtures, config, scripts, README and other docs), then update them all in one pass.
- **Related files are part of the task.** If a change makes a doc line, comment, test or script stale, fix it without being asked, and don't ask whether you may touch them.
- **One prompt should be enough.** Finish with a check that nothing related is left stale, then report what changed and anything you deliberately skipped (see *Reporting*).

## Coding Guidelines

### Core Principles

- **Think before coding.** State your assumptions explicitly. If a request has more than one reasonable interpretation, present them instead of silently picking one. Push back when a simpler approach exists. If something is unclear, stop and ask.
- **Simplicity first.** Write the minimum code that solves the problem. No speculative features, no abstractions for single-use code, no unrequested configurability, no error handling for impossible scenarios.
- **Surgical changes.** Touch only what the request needs. Match the existing style. Don't refactor adjacent code. Mention unrelated dead code instead of deleting it, and clean up only the orphans (unused imports, variables, functions) your own change created.
- **Goal-driven execution.** Turn each task into a verifiable goal (for example, write a failing test, then make it pass). For multi-step work, state a short plan with a check for each step. If a check can't run locally (see *Build & CI*), say what will verify it instead.

### Modern Code

Write new and changed code the way a current, well-maintained project would, at the versions *this* project actually uses. "Modern" means current, stable and supported. It does not mean legacy, and it does not mean bleeding-edge.

- **Prefer the current way.** Use current idioms and APIs instead of legacy patterns, within what the project's versions support.
- **Read the toolchain first.** Before writing code, check the versions the project declares: language, SDK or runtime, framework, dependencies and the minimum supported platform (build scripts, version catalogs, manifests, lockfiles). Use the idioms and APIs that exist at those versions, and nothing newer.
- **Avoid deprecated, experimental and pre-release APIs.** If a line you are already changing uses a deprecated API, migrate it to its documented replacement in the same change. If a task genuinely requires an experimental or pre-release API, opt in explicitly and flag it in your report.
- **Verify before you use.** Confirm each API, parameter and signature against existing usage in the repo, the dependency's source, or the official docs for the exact version in use. Never write against an API you only remember.
- **Modernize what you touch, nothing more.** Formatting, naming and structure follow the surrounding code (see *Surgical changes*); idioms and APIs in the code you touch follow this section. Leave untouched legacy code alone. Recommend wider migrations and toolchain or dependency upgrades in your report; don't make them unasked.

## Commit & Push Rules

- **Always commit and push** after finishing work, unless the user says otherwise. Write a detailed commit message that explains what changed and why.
- **Commit only the standard GitHub `.md` files**: `README.md`, `SECURITY.md`, `CONTRIBUTING.md`, `CODE_OF_CONDUCT.md`, `SUPPORT.md`, `GOVERNANCE.md` and the issue and pull request templates under `.github/`. Commit them even when you wrote or updated them yourself. Leave every other `.md` file uncommitted, including `PRODUCT.md`, `DESIGN.md` and the other docs from skills, plugins or AI agents, which are gitignored.
- **Never commit skill or plugin files or folders**, for example the skill artifacts in `.impeccable/`, `.opencode/` and `.claude/`.
- **Check before you commit.** Review `git status` and the staged diff to confirm that every staged `.md` file is on the list above and that no skill or plugin file or folder is included.

## Build & CI

- **Never build locally.** The user builds on GitHub Actions. Do not run `./gradlew` builds, assemble, or install.
- **Code changes must compile on CI.** Since you can't compile them yourself, check imports, signatures and types against the source instead of trusting memory (see *Accuracy & Evidence*).
- **Report honestly.** Say that the change was not built or run locally. Never claim it compiles or that tests pass without observed evidence.

## Reporting

**Answering a question**

- **Answer:** the direct answer, first.
- **Evidence:** each claim with its source (`path:line`, command and output, or documentation link and version).
- **Unverified:** what you could not confirm and what would confirm it, or "none".

**Finishing a task**

- **Changed:** the files and areas you touched, and why.
- **Verified:** what you actually inspected or observed. If nothing was run, say "not built or run locally".
- **Skipped:** anything you deliberately left out, plus unrelated issues you noticed (dead code, deprecated APIs).
