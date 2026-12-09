# Fascon 1.0 — 量子プログラミング拡張（qpu_arena・移動専用の Qubit と QReg・自動バッチの QPU オフロード）

版の名前は **Fascon 1.0（1.0.0）のまま**です。この文書は、`gpu_arena`（`SPEC-1.0-HPC.ja.md` §3）と移動専用の型（`own`・`Dma`・`GpuBuf`）の仕組みを量子ビットへ広げ、**複製不可能定理（No-Cloning Theorem）をコンパイル時に強制しながら**、多くの量子ビットを使うアルゴリズム（レジスタと for ループ）・大きなシミュレーション（外部の計算エンジンの読み込み）・装置との往復の少ない実行（コマンドの自動のバッチ化）を両立する拡張を説明します。英語版は `SPEC-1.0-QPU.md` です。

| 追加 | ソースでの形 | 節 |
| --- | --- | --- |
| 量子ビットの表と型 | `qpu_arena @q: Qubit[N];`、`Qubit<@q>`、`QReg<@q, N>`、`QpuFence<@q>` | §1 |
| 1 本の量子ビットのゲートと測定（複製不可能定理の強制） | `@q.h(&mut a)`、`@q.cx(&mut a, &mut b)`、`@q.measure(a)`、`@q.reset(a)` | §2 |
| 量子レジスタ（添字のゲートと for ループ） | `@q.alloc_reg(N)`、`@q.h_at(&mut r, i)`、`@q.cx_at(&mut r, i, j)`、`@q.measure_reg(r)`、`@q.reset_reg(r)` | §3 |
| 有効範囲の出口の自動のリセットと警告 | F2714 | §4 |
| 回路のバッチ実行（QPU への非同期のオフロード） | `@q.dispatch(回路, ショット数)`、`@q.reclaim(f)`、`@q.reclaim_wait(f)` | §5 |
| コマンドの列（自動のバッチ化）とプラットフォームの API | `f20_qpu_cmd_t`、`fascon_plat_qpu_*` の 6 つ | §6・§7 |
| PC の状態ベクトルのシミュレータと外部の計算エンジン | `bsp/host`、`FASCON_QPU_SEED`、`FASCON_QPU_LIB` | §8 |
| スタブ | `--qpu=off`（F2713）、`#[allow(qpu_stub)]` | §9 |

## 0. 不変条件（品質ゲート）

| ゲート | 確かめ方 |
| --- | --- |
| qpu_arena を使わない既存のプログラムの生成 C は 1 バイトも変わらない（注釈と空白を除く） | `python3 tools/compare_c.py`（`tests/golden_c.json` との照合）。さらに追加の前のコンパイラと、`examples/`・`tests/`・`bench/`・`lib/`・`boards/` の 266 本を 15 のモード（既定・`--columns mirrored / off`・`--nontemporal on`・`--fast-math`・`--gpu=off`・`--gc=off`・`--qpu=off`・`--target rtos / generic-os / hpc / i686 / armv7m / x86_64 / aarch64`）で比べ、生成 C・エラーと警告の番号・厳格形がすべて同じ |
| ライフタイム・ジェネリクス・生ポインタ・`unsafe`・0.1 専用の構文を足さない。新しいキーワードは文脈依存 | `qpu_arena` は項目の先頭で `qpu_arena 名前:` の形のときだけ。`Qubit`・`QReg`・`QpuFence` は同じ名前の構造体があればそちらが勝つ。`Qubit<@q>` の `<@q>` は `Id<@a>` と同じアリーナの引数、`QReg<@q, 8>` の `8` は配列の長さ（`[T; 8]`）と同じコンパイル時の整数で、どちらも型引数ではない。属性はふつうの `#[..]`（`#[allow(qpu_stub)]`） |
| 外部クレートゼロ | `Cargo.toml` の依存は無いまま。大きなシミュレータとの連携は、実行時に共有ライブラリを読み込む `FASCON_QPU_LIB`（§8）で行う |
| 生成 C はプラットフォームのフックだけを呼ぶ | 生成 C に量子 SDK・スレッドの API・インラインアセンブリを書かない。装置への道は runtime の `f20_qpu_*` から `fascon_plat_qpu_*` の 6 つだけ（§7）。`tests/run_tests.py` が生成 C と runtime の QPU の節を検査する |
| 新しい番号は辞書・規則・修正に | F2710〜F2715 を `data/dictionary.json`（日英）・`data/rules.json`・`data/fixes.json` に。流用する F0382・F0499 の説明にも量子ビットとレジスタの場合を足した。`python3 tools/sync_dictionary.py && python3 tools/check_dictionary.py` |
| パッケージの安全性ラベル | `src/pkg.rs` の `scan_text` が `qpu_arena`・`Qubit`・`QReg`・`QpuFence` を "Quantum / QPU offload" に分類する |
| 厳格形の往復 | `--emit-strict-fascon` は `qpu_arena 名前: Qubit[N];`・`#[allow(qpu_stub)]`・`Qubit<..>`・`QReg<.., N>`・`QpuFence<..>`・ゲートの `&mut` を残し、厳格形をコンパイルし直すと同じ C になる |
| オプトアウト | `--qpu=off`（FASCON_QPU=off）: シミュレータも外部のライブラリも使わないスタブ（§9） |

