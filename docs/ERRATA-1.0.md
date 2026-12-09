# Fascon 1.0 errata

**English** | [日本語](#日本語)

Corrections to Fascon 1.0. The version stays 1.0; these are fixes to 1.0 itself, not a new version.

## 1. Values of nested arrays could become wrong C

**Symptom.** A value whose elements are arrays (`[[0; 4]; 2]`, `[[x; 4]; 2]`, `[[1, 2], [3, 4]]`) was lowered to C as if its elements were scalars. C cannot assign arrays or initialize an array element with an array, so the build either failed (`assignment to expression with array type`) or, worse, succeeded with only a `-Wint-conversion` warning that `fascon run` did not show, and the program ran with stack addresses in the array. The type checker had accepted these programs, so this broke the promise that unsafe code stops at compile time.

**Affected** (the published 1.0.0):

| Form | 1.0.0 |
| --- | --- |
| `let a: [[u8; 4]; 2] = [[7; 4]; 2];` (also without the type, also `[[x; 4]; 2]`) | build error |
| `let a: [[u8; 2]; 2] = [[1, 2], [3, 4]];` | wrong values, no message |
| struct field `T { h: [[7; 4]; 2], .. }`, 32 rows or fewer | wrong values, no message |
| struct field with more than 32 rows (`[[0; 64]; 40]`), also through `arena` / `shared arena` `alloc` | build error |
| assignment `a = [[5; 4]; 2];` | build error |
| `own [[7u8; 4]; 2]` | right numbers in simple cases, but every row pointed at one temporary on the stack: writing a row changed the others, and an own returned from a function read a dead stack frame (AddressSanitizer: stack-use-after-scope) |
| parameter `m: &[[u8; 4]; 2]` (and `&mut`) | C type `uint8_t **` instead of a pointer to rows: an incompatible-pointer-types warning and garbage reads |

**Not affected:** `static` initializers (`static G: [[u8; 4]; 2] = [[7; 4]; 2];`), the types of `mmio` regions (`mmio @fb: [[u32; 800]; 600]`), arrays whose elements are not arrays, copying a whole nested array from a place (`let b = a;`), and reading or writing single elements and rows (`a[1][2] = 3;`, `a[1] = [9; 4];`).

**Fix** (code generation and the C compiler flags only; the language is unchanged, and the generated C of every existing program is the same byte for byte):

- A repeated row is evaluated once and copied into every row with `__builtin_memcpy`; the rows of a literal are evaluated in source order and copied row by row. A row read from a place is copied first when a later row or field has side effects, or when it may overlap the destination (`a = [a[1], a[0]]`).
- A literal made of constants only becomes a nested initializer (`{ { 1u, 2u }, { 3u, 4u } }`); a zero repeat becomes `{ 0 }` (with braces at every level inside a struct initializer).
- Pointers to nested arrays (references, `own`, parameters) use a row typedef: `typedef uint8_t fsc_arr4_u8[4];` and `const fsc_arr4_u8 *m`.
- Safety net: the C compiler is called with `-Werror=int-conversion -Werror=incompatible-pointer-types` by `fascon run`, `fascon qemu`, `fascon bios`, `fascon stack` and the EL0 user-program images of `fascon build`, so a mistake of this kind stops the build instead of running silently. Real-hardware images (`--board`) are built as before.
- Regression test: `tests/ok/nested_arrays.fsc` (GCC and Clang).

**Workaround with the published 1.0.0 binaries:** use a flat array and compute the index.

```rust
const W: usize = 4;
let mut a: [u8; 2 * W] = [7; 2 * W];   // instead of [[7; 4]; 2]
a[i * W + j] = 9;                      // instead of a[i][j]
```

## 2. Three test failures with fascon-core next to fascon, and old dictionary entries

**Symptom.** With `fascon-core` (the 0.1 engine) next to the tested `fascon`, as in the release archives, `tests/run_tests.py --qemu` reported 399 passed / 3 failed (all 402 pass without it):

- `fascon dict --lang ja` / `--lang en`: `fascon dict --json` lists the 0.1.0 entries (58) before the 169 entries of 1.0, by design, but the test expected the 1.0 entries only.
- `fascon explain` on 11 files of `tests/err`: the default engine (auto) sends a file without 1.0-only syntax to fascon-core, which does not know these 1.0 codes. The test took the codes from `--engine 1` but called `explain` without it (the report showed only the first 10 names).
- The dictionaries of the VS Code extension also kept four entries under names from before 1.0 dropped the `@` (`Id<@a>`, `@a.get / @a.get_mut`, `@a[id]`, `@a.alloc / free / remove / validate`), duplicates of `Id<a>` and the others.

**Fix:** `data/dictionary.json` stays the only source of the 1.0 entries (embedded in the compiler and copied into the extension by `tools/sync_dictionary.py`). The four old entries were removed from both extension dictionaries, which now hold exactly what `fascon dict --json` lists with fascon-core (169 + 58 = 227), and `tools/check_dictionary.py` reports such old names. The test accepts the 0.1.0 entries in front (they must be the 0.1 entries of the extension) and calls `explain` with `--engine 1`. The compiler itself did not change for this item.

## 3. 32-bit and bare-metal builds of the runtime: float masked adds on ARMv7 NEON, missing strlen and atomics, fences on old x86

These concern the C runtime (`runtime/fascon2_rt.h`) when the generated C is built for a 32-bit CPU (with `--ptr-bits 32` in 1.0.0, now also with `--target i686 | armv7 | armv7m | armv6m | riscv32`) or without a C library. 64-bit builds with a C library were not affected, and the generated C of every program is the same byte for byte.

| Symptom in 1.0.0 | When | Fix |
| --- | --- | --- |
| A filtered float add (`if .. { @a[id].x += v; }` on an f32 True-SoA column under `#[fast_math]`) could differ from the scalar loop: denormals flushed to zero, NaN payloads replaced by the default NaN | ARMv7 with NEON (the runtime used 128-bit NEON vectors for f32 there, and NEON arithmetic is not IEEE-754) | 32-bit ARM does the masked float add in scalar VFP (`F20_VEC_FLT_IEEE` = 0) |
| Link error `undefined reference to strlen` | builds without a C library (`-ffreestanding -nostdlib`, `FASCON2_FREESTANDING`) with GCC 12 or later, which turns the string-length loop of the runtime back into a call to `strlen` | a weak `strlen` in the `FASCON2_FREESTANDING` part of the runtime (the strlen of a C library still wins) |
| Link errors `undefined reference to __atomic_load_8` (and `__atomic_exchange_4`, `__atomic_fetch_add_4` and others on Cortex-M0 and RV32I); with clang and `-Werror`, a fatal `-Watomic-alignment` note | programs with universal-OS syntax, fascon-gc or the standard libraries, built without a C library for 32-bit CPUs that lack those atomic instructions | weak libatomic entry points in the `FASCON2_FREESTANDING` part, on 32-bit targets only and only for sizes the CPU has no instructions for (interrupts masked around a plain access: indivisible on one core); the clang note is silenced on 32-bit targets |
| `FASCON_HW_FENCE()` used MFENCE, an SSE2 instruction: an illegal instruction on IA-32 CPUs without SSE2 | i686 builds without `-msse2` run on CPUs older than the Pentium 4 | a locked add to the top of the stack on IA-32 without SSE2; `F20_SFENCE()` uses SFENCE only with SSE |
| A 64-bit atomic on the sequence number of a channel cell could straddle a cache line (the i386 ABI aligns uint64_t members to 4 bytes) | `chan` on i686 | the `seq` of a cell is aligned to 8 bytes (the layout on 64-bit targets does not change) |

Regression tests: `tests/cols/rmw_hybrid.c` (every masked kernel against a scalar model, on armv7 with NEON among others), and 34 programs of `tests/ok` built without a C library for Cortex-M0, Cortex-M3, RV32I and RV32IMAC and run under QEMU (`tests/run_tests.py`).

---

## 4. `?` on `Result<(), E>` and `ct_eq` on integer references

Found while writing the cryptography library (December 2026). Neither appears in the existing programs, whose generated C is unchanged byte for byte.

| 1.0.0 | Condition | Fix |
| --- | --- | --- |
| The C does not compile: `variable or field '__q2' declared void` | `?` on a value of type `Result<(), E>` (`step(x)?;` where `fn step(..) -> Result<(), FaultError>`, `random_bytes(&mut buf)?;`) | the unit payload of `Ok(())` is no longer bound to a C variable; reading it gives `(void)0` |
| `ct_eq(&a, &b)` on integers compares the two addresses (almost always false) | integer arguments passed as references (`ct_eq(&x, &y)` with `x: u32`); integers passed by value and arrays were right | integer arguments behind references are read through the reference |

Regression tests: `tests/ok/crypto_api.fsc` and `crypto_kat.fsc` use `?` on `Result<(), FaultError>`, and `crypto_api.fsc` runs the constant-time lookup that `fascon explain` offers for F3305 (`ct_eq(&k, &i)` on integers).

## 5. A gpu_arena / dma_arena handle could be handed on from a borrow

Found while testing the quantum extension (December 2026). Programs that do this no longer compile. Of the existing programs only one error test did it in passing: `tests/err/f3203_gpu_wait_in_rcu.fsc` freed a handle with `if let Some(b) = back { @g.free(b); }` (and the end of the scope then tried to free it a second time, which only the generation check refused); it now takes the handle out with `back.take()` and still reports F3203. The generated C of every program that compiles is unchanged byte for byte.

| 1.0.0 | Condition | Fix |
| --- | --- | --- |
| The owner keeps a handle that was given to the device or freed: it can still write a dma_arena slot after `lend` (the CPU and the device then share the buffer) and free it while the device holds it, or touch a gpu_arena slot while a kernel runs on it; a gpu_arena handle used after its `free` stops only at run time (panic 0x000D) | the handle reaches `dispatch` / `free` of a gpu_arena or `lend` / `free` of a dma_arena through a reference: a borrowed parameter (`h: &mut Dma<@b>`, `h: &GpuBuf<@g>`) or a binding of an Option place (`if let Some(h) = slot`, `match slot { Some(h) => .. }`); handles passed by value were right | F0507 (a move out of a reference), as for qubits and own: take the handle by value, or take it out of its place first with `if let Some(h) = slot.take()` |

Regression tests: `tests/err/f0507_gpu_dispatch_place.fsc`, `f0507_gpu_free_borrowed.fsc`, `f0507_dma_lend_borrowed.fsc` and `f0507_dma_lend_place.fsc`.

## 日本語

Fascon 1.0 の正誤表です。版は 1.0 のままで、新しい版ではなく 1.0 そのものの修正です。

## 1. 入れ子の配列の値から正しくない C が出ることがあった

**症状** 要素が配列の値（`[[0; 4]; 2]`、`[[x; 4]; 2]`、`[[1, 2], [3, 4]]`）を、要素がスカラーであるかのように C にしていました。C では配列に代入できず、配列で配列の要素を初期化することもできないため、ビルドが失敗する（`assignment to expression with array type`）か、もっと悪いことに `-Wint-conversion` の警告だけでビルドが成功し（`fascon run` は警告を表示しない）、スタックの番地のかけらが配列に入ったまま動きました。型検査を通ったプログラムなので、「危ないコードはコンパイル時に止める」という約束を破る不具合です。

**影響する形**（配布した 1.0.0）:

| 形 | 1.0.0 |
| --- | --- |
| `let a: [[u8; 4]; 2] = [[7; 4]; 2];`（型注釈なしも、`[[x; 4]; 2]` も） | ビルド失敗 |
| `let a: [[u8; 2]; 2] = [[1, 2], [3, 4]];` | 誤った値、メッセージなし |
| 構造体のフィールド `T { h: [[7; 4]; 2], .. }`（行が 32 以下） | 誤った値、メッセージなし |
| 行が 32 を超えるフィールド（`[[0; 64]; 40]`。`arena` / `shared arena` の `alloc` 経由も） | ビルド失敗 |
| 代入 `a = [[5; 4]; 2];` | ビルド失敗 |
| `own [[7u8; 4]; 2]` | 簡単な例では正しい数が出るが、どの行もスタックの 1 つの一時配列を指していた。1 行に書くとほかの行も変わり、関数から返した own は終わったスタックを読んだ（AddressSanitizer: stack-use-after-scope） |
| 引数 `m: &[[u8; 4]; 2]`（`&mut` も） | C の型が行へのポインタではなく `uint8_t **` になり、incompatible-pointer-types の警告とゴミの読み出し |

**影響しない形:** `static` の初期化子（`static G: [[u8; 4]; 2] = [[7; 4]; 2];`）、`mmio` の型（`mmio @fb: [[u32; 800]; 600]`）、要素が配列でない配列、場所からの入れ子の配列まるごとの写し（`let b = a;`）、1 要素・1 行の読み書き（`a[1][2] = 3;`、`a[1] = [9; 4];`）。

**直した内容**（コード生成と C コンパイラのフラグだけ。言語は変えず、既存のプログラムの生成 C は 1 バイトも変わらない）:

- 繰り返しの行は 1 回だけ評価し、`__builtin_memcpy` でどの行にも写す。リテラルの行はソースの順に評価し、行ごとに写す。場所から読む行は、あとの行・フィールドに副作用があるときや、書き込み先と重なりうるとき（`a = [a[1], a[0]]`）に先に一時配列へ写す。
- 定数だけのリテラルは入れ子の初期化子（`{ { 1u, 2u }, { 3u, 4u } }`）、ゼロの繰り返しは `{ 0 }`（構造体の初期化子の中ではどの段にも中括弧）。
- 入れ子の配列へのポインタ（参照・`own`・引数）は行の typedef を使う: `typedef uint8_t fsc_arr4_u8[4];` と `const fsc_arr4_u8 *m`。
- 安全網: `fascon run`・`fascon qemu`・`fascon bios`・`fascon stack` と、`fascon build` が作る EL0 のユーザープログラムの像は、C コンパイラに `-Werror=int-conversion -Werror=incompatible-pointer-types` を渡す。この種の誤りは、黙って動くのではなくビルドで止まる。実機の像（`--board`）のビルドは今までどおり。
- 回帰テスト: `tests/ok/nested_arrays.fsc`（GCC と Clang）。

**配布した 1.0.0 のままでの回避策:** 平らな配列にして添字を計算します。

```rust
const W: usize = 4;
let mut a: [u8; 2 * W] = [7; 2 * W];   // [[7; 4]; 2] の代わり
a[i * W + j] = 9;                      // a[i][j] の代わり
```

## 2. fascon-core が fascon と同じフォルダにあるときのテストの失敗 3 件と、辞書の古い項目

**症状** 配布物と同じく、テストする `fascon` と同じフォルダに `fascon-core`（0.1 エンジン）があると、`tests/run_tests.py --qemu` は 399 passed / 3 failed でした（無ければ 402 件すべて通る）。

- `fascon dict --lang ja` / `--lang en`: `fascon dict --json` は設計どおり 0.1.0 の項目（58）を 1.0 の 169 項目の前に並べるが、テストは 1.0 の項目だけを期待していた。
- `tests/err` の 11 個のファイルの `fascon explain`: 既定のエンジン（auto）は 1.0 だけの構文を含まないファイルを fascon-core へ回し、fascon-core はこれらの 1.0 の番号を知らない。テストは番号を `--engine 1` で出していたのに、`explain` は付けずに呼んでいた（報告には最初の 10 個だけが出ていた）。
- VS Code 拡張の辞書には、1.0 で `@` を外す前の名前の項目が 4 つ残っていた（`Id<@a>`・`@a.get / @a.get_mut`・`@a[id]`・`@a.alloc / free / remove / validate`。`Id<a>` などと重複）。

**直した内容:** 1.0 の項目の正本は引き続き `data/dictionary.json`（コンパイラに埋め込み、`tools/sync_dictionary.py` が拡張へ写す）。古い 4 項目を拡張の 2 つの辞書から除き、拡張の辞書は fascon-core があるときの `fascon dict --json` とちょうど同じ項目（169 + 58 = 227）になった。`tools/check_dictionary.py` はこうした古い名前を報告する。テストは前に並ぶ 0.1.0 の項目を受け入れ（拡張の 0.1 の項目と同じであること）、`explain` を `--engine 1` で呼ぶ。この項目ではコンパイラは変えていない。

## 3. ランタイムの 32 ビット・ベアメタルでのビルド: ARMv7 の NEON の浮動小数点の条件付き加算、strlen とアトミックの欠け、古い x86 のフェンス

生成 C を 32 ビットの CPU 向け（1.0.0 では `--ptr-bits 32`、今は `--target i686 | armv7 | armv7m | armv6m | riscv32` も）や C ライブラリなしでビルドしたときの、C のランタイム（`runtime/fascon2_rt.h`）の問題です。C ライブラリのある 64 ビットのビルドには影響がなく、どのプログラムの生成 C も 1 バイトも変わりません。

| 1.0.0 での症状 | 起きる条件 | 直した内容 |
| --- | --- | --- |
| 浮動小数点の条件付き加算（`#[fast_math]` の f32 の完全列化の列への `if .. { @a[id].x += v; }`）が、スカラのループと違う結果になりえた（非正規化数が 0 になり、NaN の中身が既定の NaN になる） | NEON のある ARMv7（ランタイムが f32 に 128 ビットの NEON を使っていた。NEON の演算は IEEE-754 どおりではない） | 32 ビットの ARM では、浮動小数点の条件付き加算を VFP のスカラで行う（`F20_VEC_FLT_IEEE` = 0） |
| リンクのエラー `undefined reference to strlen` | C ライブラリなし（`-ffreestanding -nostdlib`、`FASCON2_FREESTANDING`）で GCC 12 以降を使うと、ランタイムの文字列の長さのループが `strlen` の呼び出しに戻される | ランタイムの `FASCON2_FREESTANDING` の節に弱い `strlen`（C ライブラリの strlen があればそちらが勝つ） |
| リンクのエラー `undefined reference to __atomic_load_8`（Cortex-M0 と RV32I では `__atomic_exchange_4`・`__atomic_fetch_add_4` なども）。clang と `-Werror` では `-Watomic-alignment` の注意でも止まる | ユニバーサル OS の構文・fascon-gc・標準ライブラリを使うプログラムを、そのアトミックの命令のない 32 ビットの CPU 向けに C ライブラリなしでビルドしたとき | `FASCON2_FREESTANDING` の節に弱い libatomic の入口（32 ビットのターゲットだけ、CPU に命令のない大きさだけ。割り込みを止めてふつうに読み書きするので 1 コアで不可分）。clang の注意は 32 ビットのターゲットでだけ黙らせる |
| `FASCON_HW_FENCE()` が SSE2 の命令の MFENCE を使い、SSE2 のない IA-32 の CPU では不正な命令になる | `-msse2` なしの i686 のビルドを Pentium 4 より古い CPU で動かしたとき | SSE2 のない IA-32 ではスタックの先頭へのロック付きの加算。`F20_SFENCE()` の SFENCE は SSE があるときだけ |
| チャネルのセルの番号（seq）の 64 ビットのアトミックがキャッシュラインを跨ぎうる（i386 の ABI は構造体の中の uint64_t を 4 バイトに揃える） | i686 での `chan` | セルの `seq` を 8 バイト境界に揃える（64 ビットのターゲットでは配置は変わらない） |

回帰テスト: `tests/cols/rmw_hybrid.c`（すべての条件付きの走査関数をスカラの模型と比べる。NEON のある armv7 でも）と、`tests/ok` の 34 本を Cortex-M0・Cortex-M3・RV32I・RV32IMAC 向けに C ライブラリなしでビルドし、QEMU で動かすもの（`tests/run_tests.py`）。

## 4. `Result<(), E>` への `?` と、整数の参照への `ct_eq`

暗号のライブラリを書いているときに見つけたものです（2026-12）。どちらも既存のプログラムには現れず、その生成 C は 1 バイトも変わりません。

| 1.0.0 での症状 | 起きる条件 | 直した内容 |
| --- | --- | --- |
| C がコンパイルできない（`variable or field '__q2' declared void`） | `Result<(), E>` の値への `?`（`fn step(..) -> Result<(), FaultError>` の `step(x)?;`、`random_bytes(&mut buf)?;`） | `Ok(())` の中身（unit）を C の変数に束ねない。読むと `(void)0` |
| 整数の `ct_eq(&a, &b)` が 2 つの番地を比べる（ほとんどいつも偽） | 整数を参照で渡したとき（`x: u32` の `ct_eq(&x, &y)`）。値で渡した整数と配列は正しかった | 参照で渡した整数は参照の先を読む |

回帰テスト: `tests/ok/crypto_api.fsc` と `crypto_kat.fsc` は `Result<(), FaultError>` に `?` を使い、`crypto_api.fsc` は F3305 に `fascon explain` が出す定数時間の表引き（整数の `ct_eq(&k, &i)`）を動かします。

## 5. gpu_arena・dma_arena のハンドルを借用から渡せた

量子の拡張のテスト中に見つけたものです（2026-12）。これを書いたプログラムはコンパイルが通らなくなります。既存のプログラムでは、エラーのテスト 1 本だけがついでにこれを書いていました: `tests/err/f3203_gpu_wait_in_rcu.fsc` は `if let Some(b) = back { @g.free(b); }` でハンドルを解放していた（そのうえ有効範囲の終わりでもう一度解放しようとし、世代の検査がそれを断っていただけ）ので、`back.take()` で取り出す形にしました。このテストが確かめる F3203 は変わりません。コンパイルが通るプログラムの生成 C は 1 バイトも変わりません。

| 1.0.0 での症状 | 起きる条件 | 直した内容 |
| --- | --- | --- |
| 装置へ渡した・解放したハンドルが持ち主の手元に残る: `lend` のあとも dma_arena のスロットを書け（CPU と装置が同じバッファを使う）、装置が持っている間に解放でき、カーネルが動いている gpu_arena のスロットにも触れた。gpu_arena のハンドルを `free` のあとに使うと、実行時に止まるだけだった（パニック 0x000D） | gpu_arena の `dispatch`・`free`、dma_arena の `lend`・`free` に、ハンドルが参照を通して届いたとき: 借りた引数（`h: &mut Dma<@b>`・`h: &GpuBuf<@g>`）や、Option の場所の束縛（`if let Some(h) = slot`・`match slot { Some(h) => .. }`）。値で渡したハンドルは正しかった | 量子ビットや own と同じく F0507（参照からの移動）。ハンドルは値で受け取るか、`if let Some(h) = slot.take()` で場所から先に取り出して渡す |

回帰テスト: `tests/err/f0507_gpu_dispatch_place.fsc`・`f0507_gpu_free_borrowed.fsc`・`f0507_dma_lend_borrowed.fsc`・`f0507_dma_lend_place.fsc`。
