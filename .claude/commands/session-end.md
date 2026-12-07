---
description: Wrap up a work session (journal, docs, next step)
---

Wrap up this work session:

1. Review this session for problems that deserve a journal entry, using the rules in `CLAUDE.md`. For each one not yet recorded, draft an entry following `.claude/commands/journal.md` and confirm it with me.
2. Add a row to the Session log in `docs/ENGINEERING_JOURNAL.md`: date, what got done, blockers, next step.
3. Follow the steps in `.claude/commands/docs-sync.md`.
4. If a build-plan week was just completed, check its Definition of Done in `docs/BUILD_PLAN.md` and add a Week review to the journal. List anything that isn't done yet.
5. Write the next daily report in `docs/daily-reports/`:
   - **File:** `NNN-YYYY-MM-DD-<topic>.md`, where `NNN` is the next number after the last entry in `docs/daily-reports/README.md`. Each session gets its own entry, even if two fall on the same day.
   - **Header:** date, build-plan week, commit range for the session, and the CI run link if anything was pushed.
   - **"What was built, and why":**
     - start with a short big-picture diagram or paragraph;
     - then go piece by piece: what the code does and *why* it was built that way, with the alternative that was rejected;
     - link the files with paths relative to `docs/daily-reports/`;
     - use only measured numbers.
   - **"What an interviewer might ask":** 6–10 questions grouped by theme (design, testing, operations, process), each with a short answer sketch. Include at least one weak spot or trade-off the developer should own, and link the matching journal entries.
   - **Index:** add a row to the table in `docs/daily-reports/README.md`.
   - **Check:** run `uv run ruff format --check .`, since ruff also checks Markdown files.
   - **If nothing worth explaining was built this session** (planning only, say), ask me whether to write a short entry or skip it.
6. Commit the session's docs changes. Don't push unless I ask.
7. Tell me the next task from `docs/BUILD_PLAN.md`.
