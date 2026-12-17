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

## 6. A call back from C during an `extern "C"` call was not part of the checks

Found while checking the C++ interop against the guarantees of SPEC-1.0 (December 2026). An `extern "C"` import had no effects, but during the call the C side can call any exported `extern "C"` function (one with a body) of the program, and such a function can free or rewrite table rows. The compiler did not see this, so the guarantees for stale Ids, borrows and the stack did not hold for a call back. Only programs with both an exported `extern "C"` function and calls to imports can be affected; the generated C of all 279 programs of `examples/` and `tests/` is unchanged in all 11 modes of `tools/compare_c.py`, and so are the stack proofs of `lib/crypto/ffi_bridge.fsc` (whose exported functions read and write its tables while C runs).

| 1.0.0 | Condition | Fix |
| --- | --- | --- |
| An Id whose row was freed by the call back counted as proven live, so later `@a[id]` accesses and even `get` / `get_mut` ran without the generation check: the program wrote into the freed row and printed its values (`tests/cpp_bridge/callback_value.fsc` printed `7 0 5` and exited with 0) | an exported `extern "C"` function that frees rows of a table is called back by C during a call to an import, and the caller uses the Id of such a row after the call | the call to an import has, as callees, every exported `extern "C"` function, so its effects are theirs: the proof expires after the call, `get` gives None and `@a[id]` stops with panic 0x000D at the next commit point |
| A lookup binding (`if let Some(j) = @a.get_mut(id)`) stayed live across the call while the call back freed or rewrote its row | as above, with the binding live across the call to the import | F2502, naming the C function and the exported function it may call back (as for calls through function pointers) |
| `fascon stack` counted a C function as its budget only (`--ext-budget`, 512 bytes by default), without the frames of exported functions it calls back: the proof of `callback_value.fsc` said 656 bytes; with the call back it is 1,704 | a call to an import, and an exported function that uses stack | the frames of the exported functions are stacked on top of the budget of the C function; a cycle through C (an exported function that calls an import again) is reported as recursion |

The same rule covers the views that imports can take since December 2026 (`&[u8]`, `&[T; N]`, `&T`): a view into a row cannot be passed while an exported function may free or touch that table (F2502). Regression tests: `tests/err/f2502_callback_value.fsc`, `tests/err/f2502_view_callback.fsc`, and `tests/cpp_bridge/callback_value.fsc` / `callback_view.fsc` (run in the C and the C++ form, with `fascon stack`).

## 7. A 1.0 file whose only 1.0 syntax was `import` or floating point went to the 0.1 engine

Found while running the test suite on the release files as they are shipped, with `fascon-core` next to `fascon` (December 2026). The choice of engine does not touch the output of the 1.0 engine, so the generated C of every program is unchanged.

| 1.0.0 | Condition | Fix |
| --- | --- | --- |
| `fascon build` / `check` and the diagnostics of the VS Code extension sent a 1.0 file to the 0.1 engine, which rejected it with F0001 (`floating-point literals are not supported in Fascon v0.1.0`, or `expected an item (fn / struct / static), found identifier import`) | `fascon-core` is next to `fascon` (as in the release files) or in `FASCON_CORE`, `--engine` is `auto`, and the only 1.0 syntax of the file is `import a::b;` or floating point (a literal such as `2.4`, or `f32` / `f64` in a type position); `fascon run` and `fascon qemu` always use the 1.0 engine and were right | `import` and floating point count as 1.0 syntax. The 0.1 engine has neither (both are F0001 there), so no file that the 0.1 engine accepted goes elsewhere |

Regression test: the check "import and floating point with fascon-core present" in `tests/run_tests.py` (`examples/cpp_interop/main.fsc` and two small files).

## 8. `catch_fault`: a double drop at the last commit point and a leaked temporary

Found while adding local recovery to `catch_fault` (December 2026, `SPEC-1.0-RECOVERY.md`). No program of `examples/` or `tests/` hit either case, and the generated C of every existing program is unchanged (`tools/compare_c.py`, 11 modes).

| 1.0.0 | Condition | Fix |
| --- | --- | --- |
| The program stopped with `FASCON PANIC 0x000f own region header corrupted or freed twice` instead of returning `Err(FaultError)`: an `own` was freed at the end of the section scope and freed again in the fault branch of the last commit point | an `own` local of the section that is moved on some path (for example `let k = if c { consume(h) } else { 0 };`), and a fault latched by the last expression of the section | the section scope is closed before the last commit point, so its values are dropped once on either path |
| An `own` leaked (`heap_live_blocks()` stayed one higher after the section) | an `own` moved out of a local for a call (`let k = consume(h);`) when the commit point just before that call finds the latch already set (an earlier stale access in the section) | temporaries moved out for a call are registered until the call takes them and dropped on the error path |

Regression test: `tests/ok/catch_recover.fsc` (cases 1 and 2 print the heap blocks left after each recovery: 0).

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

## 6. `extern "C"` の呼び出しの間の、C からの呼び戻しが検査に入っていなかった

C++ との相互運用を SPEC-1.0 の保証と照らし合わせていて見つけたものです（2026-12）。`extern "C"` の取り込みは効果を持たないことに
なっていましたが、呼び出しの間に C の側は、そのプログラムの公開の `extern "C"` の関数（本体のあるもの）をどれでも呼べ、その関数は
表の行を解放したり書き換えたりできます。コンパイラはこれを見ていなかったので、呼び戻しについては、古い Id・借用・スタックの保証が
成り立っていませんでした。影響を受けうるのは、公開の `extern "C"` の関数と取り込みの呼び出しの両方を持つプログラムだけです。
`examples/` と `tests/` の 279 本の生成 C は `tools/compare_c.py` の 11 のモードのすべてで変わらず、`lib/crypto/ffi_bridge.fsc`
（C が動いている間に公開の関数がその表を読み書きする）のスタックの証明も変わりません。

