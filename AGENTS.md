# AGENTS.md

## Working Style

- **Sweep before you edit**: grep for every place the change must reach (code, callers, tests, fixtures, config, scripts, README and other docs), then update them all in one pass.
- **Related files are part of the task**: if a change makes a doc line, comment, test or script stale, fix it too without being asked, and don't ask whether you may touch them.
- **One prompt should be enough**: finish with a check that nothing related is left stale, and list what changed plus anything deliberately skipped.

## Coding Guidelines

Derived from Andrej Karpathy's observations on common LLM coding mistakes.

- **Think before coding**: state assumptions explicitly; if multiple interpretations exist, present them instead of picking silently; push back when a simpler approach exists; stop and ask when something is unclear.
- **Simplicity first**: minimum code that solves the problem. No speculative features, abstractions for single-use code, unrequested configurability, or error handling for impossible scenarios.
- **Surgical changes**: touch only what the request needs. Match existing style, don't refactor adjacent code, mention unrelated dead code instead of deleting it, and clean up only the orphans your own change created.
- **Goal-driven execution**: turn each task into a verifiable goal (e.g. write a failing test, then make it pass) and, for multi-step work, state a short plan with a check per step.

## Commit & Push Rules

- **Always commit and push** after finishing work (unless the user says otherwise).
- **Never commit `.md` files** (PRODUCT.md, DESIGN.md, and other agent-generated docs — they are gitignored).
- **Never commit skill/plugin files or folders** (`.impeccable/`, `.opencode/`, `.claude/` skill artifacts).
- **Never build locally** — the user builds on GitHub Actions. Do not run `./gradlew` builds, assemble, or install; code changes must compile on CI.