## 1. 宣言と型

### 1.1 `qpu_arena`

```fascon
qpu_arena @qpu:;             // 容量を省くと上限の 4096 本を管理する
qpu_arena @lab: Qubit[64];   // 論理量子ビット 64 本の表（容量は 1〜4096: F2710）
qpu_arena @aux: [8];         // 要素の名前は省ける
```

- 容量は**論理量子ビットの数**です。1 本の量子ビットは 1 本、レジスタ `QReg<@q, N>` は N 本と数え、合わせて容量を超える確保は None になります。装置（PC のシミュレータは 16 本）がそれだけ持つとは限らず、装置に空きが無いときも None です。
- スロットの値は、プラットフォーム層が割り当てた**装置の量子ビットの番号と本数**（u64 の `[本数 32 | 番号 32]`）です。CPU からスロットを読み書きする道は無く（`@q[h]` と `for id in @q` は F2711）、量子ビットの状態が古典の値になるのは測定だけです。
- 表はふつうのアリーナと同じ世代つきの表（`.bss.fascon_arena`）で、全コアで 1 つの実体です（マルチコアの gpu_arena・dma_arena と同じ。2 つのルートから触るには `critical` が要る: F2601）。列（完全列化・写しの列）にはしません。
- EL0 のユーザープログラムには書けません（F2803）。

### 1.2 `Qubit<@q>` と `QReg<@q, N>`: 移動専用の量子ビット

```fascon
let q0: Qubit<@qpu> = @qpu.alloc().unwrap();         // 1 本の量子ビット（|0>）
let q1: Qubit<@qpu> = @qpu.alloc().unwrap();
let reg: QReg<@qpu, 8> = @qpu.alloc_reg(8).unwrap();  // 連続した 8 本のレジスタ（|00000000>）
```

- `@q.alloc()` は `Option<Qubit<@q>>`、`@q.alloc_reg(N)` は `Option<QReg<@q, N>>` を返します。N はコンパイル時の整数（リテラルか整数の static）で、1〜4096、かつ表の容量以下です（F2710。容量を超えるレジスタは決して確保できないので、コンパイル時に止める）。
- どちらも**アフィン型**（移動専用で、有効範囲の出口で自動的に解放される）です。**コピーできず、`.clone()` もありません**（F0599: 複製不可能定理）。値渡し・`let b = a;`・測定・リセットで移動し、移動した後の使用は F0382 です。
- **保存できません**（F2712）: 置けるのはローカル・引数・戻り値と、その Option・配列だけです。構造体のフィールド（`#[wire]`・`#[stable_abi]` を含む）・アリーナの要素（shared arena・gc_arena を含む）・own・チャネル・static に置くと、ワイヤ・ABI・共有の表・GC を通して同じ量子ビットに 2 か所から届いてしまうからです。`extern "C"` の境界も渡れません（F3601）。
- ゲートは量子ビット（レジスタ）を `&mut` で借ります。ゲートが書き換えるのは装置の状態で、ハンドルの値は変わらないので、`let q`（mut なし）のままでかまいません（`bind_mmio` のハンドルと同じ）。`&mut` は排他の印です。
- 測定もリセットもされずに有効範囲を出た量子ビット・レジスタは、|0> へリセットして返します（§4。警告 F2714）。
- `q.index()` はスロットの添字（u32）を返します（状態は読みません）。

### 1.3 `QpuFence<@q>`: 回路の実行の引換券

コピーできる 64 ビットの値 `[番号 32 | 添字 32]`（dispatch の通し番号と、仕事の表の位置）です。dispatch だけが作り、整数から作る道はありません（F2711）。

## 2. 1 本の量子ビットのゲートと測定

```fascon
@qpu.h(&mut q0);                                // アダマール
@qpu.x(&mut q0);                                // パウリ X
@qpu.rz(&mut q0, 1.5707963);                    // 回転（角度は f64）
@qpu.cx(&mut q0, &mut q1);                      // 制御 NOT（q0 = 制御、q1 = 標的）: もつれを作る
let m0: u8 = @qpu.measure(q0);                  // q0 はここで消え、古典ビット 0 / 1 になる
let m1: u8 = @qpu.measure(q1);
// @qpu.x(&mut q0);                             // F0382: 測定した量子ビットはもう無い
// @qpu.cx(&mut q1, &mut q1);                   // F0499: 自分自身との制御ゲートは複製に当たる
```

