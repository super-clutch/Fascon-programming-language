# Fascon 1.0 — Cell 理論・光・量子のオフロード（spe_arena・photonic_arena・quantum_arena・bind_spe）

版の名前は **Fascon 1.0（1.0.0）のまま**です。この文書は、`gpu_arena`（`SPEC-1.0-HPC.ja.md` §3）・`--target hpc`（§4）・移動専用の型（`own`・`Dma`・`GpuBuf`・`Qubit`）の仕組みを、2026-12 に次の 3 つへ広げたものです。

1. **Cell 理論の言語レベルの再現**: ターゲットごとに大きさを決めるローカルストア（`#[local_store(バイト数)]`）を持つ `spe_arena`、純粋なカーネル（`#[spe_kernel]`）、移動専用のハンドル `SpeBuf` / `SpeFence`。Cell Broadband Engine の PPE / SPE の非対称なモデル（管理コアが塊を貸し出し、計算コアは自分のローカルストアだけを読み書きする）です。
2. **光コンピューティング**: 検出か遮断（quench）で消費される移動専用の光モードと光バス（`OptMode`・`OptBus`・`OptFence`）を持つ `photonic_arena` と、光メッシュのオフロード。
3. **共通の ABI を通るゲート型の量子コンピューティング**: `qpu_arena` のハンドルとゲートに汎用ゲートを足し、共通のプラグイン ABI を通して送る `quantum_arena`。

光と量子の表は spe_arena に結びつけられます（`bind_spe`）。すると仕事がローカルストアに収まるタイルへ分けられ、仮想 SPE の上で並列に流れます。共通の C のヘッダ `include/fascon_accel_abi.h` を使うと、コンパイラを変えずにシミュレータ・装置の SDK・FPGA・分散の計算エンジンをつなげます（[CONTRIBUTING.md](CONTRIBUTING.md)）。英語版は `SPEC-1.0-ACCEL.md` です。

| 追加 | ソースでの形 | 節 |
| --- | --- | --- |
| Cell 理論: 塊・ローカルストア・純粋なカーネル | `#[local_store(262144)] spe_arena @spe: T[N];`、`SpeBuf<@spe>`、`SpeFence<@spe>`、`#[spe_kernel]` | §1 |
| 光コンピューティング | `photonic_arena @opt: N;`、`OptMode<@opt>`、`OptBus<@opt, N>`、`OptFence<@opt>` | §2 |
| 共通の ABI を通るゲート型の量子コンピューティング | `quantum_arena @qpu: N;`、`Qubit<@qpu>`、`QReg<@qpu, N>`、`gate1` / `gate2` | §3 |
| 仮想 SPE での自動タイリング | `@opt.bind_spe(@spe);`、`@qpu.bind_spe(@spe);` | §4 |
| 診断 | F2710〜F2715、F2720〜F2725、F2730〜F2735、F3910〜F3911 | §5 |
| 共通のプラグイン ABI と実行層 | `include/fascon_accel_abi.h`、`fascon_plat_accel_*`（6 つ）、`fascon_plat_spe_*`（3 つ） | §6 |
| PC のエンジンとプラグイン | `bsp/host/fascon2_plat_host.c`、`FASCON_*_LIB`、`FASCON_*_SEED` | §7 |
| スタブ | `--spe=off`・`--photonic=off`・`--quantum=off`、`#[allow(spe_stub)]` など | §8 |
| 透明性 | `fascon regions`、`--emit-strict-fascon` | §9 |
| HPC のプロファイル | F3910（警告）、F3911 | §10 |
| 純粋な Fascon のライブラリ | `quantum::bell_qft`・`quantum::cell_statevec`・`photonic::mesh`・`photonic::cell_mesh` | §11 |

## 0. 不変条件（品質ゲート）

