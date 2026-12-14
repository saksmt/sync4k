# Git workflow

This project uses a simplified git-flow workflow. Follow these rules for all changes.

## Branches

- **`master`** is the main branch. It must always be in a releasable state.
- **Feature branches** are created from `master` for new features or refactors.
- **Bugfix branches** are created from `master` for bug fixes.
- No `develop` branch and no release branches.

Name branches with a short, descriptive prefix and kebab-case summary:

```
feature/manifest-wait-plugin
bugfix/timeout-parsing
feature/agents-docs
```

## Direct commits to master

**Direct commits to `master` are banned.** Every change must go through a branch and a merge.

## Commits

Use [Conventional Commits](https://www.conventionalcommits.org/) with short, descriptive messages.

Allowed types:

- `feat` — new feature
- `fix` — bug fix
- `docs` — documentation only
- `style` — formatting, missing semicolons, etc.; no code change
- `refactor` — code change that neither fixes a bug nor adds a feature
- `perf` — performance improvement
- `test` — adding or correcting tests
- `chore` — build process, dependency updates, tooling, etc.

Examples:

```
feat(wait): add client-side wait CRD support
fix(timeout): reject negative ISO8601 durations
docs(agents): describe integration test harness
chore(deps): bump kube dependency
```

Keep the first line under 72 characters. Add a body only when the change needs explanation that cannot be expressed in the summary.

## Pulling changes

Prefer `git pull --rebase` over `git pull` to keep history linear. If a rebase introduces conflicts, resolve them locally before pushing.

## Amending and squashing

Amending (`git commit --amend`) and squashing (`git rebase -i`) are allowed **only for commits that you authored**. Never rewrite commits authored by someone else without explicit agreement.

## Workflow summary

1. Create a branch from `master`.
2. Make focused commits using conventional commit messages.
3. Rebase onto `master` before opening or finalizing a merge.
4. Merge through a pull request or an explicit merge command requested by the user.
5. Delete the branch after merge.
