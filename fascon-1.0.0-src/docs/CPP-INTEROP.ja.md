# Fascon 1.0 と C++ の相互運用（`--emit-cpp` と `tools/cpp_bridge.py`）

**日本語** | [English](CPP-INTEROP.md)

Google の Carbon は、C++ のテンプレート・継承・生ポインタを言語の仕様へ直接取り込もうとして、仕様とコンパイラが膨らみ、
メモリ安全とデータ指向の最適化（True SoA・SIMD）を守りにくくなりました。Fascon 1.0 は C++ を言語へ取り込まず、
境界を薄く保つ 2 つの道具だけを足します（2026-12、版は 1.0.0 のまま）。

| 道具 | 向き | 何をするか |
| --- | --- | --- |
| `fascon build --emit-cpp`（手段 3） | Fascon → C++ | 生成 C を、C++17 / C++20 のプロジェクトがそのまま翻訳・`#include` できる形で書き出す |
| `tools/cpp_bridge.py`（手段 4） | C++ → Fascon | 既存の C++ のヘッダーから、C++ 側のグルー（`.cpp`）と Fascon 側のモジュール（`.fsc`）を作る |

変わらないもの:

- `--emit-cpp` を付けないときの生成 C は **1 バイトも変わりません**（`python3 tools/compare_c.py` の 11 のモードと、
  リリース済みのコンパイラとの生のバイトの比較で確かめています）。実行層のヘッダー `runtime/fascon2_rt.h` は C としては
  前と同じ字句の並びで、C++ の分岐はすべて `__cplusplus` の中です。
- コンパイラ（`Cargo.toml`）に外部クレートは足していません。`tools/cpp_bridge.py` は Python の標準ライブラリだけで動き、
  コンパイラとは独立しています。
- 言語の変更は 1 つだけです: `extern "C"` の取り込み（本体のない宣言）に、呼び出しの間だけ有効なビューと `f32` / `f64` を
  渡せるようになりました（§3）。ライフタイム注釈・`unsafe`・生ポインタは今までどおりありません。

## 0. すぐ試す

`examples/cpp_interop/` に、状態を持つ C++ のクラス（`counter.hpp` / `counter.cpp`。Fascon のことは何も知らない）と、
それを使う Fascon のプログラム（`main.fsc`）があります。Linux / macOS（Windows は MSYS2 の gcc / g++）で:

```sh
cd examples/cpp_interop
python3 ../../tools/cpp_bridge.py counter.bridge.json          # counter_bridge.cpp と counter_bridge.fsc を作る
fascon build main.fsc --out-dir build                           # build/main.fascon.c と build/fascon2_rt.h
c++ -std=c++20 -O2 -Ibuild -c counter_bridge.cpp counter.cpp   # C++ の側
cc -std=c11 -O2 -DFASCON2_HOSTED_MMIO -Ibuild -c build/main.fascon.c ../../bsp/host/fascon2_plat_host.c
c++ *.o -o cpp_interop
./cpp_interop                                                   # 出力は expected.txt と同じ。最後は 0x000D で止まる（終了コード 70）
```

最後の行で、破棄した C++ のオブジェクトの古い Id を使います。Fascon の世代の検査が C++ へ届く前に止め、
`FASCON PANIC 0x000d a stale Id was used with @a[id]` を出して終了コード 70 で終わります。

Fascon の側も C++ にするには、`fascon build main.fsc --out-dir build --emit-cpp` で `build/main.fascon.cpp` を作り、
`c++ -std=c++20 -O2 -DFASCON2_HOSTED_MMIO -Ibuild -c build/main.fascon.cpp` で翻訳します（出力は同じです）。

## 1. `--emit-cpp`（C++17 / C++20 の形）

### 1.1 使い方

```sh
fascon build app.fsc --emit-cpp            # build/app.fascon.cpp と build/fascon2_rt.h
fascon run app.fsc --emit-cpp              # C++ コンパイラ（c++ / g++ / clang++）で作って実行する
FASCON_CXXFLAGS="-std=c++20 -Werror" fascon run app.fsc --emit-cpp   # C++ の翻訳にフラグを足す
```