| ゲート | 確かめ方 |
| --- | --- |
| 3 つの表のどれも使わない既存のプログラムの生成 C は 1 バイトも変わらない（注釈と空白を除く） | `python3 tools/compare_c.py`: `examples/` と `tests/` のすべてのプログラムを 11 のモード（既定・`--columns mirrored / off`・`--nontemporal on / off`・`--fast-math`・`--lang ja`・`--target x86_64 / i686 / hpc / generic-os`）で、リリース済みの 1.0.0 で記録した `tests/golden_c.json` と照合する。コード生成は先に `codegen.rs`（中心）・`codegen_ir.rs`・`codegen_mono.rs`・`codegen_soa.rs`・`codegen_kernel.rs`・`codegen_tsoa.rs`・`codegen_gc.rs` に分け、同じ照合で確かめた（[ARCHITECTURE.md](ARCHITECTURE.md)） |
| ライフタイム・ジェネリクス・生ポインタ・`unsafe`・0.1 だけの構文を足さない。新しいキーワードは文脈依存 | `spe_arena`・`photonic_arena`・`quantum_arena` は項目の先頭の `名前 @x:` の形でだけキーワード。`SpeBuf`・`SpeFence`・`OptMode`・`OptBus`・`OptFence`・`Qubit`・`QReg`・`QpuFence` は同じ名前の構造体があればそちらを優先し、ハンドルの `<@x>` は `Id<@a>` と同じアリーナの引数（`OptBus<@o, N>` の `N` は `[T; N]` と同じコンパイル時の整数） |
| 外部クレートなし。32 ビットとフリースタンディング | `Cargo.toml` に依存はない。生成 C は `-Werror=int-conversion -Werror=incompatible-pointer-types` で警告なし（テストは gcc と clang の `-Wall -Wextra -Werror`）、`FASCON2_FREESTANDING` と `--target i686 / armv7 / armv7m / armv6m / riscv32` でも通る（スタブは C ライブラリなしの Cortex-M0 / M3・RV32 で動く） |
| ブラックボックスにしない | コマンドの列・SPE の引換券の表・チャネルのビットマップ・ローカルストアのレーンは、大きさがコンパイル時に決まる静的な配列（.bss）。生成 C は malloc を呼ばず、スレッドも作らない（スレッドは装置の層 `bsp/host` の中だけ）。すべての大きさ・ローカルストアの検査・タイリングの分け方・自動の返却・フラッシュの行は `fascon regions` と `--emit-strict-fascon` で見える（§9） |
| 辞書・規則・修正 | 新しい番号は `data/dictionary.json`（日英）・`data/rules.json`・`data/fixes.json` にある。`python3 tools/sync_dictionary.py && python3 tools/check_dictionary.py` が通り、`fascon explain --engine 1` が `tests/err` のどのファイルにも 3 つのステップを出す |
| 厳格形の往復 | `--emit-strict-fascon` の出力をもう一度コンパイルすると同じ C（糖衣は `gate1` / `gate2` / `elem1` / `elem2`、自動の返却は明示の文で書く。§9） |
| パッケージの安全性のラベル | `src/pkg.rs` は 3 つの表を使うプログラムに「Cell-SPE / Photonic / Quantum offload」（Low-Level / Hardware）のラベルを付ける |

## 1. Cell 理論: `spe_arena`・`#[local_store]`・`#[spe_kernel]`・`SpeBuf`・`SpeFence`

ローカルストアはハードウェアの決まった数ではなく、ターゲットごとに書きます。PC の L2（256 KiB〜1 MiB）、スーパーコンピュータの HBM / L2（2〜16 MiB）、マイコンの SRAM（16〜64 KiB）に合わせられます。

```fascon
#[wire(le)]
struct QChunk {
    re: [f64; 4096],
    im: [f64; 4096],
}

#[local_store(262144)]                 // 1,024 B〜16 MiB。省くと 262,144（Cell の SPE の 256 KiB）
spe_arena @spe: QChunk[4];             // 塊 4 つ（1〜4096。省くと 16）。1 つの塊はローカルストアに収まること（F2710）

#[spe_kernel]
fn hadamard_low(c: &mut QChunk, q: u64) {   // 自分の塊と定数だけ（F2712）
    // ...
}

fn main() {
    let h: SpeBuf<@spe> = @spe.alloc(QChunk { re: [0.0; 4096], im: [0.0; 4096] }).unwrap();
    @spe[h].re[0] = 1.0;                              // PPE（呼んだコア）が塊を読み書きする
    let f: SpeFence<@spe> = @spe.dispatch(hadamard_low, 0, h);   // h は SPE へ移る（このあと h を使うと F0382）
    let back: SpeBuf<@spe> = @spe.reclaim_wait(f).unwrap();        // reclaim(f) なら待たない（終わっていれば Some）
    @spe.free(back);
}
```

