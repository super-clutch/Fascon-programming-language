# Fascon 1.0 — `--target cluster` による分散タイリング（spe_arena と bind_spe を計算ノードへ）

版は **Fascon 1.0（1.0.0）** のままです。この文書は `spe_arena` と `bind_spe`（`SPEC-1.0-ACCEL.ja.md`）を、構文を 1 つも増やさずに多数の計算ノードへ広げます。同じ Fascon のソースが 1 台でもクラスタでも動き、変えるのはターゲットだけです（2026-12）。英語版は `SPEC-1.0-CLUSTER.md` です。

```sh
fascon run app.fsc                          # ローカル: この機械の仮想 SPE
fascon run app.fsc --target cluster         # 同じソース。タイルが計算ノードへ出る
FASCON_SPE_LIB=./libspe_cluster.so fascon run app.fsc --target cluster   # 自分の転送（TCP・RDMA・MPI・独自のバス）
```

ターゲットは `--target hpc+cluster`、環境変数 `FASCON_TARGET=cluster`、メインのファイルの先頭 20 行の `// fascon-target: cluster`（このときは `FASCON_SPE_LIB=./my_cluster_backend.so fascon run app.fsc` だけで済む）、ボードのパッケージでも選べます。

```toml
[spe]
transport = "cluster"     # "local"（既定）| "cluster"（"network" / "remote" も）
nodes = 8                 # 1〜64。BSP には FASCON_BOARD_SPE_NODES（既定は cluster で 4、local で 1）
```

## 1. 何が送られるか

| 仕事 | タイル | 線の上の並び |
| --- | --- | --- |
| `@spe.dispatch(kernel, arg, h)` | チャンク 1 つ = `spe_arena` の要素 1 つ。`#[local_store(N)]` バイトまで（F2710） | `#[wire(le)]` / `#[wire(be)]`: バイト順の決まったバイト列（CPU の違うノードへも）。ほかの POD: この CPU の並び（同じ ABI のノード） |
| `@q.bind_spe(@spe)`（量子） | 2^tb 個の振幅に掛かる融合したゲートの並び。tb = log2(ローカルストア / 16) | タイルの `re` / `im` の連続した配列（True-SoA）。前に融合したゲートの表を持つ見出し |
| `@o.bind_spe(@spe)`（光） | メッシュの深さのタイル 1 枚: その列の θ / φ と、場の WDM のチャンク 1 つ | 場の連続した配列。前に見出し |

動的なオブジェクトのグラフは直列化しません。タイルはカーネルがその場で読み書きする平らなバイトの範囲で、ローカルストアが持つチャンクそのものです。ノードごとに 2 枚まで送っておきます（**ダブルバッファリング**）: ノードが 1 枚を計算している間に、受け取りのスレッドが次の 1 枚をもう一方のバッファへ読みます。

## 2. 生成 C が足すもの — そして決して書かないもの

`spe_arena` を使うプログラムに `--target cluster` が足すのは、ちょうど 2 つです。

```c
#define FASCON2_SPE_CLUSTER 1 /* --target cluster: ... */
...
const f20_spe_kernel_t fascon_spe_kernel_table[] = {
    { fsc_spe_dma_spe_hadamard_low, ARENA_spe_SPE_ID, (uint32_t)sizeof(fsc_QChunk), ARENA_spe_LS, FASCON_SPE_LAYOUT_WIRE_LE, "spe.hadamard_low" },
};
const uint32_t fascon_spe_kernel_count = 1u;
```

表はプログラムの DMA の踏み台を（spe_arena の順、その中は関数の順に）、チャンクの大きさ・ローカルストア・並びと一緒に並べます。**生成 C にはソケット・RDMA・MPI・プロセス・スレッドの API が一切出ません**。呼ぶのは今までどおり、実行層を通した `fascon_plat_spe_*` の 3 つだけです。`spe_arena` の無いプログラムは `--target cluster` の有無で同じ C になり、`--target cluster` が無ければどのプログラムも 1.0.0 と同じ C です（`tools/compare_c.py`、11 のモード）。

カーネルは**ポインタではなく、この表の番号で**送ります。ノードは同じプログラムの自分の写しで番号を引き、表の外の番号と、大きさがカーネルに合わないタイルは拒みます（REFUSED を返して終わる）。

## 3. PC の実装（`bsp/host/fascon2_plat_host.c`）