| メソッド | 引数 | 意味（行列は計算基底 \|0>, \|1> で） |
| --- | --- | --- |
| `h` `x` `y` `z` | `&mut q` | H = [[1, 1], [1, -1]] / √2、パウリ X・Y・Z |
| `s` `sdg` `t` `tdg` | `&mut q` | S = diag(1, i)、S†、T = diag(1, e^(iπ/4))、T† |
| `rx` `ry` `rz` | `&mut q, θ: f64` | RX(θ) = [[c, -is], [-is, c]]、RY(θ) = [[c, -s], [s, c]]（c = cos θ/2、s = sin θ/2）、RZ(θ) = diag(e^(-iθ/2), e^(iθ/2)) |
| `p` | `&mut q, θ: f64` | 位相 P(θ) = diag(1, e^(iθ)) |
| `cx` `cy` `cz` | `&mut 制御, &mut 標的` | 制御つきの X・Y・Z |
| `swap` | `&mut a, &mut b` | 入れ替え |
| `cp` `crz` | `&mut 制御, &mut 標的, θ: f64` | 制御つきの P(θ)・RZ(θ) |
| `measure` | `q`（値） | 計算基底で測って u8 の 0 / 1。状態はその結果へ崩れ、量子ビットは \|0> へ戻して返す（q は消える） |
| `reset` | `q`（値） | 測らずに \|0> へ戻して手放す（q は消える） |
| `alloc` | なし | `Option<Qubit<@q>>`（\|0>） |
| `len` / `capacity` | なし | 持っている量子ビットの数（レジスタは N 本と数える） / 容量（usize） |

ほかの名前（`cnot`・`hadamard`・`free` など）は F2710 です（自動修正が `cx`・`h`・`reset` を出します）。

### 2.1 複製不可能定理をどこで止めるか

| 書き方 | 結果 | 理由 |
| --- | --- | --- |
| `@q.measure(a); @q.x(&mut a);` | F0382 | 測定（とリセット・受け渡し）で量子ビットは移動して消える |
| `@q.cx(&mut a, &mut a)`、`&mut` の引数 `r` で `@q.swap(r, r)` | F0499 | 同じ量子ビットを 1 つの呼び出しで 2 回 `&mut` で借りた（自分自身との制御ゲート = 複製） |
| `@q.cx_at(&mut r, i, i)`、`@q.cz_at(&mut r, 2, 2)` | F2715 | レジスタの中で制御と標的が同じ量子ビット（§3）。実行時に同じになればパニック 0x0014 |
| `let b = a.clone();` | F0599 | 量子ビットとレジスタに clone は無い |
| `fn f(r: &mut Qubit<@q>) { @q.measure(r) }` | F0507 | 借りた量子ビットは持ち主のもの。消すときは値で受け取る（レジスタの measure_reg も同じ） |
| `fn f(a: &Qubit<@q>, b: &Qubit<@q>) { @q.cx(a, b) }` | F0596 | 共有参照は同じ量子ビットへ 2 つありうるので、ゲートは `&mut` だけ |
| 構造体・アリーナ・own・チャネル・static への保存 | F2712 | 移動検査が追えない場所へ量子ビットが出る |
| 別の qpu_arena の量子ビットを混ぜる・`Qubit<ふつうの表>`・`for`・`@q[h]` | F2711 | 量子ビットは表ごとの型。スロットを読むことは観測になる |

`if let Some(q) = slot` のように Option の**場所**を対象にすると、`q` は場所への参照として束ねられるので、測るときは `if let Some(q) = slot.take()` で取り出してから渡します（own と同じ。参照から値で渡そうとすると F0507・F0515）。実行時にも、古いハンドル（来ないはずのもの）と、同じ量子ビットへの 2 量子ビットのゲートは `FASCON PANIC 0x0015` で止めます（二重の守り）。

## 3. 量子レジスタ `QReg<@q, N>`（添字のゲートと for ループ）

配列の要素は値で取り出せない（F0507）ので、量子ビットの配列を for で回すのは不便です。レジスタは連続した N 本を 1 つのハンドルにまとめ、**レジスタ全体を `&mut` で借りたまま、量子ビットを添字で指して**ゲートを掛けます。量子フーリエ変換のような多くの量子ビットのアルゴリズムを、ふつうの for ループで書けます。

```fascon
let reg: QReg<@qpu, 8> = @qpu.alloc_reg(8).unwrap();
for i in 0..8 {
    @qpu.h_at(&mut reg, i);                   // レジスタの i 番目に H（範囲は実行時に確かめる）
}
@qpu.cx_at(&mut reg, 0, 1);                   // 制御 0、標的 1
@qpu.cp_at(&mut reg, 3, 0, 0.785398);         // 角度のあるゲートは添字の後ろに角度
let bits: u64 = @qpu.measure_reg(reg);        // レジスタ全体を消して測る: 量子ビット i の結果がビット i
// あるいは @qpu.reset_reg(reg); で測らずに手放す
```

| メソッド | 引数 | 意味 |
| --- | --- | --- |
| `alloc_reg` | `N`（コンパイル時の整数） | `Option<QReg<@q, N>>`。連続した N 本の \|0..0>。N は 1〜4096 で容量以下（F2710） |
| `<ゲート>_at`（`h_at` `x_at` … `rz_at` `p_at`） | `&mut r, i [, θ]` | 1 量子ビットのゲートをレジスタの i 番目に |
| `cx_at` `cy_at` `cz_at` `swap_at` `cp_at` `crz_at` | `&mut r, 制御, 標的 [, θ]` | 2 量子ビットのゲートをレジスタの 2 本に |
| `measure_reg` | `r`（値） | 全体を測って u64（量子ビット i → ビット i）。64 本まで（それより大きいレジスタは F2710）。r は消える |
| `reset_reg` | `r`（値） | 全体を測らずに \|0..0> へ戻して手放す。r は消える |