- **要素**は POD（整数・浮動小数点数と、それらの配列・構造体）だけです（F2714）。要素 1 つが塊 1 つで、ローカルストアへ丸ごと写すので `#[local_store]` に収まらなければなりません（F2710）。表を `for` で回すことはできません（F2711）。
- **操作**: `alloc`・`free`・`dispatch(カーネル, 引数, h)`・`reclaim(f)`・`reclaim_wait(f)`（Sleep の効果）・`local_store()`・`len()`・`capacity()`。別の spe_arena の `SpeBuf` / `SpeFence` は F2711 です。
- **カーネル**: `#[spe_kernel] fn k(chunk: &mut T, arg: u64)`（引数は整数か浮動小数点数で、省いてもよい。結果は返さない）。自分の塊の上の純粋な計算として検査します。ヒープ・ほかのアリーナ・I/O・システムコール、それらをする関数の呼び出しはどれも F2712 です。塊のポインタは `restrict` で、ループにはベクトル化の指示 `F20_SPE_SIMD`（clang）が付き、`F20_SPE_KERNEL` は hot の印です。
- **生成 C**: カーネルごとの DMA の踏み台 `fsc_spe_dma_<表>_<カーネル>` が空いたローカルストアのレーンを取り、塊を写し込み（get）、カーネルを走らせて、写し戻します（put）。レーンは `static FASCON_MAYBE_UNUSED F20_ALIGN128 uint8_t arena_<表>_ls[LANES][LS]`（`LANES = min(64 MiB / LS, 8)`）で、`_Static_assert(sizeof(T) <= LS)` が C でも F2710 を確かめます。装置へは実行層の `f20_spe_*` と 3 つのフック `fascon_plat_spe_dispatch / poll / wait` だけで届きます。古い `SpeBuf`（や 1 枚の引換券の 2 度目の回収）はパニック 0x0014 か `None` になります。

## 2. 光コンピューティング: `photonic_arena`・`OptMode`・`OptBus`・`OptFence`

```fascon
photonic_arena @opt: 256;              // 光モード 1〜4096 本（`photonic_arena @opt:;` は 4096）

fn main() {
    let m0: OptMode<@opt> = @opt.alloc().unwrap();       // 真空のモード
    let m1: OptMode<@opt> = @opt.alloc().unwrap();
    @opt.single_photon(&mut m0);
    @opt.phase_shift(&mut m0, 1.5707963);
    @opt.beam_splitter(&mut m0, &mut m1, 0.785398, 0.0); // 同じモードを 2 度は F0499
    let p0: u32 = @opt.photon_detect(m0);                // m0 を消費する（もう一度使うと F0382）
    let x1: f64 = @opt.homodyne(m1, 0.0);                // 角度 0 の直交位相

    let bus: OptBus<@opt, 16> = @opt.alloc_bus(16).unwrap();   // 連続した 16 本のモード（1〜64）
    @opt.beam_splitter_at(&mut bus, 0, 1, 0.785398, 0.0);       // 同じ定数の添字は F2725
    let hits: u64 = @opt.detect_bus(bus);                       // ビット i = モード i が光子を数えた
}
```

- **素子**はモードを `&mut` で借ります: `phase_shift(m, φ)`・`displace(m, r, φ)`・`single_photon(m)`・`beam_splitter(a, b, θ, φ)`・`mzi(a, b, θ, φ)`。光バスではそれぞれの `_at` の形で、モードを添字で選びます。汎用の形 `elem1(&mut m, 番号, p0, p1)`・`elem2(&mut a, &mut b, 番号, p0, p1)`・`elem1_at`・`elem2_at` は `include/fascon_accel_abi.h` の `FASCON_OPT_*` の番号を取ります（128〜255 はプラグインのための番号）。知らない素子は F2720 で、知っている素子の一覧が出ます。
- **読み出しはハンドルを消費します**: `photon_detect(m)`（光子数 u32）・`homodyne(m, θ)`（直交位相 f64）・`detect_bus(bus)`（u64 の検出のマスク）。`quench(m)` と `quench_bus(bus)` は読まずに真空へ戻します。どれかの道でこれらのどれもされずに有効範囲を出たモード・バスは自動で遮断され、警告 F2724 が出ます（§2.1）。
- **メッシュのバッチ実行**: `@opt.dispatch_mvm(メッシュ, 波長の数)` は、C で `FASCON_OPT_MESH(番号)` として登録したメッシュ（`<名前>.accel.c`。プログラムと一緒にビルドされる）の行列ベクトル積を始め、`OptFence<@opt>` を返します。`reclaim(f)` / `reclaim_wait(f)` で待ちます。
- **しまう場所**: 光モード・バスはローカル・引数・戻り値と、それらの Option・配列にだけ置けます。`#[wire]`・`#[stable_abi]`・`#[secret]`・shared arena・gc_arena・bump_arena・static は F2722、別の表や `for id in @opt` は F2721 です。光バスの 2 入力の素子で、実行時に添字が等しくなったときは、装置へ何も届かないうちにパニック 0x0015 で止まります。