ファイルの先頭 20 行に `// fascon-emit: cpp` を書いても同じです（`// fascon-target:` と同じ形の印）。`fascon qemu`・
`fascon bios`・`fascon stack` とボード・EL0 の像は C の出力から作るので、C++ の形では断ります。

### 1.2 書き換えは 9 種類だけ

C の生成の論理（`src/codegen*.rs`）には触れず、できあがった C11 を最後に 1 回だけ書き換えます（`src/codegen_cpp.rs`）。

| # | C11（ふつうの出力） | C++ の形 | 理由 |
| --- | --- | --- | --- |
| 1 | `_Static_assert` / `_Alignof` / `_Alignas` / `_Thread_local` / `_Bool` / `restrict` | `static_assert` / `alignof` / `alignas` / `thread_local` / `bool` / `__restrict__` | C11 だけの綴り |
| 2 | `(fsc_Point){ .x = 1, .y = 2 }` | `fsc_Point{ .x = 1, .y = 2 }` | 複合リテラル → 集約初期化 |
| 3 | `arena_a_alloc(&(fsc_Node){ .v = 7 })` | `arena_a_alloc(f20_cxx_tmp(fsc_Node{ .v = 7 }))` | 一時値の番地。引数の一時値は呼び出しが戻るまで生き、受け手はその場で写す |
| 4 | `(fsc_Opt_i32){ .is_some = false }`、`{ 0 }` | `fsc_Opt_i32{ .is_some = false, .value = {} }`、`{}` | C は省いたメンバーを黙って 0 にするが、C++ は警告する |
| 5 | `void fascon2_main(void) {`、`const T fascon2_*[] = ..`、`extern T f(..);` | `extern "C"` を付ける（初期化子の無い変数は `extern "C" { .. }`） | C の BSP とそのままつながる。C++ の名前空間の `const` は内部結合なので、表も外部結合のまま |
| 6 | `static const f20_type_desc_t X;`（仮定義） | `namespace { extern const f20_type_desc_t X; }` | C++ に仮定義は無い（fascon-gc の型記述子） |
| 7 | `new`・`this`・`class` などの名前 | `new_cxx`・`this_cxx`・`class_cxx` | C++ だけのキーワード |
| 8 | 先頭の注釈 | 注釈に 1 行と `#ifndef __cplusplus #error` | C コンパイラに渡したら止める |
| 9 | 配列の指示子 `[60] = f`、`A \| B` で B が A の検査付き算術の書く値を読む式 | 添字の順の並び（すきまは `{}`）、A を先の 1 つの文に | C++ に配列の指示子は無い。`\|` の左右は順序づけられない（C++ の `-Wsequence-point`） |

指示付き初期化子は C++20 の標準の形です。g++ と clang++ は `-std=c++17` でも拡張として受け付けます（`-Wpedantic` を付ける
なら `-std=c++20` を使ってください）。Fascon の C はメンバーをいつも宣言順に並べるので、C++20 の順序の決まりに合います。

### 1.3 保証と確かめたこと

- `tests/ok` の 66 本（QEMU だけのものと EL0 の像を除く 64 本）をすべて C++ の形にして、`fascon run --emit-cpp` の出力が
  `*.expected` と一致します（g++ 13 と clang++ 18）。
- C の出力が `-Wall -Wextra` で警告ゼロのプログラム（47 本）は、C++ の形も g++ / clang++ の `-std=c++17` / `-std=c++20`
  `-Wall -Wextra -Werror` で警告ゼロです。残りの 17 本の警告は C の出力と同じもの（ソースの使わない変数・定数）で、
  C++ の形が足す警告はありません。
- `runtime/fascon2_rt.h` は `extern "C" { #include "fascon2_rt.h" }` と包んでも、5 つの構成（既定・SMP + generic-os・
  装置 + GC + 浮動小数点 + 暗号・実装つき・実装つきの freestanding）で g++ / clang++ の C++17 / C++20 `-Werror` を通ります。
  C としては 396 の翻訳単位で、前処理の結果が前のヘッダーと 1 文字も違いません（gcc / clang、hosted / freestanding / SMP）。