- 添字は整数の式です（型は問わない。for ループの変数もそのまま渡せる）。実行時に範囲（0〜N-1）を確かめ、外なら `FASCON PANIC 0x000C`（配列と同じ）。定数で範囲外ならコンパイル時に F0608 です。
- **2 量子ビットのゲートの制御と標的**: 同じ定数、または同じ変数（`cx_at(&mut r, i, i)`）なら F2715。実行時に計算した添字がたまたま同じになったら、装置へ送らずに `FASCON PANIC 0x0014` で止まります（gpu_arena の装置の失敗と同じ番号）。1 本の量子ビットどうしの F0499 に当たる検査を、レジスタの中の添字について行うものです。
- レジスタと 1 本の量子ビットを取り違えると F2711（`@q.measure(reg)` には「measure_reg を使う」、`@q.h(&mut reg)` には「h_at を使う」と出る）。
- 引数として貸すときは `r: &mut QReg<@q, 4>`、渡して消すときは `r: QReg<@q, 4>` で、N は型の一部です（違う N は型が合わない）。

## 4. 有効範囲の出口の自動のリセットと警告 F2714

Qubit・QReg を持つローカル・引数が、測定・リセット・受け渡しのどれもされないまま有効範囲を出ると、デストラクタ（有効範囲の出口の後始末。own・Dma・GpuBuf と同じ仕組み）が量子ビットを |0> へリセットし、スロットと装置の量子ビットを返します。**早い return・`?`・break・continue で出る道でも同じ**なので、量子ビットは漏れません。

```fascon
fn maybe_measure(early: bool) -> u64 {
    let r = @qpu.alloc_reg(4).unwrap();      // F2714（警告）: r は early の道で測られずに出る
    @qpu.h_at(&mut r, 0);
    if early {
        return 99;                           // ここで r は自動的に reset_reg される
    }
    @qpu.measure_reg(r)
}
```

ただし、測らずに捨てた状態は失われ（もつれた相手はそのとき崩れる）、意図しない捨て忘れのことが多いので、コンパイラは**警告 F2714** を出します。

- 警告は宣言の場所に出し、出口（`}`・return・`?`・break・アームの終わり）を注記で示します。どれかの道で量子ビットを持ったまま出るなら出します（前向きのデータフロー解析で「持っているかもしれない」を追い、合流では和を取る）。
- 対象: 関数の終わり・ブロックの終わり・早い return・`?` によるエラーの返却・break・continue・`if let` / `match` のアームの終わり（値で束ねた量子ビット）・量子ビットを持つ変数への代入（前の量子ビット）・文の値として捨てる `@q.alloc().unwrap();`。
- 出さないもの: `Option<Qubit<..>>` の場所（実行時に None かもしれない）、到達しないコード、測定・リセット・受け渡しを済ませた量子ビット。
- 結果が要らないなら、出る前に `@q.reset(q)`（レジスタは `@q.reset_reg(r)`）と書けば意図がはっきりし、警告は消えます。クイックフィックスが出口の前にこの 1 行を差し込みます（言語サーバーと `fascon explain ファイル --line 行 --code F2714`）。

## 5. 回路のバッチ実行（QPU への非同期のオフロード）

```fascon
qpu_arena @qpu: Qubit[64];
extern "C" fn bell_count(k: u32) -> u32;   // 回路のファイルが数えた結果
static BELL: u32 = 1;

fn main() {
    let f: QpuFence<@qpu> = @qpu.dispatch(BELL, 1000);   // 1000 ショットを QPU へ（待たない）
    while !@qpu.reclaim(f) {                              // 待たない確認: 終わっていれば true
        // 古典の計算を続ける
    }
    @qpu.reclaim_wait(f);                                 // 終わるまで待つ（Sleep 効果）
    print_int(bell_count(0) as i64);
}
```

- `dispatch(circuit: u32, shots: u32) -> QpuFence<@q>`、`reclaim(f) -> bool`（待たない）、`reclaim_wait(f)`（待つ。Sleep 効果: `critical`・並列走査・割り込みハンドラから届く関数の中では F2603、`rcu_read`・`#[trap]` の中では F3203。`atomic { }` の本体は 1 つの代入だけなので、そこに書くと既存の F3201）。量子ビットのハンドルは取らないので、対話の量子ビットとは独立です。`reclaim_wait` は待つ前にコマンドの列（§6）を送ります。
- 仕事の表は qpu_arena ごとに 64 本で、n 番目の dispatch は表の (n - 1) % 64 番を使います。前の仕事がまだなら終わるまで待ってから使うので、表から押し出された引換券の仕事は必ず終わっています（そのような引換券の reclaim は true）。reclaim は何度呼んでも同じ答えです。
- 回路はソースの隣の `<名前>.qpu.c` に C で書き、`FASCON_QPU_CIRCUIT(番号)` で登録します（`fascon run` が一緒にビルドする。事前にコンパイルした回路）。1 ショットごとに呼ばれ、レジスタはショットごとに |0..0> から始まります。量子ビットは 0〜15 の番号で指し、`fascon_qpu_job_gate1 / gate2 / measure` か、コマンドの配列をまとめて走らせる `fascon_qpu_job_batch` を使います。結果は回路のファイルの変数に数え、`extern "C"` の関数で Fascon へ渡します（ワーカーが終えた数を release で書き、reclaim が acquire で読むので、true のあとに読めば見える）。