### 2.1 自動の遮断・リセットが起きる場所（F2724 / F2734）

流れの解析（`flow.rs`）はすべての道を追います: 早い return・`?`・`break`・`if` の両方の枝・`match` のすべてのアーム。合流では「まだ持っているかもしれない」ハンドルの集合を枝の和にするので、片方の枝だけで検出したモードは、もう一方の道の有効範囲の出口で遮断されます。自動の返却もふつうのコードです: `fascon regions` がその行を並べ、厳格形は明示の文（`opt.quench(m); // automatic quench (F2724)`）として書き、それをコンパイルしても同じ C になります。

## 3. ゲート型の量子コンピューティング: `quantum_arena`

```fascon
quantum_arena @qpu: 1024;              // 量子ビット 1〜4096 本

fn main() {
    let q0: Qubit<@qpu> = @qpu.alloc().unwrap();
    let q1: Qubit<@qpu> = @qpu.alloc().unwrap();
    @qpu.gate1(&mut q0, 1, 0.0, 0.0, 0.0);          // 汎用: FASCON_QUANTUM_H = 1
    @qpu.h(&mut q0);
    @qpu.cnot(&mut q0, &mut q1);                    // = cx。同じ量子ビットを 2 度は F0499
    let r: QReg<@qpu, 8> = @qpu.alloc_reg(8).unwrap();    // 連続した 8 本（1〜64）
    @qpu.cnot_at(&mut r, 0, 1);                     // 同じ定数の添字は F2735（実行時はパニック 0x0016）
    let b0: u8 = @qpu.measure(q0);
    let bits: u64 = @qpu.measure_reg(r);
    @qpu.reset(q1);
}
```

- ハンドル（`Qubit<@q>`・`QReg<@q, N>`・`QpuFence<@q>`）、ゲート `h x y z s sdg t tdg rx ry rz p u3` と `cx（= cnot） cy cz swap cp crz`（レジスタには `_at`）、測定・リセット・複製不可能の検査は `qpu_arena` と同じです（[SPEC-1.0-QPU.ja.md](SPEC-1.0-QPU.ja.md)）。汎用の形 `gate1(&mut q, 番号, p0, p1, p2)`・`gate2(&mut a, &mut b, 番号, p0, p1, p2)`・`gate1_at`・`gate2_at` は `FASCON_QUANTUM_*` の番号を取ります（1 量子ビットは 1〜13、13 = U3(θ, φ, λ)。2 量子ビットは 32〜37。128〜255 はプラグイン用）。
- `qpu_arena` と違い、`quantum_arena` は共通のプラグイン ABI（`fascon_plat_accel_*`、§6）を通るので、1 つのプラグインで光と量子の表を受け持て、`bind_spe` でタイリングできます。回路のバッチ実行は、`<名前>.accel.c` で `FASCON_QUANTUM_CIRCUIT(番号)` として登録した回路を `@q.dispatch(番号, ショット数)` で走らせます。
- 診断 F2730〜F2735 は `qpu_arena` と共通です（Cell の番号が F2710〜F2715 を使えるよう、2026-12 に F2710〜F2715 から F2730〜F2735 へ移しました）。容量と幅は F2730、別の表・`for`・添字は F2731、しまう場所は F2732、`--quantum=off` は F2733（警告）、自動のリセットは F2734（警告）、レジスタの同じ添字は F2735 です。

## 4. 自動タイリング: `bind_spe`

```fascon
#[local_store(262144)]
spe_arena @spe: Tile[8];
quantum_arena @qpu: 64;
photonic_arena @opt: 128;
@qpu.bind_spe(@spe);                   // トップレベル: 初期化から結びつく（静的）
@opt.bind_spe(@spe);                   // 関数の中の文: その文から結びつく
```

