# AGENTS.md

## Working Style

- **Sweep before you edit**: grep for every place the change must reach (code, callers, tests, fixtures, config, scripts, README and other docs), then update them all in one pass.
- **Related files are part of the task**: if a change makes a doc line, comment, test or script stale, fix it too without being asked, and don't ask whether you may touch them.
- **One prompt should be enough**: finish with a check that nothing related is left stale, and list what changed plus anything deliberately skipped.

## Commit & Push Rules

- **Always commit and push** after finishing work (unless the user says otherwise).
- **Never commit `.md` files** (PRODUCT.md, DESIGN.md, and other agent-generated docs — they are gitignored).
- **Never commit skill/plugin files or folders** (`.impeccable/`, `.opencode/`, `.claude/` skill artifacts).
- **Never build locally** — the user builds on GitHub Actions. Do not run `./gradlew` builds, assemble, or install; code changes must compile on CI.