| 設定 | 意味 |
| --- | --- |
| `FASCON_CLUSTER_NODES=N` | ノードの数。1〜64（既定 4） |
| `FASCON_CLUSTER_MODE=threads` | ノードのプロセスの代わりに、このプロセスの中のノードのスレッド（Windows はいつもパイプでつないだノードのスレッド） |
| `FASCON_ACCEL_STATS=1` | 終了時にノードごとのタイルとバイトの数。ノードのプロセスはそれぞれ pid とタイルの数を出す |
| `FASCON_SPE_LIB=道` | 転送を受け持つプラグインを読み込む（§4） |
| `FASCON_SPE_NODE`・`FASCON_SPE_NODE_INDEX` | PPE がノードのプロセスを起動するときに付ける（内蔵のノードは `fd:<n>`）。これが付いたプロセスは `main` を走らせず、タイルを受け持つ |

POSIX では、PPE（`main` を走らせるプロセス）が**同じ実行ファイル**をもう一度、N 個のノードのプロセスとして起動し（`posix_spawn`）、ソケットの対でつなぎます。40 バイトの見出しは `{magic "FSCT", kind, seq, kernel, arg, bytes}` です。PPE の側にはノードごとに送りのスレッドと受けのスレッド、ノードの側には受け取りのスレッドとバッファ 2 枚があります。結果は送った順に戻り、メインメモリへそのまま（チャンク）か、タイルの詰め方の unpack で（bind_spe のタイル）書き戻されます。終了時、PPE は積んだタイルを全部終えてから、全部のノードへ終わりを送って待ちます。ノードが倒れたら、PPE は理由を付けて `FASCON PANIC 0x0014` で止まります。固まることはありません。

結果はローカルで走らせたものとビット単位で同じです。タイルはどれも同じバイトの上で同じコンパイル済みのカーネルが計算し、メインメモリへ書き戻す順もノードによりません。

## 4. プラグイン: コンパイラに触れずに自分の転送を

プラグイン ABI は**版 1** のままです。クラスタのバックエンドは、ふつうの `FASCON_SPE_LIB` のライブラリ（`fascon_accel_plugin_abi_version`・`fascon_plat_spe_dispatch` / `poll` / `wait`）に、`include/fascon_accel_abi.h` で宣言した任意の公開関数 2 つを足したものです。

```c
typedef struct fascon_spe_host {
    uint32_t size;                                   /* 後ろにだけ伸びる */
    uint32_t nodes;                                  /* FASCON_CLUSTER_NODES */
    uint64_t (*kernel_id)(fascon_spe_kernel_fn fn);  /* どのプロセスでも同じ番号（知らなければ FASCON_SPE_NO_KERNEL） */
    fascon_spe_kernel_fn (*kernel_fn)(uint64_t id);  /* このプロセスの関数（知らなければ NULL） */
    uint32_t (*tile_bytes_max)(void);                /* いちばん大きいタイル（ノードのバッファ） */
    const char *node;                                /* ノードのプロセスなら FASCON_SPE_NODE、PPE なら NULL */
    const char *program;                             /* このプログラムの道 */
} fascon_spe_host_t;

void fascon_spe_cluster_attach(const fascon_spe_host_t *host);   /* PPE: 最初の dispatch の前に 1 回 */
int  fascon_spe_cluster_node_main(const fascon_spe_host_t *host); /* ノード: タイルを受け持ち、終了コードを返す */
```

`examples/spe_cluster_plugin.c` は TCP の完全なバックエンド（POSIX と Winsock）です。この機械に `FASCON_CLUSTER_NODES` 個（既定 2）のノードのプロセスを立てるか、先に別の機械で起動したノードへつなぎます。

```sh
cc -shared -fPIC -O2 -pthread -I include examples/spe_cluster_plugin.c -o libspe_cluster.so
# 1 台で
FASCON_SPE_LIB=./libspe_cluster.so fascon run app.fsc --target cluster
# 機械をまたいで: どのノードにも同じプログラムの実行ファイルを置き、先に起動する
ノード A:  FASCON_SPE_NODE=listen:7000 FASCON_SPE_LIB=./libspe_cluster.so ./app
ノード B:  FASCON_SPE_NODE=listen:7000 FASCON_SPE_LIB=./libspe_cluster.so ./app
PPE:       FASCON_CLUSTER_PEERS=nodeA:7000,nodeB:7000 FASCON_SPE_LIB=./libspe_cluster.so ./app
```

