# sync-mpv

Watch videos together, each person in their own mpv. A Rust workspace with a server, a desktop app and a shared core.

`DRAFT.md` is the specification. Read the sections relevant to your task before you start.

- If the code needs to differ from the spec, raise it first, then update the spec in the same commit as the code.
- Follow the build order in section 11. Don't start a later step early.
- Only mark something **[tested]** if you ran it, and never present a target as a measurement.

## Checks

The toolchain comes from `flake.nix`. Enter it with `nix develop`, or prefix a single command with `nix develop -c`.

Run these before every commit, or run `scripts/check.sh`, which CI also runs:

```sh
cargo fmt --all --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
RUSTDOCFLAGS="-D warnings" cargo doc --workspace --no-deps
```

These don't cover the tests that need mpv, the Linux build on macOS, or the packaging. Run what your change touches, or say that you couldn't:

```sh
SYNC_MPV_TEST_VIDEO=/path/to/video.mkv cargo test -p sync-mpv-player -- --ignored
nix build .#sync-mpv .#sync-mpv-server
nix flake check
```

## Slint and Material

The app uses Slint with the vendored Material components in `crates/sync-mpv/material-1.1.0`. Any change to that folder goes into its `PATCHES.md`.

- Use the colors from `MaterialPalette` and the text styles from `MaterialTypography`. Don't hard-code colors or font sizes.
- Keep views free of logic. Rust computes what to show in `view.rs`, and `ui.rs` pushes it to Slint only when it changed.
- Check a UI change in the running app, in both light and dark mode, and at a narrow and a wide window size.

## Rust

Write code that someone new to the project can read from top to bottom.

- Use stable Rust and the 2024 edition.
- Use full, plain names: `damage_bounds`, not `dmg_b`. Short names are fine for tiny closures and established math.
- Prefer `if`, `match`, `for` and early returns over long iterator chains. Name intermediate values.
- Start with concrete types and plain functions. Add a generic, trait or macro only when existing code needs it.
- Keep generic bounds and lifetimes simple. If a signature is hard to read, reconsider the design.
- Use enums and small types instead of `bool` parameters and invalid field combinations.
- Borrow when you only read, and take ownership when you keep the value. Don't clone only to satisfy the borrow checker.
- Return `Result` for failures the caller can handle. Panic only on bugs, using `expect` with a message that says why it cannot fail. No `unwrap` outside tests.
- Keep items private by default. Everything `pub` in `sync-mpv-core` is part of the protocol that the server and the app share.
- Silence a lint with `#[expect(..., reason = "...")]` on the smallest scope, not `#[allow]`.
- Keep `unsafe` in small modules behind a safe API. Give each block a `// SAFETY:` comment.
- Ask before adding a dependency. Declare shared versions in the workspace `Cargo.toml`.

## Constraints that are easy to break

- `sync-mpv-core` does no input or output, reads no clock and starts no thread. Callers pass in the time.
- The server decides the playback state. Clients ask for changes and follow what the server sends.
- A change to a message in `protocol.rs` that old clients can't read needs a new `PROTOCOL_VERSION`.
- Nothing runs while idle: no polling, timers or frames without a reason. The app reads mpv's position only while the room plays.
- Names, chat, links and file names from other members are untrusted. Never pass them to a shell, and check sources with `is_safe_source` before mpv opens them.
- The app never changes the user's `mpv.conf`. Options that sync needs go on the command line in `spawn.rs`.
- Every message that a user sees says what went wrong and what to do next.

Back performance claims with a measurement. Outside hot paths, choose the clearer code.

## Comments

Let names and types explain what the code does. Comment only on what they can't show: why, a protocol or OS quirk, a formula's source, or a safety argument.

Don't leave commented-out code, section banners, or notes about what you changed.

## Writing style

This applies to docs, comments, error messages and Markdown files. Write like the Rust standard library docs: plain, precise and calm.

- Use simple words and short sentences, with one idea in each. Many readers are not native English speakers.
- No em dashes or semicolons in prose. Use a period, a comma or a new sentence.
- Use American spelling, as in `color` and "behavior".
- Use present tense and active voice. Address the reader as "you" in guides.
- Put the condition first: "If the panel is hidden, no frame is drawn."
- Use one term for one thing, and explain a new term the first time it appears.
- No marketing words, jokes, or fillers such as "simply", "just" and "easily".
- Use sentence case for headings, and backticks for code.

## Documentation

Docs are part of the feature. Add or update them in the same commit as the code.

**API docs.** Document every public item, and turn on the `missing_docs` lint for the workspace.

- Start with one short sentence that says what the item does, in the third person: "Returns the current volume." Then add a blank line.
- Next, explain what the signature can't show: defaults, units, limits, edge cases and platform differences. Don't repeat the types.
- Add an `# Examples` section that shows why you would use the item. For a small item, a link to a related example is enough.
- Add `# Errors`, `# Panics` and `# Safety` sections where they apply.
- Link other items with intra-doc links, such as [`Handle`].
- Give each crate and module an overview: what it is for, a short example, and where to go next.

**Examples** must compile, include their imports, and use `?` instead of `unwrap`. Use `no_run` when an example opens a window or needs a system service. Avoid `ignore`. Hide setup lines with `#`, but never hide something the reader needs.

**Guides** are Markdown files in `docs/`. Keep each page to one kind: a tutorial that teaches, a how-to that solves one problem, or an explanation of why something works as it does. `README.md` covers installing and first use. `docs/self-hosting.md` covers running a server. Update them when a flag, a default or a step changes.

## Tests

- Every bug fix comes with a test that fails without it.
- Test behavior through the public API where possible, not implementation details.
- Tests must not depend on real time or the network. Server tests may use WebSockets on localhost. Mark tests that need mpv or a desktop `#[ignore = "reason"]`.
- Never weaken or delete a test to make it pass.

## Commits

Commit often. Each commit is one small, complete change that passes the checks. Keep refactors separate from behavior changes.

Use Conventional Commits, subject line only: `type(scope): description`

- Types: `feat`, `fix`, `refactor`, `perf`, `test`, `docs`, `build`, `ci`, `chore`.
- The scope is optional: the crate name without `sync-mpv-`, such as `core`, `server` or `player`, or `app` for the app.
- Write the description in the imperative and lowercase, with no period at the end. Aim for under 60 characters.
- Mark breaking changes with `!`, as in `feat(core)!: add item ids to ended`.
- No body, no footers, and no `Co-Authored-By` or other attribution, even if your tool adds it by default.

```text
feat(server): add room limit to health
fix(player): ignore pause at end of file
```