```c
#include "fascon2_rt.h"
static uint32_t counts[4];
FASCON_QPU_CIRCUIT(1) {
    fascon_qpu_job_gate1(job, FASCON_QPU_H, 0u, 0.0);
    fascon_qpu_job_gate2(job, FASCON_QPU_CX, 0u, 1u, 0.0);
    const uint8_t a = fascon_qpu_job_measure(job, 0u), b = fascon_qpu_job_measure(job, 1u);
    counts[(a << 1) | b]++;
}
uint32_t bell_count(uint32_t k) { return counts[k & 3u]; }
```

## 6. コマンドの列による自動のバッチ化

実機の QPU は、ゲートを 1 つずつ送ると通信の往復が計算より長くかかります。そこで runtime（`runtime/fascon2_rt.h`）は qpu_arena ごとに**コマンドの列**（`F20QpuQueue`、長さ `FASCON2_QPU_QUEUE` = 256。送るたびに先頭へ戻る輪）を持ち、ゲートはすぐには装置へ出さずに列へ積みます。

- **送る時**: `measure`・`measure_reg`・`reclaim_wait` が呼ばれたとき、列が満杯になったとき。そこで `fascon_plat_qpu_flush_batch` を 1 回呼び、たまったコマンドをまとめて装置で実行します。順序を保つため、レジスタのリセット（`reset_reg` と有効範囲の出口）の前と、装置の空きが足りない alloc（列の RESET で返す量子ビットを待つ）でも送ります。
- **if で書けるフィードフォワード**: 測定の結果は送った直後に返るので、`if @q.measure(a) == 1 { @q.x(&mut b); }` のような古典の分岐はふつうのコードのまま書けます。分岐のあとのゲートは次の送信に入ります。
- 1 本の量子ビットの測定は「MEASURE を積む → 送る → 結果を読む → その量子ビットを返す RESET を積む」で、RESET は次の送信に乗ります。1 本のリセット（`reset` と有効範囲の出口）も RESET を積むだけです。`measure_reg` は N 個の MEASURE を 1 回の送信に入れ（64 本まで入るよう列は 64 以上）、そのあと `fascon_plat_qpu_reset_range` でレジスタを返します。
- 列は qpu_arena ごとの全コアで 1 つの表と同じく、F2601（`critical`）の規則で守られます。スタブ（§9）では列はコマンドを持ちません。

例（`tests/qpu/plugin.fsc` を `FASCON_QPU_LIB` の見本の計算エンジンで走らせたもの）: 40 本のレジスタへの 40 個のゲート・2 本の量子ビットの X・CX・SWAP と 2 回の測定・20 本のレジスタへの 10 個の X と measure_reg は、**4 回の送信（77 個のコマンド）**と 2 回の reset_range になります。

## 7. プラットフォームの API

生成 C は runtime の `f20_qpu_*` を呼び、それが次の 6 つのフックだけを呼びます（`FASCON2_QPU` のときだけ宣言される）。

```c
typedef struct {
    uint16_t op;      /* 種類（上の 8 ビット）| ゲートの番号（下の 8 ビット） */
    uint16_t q0;      /* 装置の量子ビット（2 量子ビットのゲートの制御） */
    uint16_t q1;      /* 2 量子ビットのゲートの標的 */
    double   param;   /* 角度（使わないゲートは 0.0） */
} f20_qpu_cmd_t;

uint32_t fascon_plat_qpu_alloc(uint32_t qpu_id, uint32_t count);   /* count = 1（Qubit）か N（QReg）。連続した count 本の先頭の番号。空きが無ければ FASCON_QPU_NONE */
void     fascon_plat_qpu_flush_batch(uint32_t qpu_id, const f20_qpu_cmd_t *cmds, uint32_t len, uint8_t *out_meas);
void     fascon_plat_qpu_reset_range(uint32_t qpu_id, uint32_t base_idx, uint32_t count);   /* |0> へ戻して装置へ返す */
int      fascon_plat_qpu_dispatch(uint32_t qpu_id, uint32_t circuit_id, uint32_t shots, uint64_t *out_fence);  /* 0 = 積んだ */
int      fascon_plat_qpu_poll(uint64_t fence);                                              /* 終わっていれば 0 以外 */
void     fascon_plat_qpu_wait(uint64_t fence);
```

| `op` の種類 | 意味 |
| --- | --- |
| `FASCON_QPU_OP_GATE1`（0x0100）\| ゲート | q0 に 1 量子ビットのゲート（`FASCON_QPU_H`(1)〜`FASCON_QPU_P`(12)） |
| `FASCON_QPU_OP_GATE2`（0x0200）\| ゲート | q0 = 制御、q1 = 標的の 2 量子ビットのゲート（`FASCON_QPU_CX`(32)〜`FASCON_QPU_CRZ`(37)。SWAP は対称） |
| `FASCON_QPU_OP_MEASURE`（0x0300） | q0 を計算基底で測り、結果（0 / 1）を同じ位置の `out_meas[k]` へ。状態はその結果へ崩れる |
| `FASCON_QPU_OP_RESET`（0x0400） | q0 を \|0> へ戻して装置へ返す（返した量子ビットは次の alloc で使ってよい） |