| 1.0.0 での症状 | 起きる条件 | 直した内容 |
| --- | --- | --- |
| 呼び戻しが行を解放した Id が「生きていると証明済み」のままで、そのあとの `@a[id]` も `get` / `get_mut` も世代の検査なしで通り、解放した行へ書いてその値を表示した（`tests/cpp_bridge/callback_value.fsc` は `7 0 5` を表示して終了コード 0） | 表の行を解放する公開の `extern "C"` の関数を、取り込みの呼び出しの間に C が呼び戻し、呼んだ側がその行の Id を呼び出しのあとで使う | 取り込みの呼び出しは、公開の `extern "C"` の関数すべてを呼び出し先に持ち、その効果を持つ: 呼び出しのあとは証明が消え、`get` は None、`@a[id]` は次のコミット点でパニック 0x000D |
| ルックアップの束縛（`if let Some(j) = @a.get_mut(id)`）が呼び出しをまたいで生きている間に、呼び戻しがその行を解放・書き換えできた | 上と同じで、束縛が取り込みの呼び出しをまたぐとき | F2502。C の関数と、それが呼び戻しうる公開の関数を名指しする（関数ポインタを通した呼び出しと同じ） |
| `fascon stack` が C の関数を予算（`--ext-budget`、既定 512 バイト）だけで数え、呼び戻される公開の関数のフレームを足していなかった: `callback_value.fsc` の証明は 656 バイトだったが、呼び戻しを含めると 1,704 バイト | 取り込みの呼び出しと、スタックを使う公開の関数 | C の関数の予算の上に公開の関数のフレームを積む。C を通る閉路（公開の関数がまた取り込みを呼ぶ）は再帰として知らせる |

2026-12 から取り込みが取れるビュー（`&[u8]`・`&[T; N]`・`&T`）にも同じ規則が効きます: 公開の関数がその表を解放しうる・触りうる間は、
行へのビューを渡せません（F2502）。回帰テスト: `tests/err/f2502_callback_value.fsc`・`tests/err/f2502_view_callback.fsc`、
`tests/cpp_bridge/callback_value.fsc`・`callback_view.fsc`（C と C++ の形で実行し、`fascon stack` も）。

## 7. `import` か浮動小数点だけが 1.0 の構文のファイルが、0.1 エンジンへ回っていた

リリースのファイルを配る形のまま（`fascon` の隣に `fascon-core`）でテスト一式を実行していて見つけたものです（2026-12）。エンジンの選び方は
1.0 エンジンの出力に触れないので、どのプログラムの生成 C も変わりません。

| 1.0.0 での症状 | 起きる条件 | 直した内容 |
| --- | --- | --- |
| `fascon build` / `check` と VS Code の拡張の診断が 1.0 のファイルを 0.1 エンジンへ送り、F0001 で断られた（`floating-point literals are not supported in Fascon v0.1.0`、または `expected an item (fn / struct / static), found identifier import`） | `fascon-core` が `fascon` の隣（リリースのファイルの形）か `FASCON_CORE` にあり、`--engine` が `auto` で、そのファイルの 1.0 の構文が `import a::b;` か浮動小数点（`2.4` のようなリテラル、型の位置の `f32` / `f64`）だけのとき。`fascon run` と `fascon qemu` はいつも 1.0 エンジンなので正しかった | `import` と浮動小数点を 1.0 の構文として数える。0.1 エンジンにはどちらも無い（どちらも F0001）ので、0.1 エンジンが受け付けていたファイルの行き先は変わらない |

回帰テスト: `tests/run_tests.py` の「import and floating point with fascon-core present」（`examples/cpp_interop/main.fsc` と小さなファイル 2 つ）。


## 8. `catch_fault`: 最後のコミット点での二重の解放と、漏れる一時値

`catch_fault` に局所回復を足していて見つけたものです（2026-12、`SPEC-1.0-RECOVERY.ja.md`）。`examples/` と `tests/` のプログラムはどちらにも当たっておらず、既存のすべてのプログラムの生成 C は変わりません（`tools/compare_c.py`、11 のモード）。

| 1.0.0 での症状 | 起きる条件 | 直した内容 |
| --- | --- | --- |
| `Err(FaultError)` を返す代わりに `FASCON PANIC 0x000f own region header corrupted or freed twice` で止まった: `own` を区間のスコープの終わりで解放し、最後のコミット点の異常の枝でもう一度解放していた | ある道で移動されうる区間の `own` のローカル（例: `let k = if c { consume(h) } else { 0 };`）があり、区間の最後の式が異常をラッチしたとき | 区間のスコープを最後のコミット点の前に閉じる。どちらの道でも値は 1 回だけ解放される |
| `own` が漏れた（区間のあと `heap_live_blocks()` が 1 多いまま） | 呼び出しのためにローカルから移した `own`（`let k = consume(h);`）で、その呼び出しの直前のコミット点が、すでに立ったラッチを見つけたとき（区間の前のほうの古いアクセス） | 呼び出しのために移した一時値は、呼び出しが受け取るまで登録しておき、エラーの道で解放する |

回帰テスト: `tests/ok/catch_recover.fsc`（場合 1 と 2 が、回復のたびに残ったヒープのブロックを出す: 0）。