- 関数と表はどれも C のリンケージなので、C の BSP（`bsp/host/fascon2_plat_host.c` など）と、そのままリンクできます。

### 1.4 C++ のプロジェクトから `#include` する（RAII・seq）

生成されたアリーナの関数（`arena_<名前>_alloc` / `_get` / `_free`）と seq のステップ関数は `static inline` です。C++ の
ファイル 1 つから C++ の形を `#include` すると、C++ の RAII の包みからそれらをインラインで呼べます（間に関数呼び出しは
残りません）。`examples/cpp_interop/raii.fsc` と `raii_host.cpp`:

```cpp
#include <cstdint>
#include "raii.fascon.cpp"   // fascon build raii.fsc の出力（先頭の `// fascon-emit: cpp` で C++ の形）

class JobSlot {   // Fascon の表 @jobs の 1 スロット: コンストラクタで確保、デストラクタで解放
public:
    explicit JobSlot(const fsc_Job &v) noexcept : id_(arena_jobs_alloc(&v)) {}
    ~JobSlot() { if (id_ != 0u) (void)arena_jobs_free(id_); }
    JobSlot(const JobSlot &) = delete;
    JobSlot &operator=(const JobSlot &) = delete;
    fsc_Job *get() const noexcept { return arena_jobs_get(id_); }   // 世代の検査つき。古い Id なら nullptr
private:
    fsc_Id_jobs id_;
};
// seq blink を完了まで: while (!fsc_blink(&state_, &count_)) {}
```

決まり: C++ の形を `#include` するのは 1 つのファイルだけにしてください（実行層の実装と `fascon2_main` を含むため）。
`fascon run` はこの形を作れないので、`raii.fsc` の先頭の注釈のとおりに翻訳します。

### 1.5 C++ の形にできないもの（F3602）

書き換えを確かめられない形はエラー F3602 になり、C++ の形は書き出しません: 括弧が前処理の分岐をまたいで対応する、
呼び出しの引数でない所の `&(T){..}` など（今の Fascon の出力にはありません。この守りは `cargo test` の単体テストで確かめています）。`--emit-cpp` を付けずに C の出力を使うか、
その部分を小さな関数に分けてください。`fascon run --emit-cpp` は 64 ビットの PC だけです（32 ビットの CPU では
`fascon build --emit-cpp` の出力を、その CPU の C++ コンパイラで翻訳してください）。MSVC は対象外です（GCC / Clang だけ）。

## 2. `tools/cpp_bridge.py`（C++ のクラスを Fascon から使う）

### 2.1 流れ

```
counter.hpp（ふつうの C++） ─┐
counter.bridge.json（定義） ─┼→ python3 tools/cpp_bridge.py ─┬→ counter_bridge.cpp（C++ 側のグルー）
data/cpp_bridge_types.json ──┘                                └→ counter_bridge.fsc（Fascon 側のモジュール）
main.fsc: `import counter_bridge;` → counter_bridge::demo_Counter_new(10)? など
```

コンパイラには手を入れません。有志は自分のプロジェクトで定義ファイルと型の表を書き足すだけです。

### 2.2 定義ファイル（JSON。Python 3.11 以上なら TOML も）

| キー | 意味 | 例 |
| --- | --- | --- |
| `name` | 出力の名前（`<name>_bridge.cpp` / `.fsc`） | `"counter"` |
| `module` | Fascon で `import` するときの道。C の名前の接頭辞になる（`a::b` → `a_b__`） | `"counter_bridge"`（既定は `<name>_bridge`） |
| `headers` | 読む C++ のヘッダー（定義ファイルからの道） | `["counter.hpp"]` |
| `include` | グルーが `#include` するもの（既定は `headers`） | `["mylib/counter.hpp"]` |
| `capacity` | スロットの数の既定 | `16` |
| `classes` | つなぐクラス（名前空間つき）と、クラスごとの `capacity`・`methods`（つなぐメンバー関数の名前の一覧） | `{"demo::Counter": {"capacity": 8}}` |
| `structs` | POD 構造体 | `["demo::geo::Vec3"]` |
| `enums` | 列挙 | `["demo::Mode"]` |
| `lengths` | 要素が `uint8_t` でないポインタ + 長さ・`std::span<T>` の固定の長さ（`クラス::関数.引数`） | `{"demo::Counter::mean.values": 4}` |
| `types` | このプロジェクトだけの型の対応（C++ の型 → Fascon の型） | `{"MyIndex": "u32"}` |
| `exceptions` | このプロジェクトだけの例外の対応（表より先に試す） | `[{"cpp": "demo::Frozen", "fault": "EBUSY"}]` |

