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

---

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
