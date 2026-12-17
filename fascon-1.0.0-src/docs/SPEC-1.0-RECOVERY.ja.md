# Fascon 1.0 — `catch_fault` による局所回復（バンプの巻き戻し・フレームの巻き戻し・エラーの道の解放・監視フック）

版は **Fascon 1.0（1.0.0）** のままです。この文書は `catch_fault`（`SPEC-1.0-UNIVERSAL.ja.md`）を、構文を 1 つも増やさずに広げます。キーワード・属性・AST の節は足していません（`src/lexer.rs`・`src/parser.rs`・`src/ast.rs` は同じ）。`--emit-strict-fascon` が書くソースも前と同じです。変わったのは、今ある式の後ろのバックエンドと実行層のフックです（2026-12）。英語版は `SPEC-1.0-RECOVERY.md` です。

```fascon
let r: Result<u64, FaultError> = catch_fault {
    let a = scratch.alloc(Node { v: 1 }).unwrap();   // bump_arena のスロット
    let f = own_alloc([u64; 32]);                    // フレームリージョンの own
    let h = own_alloc([u8; 64]);                     // own のヒープの own
    scratch[a].v + f[0] + h[0] as u64 + pool[p].len as u64   // p は古い Id: ここでラッチが立つ
};
// r は番号 116（ESTALE）の Err(FaultError)。プロセスは止まらず、
// scratch.len() は区間の前と同じで、漏れもない。
```

| エラーの道を持つ区間が元へ戻すもの | 方法 | 費用 |
| --- | --- | --- |
| 区間が確保する `bump_arena` すべての先頭（**区間から呼ぶ関数の確保も含む**） | 入口で `const uint32_t _fcN_bm_<表> = arena_<表>.st.top;`、異常の出口で `f20_bump_rollback(&arena_<表>.st.top, 印)` | 入口で読み 1 回、出口で比較 1 回と格納 1 回 |
| 区間が `own` をフレームリージョンに置くときの、フレームの先頭 | 入口で `fascon_frame_mark()`、異常の出口で `fascon_frame_release(印)` | 入口でポインタ 1 つ、出口で格納 1 回 |
| 区間で作った `own` と、移動しかできないハンドル（`Dma`・`SpeBuf`・`GpuBuf`・`Qubit`・`QReg`・`OptMode`・`OptBus` など） | スコープの出口と同じ解放の糊を、エラーの道でも通す。ローカルから移したがまだ呼び出しに渡していない一時値も解放する | エラーの道だけ |
| ラッチ | 今までどおり: 区間がラッチを取り込んで `Err(FaultError)` にし、呼び出し元のラッチを戻す | 同じ |

例外表も、巻き戻しの探索も、`setjmp` / `longjmp` も、確保もありません。出口は 1.0.0 の `catch_fault` と同じローカルな `goto` で、そのあとに決まった数の格納が続くだけです。巻き戻すものの無い区間（バンプの確保・フレームの own・解放の要る値のどれも無い）は、1.0.0 とまったく同じ C になります。

## 1. 印の取り方

- **バンプのアリーナ。** 区間の確保の効果を流れの解析（`flow::block_effects`）から取ります。区間そのものの `bump_arena` への `alloc` と、区間が呼ぶすべての関数の推移的な効果です。効果のあるアリーナごとに印を 1 つ取ります。区間から呼ぶ関数がバンプのアリーナから確保して Id を返す（「昇格した」スロット）場合も、巻き戻しはそのスロットの下まで先頭を戻します。
- **フレームリージョン。** 区間が `own` / `own_alloc` の値をフレームリージョンに置いて束縛し、外へ移さないとき、入口で `fascon_frame_mark()` を取ります。呼び先は戻るときに自分のフレームのブロックを返すので、印が要るのは区間そのもののフレームの使い方だけです。
- **解放する値。** 区間で宣言した、解放の糊の要る型のローカルをすべて登録します。呼び出しのためにローカルから移した一時値（`_mvN`）は、呼び出しが受け取るまで登録しておきます。エラーの道では、それぞれをちょうど 1 回解放します。

巻き戻しはアリーナごとに O(1) です。バンプのアリーナはスロットを 1 つずつ返さないので、先頭を戻すことがすべてです。返したスロットの数は監視フックに渡します（§3）。

巻き戻したスロットの Id が区間の外へ出ていても（異常の前に外側の変数へ入れた）、宙に浮いた参照にはなりません。バンプの Id はスロットの世代を持ち、ルックアップは `添字 < 先頭` と世代を確かめ、そのスロットを次に確保すると世代が 1 進みます。そうした Id は、呼び出しリージョンの出口で巻き戻した Id と同じく、`get` では None、`@a[id]` では ESTALE のラッチになります。

### あわせて直したもの（`ERRATA-1.0.md` の §8）

1.0.0 では、ある道で移動されうる区間のスコープの `own` が、区間のスコープの終わりと、最後のコミット点の異常の枝とで 2 回解放されました（`FASCON PANIC 0x000f own region header corrupted or freed twice`）。また、呼び出しのために一時値へ移した `own` は、その呼び出しの前のコミット点がすでに立ったラッチを見つけると漏れていました。どちらも直しました: 区間のスコープは最後のコミット点の前に閉じ、渡しかけの一時値はエラーの道で解放します。`examples/` と `tests/` の既存のプログラムはどちらにも当たっておらず、生成 C は変わりません。