`--out-dir`（既定は定義ファイルの隣）・`--types`（既定は `data/cpp_bridge_types.json`）・`--check`（書かずに、違えば終了
コード 1。CI 向け）があります。

### 2.3 対応する範囲

| 段 | C++ | Fascon の側 | グルー |
| --- | --- | --- | --- |
| Tier 1 | コンストラクタ | `fn demo_Counter_new(..) -> Result<Id<@cpp_demo_Counter>, FaultError>` | 空いたスロットへ配置 new |
| Tier 1 | デストラクタ | `fn demo_Counter_delete(obj: Id<@cpp_demo_Counter>)` | `std::destroy_at` |
| Tier 1 | const / 非 const / static のメンバー関数 | `fn demo_Counter_value(obj) -> i64` など（static は obj なし） | `self->value()` / `demo::Counter::live()` |
| Tier 1 | `int8_t`〜`uint64_t`・`bool`・`float`・`double`（と `int`・`size_t` など。§2.7） | `i8`〜`u64`・`bool`・`f32`・`f64` | 幅の決まった C の型。幅の変わる型は `static_assert(sizeof(..))` |
| Tier 1 | POD 構造体（上の型・列挙・POD・その配列だけ） | `#[stable_abi] struct demo_geo_Vec3 {..}` と `demo_geo_Vec3_zero()` | 同じ並びの写しと `sizeof` / `alignof` / `offsetof` の `static_assert` |
| Tier 1 | 名前空間 `A::B` | 接頭辞 `A_B_` | — |
| Tier 1 | `enum class E : uint8_t` | `const E_Name: u8 = ..;` | `static_cast` |
| Tier 1 | 別のつないだクラスの参照 `const Other &` | `Id<@cpp_Other>` | そのスロットのオブジェクト |
| Tier 2 | `std::span<const uint8_t>` / `const uint8_t *, size_t` | `&[u8]`（`&mut [u8]`） | `f20_slice_t *` から span / ポインタと長さ |
| Tier 2 | `std::span<const T, N>`・`std::span<T>` / `const T *, size_t`（`lengths` で N） | `&[T; N]`（`&mut [T; N]`） | `T *` と N |
| Tier 2 | `T &` / `T *`（1 つの値） | `&mut T`（`const` なら `&T`） | `T *` |
| Tier 2 | `noexcept` でない関数（例外を投げうる） | `-> Result<T, FaultError>`（`?` が使える） | `try { .. } catch (...)` → FaultError の番号 |
| Tier 2 | 多重定義 | `add_i64` / `add_f64`（Fascon の型の接尾辞。引数なしは `_void`） | 同じ |
| Tier 2 | `using RingF4 = Ring<float, 4>;` | `demo_RingF4_*` | テンプレートの引数を入れて読む |
| 対象外 | 特殊化していないテンプレート・多重継承・仮想基底・RTTI（`dynamic_cast`）・持ち主の分からないポインタ / 参照 / イテレータの返却・`std::string` / コンテナ・演算子・可変長引数 | — | 定義ファイルで頼むとエラー、ヘッダーの中にあるだけなら注を出して飛ばす |

対象外のものを使いたいときは、C++ の側に Tier 1 / 2 に収まる **薄いファサードのクラスを 1 枚** 書き、それをつなぎます（§2.8）。

### 2.4 生成されるもの

Fascon 側（`counter_bridge.fsc` の一部）:

