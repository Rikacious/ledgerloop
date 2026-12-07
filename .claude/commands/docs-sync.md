---
description: Bring docs/DOCUMENTATION.md up to date with the code
---

Update `docs/DOCUMENTATION.md` so it describes the system as it is now built.

1. Find what changed since the documentation was last updated: compare `git log -- docs/DOCUMENTATION.md` with `git log` for the rest of the repo, then read the relevant diffs.
2. Update every affected section: features, architecture diagram, data model, components, API reference, configuration, setup steps, testing, design decisions.
3. In Results, add only numbers from commands actually run in this repo, with the command, dataset, machine and date.
4. Remove a section's TODO comment once it is filled. Leave TODOs in place for parts that aren't built yet.
5. Update "Last updated" at the top.
6. Summarise what you changed in 3–5 bullets.