- **量子**（ゲート融合と塊の並列）: タイルはローカルストア / 16 バイトの振幅で、セルの下位 log2(LS / 16) 量子ビットです（256 KiB なら 2^14 振幅）。そのビットに掛かる続いたゲートを融合し（1 つの流れは最大 64 ゲート）、タイルごとにキャッシュの中で掛けます。上位ビットの塊は仮想 SPE へダブルバッファリングで並列に流れます。完全にもつれた `QReg<@qpu, 16>` は 1 MiB のセルで、2^14 の塊 4 つです。
- **光**（空間・深さ・波長）: `dispatch_mvm` のメッシュを、両側を光円錐の分だけ重ねた空間のモードのブロック・メッシュの深さのタイル（MZI の列）・波長（WDM）の塊に分け、1 つのブロックがローカルストアに収まる大きさにして、ピンポンの面で並列に流します。
- **検査**: 結びつけられるのは光と量子の表だけで、相手は spe_arena だけです（F2721 / F2731。qpu_arena は F2730）。ローカルストアは最小のタイルを持てなければなりません: 量子は 32,768 バイト（1,024 振幅のバッファ 2 つ）、光は 16,384 バイト（伝達行列の 16 × 16 のブロックと 16 波長の光の場のバッファ 2 つ）（F2715）。
- 単純モード（`bind_spe` なし）・自動タイリング・手書きの `#[spe_kernel]` は、どれか 1 つでも組み合わせても使えます（段階的なオプトイン）。

## 5. エラーと警告

| 番号 | 意味 |
| --- | --- |
| F2710 | spe_arena の塊 1 つが `#[local_store]` を超える。ローカルストア（1,024 B〜16 MiB）か容量（1〜4096）が範囲外。存在しない操作 |
| F2711 | 別の spe_arena の `SpeBuf` / `SpeFence`、型の取り違え、spe_arena でない表、`for id in @spe` |
| F2712 | `#[spe_kernel]` がローカルストアの外（ヒープ・ほかのアリーナ・I/O・システムコール）を触る、形が違う。カーネルでない関数の dispatch |
| F2713（警告） | spe_arena を `--spe=off` でコンパイルした（塊はメインメモリの上でその場で 1 つずつ走る） |
| F2714 | spe_arena の要素が POD でない（own・Id・参照・ハンドル・Option・関数ポインタ） |
| F2715 | `bind_spe` に渡した spe_arena のローカルストアが最小のタイルに足りない |
| F2720 | 光の表の容量（1〜4096）・バスの幅（1〜64）が範囲外、存在しない素子・操作 |
| F2721 | 別の表の光モード・バス・引換券、ふつうのアリーナの `OptMode<@a>`、`for id in @opt`、添字 |
| F2722 | 光モード・バスを `#[wire]` / `#[stable_abi]` / `#[secret]`・shared な表・gc_arena・bump_arena・static にしまった |
| F2723（警告） | photonic_arena を `--photonic=off` でコンパイルした |
| F2724（警告） | 光モード・バスが検出も遮断もされずに有効範囲を出て、自動で遮断された |
| F2725 | バスの 2 入力の素子（`beam_splitter_at`・`elem2_at` など）の 2 つの添字が同じ定数・同じ変数（実行時はパニック 0x0015） |
| F2730〜F2735 | `qpu_arena` と同じ（§3）。`--quantum=off` は F2733 |
| F3910（警告） | `--target hpc`: 計算コアのルートから届く関数が光・量子の表を操作する（`#[allow(hpc_io)]` で外れる） |
| F3911 | `critical`・`irq`・`rcu_read`・`atomic` の中でのバッチのフラッシュや `reclaim_wait`（光・量子・Cell-SPE） |
| F0382 / F0499 | 流用: dispatch・free・検出・測定・リセットのあとのハンドルの使用、1 つの素子・ゲートで同じモード・量子ビットを 2 度借りる |
| F2603 | 流用: Sleep の効果を持つ操作（`reclaim_wait`）が `irq` / `critical` から届く |

どの番号にも辞書の項目と解説の規則があり、多くにクイックフィックス（`data/fixes.json`）があります: F2724 は有効範囲の出口の前に `@opt.quench(m);`（か `quench_bus`）を差し込み、F2713 / F2723 / F2733 は `#[allow(spe_stub)]` / `#[allow(photonic_stub)]` / `#[allow(quantum_stub)]` を付け、F2725 / F2735 は 2 つ目の添字を次のチャネルにします。

