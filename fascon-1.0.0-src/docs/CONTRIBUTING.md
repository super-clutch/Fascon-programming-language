# Extending Fascon without changing the compiler / コンパイラを変えずに Fascon を広げる

**English** | [日本語](#日本語)

This is the guide for four kinds of extension that need no change to `src/`: plugins for the common accelerator ABI, libraries written in Fascon, the JSON dictionaries, and bridges to C++ classes (`tools/cpp_bridge.py`). The policy of the project (pull requests, forks, the license) is in the root [CONTRIBUTING.md](../CONTRIBUTING.md); board packages are in sections 6 and 7 of [SPEC-1.0-UNIVERSAL.md](SPEC-1.0-UNIVERSAL.md). The language side of the accelerators is [SPEC-1.0-ACCEL.md](SPEC-1.0-ACCEL.md).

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

### 1.4 Cluster backends for `--target cluster` (RDMA, MPI, TCP, a custom bus)

Programs built with `--target cluster` carry a kernel table, and an `FASCON_SPE_LIB` library can move their tiles to other machines without any compiler change ([SPEC-1.0-CLUSTER.md](SPEC-1.0-CLUSTER.md)). Start from `examples/spe_cluster_plugin.c`, a complete TCP backend:

```text
cp examples/spe_cluster_plugin.c my_cluster_backend.c
cc -shared -fPIC -O2 -pthread -Iinclude -o my_cluster_backend.so my_cluster_backend.c
FASCON_SPE_LIB=./my_cluster_backend.so fascon run app.fsc --target cluster
```

- Besides the three `fascon_plat_spe_*` functions, export `fascon_spe_cluster_attach(host)` (called once on the PPE before the first dispatch) and `fascon_spe_cluster_node_main(host)` (called instead of `main` in a process started with `FASCON_SPE_NODE`). Both are optional; the ABI version stays 1.
- Send `host->kernel_id(kernel_fn)`, never the pointer; on the node, run `host->kernel_fn(number)` and refuse a NULL (unknown number). Size node buffers with `host->tile_bytes_max()`.
- Keep two tiles in flight per node (double buffering) and give results back in the order sent; `poll` / `wait` follow the fences you hand out.
- Replace the four transport functions of the template (`node_connect`, `node_accept`, `io_read`, `io_write`) for RDMA, MPI or a bus. Add authentication or run inside a trusted network: the template has none.
- Check it as the tests do: `tests/run_tests.py` builds the template with gcc and clang under `-Werror` and compares four programs with local runs.
- On Windows, define `FASCON_ACCEL_API` as `__declspec(dllexport)` before including `fascon_accel_abi.h` (both templates do), so the declarations of the header already carry the export; the templates build with `-Wall -Wextra -Werror` as DLLs (clang / zig cc) and as macOS dylibs too.

### 1.5 The catch_fault monitoring hook

`catch_fault` sections that roll back call `void fascon_plat_fault_recovered(const fascon_fault_recovery_t *info)` ([SPEC-1.0-RECOVERY.md](SPEC-1.0-RECOVERY.md)). The default is a weak no-op in the runtime; define it once with a strong symbol in your BSP, or in `<name>.fault.c` next to a program (`fascon run` links it), to count errors or send telemetry. Include `include/fascon_fault_hook.h`, which agrees with the runtime in C11 and C++17; `tests/ok/catch_hook.fault.c` is a small example.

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

## 4. Bridging C++ classes (`tools/cpp_bridge.py`)

C++ code is not folded into the language: write a definition file that names the classes, POD structs and enums of a C++
header, and `python3 tools/cpp_bridge.py my.bridge.json` makes `<name>_bridge.cpp` (the C++ glue with fixed slot tables) and
`<name>_bridge.fsc` (a Fascon module to `import`). The tool runs on the Python standard library alone.

- Type mappings for everyone go to `data/cpp_bridge_types.json` (`scalars`, `exceptions`); mappings for one project go to
  `types`, `exceptions` and `lengths` of its definition file.
- C++ outside Tier 1 / 2 (unspecialized templates, multiple inheritance, `std::string`, containers, returned pointers) is
  bridged through one thin facade class written in C++.
- Commit the generated files next to the definition and keep them current with `--check`; `examples/cpp_interop/` is the
  model. The details are in [CPP-INTEROP.md](CPP-INTEROP.md).

## 5. Before you publish (in your fork)

```text
cargo build --release
python3 tools/compare_c.py                      # the C of existing programs is byte-identical
python3 tools/check_dictionary.py
python3 tests/run_tests.py target/release/fascon --qemu
```

Remember that a modified compiler must say clearly that it is a modified version (see the root CONTRIBUTING.md).

---

## 日本語

`src/` を変えずにできる 4 種類の拡張の手引きです: 共通の加速器 ABI のプラグイン、Fascon で書くライブラリ、JSON の辞書、C++ のクラスへの橋渡し（`tools/cpp_bridge.py`）。プロジェクトの方針（プルリクエスト・フォーク・ライセンス）はルートの [CONTRIBUTING.md](../CONTRIBUTING.md)、ボードのパッケージは [SPEC-1.0-UNIVERSAL.ja.md](SPEC-1.0-UNIVERSAL.ja.md) の 6 節と 7 節、加速器の言語の側は [SPEC-1.0-ACCEL.ja.md](SPEC-1.0-ACCEL.ja.md) にあります。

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

#### 1.4 `--target cluster` のクラスタのバックエンド（RDMA・MPI・TCP・独自のバス）

`--target cluster` で作ったプログラムはカーネルの表を持ち、`FASCON_SPE_LIB` のライブラリは、コンパイラを変えずにそのタイルをほかの機械へ運べます（[SPEC-1.0-CLUSTER.ja.md](SPEC-1.0-CLUSTER.ja.md)）。TCP の完全なバックエンド `examples/spe_cluster_plugin.c` から始めます。

```text
cp examples/spe_cluster_plugin.c my_cluster_backend.c
cc -shared -fPIC -O2 -pthread -Iinclude -o my_cluster_backend.so my_cluster_backend.c
FASCON_SPE_LIB=./my_cluster_backend.so fascon run app.fsc --target cluster
```

- `fascon_plat_spe_*` の 3 つのほかに、`fascon_spe_cluster_attach(host)`（PPE で最初の dispatch の前に 1 回）と `fascon_spe_cluster_node_main(host)`（`FASCON_SPE_NODE` を付けて起動したプロセスで `main` の代わりに）を公開します。どちらも任意で、ABI の版は 1 のままです。
- ポインタではなく `host->kernel_id(kernel_fn)` を送ります。ノードでは `host->kernel_fn(番号)` を走らせ、NULL（知らない番号）は拒みます。ノードのバッファは `host->tile_bytes_max()` の大きさにします。
- ノードごとに 2 枚を送っておき（ダブルバッファリング）、結果は送った順に返します。`poll` / `wait` は渡した引換券に合わせます。
- RDMA・MPI・バスには、雛形の 4 つの転送の関数（`node_connect`・`node_accept`・`io_read`・`io_write`）を差し替えます。雛形には認証が無いので、認証を足すか、信頼できるネットワークの中で使います。
- テストと同じように確かめます: `tests/run_tests.py` は雛形を gcc と clang の `-Werror` でビルドし、4 つのプログラムをローカルの実行と比べます。
- Windows では、`fascon_accel_abi.h` を取り込む前に `FASCON_ACCEL_API` を `__declspec(dllexport)` と定義します（2 つの雛形はそうしている）。ヘッダの宣言が最初から公開の印を持つので、雛形は DLL（clang / zig cc）でも macOS の dylib でも `-Wall -Wextra -Werror` で通ります。

#### 1.5 catch_fault の監視フック

巻き戻す `catch_fault` の区間は `void fascon_plat_fault_recovered(const fascon_fault_recovery_t *info)` を呼びます（[SPEC-1.0-RECOVERY.ja.md](SPEC-1.0-RECOVERY.ja.md)）。既定は実行層の何もしない弱シンボルです。BSP の中か、プログラムの隣の `<名前>.fault.c`（`fascon run` がリンクする）で強いシンボルとして 1 回だけ定義し、エラーを数えたりテレメトリを送ったりします。C11 と C++17 で実行層と一致する `include/fascon_fault_hook.h` を取り込みます。`tests/ok/catch_hook.fault.c` が小さな例です。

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

### 4. C++ のクラスをつなぐ（`tools/cpp_bridge.py`）

C++ のコードは言語へ取り込みません。C++ のヘッダーのクラス・POD 構造体・列挙の名前を定義ファイルに書き、
`python3 tools/cpp_bridge.py my.bridge.json` を実行すると、`<名前>_bridge.cpp`（固定長のスロット表を持つ C++ 側のグルー）と
`<名前>_bridge.fsc`（`import` する Fascon のモジュール）ができます。道具は Python の標準ライブラリだけで動きます。

- 全員のための型の対応は `data/cpp_bridge_types.json`（`scalars`・`exceptions`）へ、1 つのプロジェクトだけのものは、その
  定義ファイルの `types`・`exceptions`・`lengths` へ書きます。
- Tier 1 / 2 の外の C++（特殊化していないテンプレート・多重継承・`std::string`・コンテナ・ポインタの返却）は、C++ で書いた
  薄いファサードのクラス 1 枚を通してつなぎます。
- 生成したファイルは定義ファイルの隣に置いてコミットし、`--check` で最新に保ちます。手本は `examples/cpp_interop/`。
  詳しくは [CPP-INTEROP.ja.md](CPP-INTEROP.ja.md)。

### 5. 公開する前に（あなたのフォークで）

```text
cargo build --release
python3 tools/compare_c.py                      # 既存のプログラムの C が 1 バイトも変わらない
python3 tools/check_dictionary.py
python3 tests/run_tests.py target/release/fascon --qemu
```

改変したコンパイラは、改変版であることをはっきり書いてください（ルートの CONTRIBUTING.md）。
