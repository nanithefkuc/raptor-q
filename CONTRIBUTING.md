# Contributing

Contributions start with an Issue and resolve through a linked Pull Request.
`CHANGELOG.md` is a concise user-facing release index following
[Keep a Changelog 1.1.0](https://keepachangelog.com/en/1.1.0/), not a decision
or implementation log.

## Branch model

`main` is the stable release line and the default branch. It is a release
pointer only: it takes no direct commits and only fast-forwards onto a released
commit. `v0` is the 0.x development line, where fixes, enhancements, and
releases integrate. Target all pull requests at `v0`.

A 0.x release lands via a `release/<X.Y.Z>` PR against `v0` (after running
`just release-preflight <X.Y.Z>`), fast-forwards `main` onto the release
commit, waits for the `main` push CI run to go green, and then tags that
commit. Nothing is published without explicit authorization.

## Pull requests and validation

Run the full validation gate before opening a pull request:

```sh
just validate
```

- Pull requests that change the public API must also run `just api-update` and
  commit the regenerated `api/` diff alongside the source change.
- New public items require rustdoc covering summary, errors, panics, layout,
  and ownership contracts.
- The MSRV is Rust 1.93 (edition 2024) and rises only in minor releases, never
  in patch releases.
- Commit subjects use `<type>: <short imperative summary>` (≤72 chars); one
  crate per pull request; lower-level crates land before consumer floor bumps.
- Public Issues, PRs, commits, and docs must stand alone without private host
  aliases, local planning references, or prose performance timings.