## 6. 共通のプラグイン ABI と実行層

`include/fascon_accel_abi.h` は公開の C のヘッダです（C11 と C++17、`extern "C"`）:

```c
#define FASCON_ACCEL_ABI_VERSION 1u
typedef struct {
    uint16_t domain;   /* 1 = 光、2 = 量子、3 = Cell-SPE */
    uint16_t op;       /* 種類 | 番号（FASCON_ACCEL_OP_*、FASCON_OPT_*、FASCON_QUANTUM_*） */
    uint16_t ch0, ch1;
    double param0, param1, param2;
} f20_accel_cmd_t;     /* 32 バイト（静的な表明で確かめる） */

uint32_t fascon_accel_plugin_abi_version(void);
void fascon_plat_accel_init(uint16_t domain, uint32_t arena_id, uint32_t capacity);
void fascon_plat_accel_flush_batch(uint16_t domain, uint32_t arena_id, const f20_accel_cmd_t *cmds, uint32_t len, double *out_vals);
void fascon_plat_accel_release_range(uint16_t domain, uint32_t arena_id, uint32_t base_ch, uint32_t count);
int  fascon_plat_accel_dispatch(uint16_t domain, uint32_t arena_id, uint32_t kernel_id, uint32_t batch_size, uint64_t *out_fence);
int  fascon_plat_accel_poll(uint64_t fence);
void fascon_plat_accel_wait(uint64_t fence);
int  fascon_plat_spe_dispatch(uint32_t arena_id, uint32_t slot_idx, void (*kernel_fn)(void *, uint64_t),
                              void *main_mem_ptr, size_t chunk_bytes, uint64_t arg, uint64_t *out_fence);
int  fascon_plat_spe_poll(uint64_t fence);
void fascon_plat_spe_wait(uint64_t fence);
```

- 実行層（`runtime/fascon2_rt.h` の `FASCON2_SPE || FASCON2_ACCEL` の区画）は、表ごとに静的なコマンドの列（32 バイトのコマンド 256 個と 8 バイトの結果 256 個）・チャネルのビットマップ・64 件のバッチ実行の表・SPE の引換券の表を持ちます。素子とゲートは列に積まれ、読み出し（検出・ホモダイン・測定）・待ち・列が満ちたときに `fascon_plat_accel_flush_batch` でまとめて送られます。読み戻す値は `out_vals` を通ります。
- プラットフォームの層は 9 つのフックを実装します: `bsp/host`（PC のエンジン、§7）。`bsp/portable-stub` やフックを持たない BSP には実行層のスタブ（`F20_SPE_STUB`・`F20_ACCEL_STUB`）が入ります: カーネルはその場で走り、素子とゲートは何もせず、読み出しは 0 です。
- パニック: 0x0014 は SPE（出せない・古い `SpeBuf`）、0x0015 は光と共通（古いハンドル・大きすぎるセル・読み込めないプラグイン・バスの同じ添字）、0x0016 は quantum_arena のレジスタの同じ添字です。

## 7. PC のエンジン（`bsp/host/fascon2_plat_host.c`）とプラグイン

`fascon run` は依存のないエンジンを PC のビルドへリンクします:

- **仮想 SPE**: ワーカースレッドの溜まり（`FASCON_SPE_WORKERS`、既定は論理 CPU の数で 1〜8 本）が FIFO から仕事を取ります。ワーカーはそれぞれ 128 バイト境界のローカルストアを持ち、DMA のモデルで塊を出し入れします。
- **量子・動的なセル分割**: どの量子ビットも振幅 2 つの独立したセルから始まります。2 量子ビットのゲートが 2 つのセルをつなぐときだけテンソル積で結び、測定とリセットは射影してその量子ビットをセルから外します。1 つのセルは最大 `FASCON_ACCEL_MAX_CELL_BITS` 量子ビット（既定 20、2〜28。超えるとパニック 0x0015）なので、もつれが局所的なら 64 本以上でも動きます（`tests/ok/quantum_cell_64q.fsc`）。
- **光**: 真空とコヒーレント光は複素振幅の積のまま持ち、単一光子のような非古典的な光が混ざるときだけ、光子数の基底（モードごとに `FASCON_PHOTONIC_CUTOFF` 段、既定 4）の Fock セルへ結びます。ビームスプリッタの係数は光子数の組ごとに覚えておきます。Hong-Ou-Mandel のくぼみは正確に出ます（`tests/ok/photonic_hom.fsc`）。
- **タイリング**（`bind_spe` のとき）: 量子は log2(min(LS, 256 KiB) / 16) ビットのタイルと最大 64 ゲートの融合、光は min(モード数, 8) 列の深さのタイル・光円錐で重ねたモードのブロック・波長の塊です。
- **再現性**: `FASCON_QPU_SEED` と `FASCON_PHOTONIC_SEED` は測定・検出・ホモダインの雑音を固定します（テストは x86-64 と i686、道具があれば armv7 で比べ、同じビットになる）。
- **プラグイン**: `FASCON_PHOTONIC_LIB`・`FASCON_QPU_LIB`・`FASCON_SPE_LIB` に共有ライブラリ（.so / .dylib / .dll）を指定すると実行時に読み込みます。`fascon_accel_plugin_abi_version()` と必要な関数を確かめ、版違いや無いライブラリは理由を出して止まります（パニック 0x0015）。雛形は `examples/accel_plugin_stub.c` です。
- **クラスタ**（2026-12）: `--target cluster` は、同じ spe_arena のチャンクと bind_spe のタイルを、この `fascon_plat_spe_*` の層を通して計算ノードへ出します（PC はノードのプロセスかスレッド、`FASCON_SPE_LIB` でクラスタのプラグイン）。[SPEC-1.0-CLUSTER.ja.md](SPEC-1.0-CLUSTER.ja.md) を見てください。
- **統計**: `FASCON_ACCEL_STATS=1` で、終わりに仮想 SPE・フラッシュ・コマンド・セルの結合 / 分離と最大のセル・タイリングの融合ゲートと塊の数を出します。

## 8. スタブ: `--spe=off`・`--photonic=off`・`--quantum=off`

`--spe=off`（か `FASCON_SPE=off`）はカーネルをメインメモリの上でその場で順に走らせ、`fascon_plat_spe_*` を呼びません（警告 F2713。出力は同じ）。`--photonic=off` / `FASCON_PHOTONIC=off`（F2723）と `--quantum=off` / `FASCON_QUANTUM=off`（F2733。qpu_arena の `--qpu=off` とは別）は、素子とゲートが何もせず読み出しが 0 のスタブを作り、PC のエンジンをリンクしません。表に `#[allow(spe_stub)]`・`#[allow(photonic_stub)]`・`#[allow(quantum_stub)]` を付けると警告が消え、厳格形にも残ります。

## 9. 透明性: `fascon regions` と厳格形

`fascon regions` は表ごとに次を出します:

```text
spe_arena spe: chunk = 131,072 B / 262,144 B local_store (50.0% — fits in L2 cache)
  local-store lanes: 8 × 262,144 B = 2,097,152 B (.bss, static arrays on a 128 B boundary: DMA get -> kernel -> put), fence tables ...
  #[spe_kernel] fn hadamard_low(c: &mut QChunk, q: u64) — checked (F2712)
quantum_arena qpu: 64 channels; static runtime memory ≈ 11,090 B (command queue 256 × 32 B + results 256 × 8 B, ...); no malloc and no thread creation
  bind_spe(spe) static (top level; from initialization): tile = local store 262,144 B / 16 B = 2^14 amplitudes (the low 14 qubits of a cell) ...
    QReg<@qpu, 16>: 1,048,576 B cell (when fully entangled) → 4 chunks × 2^14 (262,144 B)
  batch flushes (lines that send the command queue; also whenever the queue is full): 38 measure_reg, 56 measure_reg
  how handles are consumed: 2 explicit / 0 automatic reset at a scope exit (F2734)
```

（`--lang ja` では日本語で出ます。）`--emit-strict-fascon` は糖衣を汎用の操作（`qpu.gate2(a, b, 32u32, 0.0f64, 0.0f64, 0.0f64);`・`opt.elem2_at(bus, i, i + 1u32, 2u32, theta, 0.0f64);`）で、自動の遮断・リセットを注記付きの明示の文で、`bind_spe` を文で、`#[local_store(..)]` を値付きで書きます。もう一度コンパイルすると同じ C です。

## 10. HPC のプロファイル（`--target hpc`）