- `qpu_id` は qpu_arena の番号（`ARENA_<名前>_QPU_ID`、宣言の順に 0 から）。コマンドは装置の番号を 16 ビットで持つので、runtime は 65536 を超える番号を使いません。
- ボードのパッケージ（`FASCON2_BOARD_QPU` を定義する）や別のバックエンドは、コンパイラを変えずにこの 6 つを差し替えられます。QPU の層を持たないベアメタル（`FASCON2_QPU_STUB`）では、runtime がスタブ（§9 と同じ動き）になり、フックは呼びません。

## 8. PC のシミュレータと外部の計算エンジン（`bsp/host/fascon2_plat_host.c`）

### 8.1 組み込みの状態ベクトルのシミュレータ（16 量子ビット・依存なし）

- 最大 **16 量子ビット**。状態は 2^16 = 65,536 個の複素数（実部と虚部の double の配列、合わせて約 1 MiB）で、**最初の alloc のときに確保**します（qpu_arena を宣言しても使わなければメモリを取らない。回路のバッチ実行のレジスタも最初の dispatch で確保）。外部のライブラリは使いません（C ライブラリの数学関数も使わない）。
- 速さ: 割り当て中の量子ビットのいちばん大きい番号 + 1 = nq とし、振幅は [0, 2^nq) だけを回します（それより上の量子ビットは |0>）。量子ビットは小さい番号から連続した空きを割り当て、上が空けば nq は縮みます。
- どの qpu_arena の量子ビットも 1 つのレジスタに並び（別の表どうしはゲートでつながらないので積の状態のまま）、フックは錠で 1 つずつ実行します（別々のコアの別の表から同時に来ても安全）。16 本を超える確保は None です。
- 測定: 1 の確率 p1 = Σ |振幅|^2 で 0 / 1 を選び、合わない振幅を 0 にして 1 / √p で正規化し直します。リセット（返却）は測ってから、1 なら X で |0> へ戻します。
- **乱数の種**: splitmix64。環境変数 `FASCON_QPU_SEED`（10 進か 0x の 16 進）で固定すると、何度走らせても同じ測定の並びになります。sin / cos / sqrt を C ライブラリを使わずに計算するので、**OS・CPU が違っても同じビット**です（x86-64・i686・armv7 で確かめた）。無ければ OS の乱数（/dev/urandom）と時刻から種を作ります。
- 回路のバッチ実行: dispatch は仕事を FIFO（256 本）に積み、1 本のワーカースレッドが別のレジスタで走らせます。引換券は 1 から増える番号で、終わった数を release で書き、poll は acquire で読みます。終了時（exit・panic）は積んだ仕事を終えてから終わります。
- 雑音のない理想のシミュレーションです（デコヒーレンス・ゲートの誤りは真似ない）。

### 8.2 外部の計算エンジン（`FASCON_QPU_LIB`）

17 本以上の大きな計算や GPU を使うシミュレータ、クラウドの装置のドライバは、**共有ライブラリとして実行時に読み込みます**。Fascon の側（Cargo.toml・生成 C）には何も足しません。

```sh
FASCON_QPU_LIB=/path/to/libqpu_backend.so fascon run main.fsc     # Linux（macOS は .dylib）
set FASCON_QPU_LIB=C:\path\to\qpu_backend.dll                      # Windows（LoadLibrary）
```

- ライブラリは §7 と**同じ名前・同じ形**の関数を公開します: `fascon_plat_qpu_alloc`・`fascon_plat_qpu_flush_batch`・`fascon_plat_qpu_reset_range` は必須、`fascon_plat_qpu_dispatch`・`_poll`・`_wait` は 3 つそろえて任意（無ければ回路のバッチ実行は組み込みのワーカーとシミュレータで走る）。`f20_qpu_cmd_t` の形と `op` の値だけが約束で、ヘッダーを読む必要もありません（`tests/qpu/plugin_backend.c` が見本）。
- 最初の alloc（か dispatch）のときに Linux / macOS は `dlopen`、Windows は `LoadLibraryA` で読み込み、標準エラーに `[host] qpu: FASCON_QPU_LIB=…` と 1 行出します。読めない・関数が足りないときは理由を出して `FASCON PANIC 0x0015` で止まります（黙って組み込みのシミュレータへ戻ると、使える量子ビットの数などが食い違うため）。
- 読み込んだライブラリへの呼び出しも、組み込みのシミュレータと同じ錠で 1 つずつ行います。
- `fascon run` は、glibc 2.34 より前の Linux では `-ldl` を付けてもう一度リンクを試します（dlopen が別のライブラリにあるため）。

## 9. `--qpu=off` と `#[allow(qpu_stub)]`

