# Performance · 性能基准 · 效能基準

Lumora 0.7.0 · 2026-12-27 · [A · TSV](performance.tsv) · [B · TSV](performance-review.tsv) · [Rust](../crates/lumora-capture/benches/performance.rs)

```sh
mkdir -p target/perf-tmp
TMPDIR="$PWD/target/perf-tmp" cargo bench --locked -j 1 -p lumora-capture --bench performance
```

| A/B | Metric / 指标 / 指標 | 250db8d P50 (ms) | A/B P50 (ms) | 250db8d P95 (ms) | A/B P95 (ms) | Faster / 更快 / 較快 |
| --- | --- | ---: | ---: | ---: | ---: | ---: |
| A | `scroll_bgra` | 41.484 | 13.071 | 69.733 | 17.207 | 9/9 |
| B | `scroll_bgra` | 39.908 | 12.276 | 69.626 | 20.109 | 9/9 |
| A | `ocr_assemble` | 0.621 | 0.630 | 0.728 | 0.785 | 3/9 |
| B | `ocr_assemble` | 0.622 | 0.624 | 0.673 | 0.680 | 1/9 |
| A | `history_query` | 17.533 | 17.800 | 43.279 | 20.587 | 4/9 |
| B | `history_query` | 16.739 | 16.959 | 42.302 | 34.466 | 3/9 |
| A | `export_atomic` | 50.499 | 49.696 | 100.716 | 77.982 | 5/9 |
| B | `export_atomic` | 45.952 | 46.670 | 53.409 | 64.595 | 6/9 |

## English

A is the original measurement. B repeats it after adding frame layout checks. Each has its own `250db8d` baseline. Stitching was faster in all nine pairs in both runs, **3.17× in A and 3.25× in B** (68.49% and 69.24% less time). These ratios use the two P50 columns within each run.

Atomic export was slowest. Opening the temporary file directly skips a redundant directory operation. The median P50 fell 1.59% in A and rose 1.56% in B. The last column counts pairs with a lower P50, so six wins can coexist with a higher median. The data show no consistent export speedup. File sync and atomic replacement remain enabled. OCR and history code were unchanged.

- **Scroll** stitches eight 1280 × 800 BGRA frames with a 240 px step and fixed bars into 1280 × 2480. The first shift has no hint. Every output byte is checked.
- **OCR** assembles 1,024 mixed-language boxes into 256 lines. **History** filters 5,000 items with three terms and clones 250 ordered matches.
- **Export** writes a synthetic 4 MiB buffer through the save path for already encoded PNGs, including `sync_all` and rename. On macOS the 1600 × 900 English cover is also used for `ocr_vision` (checks for “Lumora”), `encode_png` (encoding), `save_png` (saving a pre-encoded PNG) and `export_png` (combined). The checks cover PNG signature, decoded dimensions and saved bytes. Native timings are pending.

Each run has three warmups and 41 timed samples per operation. Preparation and checks are outside the timer. Compare the same benchmark on `250db8d` and the modified tree, alternating which executable runs first. The table shows the median of nine run-level P50s and P95s per version. The TSV lists runs in execution order. Keep the CPU and temporary filesystem fixed.

Linux x86_64, AMD EPYC 9D25, CPU 1, Btrfs, rustc 1.99.1, thin LTO, one codegen unit. The locked workspace lacked a cached `toml` crate. An isolated offline build used the same production modules and benchmark, omitting settings and TOML tests. These are component timings on this host.

## 简体中文

A 是首次测量，B 是增加帧布局校验后的复测，各自重新测量 `250db8d` 基线。两次拼接均为九组全部提速。按同次测量的两列 P50 计算，**A 为原来的 3.17 倍，B 为 3.25 倍**，耗时分别下降 68.49% 和 69.24%。

原子导出最慢。直接创建临时文件省去一次冗余目录操作。P50 中位数在 A 下降 1.59%，在 B 上升 1.56%。末列统计每对中 P50 更低的组数，因此六组更快也可能伴随中位数上升。尚无稳定提速证据。文件同步与原子替换均保留。OCR 和历史查询代码未改。

- **滚动拼接**将 8 帧 1280 × 800 BGRA 图像按 240 px 步长拼成 1280 × 2480，含固定顶栏和底栏。首次位移无提示，逐字节校验结果。
- **OCR** 将 1,024 个混合语言文本框组装成 256 行。**历史查询**用三个词筛选 5,000 条记录，按顺序复制 250 条命中项。
- **导出**通过已编码 PNG 的保存路径写入 4 MiB 合成数据，包含 `sync_all` 和重命名。macOS 还会用 1600 × 900 英文封面测量 `ocr_vision`（检查是否识别出“Lumora”）、`encode_png`（编码）、`save_png`（保存已编码的 PNG）和 `export_png`（编码并保存），校验 PNG 文件头、解码尺寸和保存的字节。原生耗时待测。

