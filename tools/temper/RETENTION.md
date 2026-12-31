## Retain test logs

Use the project's normal test target. It calls the runner once per suite.
The runner uses Python 3.11+ and the standard library on a local POSIX
filesystem. Use a stable, nonsecret suite name. Include the target in that
name when cross-testing. Do not wrap a command that calls the same wrapper
for the same suite.

The project keeps the two latest completed cycles per suite, host platform
and architecture. Each user and machine needs a persistent home for the
window to span sessions. Inside `$HOME/.temper-test-logs-v1` each project's
private directory contains one store per group, shared by its checkouts.
The store's `cycles.json` keeps compact reports and hold decisions.
A run holds failed or interrupted logs. Interruptions do not advance the
window. Each retirement verifies a fresh plan and the candidate logs, then
prints the retired IDs and actual storage measurements to stderr.

The runner forwards both streams. If their combined output exceeds
`peak_bytes`, it marks the log as truncated and continues forwarding
until the command exits. It holds the log, reports the overflow and returns
the command's failure status or 125 if the command succeeded.
Use it only with approved diagnostic
output. Command arguments are omitted from the report, but secrets printed
by a test would appear in its private log. HEAD identifies the base commit.
Keep exact source changes, commands and required gate evidence in the
existing review record. For a source export the report identifies the
adapter only. Evidence needed beyond the window requires a hold before the
next applicable run.

The limits in `retention.toml` apply to captured logs. Check project-wide
capacity before each command. Account separately for concurrent peaks,
temporary output, builds, caches and any native evidence. The approved
automation covers only newly managed, verified, unheld logs beyond the
window. No authority is granted for other files or stores.

An overlapping run of the same group, a stale plan, a policy mismatch or
a capacity failure stops the wrapper. Resolve the cause under the project's
existing policy. Retain all evidence after an interrupted write. Use the
sibling `retention.py inspect "$STORE"` with Python for read-only inspection.
Only authorized owners may change holds via `retention.set_hold` with the
cycle ID and reason. Do not edit the ledger or remove a lock to force a run.

For supervision, signal the entire existing process group. The wrapper
forwards soft cancellation to its direct child. A forced kill may require
manual reconciliation before the next run. The wrapper returns the child's
status when available. A runner failure returns 125 if no failed command
status is available. Keep the existing gates and report cleanup errors.

Run `python3 -B test_run_retained.py -v` from the adapter directory for
synthetic checks with a disposable home. Separately review the actual
project target, command arguments, supervisor and environment. Exercise it in
an isolated checkout with a fresh private home outside Git. Confirm the
expected checks still run and inspect the resulting ledger before reporting
enforcement. Recheck after changing the runner, policy, dependencies or
entry point.

The local adapter and fixture tests use the unmodified [retention helper](retention.py)
and [storage guard](storage_guard.py) from [Agent Temper](https://github.com/gonz0w/agent-temper/tree/d1386e39e68af5f192d9fe94371d391e45648ef2/tools)
under the included [license](LICENSE). The root retention.toml limits the log
store to a 512 MiB budget with a 64 MiB peak estimate and a 1 GiB reserve.
Existing larger storage reserves and execution checks still apply.

Before the first two-cycle run on a bound three-cycle store, coordinate
all checkouts and stop new admissions for that suite. With owner approval
and an idle group, run `python3 -B tools/temper/run_retained.py --migrate SUITE`
with the exact suite name under its normal account. Keep the printed receipt.
This verifies limits, log contents, group and ledger under lock, rebinds
the window, then retires only expired unheld logs against a matching plan.
Keep compact reports and diagnostic holds. A repeat checks the current
state again. Stop on refusal, partial removal or an unexpected writer.
Do not edit the ledger, switch stores to avoid a refusal or run an older
three-cycle wrapper against a migrated group. Roll back unrelated changes
separately. Retired log detail cannot be restored from a digest.