`--qpu=off`（FASCON_QPU=off）は `FASCON2_QPU_OFF` を定義します。runtime はスタブになり、`fascon_plat_qpu_*` を呼ばず、シミュレータも外部のライブラリの読み込みもリンクされません（余分な費用なし）。

| 操作 | スタブ |
| --- | --- |
| alloc / alloc_reg | スロットの番号をそのまま装置の番号に（容量まで確保できる） |
| ゲート | 何もしない（列にも積まない） |
| measure / measure_reg | いつも 0 |
| dispatch | 登録した回路を呼んだコアで、スタブのレジスタ（ゲートは何もせず、測定は 0）の上でその場で shots 回走らせ、すぐ完了する |

コンパイラは qpu_arena ごとに 1 回警告します（F2713）。CI などでスタブで動かすのが意図どおりなら、その qpu_arena に `#[allow(qpu_stub)]` を付けると警告が消えます（自動修正もこれを差し込む）。

## 10. エラーと警告

| 番号 | 重さ | いつ |
| --- | --- | --- |
| F2710 | エラー | qpu_arena の容量・`QReg` の N が 1〜4096 の外、レジスタが表の容量を超える、64 本を超えるレジスタの measure_reg、存在しない量子ゲート・操作 |
| F2711 | エラー | 別の qpu_arena の `Qubit` / `QReg` / `QpuFence` を混ぜた、1 本の量子ビットとレジスタを取り違えた、引換券の代わりに整数などを渡した、qpu_arena でない表の `Qubit<@a>`、`for id in @q`、`@q[h]` |
| F2712 | エラー | `Qubit` / `QReg` を構造体（`#[wire]`・`#[stable_abi]` を含む）・アリーナの要素（shared arena・gc_arena を含む）・own・チャネル・static に保存しようとした |
| F2713 | 警告 | qpu_arena のあるプログラムを `--qpu=off` でコンパイルした（`#[allow(qpu_stub)]` で外れる） |
| F2714 | 警告 | `Qubit` / `QReg` が measure / reset で消費されずに有効範囲を出て、自動的にリセットされた（§4） |
| F2715 | エラー | レジスタの 2 量子ビットのゲートで、制御と標的が同じ定数・同じ変数（実行時に同じならパニック 0x0014） |
| F0382 | エラー（流用） | measure / measure_reg・reset / reset_reg・受け渡しのあとの量子ビット・レジスタを使った |
| F0499 | エラー（流用） | 2 量子ビットのゲートに同じ量子ビットを 2 回 `&mut` で渡した |
| F0608 | エラー（流用） | `_at` のゲートの定数の添字がレジスタの外 |
| F2603 / F3203 | エラー（流用） | `reclaim_wait`（Sleep 効果）を `critical`・並列走査・割り込みハンドラから届く関数の中で（F2603）、`rcu_read`・`#[trap]` の中で（F3203）呼んだ |

| パニック | いつ |
| --- | --- |
| `FASCON PANIC 0x0014` | レジスタの 2 量子ビットのゲートで、実行時に制御と標的の添字が同じになった |
| `FASCON PANIC 0x000C` | `_at` のゲートの添字がレジスタの外（配列と同じ） |
| `FASCON PANIC 0x0015` | 古い量子ビットのハンドル、1 本の量子ビットへの 2 量子ビットのゲート（ふつうは F0499 で先に止まる）、回路のバッチ実行を出せない、`FASCON_QPU_LIB` を読めない |

## 11. 報告と道具

- `fascon regions`: `arena qpu  Qubit[64]` の行に、スロットの値（装置の番号と本数）・コマンドの列を送る時・使うフック（`fascon_plat_qpu_alloc / flush_batch / reset_range / dispatch / poll / wait`）・移動専用の約束を出します。
- パッケージの安全性ラベル: `qpu_arena`・`Qubit`・`QReg`・`QpuFence` は "Quantum / QPU offload"。
- 生成 C: 量子ビット・レジスタはふつうの Id と同じ表現（0 = None）、引換券は uint64_t。ゲートは `arena_<名前>_gate1(FASCON_QPU_H, q0, 0.0)`・`arena_<名前>_gate2_at(FASCON_QPU_CX, r, 8u, i, j, 0.0)` のような読める呼び出しになり、装置へ出す前にラッチを確かめます（コミット点）。
- 言語サーバーと `fascon fix`: §12 の自動修正。`fascon explain` は F2710〜F2715 の数理的解説（`data/rules.json`）を出します。警告（F2713・F2714）も `--line` か `--code` で指せば説明します。
- VS Code 拡張: `qpu_arena`・`Qubit`・`QReg`・`QpuFence` の色分けと、スニペット `qpu_arena`・`bell`・`qreg`・`qdispatch`・`FASCON_QPU_CIRCUIT`。

## 12. 自動修正（`data/fixes.json`）

