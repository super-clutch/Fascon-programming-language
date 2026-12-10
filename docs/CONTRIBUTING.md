# Extending Fascon without changing the compiler / コンパイラを変えずに Fascon を広げる

**English** | [日本語](#日本語)

This is the guide for three kinds of extension that need no change to `src/`: plugins for the common accelerator ABI, libraries written in Fascon, and the JSON dictionaries. The policy of the project (pull requests, forks, the license) is in the root [CONTRIBUTING.md](../CONTRIBUTING.md); board packages are in sections 6 and 7 of [SPEC-1.0-UNIVERSAL.md](SPEC-1.0-UNIVERSAL.md). The language side of the accelerators is [SPEC-1.0-ACCEL.md](SPEC-1.0-ACCEL.md).

## 1. Plugins for the common ABI (`include/fascon_accel_abi.h`)

A plugin is a shared library (.so / .dylib / .dll) that `fascon run` loads at run time. It can put a photonic or quantum device SDK, an FPGA controller, a distributed (MPI) engine or your own simulator behind `photonic_arena`, `quantum_arena` and `spe_arena`, and the programs do not change.

### 1.1 Start from the template

```text
cp examples/accel_plugin_stub.c my_accel.c
cc -shared -fPIC -O2 -Iinclude -o libmy_accel.so my_accel.c                      # Linux
cc -shared -fPIC -O2 -Iinclude -o libmy_accel.dylib my_accel.c                   # macOS
x86_64-w64-mingw32-gcc -shared -O2 -Iinclude -o my_accel.dll my_accel.c          # Windows
FASCON_QPU_LIB=./libmy_accel.so fascon run my_circuit.fsc       # quantum_arena
FASCON_PHOTONIC_LIB=./libmy_accel.so fascon run my_optics.fsc   # photonic_arena
FASCON_SPE_LIB=./libmy_accel.so fascon run my_cells.fsc         # spe_arena
```

The template is a small classical device you can test (qubits are bits that only permutation gates change, optical modes are photon counts, SPE dispatches run in place); replace the places marked "replace here". `FASCON_STUB_TRACE=1` prints the commands it receives. `tests/accel/plugin.fsc` shows the difference between the built-in engine and the template.

### 1.2 What the host calls

| Library | Functions the host looks up | Called when |
| --- | --- | --- |
| `FASCON_PHOTONIC_LIB` (domain 1), `FASCON_QPU_LIB` (domain 2) | `fascon_accel_plugin_abi_version`, `fascon_plat_accel_init`, `fascon_plat_accel_flush_batch`, `fascon_plat_accel_release_range` | `init` once per table (its number and capacity); `flush_batch` with the queued commands at reads, waits and full queues; `release_range` when channels are freed |
| `FASCON_SPE_LIB` (domain 3) | `fascon_accel_plugin_abi_version`, `fascon_plat_spe_dispatch`, `fascon_plat_spe_poll`, `fascon_plat_spe_wait` | one `dispatch` per chunk sent to an SPE; `poll` by `reclaim`, `wait` by `reclaim_wait` |

- `fascon_accel_plugin_abi_version()` must return `FASCON_ACCEL_ABI_VERSION` (1). A different version, a missing function or a library that cannot be opened stops the run with the reason and panic 0x0015 (try it with `-DSTUB_ABI_VERSION=2`).
- `flush_batch(domain, arena_id, cmds, len, out_vals)`: run the commands in order. `op` is a kind and a number: `FASCON_ACCEL_OP_KIND(op)` is `ELEM1` / `ELEM2` (an element or gate with `FASCON_OPT_*` / `FASCON_QUANTUM_*` in `FASCON_ACCEL_OP_ID(op)`), `MEASURE` (0.0 / 1.0), `DETECT` (a photon count), `HOMODYNE` (the quadrature at `param0`), `RESET` (back to |0> or the vacuum) or `TILE` (the `bind_spe` setting). Write the result of command i to `out_vals[i]` (0.0 for anything that is not a read). The array is valid during the call only.
- `ch0` / `ch1` are channel numbers within the table (0 to capacity - 1). Numbers 128 to 255 of `elem1` / `elem2` / `gate1` / `gate2` are left to plugins: a program can send your own elements and gates without a compiler change.
- `spe_dispatch(arena_id, slot, kernel_fn, main_mem, bytes, arg, &fence)`: `kernel_fn(main_mem, arg)` is the DMA trampoline of the generated C (it copies the chunk into a local store, runs the kernel and copies it back). Run it on your device or thread, give a non-zero ticket (0 = already done) and make `poll` / `wait` follow it. Return 0 on success.
- The generated C never calls malloc and never creates threads; allocation and threads belong to the plugin. Batch runs of registered meshes and circuits (`dispatch_mvm`, `dispatch`) stay on the host engine.

### 1.3 Checking a plugin

Build it with `-Wall -Wextra -Werror` (the tests build the template that way), run `tests/accel/plugin.fsc` and your own programs with the library set, and compare with the built-in engine (`FASCON_QPU_SEED` / `FASCON_PHOTONIC_SEED` make the built-in runs repeatable). A platform layer for real hardware implements the same nine hooks in its BSP instead of a shared library.

## 2. Libraries in Fascon (`lib/`)

`import area::name;` looks for `area/name.fsc` next to the importing file, in `fsc_modules/` (filled by `fascon pkg add`), in the folders of `FASCON_PATH`, in `lib/` next to the compiler and finally in the standard library built into the compiler (`fascon pkg std` lists it). So a library is a `.fsc` file; no compiler change is needed to use it.

- Names are renamed per module (`quantum_bell_qft__bell`), and tables declared in a module (`quantum_arena qb: 64;`, `spe_arena sv: SvChunk[16];`) belong to that module. Public functions are called as `bell_qft::bell()`.
- Write pure Fascon: no lifetimes, no `unsafe`, no raw pointers and no apostrophes (the regions report counts them). Prefer no heap and no recursion, so `fascon stack` can prove the stack of programs that use the library.
- Write the comments in Japanese and English, as the existing libraries do (`lib/quantum/cell_statevec.fsc`, `lib/photonic/cell_mesh.fsc`).
- Add a test program under `tests/ok/` with its `.expected` output (`tests/ok/lib_accel.fsc` is the example), and run the checks of section 4.
- To ship a library inside the compiler (as `quantum::*` and `photonic::*` are), the file is also listed in `src/stdlib.rs`; that is a compiler change and belongs to the author or to your fork.

## 3. The JSON dictionaries (`data/`)

| File | What it holds |
| --- | --- |
| `data/dictionary.json` | One entry per code or concept: `name`, `category`, `summary`, `detail`, `constraints`, `remedy` (each with `ja` and `en`) and `aliases`. `fascon dict`, `fascon explain`, the language server and VS Code read it |
| `data/rules.json` | The explanation rules: per code a `title` and a `math` text (the rule in a formula and words), shown as step 3 of `fascon explain` |
| `data/fixes.json` | Quick fixes: `code`, `kind` (`replace_in_line`, `replace_in_span`, `insert_at_note`, `prefix_line_token`), the pattern with holes such as `{x}` and `{v}`, the replacement or insertion, and a `title` in both languages |

After editing, run

```text
python3 tools/sync_dictionary.py     # copies the dictionary to vscode-extension/dictionary.json and dictionary.en.json
python3 tools/check_dictionary.py    # every emitted code has an entry, both languages, rules and fixes are consistent
```

Write no apostrophes and no lifetimes in the texts, and keep both languages saying the same thing. A new code that the compiler emits also needs a test in `tests/err/` whose first line is `// expect: F....` (add `// fascon-test: warning` within the first three lines for a warning, and `// env: NAME=value` on the second line for an environment variable).

## 4. Before you publish (in your fork)

```text
cargo build --release
python3 tools/compare_c.py                      # the C of existing programs is byte-identical
python3 tools/check_dictionary.py
python3 tests/run_tests.py target/release/fascon --qemu
```

Remember that a modified compiler must say clearly that it is a modified version (see the root CONTRIBUTING.md).

---

## 日本語

`src/` を変えずにできる 3 種類の拡張の手引きです: 共通の加速器 ABI のプラグイン、Fascon で書くライブラリ、JSON の辞書。プロジェクトの方針（プルリクエスト・フォーク・ライセンス）はルートの [CONTRIBUTING.md](../CONTRIBUTING.md)、ボードのパッケージは [SPEC-1.0-UNIVERSAL.ja.md](SPEC-1.0-UNIVERSAL.ja.md) の 6 節と 7 節、加速器の言語の側は [SPEC-1.0-ACCEL.ja.md](SPEC-1.0-ACCEL.ja.md) にあります。

### 1. 共通の ABI のプラグイン（`include/fascon_accel_abi.h`）

プラグインは `fascon run` が実行時に読み込む共有ライブラリ（.so / .dylib / .dll）です。光・量子の装置の SDK、FPGA のコントローラ、分散（MPI）の計算エンジン、自作のシミュレータを `photonic_arena`・`quantum_arena`・`spe_arena` の後ろに置けて、プログラムは変わりません。

#### 1.1 雛形から始める

```text
cp examples/accel_plugin_stub.c my_accel.c
cc -shared -fPIC -O2 -Iinclude -o libmy_accel.so my_accel.c                      # Linux
cc -shared -fPIC -O2 -Iinclude -o libmy_accel.dylib my_accel.c                   # macOS
x86_64-w64-mingw32-gcc -shared -O2 -Iinclude -o my_accel.dll my_accel.c          # Windows
FASCON_QPU_LIB=./libmy_accel.so fascon run my_circuit.fsc       # quantum_arena
FASCON_PHOTONIC_LIB=./libmy_accel.so fascon run my_optics.fsc   # photonic_arena
FASCON_SPE_LIB=./libmy_accel.so fascon run my_cells.fsc         # spe_arena
```

雛形は動作を確かめられる小さな古典の装置です（量子ビットは置換のゲートだけが変えるビット、光モードは光子の数、SPE の dispatch はその場で走る）。「ここを書き換える」の印の所を置き換えてください。`FASCON_STUB_TRACE=1` で受け取ったコマンドを出します。`tests/accel/plugin.fsc` で組み込みのエンジンと雛形の違いが見えます。

#### 1.2 ホストが呼ぶもの

| ライブラリ | ホストが探す関数 | 呼ばれるとき |
| --- | --- | --- |
| `FASCON_PHOTONIC_LIB`（ドメイン 1）・`FASCON_QPU_LIB`（ドメイン 2） | `fascon_accel_plugin_abi_version`・`fascon_plat_accel_init`・`fascon_plat_accel_flush_batch`・`fascon_plat_accel_release_range` | `init` は表ごとに 1 回（番号と容量）。`flush_batch` は読み出し・待ち・列が満ちたときに積んだコマンドで。`release_range` はチャネルを返したとき |
| `FASCON_SPE_LIB`（ドメイン 3） | `fascon_accel_plugin_abi_version`・`fascon_plat_spe_dispatch`・`fascon_plat_spe_poll`・`fascon_plat_spe_wait` | SPE へ出す塊ごとに `dispatch`。`reclaim` が `poll`、`reclaim_wait` が `wait` を呼ぶ |

- `fascon_accel_plugin_abi_version()` は `FASCON_ACCEL_ABI_VERSION`（1）を返すこと。版が違う・関数が足りない・開けないライブラリは、理由を出してパニック 0x0015 で止まります（`-DSTUB_ABI_VERSION=2` で試せます）。
- `flush_batch(domain, arena_id, cmds, len, out_vals)`: コマンドを順に実行します。`op` は種類と番号で、`FASCON_ACCEL_OP_KIND(op)` が `ELEM1` / `ELEM2`（素子・ゲート。番号は `FASCON_ACCEL_OP_ID(op)` の `FASCON_OPT_*` / `FASCON_QUANTUM_*`）、`MEASURE`（0.0 / 1.0）、`DETECT`（光子の数）、`HOMODYNE`（`param0` の角度の直交位相）、`RESET`（|0> か真空へ戻す）、`TILE`（`bind_spe` の設定）です。コマンド i の結果を `out_vals[i]` へ書きます（読み出しでないものは 0.0）。配列は呼び出しの間だけ有効です。
- `ch0` / `ch1` は表の中のチャネルの番号（0〜容量 - 1）。`elem1` / `elem2` / `gate1` / `gate2` の番号 128〜255 はプラグインのためのもので、コンパイラを変えずに自分の素子・ゲートをプログラムから送れます。
- `spe_dispatch(arena_id, slot, kernel_fn, main_mem, bytes, arg, &fence)`: `kernel_fn(main_mem, arg)` は生成 C の DMA の踏み台です（塊をローカルストアへ写し、カーネルを走らせ、写し戻す）。装置かスレッドで走らせ、0 でない引換券（0 = もう終わった）を返し、`poll` / `wait` をそれに合わせます。成功なら 0 を返します。
- 生成 C は malloc を呼ばず、スレッドも作りません。確保とスレッドはプラグインの側です。登録したメッシュ・回路のバッチ実行（`dispatch_mvm`・`dispatch`）はホストのエンジンに残ります。

#### 1.3 プラグインの確かめ方

`-Wall -Wextra -Werror` でビルドし（テストは雛形をそうビルドする）、ライブラリを指定して `tests/accel/plugin.fsc` と自分のプログラムを走らせ、組み込みのエンジンと比べます（`FASCON_QPU_SEED` / `FASCON_PHOTONIC_SEED` で組み込みの実行は繰り返せます）。実機のプラットフォームの層は、共有ライブラリの代わりに BSP の中で同じ 9 つのフックを実装します。

### 2. Fascon で書くライブラリ（`lib/`）

`import area::name;` は `area/name.fsc` を、取り込むファイルの隣・`fsc_modules/`（`fascon pkg add` が入れる）・`FASCON_PATH` のフォルダ・コンパイラの隣の `lib/`・最後にコンパイラに組み込んだ標準ライブラリ（`fascon pkg std` で一覧）の順に探します。ライブラリは `.fsc` のファイルなので、使うのにコンパイラの変更は要りません。

- 名前はモジュールごとに付け替えられ（`quantum_bell_qft__bell`）、モジュールの中で宣言した表（`quantum_arena qb: 64;`・`spe_arena sv: SvChunk[16];`）はそのモジュールのものです。公開の関数は `bell_qft::bell()` で呼びます。
- 純粋な Fascon で書きます: ライフタイム・`unsafe`・生ポインタ・アポストロフィなし（regions の報告が数えます）。ヒープと再帰は避け、ライブラリを使うプログラムのスタックを `fascon stack` が証明できるようにします。
- 注釈は既存のライブラリ（`lib/quantum/cell_statevec.fsc`・`lib/photonic/cell_mesh.fsc`）と同じく日本語と英語で書きます。
- `tests/ok/` にテストのプログラムと `.expected` の出力を足し（例は `tests/ok/lib_accel.fsc`）、4 節の検査を走らせます。
- コンパイラの中に入れて配る（`quantum::*`・`photonic::*` と同じ）には `src/stdlib.rs` にも並べます。これはコンパイラの変更なので、作者かあなたのフォークの仕事です。

### 3. JSON の辞書（`data/`）

| ファイル | 中身 |
| --- | --- |
| `data/dictionary.json` | 番号・概念ごとの項目: `name`・`category`・`summary`・`detail`・`constraints`・`remedy`（どれも `ja` と `en`）と `aliases`。`fascon dict`・`fascon explain`・言語サーバー・VS Code が読む |
| `data/rules.json` | 解説の規則: 番号ごとの `title` と `math`（規則を式と言葉で）。`fascon explain` のステップ 3 に出る |
| `data/fixes.json` | クイックフィックス: `code`・`kind`（`replace_in_line`・`replace_in_span`・`insert_at_note`・`prefix_line_token`）・`{x}` や `{v}` の穴を持つ型・置き換えか差し込み・両方の言語の `title` |

直したら次を走らせます。

```text
python3 tools/sync_dictionary.py     # 辞書を vscode-extension/dictionary.json と dictionary.en.json へ写す
python3 tools/check_dictionary.py    # 出る番号にはどれも項目があり、両方の言語・規則・修正がそろっている
```

文章にアポストロフィやライフタイムは書かず、2 つの言語で同じことを言います。コンパイラが出す新しい番号には、1 行目が `// expect: F....` の `tests/err/` のテストも要ります（警告なら 3 行目までに `// fascon-test: warning`、環境変数は 2 行目に `// env: 名前=値`）。

### 4. 公開する前に（あなたのフォークで）

```text
cargo build --release
python3 tools/compare_c.py                      # 既存のプログラムの C が 1 バイトも変わらない
python3 tools/check_dictionary.py
python3 tests/run_tests.py target/release/fascon --qemu
```

改変したコンパイラは、改変版であることをはっきり書いてください（ルートの CONTRIBUTING.md）。
