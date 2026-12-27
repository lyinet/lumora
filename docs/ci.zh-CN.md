# CI 质量门

Lumora 的 CI 保留 macOS 打包流程，并为跨平台逻辑代码增加针对性检查。

- 工作流中的 action 均固定到完整 commit SHA。工作流只授予
  `contents: read` 权限。
- Linux 使用固定的 Ubuntu 24.04 runner 运行跨平台 crate 测试。
- macOS job 使用 macOS 15 运行格式检查、clippy、workspace 测试和通用应用
  打包。GitHub 在本工作流加固前已退役 hosted `macos-14` 镜像，因此写入
  `runs-on: macos-14` 会直接失败，无法提供有效覆盖。
- `actionlint` 检查工作流，`shellcheck` 检查所有 Bash 脚本。
- `cargo deny check advisories` 和 `cargo audit --deny warnings` 检查锁定的
  依赖图。
- 覆盖率使用 `cargo-llvm-cov` 针对 `lumora-core` 生成。workspace 中其他
  crate 依赖 macOS framework 或封装层，在 Linux 上生成整个 workspace 的
  覆盖率数字会产生误导。LCOV 文件会作为 CI artifact 上传。

在已安装对应工具的环境中，也可以本地运行同样的检查：

```sh
bash -n scripts/*.sh
shellcheck scripts/*.sh
actionlint .github/workflows/ci.yml
cargo deny check advisories
cargo audit --deny warnings
cargo llvm-cov -p lumora-core --lcov --output-path lumora-core.lcov
```