計算コアは装置を待ってはいけません。計算コアのルート（`spawn_on(1.., ...)`）から届く関数が光・量子の表を操作すると警告 F3910 です（関数に `#[allow(hpc_io)]` を付けると外れ、管理コアは対象外）。`critical`・`irq`・`rcu_read`・`atomic` の中のバッチのフラッシュや `reclaim_wait` は、3 つの表のどれでもエラー F3911 で、`reclaim_wait` の Sleep の効果が `irq` / `critical` へ届くのは今までどおり F2603 です。

## 11. 純粋な Fascon のライブラリ

| モジュール | 中身 |
| --- | --- |
| `quantum::bell_qft` | 64 量子ビットの quantum_arena の上の `bell`・`ghz8`・`teleport`・`qft4` / `iqft4`・`qft_roundtrip`・`phase_estimate`・`in_use` |
| `quantum::cell_statevec` | spe_arena の上の Cell 型の状態ベクトルエンジン（1〜16 量子ビット）: 下位 12 量子ビットのゲートは列にためて融合し（最大 32）、カーネル `run_low` が全部の塊で並列に掛ける。上位ビットのゲートは PPE が塊の組を混ぜる。`init`・`h`・`x`・`z`・`rz`・`ry`・`p`・`cx`・`cz`・`prob`・`measure_all`・`fused`・`runs`・`chunks` |
| `photonic::mesh` | バスの上の 8 モードの Clements / Reck メッシュ（`clements8`・`reck8`）、ボソンサンプリング（`boson8`）、Hong-Ou-Mandel（`hom`）、コヒーレント光のホモダイン |
| `photonic::cell_mesh` | 光 NPU: 16 モードの Clements / Reck メッシュ（MZI 120 個）を最大 256 波長で、32 波長ずつの塊に分けてカーネル `mesh_tile` が並列に流す。`load_clements`・`load_reck`・`set_field`・`field_re`・`field_im`・`power`・`run`・`runs`・`mvm`（C で登録したメッシュを `bind_spe` でタイリング） |

`import quantum::cell_statevec;` などで取り込みます。`tests/ok/lib_accel.fsc` が 4 つとも確かめます。

## 12. テスト

- `tests/ok`: `spe_cell_quantum.fsc`（256 KiB の塊とダブルバッファリングのカーネル）・`photonic_cell_mesh.fsc`（64 チャネルのバス・Clements メッシュ・`bind_spe` の WDM のバッチ）・`quantum_cell_tiled.fsc`（`QReg<@qpu, 16>` のゲート融合）・`photonic_hom.fsc`・`quantum_bell.fsc`・`quantum_cell_64q.fsc`（単純モード）・`lib_accel.fsc`（4 つのライブラリ）。どれも `--target i686` でも走り、厳格形の往復も確かめます。
- `tests/err`: §5 のすべての番号（警告は `// fascon-test: warning` の印のファイル）。
- `tests/accel`: F2724 / F2734 / F3910 の場所、パニック 0x0015 / 0x0016、乱数の種、プラグイン（雛形・版違い・無いライブラリ）、C ライブラリなしの Cortex-M0 / M3・RV32 のスタブ。
- `tests/run_tests.py` はさらに、生成 C と実行層（9 つのフックだけ。malloc・スレッド・SDK・アセンブリなし）、公開ヘッダと実行層の一致（取り込む順の両方・C11 と C++17）、PC のエンジンの ASan + UBSan と TSan、gcc と clang の `-Wall -Wextra -Werror`（本物とスタブ）、regions の行、パッケージのラベル、厳格形を確かめます。

## 13. 保証の範囲と限界

エンジンは PC の上でだけ動きます。Cell のプロセッサ・光チップ・量子の装置・メーカーの SDK は使っておらず、実機のフックはその装置のプラットフォームの層かプラグインが書くものです。量子のエンジンはセルの上限まで正確で、雑音のモデルはありません。光のエンジンは Fock 空間を `FASCON_PHOTONIC_CUTOFF` 段で打ち切ります。プラグインの読み込みは Linux で確かめました（雛形・版違い・無いライブラリ）。PC のエンジンは Windows x64 と macOS（arm64・x86-64）向けにも zig cc で翻訳・リンクしましたが、動かしたのは Linux だけです。32 ビットのターゲットは `-m32` と QEMU のユーザーモードで動かしました。ベクトル化の指示はあくまで指示で、ループをベクトル化するかは C コンパイラが決めます。
