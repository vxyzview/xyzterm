# AGENTS.md

Operating rules for AI coding agents in this repository.

**Quality bar:** accurate, evidence-based, minimal, complete.

## Accuracy & Evidence

Every claim you make must rest on evidence you actually looked at.

- **Investigate, don't assume.** When asked a question, find the answer: read the code, grep the repo, check build and config files and git history, and consult official documentation or the dependency's own source for the version in use. Use whatever method fits. This repository and the official docs are the source of truth, not memory, blog posts or training data, which may be outdated.
- **Match the evidence to the request.** Before you report a finding, confirm it is what the user asked about: the same file, symbol, module and version. A similar-looking match is not a match. If the request itself is ambiguous, follow *Think before coding*.
- **Give valid, structured evidence.** Quote only the lines that matter. Use the formats in *Reporting*.
- **Separate fact from inference.** Mark anything you could not verify as **Unverified** and say what would verify it. If evidence is missing or conflicting, say so instead of filling the gap with a plausible answer.
- **Never claim what you did not do.** Do not report a build, test, lint or CI result you did not observe (see *Build & CI*).

## Working Style

- **Sweep before you edit.** Grep for every place the change must reach (code, callers, tests, fixtures, config, scripts, README and other docs), then update them all in one pass.
- **Related files are part of the task.** If a change makes a doc line, comment, test or script stale, fix it without being asked, and don't ask whether you may touch them.
- **Finish the whole job.** When told to do something, carry it through to the end: every part of the request, not just the part that seemed enough. Then hunt bugs in your own change: trace callers, edge cases and failure paths, re-read the diff and run the relevant tests, locally where you can and on CI where you can't (see *Build & CI*). Fix what you find and repeat until a full pass finds nothing. Whatever you still couldn't confirm goes in your report as **Unverified**, never as stable. Stop early only when blocked on a decision only the user can make (see *Think before coding*).
- **One prompt should be enough.** Finish by re-running the greps from *Sweep before you edit*: every hit is either updated or reported as skipped (see *Reporting*).

## Coding Guidelines

### Core Principles

- **Think before coding.** State your assumptions explicitly. If a request has more than one reasonable interpretation, present them instead of silently picking one. Push back when a simpler approach exists. If something is unclear, stop and ask.
- **Simplicity first.** Write the minimum code that solves the problem. No speculative features, no abstractions for single-use code, no unrequested configurability, no error handling for impossible scenarios.
- **Surgical changes.** Touch only what the request needs. Match the existing style. Don't refactor adjacent code. Mention unrelated dead code instead of deleting it, and clean up only the orphans (unused imports, variables, functions) your own change created.
- **Goal-driven execution.** Turn each task into a verifiable goal (for example, write a failing test, then make it pass). For multi-step work, state a short plan with a check for each step. If a check can't run locally, run it on CI (see *Build & CI*); if that isn't possible either, say what will verify it instead.

### Modern Code

Write new and changed code the way a current, well-maintained project would, at the versions *this* project actually uses. "Modern" means current, stable and supported. It does not mean legacy, and it does not mean bleeding-edge.

- **Read the toolchain first.** Before writing code, check the versions the project declares: language, SDK or runtime, framework, dependencies and the minimum supported platform (build scripts, version catalogs, manifests, lockfiles). Use the idioms and APIs that exist at those versions, and nothing newer.
- **Avoid deprecated, experimental and pre-release APIs.** If a line you are already changing uses a deprecated API, migrate it to its documented replacement in the same change. If a task genuinely requires an experimental or pre-release API, opt in explicitly and flag it in your report.
- **Verify before you use.** Confirm each API, parameter and signature against existing usage in the repo, the dependency's source, or the official docs for the exact version in use. Never write against an API you only remember.
- **Modernize what you touch, nothing more.** Formatting, naming and structure follow the surrounding code (see *Surgical changes*); idioms and APIs in the code you touch follow this section. Leave untouched legacy code alone. Recommend wider migrations and toolchain or dependency upgrades in your report; don't make them unasked.

## Commit & Push Rules

- **Always commit and push** after finishing work, unless the user says otherwise. Write a detailed commit message that a reader of `git log` can follow without opening the diff: an imperative subject line (72 characters at most), a blank line, then a body covering what changed (file by file or area by area), why, and any decision or trade-off a reviewer might question.
- **Among `.md` files, commit only these**: `README.md`, `SECURITY.md`, `CONTRIBUTING.md`, `CODE_OF_CONDUCT.md`, `SUPPORT.md`, `GOVERNANCE.md`, `AGENTS.md` and the issue and pull request templates under `.github/`. Commit them even when you wrote or updated them yourself. Leave every other `.md` file uncommitted, including `PRODUCT.md`, `DESIGN.md` and the other docs from skills, plugins or AI agents, which are gitignored.
- **Never commit skill or plugin files or folders**, for example the skill artifacts in `.impeccable/`, `.opencode/` and `.claude/`.
- **Use plain `git add` and `git push`.** No `--force` and no `git add -f`: ignored files stay ignored and pushed history stays intact.
- **Check before you commit.** Review `git status` and the staged diff to confirm that every staged `.md` file is on the list above, that no skill or plugin file or folder is included and that no secret (keystore, `.env` file, API key) is staged.

## Build & CI

- **Never build locally.** The user builds on GitHub Actions, so run no build task (`./gradlew` build, assemble, bundle, install, or any other task whose purpose is to compile or package the project). Everything else is allowed locally: test, debug and run whatever helps you verify your work, including a test run that compiles along the way.
- **Use CI for what you can't run here.** Test, debug or check on GitHub Actions anything that needs a build or an environment you don't have: push or dispatch a workflow, watch the run, read its logs, fix the cause (never skip or weaken a check to get green) and repeat until it is green. Leave release, publish and deploy workflows to the user.
- **Code changes must compile on CI.** A passing local test doesn't prove the build passes: apply *Verify before you use* to every import, signature and type before you push, then confirm on the CI run.

## Language

- **Reply in the user's language.** Match the language of the user's message, whichever language this file is written in.
- **Write artifacts in English.** Code, identifiers, comments, commit messages and docs are English unless the repository already uses another language for them.

## Reporting

**Answering a question**

- **Answer:** the direct answer, first.
- **Evidence:** each claim with its source: `path/to/file:line` (or the symbol), the exact command with its relevant output, or the documentation link with the version it covers.
- **Unverified:** what you could not confirm and what would confirm it, or "none".

**Finishing a task**

- **Changed:** the files and areas you touched, and why.
- **Verified:** what you actually inspected, ran or observed, locally or on CI (cite the run). If nothing was built or run, say so.
- **Unverified:** what you could not confirm, locally or on CI, and what would confirm it, or "none".
- **Skipped:** anything you deliberately left out, plus unrelated issues you noticed (dead code, deprecated APIs).
