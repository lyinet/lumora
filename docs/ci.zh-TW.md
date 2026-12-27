# CI 品質門

Lumora 的 CI 保留 macOS 打包流程，並為跨平台邏輯程式碼增加針對性檢查。

- 工作流程中的 action 都固定到完整 commit SHA。工作流程只授予
  `contents: read` 權限。
- Linux 使用固定的 Ubuntu 24.04 runner 執行跨平台 crate 測試。
- macOS job 使用 macOS 15 執行格式檢查、clippy、workspace 測試和通用應用程式
  打包。GitHub 在本工作流程加固前已退役 hosted `macos-14` 映像，因此寫入
  `runs-on: macos-14` 會直接失敗，無法提供有效覆蓋。
- `actionlint` 檢查工作流程，`shellcheck` 檢查所有 Bash 指令碼。
- `cargo deny check advisories` 和 `cargo audit --deny warnings` 檢查鎖定的
  依賴圖。
- 覆蓋率使用 `cargo-llvm-cov` 針對 `lumora-core` 產生。workspace 中其他
  crate 依賴 macOS framework 或封裝層，在 Linux 上產生整個 workspace 的
  覆蓋率數字會產生誤導。LCOV 檔案會作為 CI artifact 上傳。

在已安裝對應工具的環境中，也可以在本機執行相同的檢查：

```sh
bash -n scripts/*.sh
shellcheck scripts/*.sh
actionlint .github/workflows/ci.yml
cargo deny check advisories
cargo audit --deny warnings
cargo llvm-cov -p lumora-core --lcov --output-path lumora-core.lcov
```
