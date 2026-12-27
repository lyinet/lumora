# CI quality gates

Lumora's CI keeps the macOS packaging path and adds focused checks for the
project's platform-independent code.

- Workflow actions are pinned to full commit SHAs. The workflow grants only
  `contents: read`.
- Linux runs the platform-independent tests on a fixed Ubuntu 24.04 runner.
- The macOS job runs on macOS 15 for formatting, clippy, workspace tests, and
  universal app packaging. GitHub retired the hosted `macos-14` image before
  this workflow was hardened, so a `runs-on: macos-14` job would fail instead
  of providing coverage.
- `actionlint` checks the workflow and `shellcheck` checks every Bash script.
- `cargo deny check advisories` and `cargo audit --deny warnings` check the
  locked dependency graph.
- Coverage uses `cargo-llvm-cov` for `lumora-core`. The other workspace crates
  depend on macOS frameworks or wrappers, so a whole-workspace Linux coverage
  number would be misleading. The LCOV file is uploaded as a CI artifact.

The same checks can be run locally where the tools are installed:

```sh
bash -n scripts/*.sh
shellcheck scripts/*.sh
actionlint .github/workflows/ci.yml
cargo deny check advisories
cargo audit --deny warnings
cargo llvm-cov -p lumora-core --lcov --output-path lumora-core.lcov
```
