# Contributing Guide (Rust, TDD + PR)

## Toolchain & tooling
- Rust: stable (pinned in `rust-toolchain.toml`)
- Formatting: `rustfmt`
- Lint: `clippy`
- Tests: `cargo test` (or `cargo nextest`)
- Coverage: `cargo-llvm-cov` (Windows/macOS/Linux)
- Errors: `thiserror` (lib), `anyhow` (bin)
- Optional: `proptest` (property tests), `rstest` (scenario tests), `criterion` (bench)
- Security/Licenses: `cargo-audit`, `cargo-deny`

## Workflow (TDD)
1. Create a branch: `feat/<scope>-<short>` or `fix/<scope>-<issue>`.
2. Write or update a **failing** test that expresses the requirement.
3. Implement the minimal code to pass the test.
4. Refactor with tests green.
5. Update docs/examples and ensure all checks pass locally.

## Local commands
```bash
# Format & lint
cargo fmt -- --check
cargo clippy --all-targets --all-features -- -D warnings

# Test
cargo test --all-features
# or, if nextest is enabled:
cargo nextest run --all-features

# Coverage (recommended on Windows/macOS/Linux)
cargo llvm-cov --workspace --html
# LCOV file (for CI tools)
cargo llvm-cov --workspace --lcov --output-path lcov.info

# (Optional) Security & license checks
cargo audit
cargo deny check
```

## Code standards
- Write comments and docs **in English**. Use Rustdoc for public APIs.
- Explicit types at public boundaries; avoid `unwrap()`/`expect()` in library code.
- Return rich error types; include context (`anyhow::Context`) in binaries.
- Keep modules cohesive; prefer dependency injection over global state.
- Tests:
  - Unit tests near code in `mod tests { ... }`
  - Integration tests in `tests/`
  - Cover edge cases and error paths explicitly

## Commits & PRs
- Conventional commits (e.g., `feat: add pagination to list_users`).
- Keep commits small and logically grouped.
- Every PR must:
  - Link an issue or include rationale
  - Describe approach & alternatives considered
  - Include tests and, if user-facing, CHANGELOG notes
  - Pass **all** quality gates (fmt, clippy, tests, coverage goal if defined)

## Release notes
- For breaking changes, add a clear migration note in the PR and CHANGELOG.