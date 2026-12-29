# Running autospec in a Claude cloud session

A Claude cloud session reaches GitHub through a proxy that allows the REST API and refuses
GraphQL. `gh issue`, `gh pr` and `gh label` use GraphQL, so they fail there with HTTP 403, and
`gh auth status` calls a working token invalid. `autospec gh-rest` answers those commands over
REST, with the same flags, output and exit codes.

## Set up

Install a launcher named `gh` in a directory that comes before the real `gh` on `PATH`:

```bash
autospec gh-rest install --dir "$HOME/.local/bin"
gh auth status
```

The second command prints `(REST API only)` when the launcher is in use. The installer never
replaces a `gh` that is not its own launcher. The real `gh` must stay installed: it sends the
requests and holds the credentials. `jq` must be installed for `--jq`.

Do this only in cloud sessions. On a machine where `gh` works, nothing needs translating. To go
back, delete the launcher.

## What is translated

| Command | Notes |
|---|---|
| `issue list`, `view`, `create`, `edit`, `comment`, `close`, `reopen` | `--search` is limited to the repository |
| `pr list`, `view`, `diff`, `checks`, `create`, `edit`, `comment`, `close`, `reopen`, `update-branch` | `closingIssuesReferences` is read from closing keywords in the text; issues linked by hand are missing |
| `pr ready` | uses a route that only cloud sessions have |
| `pr merge` | refused unless switched on, see below |
| `label list`, `label create`, `repo view`, `auth status` | |

Every other command goes to the real `gh` unchanged. A flag or `--json` field that is not
supported is an error, and an unsupported flag is reported before any request is sent.

## Merging

Merging is off by default, also for a merge sent with `gh api`. A run stops at an open pull
request. The operator turns merging on with `AUTOSPEC_GH_MERGE=1` in the environment of the
session. An agent must not set it. A merge is always pinned to a commit: the one the caller
names, or else the head read just before. It is also refused while GitHub calls the
pull request blocked, behind or conflicting, unless the caller passes the admin flag. The
guarded-merge script and its review quorum apply as before.

The switch stops a run from merging by habit. It is not a security boundary: a process that
calls the real `gh` by its full path goes around it. Use branch protection for that.

## What does not work

These parts call GraphQL directly, so they fail in a cloud session:

- the autonomous conductor (`autospec autonomous`, `/autospec-autonomous`)
- GitHub Projects (`autospec project`, `autospec portfolio`)

`scripts/groom-reconcile.sh` needs the field `closedByPullRequestsReferences`, which REST does not
offer. It treats every record as unresolved there, so run it on another machine.
