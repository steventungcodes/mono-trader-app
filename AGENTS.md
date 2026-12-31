# Working on this project

- Every change to behavior comes with tests in the same change: new features,
  bug fixes (a test that fails without the fix) and removals (delete stale tests).
- Before calling a change done, committing or deploying, run `.\test.ps1` and make
  sure everything passes. Don't skip or weaken a test to get there.
- Tests must never use the live site, its database, the real bot token or the
  real Copilot. Extend the stand-ins in `e2e/fixtures.js` and `remote/fake-agent.cjs`.

## At the end of every prompt that changes files

1. Add or update tests when behavior changed. Docs-only changes need none.
2. Run `.\test.ps1`. Docs-only changes can skip it.
3. Review `git status` and the staged diff for secrets, private data and files that
   don't belong. Never use `git add -f` or `--no-verify`.
4. Commit with a clear message and push to `origin main`. Never force-push.
5. After every commit, run `.\deploy.ps1` from this folder (not a copy or worktree)
   and check that it prints `Deployed.`

`deploy.ps1` refuses to run while anything is uncommitted. If those changes aren't
yours, another chat is still working: leave them alone, don't deploy, and say so.

If `remote/runner.mjs` changed, `.\setup-remote.ps1` must also be run to update the
helper. It ends every Remote Code chat, so from Remote Code ask the user to run it.

If tests fail or something sensitive turns up, fix it before pushing. If you can't,
don't push or deploy; say why.

## Where tests go

| Part                                   | Where its tests go                       |
| -------------------------------------- | ---------------------------------------- |
| API, database, permissions             | `mod tests` in the same `backend/src` file |
| Remote Code helper                     | `remote/runner.test.mjs`                 |
| Backups and deployment                 | `ops/*.test.mjs`                         |
| Pages and full user flows              | `e2e/<page>.spec.js`                     |

Every new admin API route also goes in `only_admins_get_in` in
`backend/src/auth/admin.rs`.

This repository is public. Never commit secrets, the live domain or account names.