```rust
arena @cpp_demo_Counter: u32[8];        // C++ のスロットの番号を持つ世代つきの表
extern "C" fn bridge_demo_Counter_add_i64(cpp_slot: u32, delta: i64) -> i32;

// C++: void add(std::int64_t delta)
fn demo_Counter_add_i64(obj: Id<@cpp_demo_Counter>, delta: i64) -> Result<(), FaultError> {
    let cpp_rc = bridge_demo_Counter_add_i64(@cpp_demo_Counter[obj], delta);   // 古い Id はここで 0x000D
    if cpp_rc != 0 {
        return Err(fault(cpp_rc as i64));
    }
    Ok(())
}
```

C++ 側（`counter_bridge.cpp` の一部）:

```cpp
alignas(demo::Counter) unsigned char demo_Counter_store[demo_Counter_CAP][sizeof(demo::Counter)];
bool demo_Counter_live[demo_Counter_CAP];

int32_t counter_bridge__bridge_demo_Counter_add_i64(uint32_t cpp_slot, int64_t delta) {
    demo::Counter *self = demo_Counter_at(cpp_slot);   // 無効なスロットも 0x000D で止める
    try {
        self->add(delta);
    } catch (...) {
        return fault_of_exception();                    // 例外は境界の外へ出さない
    }
    return 0;
}
```

グルーはテンプレートのメタプログラミングも、隠れた動的確保（`new` / `malloc`）も使いません。オブジェクトは静的な表へ
配置 new で置き、`std::destroy_at` で壊します（クラス自身が中で確保するものは、そのクラスの持ち物です）。

### 2.5 安全の仕組み

- **生ポインタは Fascon へ渡りません。** Fascon は `Id<@cpp_<Class>>` だけを持ち、表の要素（`u32`）が C++ のスロットの番号です。
- **解放後の使用・二重解放:** `demo_Counter_delete` はスロットを返して Id を解放するので、世代が進みます。古い Id で
  `@cpp_demo_Counter[obj]` を読むと、世代の検査が C++ を呼ぶ前のコミット点で止めます（パニック 0x000D）。グルーも
  届いたスロットを確かめ、空いていれば同じ 0x000D で止めます（二重の守り）。
- **例外:** `noexcept` でない関数はグルーの中で捕まえ、FaultError の番号（errno と同じ値）にします。対応は
  `data/cpp_bridge_types.json` の上から順（派生クラスが先）で、どれにも当たらなければ `EIO`。コンストラクタの例外と
  スロットの満杯（`ENOMEM`）は `..._new` の `Err` になります。
- **ビュー:** `&[u8]`・`&[T; N]`・`&T` は呼び出しの間だけ有効です。グルーはポインタをどこにも残しません（§3）。
- **C からの呼び戻し（正誤表 6）:** C++ の側が呼び出しの間に、プログラムの公開の `extern "C"` の関数を呼び戻すことが
  あっても検査は崩れません。取り込みの呼び出しは公開の関数すべての効果を持つので、それが解放しうる行の生存の証明は
  呼び出しで消え（そのあとの古い Id は 0x000D で止まる）、その表へのビューや束縛を持ったままの呼び出しは F2502、
  `fascon stack` は C の関数の予算の上に公開の関数のフレームを積みます。ブリッジのグルーそのものは呼び戻しをしません。
- **スレッド:** スロットの表はロックを持ちません。1 つのコアから使うか、呼ぶ側で守ってください。

### 2.6 名前の決まり

- Fascon の名前: `A::B::Class` → `A_B_Class`、関数は `A_B_Class_method`、表は `@cpp_A_B_Class`、POD は `A_B_Struct`、
  列挙の定数は `A_B_Enum_Name`。
- C の名前: `<module の :: を _ に>__bridge_<Class>_<method>`。`import` の道を変えたら `module` も変えて作り直します。
- Fascon のキーワード・組み込み・`cpp_` で始まる名前と同じ引数の名前には `_arg` を付けます。

### 2.7 型の対応を足す

`data/cpp_bridge_types.json`（全体）か、定義ファイルの `types` / `exceptions` / `lengths`（そのプロジェクト）に書きます。

