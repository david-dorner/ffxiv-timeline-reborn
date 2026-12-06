# CLAUDE.md

## 1. Think Before Coding

**Don't assume. Don't hide confusion. Surface tradeoffs.**

Before implementing:
- State your assumptions explicitly. If uncertain, ask.
- If multiple interpretations exist, present them - don't pick silently.
- If a simpler approach exists, say so. Push back when warranted.
- If something is unclear, stop. Name what's confusing. Ask.

## 2. Simplicity First

**Minimum code that solves the problem. Nothing speculative.**

- No features beyond what was asked.
- No abstractions for single-use code.
- No "flexibility" or "configurability" that wasn't requested.
- No error handling for impossible scenarios.
- If you write 200 lines and it could be 50, rewrite it.

Ask yourself: "Would a senior engineer say this is overcomplicated?" If yes, simplify.

## 3. Surgical Changes

**Touch only what you must. Clean up only your own mess.**

When editing existing code:
- Don't "improve" adjacent code, comments, or formatting.
- Don't refactor things that aren't broken.
- Match existing style, even if you'd do it differently.
- If you notice unrelated dead code, mention it - don't delete it.

When your changes create orphans:
- Remove imports/variables/functions that YOUR changes made unused.
- Don't remove pre-existing dead code unless asked.

The test: Every changed line should trace directly to the user's request.

## 4. Goal-Driven Execution

**Define success criteria. Loop until verified.**

Transform tasks into verifiable goals:
- "Add validation" → "Write tests for invalid inputs, then make them pass"
- "Fix the bug" → "Write a test that reproduces it, then make it pass"
- "Refactor X" → "Ensure tests pass before and after"

For multi-step tasks, state a brief plan:
```
1. [Step] → verify: [check]
2. [Step] → verify: [check]
3. [Step] → verify: [check]
```

Strong success criteria let you loop independently. Weak criteria ("make it work") require constant clarification.

## 5. Verify Before Declaring Done

The project is a Rust workspace (`crates/core` for the domain, data and persistence; `crates/app` for the GPUI desktop app). Before reporting a task as complete, run the same gates as CI and resolve every issue:

```
cargo fmt --all --check
cargo clippy --workspace --all-targets --locked -- -D warnings
cargo test --workspace --locked
```

For UI changes, also build (`cargo build --release -p ffxiv-timeline`) and look at the result in the running app. A passing test run says nothing about layout, contrast or alignment. For small, local changes, the tests of the touched crate plus clippy are enough; run the full gates before a commit or release.

## 6. Use the Glossary

**`CONTEXT.md` is the canonical project vocabulary. Consult it whenever a domain term is ambiguous.**

- When a term is unclear or you're about to coin a synonym, check `CONTEXT.md` first and use the canonical word.
- Respect the `_Avoid_` lists. If existing code or prose uses an avoided word, flag it — don't silently rewrite it (see §3).
- When new work introduces a load-bearing domain term not yet in the glossary, surface it. Ask whether to add an entry rather than letting fresh vocabulary leak in unannotated.

## 7. Delegate by Model Tier

**Match the subagent model to the task. Most work goes to Sonnet 5.5.**

- **Sonnet 5.5** (`sonnet`): the default for implementation, tests, exploration, reviews and fix passes.
- **Opus 5.5** (`opus`): shorter tasks where good thinking matters, such as schema or format design, tricky algorithms, planning and the final review of risky changes.
- **Haiku 5.5** (`haiku`): very simple, mechanical edits such as changing text or a constant. Haiku works fast and slips, so it must re-read its own diff (`git diff`) and check each change against the brief before it reports back.
- Keep the main session to planning, briefs and coordination. Give every subagent a self-contained brief and always set its model explicitly.