## 2. 局所回復を断る場所: F3107

局所回復が戻すのは、走っているコアの状態だけです。共有の境界をまたぐ場所ではコンパイル時に断り、プログラムは 1.0.0 のふるまい（異常はシステム全体の安全な停止）のままになります。

| F3107 になるとき | 理由 |
| --- | --- |
| `catch_fault` が字句の上で `critical { .. }` の中にある | critical の区間は共有のデータを書きかけているかもしれず、エラーの道で抜けると裂けた状態を見せてしまう |
| `catch_fault` が critical の中から（どんな呼び出しの鎖でも）呼ばれうる関数にある | 同じこと。呼び出し 1 つ先にある（注記が critical の中の呼び出しを指す） |
| 区間が `shared` のアリーナへ書く: 格納・`alloc`・`free`。区間から呼ぶ関数の中でも | ほかのコアがもう見ているかもしれない書き込みは取り消せない |

検査は `src/universal.rs`（`catch_bounds`・`critical_reach`）にあります。対処: `catch_fault` を critical の外（呼び出し元）へ出し、共有のアリーナへは区間が `Ok` を返してから書きます。

## 3. 監視フック `fascon_plat_fault_recovered`

```c
#include "fascon_fault_hook.h"          /* または FASCON2_FAULT_RECOVERY 付きの fascon2_rt.h */

typedef struct fascon_fault_recovery {
    uint32_t size;        /* sizeof(fascon_fault_recovery_t)。構造体は後ろにだけ伸びる */
    uint32_t flags;       /* FASCON_RECOVER_BUMP (1) | FASCON_RECOVER_FRAME (2) | FASCON_RECOVER_DROPS (4) */
    int64_t err;          /* FaultError の番号（ESTALE 116・EOVERFLOW 75・EFAULT 14・EIO 5 など） */
    const char *site;     /* catch_fault の "ファイル.fsc:行:桁" */
    uint32_t flt;         /* ラッチのビット */
    uint32_t bump_slots;  /* この回復で返したバンプのスロットの数 */
} fascon_fault_recovery_t;

void fascon_plat_fault_recovered(const fascon_fault_recovery_t *info);
```

- 回復 1 回につき 1 回、巻き戻しと解放のあとに呼ばれます。呼ぶのは巻き戻しを出した区間だけです。ポインタは呼び出しの間だけ有効です。
- 既定は実行層の実装の中の何もしない**弱シンボル**です。ほかに定義が無ければ、エラーの道で空の関数を 1 回直接呼ぶだけで、成功の道では何もかかりません。
- ボードの支援パッケージ（`fascon_plat_*` の層）かアプリケーションが、強い定義で置き換えます: エラーの計数・テレメトリ・ウォッチドッグの方針など。`fascon run` はソースの隣の `<名前>.fault.c` をプログラムと一緒にビルドします（`<名前>.accel.c` と同じ）。`fascon pkg` はそのファイルに「native C: catch_fault recovery hook」のラベルを付けます。
- 決まり: 強い定義は 1 つだけ（BSP とアプリの両方に置かない）。フックの中で異常を起こさない。

生成 C に `#define FASCON2_FAULT_RECOVERY 1` が出るのは、巻き戻しを出す区間があるときだけです。フック・その構造体・`f20_bump_rollback` / `f20_fault_recovered` は、その印のもとにだけあります。

## 4. 見えるように

`fascon regions` は `catch_fault` の区間ごとに 1 行を出します。

```
  catch_fault  fn main  行 17  → bump_arena `scratch` の先頭を入口の印へ（1 回の格納）、フレームリージョンの先頭を入口の印へ、
                                  エラーの道でも解放: o: own [u8; 32]、監視フック fascon_plat_fault_recovered（弱シンボル。未定義なら何もしない）
  catch_fault  fn main  行 28  → 巻き戻すものなし（ラッチを戻して Err(FaultError) を返すだけ。呼び先は自分の状態を戻してから戻る）
```

## 5. 品質ゲート

| ゲート | 確かめ方 |
| --- | --- |
| 構文を増やさない | `src/lexer.rs`・`src/parser.rs`・`src/ast.rs` は同じ。`tests/ok` と `examples` のすべてのファイルの厳格形の往復 |
| 既存の C は同じ | `python3 tools/compare_c.py`（11 のモード）と、既存のすべてのプログラムを 1.0.0 のコンパイラとバイト単位で比べる検査 |
| 漏れも先頭のずれも無い | `tests/ok/catch_recover.fsc`: バンプ・フレーム・ヒープの確保の直後の古い Id、呼び先のラッチされたあふれ、呼び先の異常、ループで 1,000 回の回復、成功の場合。先頭のずれと残ったヒープのブロックを出す（すべて 0）。gcc と clang の ASan + UBSan + LeakSanitizer で走らせる |
| フック | `tests/ok/catch_hook.fsc` + `catch_hook.fault.c`（回復 5 回・スロット 10・印 7）。ファイルが無いときの弱い既定。`include/fascon_fault_hook.h` と実行層が、どちらを先に取り込んでも C11 と C++17 で一致 |
| 断る場所 | `tests/err/f3107_catch_in_critical.fsc`・`f3107_catch_called_from_critical.fsc`・`f3107_catch_shared_write.fsc` |
| 形 | `--columns on / mirrored / off`・`--emit-cpp`・gcc / clang の `-Wall -Wextra -Werror` |
