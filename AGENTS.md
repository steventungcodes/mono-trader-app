# Working on this project

- Every change to behavior comes with tests in the same change: new features,
  bug fixes (a test that fails without the fix) and removals (delete stale tests).
- Before calling a change done, committing or deploying, run `.\test.ps1` and make
  sure everything passes. Don't skip or weaken a test to get there.
- Tests must never use the live site, its database, the real bot token or the
  real Copilot. Extend the stand-ins in `e2e/fixtures.js` and `remote/fake-agent.cjs`.

| Part                                   | Where its tests go                       |
| -------------------------------------- | ---------------------------------------- |
| API, database, permissions             | `mod tests` in the same `backend/src` file |
| Remote Code helper                     | `remote/runner.test.mjs`                 |
| Pages and full user flows              | `e2e/<page>.spec.js`                     |

Every new admin API route also goes in `only_admins_get_in` in
`backend/src/auth/admin.rs`.

This repository is public. Never commit secrets, the live domain or account names.