見出しはリトルエンディアンに固定なので、チャンクが `#[wire]` ならノードの CPU が違ってもかまいません。RDMA・MPI・独自のバスへ移すには、4 つの転送の関数（`node_connect`・`node_accept`・`io_read`・`io_write`）を差し替えます。雛形には認証も暗号化もありません。信頼できるネットワークかトンネルの中で使ってください。クラスタの 2 つの公開関数を持たないプラグインもそのまま動きます。番号の無い関数（`--target cluster` なしで作ったプログラムのように、`kernel_id` が `FASCON_SPE_NO_KERNEL` を返す）は、その場で走ります。

## 5. ベアメタルのボード

`board.toml` の `[spe] transport = "cluster"` は、プログラムに `FASCON2_SPE_CLUSTER` を、`fascon_board.h` に `#define FASCON_BOARD_SPE_CLUSTER 1` / `#define FASCON_BOARD_SPE_NODES N` を付けます。`fascon_plat_spe_*` の層が自分のバスでほかの SoC やアクセラレータへ届くボードは、カーネルの表を同じように使います: 番号とタイルを送り、向こう側で `fascon_spe_kernel_table[番号].fn` を走らせます。

## 6. 見えるように・ラベル

`fascon regions --target cluster` は、`spe_arena` と結んだ表ごとに、タイルの大きさ・並び・ダブルバッファリング・カーネルの番号・転送を示します。

```
  spe_arena spe: chunk = 131,072 B / 262,144 B local_store (50.0% — L2 キャッシュに収まる)
                    ...
                    --target cluster: チャンク 1 つ = タイル 1 枚（131,072 B、#[local_store(262,144)] の中）を#[wire(le)] の
                    リトルエンディアンのバイト列（CPU の違うノードへもそのまま）として計算ノードへ送る。ノードごとに 2 枚まで先に送る
                    （ダブルバッファリング）。カーネルは fascon_spe_kernel_table の番号で送る（#0 spe.hadamard_low）。転送は
                    fascon_plat_spe_* の層だけ（PC: FASCON_CLUSTER_NODES 個のノードのプロセス、既定 4。FASCON_SPE_LIB: TCP / RDMA /
                    MPI のプラグイン。雛形は examples/spe_cluster_plugin.c）
```

`fascon pkg` は、`spe_arena` を使ってクラスタを求める（`// fascon-target: cluster` か `board.toml` の `[spe] transport`）パッケージに「Cluster offload (spe_arena tiles to compute nodes)」の理由を足し、ツールチェーンが読み込むために同梱した C に「native C: SPE / cluster plugin (loaded through FASCON_SPE_LIB)」「native C: accelerator plugin」のラベルを付けます。`spe_arena` の無いパッケージは、指示があっても何も出さないので「Pure Safe」のままです。

## 7. 限り

- ノードは同じプログラムの像を走らせる: カーネルの番号はビルドごとに決まる。
- `#[wire]` でないチャンクは同じ ABI のノードだけ。`#[wire]` ならどの CPU でもよい。
- `--spe=off` は、クラスタでもそうでなくても、すべてのチャンクを呼んだコアがその場で走らせる。
- PC の内蔵のノードは 1 台の上のクラスタの模擬（手順・ダブルバッファリング・ビット単位で同じ結果を見せる）。本物のクラスタはプラグインで。

## 8. 品質ゲート

| ゲート | 確かめ方 |
| --- | --- |
| 構文を増やさない | `src/lexer.rs`・`src/parser.rs`・`src/ast.rs` は同じ。`--target cluster` での厳格形の往復 |
| 既存の C は同じ | `python3 tools/compare_c.py`（11 のモード）。`spe_arena` の無いプログラムは `--target cluster` でも同じ C |
| 生成 C にネットワークの API が無い | `tests/run_tests.py` がクラスタのビルドの C を、ソケット・RDMA・MPI・プロセス・スレッド・dlopen の呼び出しについて調べる |
| ローカルと同じ結果 | `spe_cell_quantum`・`quantum_cell_tiled`・`photonic_cell_mesh`・`lib_accel`・`tests/accel/plugin.fsc` を、ノードのプロセス 4・1・3 とノードのスレッドで。`examples/spe_cluster_plugin.c`（gcc / clang、ノード 2・3、待ち受けるノードへの `FASCON_CLUSTER_PEERS`）と `examples/accel_plugin_stub.c` を通しても |
| 丈夫さ | ノードは知らない番号と合わない大きさを拒む。無いプラグインは固まらずに 0x0014 で止まる。ノードのプロセスとスレッドで ASan + UBSan と TSan。gcc / clang の `-Wall -Wextra -Werror` |
| ABI | `include/fascon_accel_abi.h` と実行層が、どちらを先に取り込んでも C11 と C++17 で一致 |
