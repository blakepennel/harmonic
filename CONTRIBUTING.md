# Contributing to Harmonic

Thanks for helping.

> [!IMPORTANT]
> **Pull requests are paused.** The [Contributor Agreement](CLA.md) is waiting on a legal
> review, and code can't be accepted without it. Issues, bug reports, plugin ideas, and
> discussion are welcome now. This page describes how contributing will work.

Before you start:

1. **Sign the CLA.** Every contribution needs the [Harmonic Contributor Agreement](CLA.md).
   Put the agreement line in your first pull request. Without it, your pull request can't be
   merged.
2. **Read [SPEC.md](SPEC.md) §1.** The principles are not optional. If you're unsure whether
   something fits, open an issue before you write code.

## Plugins for the official registry

A plugin is accepted when it:

- works offline, or puts its network use behind the consent flow (SPEC §5), declaring every
  endpoint with an honest `purpose` and `data`,
- stores anything derived from messages only in the encrypted store,
- contains no telemetry, analytics, ads, or crash reporting,
- uses the runtime API instead of Signal internals, and fails quietly when Signal changes,
- has a README that says what it does and what data it touches,
- uses an OSI-approved license compatible with AGPL-3.0.

Reviewers read every line of a plugin, its backend included, because the v0.1 sandbox relies
on review (SPEC §5).

## Code

| Part | Language | Location |
|---|---|---|
| Host | Rust | `host/` |
| Runtime and plugin API | TypeScript | `runtime/` |
| Plugins | TypeScript UI, backend in any language | `plugins/<id>/` |
| Python backend SDK | Python | `sdk/python/` |

Keep the house style: small, readable code, with comments that explain *why*. Anything that
depends on Signal's DOM or internals belongs in the runtime's adapters, nowhere else.

Every change needs tests, and CI must pass: formatting (`cargo fmt`), Clippy and TypeScript with
no warnings, and every test suite (see the README's Tests section). Fixes come with a test that
fails without them.

## Reporting security issues

Don't open a public issue. Report it privately through **Security → Report a vulnerability** on
the repository's GitHub page.
