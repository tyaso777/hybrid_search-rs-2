# Agent Instructions (Rust, TDD + PR)

Follow these rules for **all** changes:

- Practice **TDD**: write/adjust a failing test first, then implement, then refactor.
- Keep code `rustfmt` and `clippy` clean (`-D warnings`).
- Write comments and docs **in English**; use Rustdoc (`///`) for public items.
- Prefer small, composable functions. Handle error paths explicitly with `Result<T, E>`.
- Library errors: use `thiserror`; CLI-level errors: use `anyhow`.
- Avoid new dependencies unless necessary; justify in the PR and update docs/lockfiles.
- Keep public APIs backward-compatible unless the PR is marked **breaking** with release notes.

**Deliverables per task**
1. Tests (failing → passing)
2. Implementation
3. Short CHANGELOG entry (if user-facing)
4. PR description explaining rationale and trade-offs

**Quality gates (non-negotiable)**
- Format: `cargo fmt -- --check`
- Lint: `cargo clippy --all-targets --all-features -- -D warnings`
- Tests: `cargo test --all-features` (or `cargo nextest run`)
- Coverage (Windows/macOS/Linux): `cargo llvm-cov --workspace --html` (LCOV if needed)
- Security & licenses: `cargo audit`, `cargo deny check`

See `CONTRIBUTING.md` for details.