```json
"scalars": { "long": {"fascon": "i64", "c": "int64_t", "size": 8} }
"exceptions": { "list": [ {"cpp": "std::bad_alloc", "fault": "ENOMEM", "header": "<new>"} ] }
```

`size` のある型（`int`・`long`・`size_t` など、幅が処理系で変わる型）は、グルーが `static_assert(sizeof(..) == size)` で
確かめます。Windows（LLP64）では `long` は 4 バイトなので、そのままでは止まります。`types` で `"long": "i32"` のように直してください。

### 2.8 対象外の C++ をつなぐ: ファサード

```cpp
// facade.hpp: std::string と std::vector を Tier 1 / 2 の形にする薄いクラス
class NameTable {
public:
    std::uint32_t add(std::span<const std::uint8_t> utf8);                 // 文字列はバイトのビューで受け取る
    std::uint64_t copy_name(std::uint32_t index, std::span<std::uint8_t> out) const noexcept;   // 書き込んだバイト数
private:
    std::vector<std::string> names_;
};
```

### 2.9 ビルド

グルーは `fascon2_rt.h`（`fascon build` が出力先に書き出す）を読みます。`std::span` を使うヘッダーは C++20、使わなければ
C++17 で翻訳できます。リンクは C++ コンパイラで（例外と C++ の実行時ライブラリのため）。

| OS | C++ の翻訳 | C の翻訳とリンク |
| --- | --- | --- |
| Linux | `g++ -std=c++20 -O2 -Ibuild -c counter_bridge.cpp counter.cpp` | `gcc -std=c11 -O2 -DFASCON2_HOSTED_MMIO -Ibuild -c build/main.fascon.c ../../bsp/host/fascon2_plat_host.c` → `g++ *.o -o app` |
| macOS | `clang++ -std=c++20 ..`（同じ） | `clang ..` → `clang++ *.o -o app` |
| Windows（MSYS2） | `g++ -std=c++20 ..`（同じ） | `gcc .. -D_CRT_SECURE_NO_WARNINGS` → `g++ *.o -o app.exe` |

## 3. 言語の変更: `extern "C"` の取り込みのビューと `f32` / `f64`（2026-12）

Tier 2 のゼロコピーのために、`extern "C"` の境界（F3601）を次のように広げました。表の上の 4 行は前は使えなかった形だけ
なので、既存のプログラムの意味と生成 C は変わりません。最後の行は 1.0.0 の誤りの修正（正誤表 6）で、公開の `extern "C"` の
関数と取り込みの呼び出しの両方を持つプログラムにだけ効きます（`examples/` と `tests/` の 279 本の生成 C は 11 のモードの
すべてで変わりません）。

| | 前 | 今 |
| --- | --- | --- |
| 値で渡る型（取り込みと公開の両方） | 整数・bool・Id・Option<Id>・FaultError | ＋ `f32` / `f64` |
| 取り込み（本体のない宣言）の引数だけ | — | 呼び出しの間だけ有効なビュー: `&[u8]` / `&mut [u8]`（C では `f20_slice_t *`）、`&[T; N]` / `&mut [T; N]`（`T *`）、`&T` / `&mut T`（`T *`）。T は整数・bool・`f32` / `f64`・`#[stable_abi]` の構造体 |
| 公開（本体のある `extern "C"`）の引数と戻り値 | 上の値で渡る型 | 変わらない（ビューは渡せない: F3601） |
| `#[stable_abi]` のフィールド | 整数・bool・その配列・ワイヤ構造体・#[stable_abi] | ＋ `f32` / `f64`（IEEE-754 の binary32 / binary64） |
| 取り込みの呼び出しの効果 | なし（C からの呼び戻しを見ていなかった） | 公開の `extern "C"` の関数すべての効果: 借用との衝突（F2502）・生存証明の失効・`fascon stack` の積み上げ（正誤表 6） |

ビューは Fascon の第二級参照のままです: 借用は呼び出しが戻るまでで、Fascon の側が保存することはできません。C の側は
ポインタを呼び出しの外へ持ち出してはいけません（`tools/cpp_bridge.py` のグルーは持ち出しません）。表の行へのビュー
（`&mut @a[id]`）は世代の検査を通った行だけで、集計の列の写しは呼び出しのあとで作り直されます（`--columns` のどれでも
同じ結果: `tests/cpp_bridge/views.fsc`）。

