# Fascon 1.0 — コンパイラの構成 / Compiler architecture

**日本語** | [English](#english)

この文書は、Fascon 1.0（版は 1.0.0 のまま）のコンパイラ `fascon`（Rust 製・外部クレートなし）の中を、有志のコントリビュータが
迷わず読めるように地図にしたものです。言語の仕様は `docs/SPEC-1.0*.md`、使い方は `docs/USAGE-1.0*.md`、拡張の手順は
`docs/CONTRIBUTING.md` にあります。

## 1. 処理の流れ

```
ソース (.fsc / .rs)
  │ lexer.rs        字句（' は無い。0.1 専用の字句は F2900）
  │ reframe.rs      自動リフレーミング（#![reframing(rust)] のときだけ: ふつうの Rust 構文 → Fascon）
  │ modules.rs      import の展開（lib/ と stdlib.rs の埋め込みライブラリ）
  │ prescan.rs      1 周目: トップレベルの名前だけを先に登録（宣言の順序に縛られない）
  │ parser.rs       2 周目: 構文木（ast.rs）。文脈依存キーワード（arena 系・irq・syscall・spe_arena ほか）はここで読む
  │ resolve.rs      `@` の無い名前をリージョン参照へ
  │ sema.rs         型推論・アリーナの着色・メソッドと組み込みの型・宣言の検査（types.rs の Tables を作る）
  │ flow.rs         効果の計算（compute_effects）と、移動・初期化・借用・世代検査と境界検査の静的消去（Flow）
  │ universal.rs    ユニバーサル OS 拡張の静的検査（Sleep 効果・rcu_read・atomic・#[trap]）
  │ secret.rs       暗号モードの #[secret] の追跡
  │ context.rs      実行ルートと文脈（割り込み・タスク・critical: F2601 / F2603）
  │ hpc.rs          --target hpc の管理コア / 計算コアの検査（F3901〜F3903・F3910）
  │ escape.rs       コールバックの参照のエスケープ解析（F0520）
  │ codegen*.rs     読みやすい C11（下の §2）
  │ codegen_cpp.rs  --emit-cpp のときだけ: できた C を C++17 / C++20 の形へ（§8）
  │ strict.rs       --emit-strict-fascon（機能安全の審査用の厳格形）
  ▼
build/<名前>.fascon.c + fascon2_rt.h（runtime/fascon2_rt.h を埋め込んだもの。--emit-cpp では <名前>.fascon.cpp）
```

入口は `driver.rs` の `compile_opts` です。`main.rs` はコマンド（build・check・explain・fix・regions・dict・run・qemu・bios・
bsp・lsp・doctor・stack・pkg）を読み分けるだけで、診断の文言（日英）は `diag.rs`、辞書・解説・自動修正のデータは
`data/*.json`（`data.rs`・`dict.rs`・`fixrules.rs` が読む）にあります。

## 2. C の生成（`src/codegen*.rs`）

2026-12 に、1 万行を超えていた `src/codegen.rs` を役割ごとのファイルに分けました（中身は移しただけで、生成 C は 1 バイトも
変わらない: `python3 tools/compare_c.py` の 11 のモードで確認）。どのファイルも同じ `impl<'a, 'p> Cg<'a, 'p>` の続きで、
`codegen.rs` の子のモジュール（`#[path = "codegen_xxx.rs"] mod xxx;`）です。子は親の非公開の項目（Cg のフィールド・補助の型・
関数）をそのまま使え、子へ移したメソッドは `pub(super)` にしてあります。

| ファイル | 受け持ち |
| --- | --- |
| `codegen.rs` | 中心。`Cg` の構造体・`CgOpts`・`CgReport`、列の補助の型、`generate`（ファイル全体を書き出す順序: プロファイルの #define → 構造体 → アリーナと列 → 関数 → 登録簿）、名前の付け方（`mangle`・`res_name`）、小さな補助関数 |
| `codegen_ir.rs` | 文と式の C への下ろし: 関数本体（2 回のパス）・ブロック・let・代入・制御（if / match / ループ）・値と場所（`val` / `lv`）・呼び出し・組み込み・メソッド（`method`）・有効範囲の出口の後始末 |
| `codegen_mono.rs` | 型ごとの C の形（単相化）: C の型名（`cty`）・構造体・Option と own の形・解放と複製の関数（glue）・ゼロ初期化・定数の初期化子・構造体と own のリテラル |
| `codegen_soa.rs` | 列（SoA）: 写しの列・集計の列・ビット列・鍵の列の計画と生成、`for id in @a` の集計の走査、条件付き一括更新（Masked Column RMW） |
| `codegen_tsoa.rs` | 完全列化（True SoA）・非時間的ストア・書き込みの多いフィールドの除外 |
| `codegen_kernel.rs` | リージョンと OS・装置の層: アリーナ・バンプ・タスク・MMIO・I/O ポートの表、EL0 との境界とシステムコール、ユニバーサル OS 拡張（プロセス表・マガジン・RCU・catch_fault・アセンブリの境界）、アクセラレータ（gpu_arena・qpu_arena・spe_arena・photonic_arena・quantum_arena） |
| `codegen_gc.rs` | fascon-gc（gc_arena）の根・型記述子・回収点 |
| `codegen_cpp.rs` | `--emit-cpp`: できあがった C を最後に C++17 / C++20 の形へ書き換える 9 種類（`generate` の最後で `CgOpts::emit_cpp` のときだけ呼ぶ。テキストからテキストへの関数で、`Cg` にも C の生成の論理にも触れない。§8） |

新しいメソッドを足すときは、受け持ちの合うファイルに `pub(super) fn` で書きます。`codegen.rs` に戻す必要はありません。

## 3. 実行層（runtime と BSP）

- `runtime/fascon2_rt.h`: 生成 C が `#include` する唯一のヘッダー。世代つきの表・own の領域・ラッチ・列の走査関数、
  そして装置の層（`f20_gpu_*`・`f20_qpu_*`・`f20_spe_*`・`f20_accel_*`）を持ちます。装置への道は `fascon_plat_*` の
  フックだけで、runtime はスレッドを作らず、隠れた malloc もしません（表・コマンドの列・空きスロットの管理表・ローカル
  ストアはすべて大きさがコンパイル時に決まる静的な配列）。
- `include/fascon_accel_abi.h`: 光・量子・Cell-SPE の共通プラグイン ABI（有志がコンパイラを変えずに計算エンジンを差し替える
  ためのヘッダー）。
- `bsp/host/fascon2_plat_host.c`: `fascon run` が一緒にビルドする PC の実装（OS のスレッド・QPU / 光のシミュレータ・
  仮想 SPE のワーカー・共有ライブラリの読み込み）。`bsp/qemu-virt-aarch64/` などはベアメタルの実装です。

## 4. 検査と品質ゲート

| 道具 | 確かめること |
| --- | --- |
| `python3 tools/compare_c.py` | 既存のプログラム（`examples/`・`tests/`）の生成 C が、記録した基準（`tests/golden_c.json`、リリースした 1.0.0 で記録）と 11 のモードで 1 バイトも違わない（注釈と空白を除く） |
| `python3 tests/run_tests.py [--qemu]` | エラーのテスト（`tests/err`）・実行のテスト（`tests/ok`）・装置の層・32 ビット・暗号・厳格形の往復・QEMU |
| `python3 tools/sync_dictionary.py` / `check_dictionary.py` | 診断の番号が `data/dictionary.json`（日英）・`rules.json`・`fixes.json` に揃っている |
| `python3 tools/cross_check.py` | ARMv7 / MIPS64 / RISC-V64 でのコンパイルとリンク |
| `python3 tools/cpp_bridge.py <定義> --check` | C++ のブリッジの生成物（`examples/cpp_interop/`・`tests/cpp_bridge/`）が最新（コンパイラとは独立の道具。§8） |
| `cargo test` | 単体テスト: `codegen_cpp.rs` の書き換えと、Fascon のソースからは届かない F3602 の守り、`fixrules`・`lsp`・`toml`・`qemu`（zlib） |

## 5. 新しい機能を足すときの道筋（例: 新しいアリーナの種類）

1. `lexer.rs` / `prescan.rs` / `parser.rs`: 文脈依存キーワードとして読む（既存の名前と衝突させない）。`ast.rs` の
   `ArenaDef` に印を足す。
2. `types.rs` / `sema.rs`: 型（`Ty`）・メソッド（`MethodKind`）・宣言の検査。診断は `Diag::error("F....", ..)` で日英を書く。
3. `flow.rs`: 移動専用のハンドルなら、移動・借用・有効範囲の出口の後始末（`needs_drop`）。
4. `codegen_kernel.rs` と `runtime/fascon2_rt.h`: 表と装置の層。`fascon_plat_*` のフックの外へは出ない。
5. `strict.rs`・`driver.rs`（`fascon regions`）・`pkg.rs`（安全性ラベル）・`lsp.rs` は多くの場合そのまま動きます。
6. `data/*.json` に番号を足し、`tools/sync_dictionary.py` と `tools/check_dictionary.py` を通す。
7. `tests/ok`・`tests/err`・`tests/run_tests.py` にテストを足し、`tools/compare_c.py` で既存の C が変わらないことを確かめる。

## 6. 加速器の道筋（spe_arena・photonic_arena・quantum_arena、2026-12）

仕様は `docs/SPEC-1.0-ACCEL.ja.md`。1 つの機能がどのファイルを通るかの例として:

| 段 | ファイル | していること |
| --- | --- | --- |
| 字句・構文 | `prescan.rs`・`parser.rs`・`ast.rs` | `spe_arena` / `photonic_arena` / `quantum_arena` を項目の先頭の `名前 @x:` の形でだけキーワードとして読む。`#[local_store(N)]`・`#[spe_kernel]`、トップレベルの文 `@x.bind_spe(@s);`。`ArenaDef` の印（spe・photonic・quantum・local_store） |
| 型 | `types.rs` | 新しい型は足さず、`SpeBuf` / `SpeFence` は `Ty::GpuBuf` / `GpuFence`（spe の印）、`OptMode` / `OptBus` / `OptFence` と quantum_arena のハンドルは `Ty::Qubit` / `QReg` / `QpuFence`（photonic・quantum の印）を使い回す。`accel()` = 光か量子 |
| 意味 | `sema.rs` | メソッドを `MethodKind`（`SpeDispatch`・`AccelElem`・`AccelBindSpe`・`OptHomodyne` など）へ。素子とゲートの表 `OPT_ELEMS`・`QUANTUM_GATE1_IDS` / `QUANTUM_GATE2_IDS`、F2710〜F2735 の検査、カーネルの純粋さ（F2712） |
| 流れ | `flow.rs` | 移動専用のハンドル（F0382・F0499）、有効範囲の出口の後始末（quench / reset と F2724 / F2734。合流は「持っているかもしれない」の和） |
| 文脈 | `universal.rs`・`context.rs`・`hpc.rs` | `reclaim_wait` の Sleep 効果（F2603）、`critical` / `irq` / `rcu_read` / `atomic` の中のフラッシュ（F3911）、計算コアから届く操作（F3910） |
| C | `codegen_kernel.rs`・`codegen_ir.rs` | 表ごとの静的なコマンドの列・ビットマップ・ローカルストアのレーン・カーネルごとの DMA の踏み台。出口の自動の返却が関数の最後の文なら省く（厳格形の明示の文と同じ C にするため） |
| 実行層 | `runtime/fascon2_rt.h`・`include/fascon_accel_abi.h` | `f20_spe_*`・`f20_accel_*` とスタブ。装置へは 9 つのフックだけ |
| PC | `bsp/host/fascon2_plat_host.c` | 仮想 SPE の溜まり・動的なセル分割・Fock / コヒーレントのエンジン・タイリング・プラグインの読み込み。`qemu.rs` が `-pthread` / `-ldl` を足し、`main.rs` が `<名前>.accel.c` を一緒にビルドする |
| 報告 | `driver.rs`・`strict.rs`・`pkg.rs` | `fascon regions` の節（`accel_summary`・`mvm_tile_plan`）、厳格形（`accel_desugar`・`accel_releases`）、安全性のラベル |
| データ | `data/*.json`・`src/stdlib.rs`・`lib/quantum/`・`lib/photonic/` | 辞書・解説・修正と、組み込みのライブラリ |

## 7. seq の道筋（2026-12）

仕様は `docs/SPEC-1.0-SEQ.ja.md`。seq は新しい実行時の仕組みを足さず、構文解析の終わりにふつうの関数へ脱糖衣する:

| 段 | ファイル | していること |
| --- | --- | --- |
| 字句・事前走査・モジュール | `lexer.rs`・`prescan.rs`・`modules.rs` | `seq 名前(` を 1.0 の印（0.1 のエンジンへ送らない）・関数の名前・モジュールの名前の付け替えの対象にする |
| 構文と脱糖衣 | `parser.rs`・`seq.rs` | `parse_seq` がステップを読み、`lower_seqs` が構造体・表・static のそろった所で状態の場所を決め（`*st`・`j.step`・`表[id].step`）、番号（F2910・F2911）・行き先（F2912）・ステップ 0 からの幅優先の到達（F2913・F2914）を検査し、`match 状態 { K => { ..; false } .., 完了 => true, _ => false }` と `next` / `done` のブロックを作る。`Program.seqs`・`seq_matches`・`seq_jumps` に記録 |
| 意味・流れ・文脈 | `sema.rs` ほか | 変更なし（ふつうの関数として型・移動・効果・F0515・F2603・スタックを検査。`#[seq_state]` だけ受け付ける） |
| C | `codegen_ir.rs`・`codegen.rs` | `seq_matches` の match を `switch` にし（`lower_seq_switch`）、default はコミット点のあとパニック 0x0017。番号に使った static は `FASCON_MAYBE_UNUSED` |
| 報告 | `driver.rs`・`strict.rs` | regions の seq の節（`seq_summary`）、厳格形は `seq_jumps` から `next` / `done` を書き戻して seq の形のまま |

## 8. C++ との相互運用の道筋（2026-12）

使い方と保証は `docs/CPP-INTEROP.ja.md`。2 つの道具は、どちらも C の生成の論理の外にあります:

| 段 | ファイル | していること |
| --- | --- | --- |
| 旗と印 | `main.rs`・`driver.rs` | `--emit-cpp` と `// fascon-emit: cpp`（`emit_directive`）を `driver::Opts::emit_cpp` → `CgOpts::emit_cpp` へ。0.1 のエンジンへは送らない。出力は `<名前>.fascon.cpp`。`fascon qemu` / `bios` / `stack` と像は C の出力からなので断る |
| 書き換え | `codegen_cpp.rs` | C の字句を失わずに読み（注釈・文字列・前処理の行はそのまま）、括弧を対応させ、9 種類だけ書き換える: C11 の綴り、複合リテラル、`&(T){..}`、指示付き初期化子の抜け（構造体の並びは生成 C と実行層のヘッダーから読む）、最上位の項目の `extern "C"`、static const の前方宣言、C++ のキーワードの名前、配列の指示子、`\|` の評価順。確かめられない形は `CgReport::cpp_error` → F3602 |
| 実行層 | `runtime/fascon2_rt.h` | C++ の分岐はすべて `__cplusplus` の中（C の字句の並びは前と同じ）: noreturn・`F20_STATIC_ASSERT`・`F20_ALIGNAS`・`F20_LIT`・`_Generic` の代わりの多重定義（`extern "C++"`）・`f20_cxx_tmp`・ヘッダー全体の `extern "C"` |
| PC | `qemu.rs` | `build_host_cpp`: C++ の形は C++ コンパイラ、`fascon2_plat_host.c` と隣の `.c` は C コンパイラ、リンクは C++ コンパイラ（C の `build_host_as` は変えない） |
| 境界 | `sema.rs`・`universal.rs` | `extern "C"` の取り込みの引数に呼び出しの間だけのビュー（`&[u8]`・`&[T; N]`・`&T`）と `f32` / `f64`（F3601）、`#[stable_abi]` の `f32` / `f64`（F3502）。C の形はふつうの参照の引数と同じ（`f20_slice_t *` / `T *`）なので、コード生成は変えていない |
| 呼び戻し（正誤表 6） | `types.rs`・`flow.rs`・`codegen.rs`・`stack.rs` | `extern "C"` の取り込み（`FnInfo::may_call_back`）は、公開の `extern "C"` の関数すべてを呼び出し先に持つ（`compute_effects` の `callback_exports`）。そのため効果の衝突（F2502、C の関数と公開の関数を名指し）・生存証明の失効・`fascon stack` の積み上げ（`CgReport::c_callbacks` → `analyse_roots`）がそのまま効く。公開の関数のないプログラムは何も変わらない |
| ブリッジ | `tools/cpp_bridge.py`・`data/cpp_bridge_types.json` | コンパイラと独立の Python の道具。C++ のヘッダーを読み、スロット表のグルー（`.cpp`）と `arena @cpp_<Class>: u32[N]` の Fascon のモジュール（`.fsc`）を作る |
| データ | `data/dictionary.json`・`data/rules.json` | `extern "C"`・`#[stable_abi]`・F2502 の項目の更新、`--emit-cpp` と `tools/cpp_bridge.py` の項目（F3602） |

## 9. catch_fault の局所回復と --target cluster の道筋（2026-12）

仕様は `docs/SPEC-1.0-RECOVERY.ja.md` と `docs/SPEC-1.0-CLUSTER.ja.md`。字句・構文・AST（`lexer.rs`・`parser.rs`・`ast.rs`）は変えていません:

| 段 | ファイル | していること |
| --- | --- | --- |
| 局所回復の範囲 | `flow.rs`・`codegen_kernel.rs` | `flow::block_effects` が区間（と呼び先の推移的な効果）の確保を返し、`catch_bumps` がバンプのアリーナを、`catch_frame` がフレームの own を選ぶ。`lower_catch` は入口で印を取り、区間のスコープを最後のコミット点の前に閉じ、ラベルで `f20_bump_rollback`・`fascon_frame_release`・`f20_fault_recovered` を出す（巻き戻すものが無ければ 1.0.0 と同じ C） |
| エラーの道の解放 | `codegen_ir.rs`・`codegen.rs` | `CatchRec` が区間のローカル（`note_catch_drop`）と渡しかけの一時値（`pend_drop` → `commit_temps`）を持ち、コミット点の異常の枝で `emit_temp_drops` と `emit_drops_from` が 1 回ずつ解放する |
| 断る場所 | `universal.rs` | `catch_bounds`（字句の上の critical・`critical_reach` が求める critical から届く関数・shared のアリーナへの書き込み）→ F3107 |
| フック | `runtime/fascon2_rt.h`・`include/fascon_fault_hook.h`・`main.rs` | `FASCON2_FAULT_RECOVERY` のもとの型と弱い既定、`fascon run` の `<名前>.fault.c` |
| ターゲット | `target.rs`・`main.rs`・`driver.rs`・`board.rs` | `cluster_of_spec`・`// fascon-target:`・board.toml の `[spe] transport` → `Opts::cluster` → `CgOpts::cluster` |
| 生成 C | `codegen.rs`・`codegen_kernel.rs` | spe_arena を使うときだけ `FASCON2_SPE_CLUSTER` と `fascon_spe_kernel_table`（DMA の踏み台・チャンクの大きさ・ローカルストア・並び） |
| PC の層 | `bsp/host/fascon2_plat_host.c` | カーネルの番号の表、ノードのプロセス / スレッド、送りと受けのスレッド、ダブルバッファリング、bind_spe のタイルの詰め方（量子・光）、`FASCON_SPE_LIB` のクラスタのプラグイン（`fascon_spe_cluster_attach` / `node_main`） |
| 報告とラベル | `driver.rs`・`pkg.rs` | regions の catch_fault の行とクラスタの行、パッケージの「Cluster offload」と「native C」の理由 |

---

<a id="english"></a>

## English

This document maps the inside of the Fascon 1.0 compiler `fascon` (version still 1.0.0; written in Rust with no external
crates) for contributors. The language is specified in `docs/SPEC-1.0*.md`, usage is in `docs/USAGE-1.0*.md`, and how to
extend Fascon is in `docs/CONTRIBUTING.md`.

### 1. Pipeline

```
source (.fsc / .rs)
  │ lexer.rs        tokens (there is no '; 0.1-only tokens are F2900)
  │ reframe.rs      automatic reframing (only with #![reframing(rust)]: plain Rust syntax → Fascon)
  │ modules.rs      import expansion (lib/ and the libraries embedded in stdlib.rs)
  │ prescan.rs      pass 1: register top-level names first (declaration order does not matter)
  │ parser.rs       pass 2: the syntax tree (ast.rs); contextual keywords (the arena family, irq, syscall, spe_arena, ...)
  │ resolve.rs      bare names become region references
  │ sema.rs         type inference, arena colouring, methods and builtins, declaration checks (builds Tables in types.rs)
  │ flow.rs         effects (compute_effects) and moves, initialization, borrows, static elision of generation and
  │                 bounds checks (Flow)
  │ universal.rs    universal-OS checks (the Sleep effect, rcu_read, atomic, #[trap])
  │ secret.rs       #[secret] tracking in crypto mode
  │ context.rs      execution roots and contexts (interrupts, tasks, critical: F2601 / F2603)
  │ hpc.rs          --target hpc management / compute core checks (F3901–F3903, F3910)
  │ escape.rs       escape analysis of references given to callbacks (F0520)
  │ codegen*.rs     readable C11 (section 2)
  │ codegen_cpp.rs  with --emit-cpp only: the finished C rewritten into its C++17 / C++20 form (section 8)
  │ strict.rs       --emit-strict-fascon (the strict form for functional-safety review)
  ▼
build/<name>.fascon.c + fascon2_rt.h (runtime/fascon2_rt.h, embedded in the executable; <name>.fascon.cpp with --emit-cpp)
```

The entry point is `compile_opts` in `driver.rs`. `main.rs` only dispatches commands (build, check, explain, fix, regions,
dict, run, qemu, bios, bsp, lsp, doctor, stack, pkg). Diagnostic texts (Japanese and English) go through `diag.rs`; the
dictionary, explanations and quick fixes are data in `data/*.json` (read by `data.rs`, `dict.rs` and `fixrules.rs`).

### 2. C generation (`src/codegen*.rs`)

In December 2026 the 10,000-line `src/codegen.rs` was split by responsibility (code was moved, not changed: the generated
C is identical to the byte in all 11 modes of `python3 tools/compare_c.py`). Every file continues the same
`impl<'a, 'p> Cg<'a, 'p>` and is a child module of `codegen.rs` (`#[path = "codegen_xxx.rs"] mod xxx;`). Children see the
private items of the parent (the fields of Cg, helper types and functions); moved methods are `pub(super)`.

| File | Responsibility |
| --- | --- |
| `codegen.rs` | The hub: the `Cg` struct, `CgOpts`, `CgReport`, column helper types, `generate` (the order of the output file: profile #defines → structs → arenas and columns → functions → registries), naming (`mangle`, `res_name`) and small helpers |
| `codegen_ir.rs` | Lowering statements and expressions: function bodies (two passes), blocks, let, assignment, control flow (if / match / loops), values and places (`val` / `lv`), calls, builtins, methods (`method`), clean-up at scope exits |
| `codegen_mono.rs` | Per-type C shapes (monomorphization): C type names (`cty`), structs, Option and own layouts, drop and clone glue, zero initialization, constant initializers, struct and own literals |
| `codegen_soa.rs` | Columns (SoA): planning and emitting mirrored, aggregate, bit and key columns, the reduction scans of `for id in @a`, masked column RMW |
| `codegen_tsoa.rs` | True SoA, non-temporal stores and the exclusion of write-heavy fields |
| `codegen_kernel.rs` | Regions and the OS / device layer: arena, bump, task, MMIO and I/O-port tables, the EL0 boundary and system calls, the universal-OS extension (process tables, magazines, RCU, catch_fault, the assembly boundary), and accelerators (gpu_arena, qpu_arena, spe_arena, photonic_arena, quantum_arena) |
| `codegen_gc.rs` | fascon-gc (gc_arena): roots, type descriptors, collection points |
| `codegen_cpp.rs` | `--emit-cpp`: the nine kinds of rewrite that turn the finished C into the C++17 / C++20 form (called at the end of `generate` only when `CgOpts::emit_cpp` is set; text-to-text functions that touch neither `Cg` nor the C generation logic; section 8) |

Add new methods to the file whose responsibility fits, as `pub(super) fn`; nothing has to move back into `codegen.rs`.

### 3. Run-time layer (runtime and BSPs)

- `runtime/fascon2_rt.h`: the only header the generated C includes: generation-tagged tables, own regions, the latch,
  column scan kernels, and the device layer (`f20_gpu_*`, `f20_qpu_*`, `f20_spe_*`, `f20_accel_*`). Devices are reached
  only through `fascon_plat_*` hooks; the runtime never creates threads and never calls a hidden malloc (tables, command
  queues, free-slot tables and local stores are static arrays whose sizes are fixed at compile time).
- `include/fascon_accel_abi.h`: the common plugin ABI for photonic, quantum and Cell-SPE engines (lets contributors swap
  engines without changing the compiler).
- `bsp/host/fascon2_plat_host.c`: the PC implementation built by `fascon run` (OS threads, the QPU / photonic simulators,
  virtual SPE workers, shared-library loading). `bsp/qemu-virt-aarch64/` and the others are bare-metal implementations.

### 4. Checks and quality gates

| Tool | What it checks |
| --- | --- |
| `python3 tools/compare_c.py` | the generated C of existing programs (`examples/`, `tests/`) is identical to the byte to the recorded baseline (`tests/golden_c.json`, recorded with the released 1.0.0) in 11 modes (comments and whitespace aside) |
| `python3 tests/run_tests.py [--qemu]` | error tests (`tests/err`), run tests (`tests/ok`), device layers, 32-bit targets, cryptography, the strict-form round trip, QEMU |
| `python3 tools/sync_dictionary.py` / `check_dictionary.py` | every diagnostic code is in `data/dictionary.json` (Japanese and English), `rules.json` and `fixes.json` |
| `python3 tools/cross_check.py` | compiling and linking for ARMv7 / MIPS64 / RISC-V64 |
| `python3 tools/cpp_bridge.py <definition> --check` | the C++ bridge outputs (`examples/cpp_interop/`, `tests/cpp_bridge/`) are current (a tool independent of the compiler; section 8) |
| `cargo test` | unit tests: the rewrite of `codegen_cpp.rs` and the F3602 guard that Fascon source cannot reach; `fixrules`, `lsp`, `toml`, `qemu` (zlib) |

### 5. Adding a feature (example: a new kind of arena)

1. `lexer.rs` / `prescan.rs` / `parser.rs`: read it as a contextual keyword (never clash with existing names); add a flag
   to `ArenaDef` in `ast.rs`.
2. `types.rs` / `sema.rs`: types (`Ty`), methods (`MethodKind`), declaration checks; diagnostics are
   `Diag::error("F....", ..)` with Japanese and English text.
3. `flow.rs`: for move-only handles, moves, borrows and the clean-up at scope exits (`needs_drop`).
4. `codegen_kernel.rs` and `runtime/fascon2_rt.h`: tables and the device layer, never beyond the `fascon_plat_*` hooks.
5. `strict.rs`, `driver.rs` (`fascon regions`), `pkg.rs` (safety labels) and `lsp.rs` usually work unchanged.
6. Add the codes to `data/*.json` and pass `tools/sync_dictionary.py` and `tools/check_dictionary.py`.
7. Add tests to `tests/ok`, `tests/err` and `tests/run_tests.py`, and confirm with `tools/compare_c.py` that existing C
   does not change.

### 6. The accelerator path (spe_arena, photonic_arena, quantum_arena, December 2026)

The specification is `docs/SPEC-1.0-ACCEL.md`. As an example of the files one feature goes through:

| Stage | Files | What happens |
| --- | --- | --- |
| Tokens and syntax | `prescan.rs`, `parser.rs`, `ast.rs` | `spe_arena` / `photonic_arena` / `quantum_arena` are keywords only at the start of an item in the form `name @x:`; `#[local_store(N)]`, `#[spe_kernel]` and the top-level statement `@x.bind_spe(@s);`; flags on `ArenaDef` (spe, photonic, quantum, local_store) |
| Types | `types.rs` | No new types: `SpeBuf` / `SpeFence` reuse `Ty::GpuBuf` / `GpuFence` (with the spe flag), `OptMode` / `OptBus` / `OptFence` and the quantum_arena handles reuse `Ty::Qubit` / `QReg` / `QpuFence` (with the photonic / quantum flags); `accel()` = photonic or quantum |
| Semantics | `sema.rs` | Methods become `MethodKind` values (`SpeDispatch`, `AccelElem`, `AccelBindSpe`, `OptHomodyne`, ...); the element and gate tables `OPT_ELEMS`, `QUANTUM_GATE1_IDS` / `QUANTUM_GATE2_IDS`; the checks F2710–F2735 and kernel purity (F2712) |
| Flow | `flow.rs` | Move-only handles (F0382, F0499) and the clean-up at scope exits (quench / reset with F2724 / F2734; a join takes the union of "may still hold") |
| Contexts | `universal.rs`, `context.rs`, `hpc.rs` | The Sleep effect of `reclaim_wait` (F2603), flushes inside `critical` / `irq` / `rcu_read` / `atomic` (F3911), operations reached from compute cores (F3910) |
| C | `codegen_kernel.rs`, `codegen_ir.rs` | Static command queues, bitmaps and local-store lanes per table, one DMA trampoline per kernel; an automatic give-back that is the last statement of a function is skipped (so the explicit statement of the strict form gives the same C) |
| Runtime | `runtime/fascon2_rt.h`, `include/fascon_accel_abi.h` | `f20_spe_*`, `f20_accel_*` and the stubs; devices only through the nine hooks |
| PC | `bsp/host/fascon2_plat_host.c` | The virtual-SPE pool, dynamic cell partitioning, the Fock / coherent engine, tiling and plugin loading; `qemu.rs` adds `-pthread` / `-ldl` and `main.rs` builds `<name>.accel.c` along |
| Reports | `driver.rs`, `strict.rs`, `pkg.rs` | The regions section (`accel_summary`, `mvm_tile_plan`), the strict form (`accel_desugar`, `accel_releases`), the safety label |
| Data | `data/*.json`, `src/stdlib.rs`, `lib/quantum/`, `lib/photonic/` | Dictionary, explanations and fixes, and the built-in libraries |

### 7. The seq path (December 2026)

The specification is `docs/SPEC-1.0-SEQ.md`. seq adds no run-time machinery; it is desugared into an ordinary function at the end of parsing:

| Stage | Files | What happens |
| --- | --- | --- |
| Tokens, pre-scan, modules | `lexer.rs`, `prescan.rs`, `modules.rs` | `seq name(` is a 1.0 marker (never sent to the 0.1 engine), a function name and a target of module renaming |
| Syntax and desugaring | `parser.rs`, `seq.rs` | `parse_seq` reads the steps; `lower_seqs`, once structs, tables and statics are known, decides the state place (`*st`, `j.step`, `table[id].step`), checks numbers (F2910, F2911), targets (F2912) and breadth-first reachability from step 0 (F2913, F2914), and builds `match state { K => { ..; false } .., done => true, _ => false }` with blocks for `next` / `done`; recorded in `Program.seqs`, `seq_matches`, `seq_jumps` |
| Semantics, flow, contexts | `sema.rs` and others | Unchanged (types, moves, effects, F0515, F2603 and the stack are checked as for any function; only `#[seq_state]` is accepted) |
| C | `codegen_ir.rs`, `codegen.rs` | The match of `seq_matches` becomes a `switch` (`lower_seq_switch`); default commits the latch, then panic 0x0017; statics used as numbers get `FASCON_MAYBE_UNUSED` |
| Reports | `driver.rs`, `strict.rs` | The seq section of regions (`seq_summary`); the strict form writes `next` / `done` back from `seq_jumps` and keeps the seq form |

### 8. The C++ interop path (December 2026)

Usage and guarantees are in `docs/CPP-INTEROP.md`. Both tools sit outside the C generation logic:

| Stage | Files | What happens |
| --- | --- | --- |
| Flag and marker | `main.rs`, `driver.rs` | `--emit-cpp` and `// fascon-emit: cpp` (`emit_directive`) reach `driver::Opts::emit_cpp` → `CgOpts::emit_cpp`; never sent to the 0.1 engine; the output is `<name>.fascon.cpp`; `fascon qemu` / `bios` / `stack` and images come from the C output, so they refuse it |
| Rewrite | `codegen_cpp.rs` | Reads C tokens losslessly (comments, strings and preprocessor lines are kept), pairs brackets and applies nine kinds of rewrite only: C11 spellings, compound literals, `&(T){..}`, members left out of designated initializers (struct layouts are read from the generated C and the runtime header), `extern "C"` on top-level items, forward declarations of static consts, names spelled like C++ keywords, array designators, the evaluation order of `\|`. Shapes it cannot verify give `CgReport::cpp_error` → F3602 |
| Runtime | `runtime/fascon2_rt.h` | Every C++ branch is under `__cplusplus` (the C token stream is unchanged): noreturn, `F20_STATIC_ASSERT`, `F20_ALIGNAS`, `F20_LIT`, overloads instead of `_Generic` (in `extern "C++"`), `f20_cxx_tmp`, `extern "C"` over the whole header |
| PC | `qemu.rs` | `build_host_cpp`: the C++ form through the C++ compiler, `fascon2_plat_host.c` and the neighbouring `.c` files through the C compiler, linked by the C++ compiler (the C `build_host_as` is unchanged) |
| Boundary | `sema.rs`, `universal.rs` | Call-scoped views (`&[u8]`, `&[T; N]`, `&T`) and `f32` / `f64` for parameters of `extern "C"` imports (F3601), `f32` / `f64` in `#[stable_abi]` (F3502). In C they are ordinary reference parameters (`f20_slice_t *` / `T *`), so code generation is unchanged |
| Calls back (errata item 6) | `types.rs`, `flow.rs`, `codegen.rs`, `stack.rs` | An `extern "C"` import (`FnInfo::may_call_back`) has every exported `extern "C"` function as a callee (`callback_exports` in `compute_effects`), so effect conflicts (F2502, naming the C function and the exported one), the expiry of liveness proofs and the frames of `fascon stack` (`CgReport::c_callbacks` → `analyse_roots`) apply as they are. Programs without exported functions are unaffected |
| Bridge | `tools/cpp_bridge.py`, `data/cpp_bridge_types.json` | A Python tool independent of the compiler: reads C++ headers and makes the slot-table glue (`.cpp`) and the Fascon module (`.fsc`) with `arena @cpp_<Class>: u32[N]` |
| Data | `data/dictionary.json`, `data/rules.json` | Updated `extern "C"`, `#[stable_abi]` and F2502 entries, entries for `--emit-cpp` and `tools/cpp_bridge.py` (F3602) |

### 9. The catch_fault local recovery and --target cluster paths (December 2026)

The specifications are `docs/SPEC-1.0-RECOVERY.md` and `docs/SPEC-1.0-CLUSTER.md`. Tokens, syntax and the AST (`lexer.rs`, `parser.rs`, `ast.rs`) are unchanged:

| Stage | Files | What happens |
| --- | --- | --- |
| What a section rolls back | `flow.rs`, `codegen_kernel.rs` | `flow::block_effects` gives the allocations of the section (with the transitive effects of its callees); `catch_bumps` picks the bump arenas and `catch_frame` the frame owns. `lower_catch` takes marks at the entry, closes the section scope before the last commit point and emits `f20_bump_rollback`, `fascon_frame_release` and `f20_fault_recovered` at the label (the C of 1.0.0 when there is nothing to roll back) |
| Drops on the error path | `codegen_ir.rs`, `codegen.rs` | `CatchRec` holds the locals of the section (`note_catch_drop`) and the temporaries not yet handed to a call (`pend_drop` → `commit_temps`); the fault branch of a commit point drops each once with `emit_temp_drops` and `emit_drops_from` |
| Refusals | `universal.rs` | `catch_bounds` (lexically in critical, functions reachable from critical found by `critical_reach`, writes to shared arenas) → F3107 |
| Hook | `runtime/fascon2_rt.h`, `include/fascon_fault_hook.h`, `main.rs` | The types and the weak default under `FASCON2_FAULT_RECOVERY`; `<name>.fault.c` in `fascon run` |
| Target | `target.rs`, `main.rs`, `driver.rs`, `board.rs` | `cluster_of_spec`, `// fascon-target:`, `[spe] transport` of board.toml → `Opts::cluster` → `CgOpts::cluster` |
| Generated C | `codegen.rs`, `codegen_kernel.rs` | Only with spe_arena: `FASCON2_SPE_CLUSTER` and `fascon_spe_kernel_table` (DMA trampoline, chunk size, local store, layout) |
| PC layer | `bsp/host/fascon2_plat_host.c` | The kernel-number table, node processes / threads, sender and receiver threads, double buffering, the tilers of bind_spe (quantum, photonic), cluster plugins through `FASCON_SPE_LIB` (`fascon_spe_cluster_attach` / `node_main`) |
| Reports and labels | `driver.rs`, `pkg.rs` | The catch_fault and cluster lines of regions; the "Cluster offload" and "native C" reasons of package labels |