每轮每项预热 3 次、计时 41 次，准备与校验不计时。用同一基准分别编译 `250db8d` 和修改版，固定 CPU 和临时目录所在文件系统，交替先后顺序跑九组。表中分别取各版九轮 P50、P95 的中位数，TSV 按运行顺序记录。

实测环境为 Linux x86_64、AMD EPYC 9D25、CPU 1、Btrfs、rustc 1.99.1、thin LTO、单代码生成单元。工作区缺少锁定的 `toml` 缓存，使用相同生产模块和基准离线隔离编译，排除设置模块及 TOML 测试。数字仅代表本机组件耗时。

## 繁體中文

A 是首次測量，B 是加入影格配置驗證後的複測，各自重新測量 `250db8d` 基準。兩次拼接均為九組全部加速。依同次測量的兩欄 P50 計算，**A 為原來的 3.17 倍，B 為 3.25 倍**，耗時分別下降 68.49% 和 69.24%。

原子匯出最慢。直接建立暫存檔省去一次多餘的目錄操作。P50 中位數在 A 下降 1.59%，在 B 上升 1.56%。末欄統計每對中 P50 較低的組數，因此六組較快也可能伴隨中位數上升。尚無穩定加速的證據。檔案同步與原子替換均保留。OCR 和歷史查詢程式碼未改。

- **捲動拼接**將 8 幀 1280 × 800 BGRA 影像按 240 px 步長拼成 1280 × 2480，含固定頂欄和底欄。首次位移無提示，逐位元組驗證結果。
- **OCR** 將 1,024 個混合語言文字框組裝成 256 行。**歷史查詢**用三個詞篩選 5,000 筆記錄，依序複製 250 筆符合項目。
- **匯出**透過已編碼 PNG 的儲存路徑寫入 4 MiB 合成資料，包含 `sync_all` 和重新命名。macOS 還會用 1600 × 900 英文封面測量 `ocr_vision`（檢查是否辨識出「Lumora」）、`encode_png`（編碼）、`save_png`（儲存已編碼的 PNG）和 `export_png`（編碼並儲存），驗證 PNG 檔頭、解碼尺寸和儲存的位元組。原生耗時待測。

每輪每項暖機 3 次、計時 41 次，準備與驗證不計時。用同一基準分別編譯 `250db8d` 和修改版，固定 CPU 和暫存目錄所在檔案系統，交替先後順序跑九組。表中分別取各版九輪 P50、P95 的中位數，TSV 依執行順序記錄。

實測環境為 Linux x86_64、AMD EPYC 9D25、CPU 1、Btrfs、rustc 1.99.1、thin LTO、單一程式碼產生單元。工作區缺少鎖定的 `toml` 快取，使用相同正式模組和基準離線隔離編譯，排除設定模組及 TOML 測試。數字僅代表本機元件耗時。

## Paired runs · 配对复测 · 配對複測

Run from the repository root with Bash. The baseline lacks the benchmark, so copy only the harness and its Cargo entry into a temporary snapshot. Both builds need the locked dependencies. The last line prints the new TSV path.

在仓库根目录用 Bash 执行。基线没有基准入口，因此只把基准文件和 Cargo 注册项补到临时快照。两版都需要锁定的依赖。最后一行输出新 TSV 的路径。

在儲存庫根目錄用 Bash 執行。基準版沒有測試入口，因此只將基準測試檔和 Cargo 註冊項加入暫存快照。兩版都需要鎖定的相依套件。最後一行輸出新 TSV 的路徑。

```bash
set -euo pipefail
mkdir -p target
work=$(mktemp -d "$PWD/target/perf-pairs.XXXXXXXX")
mkdir "$work/base" "$work/tmp"
git archive 250db8d | tar -x -C "$work/base"
pkg=crates/lumora-capture
mkdir -p "$work/base/$pkg/benches"
cp "$pkg/benches/performance.rs" "$work/base/$pkg/benches/"
printf '\n[[bench]]\nname = "performance"\nharness = false\n' >> "$work/base/$pkg/Cargo.toml"

run_bench() {
    local tree="$PWD"
    if [[ $1 == base ]]; then tree="$work/base"; fi
    TMPDIR="$work/tmp" CARGO_TARGET_DIR="$work/build-$1" \
        cargo bench --quiet --locked -j 1 --manifest-path "$tree/Cargo.toml" \
        -p lumora-capture --bench performance "${@:2}"
}
run_bench base --no-run
run_bench after --no-run
printf 'pair\tversion\tmetric\tsamples\tp50_ms\tp95_ms\n' > "$work/results.tsv"
for pair in {1..9}; do
    order=(base after)
    if (( pair % 2 == 0 )); then order=(after base); fi
    for version in "${order[@]}"; do
        run_bench "$version" | awk -v p="$pair" -v v="$version" \
            'BEGIN { OFS="\t" } NR>1 { print p,v,$1,$2,$3,$4 }' >> "$work/results.tsv"
    done
done
printf '%s\n' "$work/results.tsv"
```