## 4. ファイルの地図

| ファイル | していること |
| --- | --- |
| `src/codegen_cpp.rs` | `--emit-cpp` の 9 種類の書き換え（C の字句を失わずに読み、括弧を対応させ、項目ごとに書き換える）。`codegen.rs` の子のモジュールで、`generate` の最後で `CgOpts::emit_cpp` のときだけ呼ばれる |
| `src/codegen.rs`・`src/driver.rs`・`src/main.rs`・`src/qemu.rs` | `CgOpts::emit_cpp`・`// fascon-emit: cpp`・`--emit-cpp`・F3602・`<名前>.fascon.cpp`・`fascon run --emit-cpp`（`build_host_cpp`。C の `build_host_as` は変えない） |
| `src/sema.rs`・`src/universal.rs` | §3 の境界の型（F3601）と `#[stable_abi]` の浮動小数点（F3502） |
| `src/types.rs`・`src/flow.rs`・`src/codegen.rs`・`src/stack.rs` | 正誤表 6: 取り込みの呼び出し先に公開の関数を数える（`FnInfo::may_call_back`・`callback_exports`）、F2502 の文面、`fascon stack` の積み上げ（`CgReport::c_callbacks`） |
| `runtime/fascon2_rt.h` | C++ の分岐（`F20_STATIC_ASSERT`・`F20_ALIGNAS`・`F20_LIT`・noreturn・`_Generic` の代わりの多重定義・`f20_cxx_tmp`・ヘッダー全体の `extern "C"`） |
| `tools/cpp_bridge.py`・`data/cpp_bridge_types.json` | ブリッジの生成器と型の表 |
| `examples/cpp_interop/` | 例（`counter.*`・`main.fsc`・生成物・`expected.txt`、RAII の `raii.fsc` / `raii_host.cpp`） |
| `tests/cpp_bridge/`・`tests/err/f3601_extern_c_view_export.fsc`・`f2502_view_callback.fsc`・`f2502_callback_value.fsc`・`f3307_secret_view_extern_c.fsc`・`tests/run_tests.py` | ビューの試験・呼び戻しの試験（`callback_view` / `callback_value`）・読み取りの試験（`tricky`）・自動の試験。`src/codegen_cpp.rs` の単体テスト（`cargo test`）は 9 種類の書き換えと F3602 |

## 5. 確かめたこと・確かめていないこと

確かめたこと（Linux x64、g++ 13.3 / clang++ 18.1）: §1.3 のすべて、`examples/cpp_interop` を Fascon の C の形と C++ の形の
両方で g++ / clang++ の C++20 `-Werror`（グルー）で作って `expected.txt` と同じ出力・最後は 0x000D、`raii` の例で生成関数が
インライン展開されること（オブジェクトに呼び出しが残らない）、`tricky` の読み取り（既定の引数・属性・入れ子の列挙・演算子・
コピー・持ち出せない戻り値の注、テンプレート・多重継承・仮想基底のエラー）、`tools/cpp_bridge.py --check` で生成物が最新、
C からの呼び戻し（`callback_view` / `callback_value` を C と C++ の形で実行して 0x000D、`fascon stack` の積み上げ、F2502）、
暗号モードで `#[secret]` の値のビューを C へ渡すと F3307、`cargo test` の書き換えの単体テスト（F3602 を含む）。
`tools/cross_check.py` の 11 本の C++17 の形を、clang++ 18 のフリースタンディング（`-Werror`）で ARMv7・MIPS64・RISC-V64・
AArch64・x86_64 向けに翻訳し、`bsp/portable-stub` と ld.lld でリンク（55 本、実行はしない）。

確かめていないこと: MSVC（対象外）、Windows と macOS での実行、32 ビットのターゲットでのグルー（`size_t` などの
`static_assert` は 64 ビットの値で書いてあるので、`types` で直す前提です）、複数のスレッドからのスロットの表の利用。