| 番号 | 修正 |
| --- | --- |
| F2710 | 容量を 64 にする（`Qubit[N]` → `Qubit[64]`）。`cnot` → `cx`、`hadamard` → `h`、`phase` → `p`、`cphase` → `cp`、`free` → `reset` |
| F2711 | ふつうの表のハンドルなら `Qubit<a>` → `Id<a>` |
| F2712 | 量子ビットの代わりに測った古典ビットを保存する（`Qubit<..>` → `u8`） |
| F2713 | `#[allow(qpu_stub)]` を qpu_arena の前に差し込む |
| F2714 | 有効範囲の出口（`}`・return・アームの終わり）の前に `@q.reset(q);`（レジスタは `@q.reset_reg(r);`）を差し込む。文の値として捨てる量子ビットは `@q.reset(@q.alloc().unwrap())` にする |
| F2715 | 標的を次の量子ビットにする（`i, i` → `i, i + 1`） |

修正はコンパイルし直して検証します。

## 13. テスト

- `tests/ok/qpu_bell_state.fsc`（+ `qpu_bell_state.qpu.c`）: ベル状態 256 回の相関、GHZ 状態、ゲートの恒等式（HZH = X、T^4 = Z、RX(π)、制御ゲートなど）、関数への貸し出しと受け渡し、Option の場所と take、有効範囲の終わりのリセット、16 本の上限、回路のバッチ実行（待たない reclaim・reclaim_wait・仕事の表を一周以上）。出力は乱数の種によらない。`--qpu=off` の出力は `qpu_bell_state.off.expected`。
- `tests/ok/qpu_qft_reg.fsc`: `QReg<@qpu, 4>` の量子フーリエ変換と逆変換（16 通りの x がいつも戻る）、for ループの添字で 8 本のレジスタに GHZ 状態、測らずに早く return したレジスタの自動の解放（100 回くり返しても漏れない。F2714 の警告が出る）。
- `tests/qpu/seed.fsc`: 同じ `FASCON_QPU_SEED` で同じ並び（x86-64・i686・armv7 で同じビット）、別の種で別の並び。
- `tests/qpu/drop_warn.fsc`: F2714 の 4 つの行（早い return・main の終わり・if let のアーム・文の値）と、測定・reset_reg・受け渡しのあとに警告が出ないこと。
- `tests/qpu/self_index.fsc`: 実行時に制御と標的の添字が同じになると `FASCON PANIC 0x0014`。
- `tests/qpu/plugin.fsc` + `plugin_backend.c`: `FASCON_QPU_LIB` で共有ライブラリに任せる（40 本のレジスタ、4 回の送信・77 個のコマンド）。読めないライブラリはパニック 0x0015。
- `tests/run_tests.py` の qpu_arena の節: 生成 C と runtime が `fascon_plat_qpu_*` の 6 つだけを使い、ゲートは列に積むだけであること、ASan + UBSan と TSan（ベル状態とレジスタ）、gcc / clang の `-Werror`（シミュレータとスタブ）、`--qpu=off`（F2713・シミュレータをリンクしない）、`#[allow(qpu_stub)]`、regions、パッケージのラベル。
- `tests/err/`: `f0382_qpu_use_after_measure.fsc`・`f0382_qpu_use_after_reset.fsc`・`f0382_qpu_reg_use_after_measure.fsc`・`f0499_qpu_self_cnot.fsc`・`f0499_qpu_self_swap_reborrow.fsc`・`f0507_qpu_measure_borrowed.fsc`・`f0507_qpu_reg_measure_borrowed.fsc`・`f0596_qpu_gate_shared_ref.fsc`・`f0599_qpu_clone.fsc`・`f0608_qpu_reg_index_const.fsc`・`f2603_qpu_wait_in_critical.fsc`・`f2603_qpu_wait_in_irq.fsc`・`f2710_qpu_capacity.fsc`・`f2710_qpu_unknown_gate.fsc`・`f2710_qpu_reg_size.fsc`・`f2710_qpu_reg_measure_wide.fsc`・`f2711_qpu_*.fsc`（6 本）・`f2712_qpu_*.fsc`（6 本）・`f2715_qpu_reg_self_cnot.fsc`・`f2715_qpu_reg_const_same.fsc`・`f3203_qpu_wait_in_rcu.fsc`。
- 厳格形の往復は `tests/ok` のほかのファイルと同じく検査されます。Windows（Wine）でも、レジスタのプログラムと `FASCON_QPU_LIB`（DLL を LoadLibrary で読む）が同じ出力になることを確かめました。

## 14. 保証の範囲と限界

- 確かめたのは PC の状態ベクトルのシミュレータ・スタブ・見本の計算エンジン（`plugin_backend.c`）だけで、実際の QPU やメーカーの SDK では動かしていません。ボードの QPU の層は利用者が §7 のフックで足します。
- 組み込みのシミュレータは雑音のない理想の計算で、同時に 16 量子ビットまでです。表の容量（〜4096）は論理量子ビットの数で、装置がそれだけ持つとは限りません（足りなければ alloc が None）。
- 量子ビットの移動・借用の検査は、ほかの移動専用の型と同じくローカルの束縛を追います。保存を禁じる（F2712）のはそのためです。マルチコアと割り込みの安全性は、ほかの全コアで 1 つの表と同じ規則（F2601・F2603）で決まります。
- F2714 は「どれかの道で持ったまま出る」を知らせる警告で、量子ビットの漏れは警告が無くても起きません（デストラクタが必ず返す）。
