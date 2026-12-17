#!/usr/bin/env python3
"""Fascon 1.0 のテスト一式 / the Fascon 1.0 test suite

  python3 tests/run_tests.py [path/to/fascon] [--qemu] [--fuzz N]

- tests/err/*.fsc : 1 行目の `// expect: F....` のエラーコードが出ること / the error code on line 1 must be reported
                    3 行目までに `// fascon-test: warning` があれば、その番号だけが警告で出てエラーがないこと（設計上の警告）
                    with `// fascon-test: warning` in the first three lines, exactly that code is reported as a warning and
                    no error (warnings by design)
- tests/ok/*.fsc  : PC 上で実行し、出力が *.expected と一致すること（C コンパイラが要る）
                    run on the PC; the output must match *.expected (needs a C compiler)
- tests/ok/tsoa_*: 完全列化（True SoA）・非時間的ストア・浮動小数点の列（#[fast_math]）・条件付き一括更新（Masked Column RMW）。
                    --columns と --nontemporal のすべての組み合わせで同じ出力、生成 C の形、fascon regions の判定と理由。
                    走査関数の単体テスト（tests/cols/rmw_kernels.c、-O2 と ASan / UBSan）とあふれの panic の一致
                    True SoA, non-temporal stores, float columns (#[fast_math]) and masked column RMW: the same output for every
                    combination of --columns and --nontemporal, the shape of the C, the decisions and reasons in fascon regions,
                    the kernel unit test (tests/cols/rmw_kernels.c, -O2 and ASan / UBSan) and the same overflow panic
- gpu_arena       : tests/ok/gpu_offload.fsc の生成 C が fascon_plat_gpu_* だけを使い（スレッド・GPU・NUMA の API もアセンブリも
                    書かない）、PC の真似を ASan + UBSan と TSan で走らせ、--gpu=off でも同じ出力。regions とパッケージのラベル
                    the C of tests/ok/gpu_offload.fsc uses fascon_plat_gpu_* only (no thread, GPU or NUMA API, no assembly),
                    the PC emulation runs under ASan + UBSan and TSan, --gpu=off prints the same; regions and the package label
- qpu_arena       : tests/ok/qpu_bell_state.fsc・qpu_qft_reg.fsc の生成 C が fascon_plat_qpu_* の 6 つだけを使い（量子 SDK・
                    スレッドの API・アセンブリを書かない）、ゲートはコマンドの列にまとめて送る。PC の状態ベクトルのシミュレータを
                    ASan + UBSan と TSan で、-Werror（gcc / clang）で、--qpu=off のスタブ（F2733・シミュレータをリンクしない・
                    #[allow(qpu_stub)]）、tests/qpu/seed.fsc の乱数の種の固定（i686・armv7 でも同じビット）、tests/qpu/drop_warn.fsc
                    の警告 F2734、tests/qpu/self_index.fsc のパニック 0x0014、FASCON_QPU_LIB（tests/qpu/plugin_backend.c を共有
                    ライブラリにして読み込み、40 本のレジスタとバッチの数を確かめる）、regions とパッケージのラベル
                    the C of tests/ok/qpu_bell_state.fsc and qpu_qft_reg.fsc uses only the six fascon_plat_qpu_* hooks (no
                    quantum SDK, thread API or assembly) and sends gates in batches from a command queue; the PC state-vector
                    simulator under ASan + UBSan and TSan and with -Werror (gcc / clang); the --qpu=off stub (F2733, no
                    simulator linked, #[allow(qpu_stub)]); the fixed seed of tests/qpu/seed.fsc (the same bits on i686 and
                    armv7); warning F2734 of tests/qpu/drop_warn.fsc; panic 0x0014 of tests/qpu/self_index.fsc; FASCON_QPU_LIB
                    (tests/qpu/plugin_backend.c built as a shared library and loaded: a 40-qubit register and the number of
                    batches); regions and the package label
- spe_arena / photonic_arena / quantum_arena（Cell 理論・光・量子、2026-12）:
                    生成 C と実行層が fascon_plat_spe_* の 3 つと fascon_plat_accel_* の 6 つだけを使う（malloc・スレッド・SDK・
                    アセンブリを書かない、ローカルストアは静的な配列）。公開ヘッダ include/fascon_accel_abi.h と実行層の一致、
                    PC の実装（仮想 SPE・セル分割・Fock / コヒーレント・タイリング）を ASan + UBSan と TSan で、-Werror（gcc / clang、
                    本物とスタブ）、--spe=off / --photonic=off / --quantum=off のスタブ（F2713 / F2723 / F2733、#[allow(..._stub)]）、
                    乱数の種（i686・armv7 でも同じビット）、F2724 / F2734 / F3910 の場所、パニック 0x0015 / 0x0016、プラグインの雛形
                    （examples/accel_plugin_stub.c、版違い・無いライブラリ）、regions、パッケージのラベル、厳格形、C ライブラリなしの
                    Cortex-M0 / M3・RV32 のスタブ
                    the generated C and runtime use only the three fascon_plat_spe_* and six fascon_plat_accel_* hooks (no malloc,
                    threads, SDK or assembly; local stores are static arrays); the public header include/fascon_accel_abi.h agrees
                    with the runtime; the PC implementation (virtual SPEs, cell partitioning, Fock / coherent, tiling) under
                    ASan + UBSan and TSan; -Werror (gcc / clang, real and stub); the --spe=off / --photonic=off / --quantum=off
                    stubs (F2713 / F2723 / F2733, #[allow(..._stub)]); seeds (the same bits on i686 and armv7); where F2724 / F2734 /
                    F3910 land; panics 0x0015 / 0x0016; the plugin template (examples/accel_plugin_stub.c, a version mismatch, a
                    missing library); regions; the package label; the strict form; the stubs on Cortex-M0 / M3 and RV32 without a
                    C library
- seq（ステップの順次構文、2026-12）: tests/ok/seq_basic.fsc（DMA・GPU・明示の状態・表の状態）の C が状態ごとの switch の
                    飛び先の表（完了の case、壊れた状態の default はパニック 0x0017）で、malloc・スレッドなし・自分を呼ばないこと、
                    gcc / clang の -Werror・ASan + UBSan・--gpu=off で同じ出力、regions の seq の節と状態の絞り込みの 1 ビットの列、
                    厳格形が seq の形のまま、tests/seq/corrupt.fsc（パニック 0x0017）、tests/seq/stack.fsc（fascon stack が 64 /
                    32 ビットで証明）、fascon-core があっても 1.0 エンジンへ行くこと。F2910〜F2914・F0515・F2603 は tests/err
                    the C of tests/ok/seq_basic.fsc (DMA, GPU, an explicit state, a state in a table) is a switch jump table per
                    state (the done case, default → panic 0x0017) with no malloc or threads and no self calls; -Werror with gcc /
                    clang, ASan + UBSan and --gpu=off give the same output; the seq section of regions and the one-bit filter
                    columns of the state; the strict form keeps the seq form; tests/seq/corrupt.fsc (panic 0x0017);
                    tests/seq/stack.fsc (fascon stack proves it with 64 / 32-bit ABIs); seq files go to the 1.0 engine even with
                    fascon-core present. F2910–F2914, F0515 and F2603 are in tests/err
- C++ との相互運用（2026-12）: --emit-cpp で tests/ok の各プログラムを C++ の形にして C++ コンパイラで作り *.expected と同じ
                    出力、C の出力が警告ゼロなら C++ の形も g++ / clang++ の -std=c++17 / c++20 -Wall -Wextra -Werror で警告ゼロ、
                    C++ の形の中身（static_assert・T{..}・extern "C"・無名の名前空間）、`// fascon-emit: cpp`、実行層のヘッダーを
                    extern "C" の中で include、extern "C" のビュー（tests/cpp_bridge/views.fsc）、C から公開の関数への呼び戻し
                    （正誤表 6。tests/cpp_bridge/callback_view.fsc・callback_value.fsc: 生存の証明が消えて 0x000D、fascon stack の積み上げ）、tools/cpp_bridge.py の生成物が
                    最新（--check）・注と対象外の誤り・examples/cpp_interop を C と C++ の形で作って動かし、破棄した後の古い Id が
                    C++ へ届く前に 0x000D で止まる・tests/cpp_bridge/tricky
                    C++ interop (December 2026): with --emit-cpp every tests/ok program in the C++ form, built with a C++ compiler,
                    prints *.expected; programs whose C is warning-free are warning-free as C++ with g++ / clang++ -std=c++17 /
                    c++20 -Wall -Wextra -Werror; the contents of the C++ form (static_assert, T{..}, extern "C", the unnamed
                    namespace); `// fascon-emit: cpp`; the runtime header included inside extern "C"; views across extern "C"
                    (tests/cpp_bridge/views.fsc); calls back from C into exported functions (errata item 6; tests/cpp_bridge/
                    callback_view.fsc and callback_value.fsc: the liveness proof expires and 0x000D, the frames stacked by
                    fascon stack); tools/cpp_bridge.py outputs up to
                    date (--check), its notes and out-of-scope
                    errors; examples/cpp_interop built and run in the C and the C++ form, where a stale Id after destruction
                    stops with 0x000D before C++ is reached; tests/cpp_bridge/tricky
- --target hpc    : tests/ok/hpc_compute.fsc の生成 C（64 ビット Id・コアの入口のピン留めと NUMA の固定）と regions の HPC の節、
                    tests/hpc/io_noise.fsc の警告 F3901 / the C of tests/ok/hpc_compute.fsc (64-bit Ids, pinning and NUMA binding
                    at core entries), the HPC section of regions, and the F3901 warning of tests/hpc/io_noise.fsc
- fascon-gc の own: tests/ok/gc_local_own_roots.fsc の生成 C（own の先まで辿る根・解放の前の NULL・フレームの NULL・戻り値の根・
                    一時値の受け渡し）、gc のテストを ASan + UBSan + LeakSanitizer + 別名の検査（-DFASCON2_GC_ALIAS_CHECK）で、
                    共有の gc_arena を TSan で / fascon-gc owns: the C of tests/ok/gc_local_own_roots.fsc (roots followed behind
                    own, NULL before free, NULL before a frame pop, return slots, hand-over of temporaries), the gc tests under
                    ASan + UBSan + LeakSanitizer + the alias check (-DFASCON2_GC_ALIAS_CHECK), the shared gc_arena under TSan
- tests/float/    : fascon_put_f64 / _f32 をビットの並み 40 万個で Python と比べる / the float printer against Python on 400,000
                    bit patterns
- 32 ビット       : --target i686 / armv7 / armv7m / armv6m / riscv32（ILP32）。tests/ok を i686（cc -m32）と armv7（clang +
                    qemu-arm）で走らせて 64 ビットと同じ出力、中核のプログラムを Cortex-M0 / M3・RV32 で C ライブラリなしで
                    （qemu-arm / qemu-riscv32）、ラッチのハーネス・列・あふれの panic、生成 C の形、fascon stack の 32 ビットの ABI、
                    密 / 疎のハイブリッドの走査関数（tests/cols/rmw_hybrid.c）を各ターゲットで。道具がない組は飛ばす
                    32-bit: --target i686 / armv7 / armv7m / armv6m / riscv32 (ILP32). tests/ok on i686 (cc -m32) and armv7 (clang +
                    qemu-arm) with the same output as 64-bit, core programs on Cortex-M0 / M3 and RV32 without a C library
                    (qemu-arm / qemu-riscv32), the latch harness, columns and the overflow panic, the shape of the C, the 32-bit
                    ABI of fascon stack, and the dense / sparse hybrid kernels (tests/cols/rmw_hybrid.c) on every target;
                    combinations whose tools are missing are skipped
- 暗号（crypto::）: tests/ok/crypto_kat.fsc（FIPS 202 / 203 / 204・RFC 7748 / 8439 の公式ベクタ）・crypto_api・crypto_hybrid を
                    PC・i686・armv7・C ライブラリなしの Cortex-M0 / M3・RV32 と AArch64（qemu-aarch64）、PC の rtos / generic-os / hpc で
                    同じ出力、fascon stack lib/crypto/ml_kem.fsc --target armv7m --limit 16384、
                    #[secret] の自動消去（tests/crypto/wipe.fsc の
                    探りを gcc / clang の -O2 と ASan + UBSan で: 戻った関数のスタックに鍵のバイトが残らない）、crypto::ffi_bridge を
                    mbedTLS / BearSSL とつなぐ（tests/crypto/ffi.fsc。ライブラリがなければ飛ばす）
                    cryptography (crypto::): tests/ok/crypto_kat.fsc (official vectors of FIPS 202 / 203 / 204 and RFC 7748 / 8439),
                    crypto_api and crypto_hybrid print the same on the PC, i686, armv7, Cortex-M0 / M3 and RV32 without a C library
                    and AArch64 (qemu-aarch64), and with --target rtos / generic-os / hpc on the PC; fascon stack
                    lib/crypto/ml_kem.fsc --target armv7m --limit 16384; the automatic
                    wiping of #[secret] (the probe of tests/crypto/wipe.fsc under gcc / clang -O2 and ASan + UBSan: no key bytes
                    left on the stack of returned functions); crypto::ffi_bridge linked with mbedTLS / BearSSL
                    (tests/crypto/ffi.fsc; skipped without the libraries)
- catch_fault の局所回復（2026-12）: tests/ok/catch_recover.fsc・catch_hook.fsc（+ catch_hook.fault.c）の生成 C（入口の印・
                    O(1) の巻き戻し・エラーの道の解放・弱シンボルのフック。setjmp も巻き戻しの探索も無い）、巻き戻すもののない既存の
                    区間は変わらないこと、regions の行、ASan + UBSan + LeakSanitizer と -Wall -Wextra -Werror（gcc / clang）、
                    .fault.c なしの弱い既定、include/fascon_fault_hook.h と実行層の一致（C11 / C++17）、--columns と --emit-cpp。
                    F3107 は tests/err / catch_fault local recovery (December 2026): the generated C of tests/ok/catch_recover.fsc
                    and catch_hook.fsc (+ catch_hook.fault.c) (entry marks, O(1) rollback, drops on the error path, the weak hook;
                    no setjmp, no unwinding search), existing sections with nothing to roll back unchanged, regions lines,
                    ASan + UBSan + LeakSanitizer and -Wall -Wextra -Werror (gcc / clang), the weak default without .fault.c,
                    include/fascon_fault_hook.h agreeing with the runtime (C11 / C++17), --columns and --emit-cpp; F3107 lives in
                    tests/err
- --target cluster（2026-12）: spe_arena の分散タイリング。生成 C は FASCON2_SPE_CLUSTER とカーネルの表だけを足し、ソケット・
                    RDMA・MPI・プロセスの API を書かない。spe_cell_quantum・quantum_cell_tiled・photonic_cell_mesh・lib_accel・
                    accel/plugin.fsc を内蔵のノード（プロセス 4・1・3、スレッド）と examples/spe_cluster_plugin.c（TCP。gcc /
                    clang、ノード 2・3、FASCON_CLUSTER_PEERS）と accel_plugin_stub.c で走らせてローカルと同じ出力、表の外の番号と
                    大きさの合わないタイルを拒むこと、-Werror・ASan + UBSan・TSan、hpc+cluster・--spe=off・--emit-cpp・厳格形、
                    board.toml の [spe] transport、regions の行、パッケージのラベル
                    --target cluster (December 2026): distributed tiling of spe_arena. The generated C adds only FASCON2_SPE_CLUSTER
                    and the kernel table and writes no socket, RDMA, MPI or process API. spe_cell_quantum, quantum_cell_tiled,
                    photonic_cell_mesh, lib_accel and accel/plugin.fsc run on the built-in nodes (4, 1 and 3 processes, threads),
                    through examples/spe_cluster_plugin.c (TCP; gcc / clang, 2 and 3 nodes, FASCON_CLUSTER_PEERS) and through
                    accel_plugin_stub.c with the same output as local runs; nodes refuse numbers outside the table and tiles of the
                    wrong size; -Werror, ASan + UBSan, TSan; hpc+cluster, --spe=off, --emit-cpp, the strict form; [spe] transport of
                    board.toml; regions lines; the package label
- examples/*.fsc  : 検査が通り、PC 上の実行が FASCON-KERNEL-OK / 画面保存まで進むこと
                    must check clean; the PC run must reach FASCON-KERNEL-OK / save the screen
- tests/cols/      : 列（集計の列・ビット列・鍵の列）。cols.fsc の出力が --columns on / mirrored / off のどれでも cols.expected と一致し、
                    生成 C が列の走査を使うこと。さらに colfuzz.py が作るランダムなプログラムを on / mirrored / off で走らせて比べる（--tsoa・
                    --float・--rmw のプログラムは --nontemporal on も）
                    columns (aggregate, bit and key columns): cols.fsc must print cols.expected with --columns on, mirrored and off and
                    its C must use the column scans; random programs from colfuzz.py are run with on / mirrored / off and compared
                    (the --tsoa, --float and --rmw programs also with --nontemporal on)
- 厳格形の往復  : tests/ok と examples の各ファイルを --emit-strict-fascon で書き出し、それをもう一度コンパイルした C が
                    元と同じ（注釈・行番号を除く）こと / the strict form round trip: compiling the --emit-strict-fascon output
                    again gives the same C (comments and line numbers aside)
- --qemu          : さらに QEMU で起動する: BIOS なし AArch64（-kernel）と、Fascon の仮想 BIOS（x86_64 / AArch64 の -bios）
                    （clang + ld.lld か gcc、qemu-system-aarch64 と qemu-system-x86_64 が要る）
                    also boot on QEMU: BIOS-less AArch64 (-kernel) and the Fascon virtual BIOS (x86_64 / AArch64 -bios)
                    (needs clang + ld.lld or gcc, qemu-system-aarch64 and qemu-system-x86_64)
- --fuzz N        : ランダムなプログラムの数（既定 8、0 で省く） / how many random programs (default 8, 0 skips them)
"""
import concurrent.futures
import json
import os
import platform
import re
import shutil
import subprocess
import sys
import tempfile

ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
args = [a for a in sys.argv[1:] if not a.startswith("--")]
FASCON = args[0] if args else shutil.which("fascon") or os.path.join(ROOT, "target", "release", "fascon")
# 相対パスは絶対パスに（ほかのフォルダから呼ぶ検査がある） / a relative path becomes absolute (some checks run from other folders)
if os.path.sep in FASCON or (os.path.altsep and os.path.altsep in FASCON):
    FASCON = os.path.abspath(FASCON)
QEMU = "--qemu" in sys.argv
FUZZ = 8
if "--fuzz" in sys.argv:
    i = sys.argv.index("--fuzz")
    FUZZ = int(sys.argv[i + 1]) if i + 1 < len(sys.argv) else FUZZ
    if i + 1 < len(sys.argv) and sys.argv[i + 1] in args:
        args.remove(sys.argv[i + 1])
failed = 0
passed = 0


def run(cmd, **kw):
    return subprocess.run(cmd, stdout=subprocess.PIPE, stderr=subprocess.PIPE, text=True, encoding="utf-8", errors="replace", **kw)


def report(ok, name, detail=""):
    global failed, passed
    if ok:
        passed += 1
        print("PASS", name)
    else:
        failed += 1
        print("FAIL", name, detail)


# 動かせなかった検査（道具や実行時ライブラリがない）は PASS にも FAIL にも数えない
# a check that could not run (a missing tool or runtime library) counts as neither PASS nor FAIL
def skip(name, why):
    print("SKIP", name, "(%s)" % why)


tmp = tempfile.mkdtemp(prefix="fascon-tests-")

for f in sorted(os.listdir(os.path.join(ROOT, "tests", "err"))):
    if not f.endswith(".fsc"):
        continue
    path = os.path.join(ROOT, "tests", "err", f)
    head = open(path, encoding="utf-8").read().split("\n")[:3]
    expect = head[0].split("expect:")[1].strip()
    # 2 行目の `// env: K=V` は検査のときだけ環境変数を足す（--gc=off = FASCON_GC=off など）
    # a second line `// env: K=V` adds an environment variable for the check only (--gc=off = FASCON_GC=off, ...)
    extra_env = None
    if len(head) > 1 and "env:" in head[1]:
        k, v = head[1].split("env:")[1].strip().split("=", 1)
        extra_env = dict(os.environ)
        extra_env[k.strip()] = v.strip()
    # 3 行目までの `// fascon-test: warning` は警告の番号のテスト（F2713 などの設計上の警告）: その番号だけが警告で出て、
    # エラーは出ないこと / `// fascon-test: warning` within the first three lines marks a test of a warning code (warnings by
    # design such as F2713): exactly that code is reported as a warning and no error is reported
    want_warn = any("fascon-test: warning" in h for h in head)
    r = run([FASCON, "check", path, "--json", "--lang", "en", "--engine", "1"], env=extra_env) if extra_env else run([FASCON, "check", path, "--json", "--lang", "en", "--engine", "1"])
    try:
        ds = json.loads(r.stdout)
        got = sorted({d["code"] for d in ds if d.get("severity") == "error"})
        if want_warn:
            got = got + ["<error>"] if got else sorted({d["code"] for d in ds if d.get("severity") == "warning"})
    except Exception as e:  # noqa: BLE001
        got = ["<%s>" % e]
    report(got == [expect], "err/" + f + (" (warning)" if want_warn else ""), "expected %s, got %s" % (expect, got))

have_cc = any(shutil.which(c) for c in ("cc", "gcc", "clang"))
# 1 行目の印: `// fascon-test: qemu-only` は QEMU でだけ動かす（EL0 のタスクなど。下の --qemu の節）、`// fascon-abi:` は
# ユーザープログラム（EL0 の像。カーネルのテストが作って使う）
# first-line markers: `// fascon-test: qemu-only` runs only on QEMU (EL0 tasks and the like; the --qemu section below),
# `// fascon-abi:` marks a user program (an EL0 image the kernel test builds and uses)
def first_line(path):
    with open(path, encoding="utf-8") as fh:
        return fh.readline()


qemu_only_ok = []
for f in sorted(os.listdir(os.path.join(ROOT, "tests", "ok"))):
    if not f.endswith(".fsc"):
        continue
    path = os.path.join(ROOT, "tests", "ok", f)
    head = first_line(path)
    r = run([FASCON, "check", path, "--lang", "en", "--engine", "1"])
    report(r.returncode == 0, "ok/" + f + " (check)", r.stderr[:400])
    if "fascon-test: qemu-only" in head:
        qemu_only_ok.append(f)
        continue
    if not have_cc or "fascon-abi:" in head:
        continue
    out = os.path.join(tmp, f)
    r = run([FASCON, "run", path, "--engine", "1", "--out-dir", out])
    expected = open(path[:-4] + ".expected", encoding="utf-8").read()
    report(r.returncode == 0 and r.stdout == expected, "ok/" + f + " (run)", r.stderr[-400:] + r.stdout[-400:])

# 厳格形（--emit-strict-fascon）の往復: 書き出した厳格な Fascon をもう一度コンパイルすると、元と同じ C になること
# the strict form (--emit-strict-fascon) round trip: compiling the strict Fascon output again gives the same C
def norm_c(c):
    c = re.sub(r"/\*.*?\*/", "", c, flags=re.S)
    c = re.sub(r"//[^\n]*", "", c)
    c = re.sub(r'"[^"\n]*:\d+:\d+"', '"SITE"', c)
    return re.sub(r"\s+", " ", c).strip()


def stem_of(f):
    b = os.path.basename(f)
    for ext in (".fsc.rs", ".fsc", ".rs"):
        if b.endswith(ext):
            return b[: -len(ext)]
    return b


rt_files = [os.path.join(ROOT, "tests", "ok", f) for f in sorted(os.listdir(os.path.join(ROOT, "tests", "ok"))) if f.endswith(".fsc")]
rt_files += [os.path.join(ROOT, "examples", f) for f in sorted(os.listdir(os.path.join(ROOT, "examples"))) if f.endswith(".fsc") or f.endswith(".rs")]
rt_files += [os.path.join(ROOT, "tests", "cols", "cols.fsc"), os.path.join(ROOT, "tests", "latch", "latch.fsc")]
bad = []
for f in rt_files:
    d1 = os.path.join(tmp, "strict-" + os.path.basename(f))
    r = run([FASCON, "build", f, "--engine", "1", "--out-dir", d1, "--emit-strict-fascon", "--lang", "en"])
    st = os.path.join(d1, stem_of(f) + ".strict.fsc")
    if r.returncode != 0 or not os.path.isfile(st):
        bad.append(os.path.basename(f) + " (build)")
        continue
    d2 = os.path.join(d1, "again")
    os.makedirs(d2, exist_ok=True)
    again = os.path.join(d2, stem_of(f) + ".fsc")
    shutil.copy(st, again)
    r2 = run([FASCON, "build", again, "--out-dir", d2, "--lang", "en", "--reframing", "off"])
    c1 = os.path.join(d1, stem_of(f) + ".fascon.c")
    c2 = os.path.join(d2, stem_of(f) + ".fascon.c")
    if r2.returncode != 0 or not os.path.isfile(c2) or norm_c(open(c1, encoding="utf-8").read()) != norm_c(open(c2, encoding="utf-8").read()):
        bad.append(os.path.basename(f) + " (" + (r2.stderr[:200] if r2.returncode else "C differs") + ")")
report(not bad, "strict form round trip (%d files: strict Fascon compiles to the same C)" % len(rt_files), "; ".join(bad))

# 厳格形の中身: 型を書いた let・検証付きのルックアップ・ポートの読み書き・`@` なし
# what the strict form contains: typed lets, verified lookups, port reads / writes, no `@`
st = os.path.join(tmp, "strict-noat_order.fsc", "noat_order.strict.fsc")
text = open(st, encoding="utf-8").read() if os.path.isfile(st) else ""
# `@` は同じ名前のローカルがリージョンを隠している所にだけ付く / `@` appears only where a local hides the region
body = text.split("\n\n", 1)[1] if "\n\n" in text else ""
ok = "let a: Id<pcb_table> = spawn_proc(1u32);" in text and "pcb_table.get_mut(a).unwrap().state = 1u8;" in text and "pcb_table.get(a).unwrap()" in text
ok = ok and "print_int(@pcb_table.get(a).unwrap().pid as i64);" in text and body.count("@") == 1
st = os.path.join(tmp, "strict-ports.fsc", "ports.strict.fsc")
text = open(st, encoding="utf-8").read() if os.path.isfile(st) else ""
ok = ok and "com1.write(c);" in text and "scratch_reg.write(scratch_reg.read() | 0x40u8);" in text and "com1_ctl.read_at(4i32)" in text
report(ok, "strict form (typed lets, get / get_mut + unwrap, port read / write, no @)")

# 遅延フォールト（ラッチ）と 32 ビット Id: C のハーネスが停止を longjmp で受け止め、止まったあとのメモリを調べる
# deferred faults (the latch) and 32-bit Ids: a C harness catches stops with longjmp and inspects memory afterwards
cc = next((shutil.which(c) for c in ("cc", "gcc", "clang") if shutil.which(c)), None)
if cc:
    # 完全列化（on）・写しの列（mirrored）・1.0.0 の表（off）のどれでも同じ検査が通ること / the same checks pass with True
    # SoA (on), mirrored columns (mirrored) and the 1.0.0 tables (off)
    for mode in ("on", "mirrored", "off"):
        src = os.path.join(ROOT, "tests", "latch", "latch.fsc")
        out = os.path.join(tmp, "latch-" + mode)
        r = run([FASCON, "build", src, "--out-dir", out, "--columns", mode])
        ok = r.returncode == 0
        if ok:
            exe = os.path.join(out, "harness")
            r = run([cc, "-O2", "-std=c11", "-I" + out, os.path.join(ROOT, "tests", "latch", "harness.c"), "-o", exe])
            ok = r.returncode == 0
            if ok:
                r = run([exe])
                ok = r.returncode == 0 and " 0 failures" in r.stdout
        report(ok, "latch/latch.fsc (C harness, --columns %s)" % mode, r.stderr[-600:] + r.stdout[-600:])

# 総和の特殊化の例: 走査関数が出ていて、結果が正しいこと / the sum-specialization example: a scan function and the right totals
src = os.path.join(ROOT, "examples", "vruntime_scan.fsc")
out = os.path.join(tmp, "vruntime_scan")
r = run([FASCON, "run", src, "--out-dir", out])
gen = os.path.join(out, "vruntime_scan.fascon.c")
ok = r.returncode == 0 and r.stdout.split() == ["1497000", "1494003"] and os.path.isfile(gen) and "fsc_reduce_task_1(&arena_task, &_flt" in open(gen, encoding="utf-8").read()
report(ok, "examples/vruntime_scan.fsc (sum specialization)", r.stderr[-600:] + r.stdout[-600:])

# エスケープしない own はフレームリージョンへ（生成 C がフレームの確保と解放を使い、ヒープに出ないこと）
# non-escaping own values go to the frame region (the generated C allocates and pops frames, nothing reaches the heap)
src = os.path.join(ROOT, "tests", "ok", "frame.fsc")
out = os.path.join(tmp, "frame-gen")
r = run([FASCON, "build", src, "--out-dir", out])
gen = os.path.join(out, "frame.fascon.c")
text = open(gen, encoding="utf-8").read() if os.path.isfile(gen) else ""
ok = r.returncode == 0 and text.count("fascon_frame_alloc(") >= 5 and text.count("fascon_frame_release(") >= 8 and "fascon_own_alloc(FASCON_OWN_SPAN(fsc_Big)" in text
report(ok, "ok/frame.fsc (frame region from escape analysis)", r.stderr[-400:])

# 分岐なしの走査の形: 生存ビットマップ + ctz、マスク付きの集計、ループの中にコミット点がないこと
# the shape of branch-free scans: live bitmap + ctz, masked reductions, no commit point inside fixed-trip loops
src = os.path.join(ROOT, "tests", "latch", "latch.fsc")
r = run([FASCON, "regions", src, "--lang", "en"])
ok = r.returncode == 0 and "(9 masked: filters, counts, min / max)" in r.stdout and "driven by the live bitmap + ctz (no per-slot branch): 3" in r.stdout
report(ok, "latch/latch.fsc (bitmap loops and masked reductions)", r.stdout[-600:])

# 列: 同じプログラムを --columns on / mirrored / off で走らせ、どれも cols.expected と一致すること。mirrored の C は列の
# 走査と写しの作り直しを使い（完全列化の前の 1.0 と同じ C）、off の C は 1.0.0 と同じ表（列なし）であること。on の C は
# 条件を満たすアリーナ（tiny・big）を完全列化し、写しの列に残る task では書き込みの多いフィールドの列を作らないこと
# columns: the same program run with --columns on / mirrored / off must print cols.expected every time; the "mirrored"
# C must use the column scans and mirror rebuilds (the same C as 1.0 before True SoA), the "off" C must have the 1.0.0
# tables (no columns); the "on" C must make the eligible arenas (tiny, big) True SoA and give the write-heavy fields of
# task (which stays mirrored) no columns
src = os.path.join(ROOT, "tests", "cols", "cols.fsc")
expected = open(os.path.join(ROOT, "tests", "cols", "cols.expected"), encoding="utf-8").read()
gens = {}
for mode in ("on", "mirrored", "off"):
    out = os.path.join(tmp, "cols-" + mode)
    if have_cc:
        r = run([FASCON, "run", src, "--out-dir", out, "--columns", mode])
        report(r.returncode == 0 and r.stdout == expected, "cols/cols.fsc (run, --columns %s)" % mode, r.stderr[-400:] + r.stdout[-200:])
    else:
        run([FASCON, "build", src, "--out-dir", out, "--columns", mode])
    g = os.path.join(out, "cols.fascon.c")
    gens[mode] = open(g, encoding="utf-8").read() if os.path.isfile(g) else ""
on, mir, off = gens["on"], gens["mirrored"], gens["off"]
need = ["f20_col_sum_u64(arena->col.", "f20_col_sum_u32(arena->col.", "f20_col_count_bits(arena->col.", "f20_col_pick_key(arena->col.", "F20_DEFINE_TABLE_COLS(task,", "arena_task_mirror_p(_w", "arena_task_unmirror(", "f20_col_key_fresh(arena_tiny.col."]
missing = [x for x in need if x not in mir]
# get_mut の借用の終わりでは、書き込みが届く列だけを作り直す / at the end of a get_mut borrow only the columns its writes reach are rebuilt
if not re.search(r"arena_task_mirror_m[0-9a-f]+\(p\);", mir):
    missing.append("arena_task_mirror_m<mask>(p);")
# スロットの中の場所を束縛した match / if let も、借用の終わり（return を含むどの出口でも）で届く列を作り直す
# a match / if-let binding of a place inside the slot also rebuilds the columns its writes reach when the borrow ends
# (at every exit, return included)
if len(re.findall(r"arena_task_mirror_(?:p|m[0-9a-f]+)\(_w[0-9]+\); /\* (?:end of the &mut borrow `[a-z]+` \(a place inside the slot\)|`[a-z]+` の &mut の借用（スロットの中の場所）の終わり)", mir)) < 8:
    missing.append("arena_task_mirror_*(_wN) at the end of a match binding of a place in the slot")
report(not missing and mir.count(", 1);") >= 1, "cols/cols.fsc (--columns mirrored: C uses the column scans)", "missing: %s" % missing)
need_on = ["F20_DEFINE_TABLE_COLS(tiny,", "f20_part_tiny_t", "arena_tiny.col.ts_vruntime[", "f20_col_sum_u64(arena->col.ts_", "f20_col_pick64_m((const uint64_t *)(const void *)arena->col.ts_", "arena_tiny_put(i, v);", "arena_tiny_ts_zero(", "F20_DEFINE_TABLE_COLS(task,", "arena_task_mirror_p("]
missing = [x for x in need_on if x not in on]
if "f20_col_key_fresh(arena_tiny.col." in on or "arena_tiny_mirror_m" in on:
    missing.append("no key column / mirror rebuild for the True-SoA field of tiny")
report(not missing, "cols/cols.fsc (--columns on: True SoA for tiny / big, mirrored columns for task)", "missing: %s" % missing)
report(off != "" and "f20_col_" not in off.split("/* ───── arena task:")[1] and "_mirror" not in off and "F20_DEFINE_TABLE(task," in off, "cols/cols.fsc (--columns off = 1.0.0 tables)")
r = run([FASCON, "regions", src, "--lang", "en", "--columns", "mirrored"])
report(r.returncode == 0 and "reductions that read columns (they scan a column of just the values they read, never the slots): 14" in r.stdout and "task.min7_vruntime" in r.stdout, "cols/cols.fsc (regions --columns mirrored lists the columns)", r.stdout[-600:])
r = run([FASCON, "regions", src, "--lang", "en"])
ok = r.returncode == 0 and re.search(r"tiny\.ts_vruntime +True-SoA \(single-write\)", r.stdout) and re.search(r"task\.fb0 +Mirrored-SoA \(dual-write\)", r.stdout) and "task.vruntime: a match / if let binding the element (line 85)" in r.stdout and "`vruntime` is write-heavy (bulk-write weight" in r.stdout
report(bool(ok), "cols/cols.fsc (regions: True-SoA / Mirrored-SoA, why task stays mirrored, the write-heavy exclusion)", r.stdout[-900:])

# 完全列化（True SoA）: tests/ok/tsoa_*.fsc を --columns on / mirrored / off × --nontemporal auto / on / off のすべてで走らせ、
# どれも *.expected と同じこと。on の C が完全列化の形（スロットに残る部分・列の正本・番兵へ逸らす添字・マスク付きの走査・
# #[on_drop] の組み立て直し）を使い、表ごとの判定と理由・非時間的ストアの判定が fascon regions に出ること
# True SoA: run tests/ok/tsoa_*.fsc with every combination of --columns on / mirrored / off and --nontemporal
# auto / on / off, each printing *.expected; the "on" C must use the True-SoA forms (the slot part, the column as the
# only copy, sentinel-diverting indices, masked scans, rebuilding for #[on_drop]), and fascon regions must show each
# table's decision, its reasons and the non-temporal decisions
ts_gen = {}
for name in ("tsoa_life", "tsoa_fallback", "tsoa_nt", "tsoa_float", "tsoa_float_nt", "tsoa_rmw"):
    src = os.path.join(ROOT, "tests", "ok", name + ".fsc")
    expected = open(os.path.join(ROOT, "tests", "ok", name + ".expected"), encoding="utf-8").read()
    bad = []
    for cm in ("on", "mirrored", "off"):
        for nm in ("auto", "on", "off"):
            out = os.path.join(tmp, "%s-%s-%s" % (name, cm, nm))
            if have_cc:
                r = run([FASCON, "run", src, "--out-dir", out, "--columns", cm, "--nontemporal", nm], timeout=300)
                if r.returncode != 0 or r.stdout != expected:
                    bad.append("%s/%s" % (cm, nm))
            else:
                run([FASCON, "build", src, "--out-dir", out, "--columns", cm, "--nontemporal", nm])
            g = os.path.join(out, name + ".fascon.c")
            ts_gen[(name, cm, nm)] = open(g, encoding="utf-8").read() if os.path.isfile(g) else ""
    if have_cc:
        report(not bad, "ok/%s.fsc (same output for --columns on|mirrored|off x --nontemporal auto|on|off)" % name, "differs: %s" % bad)
life = ts_gen[("tsoa_life", "on", "auto")]
need = ["f20_part_task_t", "arena_task.col.ts_vruntime[", "arena_task.col.ts_weight[", "arena_task_put(i, v);", "arena_task_ts_zero(", "*out = arena_task_load(", "arena_task_ix(", "arena_task_ix_r(", "arena_task_ix_p(", "f20_col_sum_u64_m(arena->col.ts_vruntime, arena->col.fb", "f20_col_pick64_m((const uint64_t *)(const void *)arena->col.ts_vruntime", "f20_col_pick32_m((const uint32_t *)(const void *)arena->col.ts_weight", "{ fsc_Job _tv = arena_jobs_load(F20_ID_INDEX(id, ARENA_jobs_K)); fsc_drop_Job(&_tv); }", "if (id == 0u) { fsc_Job *p = (fsc_Job *)v; fsc_drop_Job(&(*p)); }", "arena_jobs_ix_strict("]
missing = [x for x in need if x not in life]
if "arena_task_mirror_m" in life or "f20_col_key_fresh(arena_task" in life:
    missing.append("no mirror rebuilds / key columns for the True-SoA fields of task")
report(not missing, "ok/tsoa_life.fsc (C: slot part, column as the only copy, sentinel indices, masked scans, #[on_drop] rebuilt from the columns)", "missing: %s" % missing)
mir = ts_gen[("tsoa_life", "mirrored", "auto")]
report("f20_part_" not in mir and "ts_vruntime" not in mir and "F20_DEFINE_TABLE_COLS(task," in mir, "ok/tsoa_life.fsc (--columns mirrored keeps the slot whole)")
r = run([FASCON, "regions", os.path.join(ROOT, "tests", "ok", "tsoa_life.fsc"), "--lang", "en"])
ok = r.returncode == 0 and all(re.search(p, r.stdout) for p in (r"task\.ts_vruntime +True-SoA \(single-write\)", r"task\.ts_weight +True-SoA \(single-write\)", r"jobs\.ts_cost +True-SoA \(single-write\)", r"task\.fb0 +Mirrored-SoA \(dual-write\)"))
report(bool(ok), "ok/tsoa_life.fsc (regions: True-SoA (single-write) / Mirrored-SoA (dual-write))", r.stdout[-800:])
r = run([FASCON, "regions", os.path.join(ROOT, "tests", "ok", "tsoa_fallback.fsc"), "--lang", "en"])
reasons = ["abi line 40: the element `Abi` is #[stable_abi]", "wire.x: the element `Wire` is #[wire]", "ffi.v: the element `Ffi` or an Id of @ffi crosses the extern \"C\" boundary of `ffi_weight`", "esc.v: a reference to the element `&@a[id]`", "addr.v: its address is taken (`&@a[id].v`"]
missing = [x for x in reasons if x not in r.stdout]
if not re.search(r"addr\.ts_w +True-SoA \(single-write\)", r.stdout):
    missing.append("addr.ts_w True-SoA")
report(r.returncode == 0 and not missing, "ok/tsoa_fallback.fsc (#[stable_abi] / #[wire] / extern \"C\" / escaping references / address-taken fields fall back, with reasons)", "missing: %s" % missing)
nt = {m: ts_gen[("tsoa_nt", "on", m)] for m in ("auto", "on", "off")}
ok = nt["auto"].count("F20_NT_STORE_U64(&arena_big.col.ts_v[") == 1 and nt["auto"].count("F20_NT_STORE") == 1 and nt["auto"].count("F20_SFENCE();") == 1
ok = ok and nt["on"].count("F20_NT_STORE") == 3 and "F20_NT_STORE_U64(&arena_irqd.col.ts_v[" in nt["on"] and nt["on"].count("F20_SFENCE();") == 3
ok = ok and "F20_NT_STORE" not in nt["off"] and "F20_SFENCE();" not in nt["off"]
ok = ok and all("F20_NT_STORE" not in ts_gen[("tsoa_nt", cm, nm)] for cm in ("mirrored", "off") for nm in ("auto", "on", "off"))
report(ok, "ok/tsoa_nt.fsc (C: non-temporal stores + F20_SFENCE only where allowed; --nontemporal auto / on / off)")
r = run([FASCON, "regions", os.path.join(ROOT, "tests", "ok", "tsoa_nt.fsc"), "--lang", "en"])
lines = ["big.v line 60: non-temporal stores (F20_NT_STORE)", "big.w line 67: plain stores — the next statement reads the same column", "irqd.v line 79: plain stores — an arena shared with interrupt handlers or tasks", "conns.bytes: a shared arena (one instance for every core): never True SoA"]
missing = [x for x in lines if x not in r.stdout]
report(r.returncode == 0 and not missing, "ok/tsoa_nt.fsc (regions: bulk-overwrite decisions, shared and interrupt-shared tables)", "missing: %s" % missing)

# 浮動小数点の完全列化（#[fast_math]）: on の C が float / double の列・ベクトルの累計（f20_col_sum_f32 / _f64、条件付きは _m）・
# IEEE-754 の順序の鍵の列（f20_fkey_* と f20_col_pick_key）を使い、属性のないループは書いた順のまま。8 MiB 以上の列への一括
# 上書きは F20_NT_STORE_F32 / _F64。mirrored / off に浮動小数点の列は無い
# float True SoA (#[fast_math]): the "on" C uses float / double columns, vector accumulators (f20_col_sum_f32 / _f64, _m
# when filtered) and IEEE-754 order key columns (f20_fkey_* with f20_col_pick_key), loops without the attribute stay in
# written order; bulk overwrites of columns of 8 MiB or more use F20_NT_STORE_F32 / _F64; mirrored / off have no float
# columns
fl = ts_gen[("tsoa_float", "on", "auto")]
need = ["F20_ALIGN128 float ts_x[", "F20_ALIGN128 float ts_vx[", "F20_ALIGN128 double ts_mass[", "f20_col_sum_f64(arena->col.ts_mass, arena->live, n)", "f20_col_sum_f32(arena->col.ts_x, arena->live, n)", "f20_col_sum_f32_m(arena->col.ts_vx, arena->col.fb", "f20_fkey_f64((*v).charge, 0)", "f20_fkey_f64((*v).charge, 1)", "f20_col_pick_key(arena->col.min", "if (f20_f64_is_nan(*acc)) return;", "#define FASCON2_FLOAT 1"]
missing = [x for x in need if x not in fl]
report(not missing, "ok/tsoa_float.fsc (C: float / double True-SoA columns, vector sums, IEEE-754 key columns, NaN start)", "missing: %s" % missing)
report(all("ts_mass" not in ts_gen[("tsoa_float", cm, "auto")] and "f20_col_sum_f" not in ts_gen[("tsoa_float", cm, "auto")] for cm in ("mirrored", "off")), "ok/tsoa_float.fsc (--columns mirrored / off: no float True-SoA columns, loops in written order)")
ok = ts_gen[("tsoa_float_nt", "on", "auto")].count("F20_NT_STORE_F64(&arena_grid.col.ts_v[") == 1 and ts_gen[("tsoa_float_nt", "on", "auto")].count("F20_NT_STORE_F32(&arena_grid.col.ts_w[") == 1
ok = ok and "F20_NT_STORE" not in ts_gen[("tsoa_float_nt", "on", "off")]
report(ok, "ok/tsoa_float_nt.fsc (C: F20_NT_STORE_F32 / _F64 for float columns of 8 MiB or more)")
r = run([FASCON, "regions", os.path.join(ROOT, "tests", "ok", "tsoa_float.fsc"), "--lang", "en"])
ok = r.returncode == 0 and all(re.search(p, r.stdout) for p in (r"parts\.ts_x +True-SoA \(single-write\) +value column \(f32\)", r"parts\.ts_mass +True-SoA \(single-write\) +value column \(f64\)", r"parts\.min\d+_charge +Mirrored-SoA \(dual-write\) +float pick-key column \(min\)"))
report(bool(ok), "ok/tsoa_float.fsc (regions: float value columns and float pick-key columns)", r.stdout[-900:])

# 条件付き一括更新（Masked Column RMW）: on の C が f20_col_masked_add_* / _set_* を呼び、整数の加算は桁あふれした語から
# 逐次のループへ続ける。8 MiB 以上の列では全部 1 の語だけ非時間的ストア（最後の引数が 1）。mirrored / off では使わない。
# fascon regions に列・ビット列・カーネル・ストアの種類が出ること。カーネルの単体テスト（0 の語・全部 1 の語・ばらばらの語・
# 端数・-0.0・NaN・桁あふれの語）を -O2 と ASan / UBSan で走らせ、桁あふれのパニックが on と off で同じ場所・同じ出力のこと
# masked column RMW: the "on" C calls f20_col_masked_add_* / _set_*, and integer adds continue from an overflowing word
# with the sequential loop; columns of 8 MiB or more use non-temporal stores for all-one words only (last argument 1);
# mirrored / off never use them. fascon regions lists the column, the bit column, the kernel and the store kind. The
# kernel unit test (zero, all-one and mixed words, tails, -0.0, NaN, overflowing words) runs at -O2 and under ASan /
# UBSan, and the overflow panic happens at the same place with the same output for on and off
rm = ts_gen[("tsoa_rmw", "on", "auto")]
need = ["f20_col_masked_add_u32(arena_items.col.ts_hits, arena_items.col.fb0, ", "f20_col_masked_set_u64(arena_items.col.ts_total, arena_items.col.fb1, ", "f20_col_masked_add_i32(arena_items.col.ts_delta, arena_items.col.fb2, ", "f20_col_masked_set_i64(arena_items.col.ts_stamp, arena_items.col.fb3, ", "f20_col_masked_add_f32(arena_items.col.ts_heat, arena_items.col.fb0, ", "f20_col_masked_set_f64(arena_items.col.ts_level, arena_items.col.fb4, ", "if (FASCON_UNLIKELY(_stop"]
missing = [x for x in need if x not in rm]
if re.search(r"f20_col_masked_\w+\([^;]*, 1\);", rm):
    missing.append("no non-temporal stores below 8 MiB")
report(not missing, "ok/tsoa_rmw.fsc (C: f20_col_masked_add_* / _set_* for u32 / u64 / i32 / i64 / f32 / f64, overflow continues sequentially)", "missing: %s" % missing)
report(all("f20_col_masked_" not in ts_gen[("tsoa_rmw", cm, nm)] for cm in ("mirrored", "off") for nm in ("auto", "on", "off")), "ok/tsoa_rmw.fsc (--columns mirrored / off: no masked column RMW)")
fnt = ts_gen[("tsoa_float_nt", "on", "auto")]
report(re.search(r"f20_col_masked_add_f64\(arena_grid\.col\.ts_v, arena_grid\.col\.fb0, _n\d+, _x\d+, 1\);", fnt) is not None and re.search(r"f20_col_masked_add_f64\([^;]*, 0\);", ts_gen[("tsoa_float_nt", "on", "off")]) is not None, "ok/tsoa_float_nt.fsc (masked RMW: non-temporal all-one words at 8 MiB or more, plain with --nontemporal off)")
r = run([FASCON, "regions", os.path.join(ROOT, "tests", "ok", "tsoa_rmw.fsc"), "--lang", "en"])
lines = ["items.hits line 92: f20_col_masked_add_u32 (ts_hits & fb0) — plain stores", "items.total line 97: f20_col_masked_set_u64 (ts_total & fb1)", "items.delta line 102: f20_col_masked_add_i32 (ts_delta & fb2)", "items.stamp line 108: f20_col_masked_set_i64 (ts_stamp & fb3)", "items.heat line 115: f20_col_masked_add_f32 (ts_heat & fb0)", "items.level line 121: f20_col_masked_set_f64 (ts_level & fb4)"]
missing = [x for x in lines if x not in r.stdout]
r2 = run([FASCON, "regions", os.path.join(ROOT, "tests", "ok", "tsoa_float_nt.fsc"), "--lang", "en"])
if "grid.v line 32: f20_col_masked_add_f64 (ts_v & fb0) — all-one words use non-temporal stores" not in r2.stdout:
    missing.append("tsoa_float_nt grid.v non-temporal")
report(r.returncode == 0 and not missing, "ok/tsoa_rmw.fsc (regions: masked column RMW kernels, bit columns and store kinds)", "missing: %s" % missing)
if have_cc:
    CC = next(c for c in ("cc", "gcc", "clang") if shutil.which(c))
    d = os.path.join(tmp, "rmwk")
    os.makedirs(d, exist_ok=True)
    bad = []
    for tag, flags in (("O2", ["-O2"]), ("san", ["-O1", "-g", "-fsanitize=address,undefined", "-fno-sanitize-recover=all"])):
        exe = os.path.join(d, "rmw-" + tag)
        r = run([CC, "-std=gnu11", "-Wall", "-Wextra", "-Werror", "-DFASCON2_HOSTED_MMIO", "-I", os.path.join(ROOT, "runtime"), os.path.join(ROOT, "tests", "cols", "rmw_kernels.c"), "-o", exe] + flags)
        if r.returncode != 0:
            if tag == "san" and any(k in r.stderr for k in ("sanitize", "asan", "ubsan", "libclang_rt")):
                continue
            bad.append("%s: %s" % (tag, r.stderr[-300:]))
            continue
        r = run([exe], timeout=120)
        if r.returncode != 0 or r.stdout.strip() != "ok":
            bad.append("%s: rc=%d %s %s" % (tag, r.returncode, r.stdout[-200:], r.stderr[-300:]))
    report(not bad, "cols/rmw_kernels.c (masked RMW kernels against a scalar model: zero / all-one / mixed words, tails, -0.0, NaN, overflow; -O2 and ASan / UBSan)", "; ".join(bad))
    # 0 の語は列の行に触れない: 0 の語だけが覆う列のページを PROT_NONE にしてから 12 本の走査関数を走らせる（触れば SIGSEGV）。
    # 列と条件の語の直後にも PROT_NONE の番兵ページを置く（n の先を読まない）。Linux だけ（mmap / mprotect）
    # zero words never touch the column: the pages only zero words cover are PROT_NONE while each of the 12 kernels runs
    # (a touch is a SIGSEGV), with PROT_NONE guard pages right after the column and the filter words (no read past n).
    # Linux only (mmap / mprotect)
    if sys.platform.startswith("linux"):
        bad = []
        for tag, flags in (("O2", ["-O2"]), ("san", ["-O1", "-g", "-fsanitize=address,undefined", "-fno-sanitize-recover=all"])):
            exe = os.path.join(d, "rmwu-" + tag)
            r = run([CC, "-std=gnu11", "-Wall", "-Wextra", "-Werror", "-DFASCON2_HOSTED_MMIO", "-I", os.path.join(ROOT, "runtime"), os.path.join(ROOT, "tests", "cols", "rmw_untouched.c"), "-o", exe] + flags)
            if r.returncode != 0:
                if tag == "san" and any(k in r.stderr for k in ("sanitize", "asan", "ubsan", "libclang_rt")):
                    continue
                bad.append("%s: %s" % (tag, r.stderr[-300:]))
                continue
            r = run([exe], timeout=300)
            if r.returncode != 0 or not r.stdout.strip().startswith("ok"):
                bad.append("%s: rc=%d %s %s" % (tag, r.returncode, r.stdout[-300:], r.stderr[-300:]))
        report(not bad, "cols/rmw_untouched.c (all 12 masked RMW kernels, nt 0 / 1: zero words never load or store the column (PROT_NONE pages), no read past n, overflowing words untouched; -O2 and ASan / UBSan)", "; ".join(bad))
    src = os.path.join(ROOT, "tests", "cols", "rmw_overflow.fsc")
    res = {}
    for cm in ("on", "off"):
        r = run([FASCON, "run", src, "--out-dir", os.path.join(tmp, "rmw-ov-" + cm), "--columns", cm], timeout=300)
        res[cm] = (r.returncode, r.stdout, r.stderr)
    gen = os.path.join(tmp, "rmw-ov-on", "rmw_overflow.fascon.c")
    used = os.path.isfile(gen) and "f20_col_masked_add_u32(" in open(gen, encoding="utf-8").read()
    ok = used and res["on"] == res["off"] and res["on"][0] == 70 and "add overflow" in res["on"][2]
    report(ok, "cols/rmw_overflow.fsc (an overflowing masked add panics at the same slot with the same output: on == off, rc 70)", "on=%r off=%r used=%s" % (res["on"][:2], res["off"][:2], used))

# gpu_arena: 生成 C は fascon_plat_gpu_* の 4 つだけを（runtime の f20_gpu_* を通して）使い、CUDA・Vulkan・libnuma・
# pthread・インラインアセンブリを直接書かないこと。PC の真似（ワーカースレッド）を ASan + UBSan と TSan で走らせて
# ok/gpu_offload.expected と同じ出力で、--gpu=off（その場で走る・F2707 の警告）も同じ出力。fascon regions の報告と、
# パッケージの安全性ラベル（"GPU / Accelerator offload"）
# gpu_arena: the generated C uses only the four fascon_plat_gpu_* hooks (through the runtime's f20_gpu_*) and writes no
# CUDA, Vulkan, libnuma, pthread or inline assembly itself. The PC emulation (a worker thread) runs under ASan + UBSan and
# TSan with the output of ok/gpu_offload.expected, and --gpu=off (in place, warning F2707) prints the same. Also the
# fascon regions report and the package safety label ("GPU / Accelerator offload")
src = os.path.join(ROOT, "tests", "ok", "gpu_offload.fsc")
expected = open(os.path.join(ROOT, "tests", "ok", "gpu_offload.expected"), encoding="utf-8").read()
out = os.path.join(tmp, "gpu-gen")
r = run([FASCON, "build", src, "--out-dir", out])
gen = open(os.path.join(out, "gpu_offload.fascon.c"), encoding="utf-8").read() if r.returncode == 0 else ""
BANNED_C = (r"\bpthread_", r"\bcuda[A-Z_]", r"\bcu[A-Z][a-z]", r"\bvk[A-Z]", r"\bnuma_", r"\bmbind\b", r"\bset_mempolicy\b", r"\bsched_setaffinity\b", r"\bSetThreadAffinityMask\b", r"__asm__", r"\basm\s*\(", r"\basm\s+volatile")


def c_code_only(c):
    """注釈と文字列を除いた C（禁止した API の検査用） / C without comments and strings (for the banned-API check)"""
    c = re.sub(r"/\*.*?\*/", " ", c, flags=re.S)
    c = re.sub(r"//[^\n]*", " ", c)
    return re.sub(r'"(?:[^"\\\n]|\\.)*"', '""', c)


banned = [w for w in BANNED_C if re.search(w, c_code_only(gen))]
ok = bool(gen) and not banned and "#define FASCON2_GPU 1" in gen and "f20_gpu_dispatch(ARENA_parts_GPU_ID, i, kernel, grid, block, &arena_parts.slot[i].v)" in gen and "F20_GPU_STORAGE(f20_arena_t(parts))" in gen and "const FasconGpuArena fascon2_gpu_arenas[]" in gen
report(ok, "ok/gpu_offload.fsc (C: .bss.fascon_gpu table, dispatch / reclaim through f20_gpu_* -> fascon_plat_gpu_*, no direct thread / GPU / NUMA API or asm)", "banned: %s" % banned)
r = run([FASCON, "run", src, "--out-dir", os.path.join(tmp, "gpu-off"), "--gpu=off", "--lang", "en"]) if have_cc else None
if r is not None:
    goff = os.path.join(tmp, "gpu-off", "gpu_offload.fascon.c")
    ok = r.returncode == 0 and r.stdout == expected and "warning[F2707]" in r.stderr and os.path.isfile(goff) and "#define FASCON2_GPU_OFF 1" in open(goff, encoding="utf-8").read()
    report(ok, "ok/gpu_offload.fsc (--gpu=off: kernels run in place, same output, warning F2707)", r.stderr[-400:] + r.stdout[-200:])
if have_cc and shutil.which("gcc"):
    bad = []
    for tag, flags in (("asan", ["-fsanitize=address,undefined", "-fno-sanitize-recover=all"]), ("tsan", ["-fsanitize=thread"])):
        exe = os.path.join(out, "gpu-" + tag)
        r = run(["gcc", "-std=c11", "-O1", "-g", "-pthread", "-DFASCON2_HOSTED_MMIO", "-DFASCON2_GPU=1", "-I" + out, os.path.join(out, "gpu_offload.fascon.c"), os.path.join(ROOT, "bsp", "host", "fascon2_plat_host.c"), os.path.join(ROOT, "tests", "ok", "gpu_offload.gpu.c"), "-o", exe] + flags)
        if r.returncode != 0:
            if any(k in r.stderr for k in ("sanitize", "asan", "tsan", "libclang_rt")):
                continue
            bad.append("%s build: %s" % (tag, r.stderr[-300:]))
            continue
        r = run([exe], timeout=120)
        if r.returncode != 0 or r.stdout != expected or "WARNING: ThreadSanitizer" in r.stderr or "ERROR: AddressSanitizer" in r.stderr:
            bad.append("%s: rc=%d %s" % (tag, r.returncode, r.stderr[-400:]))
    report(not bad, "ok/gpu_offload.fsc (PC GPU emulation under ASan + UBSan and TSan: no races, no memory errors)", "; ".join(bad))
r = run([FASCON, "regions", src, "--lang", "en"])
report(r.returncode == 0 and "gpu_arena: .bss.fascon_gpu (2 MiB aligned, pinned); dispatch / reclaim / reclaim_wait go through fascon_plat_gpu_register / dispatch / poll / wait only" in r.stdout, "ok/gpu_offload.fsc (regions: gpu_arena placement and hooks)", r.stdout[-600:])
pk = os.path.join(tmp, "gpu-pkg")
os.makedirs(pk, exist_ok=True)
with open(os.path.join(pk, "fascon.toml"), "w", encoding="utf-8") as fh:
    fh.write('[package]\nname = "gpkg"\nversion = "1.0.0"\n')
shutil.copy(src, os.path.join(pk, "main.fsc"))
r = run([FASCON, "build", os.path.join(pk, "main.fsc"), "--out-dir", os.path.join(pk, "build"), "--lang", "en"])
toml = open(os.path.join(pk, "fascon.toml"), encoding="utf-8").read()
report(r.returncode == 0 and 'safety = "Low-Level / Hardware"' in toml and "GPU / Accelerator offload (main.fsc:14)" in toml and "GPU / Accelerator offload (main.fsc:27)" in toml, "pkg safety label (gpu_arena / .dispatch: GPU / Accelerator offload)", toml[-500:])

# qpu_arena: 生成 C は runtime の f20_qpu_* を通して fascon_plat_qpu_* の 6 つだけを呼び、量子 SDK・スレッドの API・インライン
# アセンブリを直接書かないこと。ゲートはコマンドの列に積み、測定のときにまとめて送る。PC の状態ベクトルのシミュレータを ASan + UBSan と TSan で走らせて ok/qpu_bell_state.expected と
# 同じ出力。--qpu=off はスタブ（シミュレータをリンクしない・F2733 の警告・ok/qpu_bell_state.off.expected）、#[allow(qpu_stub)] で
# 警告が消える。FASCON_QPU_SEED で測定の並びが固定され（x86-64 と i686 で同じビット）、種を変えると変わる。fascon regions の
# 報告とパッケージの安全性ラベル（"Quantum / QPU offload"）
# qpu_arena: the generated C calls only the six fascon_plat_qpu_* hooks (through f20_qpu_* of the runtime; gates are queued and
# sent in batches at measurement) and writes no
# quantum SDK, thread API or inline assembly itself. The PC state-vector simulator runs under ASan + UBSan and TSan with the
# output of ok/qpu_bell_state.expected. --qpu=off is the stub (the simulator is not linked, warning F2733,
# ok/qpu_bell_state.off.expected), and #[allow(qpu_stub)] lifts the warning. FASCON_QPU_SEED fixes the sequence of
# measurements (the same bits on x86-64 and i686) and another seed changes it. Also the fascon regions report and the
# package safety label ("Quantum / QPU offload")
src = os.path.join(ROOT, "tests", "ok", "qpu_bell_state.fsc")
circ = os.path.join(ROOT, "tests", "ok", "qpu_bell_state.qpu.c")
expected = open(os.path.join(ROOT, "tests", "ok", "qpu_bell_state.expected"), encoding="utf-8").read()
expected_off = open(os.path.join(ROOT, "tests", "ok", "qpu_bell_state.off.expected"), encoding="utf-8").read()
out = os.path.join(tmp, "qpu-gen")
r = run([FASCON, "build", src, "--out-dir", out])
gen = open(os.path.join(out, "qpu_bell_state.fascon.c"), encoding="utf-8").read() if r.returncode == 0 else ""
QPU_SDK = (r"\bqiskit", r"\bcirq\b", r"\bbraket", r"\bqsharp", r"\bQuEST", r"\bqulacs", r"\bcustatevec", r"\bcuQuantum", r"\bpennylane", r"\bfascon_plat_qpu_", r"\bhost_qpu_")
banned = [w for w in BANNED_C + QPU_SDK if re.search(w, c_code_only(gen))]
need = ["#define FASCON2_QPU 1", "static F20QpuQueue arena_qpu_qpu_q;", "f20_qpu_alloc(ARENA_qpu_QPU_ID, &arena_qpu_qpu_q, count, F20_ID_INDEX(q, ARENA_qpu_K))", "f20_qpu_gate1(ARENA_qpu_QPU_ID, &arena_qpu_qpu_q, op, arena_qpu_qdev(q, 1u), param)", "f20_qpu_gate2(ARENA_qpu_QPU_ID, &arena_qpu_qpu_q, op, d0, d1, param)", "f20_qpu_measure(ARENA_qpu_QPU_ID, &arena_qpu_qpu_q, dev)", "f20_qpu_reset(ARENA_qpu_QPU_ID, &arena_qpu_qpu_q, dev, count)", "f20_qpu_dispatch(ARENA_qpu_QPU_ID, circuit, shots)", "if (wait) f20_qpu_flush(ARENA_qpu_QPU_ID, &arena_qpu_qpu_q);", "arena_qpu_gate2(FASCON_QPU_CX, ", "void fascon_qpu_circuit_register(uint32_t circuit_id, fascon_qpu_circuit_fn fn)"]
missing = [x for x in need if x not in gen]
# runtime の QPU の節が呼ぶ装置の入口は fascon_plat_qpu_* だけ / the device entry points of the QPU section of the runtime are
# fascon_plat_qpu_* only
rt = open(os.path.join(ROOT, "runtime", "fascon2_rt.h"), encoding="utf-8").read()
qsec = rt.split("#if defined(FASCON2_QPU)\n", 1)[1].split("\n#endif\n\n", 1)[0] if "#if defined(FASCON2_QPU)\n" in rt else ""
hooks = sorted(set(re.findall(r"\bfascon_plat_qpu_[a-z0-9_]+", c_code_only(qsec))))
sdk_rt = [w for w in QPU_SDK[:-2] + BANNED_C if re.search(w, c_code_only(qsec))]
ok = bool(gen) and not banned and not missing and hooks == ["fascon_plat_qpu_alloc", "fascon_plat_qpu_dispatch", "fascon_plat_qpu_flush_batch", "fascon_plat_qpu_poll", "fascon_plat_qpu_reset_range", "fascon_plat_qpu_wait"] and not sdk_rt
# コマンドの列: ゲートは f20_qpu_push で積むだけで、装置へ出るのは f20_qpu_flush（fascon_plat_qpu_flush_batch）だけ。flush は
# measure・measure_reg・reclaim_wait・満杯・レジスタのリセットの前・alloc の空き待ちでだけ呼ばれる
# the command queue: gates are only pushed with f20_qpu_push, and only f20_qpu_flush (fascon_plat_qpu_flush_batch) reaches the
# device; flush is called only at measure, measure_reg, reclaim_wait, a full queue, before a register reset and when alloc
# waits for released qubits
gate_bodies = re.findall(r"static inline FASCON_MAYBE_UNUSED void f20_qpu_gate[12]\([^)]*\) \{(.*?)\n\}", qsec, re.S)
ok = ok and len(gate_bodies) == 2 and all("f20_qpu_push" in b and "flush" not in b for b in gate_bodies) and "fascon_plat_qpu_flush_batch(qpu_id, q->cmd, q->len, q->meas)" in qsec
report(ok, "ok/qpu_bell_state.fsc (C: qubits, gates, measure and dispatch through f20_qpu_* -> the 6 fascon_plat_qpu_* hooks only, gates queued and sent in batches, no quantum SDK / thread API / asm)", "banned: %s, missing: %s, hooks: %s, runtime: %s" % (banned, missing, hooks, sdk_rt))
# レジスタ（QReg）: 生成 C は添字のゲート・measure_reg・reset_reg を arena_qpu_* で書き、範囲外は 0x000C、制御 = 標的は 0x0014
# registers (QReg): the generated C writes indexed gates, measure_reg and reset_reg with arena_qpu_*; out of range is 0x000C and
# control = target is 0x0014
regsrc = os.path.join(ROOT, "tests", "ok", "qpu_qft_reg.fsc")
rout = os.path.join(tmp, "qpu-reg-gen")
r = run([FASCON, "build", regsrc, "--out-dir", rout, "--lang", "en"])
rgen = open(os.path.join(rout, "qpu_qft_reg.fascon.c"), encoding="utf-8").read() if r.returncode == 0 else ""
rneed = ["arena_qpu_qalloc(4u)", "arena_qpu_gate2_at(FASCON_QPU_CP, ", "arena_qpu_gate1_at(FASCON_QPU_H, ", "arena_qpu_measure_reg(", "arena_qpu_qreset_reg(", "fascon_plat_kernel_panic(FASCON_PANIC_BOUNDS, ", "fascon_plat_kernel_panic(FASCON_PANIC_QPU_SELF, ", "f20_qpu_measure_reg(ARENA_qpu_QPU_ID, &arena_qpu_qpu_q, base, count)"]
rbanned = [w for w in BANNED_C + QPU_SDK if re.search(w, c_code_only(rgen))]
rmissing = [x for x in rneed if x not in rgen]
report(bool(rgen) and not rbanned and not rmissing and "warning[F2734]" in r.stderr, "ok/qpu_qft_reg.fsc (C: registers with indexed gates, measure_reg / reset_reg, range check 0x000C and control = target 0x0014; F2734 for the early return)", "banned: %s, missing: %s, %s" % (rbanned, rmissing, r.stderr[-300:]))
# F2734 の警告の行（宣言の行）と、警告の付かない量子ビット / the lines of the F2734 warnings (declarations) and qubits without one
r = run([FASCON, "check", os.path.join(ROOT, "tests", "qpu", "drop_warn.fsc"), "--json", "--lang", "en", "--engine", "1"])
try:
    ds = [(d["code"], d["severity"], d["line"]) for d in json.loads(r.stdout)]
except Exception:
    ds = []
r2 = run([FASCON, "check", os.path.join(ROOT, "examples", "quantum_bell.fsc"), "--json", "--lang", "en", "--engine", "1"])
try:
    ds2 = json.loads(r2.stdout)
except Exception:
    ds2 = None
report(ds == [("F2734", "warning", 16), ("F2734", "warning", 24), ("F2734", "warning", 25), ("F2734", "warning", 30)] and ds2 == [], "qpu/drop_warn.fsc (F2734: early return, end of main, if-let arm, statement value; none after measure / reset_reg / a hand-off; quantum_bell.fsc has none)", "%s %s" % (ds, r2.stdout[:300]))
r = run([FASCON, "run", src, "--out-dir", os.path.join(tmp, "qpu-off"), "--qpu=off", "--lang", "en"]) if have_cc else None
if r is not None:
    qoff = os.path.join(tmp, "qpu-off", "qpu_bell_state.fascon.c")
    exe = os.path.join(tmp, "qpu-off", "qpu_bell_state" + (".exe" if sys.platform.startswith("win") else ""))
    sim_linked = False
    if shutil.which("nm") and os.path.isfile(exe):
        nm = run(["nm", exe])
        sim_linked = nm.returncode != 0 or re.search(r"\b(fascon_plat_qpu_|host_qpu_)", nm.stdout) is not None
    ok = r.returncode == 0 and r.stdout == expected_off and "warning[F2733]" in r.stderr and os.path.isfile(qoff) and "#define FASCON2_QPU_OFF 1" in open(qoff, encoding="utf-8").read() and not sim_linked
    report(ok, "ok/qpu_bell_state.fsc (--qpu=off: the stub, gates do nothing and measurements give 0, warning F2733, no simulator linked)", r.stderr[-400:] + r.stdout[-300:] + (" (simulator symbols found)" if sim_linked else ""))
qs = os.path.join(tmp, "qpu-stub-ok")
os.makedirs(qs, exist_ok=True)
with open(os.path.join(qs, "allowed.fsc"), "w", encoding="utf-8") as fh:
    fh.write(open(src, encoding="utf-8").read().replace("qpu_arena @qpu: Qubit[64];", "#[allow(qpu_stub)] qpu_arena @qpu: Qubit[64];"))
r = run([FASCON, "check", os.path.join(qs, "allowed.fsc"), "--qpu=off", "--lang", "en", "--engine", "1"])
r2 = run([FASCON, "build", os.path.join(qs, "allowed.fsc"), "--qpu=off", "--emit-strict-fascon", "--out-dir", os.path.join(qs, "out"), "--lang", "en", "--engine", "1"])
strict_text = open(os.path.join(qs, "out", "allowed.strict.fsc"), encoding="utf-8").read() if os.path.isfile(os.path.join(qs, "out", "allowed.strict.fsc")) else ""
report(r.returncode == 0 and "F2733" not in r.stderr and "#[allow(qpu_stub)]\nqpu_arena qpu: Qubit[64];" in strict_text, "ok/qpu_bell_state.fsc (#[allow(qpu_stub)] lifts F2733 and survives the strict form)", r.stderr[-300:] + r2.stderr[-300:])
if have_cc and shutil.which("gcc"):
    bad = []
    reg_expected = open(os.path.join(ROOT, "tests", "ok", "qpu_qft_reg.expected"), encoding="utf-8").read()
    progs = [(os.path.join(out, "qpu_bell_state.fascon.c"), out, [circ], expected)]
    if rgen:
        progs.append((os.path.join(rout, "qpu_qft_reg.fascon.c"), rout, [], reg_expected))
    for tag, flags in (("asan", ["-fsanitize=address,undefined", "-fno-sanitize-recover=all"]), ("tsan", ["-fsanitize=thread"])):
        for k, (cfile, inc, extra, want) in enumerate(progs):
            exe = os.path.join(inc, "qpu-%s-%d" % (tag, k))
            r = run(["gcc", "-std=c11", "-O1", "-g", "-pthread", "-DFASCON2_HOSTED_MMIO", "-DFASCON2_QPU=1", "-I" + inc, cfile, os.path.join(ROOT, "bsp", "host", "fascon2_plat_host.c")] + extra + ["-o", exe] + flags)
            if r.returncode != 0:
                if any(x in r.stderr for x in ("sanitize", "asan", "tsan", "libclang_rt")):
                    continue
                bad.append("%s build: %s" % (tag, r.stderr[-300:]))
                continue
            r = run([exe], timeout=300)
            if r.returncode != 0 or r.stdout != want or "WARNING: ThreadSanitizer" in r.stderr or "ERROR: AddressSanitizer" in r.stderr or "runtime error" in r.stderr:
                bad.append("%s %s: rc=%d %s" % (tag, os.path.basename(cfile), r.returncode, r.stderr[-400:]))
    report(not bad, "ok/qpu_bell_state.fsc, qpu_qft_reg.fsc (PC state-vector simulator, command queue and batch worker under ASan + UBSan and TSan: no races, no memory errors)", "; ".join(bad))
    # 生成 C・シミュレータ・回路のファイルは -Wall -Wextra -Werror で通る（gcc と clang、シミュレータとスタブ） / the generated
    # C, the simulator and the circuit file pass -Wall -Wextra -Werror (gcc and clang, simulator and stub)
    bad = []
    for cc_ in [c for c in ("gcc", "clang") if shutil.which(c)]:
        for off in (False, True):
            d_ = os.path.join(tmp, "qpu-werror-%s-%d" % (cc_, off))
            rr = run([FASCON, "build", src, "--out-dir", d_] + (["--qpu=off"] if off else []))
            defs = ["-DFASCON2_QPU=1"] + (["-DFASCON2_QPU_OFF=1"] if off else [])
            rr = run([cc_, "-std=c11", "-O2", "-pthread", "-Wall", "-Wextra", "-Werror", "-DFASCON2_HOSTED_MMIO"] + defs + ["-I" + d_, os.path.join(d_, "qpu_bell_state.fascon.c"), os.path.join(ROOT, "bsp", "host", "fascon2_plat_host.c"), circ, "-o", os.path.join(d_, "a.out")])
            if rr.returncode != 0:
                bad.append("%s%s: %s" % (cc_, " --qpu=off" if off else "", rr.stderr[-300:]))
            # レジスタのプログラムも / the register program too
            d2_ = os.path.join(tmp, "qpu-werror-reg-%s-%d" % (cc_, off))
            rr = run([FASCON, "build", regsrc, "--out-dir", d2_] + (["--qpu=off"] if off else []))
            rr = run([cc_, "-std=c11", "-O2", "-pthread", "-Wall", "-Wextra", "-Werror", "-DFASCON2_HOSTED_MMIO"] + defs + ["-I" + d2_, os.path.join(d2_, "qpu_qft_reg.fascon.c"), os.path.join(ROOT, "bsp", "host", "fascon2_plat_host.c"), "-o", os.path.join(d2_, "a.out")])
            if rr.returncode != 0:
                bad.append("%s%s qft_reg: %s" % (cc_, " --qpu=off" if off else "", rr.stderr[-300:]))
    report(not bad, "ok/qpu_bell_state.fsc, qpu_qft_reg.fsc (generated C, simulator and circuit file: -Wall -Wextra -Werror with gcc / clang, simulator and stub)", "; ".join(bad))
r = run([FASCON, "regions", src, "--lang", "en"])
report(r.returncode == 0 and "arena qpu         Qubit[64]" in r.stdout and "qpu_arena: slot = the device qubit number and count (u64); gates and measurements are queued and sent in a batch at measure / measure_reg / reclaim_wait or when the queue is full; the device is reached through fascon_plat_qpu_alloc / flush_batch / reset_range / dispatch / poll / wait only" in r.stdout, "ok/qpu_bell_state.fsc (regions: qpu_arena slots and hooks)", r.stdout[-700:])
# 実行時に制御と標的の添字が同じ: パニック 0x0014 で止まり、装置へは送らない / control and target equal at run time: panic
# 0x0014, nothing is sent to the device
if have_cc:
    r = run([FASCON, "run", os.path.join(ROOT, "tests", "qpu", "self_index.fsc"), "--out-dir", os.path.join(tmp, "qpu-self"), "--lang", "en"])
    report(r.returncode == 70 and r.stdout == "before\n" and "FASCON PANIC 0x0014" in r.stderr, "qpu/self_index.fsc (cx_at with equal indices at run time: panic 0x0014)", "rc=%d %s %s" % (r.returncode, r.stdout[-200:], r.stderr[-300:]))
# FASCON_QPU_LIB: 共有ライブラリ（tests/qpu/plugin_backend.c）に計算を任せる。40 本のレジスタ（組み込みは 16 本まで）が使え、
# ゲートは 4 回の送信（77 個のコマンド）にまとまる。読めないライブラリは理由を出してパニック 0x0015
# FASCON_QPU_LIB: the work goes to a shared library (tests/qpu/plugin_backend.c). A 40-qubit register works (the built-in
# simulator holds 16), and the gates arrive in 4 batches (77 commands). A library that cannot be loaded stops with the reason and
# panic 0x0015
if have_cc and sys.platform.startswith("linux") and shutil.which("cc"):
    pd = os.path.join(tmp, "qpu-plugin")
    os.makedirs(pd, exist_ok=True)
    lib = os.path.join(pd, "libqpuplugin.so")
    rb = run(["cc", "-shared", "-fPIC", "-O2", "-Wall", "-Wextra", "-Werror", "-o", lib, os.path.join(ROOT, "tests", "qpu", "plugin_backend.c")])
    env = dict(os.environ)
    env["FASCON_QPU_LIB"] = lib
    r = run([FASCON, "run", os.path.join(ROOT, "tests", "qpu", "plugin.fsc"), "--out-dir", os.path.join(pd, "out"), "--lang", "en"], env=env)
    env["FASCON_QPU_LIB"] = os.path.join(pd, "missing.so")
    r2 = run([FASCON, "run", os.path.join(ROOT, "tests", "qpu", "plugin.fsc"), "--out-dir", os.path.join(pd, "out2"), "--lang", "en"], env=env)
    ok = rb.returncode == 0 and r.returncode == 0 and r.stdout == "1\n1\n349525\n0\n" and "[plugin] batches 4 commands 77 ranges 2" in r.stderr
    ok = ok and r2.returncode == 70 and "cannot load FASCON_QPU_LIB=" in r2.stderr and "FASCON PANIC 0x0015" in r2.stderr
    report(ok, "qpu/plugin.fsc (FASCON_QPU_LIB: a shared library takes over, a 40-qubit register, gates in 4 batches of 77 commands; a missing library stops with panic 0x0015)", "%s rc=%d %s %s | rc=%d %s" % (rb.stderr[-200:], r.returncode, r.stdout[-200:], r.stderr[-300:], r2.returncode, r2.stderr[-300:]))
pk = os.path.join(tmp, "qpu-pkg")
os.makedirs(pk, exist_ok=True)
with open(os.path.join(pk, "fascon.toml"), "w", encoding="utf-8") as fh:
    fh.write('[package]\nname = "qpkg"\nversion = "1.0.0"\n')
shutil.copy(src, os.path.join(pk, "main.fsc"))
r = run([FASCON, "build", os.path.join(pk, "main.fsc"), "--out-dir", os.path.join(pk, "build"), "--lang", "en"])
toml = open(os.path.join(pk, "fascon.toml"), encoding="utf-8").read()
report(r.returncode == 0 and 'safety = "Low-Level / Hardware"' in toml and "Quantum / QPU offload (main.fsc:9)" in toml, "pkg safety label (qpu_arena / Qubit / QReg / QpuFence: Quantum / QPU offload)", toml[-500:])

# 標準ライブラリのモジュール（net::tcp は net::wire を取り込む）を使っても、今いるフォルダに <std>/ を作らない（キャッシュは
# 取り込んだファイルのフォルダの .fascon-cache/ だけ）
# a standard library module that imports another one (net::tcp imports net::wire) leaves no <std>/ folder in the current
# folder (the only cache is .fascon-cache/ next to the importing file)
sd = os.path.join(tmp, "std-cache")
os.makedirs(sd, exist_ok=True)
shutil.copy(os.path.join(ROOT, "tests", "ok", "lib_net.fsc"), sd)
r = run([FASCON, "build", "lib_net.fsc", "--engine", "1", "--out-dir", "out", "--lang", "en"], cwd=sd)
report(r.returncode == 0 and not os.path.exists(os.path.join(sd, "<std>")) and os.path.isdir(os.path.join(sd, ".fascon-cache", "modules")), "module cache: no <std>/ folder in the current folder for standard library modules", r.stderr[-400:] + " " + " ".join(sorted(os.listdir(sd))))

# --target hpc: 生成 C が FASCON2_HPC・64 ビット Id・計算ノードの論理コアの数を定義し、各コアの入口（main と spawn_on の
# 入口）で fascon_plat_pin_core / fascon_plat_numa_node / fascon_plat_numa_bind だけを呼ぶ（sched_setaffinity・mbind・
# libnuma・pthread を直接書かない）。#[numa_node(1)] の共有の表は main が固定する。fascon regions の HPC の節、F3901 の
# 警告の場所と #[allow(hpc_io)] での解除
# --target hpc: the generated C defines FASCON2_HPC, 64-bit Ids and the node's logical core count, and at each core's
# entry (main and spawn_on entries) calls only fascon_plat_pin_core / fascon_plat_numa_node / fascon_plat_numa_bind (no
# direct sched_setaffinity, mbind, libnuma or pthread). main binds the #[numa_node(1)] shared table. Also the HPC section
# of fascon regions, where the F3901 warning lands and its lifting with #[allow(hpc_io)]
src = os.path.join(ROOT, "tests", "ok", "hpc_compute.fsc")
out = os.path.join(tmp, "hpc-gen")
r = run([FASCON, "build", src, "--out-dir", out, "--lang", "en"])
gen = open(os.path.join(out, "hpc_compute.fascon.c"), encoding="utf-8").read() if r.returncode == 0 else ""
need = ["#define FASCON2_HPC 1", "#define FASCON2_ID64 1", "#define FASCON2_MAX_CPUS 8u", "static FASCON_MAYBE_UNUSED void f20_hpc_core_enter(void) {", "fascon_plat_pin_core(core);", "const uint32_t node = fascon_plat_numa_node(core);", "(void)fascon_plat_numa_bind((void *)&arena_part, sizeof arena_part, node);", "(void)fascon_plat_numa_bind((void *)&fascon__cpu[core % FASCON2_MAX_CPUS], sizeof fascon__cpu[0], node);", "(void)fascon_plat_numa_bind((void *)&arena_totals, sizeof arena_totals, 1u);", "static void fsc_spawn_worker(uint64_t a) {\n    (void)a;\n    f20_hpc_core_enter();"]
missing = [x for x in need if x not in gen]
missing += ["banned " + w for w in BANNED_C if re.search(w, c_code_only(gen))]
report(bool(gen) and not missing, "ok/hpc_compute.fsc (C: FASCON2_HPC, 64-bit Ids, pin + NUMA bind at every core entry through fascon_plat_* only, #[numa_node] table)", "missing: %s" % missing)
r = run([FASCON, "regions", src, "--lang", "en"])
lines = ["--target hpc: compute node cores=8 smt=2 numa=2 (// fascon-topology:), #[no_smt]", "core 1   compute root: `worker` (line 72) — physical core 1, NUMA node 0", "core 2   compute root: `worker` (line 73) — physical core 2, NUMA node 1", "#[numa_node(1)] totals → NUMA node 1", "functions reachable from compute cores: worker, beacon", "F3901 I/O reachable from compute cores: the I/O port `post` — `beacon` (line 66) (lifted by #[allow(hpc_io)])", "Id = 64 bits [generation 32 bits | index 32 bits]"]
missing = [x for x in lines if x not in r.stdout]
report(r.returncode == 0 and not missing, "ok/hpc_compute.fsc (regions: compute node, core roles, NUMA nodes, reachable functions, lifted F3901)", "missing: %s" % missing)
r = run([FASCON, "check", os.path.join(ROOT, "tests", "hpc", "io_noise.fsc"), "--json", "--lang", "en"])
try:
    ds = [(d["code"], d["severity"], d.get("line")) for d in json.loads(r.stdout)]
except Exception as e:  # noqa: BLE001
    ds = ["<%s>" % e]
r2 = run([FASCON, "check", src, "--json", "--lang", "en"])
try:
    d2 = [d["code"] for d in json.loads(r2.stdout)]
except Exception as e:  # noqa: BLE001
    d2 = ["<%s>" % e]
report(ds == [("F3901", "warning", 11)] and "F3901" not in d2, "hpc/io_noise.fsc (F3901 warning on the port write reached from compute core 1; main's gpu_dispatch and #[allow(hpc_io)] are quiet)", "%s / %s" % (ds, d2))

# fascon-gc とローカルの own: 生成 C の形（own の先まで辿る記述子で根にする・解放の前に持ち主を NULL にする・フレームの
# 領域を戻す前に NULL・戻り値の入れ物も根・一時値は受け手へ渡すときに根から外す）。gc_local_own_roots.fsc・gc_shared_own.fsc・
# gc_own_refresh.fsc と既存の gc のテストを、AddressSanitizer + UBSan + LeakSanitizer（-DFASCON2_HEAP_MALLOC: own の確保を
# malloc に）と別名の検査（-DFASCON2_GC_ALIAS_CHECK: 1 回の走査で同じ own へ 2 度届いたら止まる）で走らせ、共有の gc_arena は
# ThreadSanitizer でも走らせる（データ競合なし・同じ出力）
# fascon-gc and local owns: the shape of the C (roots registered with descriptors that follow own, owners cleared to NULL
# before freeing, NULL before the frame space is popped, return slots as roots, temporaries leaving the roots when handed
# over). gc_local_own_roots.fsc, gc_shared_own.fsc, gc_own_refresh.fsc and the existing gc tests run under AddressSanitizer
# + UBSan + LeakSanitizer (-DFASCON2_HEAP_MALLOC: own allocations through malloc) with the alias check
# (-DFASCON2_GC_ALIAS_CHECK: stop when one walk reaches the same own twice); the shared gc_arena tests also run under
# ThreadSanitizer (no data race, the same output)
src = os.path.join(ROOT, "tests", "ok", "gc_local_own_roots.fsc")
out = os.path.join(tmp, "gc-own-gen")
r = run([FASCON, "build", src, "--out-dir", out, "--lang", "en"])
gen = os.path.join(out, "gc_local_own_roots.fascon.c")
text = open(gen, encoding="utf-8").read() if os.path.isfile(gen) else ""
need = ["F20_GC_ROOT(0, &h, &fsc_td_Own_Holder);", "fsc_own_drop_at_Holder(&", "*pp = NULL;\n        fascon_own_free(x);", "f = NULL; /* fascon-gc: off the roots before the frame space is popped */", "(a root through own) */", "/* the own temporaries go to their receiver (removed from the roots; from here the receiver is the root) */", "(an #[on_drop] may collect) */"]
missing = [x for x in need if x not in text]
report(r.returncode == 0 and not missing, "ok/gc_local_own_roots.fsc (C: own roots with F20_GC_OWN descriptors, NULL before free, frame NULL before pop, return slots, hand-over of temporaries)", "missing: %s" % missing)
if have_cc and shutil.which("gcc") and not sys.platform.startswith("win"):
    env = dict(os.environ)
    env["ASAN_OPTIONS"] = "detect_leaks=1:abort_on_error=1"
    env["UBSAN_OPTIONS"] = "halt_on_error=1:print_stacktrace=1"
    env["CC"] = "gcc"
    bad = []
    tried = 0
    for f in ("gc_local_own_roots.fsc", "gc_shared_own.fsc", "gc_own_refresh.fsc", "gc_basic.fsc", "gc_own_promote.fsc", "gc_temp_roots.fsc", "gc_chan_roots.fsc", "gc_shared.fsc", "gc_auto_promote.fsc"):
        e = dict(env)
        e["FASCON_CFLAGS"] = "-O1 -g -fsanitize=address,undefined -fno-sanitize-recover=all -fno-omit-frame-pointer -DFASCON2_HEAP_MALLOC -DFASCON2_GC_ALIAS_CHECK"
        r = run([FASCON, "run", os.path.join(ROOT, "tests", "ok", f), "--out-dir", os.path.join(tmp, "gc-san-" + f), "--lang", "en"], env=e, timeout=600)
        if r.returncode != 0 and any(k in r.stderr for k in ("cannot find", "libasan", "libubsan", "unrecognized")):
            continue
        tried += 1
        exp = open(os.path.join(ROOT, "tests", "ok", f[:-4] + ".expected"), encoding="utf-8").read()
        if r.returncode != 0 or r.stdout != exp:
            bad.append("%s: rc=%d %s" % (f, r.returncode, (r.stderr + r.stdout)[-300:]))
    # 1 本も作れなかった（C コンパイラにサニタイザの実行時ライブラリがない）ときは合格に数えない
    # when not one program could be built (the C compiler has no sanitizer runtime) it does not count as a pass
    if tried == 0:
        skip("fascon-gc under ASan + UBSan + LeakSanitizer + alias check", "the C compiler has no ASan / UBSan runtime")
    else:
        report(not bad, "fascon-gc under ASan + UBSan + LeakSanitizer + alias check (%d programs: local own roots, shared, refresh, the earlier gc tests)" % tried, "; ".join(bad))
    bad = []
    tried = 0
    for f in ("gc_shared_own.fsc", "gc_shared.fsc"):
        e = dict(env)
        e["FASCON_CFLAGS"] = "-O1 -g -fsanitize=thread"
        d = os.path.join(tmp, "gc-tsan-" + f)
        r = run([FASCON, "run", os.path.join(ROOT, "tests", "ok", f), "--out-dir", d, "--lang", "en"], env=e, timeout=600)
        if r.returncode != 0 and any(k in r.stderr for k in ("cannot find", "libtsan", "unrecognized")):
            continue
        tried += 1
        exp = open(os.path.join(ROOT, "tests", "ok", f[:-4] + ".expected"), encoding="utf-8").read()
        exe = os.path.join(d, f[:-4])
        for k in range(5):
            if k > 0:
                r = run([exe], timeout=300)
            if r.returncode != 0 or r.stdout != exp or "ThreadSanitizer" in r.stderr:
                bad.append("%s run %d: rc=%d %s" % (f, k, r.returncode, r.stderr[-400:]))
                break
    if tried == 0:
        skip("fascon-gc shared gc_arena under ThreadSanitizer", "the C compiler has no TSan runtime")
    else:
        report(not bad, "fascon-gc shared gc_arena under ThreadSanitizer (%d programs x 5 runs: no data race, same output)" % tried, "; ".join(bad))

# fascon_put_f64 / _f32: 乱数のビットの並み 40 万個を、Python の repr と Decimal で確かめる（往復・最短・近い方・形）
# fascon_put_f64 / _f32: 400,000 random bit patterns checked with Python's repr and Decimal (round trip, shortest,
# nearest, shape)
if have_cc:
    CC = next(c for c in ("cc", "gcc", "clang") if shutil.which(c))
    d = os.path.join(tmp, "fmtfuzz")
    os.makedirs(d, exist_ok=True)
    exe = os.path.join(d, "fmtfuzz")
    r = run([CC, "-O2", "-std=c11", "-DFASCON2_HOSTED_MMIO", "-I", os.path.join(ROOT, "runtime"), os.path.join(ROOT, "tests", "float", "fmtfuzz.c"), os.path.join(ROOT, "bsp", "host", "fascon2_plat_host.c"), "-o", exe])
    ok, detail = r.returncode == 0, r.stderr
    if ok:
        r = run([exe], timeout=120)
        with open(os.path.join(d, "out.txt"), "w") as fh:
            fh.write(r.stdout)
        c = run([sys.executable, "-I", os.path.join(ROOT, "tests", "float", "fmtcheck.py"), os.path.join(d, "out.txt")], timeout=300)
        ok, detail = r.returncode == 0 and c.returncode == 0, c.stdout
    report(ok, "float/fmtfuzz.c (fascon_put_f64 / _f32: shortest round-trip decimals, ties to even, Rust {:?} shape)", detail[-600:])

# ランダムなプログラム（要素の形・集計・書き込みの道筋がばらばら）を --columns on / off で走らせて比べる
# random programs (random element layouts, reductions and write paths) run with --columns on / off and compared
if have_cc and FUZZ > 0:
    bad = []
    for seed in range(1, FUZZ + 1):
        d = os.path.join(tmp, "fuzz-%d" % seed)
        os.makedirs(d, exist_ok=True)
        p = os.path.join(d, "p.fsc")
        run([sys.executable, "-I", os.path.join(ROOT, "tests", "cols", "colfuzz.py"), str(seed * 7919 + 13), p])
        res = []
        for mode in ("on", "mirrored", "off"):
            r = run([FASCON, "run", p, "--engine", "1", "--out-dir", os.path.join(d, mode), "--columns", mode], timeout=300)
            res.append((r.returncode, r.stdout, r.stderr))
        if res[0] != res[1] or res[0] != res[2] or res[0][0] not in (0, 70):
            bad.append(seed)
    report(not bad, "cols/colfuzz.py (%d random programs, --columns on == mirrored == off)" % FUZZ, "seeds %s differ (see %s)" % (bad, tmp))
    # 完全列化のモード: 完全列化を壊す使い方を外したプログラムを on / on + --nontemporal on / mirrored / off で比べる
    # the True-SoA mode: programs without the uses that rule True SoA out, compared across on / on + --nontemporal on /
    # mirrored / off
    bad = []
    for seed in range(1, FUZZ + 1):
        d = os.path.join(tmp, "tsfuzz-%d" % seed)
        os.makedirs(d, exist_ok=True)
        p = os.path.join(d, "p.fsc")
        run([sys.executable, "-I", os.path.join(ROOT, "tests", "cols", "colfuzz.py"), str(seed * 7919 + 13), p, "--tsoa"])
        res = []
        for k, mode in enumerate((["--columns", "on"], ["--columns", "on", "--nontemporal", "on"], ["--columns", "mirrored"], ["--columns", "off"])):
            r = run([FASCON, "run", p, "--engine", "1", "--out-dir", os.path.join(d, str(k))] + mode, timeout=300)
            res.append((r.returncode, r.stdout, r.stderr))
        if any(x != res[0] for x in res) or res[0][0] not in (0, 70):
            bad.append(seed)
    report(not bad, "cols/colfuzz.py --tsoa (%d random programs, --columns on == on + --nontemporal on == mirrored == off)" % FUZZ, "seeds %s differ (see %s)" % (bad, tmp))
    # 浮動小数点のモード: NaN・-0.0・無限大を含む f32 / f64 の総和と最小 / 最大を、#[fast_math] あり・なしの 2 通りで書いた
    # プログラムを on / on + --nontemporal on / mirrored / off で比べ、同じ実行の中でも 2 通りの結果が同じこと
    # the float mode: f32 / f64 sums and min / max over values with NaN, -0.0 and infinities, each written with and without
    # #[fast_math]; on / on + --nontemporal on / mirrored / off must agree, and so must the two forms within one run
    bad = []
    for seed in range(1, FUZZ + 1):
        d = os.path.join(tmp, "flfuzz-%d" % seed)
        os.makedirs(d, exist_ok=True)
        p = os.path.join(d, "p.fsc")
        run([sys.executable, "-I", os.path.join(ROOT, "tests", "cols", "colfuzz.py"), str(seed * 7919 + 13), p, "--float"])
        nred = len(re.findall(r"^fn r\d+f\(", open(p, encoding="utf-8").read(), re.M))
        res = []
        for k, mode in enumerate((["--columns", "on"], ["--columns", "on", "--nontemporal", "on"], ["--columns", "mirrored"], ["--columns", "off"])):
            r = run([FASCON, "run", p, "--engine", "1", "--out-dir", os.path.join(d, str(k))] + mode, timeout=300)
            res.append((r.returncode, r.stdout, r.stderr))
        pairs_ok = True
        lines = res[0][1].split("\n")
        i = 0
        while i < len(lines) and lines[i] != "":
            blk = lines[i + 1 : i + 1 + 2 * nred]
            if len(blk) < 2 * nred or any(blk[2 * j] != blk[2 * j + 1] for j in range(nred)):
                pairs_ok = False
                break
            i += 2 * nred + 2
        if any(x != res[0] for x in res) or res[0][0] != 0 or not pairs_ok:
            bad.append(seed)
    report(not bad, "cols/colfuzz.py --float (%d random programs: NaN / -0.0 / inf, #[fast_math] == written order, on == on + nontemporal == mirrored == off)" % FUZZ, "seeds %s differ (see %s)" % (bad, tmp))
    # 条件付き一括更新のモード: u32 / u64 / i32 / i64 / f32 / f64 の列への `if 条件 { += / = }` を確保・解放と混ぜ、生成 C が
    # 実際に f20_col_masked_* を使うことも確かめる
    # the masked RMW mode: `if cond { += / = }` on u32 / u64 / i32 / i64 / f32 / f64 columns mixed with allocs and frees;
    # the generated C must actually use f20_col_masked_*
    bad = []
    unused = []
    for seed in range(1, FUZZ + 1):
        d = os.path.join(tmp, "rmwfuzz-%d" % seed)
        os.makedirs(d, exist_ok=True)
        p = os.path.join(d, "p.fsc")
        run([sys.executable, "-I", os.path.join(ROOT, "tests", "cols", "colfuzz.py"), str(seed * 7919 + 13), p, "--rmw"])
        res = []
        for k, mode in enumerate((["--columns", "on"], ["--columns", "on", "--nontemporal", "on"], ["--columns", "mirrored"], ["--columns", "off"])):
            r = run([FASCON, "run", p, "--engine", "1", "--out-dir", os.path.join(d, str(k))] + mode, timeout=300)
            res.append((r.returncode, r.stdout, r.stderr))
        g = os.path.join(d, "0", "p.fascon.c")
        if not (os.path.isfile(g) and "f20_col_masked_" in open(g, encoding="utf-8").read()):
            unused.append(seed)
        if any(x != res[0] for x in res) or res[0][0] != 0:
            bad.append(seed)
    report(not bad and not unused, "cols/colfuzz.py --rmw (%d random programs: masked += / = on six column types, on == on + nontemporal == mirrored == off)" % FUZZ, "seeds %s differ, %s without kernels (see %s)" % (bad, unused, tmp))

# 辞書: 監査（出しうるエラー番号がすべて載っている・日英がそろう・拡張の辞書が同じ文を持つ）と、すべての項目と別名が
# ───── 32 ビットのターゲット（ILP32: --target i686 / armv7 / armv7m / armv6m / riscv32）と、密 / 疎のハイブリッドの
#       条件付き一括更新 / 32-bit targets (ILP32: --target i686 / armv7 / armv7m / armv6m / riscv32) and the dense / sparse
#       hybrid of masked column RMW ─────
# - tests/cols/rmw_hybrid.c: 12 本の走査関数を、0 / 全部 1 / 1〜5 ビット / 半語だけ / 密度ごとの語と、疎の語・密の語・全部 1 の
#   語・下と上の半語に置いたあふれで、スカラの更新と比べる。x86-64（SSE2・AVX2・AVX-512、F20_RMW_SPARSE=0、ASan / UBSan）、
#   i686（SSE2 と SIMD なしの SWAR）、ARMv7（NEON あり / なし、qemu-arm）、C ライブラリなしの Cortex-M0 / M3 と RV32I / IMAC
#   （bsp/portable-stub の Linux のユーザー空間の形、qemu-arm / qemu-riscv32）。道具がないものは飛ばす（数えない）
# - tests/ok の各プログラムを --target i686（cc -m32）と --target armv7（clang + qemu-arm）で走らせ、64 ビットと同じ
#   *.expected になること（generic-os / hpc のプログラムは F2107、容量 2^21 の tsoa_float_nt は F2105 になるのが正しい）
# - 中核のプログラムを Cortex-M0（armv6m）・Cortex-M3（armv7m）・RV32I / IMAC（riscv32）でも C ライブラリなしで走らせる
# - 遅延フォールト（ラッチ）のハーネスと列のテストと、あふれの panic を 32 ビットで
# - --target の 32 ビットの生成 C = --ptr-bits 32 の生成 C + 印の 2 行。64 ビットの生成 C に印はない
# - fascon stack が 32 ビットの ABI でフレームを測ること（オブジェクトが ELF32）、regions のターゲットの行と道の内訳
# - tests/cols/rmw_hybrid.c: the 12 kernels against a scalar update on zero / all-one / 1-5-bit / half-only / density words
#   with overflow placed in sparse, dense and all-one words and in the low and high halves; x86-64 (SSE2, AVX2, AVX-512,
#   F20_RMW_SPARSE=0, ASan / UBSan), i686 (SSE2 and SIMD-less SWAR), ARMv7 (with / without NEON, qemu-arm), and Cortex-M0 /
#   M3 and RV32I / IMAC without a C library (the Linux user-space form of bsp/portable-stub, qemu-arm / qemu-riscv32).
#   Configurations whose tools are missing are skipped (not counted)
# - every tests/ok program run with --target i686 (cc -m32) and --target armv7 (clang + qemu-arm) prints the same
#   *.expected as on 64 bits (generic-os / hpc programs correctly give F2107, tsoa_float_nt with a capacity of 2^21 F2105)
# - core programs also run on Cortex-M0 (armv6m), Cortex-M3 (armv7m) and RV32I / IMAC (riscv32) without a C library
# - the deferred-fault (latch) harness, the column test and the overflow panic on 32 bits
# - the 32-bit C of --target = the C of --ptr-bits 32 plus two marker lines; 64-bit C has no marker
# - fascon stack measures frames with the 32-bit ABI (the object is ELF32); the target line and path breakdown of regions


def works(cmd, src="int main(void){return 0;}\n", run_it=False, runner=None):
    d = tempfile.mkdtemp(prefix="probe-", dir=tmp)
    c = os.path.join(d, "p.c")
    with open(c, "w") as fh:
        fh.write(src)
    exe = os.path.join(d, "p")
    r = run(cmd + [c, "-o", exe])
    if r.returncode != 0:
        return False
    if run_it:
        r = run((runner or []) + [exe], timeout=60)
        return r.returncode == 0
    return True


CC64 =next((c for c in ("cc", "gcc", "clang") if shutil.which(c)), None)
GCC32 = next((c for c in ("gcc", "cc") if shutil.which(c) and works([c, "-m32"], run_it=True)), None)
CLANG = shutil.which("clang")
QEMU_ARM = shutil.which("qemu-arm") or shutil.which("qemu-arm-static")
QEMU_RV32 = shutil.which("qemu-riscv32") or shutil.which("qemu-riscv32-static")
ARM_LINUX = [CLANG, "--target=arm-linux-gnueabihf", "-march=armv7-a", "-mfloat-abi=hard", "-static"] + (["-fuse-ld=lld"] if shutil.which("ld.lld") else []) if CLANG else None
if ARM_LINUX and not (QEMU_ARM and works(ARM_LINUX + ["-mfpu=neon"], run_it=True, runner=[QEMU_ARM])):
    ARM_LINUX = None
ARM_EABI = shutil.which("arm-none-eabi-gcc")
RV_ELF = shutil.which("riscv32-unknown-elf-gcc") or shutil.which("riscv64-unknown-elf-gcc")
STUB = os.path.join(ROOT, "bsp", "portable-stub")
FREE = ["-O2", "-std=gnu11", "-ffreestanding", "-fno-builtin", "-nostdlib", "-static", "-Wall", "-Wextra", "-Werror", "-DFASCON2_FREESTANDING", "-DFASCON2_HEAP_SIZE=64", "-DFASCON2_FRAME_SIZE=64", "-DFASCON_STUB_LINUX_USER"]
# C ライブラリなしの 32 ビット: (名前, C コンパイラとフラグ, 足すソース, 実行の前置き) / 32-bit without a C library:
# (name, compiler and flags, extra sources, runner)
BARE = []
if ARM_EABI and QEMU_ARM:
    BARE += [("armv6m", [ARM_EABI, "-mcpu=cortex-m0", "-mthumb"], [os.path.join(STUB, "stub_divmod_arm.S")], [QEMU_ARM]), ("armv7m", [ARM_EABI, "-mcpu=cortex-m3", "-mthumb"], [os.path.join(STUB, "stub_divmod_arm.S")], [QEMU_ARM])]
if RV_ELF and QEMU_RV32:
    BARE += [("riscv32", [RV_ELF, "-march=rv32imac", "-mabi=ilp32"], [], [QEMU_RV32]), ("riscv32-rv32i", [RV_ELF, "-march=rv32i", "-mabi=ilp32"], [], [QEMU_RV32])]

# ── 走査関数の単体テスト / the kernel unit test ──
hyb = os.path.join(ROOT, "tests", "cols", "rmw_hybrid.c")
d = os.path.join(tmp, "rmw-hybrid")
os.makedirs(d, exist_ok=True)
cfgs = []
X86_HOST = platform.machine().lower() in ("x86_64", "amd64")
if CC64:
    host = "x86-64" if X86_HOST else platform.machine()
    cfgs += [(host + " " + os.path.basename(CC64), [CC64], None), (host + " F20_RMW_SPARSE=0", [CC64, "-DF20_RMW_SPARSE=0"], None)]
    if X86_HOST:
        cfgs.append(("x86-64 AVX2", [CC64, "-mavx2"], None))
    native = "-march=native" if X86_HOST else "-mcpu=native"
    if works([CC64, native], run_it=True):
        cfgs.append((host + " " + native, [CC64, native], None))
    if works([CC64, "-fsanitize=address,undefined"], run_it=True):
        cfgs.append((host + " ASan / UBSan", [CC64, "-O1", "-g", "-fsanitize=address,undefined", "-fno-sanitize-recover=all"], None))
if GCC32:
    cfgs += [("i686 SSE2", [GCC32, "-m32", "-msse2", "-mfpmath=sse"], None), ("i686 without SSE (SWAR)", [GCC32, "-m32", "-march=i686", "-mno-sse"], None)]
if ARM_LINUX:
    cfgs += [("armv7 NEON (qemu-arm)", ARM_LINUX + ["-mfpu=neon"], [QEMU_ARM]), ("armv7 without NEON (SWAR, qemu-arm)", ARM_LINUX + ["-mfpu=vfpv3-d16"], [QEMU_ARM])]
for name, cmd, runner in cfgs:
    exe = os.path.join(d, re.sub(r"[^A-Za-z0-9]+", "_", name))
    r = run(cmd + ["-O2", "-std=gnu11", "-Wall", "-Wextra", "-Werror", "-I", os.path.join(ROOT, "runtime"), hyb, "-o", exe])
    if r.returncode == 0:
        r = run((runner or []) + [exe], timeout=900)
    report(r.returncode == 0 and r.stdout.startswith("ok"), "cols/rmw_hybrid.c (%s: dense / sparse / half-word paths against a scalar model)" % name, (r.stdout + r.stderr)[-500:])
for name, cmd, extra, runner in BARE:
    exe = os.path.join(d, "bare-" + name)
    r = run(cmd + FREE + ["-I", os.path.join(ROOT, "runtime"), hyb, os.path.join(STUB, "fascon2_plat_stub.c")] + extra + ["-lgcc", "-e", "_start", "-o", exe])
    if r.returncode == 0:
        r = run(runner + [exe], timeout=1800)
    report(r.returncode == 0 and r.stdout.startswith("ok"), "cols/rmw_hybrid.c (%s without a C library: SWAR paths)" % name, (r.stdout + r.stderr)[-500:])
if not GCC32:
    skip("32-bit i686 tests", "cc -m32 does not work here (Debian / Ubuntu: gcc-multilib)")
if not ARM_LINUX:
    skip("armv7 tests", "clang --target=arm-linux-gnueabihf + qemu-arm are needed (Debian / Ubuntu: qemu-user, libc6-dev-armhf-cross)")
if not BARE:
    skip("Cortex-M / RV32 tests", "arm-none-eabi-gcc / riscv64-unknown-elf-gcc with qemu-arm / qemu-riscv32 are needed")

# ── tests/ok を 32 ビットで / tests/ok on 32 bits ──
BY_DESIGN = {"tsoa_float_nt.fsc": "F2105"}
for cpu, ok_tool in (("i686", GCC32), ("armv7", ARM_LINUX)):
    if not ok_tool:
        continue
    bad, by_design = [], []
    for f in sorted(os.listdir(os.path.join(ROOT, "tests", "ok"))):
        if not f.endswith(".fsc"):
            continue
        path = os.path.join(ROOT, "tests", "ok", f)
        head = first_line(path)
        if "fascon-test: qemu-only" in head or "fascon-abi:" in head:
            continue
        text = open(path, encoding="utf-8").read()
        r = run([FASCON, "run", path, "--engine", "1", "--target", cpu, "--out-dir", os.path.join(tmp, "ilp32-%s-%s" % (cpu, f))], timeout=600)
        expected = open(path[:-4] + ".expected", encoding="utf-8").read()
        genos = re.search(r"//\s*fascon-target:\s*(generic-os|hpc)", "\n".join(text.split("\n")[:20])) is not None or "fascon-topology:" in text[:2000]
        want_err = "F2107" if genos else BY_DESIGN.get(f)
        if want_err:
            if r.returncode == 0 or ("error[%s]" % want_err) not in r.stderr:
                bad.append("%s (expected %s)" % (f, want_err))
            else:
                by_design.append(f)
            continue
        if r.returncode != 0 or r.stdout != expected:
            bad.append("%s rc=%d %s" % (f, r.returncode, (r.stderr or r.stdout)[-200:]))
    report(not bad, "tests/ok on --target %s (32-bit: same output as 64-bit; %d by design: generic-os / hpc F2107, capacity 2^21 F2105)" % (cpu, len(by_design)), "; ".join(bad))

# 乱数の種: 同じ種なら同じ並び（i686 でも同じビット）、別の種なら別の並び / the seed: the same seed gives the same sequence (the
# same bits on i686), another seed another sequence
if have_cc:
    seed_src = os.path.join(ROOT, "tests", "qpu", "seed.fsc")
    def seeded(seed, tag, extra=()):
        env = dict(os.environ)
        env["FASCON_QPU_SEED"] = seed
        return run([FASCON, "run", seed_src, "--out-dir", os.path.join(tmp, "qpu-seed-" + tag), "--lang", "en"] + list(extra), env=env)
    a1, a2, b1 = seeded("0x5eed", "a1"), seeded("0x5eed", "a2"), seeded("42", "b1")
    lines = a1.stdout.split("\n")
    bell_ok = len(lines) > 2 and all(p in ("00", "11") for p in lines[2].split()[1:]) and len(lines[2].split()) == 25
    ok = a1.returncode == 0 and a1.stdout == a2.stdout and a1.stdout != b1.stdout and bell_ok
    detail = a1.stderr[-300:] + a1.stdout[-300:]
    cpus = []
    for cpu, tool in (("i686", GCC32), ("armv7", ARM_LINUX)):
        if ok and tool:
            rr = seeded("0x5eed", cpu, ["--target", cpu, "--engine", "1"])
            cpus.append(cpu)
            if rr.returncode != 0 or rr.stdout != a1.stdout:
                ok = False
                detail = cpu + ": " + rr.stderr[-300:] + rr.stdout[-300:]
    report(ok, "qpu/seed.fsc (FASCON_QPU_SEED fixes the measurement sequence%s; another seed changes it; Bell pairs agree)" % ((", the same bits on " + " and ".join(cpus)) if cpus else ""), detail)

# 中核のプログラムを C ライブラリなしで。参照プラットフォーム層（bsp/portable-stub）が真似ない機能（割り込みの配送・
# プリエンプション・デバイスの窓・GPU・複数のコアとスレッド局所記憶・I/O ポート）を使うものは除く。GC・ライブラリ・
# ユニバーサル OS の構文のプログラムは、CPU に命令のないアトミック（Cortex-M0 と RV32I のすべて、64 ビット）を
# ランタイムの弱い libatomic の入口で通す
# core programs without a C library, leaving out those that use what the reference platform layer (bsp/portable-stub)
# does not imitate (interrupt delivery, preemption, device windows, GPUs, several cores and thread-local storage, I/O
# ports). The GC, library and universal-OS programs pass the atomics the CPU has no instruction for (everything on
# Cortex-M0 and RV32I, 64 bits elsewhere) through the weak libatomic entry points of the runtime
CORE = ["basic.fsc", "arith_nostop.fsc", "bump.fsc", "own.fsc", "frame.fsc", "infer.fsc", "match_place.fsc", "nested_arrays.fsc", "tsoa_life.fsc", "tsoa_rmw.fsc", "tsoa_fallback.fsc", "wire_views.fsc", "float_basic.fsc",
        "align.fsc", "callbacks.fsc", "dma_lend.fsc", "noat_order.fsc", "own_alloc.fsc", "own_fields.fsc", "tsoa_float.fsc", "tsoa_nt.fsc",
        "gc_auto_promote.fsc", "gc_basic.fsc", "gc_local_own_roots.fsc", "gc_own_promote.fsc", "gc_own_refresh.fsc", "gc_refresh.fsc", "gc_temp_roots.fsc",
        "lib_fs.fsc", "lib_hal.fsc", "lib_misc.fsc", "lib_net.fsc", "lib_sync.fsc", "lib_time_sched.fsc",
        "crypto_api.fsc", "crypto_hybrid.fsc", "crypto_kat.fsc"]


def bare_one(job):
    name, cmd, extra, runner, f = job
    cpu = name.split("-")[0]
    path = os.path.join(ROOT, "tests", "ok", f)
    out = os.path.join(tmp, "bare-%s-%s" % (name, f))
    r = run([FASCON, "build", path, "--engine", "1", "--target", cpu, "--out-dir", out, "--lang", "en"])
    c = os.path.join(out, f[:-4] + ".fascon.c")
    if r.returncode != 0 or not os.path.isfile(c):
        return "%s (build: %s)" % (f, r.stderr[-200:])
    exe = os.path.join(out, f[:-4] + ".elf")
    # 使わない変数・引数・定数の注意は生成 C の側のもの（その C は 1 文字も変えない）なので外し、-Werror はランタイムに効かせる
    # warnings about unused variables, parameters and constants come from the generated C (which must not change by a
    # single character), so they are turned off and -Werror guards the runtime
    r = run(cmd + FREE + ["-Wno-unused", "-I", out, c, os.path.join(STUB, "fascon2_plat_stub.c")] + extra + ["-lgcc", "-e", "_start", "-o", exe])
    if r.returncode != 0:
        return "%s (cc: %s)" % (f, r.stderr[-300:])
    r = run(runner + [exe], timeout=600)
    if r.returncode != 0 or r.stdout != open(path[:-4] + ".expected", encoding="utf-8").read():
        return "%s rc=%d %s" % (f, r.returncode, (r.stdout + r.stderr)[-200:])
    return None


if BARE:
    import concurrent.futures
    with concurrent.futures.ThreadPoolExecutor(max_workers=max(2, os.cpu_count() or 2)) as ex:
        for name, cmd, extra, runner in BARE:
            bad = [b for b in ex.map(bare_one, [(name, cmd, extra, runner, f) for f in CORE]) if b]
            report(not bad, "tests/ok core programs on %s without a C library (%d programs, bsp/portable-stub -DFASCON_STUB_LINUX_USER, same output as 64-bit)" % (name, len(CORE)), "; ".join(bad))

# 遅延フォールト（ラッチ）・32 ビット Id のハーネスを 32 ビットで / the deferred-fault (latch) and 32-bit Id harness on 32 bits
for cpu, cmd, runner in (("i686", [GCC32, "-m32", "-msse2", "-mfpmath=sse"] if GCC32 else None, None), ("armv7", ARM_LINUX + ["-mfpu=neon"] if ARM_LINUX else None, [QEMU_ARM])):
    if not cmd:
        continue
    for mode in ("on", "mirrored", "off"):
        src = os.path.join(ROOT, "tests", "latch", "latch.fsc")
        out = os.path.join(tmp, "latch32-%s-%s" % (cpu, mode))
        r = run([FASCON, "build", src, "--out-dir", out, "--columns", mode, "--target", cpu])
        ok = r.returncode == 0
        if ok:
            exe = os.path.join(out, "harness")
            r = run(cmd + ["-O2", "-std=c11", "-I" + out, os.path.join(ROOT, "tests", "latch", "harness.c"), "-o", exe])
            ok = r.returncode == 0
            if ok:
                r = run((runner or []) + [exe], timeout=300)
                ok = r.returncode == 0 and " 0 failures" in r.stdout
        report(ok, "latch/latch.fsc on --target %s (C harness: stale Ids, sentinel diversion, latch and commit points; --columns %s)" % (cpu, mode), r.stderr[-400:] + r.stdout[-400:])

if GCC32:
    # 列の走査と写しの列（on / mirrored / off）を 32 ビットで / column scans and mirrors (on / mirrored / off) on 32 bits
    expected = open(os.path.join(ROOT, "tests", "cols", "cols.expected"), encoding="utf-8").read()
    bad = []
    for mode in ("on", "mirrored", "off"):
        r = run([FASCON, "run", os.path.join(ROOT, "tests", "cols", "cols.fsc"), "--target", "i686", "--columns", mode, "--out-dir", os.path.join(tmp, "cols32-" + mode)], timeout=300)
        if r.returncode != 0 or r.stdout != expected:
            bad.append("%s: rc=%d %s" % (mode, r.returncode, r.stderr[-200:]))
    report(not bad, "cols/cols.fsc on --target i686 (--columns on / mirrored / off print cols.expected)", "; ".join(bad))
    # あふれる条件付きの加算: 32 ビットでも on と off で同じ場所・同じ出力の panic / an overflowing masked add panics at the
    # same place with the same output on 32 bits too, for on and off
    src = os.path.join(ROOT, "tests", "cols", "rmw_overflow.fsc")
    res = {}
    for cm in ("on", "off"):
        r = run([FASCON, "run", src, "--target", "i686", "--out-dir", os.path.join(tmp, "rmw-ov32-" + cm), "--columns", cm], timeout=300)
        res[cm] = (r.returncode, r.stdout, r.stderr)
    r64 = run([FASCON, "run", src, "--out-dir", os.path.join(tmp, "rmw-ov64"), "--columns", "on"], timeout=300)
    ok = res["on"] == res["off"] and res["on"][0] == 70 and "add overflow" in res["on"][2] and res["on"][1] == r64.stdout
    report(ok, "cols/rmw_overflow.fsc on --target i686 (the overflowing masked add panics at the same slot, rc 70, the same output as 64-bit)", "on=%r off=%r" % (res["on"][:2], res["off"][:2]))

# 生成 C: --target の 32 ビット = --ptr-bits 32 + 印の 2 行、64 ビットに印はない / generated C: 32-bit --target = --ptr-bits 32
# plus two marker lines; 64-bit C has no marker
bad = []
for f in ("basic.fsc", "tsoa_rmw.fsc", "tsoa_life.fsc", "own.fsc", "critical.fsc"):
    path = os.path.join(ROOT, "tests", "ok", f)
    outs = {}
    for tag, extra in (("t32", ["--target", "armv7m"]), ("p32", ["--ptr-bits", "32"]), ("d64", [])):
        o = os.path.join(tmp, "cshape-%s-%s" % (tag, f))
        r = run([FASCON, "build", path, "--engine", "1", "--out-dir", o, "--lang", "en"] + extra)
        p = os.path.join(o, f[:-4] + ".fascon.c")
        outs[tag] = open(p, encoding="utf-8").read() if r.returncode == 0 and os.path.isfile(p) else None
    if None in outs.values():
        bad.append(f + " (build)")
        continue
    t32 = [l for l in outs["t32"].split("\n") if not l.startswith("#define FASCON2_ILP32 ") and not l.startswith("#define FASCON2_CPU32_")]
    if t32 != outs["p32"].split("\n") or outs["t32"].count("#define FASCON2_ILP32 1") != 1 or "#define FASCON2_CPU32_ARMV7M 1" not in outs["t32"]:
        bad.append(f + " (32-bit C is not --ptr-bits 32 plus the two markers)")
    if "FASCON2_ILP32" in outs["d64"] or "FASCON2_CPU32" in outs["d64"]:
        bad.append(f + " (64-bit C has a 32-bit marker)")
report(not bad, "--target armv7m C = --ptr-bits 32 C + FASCON2_ILP32 / FASCON2_CPU32_ARMV7M; 64-bit C unchanged", "; ".join(bad))

# regions: ターゲットの行と、条件付き一括更新の道の内訳 / regions: the target line and the paths of masked column RMW
src = os.path.join(ROOT, "tests", "ok", "tsoa_rmw.fsc")
r64 = run([FASCON, "regions", src, "--lang", "en"])
r32 = run([FASCON, "regions", src, "--lang", "en", "--target", "i686"])
ok = "target: 64-bit (LP64 / LLP64" in r64.stdout and "target: 32-bit ILP32 (i686" in r32.stdout and "per word: 0 → skipped (ts_hits neither loaded nor stored) / all ones → unmasked vector / 1-3 bits → sparse" in r64.stdout
ok = ok and "1+ bits → predicated vector (float adds take no sparse path)" in r64.stdout and "per 32-slot half with uint32_t masks" in r32.stdout and "per 32-slot half" not in r64.stdout
ok = ok and "filtered RMW breakdown: 7 loop(s) (6 with the sparse path: integer adds and assignments; 1 dense only: float adds)" in r64.stdout
ok = ok and "(always vector with AVX-512)" in r64.stdout and "AVX-512" not in r32.stdout
report(ok, "fascon regions (target bit width, filtered RMW paths: mask skip / vector / sparse, 32-bit halves)", r64.stdout[-600:] + r32.stdout[-300:])

# fascon stack: 64 ビットと 32 ビットの ABI / fascon stack: the 64-bit and 32-bit ABIs
stack_src = os.path.join(ROOT, "tests", "ok", "basic.fsc")
STACKS = [("x86-64" if X86_HOST else platform.machine(), [], shutil.which("gcc"), "ELF64")]
if GCC32:
    STACKS.append(("i686", ["--target", "i686"], GCC32, "ELF32"))
if ARM_EABI:
    STACKS.append(("armv7m", ["--target", "armv7m"], ARM_EABI, "ELF32"))
if RV_ELF:
    STACKS.append(("riscv32", ["--target", "riscv32"], RV_ELF, "ELF32"))
for name, extra, tool, cls in STACKS:
    if not tool:
        continue
    out = os.path.join(tmp, "stack-" + name)
    r = run([FASCON, "stack", stack_src, "--out-dir", out, "--lang", "en", "--limit", "65536"] + extra, timeout=300)
    obj = os.path.join(out, "fascon_stack.o")
    rr = run(["readelf", "-h", obj]) if shutil.which("readelf") and os.path.isfile(obj) else None
    abi_ok = ("ABI: 32-bit ILP32, 4-byte pointers (%s: " % name) in r.stdout if cls == "ELF32" else "ABI: 64-bit (LP64" in r.stdout
    ok = r.returncode == 0 and "OK: proven to fit the limit" in r.stdout and abi_ok and (rr is None or ("Class:                             " + cls) in rr.stdout)
    report(ok, "fascon stack on %s (frames measured with the %s ABI, %s object)" % (name, "32-bit" if cls == "ELF32" else "64-bit", cls), (r.stdout + r.stderr)[-600:])

# ───── 暗号（crypto::） / cryptography (crypto::) ─────
# - fascon stack: main のないライブラリ（lib/crypto/ml_kem.fsc）は、すべての関数を入口として最大のスタックを証明する。
#   ML-KEM の全入口が Cortex-M3（armv7m）の 16 KiB に収まること
# - #[secret] の自動消去: tests/crypto/wipe.fsc を探り（wipe.probe.c）とつなぎ、gcc / clang の -O2 と ASan + UBSan で、
#   戻った関数（利用者の関数と crypto:: のライブラリ）のスタックに鍵のバイトが残らず、消さない公開のバイト列（対照）は
#   見つかること。生成 C から消去を外すと鍵のバイトが見つかること（探りの感度）
# - AArch64（64 ビット）: 暗号のテストを C ライブラリなしの bsp/portable-stub（Linux のユーザー空間）と qemu-aarch64 で
# - プロファイル: 暗号のテストを PC の上で --target rtos / generic-os / hpc でも
# - crypto::ffi_bridge: tests/crypto/ffi.fsc を bsp/ffi の mbedTLS / BearSSL の実装とつなぎ、Fascon の実装と同じ結果
#   （ライブラリがなければ飛ばす）
# - fascon stack: a library without main (lib/crypto/ml_kem.fsc) is proven with every function as an entry point; every
#   ML-KEM entry fits 16 KiB on Cortex-M3 (armv7m)
# - the automatic wiping of #[secret]: tests/crypto/wipe.fsc linked with its probe (wipe.probe.c) under gcc / clang -O2 and
#   ASan + UBSan leaves no key bytes on the stack of returned functions (a user function and the crypto:: library) while
#   the public bytes that are not wiped (the control) are found; removing the wiping from the generated C makes the key
#   bytes show up (the sensitivity of the probe)
# - AArch64 (64-bit): the crypto tests without a C library on bsp/portable-stub (Linux user space) and qemu-aarch64
# - profiles: the crypto tests on the PC with --target rtos / generic-os / hpc too
# - crypto::ffi_bridge: tests/crypto/ffi.fsc linked with the mbedTLS / BearSSL implementations in bsp/ffi gives the same
#   results as the Fascon implementations (skipped without the libraries)
CRYPTO_TESTS = ["crypto_api.fsc", "crypto_hybrid.fsc", "crypto_kat.fsc"]
if ARM_EABI:
    out = os.path.join(tmp, "stack-ml_kem")
    r = run([FASCON, "stack", os.path.join(ROOT, "lib", "crypto", "ml_kem.fsc"), "--target", "armv7m", "--limit", "16384", "--out-dir", out, "--lang", "en"], timeout=600)
    ok = r.returncode == 0 and "OK: proven to fit the limit" in r.stdout and "the deepest entry point of the library (no main)" in r.stdout and "(armv7m: arm-none-eabi-gcc" in r.stdout
    report(ok, "fascon stack lib/crypto/ml_kem.fsc --target armv7m --limit 16384 (a library without main: every entry point fits 16 KiB)", (r.stdout + r.stderr)[-800:])
else:
    skip("fascon stack lib/crypto/ml_kem.fsc --target armv7m", "arm-none-eabi-gcc is needed")

HOST_PLAT = os.path.join(ROOT, "bsp", "host", "fascon2_plat_host.c")
if sys.platform.startswith("linux") and CC64:
    wsrc = os.path.join(ROOT, "tests", "crypto", "wipe.fsc")
    wout = os.path.join(tmp, "crypto-wipe")
    r = run([FASCON, "build", wsrc, "--out-dir", wout, "--lang", "en"])
    wc = os.path.join(wout, "wipe.fascon.c")
    probe = os.path.join(ROOT, "tests", "crypto", "wipe.probe.c")
    want = "public bytes found on the stack (the control)\n1\nsecret key bytes found on the stack\n0\n0\n"
    asan_env = dict(os.environ, ASAN_OPTIONS="detect_stack_use_after_return=0")
    cfgs = []
    for cc in ("gcc", "clang"):
        if shutil.which(cc):
            cfgs.append((cc + " -O2", [cc, "-O2"]))
            san = [cc, "-O1", "-g", "-fsanitize=address,undefined", "-fno-sanitize-recover=all"]
            if works(san, run_it=True):
                cfgs.append((cc + " -O1 ASan + UBSan", san))
    bad, done = [], []
    for name, cmd in cfgs:
        exe = os.path.join(wout, re.sub(r"[^A-Za-z0-9]+", "_", name))
        rr = run(cmd + ["-std=c11", "-DFASCON2_HOSTED_MMIO", "-DFASCON2_CRYPTO", "-I", wout, wc, HOST_PLAT, probe, "-o", exe]) if r.returncode == 0 else r
        if rr.returncode == 0:
            rr = run([exe], env=asan_env, timeout=300)
        if rr.returncode != 0 or rr.stdout != want:
            bad.append("%s: rc=%d %r" % (name, rr.returncode, (rr.stdout + rr.stderr)[-300:]))
        else:
            done.append(name)
    report(not bad and bool(done), "#[secret] wiping: no key bytes left on the stack after the functions return, the control found (tests/crypto/wipe.fsc + wipe.probe.c; %s)" % ", ".join(done), "; ".join(bad))
    # 探りの感度: 生成 C から消去（変数の 0 埋め・スタックの掃除）を外すと、鍵のバイトが見つかる / the probe's sensitivity:
    # with the wiping (zeroing of variables, stack scrubs) removed from the generated C, the key bytes are found
    if r.returncode == 0:
        text = open(wc, encoding="utf-8").read()
        text = re.sub(r"fascon_stack_scrub_\d+\(\);", ";", text).replace("fascon_secure_zero(", "fascon_no_zero(")
        text = text.replace('#include "fascon2_rt.h"', '#include "fascon2_rt.h"\nstatic inline void fascon_no_zero(void *p, size_t n) { (void)p; (void)n; }\n#undef FASCON_WIPE\n#define FASCON_WIPE(x) ((void)0)', 1)
        mc = os.path.join(wout, "nowipe.c")
        with open(mc, "w", encoding="utf-8") as fh:
            fh.write(text)
        exe = os.path.join(wout, "nowipe")
        rr = run([CC64, "-O2", "-std=c11", "-w", "-DFASCON2_HOSTED_MMIO", "-DFASCON2_CRYPTO", "-I", wout, mc, HOST_PLAT, probe, "-o", exe])
        if rr.returncode == 0:
            rr = run([exe], timeout=300)
        lines = rr.stdout.split("\n")
        found = int(lines[3]) if len(lines) > 3 and lines[3].isdigit() else 0
        report(rr.returncode == 0 and lines[:2] == ["public bytes found on the stack (the control)", "1"] and found > 0, "the probe finds the key bytes once the wiping is removed from the C (%d runs of 4 bytes; the sensitivity of the wiping test)" % found, (rr.stdout + rr.stderr)[-300:])
else:
    skip("#[secret] wiping probe", "Linux and a C compiler are needed")

QEMU_A64 = shutil.which("qemu-aarch64") or shutil.which("qemu-aarch64-static")
if CLANG and shutil.which("ld.lld") and QEMU_A64:
    a64 = [CLANG, "--target=aarch64-linux-gnu", "-fuse-ld=lld"]
    bad = []
    for f in CRYPTO_TESTS:
        path = os.path.join(ROOT, "tests", "ok", f)
        out = os.path.join(tmp, "a64-" + f)
        r = run([FASCON, "build", path, "--engine", "1", "--out-dir", out, "--lang", "en"])
        exe = os.path.join(out, f[:-4] + ".elf")
        if r.returncode == 0:
            r = run(a64 + FREE + ["-Wno-unused", "-I", out, os.path.join(out, f[:-4] + ".fascon.c"), os.path.join(STUB, "fascon2_plat_stub.c"), "-e", "_start", "-o", exe])
        if r.returncode == 0:
            r = run([QEMU_A64, exe], timeout=900)
        if r.returncode != 0 or r.stdout != open(path[:-4] + ".expected", encoding="utf-8").read():
            bad.append("%s rc=%d %s" % (f, r.returncode, (r.stdout + r.stderr)[-200:]))
    report(not bad, "crypto tests on AArch64 without a C library (%s; bsp/portable-stub, qemu-aarch64, same output as x86-64)" % ", ".join(CRYPTO_TESTS), "; ".join(bad))
else:
    skip("crypto tests on AArch64", "clang + ld.lld + qemu-aarch64 are needed")

# プロファイル: 同じ暗号のテストを PC の上で --target rtos / generic-os / hpc でも動かし、既定と同じ出力になること
# (プロファイルが変えるのは周りのランタイムで、結果ではない) / profiles: the same crypto tests run on the PC with
# --target rtos / generic-os / hpc print the same as with the default profile (the profile changes the runtime around
# them, not the results)
if CC64:
    bad, n = [], 0
    for prof in ("rtos", "generic-os", "hpc"):
        for f in CRYPTO_TESTS:
            path = os.path.join(ROOT, "tests", "ok", f)
            r = run([FASCON, "run", path, "--target", prof, "--out-dir", os.path.join(tmp, "prof-%s-%s" % (prof, f[:-4])), "--lang", "en"], timeout=900)
            n += 1
            if r.returncode != 0 or r.stdout != open(path[:-4] + ".expected", encoding="utf-8").read():
                bad.append("%s %s rc=%d %s" % (prof, f, r.returncode, (r.stdout + r.stderr)[-200:]))
    report(not bad, "crypto tests on the PC with --target rtos / generic-os / hpc (%d runs, the same output as the default profile)" % n, "; ".join(bad))
else:
    skip("crypto tests with --target rtos / generic-os / hpc", "a C compiler is needed")

if CC64:
    fsrc = os.path.join(ROOT, "tests", "crypto", "ffi.fsc")
    fout = os.path.join(tmp, "crypto-ffi")
    r = run([FASCON, "build", fsrc, "--out-dir", fout, "--lang", "en"])
    for lib, link in (("mbedtls", "-lmbedcrypto"), ("bearssl", "-lbearssl")):
        shim = os.path.join(ROOT, "bsp", "ffi", "fascon_ffi_%s.c" % lib)
        exe = os.path.join(fout, "ffi-" + lib)
        rr = run([CC64, "-std=c11", "-O2", "-Wall", "-Wextra", "-Werror", "-Wno-unused", "-DFASCON2_HOSTED_MMIO", "-DFASCON2_CRYPTO", "-I", fout, "-I", os.path.join(ROOT, "bsp", "ffi"), os.path.join(fout, "ffi.fascon.c"), HOST_PLAT, shim, link, "-o", exe]) if r.returncode == 0 else r
        if r.returncode == 0 and rr.returncode != 0 and ("No such file" in rr.stderr or "cannot find -l" in rr.stderr or "not found" in rr.stderr):
            skip("crypto::ffi_bridge with %s" % lib, "the %s headers / library are not installed (Debian / Ubuntu: lib%s-dev)" % (lib, lib))
            continue
        if rr.returncode == 0:
            rr = run([exe], timeout=300)
        report(rr.returncode == 0 and rr.stdout == open(os.path.join(ROOT, "tests", "crypto", "ffi.expected"), encoding="utf-8").read(), "crypto::ffi_bridge with %s (SHA-256, AES-256-GCM, ChaCha20-Poly1305, X25519 through #[stable_abi] tables; the same results as crypto::aead / crypto::x25519)" % lib, (rr.stdout + rr.stderr)[-400:])


# ───── Cell 理論・光・量子（spe_arena / photonic_arena / quantum_arena） / Cell theory, photonic and quantum ─────
# Cell 理論（spe_arena）・光（photonic_arena）・量子（quantum_arena）の拡張（2026-12）:
# - 生成 C は実行層の f20_spe_* / f20_accel_* を通して fascon_plat_spe_* の 3 つと fascon_plat_accel_* の 6 つだけを呼び、
#   malloc もスレッドの生成も、量子・光の SDK もアセンブリも書かない。ローカルストアは静的な配列（.bss・128 バイト境界）
# - PC の実装（仮想 SPE の溜まり・動的なセル分割・Fock / コヒーレントのエンジン・自動タイリング）を ASan + UBSan と TSan で、
#   生成 C と PC の実装と <名前>.accel.c を -Wall -Wextra -Werror（gcc / clang、本物とスタブ）で
# - --spe=off / --photonic=off / --quantum=off のスタブ（F2713 / F2723 / F2733、PC のエンジンをリンクしない、
#   #[allow(..._stub)]）、乱数の種（i686・armv7 でも同じビット）、警告 F2724 / F2734 の場所（流れの解析）、F3910、パニック
#   0x0015 / 0x0016、プラグイン（examples/accel_plugin_stub.c を FASCON_*_LIB で読み込む・版違い・無いライブラリ）、
#   regions の節、パッケージのラベル、厳格形（糖衣の展開・明示の返却・bind_spe）、C ライブラリなしの Cortex-M / RV32 のスタブ、
#   公開ヘッダ include/fascon_accel_abi.h と実行層の ABI の一致
# the Cell-theory (spe_arena), photonic (photonic_arena) and quantum (quantum_arena) extensions (December 2026):
# - the generated C calls only the three fascon_plat_spe_* and six fascon_plat_accel_* hooks (through f20_spe_* / f20_accel_*
#   of the runtime) and writes no malloc, no thread creation, no quantum / photonic SDK and no assembly; local stores are
#   static arrays (.bss, 128-byte boundary)
# - the PC implementation (virtual-SPE pool, dynamic cell partitioning, Fock / coherent engine, automatic tiling) under
#   ASan + UBSan and TSan; the generated C, the PC implementation and <name>.accel.c under -Wall -Wextra -Werror (gcc / clang,
#   real and stub)
# - the --spe=off / --photonic=off / --quantum=off stubs (F2713 / F2723 / F2733, the PC engines not linked,
#   #[allow(..._stub)]), the seeds (the same bits on i686 and armv7), where warnings F2724 / F2734 land (flow analysis),
#   F3910, panics 0x0015 / 0x0016, plugins (examples/accel_plugin_stub.c loaded through FASCON_*_LIB, a version mismatch, a
#   missing library), the regions section, the package label, the strict form (sugar expanded, explicit give-backs,
#   bind_spe), the stubs on Cortex-M / RV32 without a C library, and the public header include/fascon_accel_abi.h agreeing
#   with the runtime ABI
ACC_OK = ["spe_cell_quantum", "photonic_cell_mesh", "quantum_cell_tiled", "photonic_hom", "quantum_bell", "quantum_cell_64q"]
ACC_SDK = (r"\bqiskit", r"\bcirq\b", r"\bbraket", r"\bstrawberryfields", r"\bperceval", r"\bpennylane", r"\bcuQuantum", r"\bhost_acc_", r"\bhost_q_", r"\bhost_o_", r"\bmalloc\s*\(", r"\bcalloc\s*\(", r"\brealloc\s*\(", r"\bthrd_create\b", r"\bCreateThread\b")
acc_gen = {}
for stem in ACC_OK:
    o = os.path.join(tmp, "acc-gen-" + stem)
    r = run([FASCON, "build", os.path.join(ROOT, "tests", "ok", stem + ".fsc"), "--out-dir", o, "--lang", "en", "--engine", "1"])
    acc_gen[stem] = (o, open(os.path.join(o, stem + ".fascon.c"), encoding="utf-8").read() if r.returncode == 0 else "")
rt = open(os.path.join(ROOT, "runtime", "fascon2_rt.h"), encoding="utf-8").read()
asec = rt.split("#if defined(FASCON2_SPE) || defined(FASCON2_ACCEL)\n", 1)[1].split("#endif /* FASCON2_SPE || FASCON2_ACCEL */", 1)[0] if "#if defined(FASCON2_SPE) || defined(FASCON2_ACCEL)\n" in rt else ""
ahooks = sorted(set(re.findall(r"\bfascon_plat_(?:accel|spe)_[a-z0-9_]+", c_code_only(asec))))
abanned = [w for w in BANNED_C + ACC_SDK if re.search(w, c_code_only(asec))]
bad = []
for stem, (o, gen) in acc_gen.items():
    if not gen:
        bad.append(stem + ": no C")
        continue
    hit = [w for w in BANNED_C + ACC_SDK if re.search(w, c_code_only(gen))]
    if hit:
        bad.append("%s: %s" % (stem, hit))
    direct = sorted(set(re.findall(r"\bfascon_plat_(?:accel|spe)_[a-z0-9_]+", c_code_only(gen))))
    if direct:
        bad.append("%s calls hooks directly: %s" % (stem, direct))
need = {
    "spe_cell_quantum": ["#define FASCON2_SPE 1", "#define ARENA_spe_LS 262144u", "static FASCON_MAYBE_UNUSED F20_ALIGN128 uint8_t arena_spe_ls[ARENA_spe_SPE_LANES][ARENA_spe_LS];", "_Static_assert(sizeof(fsc_QChunk) <= ARENA_spe_LS", "static F20_SPE_KERNEL void fsc_hadamard_low(fsc_QChunk *F20_RESTRICT c, uint64_t q) {", "F20_SPE_SIMD"],
    "photonic_cell_mesh": ["#define FASCON2_PHOTONIC 1", "static F20AccelArena arena_opt_acc = { F20_OPT_HOOKS, &arena_opt_acc_q, ", "static F20AccelQueue arena_opt_acc_q;", "(uint16_t)FASCON_ACCEL_DOMAIN_PHOTONIC"],
    "quantum_cell_tiled": ["#define FASCON2_QUANTUM 1", "static F20AccelArena arena_qpu_acc = { F20_QTM_HOOKS, &arena_qpu_acc_q, ", "(uint16_t)FASCON_ACCEL_DOMAIN_QUANTUM"],
}
for stem, items in need.items():
    gen = acc_gen[stem][1]
    miss = [x for x in items if x not in gen]
    if miss:
        bad.append("%s missing %s" % (stem, miss))
ok = not bad and not abanned and ahooks == ["fascon_plat_accel_dispatch", "fascon_plat_accel_flush_batch", "fascon_plat_accel_init", "fascon_plat_accel_poll", "fascon_plat_accel_release_range", "fascon_plat_accel_wait", "fascon_plat_spe_dispatch", "fascon_plat_spe_poll", "fascon_plat_spe_wait"]
report(ok, "accel: generated C and runtime use only fascon_plat_spe_* (3) and fascon_plat_accel_* (6), static local stores, no malloc / threads / SDK / asm", "bad: %s, runtime banned: %s, hooks: %s" % (bad, abanned, ahooks))
# 公開ヘッダと実行層の ABI の区画は同じ: どちらを先に取り込んでも -Werror で通る（C と C++） / the public header and the ABI
# block of the runtime agree: either include order passes -Werror (C and C++)
if have_cc:
    bad = []
    for order in (("abi", "rt"), ("rt", "abi")):
        src = "".join('#include "fascon_accel_abi.h"\n' if x == "abi" else "#define FASCON2_ACCEL 1\n#define FASCON2_SPE 1\n#define FASCON2_QUANTUM 1\n#include \"fascon2_rt.h\"\n" for x in order)
        src += "int main(void) { f20_accel_cmd_t c; c.domain = (uint16_t)FASCON_ACCEL_DOMAIN_QUANTUM; return (int)(sizeof c) - 32 + (int)FASCON_ACCEL_OP_ID(FASCON_ACCEL_OP_TILE | FASCON_QUANTUM_U3) - 13 + (int)c.domain - 2; }\n"
        d_ = tempfile.mkdtemp(prefix="abi-", dir=tmp)
        with open(os.path.join(d_, "a.c"), "w") as fh:
            fh.write(src)
        cc_ = shutil.which("cc") or shutil.which("gcc") or shutil.which("clang")
        r = run([cc_, "-std=c11", "-Wall", "-Wextra", "-Werror", "-I", os.path.join(ROOT, "include"), "-I", os.path.join(ROOT, "runtime"), os.path.join(d_, "a.c"), "-o", os.path.join(d_, "a")])
        if r.returncode != 0 or run([os.path.join(d_, "a")]).returncode != 0:
            bad.append("%s: %s" % ("/".join(order), r.stderr[-300:]))
    if shutil.which("g++"):
        d_ = tempfile.mkdtemp(prefix="abi-cxx-", dir=tmp)
        with open(os.path.join(d_, "a.cc"), "w") as fh:
            fh.write('#include "fascon_accel_abi.h"\nint main() { return (int)sizeof(f20_accel_cmd_t) - 32; }\n')
        r = run(["g++", "-std=c++17", "-Wall", "-Wextra", "-Werror", "-I", os.path.join(ROOT, "include"), os.path.join(d_, "a.cc"), "-o", os.path.join(d_, "a")])
        if r.returncode != 0:
            bad.append("c++: " + r.stderr[-300:])
    report(not bad, "include/fascon_accel_abi.h (the public plugin ABI agrees with the runtime: both include orders, C11 and C++17, 32-byte commands)", "; ".join(bad))
# PC の実装を ASan + UBSan と TSan で（tests/ok の 6 つ + ライブラリ） / the PC implementation under ASan + UBSan and TSan
if have_cc and shutil.which("gcc"):
    bad = []
    progs = ACC_OK + ["lib_accel"]
    for tag, flags in (("asan", ["-fsanitize=address,undefined", "-fno-sanitize-recover=all"]), ("tsan", ["-fsanitize=thread"])):
        for stem in progs:
            o = os.path.join(tmp, "acc-%s-%s" % (tag, stem))
            r = run([FASCON, "build", os.path.join(ROOT, "tests", "ok", stem + ".fsc"), "--out-dir", o, "--lang", "en", "--engine", "1"])
            cfile = os.path.join(o, stem + ".fascon.c")
            if r.returncode != 0:
                bad.append("%s build: %s" % (stem, r.stderr[-200:]))
                continue
            defs = [l.split()[1] for l in open(cfile, encoding="utf-8").read().split("\n")[:80] if l.startswith("#define FASCON2_") and l.split()[1] != "FASCON2_RT_IMPLEMENTATION"]
            extra = [os.path.join(ROOT, "tests", "ok", stem + ".accel.c")] if os.path.isfile(os.path.join(ROOT, "tests", "ok", stem + ".accel.c")) else []
            exe = os.path.join(o, "a-" + tag)
            r = run(["gcc", "-std=c11", "-O1", "-g", "-pthread", "-DFASCON2_HOSTED_MMIO"] + ["-D%s=1" % d for d in defs] + ["-I" + o, cfile, os.path.join(ROOT, "bsp", "host", "fascon2_plat_host.c")] + extra + ["-o", exe, "-ldl"] + flags)
            if r.returncode != 0:
                if any(x in r.stderr for x in ("sanitize", "asan", "tsan", "libclang_rt")):
                    continue
                bad.append("%s %s cc: %s" % (tag, stem, r.stderr[-300:]))
                continue
            r = run([exe], timeout=900)
            want = open(os.path.join(ROOT, "tests", "ok", stem + ".expected"), encoding="utf-8").read()
            if r.returncode != 0 or r.stdout != want or "WARNING: ThreadSanitizer" in r.stderr or "ERROR: AddressSanitizer" in r.stderr or "runtime error" in r.stderr:
                bad.append("%s %s: rc=%d %s" % (tag, stem, r.returncode, r.stderr[-400:]))
    report(not bad, "accel PC implementation under ASan + UBSan and TSan (virtual SPEs, cell partitioning, Fock / coherent engine, tiling, batch jobs: no races, no memory errors, same output)", "; ".join(bad))
    # -Wall -Wextra -Werror: 生成 C・PC の実装・<名前>.accel.c（gcc / clang、本物とスタブ） / the generated C, the PC
    # implementation and <name>.accel.c (gcc / clang, real and stub)
    bad = []
    for cc_ in [c for c in ("gcc", "clang") if shutil.which(c)]:
        for stem in ACC_OK:
            for off in ([], ["--spe=off", "--photonic=off", "--quantum=off"]):
                o = os.path.join(tmp, "acc-werror-%s-%s-%d" % (cc_, stem, len(off)))
                r = run([FASCON, "build", os.path.join(ROOT, "tests", "ok", stem + ".fsc"), "--out-dir", o, "--lang", "en", "--engine", "1"] + off)
                cfile = os.path.join(o, stem + ".fascon.c")
                if r.returncode != 0:
                    bad.append("%s build" % stem)
                    continue
                defs = [l.split()[1] for l in open(cfile, encoding="utf-8").read().split("\n")[:80] if l.startswith("#define FASCON2_") and l.split()[1] != "FASCON2_RT_IMPLEMENTATION"]
                extra = [os.path.join(ROOT, "tests", "ok", stem + ".accel.c")] if os.path.isfile(os.path.join(ROOT, "tests", "ok", stem + ".accel.c")) else []
                # -Wno-missing-braces: [None; N] の Option の配列を { 0 } で埋めるのは前からの生成 C（既存の C は 1 文字も変えない）
                # -Wno-missing-braces: filling an array of Option with { 0 } for [None; N] is older generated C (existing C stays
                # byte-identical)
                r = run([cc_, "-std=c11", "-O2", "-pthread", "-Wall", "-Wextra", "-Werror", "-Werror=int-conversion", "-Werror=incompatible-pointer-types", "-Wno-missing-braces", "-DFASCON2_HOSTED_MMIO"] + ["-D%s=1" % d for d in defs] + ["-I" + o, cfile, os.path.join(ROOT, "bsp", "host", "fascon2_plat_host.c")] + extra + ["-o", os.path.join(o, "a.out"), "-ldl"])
                if r.returncode != 0:
                    bad.append("%s %s%s: %s" % (cc_, stem, " (stubs)" if off else "", r.stderr[-300:]))
        rr = run([cc_, "-shared", "-fPIC", "-O2", "-Wall", "-Wextra", "-Werror", "-I", os.path.join(ROOT, "include"), os.path.join(ROOT, "examples", "accel_plugin_stub.c"), "-o", os.path.join(tmp, "acc-stub-%s.so" % cc_)])
        if rr.returncode != 0:
            bad.append("%s plugin template: %s" % (cc_, rr.stderr[-300:]))
    report(not bad, "accel: generated C, PC implementation, <name>.accel.c and the plugin template under -Wall -Wextra -Werror (gcc / clang, real and stub)", "; ".join(bad))
# スタブ: --spe=off は同じ出力（その場で順に）、--photonic=off / --quantum=off は素子・ゲートが何もしない。警告、PC のエンジンを
# リンクしない、#[allow(..._stub)] で黙り、厳格形に残る / the stubs: --spe=off prints the same (in place, in order),
# --photonic=off / --quantum=off do nothing in elements and gates; warnings, the PC engines not linked, #[allow(..._stub)]
# silences them and survives the strict form
if have_cc:
    bad = []
    for stem, flag, code, want in (("spe_cell_quantum", "--spe=off", "F2713", None), ("photonic_hom", "--photonic=off", "F2723", "hom 0 0\n0\n0\n0\n"), ("quantum_cell_64q", "--quantum=off", "F2733", "20\n10\n0\n0\n")):
        o = os.path.join(tmp, "acc-off-" + stem)
        r = run([FASCON, "run", os.path.join(ROOT, "tests", "ok", stem + ".fsc"), "--out-dir", o, "--lang", "en", flag])
        if want is None:
            want = open(os.path.join(ROOT, "tests", "ok", stem + ".expected"), encoding="utf-8").read()
        exe = os.path.join(o, stem + (".exe" if sys.platform.startswith("win") else ""))
        linked = False
        if shutil.which("nm") and os.path.isfile(exe):
            nm = run(["nm", exe])
            linked = nm.returncode != 0 or re.search(r"\b(host_acc_|host_q_|host_o_|host_spe_)", nm.stdout) is not None
        if r.returncode != 0 or r.stdout != want or ("warning[%s]" % code) not in r.stderr or linked:
            bad.append("%s %s: rc=%d linked=%s %s %s" % (stem, flag, r.returncode, linked, r.stdout[-200:], r.stderr[-300:]))
    report(not bad, "accel stubs (--spe=off same output in place, --photonic=off / --quantum=off do nothing; F2713 / F2723 / F2733; no PC engine linked)", "; ".join(bad))
qs = os.path.join(tmp, "acc-allow")
os.makedirs(qs, exist_ok=True)
with open(os.path.join(qs, "allowed.fsc"), "w", encoding="utf-8") as fh:
    fh.write(open(os.path.join(ROOT, "tests", "accel", "bare_stub.fsc"), encoding="utf-8").read().replace("#[local_store(4096)]\nspe_arena", "#[allow(spe_stub)]\n#[local_store(4096)]\nspe_arena").replace("photonic_arena @opt", "#[allow(photonic_stub)]\nphotonic_arena @opt").replace("quantum_arena @qpu", "#[allow(quantum_stub)]\nquantum_arena @qpu"))
r = run([FASCON, "check", os.path.join(qs, "allowed.fsc"), "--spe=off", "--photonic=off", "--quantum=off", "--lang", "en", "--engine", "1"])
r2 = run([FASCON, "build", os.path.join(qs, "allowed.fsc"), "--spe=off", "--photonic=off", "--quantum=off", "--emit-strict-fascon", "--out-dir", os.path.join(qs, "out"), "--lang", "en", "--engine", "1"])
strict_text = open(os.path.join(qs, "out", "allowed.strict.fsc"), encoding="utf-8").read() if os.path.isfile(os.path.join(qs, "out", "allowed.strict.fsc")) else ""
ok = r.returncode == 0 and not any(c in r.stderr for c in ("F2713", "F2723", "F2733")) and "#[allow(spe_stub)]\n#[local_store(4096)]\nspe_arena spe: C[4];" in strict_text and "#[allow(photonic_stub)]\nphotonic_arena opt: 8;" in strict_text and "#[allow(quantum_stub)]\nquantum_arena qpu: 8;" in strict_text
report(ok, "accel: #[allow(spe_stub)] / #[allow(photonic_stub)] / #[allow(quantum_stub)] lift F2713 / F2723 / F2733 and survive the strict form", r.stderr[-300:] + r2.stderr[-300:])
# 乱数の種 / the seeds
if have_cc:
    seed_src = os.path.join(ROOT, "tests", "accel", "seed.fsc")
    def aseeded(seed, tag, extra=()):
        env = dict(os.environ)
        env["FASCON_QPU_SEED"] = seed
        env["FASCON_PHOTONIC_SEED"] = seed
        return run([FASCON, "run", seed_src, "--out-dir", os.path.join(tmp, "acc-seed-" + tag), "--lang", "en"] + list(extra), env=env)
    a1, a2, b1 = aseeded("0x5eed", "a1"), aseeded("0x5eed", "a2"), aseeded("42", "b1")
    ok = a1.returncode == 0 and a1.stdout == a2.stdout and a1.stdout != b1.stdout and len(a1.stdout.split("\n")) == 8
    detail = a1.stderr[-300:] + a1.stdout[-300:]
    cpus = []
    for cpu, tool in (("i686", GCC32), ("armv7", ARM_LINUX)):
        if ok and tool:
            rr = aseeded("0x5eed", cpu, ["--target", cpu, "--engine", "1"])
            cpus.append(cpu)
            if rr.returncode != 0 or rr.stdout != a1.stdout:
                ok = False
                detail = cpu + ": " + rr.stderr[-300:] + rr.stdout[-300:]
    report(ok, "accel/seed.fsc (FASCON_QPU_SEED / FASCON_PHOTONIC_SEED fix measurements and detections%s; other seeds change them)" % ((", the same bits on " + " and ".join(cpus)) if cpus else ""), detail)
# 警告の場所: F2724 / F2734（流れの解析で合流を和に）と F3910（--target hpc） / where warnings land: F2724 / F2734 (flow
# analysis, the union at joins) and F3910 (--target hpc)
r = run([FASCON, "check", os.path.join(ROOT, "tests", "accel", "drop_warn.fsc"), "--json", "--lang", "en", "--engine", "1"])
try:
    ds = [(d["code"], d["severity"], d["line"]) for d in json.loads(r.stdout)]
except Exception:
    ds = []
r2 = run([FASCON, "check", os.path.join(ROOT, "tests", "accel", "hpc_accel.fsc"), "--json", "--lang", "en"])
try:
    ds2 = [(d["code"], d["severity"], d["line"]) for d in json.loads(r2.stdout)]
except Exception:
    ds2 = []
ok = ds == [("F2724", "warning", 14), ("F2724", "warning", 23), ("F2724", "warning", 32), ("F2734", "warning", 36), ("F2734", "warning", 45)]
ok = ok and ds2 == [("F3910", "warning", 12), ("F3910", "warning", 13), ("F3910", "warning", 14)]
report(ok, "accel/drop_warn.fsc, hpc_accel.fsc (F2724 / F2734 on early returns, one-branch reads and discarded values, none for teleportation; F3910 for a compute-core root, none under #[allow(hpc_io)] or on the management core)", "%s / %s" % (ds, ds2))
# 実行時に同じ添字: 光は 0x0015、量子は 0x0016 / equal indices at run time: 0x0015 for photonic, 0x0016 for quantum
if have_cc:
    bad = []
    for stem, code in (("self_index_photonic", "0x0015"), ("self_index_quantum", "0x0016")):
        r = run([FASCON, "run", os.path.join(ROOT, "tests", "accel", stem + ".fsc"), "--out-dir", os.path.join(tmp, "acc-" + stem), "--lang", "en"])
        if not (r.returncode == 70 and r.stdout == "before\n" and ("FASCON PANIC " + code) in r.stderr):
            bad.append("%s rc=%d %s %s" % (stem, r.returncode, r.stdout[-100:], r.stderr[-200:]))
    report(not bad, "accel/self_index_*.fsc (equal bus / register indices at run time: panic 0x0015 photonic, 0x0016 quantum)", "; ".join(bad))
# プラグイン: 雛形 examples/accel_plugin_stub.c を FASCON_QPU_LIB / FASCON_PHOTONIC_LIB / FASCON_SPE_LIB で。版違いと無い
# ライブラリは理由を出してパニック / plugins: the template examples/accel_plugin_stub.c through FASCON_QPU_LIB /
# FASCON_PHOTONIC_LIB / FASCON_SPE_LIB; a version mismatch and a missing library stop with the reason
if have_cc and sys.platform.startswith("linux") and shutil.which("cc"):
    pd = os.path.join(tmp, "acc-plugin")
    os.makedirs(pd, exist_ok=True)
    lib = os.path.join(pd, "libaccstub.so")
    lib2 = os.path.join(pd, "libaccstub2.so")
    rb = run(["cc", "-shared", "-fPIC", "-O2", "-Wall", "-Wextra", "-Werror", "-I", os.path.join(ROOT, "include"), "-o", lib, os.path.join(ROOT, "examples", "accel_plugin_stub.c")])
    rb2 = run(["cc", "-shared", "-fPIC", "-O2", "-DSTUB_ABI_VERSION=2", "-I", os.path.join(ROOT, "include"), "-o", lib2, os.path.join(ROOT, "examples", "accel_plugin_stub.c")])
    psrc = os.path.join(ROOT, "tests", "accel", "plugin.fsc")
    r0 = run([FASCON, "run", psrc, "--out-dir", os.path.join(pd, "builtin"), "--lang", "en"])
    env = dict(os.environ)
    env.update({"FASCON_QPU_LIB": lib, "FASCON_PHOTONIC_LIB": lib, "FASCON_SPE_LIB": lib})
    r1 = run([FASCON, "run", psrc, "--out-dir", os.path.join(pd, "plug"), "--lang", "en"], env=env)
    env2 = dict(os.environ)
    env2["FASCON_QPU_LIB"] = lib2
    r2 = run([FASCON, "run", psrc, "--out-dir", os.path.join(pd, "v2"), "--lang", "en"], env=env2)
    env3 = dict(os.environ)
    env3["FASCON_PHOTONIC_LIB"] = os.path.join(pd, "missing.so")
    r3 = run([FASCON, "run", psrc, "--out-dir", os.path.join(pd, "missing"), "--lang", "en"], env=env3)
    ok = rb.returncode == 0 and rb2.returncode == 0 and r0.returncode == 0 and r0.stdout == "1 1\n6\n2\n1\n14\n"
    ok = ok and r1.returncode == 0 and r1.stdout == "1 1\n6\n2\n2\n14\n" and all(("%s=%s" % (v, lib)) in r1.stderr for v in ("FASCON_QPU_LIB", "FASCON_PHOTONIC_LIB", "FASCON_SPE_LIB"))
    ok = ok and r2.returncode == 70 and "speaks plugin ABI version 2; this host speaks version 1" in r2.stderr and "FASCON PANIC 0x0015" in r2.stderr
    ok = ok and r3.returncode == 70 and "cannot load FASCON_PHOTONIC_LIB=" in r3.stderr and "FASCON PANIC 0x0015" in r3.stderr
    report(ok, "accel/plugin.fsc (examples/accel_plugin_stub.c loaded through FASCON_QPU_LIB / FASCON_PHOTONIC_LIB / FASCON_SPE_LIB; ABI version 2 and a missing library stop with panic 0x0015)", "%s | %s %s | %s %s | %s | %s" % (rb.stderr[-200:], r0.stdout, r0.stderr[-200:], r1.stdout, r1.stderr[-300:], r2.stderr[-300:], r3.stderr[-300:]))
# fascon regions の節: 塊とローカルストアの比・カーネルの検査・静的なメモリ・タイリングの分け方・フラッシュの行・ハンドルの消え方
# the regions section: chunk / local store, kernel checks, static memory, tiling splits, flush lines, how handles are consumed
r1 = run([FASCON, "regions", os.path.join(ROOT, "tests", "ok", "spe_cell_quantum.fsc"), "--lang", "en"])
r2 = run([FASCON, "regions", os.path.join(ROOT, "tests", "ok", "quantum_cell_tiled.fsc"), "--lang", "en"])
r3 = run([FASCON, "regions", os.path.join(ROOT, "tests", "ok", "photonic_cell_mesh.fsc"), "--lang", "en"])
r4 = run([FASCON, "regions", os.path.join(ROOT, "tests", "accel", "drop_warn.fsc"), "--lang", "en"])
lines = [
    (r1, "spe_arena spe: chunk = 131,072 B / 262,144 B local_store (50.0% — fits in L2 cache)"),
    (r1, "#[spe_kernel] fn hadamard_low(c: &mut QChunk, q: u64) — checked (F2712)"),
    (r1, "local-store lanes: 8 × 262,144 B = 2,097,152 B (.bss, static arrays on a 128 B boundary"),
    (r2, "bind_spe(spe) static (top level; from initialization): tile = local store 262,144 B / 16 B = 2^14 amplitudes (the low 14 qubits of a cell)"),
    (r2, "QReg<@qpu, 16>: 1,048,576 B cell (when fully entangled) → 4 chunks × 2^14 (262,144 B)"),
    (r2, "quantum_arena qpu: 64 channels; static runtime memory"),
    (r3, "OptBus<@opt, 64>:"),
    (r3, "batch flushes (lines that send the command queue; also whenever the queue is full): "),
    (r4, "how handles are consumed: "),
    (r4, "automatic (exit lines): "),
]
missing = [x for (rr, x) in lines if x not in rr.stdout]
report(all(rr.returncode == 0 for rr in (r1, r2, r3, r4)) and not missing, "accel regions (chunk / local store, kernel checks, lanes, tiling splits, static memory, flush lines, explicit / automatic give-backs)", "missing: %s" % missing)
# パッケージのラベル / the package label
pk = os.path.join(tmp, "acc-pkg")
os.makedirs(pk, exist_ok=True)
with open(os.path.join(pk, "fascon.toml"), "w", encoding="utf-8") as fh:
    fh.write('[package]\nname = "apkg"\nversion = "1.0.0"\n')
shutil.copy(os.path.join(ROOT, "tests", "ok", "spe_cell_quantum.fsc"), os.path.join(pk, "main.fsc"))
r = run([FASCON, "build", os.path.join(pk, "main.fsc"), "--out-dir", os.path.join(pk, "build"), "--lang", "en"])
toml = open(os.path.join(pk, "fascon.toml"), encoding="utf-8").read()
report(r.returncode == 0 and 'safety = "Low-Level / Hardware"' in toml and "Cell-SPE / Photonic / Quantum offload (main.fsc:" in toml, "pkg safety label (spe_arena / photonic_arena / quantum_arena: Cell-SPE / Photonic / Quantum offload)", toml[-500:])
# 厳格形: 糖衣は elem / gate へ、出口の自動の返却は明示の文へ（同じ C）、トップレベルの bind_spe は文のまま
# the strict form: sugar becomes elem / gate, the automatic give-back at an exit an explicit statement (the same C), a
# top-level bind_spe stays a statement
bad = []
for stem, items in (("quantum_bell", ["qpu.gate1(a, 1u32, 0.0f64, 0.0f64, 0.0f64);", "qpu.gate2(a, b, 32u32, 0.0f64, 0.0f64, 0.0f64);", "qpu.reset(b); // automatic reset (F2734)", "qpu.reset(a); // automatic reset (F2734)"]),
                    ("photonic_cell_mesh", ["opt.elem2_at(bus, i, i + 1u32, 2u32, theta, 0.0f64);", "opt.elem1_at(&mut bus, 0i32, 2u32, 6.0f64, 0.0f64);", "opt.bind_spe(spe); // automatic tiling", "photonic_arena opt: 128;"]),
                    ("spe_cell_quantum", ["#[local_store(262144)]\nspe_arena spe: QChunk[4];", "spe[h0].re[i] = (ar + br) * R2;", "SpeBuf<spe>"])):
    o = os.path.join(tmp, "acc-strict-" + stem)
    r = run([FASCON, "build", os.path.join(ROOT, "tests", "ok", stem + ".fsc"), "--emit-strict-fascon", "--out-dir", o, "--lang", "en", "--engine", "1"])
    p = os.path.join(o, stem + ".strict.fsc")
    text = open(p, encoding="utf-8").read() if os.path.isfile(p) else ""
    miss = [x for x in items if x not in text]
    if r.returncode != 0 or miss:
        bad.append("%s: %s" % (stem, miss))
report(not bad, "accel strict form (sugar expanded to gate1 / gate2 / elem1 / elem2, explicit give-backs at scope exits, bind_spe kept, local_store written)", "; ".join(bad))
# C ライブラリなしの 32 ビット（Cortex-M0 / M3・RV32）と AArch64 で、実行層のスタブ / the runtime stubs on 32-bit without a C
# library (Cortex-M0 / M3, RV32)
bad = []
for name, cmd, extra, runner in BARE:
    cpu = name.split("-")[0]
    o = os.path.join(tmp, "acc-bare-" + name)
    r = run([FASCON, "build", os.path.join(ROOT, "tests", "accel", "bare_stub.fsc"), "--engine", "1", "--target", cpu, "--out-dir", o, "--lang", "en"])
    c = os.path.join(o, "bare_stub.fascon.c")
    if r.returncode != 0:
        bad.append("%s build" % name)
        continue
    exe = os.path.join(o, "bare_stub.elf")
    r = run(cmd + FREE + ["-Wno-unused", "-I", o, c, os.path.join(STUB, "fascon2_plat_stub.c")] + extra + ["-lgcc", "-e", "_start", "-o", exe])
    if r.returncode != 0:
        bad.append("%s cc: %s" % (name, r.stderr[-300:]))
        continue
    r = run(runner + [exe], timeout=300)
    if r.returncode != 0 or r.stdout != open(os.path.join(ROOT, "tests", "accel", "bare_stub.expected"), encoding="utf-8").read():
        bad.append("%s rc=%d %s" % (name, r.returncode, (r.stdout + r.stderr)[-200:]))
if BARE:
    report(not bad, "accel/bare_stub.fsc (spe / photonic / quantum stubs without a C library on %s: no malloc, no threads, SPE kernels in place)" % ", ".join(n for n, _, _, _ in BARE), "; ".join(bad))
else:
    skip("accel/bare_stub.fsc without a C library", "arm-none-eabi-gcc / riscv64-unknown-elf-gcc with qemu-arm / qemu-riscv32 are needed")


# ───── seq（ステップの順次構文、2026-12） / seq (sequences of steps, December 2026) ─────
# - 生成 C: 状態ごとの `switch` の飛び先の表（ステップの case・完了の case・壊れた状態の default はパニック 0x0017）、malloc・
#   スレッド・アセンブリなし、seq は自分を呼ばない。gcc / clang の -Wall -Wextra -Werror、ASan + UBSan、--gpu=off で同じ出力
# - regions の seq の節（状態・ステップ・遷移・到達）と、Id<表> の状態の絞り込みが 1 ビットの列で走査されること
# - 厳格形は seq の形のまま（型付きの番号・next / done）。往復は上の厳格形の検査が tests/ok で確かめる
# - tests/seq/corrupt.fsc: 壊れた状態はパニック 0x0017（終了コード 70）。tests/seq/stack.fsc: fascon stack（--target rtos）
#   が 64 ビットと 32 ビットの ABI で最大のスタックを証明する
# - 0.1 エンジン（fascon-core）があっても、seq のファイルは 1.0 エンジンへ行く
# - the generated C: a `switch` jump table on the state (step cases, the done case, default for a corrupted state with panic
#   0x0017), no malloc, threads or assembly, no seq calls itself; -Wall -Wextra -Werror with gcc / clang, ASan + UBSan, the
#   same output with --gpu=off
# - the seq section of regions (state, steps, transitions, reachability), and filters on an Id<table> state scanned through
#   a one-bit column
# - the strict form keeps the seq form (typed numbers, next / done); the round trip is checked on tests/ok by the strict
#   check above
# - tests/seq/corrupt.fsc: a corrupted state is panic 0x0017 (exit code 70); tests/seq/stack.fsc: fascon stack
#   (--target rtos) proves the maximum stack with the 64-bit and 32-bit ABIs
# - with the 0.1 engine (fascon-core) present, seq files still go to the 1.0 engine
seq_src = os.path.join(ROOT, "tests", "ok", "seq_basic.fsc")
so = os.path.join(tmp, "seq-basic")
r = run([FASCON, "build", seq_src, "--out-dir", so, "--lang", "en", "--engine", "1"])
seq_c = open(os.path.join(so, "seq_basic.fascon.c"), encoding="utf-8").read() if r.returncode == 0 else ""
need = ["switch (j->step) {", "switch (g->step) {", "switch ((*st)) {", "switch (arena_tasks_at_r(id, &_flt)->step) {", "case 255u: {", "case 65535u: {", "fascon_panic(FASCON_PANIC_SEQ, \"seq drive_job: the state j.step is not one of its steps\""]
miss = [x for x in need if x not in seq_c]
hit = [w for w in BANNED_C + (r"\bmalloc\s*\(", r"\bthrd_create\b") if re.search(w, c_code_only(seq_c))]
selfcall = []
for name in ("drive_job", "gpu_job", "blink", "advance"):
    m = re.search(r"static bool fsc_%s\([^)]*\) \{(.*?)\n\}\n" % name, seq_c, re.S)
    if not m or ("fsc_%s(" % name) in m.group(1):
        selfcall.append(name)
report(r.returncode == 0 and not miss and not hit and not selfcall and seq_c.count("default: {") >= 4, "ok/seq_basic.fsc (C: a switch jump table per seq, the done case, default → panic 0x0017; no malloc, threads or assembly; no seq calls itself)", "missing %s, banned %s, self calls %s %s" % (miss, hit, selfcall, r.stderr[-300:]))
if have_cc:
    bad = []
    defs = ["-D%s=1" % l.split()[1] for l in seq_c.split("\n")[:80] if l.startswith("#define FASCON2_") and l.split()[1] != "FASCON2_RT_IMPLEMENTATION"]
    gpu_c = os.path.join(ROOT, "tests", "ok", "seq_basic.gpu.c")
    for cc_ in [c for c in ("gcc", "clang") if shutil.which(c)]:
        rr = run([cc_, "-std=c11", "-O2", "-pthread", "-Wall", "-Wextra", "-Werror", "-Werror=int-conversion", "-Werror=incompatible-pointer-types", "-DFASCON2_HOSTED_MMIO"] + defs + ["-I" + so, os.path.join(so, "seq_basic.fascon.c"), os.path.join(ROOT, "bsp", "host", "fascon2_plat_host.c"), gpu_c, "-o", os.path.join(so, "a-" + cc_)])
        if rr.returncode != 0:
            bad.append("%s: %s" % (cc_, rr.stderr[-400:]))
    if shutil.which("gcc"):
        exe = os.path.join(so, "a-asan")
        rr = run(["gcc", "-std=c11", "-O1", "-g", "-pthread", "-fsanitize=address,undefined", "-fno-sanitize-recover=all", "-DFASCON2_HOSTED_MMIO"] + defs + ["-I" + so, os.path.join(so, "seq_basic.fascon.c"), os.path.join(ROOT, "bsp", "host", "fascon2_plat_host.c"), gpu_c, "-o", exe])
        if rr.returncode == 0:
            rr = run([exe], timeout=300)
            if rr.returncode != 0 or rr.stdout != open(os.path.join(ROOT, "tests", "ok", "seq_basic.expected"), encoding="utf-8").read():
                bad.append("asan: rc=%d %s" % (rr.returncode, rr.stderr[-400:]))
        elif not any(x in rr.stderr for x in ("sanitize", "asan", "libclang_rt")):
            bad.append("asan cc: " + rr.stderr[-300:])
    rr = run([FASCON, "run", seq_src, "--gpu=off", "--out-dir", os.path.join(tmp, "seq-gpuoff"), "--lang", "en"])
    if rr.returncode != 0 or rr.stdout != open(os.path.join(ROOT, "tests", "ok", "seq_basic.expected"), encoding="utf-8").read():
        bad.append("--gpu=off: rc=%d %s %s" % (rr.returncode, rr.stdout[-200:], rr.stderr[-300:]))
    report(not bad, "ok/seq_basic.fsc (-Wall -Wextra -Werror with gcc / clang, ASan + UBSan, the same output with --gpu=off)", "; ".join(bad))
# regions: seq の節と、状態の絞り込みの 1 ビットの列 / regions: the seq section and the one-bit filter columns of the state
r = run([FASCON, "regions", seq_src, "--lang", "en"])
lines = [
    "  seq drive_job (line 37): state j.step (u8, done = 255), steps 0 (line 38), 1 (line 45), 2 (line 52)",
    "transitions: 0 → 1, 1 → 2, 2 → done",
    "  seq blink (line 89): state *st (u16, done = 65535), steps 0 (line 90), 1 (line 94)",
    "transitions: 0 → 1, 1 → 0, 1 → done",
    "  seq advance (line 110): state tasks[id].step (u8, done = 255), steps 0 (line 111), 1 (line 117), 2 (line 124)",
    "every step is reached from step 0",
    "C: a switch (tasks[id].step) jump table (3 step cases + the done case + default for a corrupted state: panic 0x0017)",
    "filter bit column          1 bit/slot",
]
miss = [x for x in lines if x not in r.stdout]
report(r.returncode == 0 and not miss, "regions of seq_basic.fsc (state, steps, transitions, reachability, switch; filters on tasks[id].step scan a one-bit column)", "missing %s" % miss)
# 厳格形: seq の形のまま / the strict form keeps the seq form
r = run([FASCON, "build", seq_src, "--emit-strict-fascon", "--out-dir", os.path.join(tmp, "seq-strict"), "--lang", "en", "--engine", "1"])
sp = os.path.join(tmp, "seq-strict", "seq_basic.strict.fsc")
text = open(sp, encoding="utf-8").read() if os.path.isfile(sp) else ""
need = ["seq drive_job(j: &mut Job) -> bool {", "    0u8 => {", "next(1u8);", "done();", "seq blink(st: &mut u16, count: &mut u32) -> bool {", "next(0u16);", "seq advance(id: Id<tasks>) -> bool {", "next(FINISH);", "    FINISH => {", "// seq: state j.step (u8, done = 255), steps 0, 1, 2, transitions 0 -> 1, 1 -> 2, 2 -> done"]
miss = [x for x in need if x not in text]
report(r.returncode == 0 and not miss and "return false" not in text, "seq strict form (seq kept with typed step numbers, next / done written as such, the static FINISH kept by name)", "missing %s" % miss)
# 壊れた状態 / a corrupted state
if have_cc:
    r = run([FASCON, "run", os.path.join(ROOT, "tests", "seq", "corrupt.fsc"), "--out-dir", os.path.join(tmp, "seq-corrupt"), "--lang", "en"])
    report(r.returncode == 70 and r.stdout == "0\nbefore\n" and "FASCON PANIC 0x0017 seq work: the state j.step is not one of its steps" in r.stderr, "seq/corrupt.fsc (a state that is neither a step nor done: panic 0x0017 on the spot)", "rc=%d %s %s" % (r.returncode, r.stdout[-200:], r.stderr[-300:]))
# fascon stack（--target rtos）: 64 ビットと 32 ビット / fascon stack (--target rtos): 64-bit and 32-bit
bad = []
cnt = 0
for name, extra, tool, cls in [("x86-64" if X86_HOST else platform.machine(), [], shutil.which("gcc"), "ELF64")] + ([("armv7m", ["--target", "rtos+armv7m"], ARM_EABI, "ELF32")] if ARM_EABI else []):
    if not tool:
        continue
    cnt += 1
    r = run([FASCON, "stack", os.path.join(ROOT, "tests", "seq", "stack.fsc"), "--out-dir", os.path.join(tmp, "seq-stack-" + name), "--lang", "en", "--limit", "4096"] + (extra if extra else ["--target", "rtos"]), timeout=300)
    if r.returncode != 0 or "OK: proven to fit the limit" not in r.stdout:
        bad.append("%s: %s" % (name, (r.stdout + r.stderr)[-400:]))
if cnt:
    report(not bad, "seq/stack.fsc (fascon stack --target rtos proves the maximum stack of seq functions: a switch, no recursion)", "; ".join(bad))
# 0.1 エンジンがあっても 1.0 へ / with the 0.1 engine present, still the 1.0 engine
core = os.environ.get("FASCON_CORE") or next((p for p in (os.path.join(os.path.dirname(FASCON), "fascon-core"), os.path.join(os.path.dirname(FASCON), "fascon-core.exe")) if os.path.isfile(p)), None)
if core and os.path.isfile(core):
    env = dict(os.environ)
    env["FASCON_CORE"] = core
    r = run([FASCON, "check", os.path.join(ROOT, "tests", "err", "f2912_next_to_missing_step.fsc"), "--lang", "en"], env=env)
    report("error[F2912]" in r.stderr, "seq with fascon-core present (the auto engine sends seq files to the 1.0 engine)", r.stderr[-300:] + r.stdout[-300:])
    # import と浮動小数点だけのファイルも 1.0 へ（0.1 にはどちらも無い。2026-12） / files whose only 1.0 syntax is import or
    # floating point go to the 1.0 engine too (0.1 has neither; December 2026)
    r1 = run([FASCON, "check", os.path.join(ROOT, "examples", "cpp_interop", "main.fsc"), "--lang", "en"], env=env)
    mod = os.path.join(tmp, "route-import")
    os.makedirs(mod, exist_ok=True)
    with open(os.path.join(mod, "helper.fsc"), "w", encoding="utf-8") as f:
        f.write("fn twice(x: i64) -> i64 {\n    x * 2\n}\n")
    with open(os.path.join(mod, "main.fsc"), "w", encoding="utf-8") as f:
        f.write("import helper;\n\nfn main() {\n    print_int(helper::twice(21));\n}\n")
    with open(os.path.join(mod, "flt.fsc"), "w", encoding="utf-8") as f:
        f.write("fn half(x: f64) -> f64 {\n    x / 2.0\n}\n\nfn main() {\n    print_int(half(84.0) as i64);\n}\n")
    r2 = run([FASCON, "check", os.path.join(mod, "main.fsc"), "--lang", "en"], env=env)
    r3 = run([FASCON, "check", os.path.join(mod, "flt.fsc"), "--lang", "en"], env=env)
    ok = all(x.returncode == 0 and "v0.1.0" not in x.stderr + x.stdout for x in (r1, r2, r3))
    report(ok, "import and floating point with fascon-core present (examples/cpp_interop/main.fsc and files whose only 1.0 syntax is import or f64 go to the 1.0 engine)", " | ".join((x.stderr + x.stdout)[-200:] for x in (r1, r2, r3)))
else:
    skip("seq with fascon-core present", "no fascon-core next to fascon or in FASCON_CORE")
    skip("import and floating point with fascon-core present", "no fascon-core next to fascon or in FASCON_CORE")


# `fascon dict` で日英とも引けること。`fascon explain` が tests/err のどのファイルにも 3 つのステップを出すこと
# the dictionary: the audit (every error code the compiler can emit has an entry, both languages are present, the
# extension dictionaries hold the same text), every entry and alias found by `fascon dict` in both languages, and
# `fascon explain` printing its three steps for every file in tests/err
# fascon と同じフォルダ（か FASCON_CORE）に 0.1 エンジン fascon-core があると、`fascon dict --json` は 0.1.0 の辞書の項目
# （1.0 と同じ名前のものを除く）を先に並べ、そのあとに 1.0 の全項目を並べる（配布物の形）。1.0 の部分は data/dictionary.json と
# 同じ順、0.1.0 の部分は拡張の辞書が持つ 0.1 の項目と同じ集合であること（ERRATA-1.0 の 2）
# with the 0.1 engine fascon-core next to fascon (or in FASCON_CORE), `fascon dict --json` lists the entries of the
# 0.1.0 dictionary first (minus those 1.0 also has), then every 1.0 entry (the shape of the release). The 1.0 part must
# follow data/dictionary.json, and the 0.1.0 part must be the set of 0.1 entries the extension dictionaries carry
# (ERRATA-1.0 item 2)
r = run([sys.executable, "-I", os.path.join(ROOT, "tools", "check_dictionary.py")])
report(r.returncode == 0, "tools/check_dictionary.py (dictionary audit)", r.stdout[-1500:] + r.stderr[-300:])
r = run([sys.executable, "-I", os.path.join(ROOT, "tools", "sync_dictionary.py"), "--check"])
report(r.returncode == 0, "tools/sync_dictionary.py --check (VS Code extension dictionaries in sync)", r.stdout[-500:] + r.stderr[-300:])
with open(os.path.join(ROOT, "data", "dictionary.json"), encoding="utf-8") as fh:
    dict_entries = json.load(fh)
for lang in ("ja", "en"):
    r = run([FASCON, "dict", "--json", "--lang", lang])
    try:
        listed = [x["name"] for x in json.loads(r.stdout)]
    except ValueError:
        listed = []
    names10 = [e["name"] for e in dict_entries]
    with open(os.path.join(ROOT, "vscode-extension", "dictionary.json" if lang == "ja" else "dictionary.en.json"), encoding="utf-8") as fh:
        ext01 = {x["name"] for x in json.load(fh)} - set(names10)
    legacy = listed[: max(0, len(listed) - len(names10))]
    legacy_ok = not legacy or set(legacy) == ext01
    listed = listed[len(legacy):]
    misses = []
    for e in dict_entries:
        for term in [e["name"]] + e["aliases"]:
            q = run([FASCON, "dict", "--json", "--lang", lang, "--", term])
            try:
                found = [x["name"] for x in json.loads(q.stdout)]
            except ValueError:
                found = []
            if e["name"] not in found:
                misses.append(term)
    ok = listed == names10 and legacy_ok and not misses
    report(ok, "fascon dict --lang %s (all %d entries and their aliases%s)" % (lang, len(dict_entries), ", after the %d entries of the 0.1.0 dictionary" % len(legacy) if legacy else ""), "listed %d (+%d of 0.1.0, %s the 0.1 entries of the extension), not found: %s" % (len(listed), len(legacy), "same as" if legacy_ok else "NOT the same as", misses[:10]))
# 番号は上の tests/err の検査と同じく 1.0 エンジン（--engine 1）で出したもの。既定の auto では、1.0 だけの構文を含まない
# ファイルは fascon-core（0.1 エンジン）へ回るので、1.0 の番号の説明は 1.0 エンジンに頼む（ERRATA-1.0 の 2）
# the codes come from the 1.0 engine (--engine 1), as in the tests/err check above; under the default auto, a file without
# 1.0-only syntax goes to fascon-core (the 0.1 engine), so the explanation of a 1.0 code is asked of the 1.0 engine
# (ERRATA-1.0 item 2)
explain_bad = []
for f in sorted(os.listdir(os.path.join(ROOT, "tests", "err"))):
    if f.endswith(".fsc"):
        path = os.path.join(ROOT, "tests", "err", f)
        head = open(path, encoding="utf-8").read().split("\n")[:2]
        code = head[0].split("expect:")[1].strip()
        env = dict(os.environ)
        if len(head) > 1 and "env:" in head[1]:
            k, v = head[1].split("env:")[1].strip().split("=", 1)
            env[k.strip()] = v.strip()
        r = run([FASCON, "explain", path, "--code", code, "--lang", "en", "--engine", "1"], env=env)
        if not all(s in r.stdout for s in ("## " + code, "Step 1", "Step 2", "Step 3")):
            explain_bad.append(f)
report(not explain_bad, "fascon explain on every tests/err file (timeline, fix, explanation)", "missing steps in %d file(s): %s" % (len(explain_bad), explain_bad))

for f, marker in (("kernel_core.fsc", "FASCON-KERNEL-OK"), ("gui_desktop.fsc", "FASCON-GUI-READY 3"), ("gui_dual.fsc", "FASCON-GUI-READY 3"), ("bios_dual.fsc", "FASCON-BIOS-OK"), ("rust_style.rs", "FASCON-RUST-OK"), ("app_wordfreq.fsc", "  the: 6"), ("own_callbacks.fsc", "FASCON-CALLBACK-OK"), ("smp_kernel.fsc", "FASCON-SMP-OK"), ("crypto_pqc.fsc", "FASCON-CRYPTO-OK"), ("quantum_bell.fsc", "FASCON-QPU-OK"), ("fault_recovery.fsc", "FASCON-RECOVERY-OK"), ("spe_cluster.fsc", "FASCON-CLUSTER-OK")):
    path = os.path.join(ROOT, "examples", f)
    r = run([FASCON, "check", path, "--lang", "en"])
    report(r.returncode == 0, "examples/" + f + " (check)", r.stderr[:400])
    r = run([FASCON, "regions", path, "--lang", "en"])
    report(r.returncode == 0 and "lifetime annotations in the source (count of `'`): 0" in r.stdout, "examples/" + f + " (zero apostrophes)", r.stdout[-300:])
    if have_cc:
        out = os.path.join(tmp, "host-" + f)
        r = run([FASCON, "run", path, "--out-dir", out])
        ok = r.returncode == 0 and marker in r.stdout
        if f.startswith("gui"):
            ok = ok and os.path.isfile(os.path.join(out, stem_of(f) + ".png"))
        report(ok, "examples/" + f + " (run on PC)", r.stderr[-400:])
    # quantum_bell.fsc: ベアメタルには QPU の層が無いので runtime のスタブで動く（ゲートは何もせず、測定は 0）
    # quantum_bell.fsc: bare metal has no QPU layer, so it runs on the stub of the runtime (gates do nothing, measurements give 0)
    if QEMU and f in ("kernel_core.fsc", "gui_desktop.fsc", "own_callbacks.fsc", "quantum_bell.fsc"):
        out = os.path.join(tmp, "qemu-" + f)
        cmd = [FASCON, "qemu", path, "--out-dir", out, "--timeout", "90"]
        if f.startswith("gui"):
            cmd += ["--screenshot", os.path.join(out, "shot.png"), "--frames", "3"]
        r = run(cmd, stdin=subprocess.DEVNULL, timeout=180)
        ok = r.returncode == 0 and marker in r.stdout
        if f.startswith("gui"):
            ok = ok and all(os.path.isfile(os.path.join(out, "shot-%d.png" % i)) for i in (1, 2, 3))
        report(ok, "examples/" + f + " (QEMU, no BIOS)", r.stderr[-600:])

# ───── C++ との相互運用（--emit-cpp と tools/cpp_bridge.py、2026-12） / C++ interop (--emit-cpp and tools/cpp_bridge.py,
# December 2026) ─────
# --emit-cpp: tests/ok の各プログラムを C++ の形で書き出し、C++ コンパイラで作って *.expected と同じ出力になること。C の出力が
# -Wall -Wextra で警告ゼロのプログラムは、C++ の形も g++ / clang++ の -std=c++17 / c++20 -Wall -Wextra -Werror で警告ゼロ
# （C++ の形は警告を足さない）。実行層のヘッダーを extern "C" の中で include できること。tools/cpp_bridge.py: 例の生成物が
# 最新、C / C++ の両方の形で例が動き、破棄した後の古い Id が C++ へ届く前に 0x000D で止まること、読めない形の注と対象外の
# 誤り、extern "C" のビュー（tests/cpp_bridge/views.fsc）と、C から公開の関数への呼び戻し（正誤表 6。tests/cpp_bridge/callback_view.fsc・callback_value.fsc）
# --emit-cpp: every tests/ok program written in the C++ form, built with a C++ compiler, prints *.expected; programs whose
# C has no warnings under -Wall -Wextra have none as C++ either with g++ / clang++ -std=c++17 / c++20 -Wall -Wextra -Werror
# (the C++ form adds no warnings); the runtime header can be included inside extern "C". tools/cpp_bridge.py: the example
# outputs are up to date, the example runs in both the C and the C++ form, and a stale Id after destruction stops with
# 0x000D before C++ is reached; notes for unreadable shapes and errors for out-of-scope ones; views across extern "C"
# (tests/cpp_bridge/views.fsc) and calls back from C into exported functions (errata item 6; tests/cpp_bridge/
# callback_view.fsc and callback_value.fsc)
cxx_list = [c for c in ("g++", "clang++") if shutil.which(c)]
host_cc = next((shutil.which(c) for c in ("cc", "gcc", "clang") if shutil.which(c)), None)
py = sys.executable or "python3"
if not cxx_list or not host_cc:
    skip("--emit-cpp / tools/cpp_bridge.py", "no C++ compiler (g++ / clang++) or C compiler")
else:
    ok_progs = []
    for f in sorted(os.listdir(os.path.join(ROOT, "tests", "ok"))):
        if not f.endswith(".fsc"):
            continue
        head = first_line(os.path.join(ROOT, "tests", "ok", f))
        if "fascon-test: qemu-only" in head or "fascon-abi:" in head:
            continue
        ok_progs.append(f)

    def emit_run(f):
        path = os.path.join(ROOT, "tests", "ok", f)
        out = os.path.join(tmp, "emitcpp-" + f)
        r = run([FASCON, "run", path, "--engine", "1", "--out-dir", out, "--emit-cpp"])
        expected = open(path[:-4] + ".expected", encoding="utf-8").read()
        return f, r.returncode == 0 and r.stdout == expected, r.stderr[-300:] + r.stdout[-200:]

    with concurrent.futures.ThreadPoolExecutor(max_workers=max(2, os.cpu_count() or 2)) as ex:
        res = list(ex.map(emit_run, ok_progs))
    bad = ["%s (%s)" % (f, d.strip().replace("\n", " ")[:200]) for f, k, d in res if not k]
    report(not bad, "--emit-cpp: %d tests/ok programs built as C++ (fascon run --emit-cpp) print *.expected" % len(res), "; ".join(bad))

    # C の出力が警告ゼロのプログラムは C++ の形も警告ゼロ / programs without warnings in C have none as C++ either
    def c_clean(f):
        out = os.path.join(tmp, "emitc-" + f)
        r = run([FASCON, "build", os.path.join(ROOT, "tests", "ok", f), "--engine", "1", "--out-dir", out, "--lang", "en"])
        c = os.path.join(out, stem_of(f) + ".fascon.c")
        if r.returncode != 0 or not os.path.isfile(c):
            return f, False
        r = run([host_cc, "-std=c11", "-O2", "-Wall", "-Wextra", "-Werror", "-DFASCON2_HOSTED_MMIO", "-I" + out, "-c", c, "-o", os.devnull])
        return f, r.returncode == 0

    with concurrent.futures.ThreadPoolExecutor(max_workers=max(2, os.cpu_count() or 2)) as ex:
        clean = [f for f, k in ex.map(c_clean, ok_progs) if k]
    for cxx in cxx_list:
        for std in ("c++17", "c++20"):
            def werror(f, cxx=cxx, std=std):
                out = os.path.join(tmp, "emitcpp-" + f)
                cpp = os.path.join(out, stem_of(f) + ".fascon.cpp")
                if not os.path.isfile(cpp):
                    return f, "no .fascon.cpp"
                r = run([cxx, "-std=" + std, "-O2", "-Wall", "-Wextra", "-Werror", "-DFASCON2_HOSTED_MMIO", "-I" + out, "-c", cpp, "-o", os.devnull])
                return f, "" if r.returncode == 0 else r.stderr[:300]

            with concurrent.futures.ThreadPoolExecutor(max_workers=max(2, os.cpu_count() or 2)) as ex:
                bad = ["%s (%s)" % (f, why.replace("\n", " ")) for f, why in ex.map(werror, clean) if why]
            report(not bad and len(clean) >= 40, "--emit-cpp: %d programs warning-free in C are warning-free as C++ (%s -std=%s -Wall -Wextra -Werror)" % (len(clean), os.path.basename(cxx), std), "; ".join(bad))

    # C++ の形の中身: 書き換えの印 / what the C++ form contains: the marks of the rewrites
    gb = open(os.path.join(tmp, "emitcpp-basic.fsc", "basic.fascon.cpp"), encoding="utf-8").read() if os.path.isfile(os.path.join(tmp, "emitcpp-basic.fsc", "basic.fascon.cpp")) else ""
    gg = os.path.join(tmp, "emitcpp-gc_local_own_roots.fsc", "gc_local_own_roots.fascon.cpp")
    gg = open(gg, encoding="utf-8").read() if os.path.isfile(gg) else ""
    gs = os.path.join(tmp, "emitcpp-seq_basic.fsc", "seq_basic.fascon.cpp")
    gs = open(gs, encoding="utf-8").read() if os.path.isfile(gs) else ""
    ok = "#ifndef __cplusplus" in gb and "fsc_Opt_i32{ .is_some = false, .value = {} }" in gb and 'extern "C" void fascon2_main(void) {' in gb
    ok = ok and "static_assert(sizeof(void *) * 8 == 64" in gb and "_Static_assert" not in gb and "(fsc_Point){" not in gb
    ok = ok and 'extern "C" const FasconMmioRegion fascon2_mmio_regions[1]' in gb and 'extern "C" { uintptr_t fascon2_host_mmio_base[1]; }' in gb
    ok = ok and "namespace { extern const f20_type_desc_t fsc_td_" in gg and "_seq_cxx | (uint32_t)__builtin_add_overflow(" in gs
    report(ok, "--emit-cpp: the C++ form (static_assert, T{..} with completed members, extern \"C\", unnamed namespace, split checked arithmetic)")
    # `// fascon-emit: cpp` はフラグと同じ / `// fascon-emit: cpp` equals the flag
    d = os.path.join(tmp, "emit-directive")
    os.makedirs(d, exist_ok=True)
    src = os.path.join(d, "basic.fsc")
    with open(src, "w", encoding="utf-8") as fh:
        fh.write("// fascon-emit: cpp\n" + open(os.path.join(ROOT, "tests", "ok", "basic.fsc"), encoding="utf-8").read())
    r = run([FASCON, "build", src, "--out-dir", os.path.join(d, "out"), "--lang", "en"])
    p = os.path.join(d, "out", "basic.fascon.cpp")
    ok = r.returncode == 0 and os.path.isfile(p) and "fsc_Opt_i32{ .is_some = false, .value = {} }" in open(p, encoding="utf-8").read()
    r2 = run([FASCON, "qemu", src, "--out-dir", os.path.join(d, "q"), "--build-only"])
    ok = ok and r2.returncode == 2 and "--emit-cpp" in r2.stderr
    report(ok, "// fascon-emit: cpp (the same as --emit-cpp; fascon qemu refuses the C++ form)", r.stderr[-300:] + r2.stderr[-300:])

    # 実行層のヘッダーを C++ から（extern "C" の中でも） / the runtime header from C++ (inside extern "C" too)
    d = os.path.join(tmp, "rt-cxx")
    os.makedirs(d, exist_ok=True)
    shutil.copy(os.path.join(ROOT, "runtime", "fascon2_rt.h"), d)
    with open(os.path.join(d, "inc.cpp"), "w", encoding="utf-8") as fh:
        fh.write('#include <cstdio>\nextern "C" {\n#include "fascon2_rt.h"\n}\nint use_rt(void) { f20_slice_t s = { nullptr, 0 }; return (int)s.n + (int)FASCON_PANIC_STALE_ID; }\n')
    bad = []
    for cxx in cxx_list:
        for std in ("c++17", "c++20"):
            for defs in ([], ["-DFASCON2_SMP=1", "-DFASCON2_UNIVERSAL", "-DFASCON2_GENERIC_OS", "-DFASCON2_ID64"], ["-DFASCON2_GPU=1", "-DFASCON2_QPU=1", "-DFASCON2_ACCEL=1", "-DFASCON2_SPE=1", "-DFASCON2_GC=1", "-DFASCON2_FLOAT=1", "-DFASCON2_CRYPTO=1"], ["-DFASCON2_RT_IMPLEMENTATION", "-DFASCON2_HOSTED_MMIO"], ["-DFASCON2_RT_IMPLEMENTATION", "-DFASCON2_FREESTANDING", "-DFASCON2_HEAP_SIZE=64", "-DFASCON2_FRAME_SIZE=64"]):
                r = run([cxx, "-std=" + std, "-Wall", "-Wextra", "-Werror"] + defs + ["-I" + d, "-c", os.path.join(d, "inc.cpp"), "-o", os.devnull])
                if r.returncode != 0:
                    bad.append("%s %s %s: %s" % (os.path.basename(cxx), std, " ".join(defs), r.stderr[:200]))
    report(not bad, "runtime/fascon2_rt.h included inside extern \"C\" from C++ (%s, -std=c++17 / c++20 -Werror, 5 configurations)" % " / ".join(os.path.basename(c) for c in cxx_list), "; ".join(bad))

    # extern "C" のビュー（呼び出しの間だけの &[u8]・&[T; N]・&T と f32 / f64） / views across extern "C"
    vsrc = os.path.join(ROOT, "tests", "cpp_bridge", "views.fsc")
    vexp = open(os.path.join(ROOT, "tests", "cpp_bridge", "views.expected"), encoding="utf-8").read()
    for mode in ("on", "mirrored", "off"):
        out = os.path.join(tmp, "views-" + mode)
        r = run([FASCON, "build", vsrc, "--out-dir", out, "--columns", mode, "--lang", "en"])
        ok = r.returncode == 0
        if ok:
            exe = os.path.join(out, "views")
            r = run([host_cc, "-std=c11", "-O2", "-Wall", "-Wextra", "-Werror", "-DFASCON2_HOSTED_MMIO", "-I" + out, os.path.join(out, "views.fascon.c"), os.path.join(ROOT, "bsp", "host", "fascon2_plat_host.c"), os.path.join(ROOT, "tests", "cpp_bridge", "views.c"), "-lm", "-o", exe])
            ok = r.returncode == 0
            if ok:
                r = run([exe])
                ok = r.returncode == 0 and r.stdout == vexp
        report(ok, "tests/cpp_bridge/views.fsc (views and f32 / f64 across extern \"C\" imports, --columns %s)" % mode, r.stderr[-400:] + r.stdout[-200:])

    # C から公開の関数を呼び戻す（正誤表 6、tests/cpp_bridge/callback_view.fsc・callback_value.fsc）: extern "C" の取り込みは
    # 公開の関数をどれでも呼び戻しうるものとして扱うので、呼び出しのあとは生存の証明が消え、古い Id は 0x000D で止まり
    # （C と C++ の形。値だけの取り込みでは get も None）、fascon stack は C の関数の予算の上に公開の関数のフレームを積む
    # calling back from C (errata item 6, tests/cpp_bridge/callback_view.fsc and callback_value.fsc): an extern "C" import
    # is treated as able to call back any exported function, so after the call the liveness proof expires and the stale Id
    # stops with 0x000D (C and C++ forms; with the import taking values only, get gives None too), and fascon stack stacks
    # the frame of the exported function on top of the budget of the C function
    cside = os.path.join(ROOT, "tests", "cpp_bridge", "callback.c")
    shim = os.path.join(ROOT, "bsp", "host", "fascon2_plat_host.c")
    for stem, cfn in (("callback_view", "c_with_view"), ("callback_value", "c_call_back")):
        csrc = os.path.join(ROOT, "tests", "cpp_bridge", stem + ".fsc")
        cexp = open(os.path.join(ROOT, "tests", "cpp_bridge", stem + ".expected"), encoding="utf-8").read()
        for emit_cpp in (False, True):
            out = os.path.join(tmp, stem + "-" + ("cpp" if emit_cpp else "c"))
            r = run([FASCON, "build", csrc, "--out-dir", out, "--lang", "en"] + (["--emit-cpp"] if emit_cpp else []))
            ok = r.returncode == 0
            exe = os.path.join(out, stem)
            if ok and not emit_cpp:
                r = run([host_cc, "-std=c11", "-O2", "-Wall", "-Wextra", "-Werror", "-DFASCON2_HOSTED_MMIO", "-I" + out, os.path.join(out, stem + ".fascon.c"), shim, cside, "-lm", "-o", exe])
                ok = r.returncode == 0
            elif ok:
                cxx = cxx_list[0]
                steps = [
                    [cxx, "-std=c++17", "-O2", "-Wall", "-Wextra", "-Werror", "-DFASCON2_HOSTED_MMIO", "-I" + out, "-c", os.path.join(out, stem + ".fascon.cpp"), "-o", os.path.join(out, "prog.o")],
                    [host_cc, "-std=c11", "-O2", "-DFASCON2_HOSTED_MMIO", "-I" + out, "-c", shim, "-o", os.path.join(out, "shim.o")],
                    [host_cc, "-std=c11", "-O2", "-Wall", "-Wextra", "-Werror", "-c", cside, "-o", os.path.join(out, "side.o")],
                    [cxx, os.path.join(out, "prog.o"), os.path.join(out, "shim.o"), os.path.join(out, "side.o"), "-lm", "-o", exe],
                ]
                for cmd in steps:
                    r = run(cmd)
                    if r.returncode != 0:
                        ok = False
                        break
            if ok:
                r = run([exe])
                ok = r.returncode == 70 and r.stdout == cexp and "FASCON PANIC 0x000d" in r.stderr
            report(ok, "tests/cpp_bridge/%s.fsc (%s: C calls back an export that frees the row; the proof expires and the stale Id stops with 0x000D)" % (stem, "C++ form" if emit_cpp else "C form"), r.stderr[-400:] + r.stdout[-200:])
        if shutil.which("gcc"):
            r = run([FASCON, "stack", csrc, "--out-dir", os.path.join(tmp, stem + "-stack"), "--lang", "en"])
            ok = r.returncode == 0 and ("%s (512 B) → release_job" % cfn) in r.stdout
            report(ok, "fascon stack tests/cpp_bridge/%s.fsc (the frame of the exported release_job is stacked on top of the budget of %s)" % (stem, cfn), r.stdout[-400:] + r.stderr[-300:])
        else:
            skip("fascon stack tests/cpp_bridge/%s.fsc" % stem, "gcc not found (-fcallgraph-info is GCC-only)")

    # tools/cpp_bridge.py: 例の生成物が最新 / the example outputs are up to date
    ex_dir = os.path.join(ROOT, "examples", "cpp_interop")
    tr_dir = os.path.join(ROOT, "tests", "cpp_bridge")
    r = run([py, os.path.join(ROOT, "tools", "cpp_bridge.py"), os.path.join(ex_dir, "counter.bridge.json"), "--check"])
    r2 = run([py, os.path.join(ROOT, "tools", "cpp_bridge.py"), os.path.join(tr_dir, "tricky.bridge.json"), "--check"])
    report(r.returncode == 0 and r2.returncode == 0, "tools/cpp_bridge.py --check (examples/cpp_interop and tests/cpp_bridge are regenerated byte for byte)", r.stdout + r.stderr[-300:] + r2.stdout + r2.stderr[-300:])
    notes = r2.stderr
    ok = "operators are not bridged" in notes and "returns `const int *`" in notes and "returns `std::string`" in notes and "std::vector<int>" in notes
    report(ok, "tools/cpp_bridge.py notes (operators, raw pointers, std::string, std::vector are left on the C++ side)", notes[-600:])
    # 対象外の形は誤り（ファサードを書く） / out-of-scope shapes are errors (write a facade)
    bad = []
    for cls, want in (("shapes::v2::Box", "class template"), ("shapes::v2::Multi", "multiple inheritance"), ("shapes::v2::VB", "virtual base")):
        dj = os.path.join(tmp, "bridge-bad-%s.json" % cls.split("::")[-1])
        with open(dj, "w", encoding="utf-8") as fh:
            json.dump({"name": "bad", "headers": [os.path.join(tr_dir, "tricky.hpp")], "classes": {cls: {}}}, fh)
        r = run([py, os.path.join(ROOT, "tools", "cpp_bridge.py"), dj, "--out-dir", os.path.join(tmp, "bridge-bad")])
        if r.returncode != 2 or want not in r.stderr:
            bad.append("%s: %s" % (cls, r.stderr[-200:]))
    report(not bad, "tools/cpp_bridge.py refuses out-of-scope classes (unspecialized templates, multiple inheritance, virtual bases)", "; ".join(bad))

    # 例を C の形と C++ の形で作って動かす / build and run the example in the C form and in the C++ form
    def bridge_build(name, src_dir, app, extra_cpp, std, emit_cpp, cxx):
        out = os.path.join(tmp, "bridge-%s-%s-%s-%s" % (name, os.path.basename(cxx), std, "cpp" if emit_cpp else "c"))
        cmd = [FASCON, "build", os.path.join(src_dir, app), "--out-dir", out, "--lang", "en"] + (["--emit-cpp"] if emit_cpp else [])
        r = run(cmd)
        if r.returncode != 0:
            return None, "fascon build: " + r.stderr[-300:]
        objs = []
        stem = stem_of(app)
        if emit_cpp:
            steps = [([cxx, "-std=" + std, "-O2", "-Wall", "-Wextra", "-Werror", "-DFASCON2_HOSTED_MMIO", "-I" + out, "-c", os.path.join(out, stem + ".fascon.cpp")], "app")]
        else:
            steps = [([host_cc, "-std=c11", "-O2", "-Wall", "-Wextra", "-DFASCON2_HOSTED_MMIO", "-I" + out, "-c", os.path.join(out, stem + ".fascon.c")], "app")]
        steps.append(([host_cc, "-std=c11", "-O2", "-DFASCON2_HOSTED_MMIO", "-I" + out, "-c", os.path.join(ROOT, "bsp", "host", "fascon2_plat_host.c")], "host"))
        for k, cpp in enumerate(extra_cpp):
            # 生成したグルーは -Werror、使う側の C++ はふつうの警告 / the generated glue with -Werror, the user C++ with plain warnings
            werr = ["-Werror"] if cpp.endswith("_bridge.cpp") else []
            steps.append(([cxx, "-std=" + std, "-O2", "-Wall", "-Wextra"] + werr + ["-I" + out, "-I" + src_dir, "-c", os.path.join(src_dir, cpp)], "x%d" % k))
        for cmd2, tag in steps:
            o = os.path.join(out, tag + ".o")
            r = run(cmd2 + ["-o", o])
            if r.returncode != 0:
                return None, " ".join(os.path.basename(x) for x in cmd2[:3]) + ": " + r.stderr[-400:]
            objs.append(o)
        exe = os.path.join(out, "app")
        r = run([cxx] + objs + ["-o", exe])
        if r.returncode != 0:
            return None, "link: " + r.stderr[-300:]
        return run([exe]), ""

    want = open(os.path.join(ex_dir, "expected.txt"), encoding="utf-8").read()
    for cxx in cxx_list:
        for emit_cpp in (False, True):
            r, why = bridge_build("counter", ex_dir, "main.fsc", ["counter_bridge.cpp", "counter.cpp"], "c++20", emit_cpp, cxx)
            ok = r is not None and r.returncode == 70 and r.stdout == want and "FASCON PANIC 0x000d" in r.stderr and "stale Id" in r.stderr
            report(ok, "examples/cpp_interop (%s, Fascon as %s, C++ class through tools/cpp_bridge.py; stale Id stops with 0x000D)" % (os.path.basename(cxx), "C++ (--emit-cpp)" if emit_cpp else "C"), why or (r.stdout[-300:] + r.stderr[-300:]))
        # RAII: C++ の形を 1 つの C++ のファイルから #include し、arena_*_alloc / free と seq の関数をインラインで呼ぶ
        # RAII: one C++ file #includes the C++ form and calls arena_*_alloc / free and the seq function inline
        out = os.path.join(tmp, "raii-" + os.path.basename(cxx))
        r = run([FASCON, "build", os.path.join(ex_dir, "raii.fsc"), "--out-dir", out, "--lang", "en"])
        ok = r.returncode == 0 and os.path.isfile(os.path.join(out, "raii.fascon.cpp"))
        why = r.stderr[-300:]
        if ok:
            objs = [os.path.join(out, "host_cpp.o"), os.path.join(out, "shim.o")]
            r = run([cxx, "-std=c++20", "-O2", "-Wall", "-Wextra", "-Werror", "-DFASCON2_HOSTED_MMIO", "-I" + out, "-c", os.path.join(ex_dir, "raii_host.cpp"), "-o", objs[0]])
            r2 = run([host_cc, "-std=c11", "-O2", "-DFASCON2_HOSTED_MMIO", "-I" + out, "-c", os.path.join(ROOT, "bsp", "host", "fascon2_plat_host.c"), "-o", objs[1]])
            r3 = run([cxx] + objs + ["-o", os.path.join(out, "raii")]) if r.returncode == 0 and r2.returncode == 0 else r
            why = r.stderr[-300:] + r2.stderr[-200:] + r3.stderr[-200:]
            ok = r3.returncode == 0
            if ok:
                r = run([os.path.join(out, "raii")])
                ok = r.returncode == 0 and r.stdout == open(os.path.join(ex_dir, "raii.expected"), encoding="utf-8").read()
                why = r.stdout[-300:] + r.stderr[-300:]
        report(ok, "examples/cpp_interop/raii (%s -std=c++20 -Werror: RAII wrappers call the generated arena and seq functions inline)" % os.path.basename(cxx), why)
        r, why = bridge_build("tricky", tr_dir, "tricky_app.fsc", ["tricky_bridge.cpp", "tricky.cpp"], "c++17", True, cxx)
        ok = r is not None and r.returncode == 0 and r.stdout == open(os.path.join(tr_dir, "tricky_app.expected"), encoding="utf-8").read()
        report(ok, "tests/cpp_bridge/tricky (%s -std=c++17: overloaded constructors, default arguments, int &, pointer + length, nested enum)" % os.path.basename(cxx), why or (r.stdout[-300:] + r.stderr[-300:]))

if QEMU:
    # 大きなアリーナ（2 MiB 境界の .fascon_arena）とフレームリージョンを BIOS なしの QEMU で
    # a large arena (the 2 MiB-aligned .fascon_arena) and the frame region on BIOS-less QEMU
    # カーネル拡張: タイマー割り込みによるタスクの切り替え（GICv2 + 仮想タイマー）と閉じた区間
    # kernel extensions: task switching by the timer interrupt (GICv2 + the virtual timer) and closed sections
    for f, expect in (("examples/vruntime_scan.fsc", "1497000\n1494003\n"), ("tests/ok/frame.fsc", None), ("tests/cols/cols.fsc", None), ("tests/ok/kernel_preempt.fsc", None), ("tests/ok/critical.fsc", None), ("tests/ok/smp_basic.fsc", None), ("tests/ok/smp_irq_tasks.fsc", None), ("tests/ok/smp_dma_ring.fsc", None)):
        path = os.path.join(ROOT, f)
        if expect is None:
            expect = open(path[:-4] + ".expected", encoding="utf-8").read()
        out = os.path.join(tmp, "qemu-" + os.path.basename(f))
        r = run([FASCON, "qemu", path, "--out-dir", out, "--timeout", "90"], stdin=subprocess.DEVNULL, timeout=180)
        body = "".join(l + "\n" for l in r.stdout.replace("\r", "").splitlines() if not l.startswith("[bsp]") and not l.startswith("[fascon]") and not l.startswith("generated:"))
        ok = r.returncode == 0 and body == expect and "no 4 KiB pages" in r.stdout
        if f.startswith("examples"):
            ok = ok and "2 MiB aligned" in r.stdout
        report(ok, f + " (QEMU, no BIOS)", r.stdout[-600:] + r.stderr[-300:])

if QEMU:
    # QEMU でだけ動く tests/ok（`// fascon-test: qemu-only`）: ユーザープログラム（<名前>_init.fsc）があれば先に像を作り直し、
    # カーネルを起動して、[bsp] などの行を除いた出力が .expected と一致すること
    # QEMU-only tests/ok (`// fascon-test: qemu-only`): rebuild the user program image first when <name>_init.fsc exists,
    # boot the kernel, and the output without [bsp] lines must match .expected
    for f in qemu_only_ok:
        stem = f[:-4]
        out = os.path.join(tmp, "qemu-ok-" + stem)
        os.makedirs(out, exist_ok=True)
        shutil.copy(os.path.join(ROOT, "tests", "ok", f), out)
        user = os.path.join(ROOT, "tests", "ok", stem + "_init.fsc")
        ok = True
        if os.path.isfile(user):
            shutil.copy(user, out)
            r = run([FASCON, "build", os.path.join(out, stem + "_init.fsc"), "--out", os.path.join(out, stem + "_init.bin"), "--out-dir", os.path.join(out, "u")], stdin=subprocess.DEVNULL, timeout=180)
            ok = r.returncode == 0 and os.path.isfile(os.path.join(out, stem + "_init.bin"))
            report(ok, "ok/%s_init.fsc (user program image for EL0)" % stem, r.stdout[-300:] + r.stderr[-300:])
        if ok:
            r = run([FASCON, "qemu", os.path.join(out, f), "--out-dir", os.path.join(out, "k"), "--timeout", "150"], stdin=subprocess.DEVNULL, timeout=300)
            body = "".join(l + "\n" for l in r.stdout.replace("\r", "").splitlines() if not l.startswith("[bsp]") and not l.startswith("[fascon]") and not l.startswith("generated:") and not l.startswith("[genos]"))
            expect = open(os.path.join(ROOT, "tests", "ok", stem + ".expected"), encoding="utf-8").read()
            report(r.returncode == 0 and body == expect, "ok/%s (QEMU)" % f, r.stdout[-900:] + r.stderr[-300:])

if QEMU:
    # カーネル拡張 Step 2: virtio-blk + ブロックキャッシュ + ファイル。同じディスク像で 2 回起動し、2 回目に 1 回目の内容が
    # 残っていること（formatted → mounted、boots=1 → boots=2）
    # kernel extensions step 2: virtio-blk + block cache + files. Boot twice on the same disk image; the second boot must
    # find what the first one wrote (formatted → mounted, boots=1 → boots=2)
    disk = os.path.join(tmp, "storage-disk.img")
    with open(disk, "wb") as fh:
        fh.write(b"\0" * (512 * 128))
    outs = []
    for k in (1, 2):
        out = os.path.join(tmp, "qemu-storage-%d" % k)
        r = run([FASCON, "qemu", os.path.join(ROOT, "examples", "kernel_storage.fsc"), "--disk", disk, "--out-dir", out, "--timeout", "90"], stdin=subprocess.DEVNULL, timeout=180)
        outs.append(r.stdout.replace("\r", ""))
    ok = "formatted a new disk" in outs[0] and "boots=1\n" in outs[0] and "mounted: files=2" in outs[1] and "boots=2\n" in outs[1]
    ok = ok and all("pattern.bin: 700 bytes written and read back" in o and "errors: 0" in o for o in outs)
    report(ok, "examples/kernel_storage.fsc (QEMU AArch64, virtio-blk: persistent across two boots)", outs[0][-300:] + outs[1][-300:])

if QEMU:
    # カーネル拡張 Step 3: virtio-net。相手役（tests/net_peer.py）が UDP で生の Ethernet フレームを流し、ARP 応答と
    # ICMP エコー応答 3 つ（32・301・1400 バイト）の中身とチェックサムを確かめる
    # kernel extensions step 3: virtio-net. The peer (tests/net_peer.py) exchanges raw Ethernet frames over UDP and checks
    # the ARP reply and three ICMP echo replies (32, 301 and 1400 bytes): contents and checksums
    out = os.path.join(tmp, "qemu-net")
    r = run([sys.executable, os.path.join(ROOT, "tests", "net_peer.py"), FASCON, os.path.join(ROOT, "examples", "kernel_net.fsc"), "--out-dir", out], stdin=subprocess.DEVNULL, timeout=240)
    ok = r.returncode == 0 and "ARP reply: 10.0.2.15 is at 52:54:00:12:34:56" in r.stdout and "echo replies=3 dropped=0" in r.stdout and r.stdout.count("returned intact, checksums valid") == 3
    report(ok, "examples/kernel_net.fsc (QEMU AArch64, virtio-net: ARP + 3 ICMP echo replies, zero copy)", r.stdout[-500:] + r.stderr[-300:])

    # generic-os の QEMU BSP: 守りページ・PAN/LDTR と例外表・PAC/BTI・W^X・装置の高位の写し・アリーナの伸長・SGI の TLB 撃ち落とし
    # the generic-os QEMU BSP: guard pages, PAN/LDTR and the exception table, PAC/BTI, W^X, the device mirror, arena growth,
    # SGI TLB shootdown
    out = os.path.join(tmp, "qemu-genos")
    r = run([FASCON, "qemu", os.path.join(ROOT, "examples", "genos_qemu.fsc"), "--out-dir", out, "--timeout", "120"], stdin=subprocess.DEVNULL, timeout=240)
    o = r.stdout
    ok = r.returncode == 0 and "FASCON-GENOS-QEMU-OK" in o and "PAN on, PAC on, BTI on" in o and "self-test: exception-table fixup on the null guard ok, PAN: EL1 load of a user page blocked, LDTRB/STTRB ok" in o and "shootdown IPIs 1 (served 1)" in o and " 0 shared pages" in o
    report(ok, "examples/genos_qemu.fsc (QEMU generic-os: guard, PAN/LDTR, PAC/BTI, W^X, MMIO mirror, arena grow, SGI shootdown)", o[-900:] + r.stderr[-300:])
    out = os.path.join(tmp, "qemu-genos-guard")
    r = run([FASCON, "qemu", os.path.join(ROOT, "tests", "qemu", "genos_guard.fsc"), "--out-dir", out, "--timeout", "90"], stdin=subprocess.DEVNULL, timeout=180)
    report(r.returncode == 70 and "GUARD: kernel stack overflow into a guard page" in r.stdout and "UNREACHABLE" not in r.stdout, "tests/qemu/genos_guard.fsc (generic-os guard page: stack overflow caught, exit 70)", r.stdout[-500:])
    # fascon-gc を QEMU で: 単一コア（古典）と generic-os の共有 gc_arena（4 コア） / fascon-gc on QEMU: single core and shared (4 cores)
    for f in ("gc_basic.fsc", "gc_own_promote.fsc", "gc_shared.fsc", "gc_temp_roots.fsc", "gc_chan_roots.fsc", "gc_local_own_roots.fsc", "gc_shared_own.fsc"):
        out = os.path.join(tmp, "qemu-" + f)
        r = run([FASCON, "qemu", os.path.join(ROOT, "tests", "ok", f), "--out-dir", out, "--timeout", "120"], stdin=subprocess.DEVNULL, timeout=240)
        exp = open(os.path.join(ROOT, "tests", "ok", f[:-4] + ".expected"), encoding="utf-8").read().split()
        got = [l for l in r.stdout.split() if not l.startswith("[")]
        report(r.returncode == 0 and all(x in r.stdout for x in exp) and "exit code 0" in r.stdout, "tests/ok/" + f + " (QEMU)", r.stdout[-500:])
    # パニック時の全コア停止: CPU0 がパニックすると SGI 2 がロックにもコンソールにも触れずに回り続ける 3 つのコアを止める
    # the all-core stop on panic: when CPU0 panics, SGI 2 stops three cores that spin without touching locks or the console
    out = os.path.join(tmp, "qemu-panic-broadcast")
    r = run([FASCON, "qemu", os.path.join(ROOT, "tests", "qemu", "smp_panic_broadcast.fsc"), "--out-dir", out, "--timeout", "90"], stdin=subprocess.DEVNULL, timeout=180)
    report(r.returncode == 70 and "FASCON PANIC 0x000e" in r.stdout and "panic broadcast (SGI 2): 3 other core(s) stopped" in r.stdout and "UNREACHABLE" not in r.stdout, "tests/qemu/smp_panic_broadcast.fsc (QEMU -smp 4: panic stops every other core by SGI, exit 70)", r.stdout[-500:])
    # コアが出力の最中（コンソールのロックを持っている）でもパニックの報告が出て、全コアが止まったと数えられること
    # the panic report appears and every core is counted as stopped even while cores are printing (holding the console lock)
    out = os.path.join(tmp, "qemu-panic-console")
    r = run([FASCON, "qemu", os.path.join(ROOT, "tests", "qemu", "smp_panic_console.fsc"), "--out-dir", out, "--timeout", "90"], stdin=subprocess.DEVNULL, timeout=180)
    o = r.stdout.replace("\r", "")
    report(r.returncode == 70 and "FASCON PANIC 0x000e" in o and "panic broadcast (SGI 2): 3 other core(s) stopped" in o and "UNREACHABLE" not in o, "tests/qemu/smp_panic_console.fsc (QEMU -smp 4: panic while cores print, 3 cores stopped, exit 70)", o[-500:])

    # 暗号を QEMU の BSP で: 既知解（乱数なし）、乱数源のある CPU（generic-os の -cpu max: RNDR）での API の往復、乱数源の
    # ない CPU（cortex-a72）では random_bytes が EIO を返すだけで止まらないこと
    # cryptography on the QEMU BSP: the known answers (no random bytes), the API round trips on a CPU with a random source
    # (generic-os, -cpu max: RNDR), and on a CPU without one (cortex-a72) random_bytes returns EIO without stopping
    def qbody(text):
        return "".join(l + "\n" for l in text.replace("\r", "").splitlines() if not l.startswith("[") and not l.startswith("generated:"))
    api_expect = open(os.path.join(ROOT, "tests", "ok", "crypto_api.expected"), encoding="utf-8").read()
    no_rng = "".join((l.rsplit(" ", 1)[0] + " error 5\n") if not l.startswith(("select", "ct_eq")) else l + "\n" for l in api_expect.splitlines())
    for f, extra, expect, what in (
        ("crypto_kat.fsc", [], open(os.path.join(ROOT, "tests", "ok", "crypto_kat.expected"), encoding="utf-8").read(), "QEMU AArch64, no BIOS: official vectors"),
        ("crypto_api.fsc", ["--target", "generic-os"], api_expect, "QEMU AArch64 generic-os, -cpu max: random_bytes through RNDR"),
        ("crypto_api.fsc", [], no_rng, "QEMU AArch64 cortex-a72 without RNDR: random_bytes is EIO, no stop"),
    ):
        out = os.path.join(tmp, "qemu-%s-%s" % (f, "-".join(extra) or "classic"))
        r = run([FASCON, "qemu", os.path.join(ROOT, "tests", "ok", f), "--out-dir", out, "--timeout", "200"] + extra, stdin=subprocess.DEVNULL, timeout=400)
        report(r.returncode == 0 and qbody(r.stdout) == expect, "tests/ok/%s (%s)" % (f, what), r.stdout[-600:] + r.stderr[-300:])

if QEMU and shutil.which("qemu-system-x86_64"):
    # x86_64 の仮想 BIOS（QEMU pc）でのカーネル: AArch64 と同じ抽象プラットフォーム API を、LAPIC タイマー（irq 27）・HPET・
    # INIT-SIPI-SIPI・FS の土台の TLS・CR3 ごとのアドレス空間・Ring 3・int $0x80・SMAP の写し・IPI の撃ち落とし・NMI で実装した
    # BSP で、同じソースが同じ出力になること（timer_freq の値だけは機械の時計: QEMU virt 62.5 MHz / QEMU pc の HPET 100 MHz）
    # kernels on the x86_64 virtual BIOS (QEMU pc): the BSP implements the same abstract platform API as AArch64 with the
    # LAPIC timer (irq 27), the HPET, INIT-SIPI-SIPI, TLS through the FS base, per-CR3 address spaces, ring 3, int $0x80,
    # SMAP copies, IPI shootdowns and NMIs; the same source prints the same output (only timer_freq is the clock of the
    # machine: 62.5 MHz on QEMU virt, the 100 MHz HPET on QEMU pc)
    def x86_body(text):
        return "".join(l + "\n" for l in text.replace("\r", "").splitlines() if not l.startswith("[bsp]") and not l.startswith("[fascon]") and not l.startswith("generated:"))
    for f in ("kernel_preempt.fsc", "critical.fsc", "smp_basic.fsc", "smp_irq_tasks.fsc", "smp_dma_ring.fsc", "gc_basic.fsc", "gc_own_promote.fsc", "gc_temp_roots.fsc", "gc_chan_roots.fsc", "gc_shared.fsc", "gc_local_own_roots.fsc", "gc_shared_own.fsc", "crypto_api.fsc", "crypto_kat.fsc"):
        out = os.path.join(tmp, "qemu-x86-" + f)
        r = run([FASCON, "qemu", os.path.join(ROOT, "tests", "ok", f), "--target", "x86_64", "--out-dir", out, "--timeout", "150"], stdin=subprocess.DEVNULL, timeout=300)
        expect = open(os.path.join(ROOT, "tests", "ok", f[:-4] + ".expected"), encoding="utf-8").read().replace("62500000\n", "100000000\n")
        ok = r.returncode == 0 and x86_body(r.stdout) == expect and "Fascon virtual BIOS" in r.stdout
        report(ok, "tests/ok/%s (QEMU x86_64, Fascon virtual BIOS%s)" % (f, ", -smp 4" if "4 cores online" in r.stdout else ""), r.stdout[-600:] + r.stderr[-300:])
    # Ring 3 のユーザープロセス: ユーザープログラムを --target x86_64 で作り直し（ABI は AArch64 の版と同じカーネルの宣言）、
    # 4 コア × Ring 3 × 4 KiB の要求時ページング × TOCTOU なしのシステムコール × 敵対的なプログラム
    # ring 3 user processes: rebuild the user program with --target x86_64 (its ABI is the same kernel declarations as the
    # AArch64 version), then 4 cores × ring 3 × 4 KiB demand paging × TOCTOU-free system calls × a hostile program
    out = os.path.join(tmp, "qemu-x86-user")
    os.makedirs(out, exist_ok=True)
    for f in ("tests/ok/smp_preempt_user.fsc", "tests/ok/smp_preempt_user_init.fsc", "tests/qemu/smp_preempt_user_x86.fsc"):
        shutil.copy(os.path.join(ROOT, f), out)
    img = os.path.join(out, "smp_preempt_user_x86_init.bin")
    r = run([FASCON, "build", os.path.join(out, "smp_preempt_user_init.fsc"), "--target", "x86_64", "--out", img, "--out-dir", os.path.join(out, "u")], stdin=subprocess.DEVNULL, timeout=180)
    ok = r.returncode == 0 and os.path.isfile(img)
    if ok:
        ok = open(img, "rb").read() == open(os.path.join(ROOT, "tests", "qemu", "smp_preempt_user_x86_init.bin"), "rb").read()
    report(ok, "ok/smp_preempt_user_init.fsc --target x86_64 (ring 3 image, identical to tests/qemu/smp_preempt_user_x86_init.bin)", r.stdout[-300:] + r.stderr[-300:])
    if ok:
        r = run([FASCON, "qemu", os.path.join(out, "smp_preempt_user_x86.fsc"), "--target", "x86_64", "--out-dir", os.path.join(out, "k"), "--timeout", "200"], stdin=subprocess.DEVNULL, timeout=300)
        expect = open(os.path.join(ROOT, "tests", "qemu", "smp_preempt_user_x86.expected"), encoding="utf-8").read()
        ok = r.returncode == 0 and x86_body(r.stdout) == expect and "IPI 0xf0 answered by 3 of 3" in r.stdout
        report(ok, "tests/qemu/smp_preempt_user_x86.fsc (QEMU pc -smp 4: ring 3 processes, demand paging, per-task CR3, TOCTOU-free syscalls, IPI shootdown)", r.stdout[-900:] + r.stderr[-300:])
    # パニック時の全コア停止（NMI）: 回り続けるコアと、出力の最中のコア / the all-core stop on panic (NMI): spinning cores
    # and cores in the middle of printing
    for f in ("smp_panic_broadcast.fsc", "smp_panic_console.fsc"):
        out = os.path.join(tmp, "qemu-x86-" + f)
        r = run([FASCON, "qemu", os.path.join(ROOT, "tests", "qemu", f), "--target", "x86_64", "--out-dir", out, "--timeout", "90"], stdin=subprocess.DEVNULL, timeout=180)
        o = r.stdout.replace("\r", "")
        report(r.returncode == 70 and "FASCON PANIC 0x000e" in o and "panic broadcast (NMI IPI): 3 other core(s) stopped" in o and "UNREACHABLE" not in o, "tests/qemu/%s (QEMU pc -smp 4: panic stops every other core by NMI, exit 70)" % f, o[-500:])
    # ボードのパッケージ（board.toml + 汎用 BSP）: Raspberry Pi 3（スピンテーブル・メールボックス・非一貫 DMA）と QEMU virt（PSCI）
    # board packages (board.toml + the generic BSP): Raspberry Pi 3 (spin table, mailbox, non-coherent DMA) and QEMU virt (PSCI)
    for board, f, marks in (
        ("raspberrypi3b", "rpi3_hello.fsc", ["SMP: 4 core(s) online (spin-table)", "board revision 0xa02082", "squares from 3 cores 50", "FASCON-RPI3-OK"]),
        ("raspberrypi3b", "hal_hello.fsc", ["SMP: 4 core(s) online (spin-table)", "2997000", "FASCON-BOARD-OK"]),
        ("qemu-virt-generic", "hal_hello.fsc", ["SMP: 4 core(s) online (psci-hvc)", "2997000", "FASCON-BOARD-OK"]),
    ):
        out = os.path.join(tmp, "board-" + board + "-" + f)
        r = run([FASCON, "qemu", "--board", board, os.path.join(ROOT, "tests", "board", f), "--out-dir", out], stdin=subprocess.DEVNULL, timeout=180, cwd=ROOT)
        report(r.returncode == 0 and all(m in r.stdout for m in marks), "tests/board/%s (--board %s on QEMU)" % (f, board), r.stdout[-600:] + r.stderr[-300:])
    # RISC-V64 のボードのパッケージ（M モード・4 ハート・ns16550）を QEMU virt で起動（qemu-system-riscv64 があるとき）
    # the RISC-V64 board package (M-mode, 4 harts, ns16550) booted on QEMU virt (when qemu-system-riscv64 is installed)
    if shutil.which("qemu-system-riscv64"):
        out = os.path.join(tmp, "board-riscv64")
        r = run([FASCON, "qemu", "--board", "qemu-virt-riscv64", os.path.join(ROOT, "tests", "board", "hal_hello.fsc"), "--out-dir", out, "--timeout", "90"], stdin=subprocess.DEVNULL, timeout=180, cwd=ROOT)
        report(r.returncode == 0 and "4 hart(s) online" in r.stdout and "2997000" in r.stdout and "FASCON-BOARD-OK" in r.stdout, "tests/board/hal_hello.fsc (--board qemu-virt-riscv64 on QEMU: RISC-V M-mode, 4 harts)", r.stdout[-600:] + r.stderr[-300:])

    # SMP 拡張: 4 コア（-smp 4）。コアごとのアリーナ・チャネルでの own の受け渡し・共有アリーナ・別のコアでの解放
    # the SMP extension: four cores (-smp 4): per-core arenas, own values through channels, shared arenas, cross-core frees
    out = os.path.join(tmp, "qemu-smp")
    r = run([FASCON, "qemu", os.path.join(ROOT, "examples", "smp_kernel.fsc"), "--out-dir", out, "--timeout", "120"], stdin=subprocess.DEVNULL, timeout=240)
    o = r.stdout
    ok = r.returncode == 0 and "FASCON-SMP-OK" in o and "SMP: 4 cores online (PSCI CPU_ON via HVC)" in o and "-smp 4" in (o + r.stderr) and "jobs 48, workers done 3, checksum 42336 (expected 42336)" in o and "own blocks still live: 0" in o
    report(ok, "examples/smp_kernel.fsc (QEMU AArch64 -smp 4: per-core arenas, chan, shared arena, remote frees)", o[-700:] + r.stderr[-300:])

    # カーネル拡張 Step 4: ユーザー空間。ユーザープログラム（EL0）の像を作り直し、カーネルを起動する: 4 つの EL0 タスク
    # （タイマーで切り替わる）、境界の検証（-14）、ユーザーのパニック（exit 70）、不正な命令（trap）、カーネルは止まらない
    # kernel extensions step 4: user space. Rebuild the user program (EL0) image and boot the kernel: 4 EL0 tasks
    # preempted by the timer, boundary checks (-14), user panics (exit 70), a faulting instruction (trap); the kernel
    # keeps running
    out = os.path.join(tmp, "qemu-user")
    os.makedirs(out, exist_ok=True)
    for n in ("kernel_user.fsc", "user_init.fsc"):
        shutil.copy(os.path.join(ROOT, "examples", n), out)
    r = run([FASCON, "build", os.path.join(out, "user_init.fsc"), "--out", os.path.join(out, "user_init.bin"), "--out-dir", os.path.join(out, "u")], stdin=subprocess.DEVNULL, timeout=180)
    ok = r.returncode == 0 and os.path.isfile(os.path.join(out, "user_init.bin"))
    report(ok, "examples/user_init.fsc (user program image for EL0, ABI from kernel_user.fsc)", r.stdout[-300:] + r.stderr[-300:])
    r = run([FASCON, "qemu", os.path.join(out, "kernel_user.fsc"), "--out-dir", os.path.join(out, "k"), "--timeout", "120"], stdin=subprocess.DEVNULL, timeout=240)
    o = r.stdout
    ok = r.returncode == 0 and "FASCON-USER-OK" in o and o.count("hello from EL0, list sum = 1275") == 3 and "pid 1 exit 0" in o and "pid 2 exit 70" in o and "pid 3 exit 70" in o and "pid 4 fault: class 0x0" in o and "pc 0x38" in o
    ok = ok and "USER PANIC 0x0000000b" in o and "USER PANIC 0x0000000d" in o and not re.search(r"preempted 0 times", o)
    report(ok, "examples/kernel_user.fsc (QEMU AArch64, EL0: 4 user tasks, syscalls, boundary checks, trap, preemption)", o[-700:] + r.stderr[-300:])
    r = run([FASCON, "qemu", os.path.join(ROOT, "docs", "kernel-design", "step4_userspace.fsc"), "--out-dir", os.path.join(out, "s"), "--timeout", "60"], stdin=subprocess.DEVNULL, timeout=180)
    report(r.returncode == 0 and "hello from EL0" in r.stdout, "docs/kernel-design/step4_userspace.fsc (QEMU AArch64, EL0)", r.stdout[-400:] + r.stderr[-300:])

# マルチアーキテクチャ: 生成 C は特定の CPU の命令を含まず、fascon_plat_* の抽象 API だけを呼ぶ。移植用の参照プラットフォーム層
# （bsp/portable-stub/）と一緒に ARMv7・MIPS64・RISC-V64・AArch64・x86_64 向けに -Werror で翻訳し、ld.lld でリンクする
# multi-architecture: generated C holds no CPU-specific instruction and calls only the abstract fascon_plat_* API; compile it
# with -Werror for ARMv7, MIPS64, RISC-V64, AArch64 and x86_64 together with the reference platform layer
# (bsp/portable-stub/) and link it with ld.lld
if shutil.which("clang") and shutil.which("ld.lld"):
    r = run([sys.executable, os.path.join(ROOT, "tools", "cross_check.py"), FASCON], timeout=1200)
    oks = r.stdout.count("\nOK ") + (1 if r.stdout.startswith("OK ") else 0)
    report(r.returncode == 0 and "0 failure(s)" in r.stdout, "tools/cross_check.py (generated C on armv7 / mips64 / riscv64 / aarch64 / x86_64 with -Werror, linked: %d builds)" % oks, r.stdout[-1500:])

# ───── catch_fault の局所回復（2026-12） / catch_fault local recovery (December 2026) ─────
# 構文は増やさない（lexer / parser / ast は同じ）。catch_fault の区間が bump_arena・フレームリージョン・own を確保していれば、
# 生成 C は入口で印を取り、ラッチの立った出口で O(1) で巻き戻す（例外表も巻き戻しの探索も無い）。エラーの道でも own と
# 移動しかできないハンドルを捨て、弱シンボルの監視フック fascon_plat_fault_recovered を呼ぶ（未定義なら何もしない）。
# critical の中・critical から呼ばれる関数・shared アリーナへ書く区間は F3107（tests/err）。巻き戻すもののない既存の
# catch_fault の C は 1 バイトも変わらない（tools/compare_c.py）
# no new syntax (lexer / parser / ast unchanged). When a catch_fault section allocates from a bump_arena, the frame region
# or own, the generated C takes marks at entry and rolls them back in O(1) at an exit with the latch set (no exception
# tables, no unwinding search). The error path drops own values and move-only handles too and calls the weak monitoring
# hook fascon_plat_fault_recovered (a no-op unless defined). Sections inside critical, functions called from critical and
# sections writing shared arenas are F3107 (tests/err). The C of existing catch_fault sections with nothing to roll back
# stays byte-identical (tools/compare_c.py)
REC_OK = ["catch_recover", "catch_hook"]
rec_gen = {}
for stem in REC_OK + ["tsoa_life", "universal_lang"]:
    o = os.path.join(tmp, "rec-gen-" + stem)
    r = run([FASCON, "build", os.path.join(ROOT, "tests", "ok", stem + ".fsc"), "--out-dir", o, "--lang", "en", "--engine", "1"])
    rec_gen[stem] = (o, open(os.path.join(o, stem + ".fascon.c"), encoding="utf-8").read() if r.returncode == 0 else "")
bad = []
for stem in REC_OK:
    gen = rec_gen[stem][1]
    if not gen:
        bad.append(stem + ": no C")
        continue
    for want in ("#define FASCON2_FAULT_RECOVERY 1", "f20_bump_rollback(&arena_scratch.st.top, _fc", "f20_fault_recovered(\"" + stem + ".fsc:", "const uint32_t _fc"):
        if want not in gen:
            bad.append("%s lacks %s" % (stem, want))
    hit = [w for w in BANNED_C + (r"\bsetjmp\b", r"\blongjmp\b", r"\b_Unwind_", r"\b__cxa_", r"\b__try\b", r"\bmalloc\s*\(") if re.search(w, c_code_only(gen))]
    if hit:
        bad.append("%s uses %s" % (stem, hit))
if "fascon_frame_release(_fc" not in rec_gen["catch_recover"][1] or "uint8_t *const _fc" not in rec_gen["catch_recover"][1]:
    bad.append("catch_recover: no frame mark / release")
for stem in ("tsoa_life", "universal_lang"):
    if not rec_gen[stem][1] or "FASCON2_FAULT_RECOVERY" in rec_gen[stem][1] or "f20_fault_recovered" in rec_gen[stem][1]:
        bad.append("%s: catch_fault with nothing to roll back must not change" % stem)
report(not bad, "catch_fault local recovery: entry marks and O(1) rollback in the generated C (bump top, frame top, drops on the error path, weak hook), no setjmp / unwinding / malloc; unchanged sections with nothing to roll back", "; ".join(bad))
# fascon regions: 巻き戻すリージョンを区間ごとに / fascon regions: the regions rolled back, per section
r1 = run([FASCON, "regions", os.path.join(ROOT, "tests", "ok", "catch_recover.fsc"), "--lang", "en"])
r2 = run([FASCON, "regions", os.path.join(ROOT, "tests", "ok", "catch_hook.fsc"), "--lang", "en"])
r3 = run([FASCON, "regions", os.path.join(ROOT, "tests", "ok", "catch_hook.fsc"), "--lang", "ja"])
lines = [
    (r1, "catch_fault  fn main  line 51  → bump_arena `scratch` top back to its entry mark (one store); the frame-region top back to its entry mark; dropped on the error path too: f: own [u64; 32], h: own [u8; 64]; 1 temporary not yet handed to a call dropped too; monitoring hook fascon_plat_fault_recovered (weak symbol; a no-op unless defined)"),
    (r1, "catch_fault  fn main  line 84  → bump_arena `scratch` top back to its entry mark (one store); monitoring hook fascon_plat_fault_recovered"),
    (r2, "catch_fault  fn main  line 17  → bump_arena `scratch` top back to its entry mark (one store); the frame-region top back to its entry mark; dropped on the error path too: o: own [u8; 32]"),
    (r2, "catch_fault  fn main  line 28  → nothing to roll back"),
    (r3, "catch_fault  fn main  行 17  → bump_arena `scratch` の先頭を入口の印へ（1 回の格納）"),
]
missing = [x for (rr, x) in lines if x not in rr.stdout]
report(all(rr.returncode == 0 for rr in (r1, r2, r3)) and not missing, "catch_fault local recovery in fascon regions (bump / frame marks, drops on the error path, the hook; sections with nothing to roll back)", "missing: %s" % missing)
# ASan + UBSan + LeakSanitizer（gcc / clang）: 回復のあとも漏れも二重の解放も無い。-Wall -Wextra -Werror も
# ASan + UBSan + LeakSanitizer (gcc / clang): no leak and no double free after recoveries; -Wall -Wextra -Werror too
if have_cc:
    bad = []
    werr = ["-Wall", "-Wextra", "-Werror", "-Werror=int-conversion", "-Werror=incompatible-pointer-types", "-Wno-missing-braces"]
    for cc_ in [c for c in ("gcc", "clang") if shutil.which(c)]:
        for stem in REC_OK:
            o, gen = rec_gen[stem]
            if not gen:
                continue
            cfile = os.path.join(o, stem + ".fascon.c")
            defs = [l.split()[1] for l in gen.split("\n")[:80] if l.startswith("#define FASCON2_") and l.split()[1] != "FASCON2_RT_IMPLEMENTATION"]
            side = [os.path.join(ROOT, "tests", "ok", stem + ".fault.c")] if os.path.isfile(os.path.join(ROOT, "tests", "ok", stem + ".fault.c")) else []
            want = open(os.path.join(ROOT, "tests", "ok", stem + ".expected"), encoding="utf-8").read()
            for tag, flags in (("werror", ["-O2"] + werr), ("asan", ["-O1", "-g", "-fsanitize=address,undefined", "-fno-sanitize-recover=all"])):
                exe = os.path.join(o, "a-%s-%s" % (cc_, tag))
                rr = run([cc_, "-std=c11", "-pthread", "-DFASCON2_HOSTED_MMIO"] + ["-D%s=1" % d for d in defs] + ["-I" + o, cfile, os.path.join(ROOT, "bsp", "host", "fascon2_plat_host.c")] + side + ["-o", exe, "-ldl"] + flags)
                if rr.returncode != 0:
                    if tag == "asan" and any(x in rr.stderr for x in ("sanitize", "asan", "libclang_rt")):
                        continue
                    bad.append("%s %s %s cc: %s" % (cc_, tag, stem, rr.stderr[-300:]))
                    continue
                env = dict(os.environ)
                env["ASAN_OPTIONS"] = "detect_leaks=1"
                rr = run([exe], env=env, timeout=300)
                if rr.returncode != 0 or rr.stdout != want or "Sanitizer" in rr.stderr or "runtime error" in rr.stderr:
                    bad.append("%s %s %s: rc=%d %s %s" % (cc_, tag, stem, rr.returncode, rr.stdout[-200:], rr.stderr[-300:]))
    # 弱シンボルの既定: 隣の .fault.c が無ければフックは何もしない（同じ結果、フックの行なし） / the weak default: without
    # the .fault.c next to it the hook does nothing (the same results, no hook line)
    o, gen = rec_gen["catch_hook"]
    if gen:
        cfile = os.path.join(o, "catch_hook.fascon.c")
        defs = [l.split()[1] for l in gen.split("\n")[:80] if l.startswith("#define FASCON2_") and l.split()[1] != "FASCON2_RT_IMPLEMENTATION"]
        cc_ = shutil.which("cc") or shutil.which("gcc") or shutil.which("clang")
        exe = os.path.join(o, "a-weak")
        rr = run([cc_, "-std=c11", "-O2", "-pthread", "-DFASCON2_HOSTED_MMIO"] + ["-D%s=1" % d for d in defs] + ["-I" + o, cfile, os.path.join(ROOT, "bsp", "host", "fascon2_plat_host.c"), "-o", exe, "-ldl"])
        rr = run([exe]) if rr.returncode == 0 else rr
        if rr.returncode != 0 or rr.stdout != "6\n0\n":
            bad.append("weak default: rc=%d %s %s" % (rr.returncode, rr.stdout[-200:], rr.stderr[-300:]))
    report(not bad, "catch_fault local recovery under ASan + UBSan + LeakSanitizer and -Wall -Wextra -Werror (gcc / clang; no leak, no double free, top back to its mark; the weak hook is a no-op without <name>.fault.c)", "; ".join(bad))
    # 公開ヘッダ include/fascon_fault_hook.h と実行層は同じ: どちらを先に取り込んでも -Werror で通る（C11 と C++17）
    # the public header include/fascon_fault_hook.h agrees with the runtime: either include order passes -Werror (C11 and C++17)
    bad = []
    for order in (("hook", "rt"), ("rt", "hook")):
        src = "".join('#include "fascon_fault_hook.h"\n' if x == "hook" else "#define FASCON2_FAULT_RECOVERY 1\n#include \"fascon2_rt.h\"\n" for x in order)
        src += "void fascon_plat_fault_recovered(const fascon_fault_recovery_t *info) { (void)info; }\nint main(void) { fascon_fault_recovery_t r; r.size = (uint32_t)sizeof r; r.flags = FASCON_RECOVER_BUMP | FASCON_RECOVER_FRAME | FASCON_RECOVER_DROPS; r.err = 116; r.site = \"x\"; r.flt = 1u; r.bump_slots = 2u; fascon_plat_fault_recovered(&r); return (int)r.flags - 7; }\n"
        d_ = tempfile.mkdtemp(prefix="hookabi-", dir=tmp)
        with open(os.path.join(d_, "a.c"), "w") as fh:
            fh.write(src)
        cc_ = shutil.which("cc") or shutil.which("gcc") or shutil.which("clang")
        rr = run([cc_, "-std=c11", "-Wall", "-Wextra", "-Werror", "-I", os.path.join(ROOT, "include"), "-I", os.path.join(ROOT, "runtime"), os.path.join(d_, "a.c"), "-o", os.path.join(d_, "a")])
        if rr.returncode != 0 or run([os.path.join(d_, "a")]).returncode != 0:
            bad.append("%s: %s" % ("/".join(order), rr.stderr[-300:]))
    if shutil.which("g++"):
        d_ = tempfile.mkdtemp(prefix="hookabi-cxx-", dir=tmp)
        with open(os.path.join(d_, "a.cc"), "w") as fh:
            fh.write('#include "fascon_fault_hook.h"\nextern "C" void fascon_plat_fault_recovered(const fascon_fault_recovery_t *info) { (void)info; }\nint main() { fascon_fault_recovery_t r{}; r.size = sizeof r; fascon_plat_fault_recovered(&r); return (int)FASCON_RECOVER_DROPS - 4; }\n')
        rr = run(["g++", "-std=c++17", "-Wall", "-Wextra", "-Werror", "-I", os.path.join(ROOT, "include"), os.path.join(d_, "a.cc"), "-o", os.path.join(d_, "a")])
        if rr.returncode != 0 or run([os.path.join(d_, "a")]).returncode != 0:
            bad.append("c++: " + rr.stderr[-300:])
    report(not bad, "include/fascon_fault_hook.h (the public monitoring-hook header agrees with the runtime: both include orders, C11 and C++17)", "; ".join(bad))
    # 列の 3 つの形（on / mirrored / off）と --emit-cpp でも同じ結果 / the same results with the three column forms (on /
    # mirrored / off) and --emit-cpp
    bad = []
    for extra in (["--columns", "mirrored"], ["--columns", "off"], ["--emit-cpp"]):
        if extra == ["--emit-cpp"] and not (shutil.which("c++") or shutil.which("g++") or shutil.which("clang++")):
            continue
        for stem in REC_OK:
            rr = run([FASCON, "run", os.path.join(ROOT, "tests", "ok", stem + ".fsc"), "--out-dir", os.path.join(tmp, "rec-%s-%s" % (stem, extra[-1])), "--lang", "en"] + extra)
            if rr.returncode != 0 or rr.stdout != open(os.path.join(ROOT, "tests", "ok", stem + ".expected"), encoding="utf-8").read():
                bad.append("%s %s: rc=%d %s %s" % (stem, " ".join(extra), rr.returncode, rr.stdout[-200:], rr.stderr[-300:]))
    report(not bad, "catch_fault local recovery with --columns mirrored / off and --emit-cpp (the same results)", "; ".join(bad))
    # examples/fault_recovery.fsc と fault_recovery.fault.c（監視フックの例）: -Wall -Wextra -Werror（gcc / clang）とフックの数え方
    # examples/fault_recovery.fsc and fault_recovery.fault.c (the monitoring-hook example): -Wall -Wextra -Werror (gcc / clang)
    # and what the hook counts
    bad = []
    src = os.path.join(ROOT, "examples", "fault_recovery.fsc")
    o = os.path.join(tmp, "rec-example")
    r = run([FASCON, "build", src, "--out-dir", o, "--lang", "en", "--engine", "1"])
    cfile = os.path.join(o, "fault_recovery.fascon.c")
    gen = open(cfile, encoding="utf-8").read() if r.returncode == 0 else ""
    defs = [l.split()[1] for l in gen.split("\n")[:80] if l.startswith("#define FASCON2_") and l.split()[1] != "FASCON2_RT_IMPLEMENTATION"]
    for cc_ in [c for c in ("gcc", "clang") if shutil.which(c)]:
        exe = os.path.join(o, "a-" + cc_)
        rr = run([cc_, "-std=c11", "-O2", "-pthread", "-DFASCON2_HOSTED_MMIO", "-Wall", "-Wextra", "-Werror", "-Wno-missing-braces"] + ["-D%s=1" % d for d in defs] + ["-I" + o, cfile, os.path.join(ROOT, "bsp", "host", "fascon2_plat_host.c"), os.path.join(ROOT, "examples", "fault_recovery.fault.c"), "-o", exe, "-ldl"])
        rr = run([exe]) if rr.returncode == 0 and gen else rr
        if rr.returncode != 0 or "FASCON-RECOVERY-OK" not in rr.stdout or "[telemetry] 6 local recoveries (ESTALE 6, EOVERFLOW 0, other 0), 24 bump slots given back, flags 0x7, last at fault_recovery.fsc:" not in rr.stderr:
            bad.append("%s: rc=%d %s %s" % (cc_, rr.returncode, rr.stdout[-200:], rr.stderr[-300:]))
    report(gen != "" and not bad, "examples/fault_recovery.fsc with fault_recovery.fault.c (-Wall -Wextra -Werror with gcc / clang; the hook counts 6 ESTALE recoveries and 24 bump slots)", "; ".join(bad))

# ───── --target cluster: spe_arena の分散タイリング（2026-12） / --target cluster: distributed tiling of spe_arena (December 2026) ─────
# 構文は増やさない。--target cluster（board.toml の [spe] transport = "cluster"・`// fascon-target: cluster` でも）は、同じ
# ソースの spe_arena のチャンクと bind_spe のタイル（#[local_store(N)] の大きさ・#[wire] のバイト列か True-SoA の連続した
# 配列）を計算ノードへ出す。生成 C が足すのは FASCON2_SPE_CLUSTER とカーネルの表だけで、ソケット・RDMA・MPI・プロセスの
# API は書かない（転送は fascon_plat_spe_* の層: PC は複数プロセス / スレッドの模擬、FASCON_SPE_LIB でプラグイン）。
# 計算の結果はローカルと 1 ビットも違わない
# no new syntax. --target cluster (also [spe] transport = "cluster" of board.toml and `// fascon-target: cluster`) sends the
# spe_arena chunks and bind_spe tiles of the same source (of the #[local_store(N)] size; #[wire] bytes or contiguous
# True-SoA slices) to compute nodes. The generated C adds only FASCON2_SPE_CLUSTER and the kernel table and writes no
# socket, RDMA, MPI or process API (transfers belong to the fascon_plat_spe_* layer: a multi-process / thread simulation on
# the PC, plugins through FASCON_SPE_LIB). The results do not differ by a single bit from local runs
CL_OK = ["spe_cell_quantum", "quantum_cell_tiled", "photonic_cell_mesh", "lib_accel"]
CL_SRC = [os.path.join(ROOT, "tests", "ok", s + ".fsc") for s in CL_OK] + [os.path.join(ROOT, "tests", "accel", "plugin.fsc"), os.path.join(ROOT, "examples", "spe_cluster.fsc")]
CL_NET = (r"\bsocket\s*\(", r"\bconnect\s*\(", r"\baccept\s*\(", r"\blisten\s*\(", r"\bsend\s*\(", r"\brecv\s*\(", r"\bMPI_", r"\bibv_", r"\brdma_", r"\bfork\s*\(", r"\bexec[lv]p?e?\s*\(", r"\bposix_spawn", r"\bCreateProcess", r"\bWSA[A-Z]", r"\bdlopen\b", r"\bLoadLibrary")
cl_gen = {}
bad = []
for src in CL_SRC:
    stem = stem_of(src)
    o = os.path.join(tmp, "cl-gen-" + stem)
    r = run([FASCON, "build", src, "--out-dir", o, "--lang", "en", "--engine", "1", "--target", "cluster"])
    gen = open(os.path.join(o, stem + ".fascon.c"), encoding="utf-8").read() if r.returncode == 0 else ""
    cl_gen[stem] = (o, gen)
    if not gen:
        bad.append(stem + ": no C " + r.stderr[-200:])
        continue
    hit = [w for w in BANNED_C + ACC_SDK + CL_NET if re.search(w, c_code_only(gen))]
    if hit:
        bad.append("%s: %s" % (stem, hit))
    direct = sorted(set(re.findall(r"\bfascon_plat_(?:accel|spe)_[a-z0-9_]+", c_code_only(gen))))
    if direct:
        bad.append("%s calls hooks directly: %s" % (stem, direct))
    for want in ("#define FASCON2_SPE_CLUSTER 1", "const f20_spe_kernel_t fascon_spe_kernel_table[] = {", "const uint32_t fascon_spe_kernel_count = "):
        if want not in gen:
            bad.append("%s lacks %s" % (stem, want))
if cl_gen["spe_cell_quantum"][1] and '{ fsc_spe_dma_spe_hadamard_low, ARENA_spe_SPE_ID, (uint32_t)sizeof(fsc_QChunk), ARENA_spe_LS, FASCON_SPE_LAYOUT_WIRE_LE, "spe.hadamard_low" },' not in cl_gen["spe_cell_quantum"][1]:
    bad.append("spe_cell_quantum: kernel table row")
# spe_arena の無いプログラムは --target cluster でも 1 バイトも変わらない / programs without spe_arena stay byte-identical
for stem in ("quantum_bell", "photonic_hom", "bump"):
    src = os.path.join(ROOT, "tests", "ok", stem + ".fsc")
    if not os.path.isfile(src):
        continue
    o1, o2 = os.path.join(tmp, "cl-same-a-" + stem), os.path.join(tmp, "cl-same-b-" + stem)
    ra = run([FASCON, "build", src, "--out-dir", o1, "--lang", "en", "--engine", "1"])
    rb = run([FASCON, "build", src, "--out-dir", o2, "--lang", "en", "--engine", "1", "--target", "cluster"])
    ca = open(os.path.join(o1, stem + ".fascon.c"), encoding="utf-8").read() if ra.returncode == 0 else "a"
    cb = open(os.path.join(o2, stem + ".fascon.c"), encoding="utf-8").read() if rb.returncode == 0 else "b"
    if ca != cb:
        bad.append(stem + ": --target cluster changed the C of a program without spe_arena")
# `// fascon-target: cluster` と board.toml の [spe] transport = "cluster" は --target cluster と同じ C / the directive and
# board.toml give the same C as --target cluster
dd = os.path.join(tmp, "cl-directive")
os.makedirs(dd, exist_ok=True)
with open(os.path.join(dd, "spe_cell_quantum.fsc"), "w", encoding="utf-8") as fh:
    fh.write("// fascon-target: cluster\n" + open(CL_SRC[0], encoding="utf-8").read())
r = run([FASCON, "build", os.path.join(dd, "spe_cell_quantum.fsc"), "--out-dir", os.path.join(dd, "out"), "--lang", "en", "--engine", "1"])
cd_ = open(os.path.join(dd, "out", "spe_cell_quantum.fascon.c"), encoding="utf-8").read() if r.returncode == 0 else ""
if "#define FASCON2_SPE_CLUSTER 1" not in cd_ or "fascon_spe_kernel_table" not in cd_:
    bad.append("// fascon-target: cluster: " + r.stderr[-200:])
bt = os.path.join(dd, "board.toml")
with open(bt, "w", encoding="utf-8") as fh:
    fh.write(open(os.path.join(ROOT, "boards", "qemu-virt-aarch64.toml"), encoding="utf-8").read() + '\n[spe]\ntransport = "cluster"\nnodes = 3\n')
r = run([FASCON, "build", CL_SRC[0], "--board", bt, "--out-dir", os.path.join(dd, "board"), "--lang", "en", "--engine", "1"])
cb_ = open(os.path.join(dd, "board", "spe_cell_quantum.fascon.c"), encoding="utf-8").read() if r.returncode == 0 else ""
bh_ = open(os.path.join(dd, "board", "fascon_board.h"), encoding="utf-8").read() if os.path.isfile(os.path.join(dd, "board", "fascon_board.h")) else ""
if "#define FASCON2_SPE_CLUSTER 1" not in cb_ or "#define FASCON_BOARD_SPE_NODES 3u" not in bh_ or "#define FASCON_BOARD_SPE_CLUSTER 1" not in bh_:
    bad.append("board.toml [spe] transport = cluster: " + r.stderr[-200:])
report(not bad, "--target cluster: the generated C adds only FASCON2_SPE_CLUSTER and the kernel table (no socket / RDMA / MPI / process API, hooks only through the runtime); programs without spe_arena unchanged; // fascon-target: cluster and board.toml [spe] transport = \"cluster\"", "; ".join(bad))
# 公開ヘッダ（クラスタの区画）と実行層は同じ: どちらを先に取り込んでも -Werror で通る（C11 と C++17） / the public header
# (cluster block) agrees with the runtime: either include order passes -Werror (C11 and C++17)
if have_cc:
    bad = []
    for order in (("abi", "rt"), ("rt", "abi")):
        src = "".join('#include "fascon_accel_abi.h"\n' if x == "abi" else "#define FASCON2_SPE 1\n#define FASCON2_SPE_CLUSTER 1\n#include \"fascon2_rt.h\"\n" for x in order)
        src += "static void k(void *p, uint64_t a) { (void)p; (void)a; }\nconst f20_spe_kernel_t fascon_spe_kernel_table[] = { { k, 0u, 64u, 4096u, FASCON_SPE_LAYOUT_WIRE_LE, \"a.k\" } };\nconst uint32_t fascon_spe_kernel_count = 1u;\nint main(void) { fascon_spe_host_t h; h.size = (uint32_t)sizeof h; return (int)(fascon_spe_kernel_table[0].layout - FASCON_SPE_LAYOUT_WIRE_LE) + (int)(FASCON_SPE_NO_KERNEL != ~(uint64_t)0) + (int)(h.size < 8u); }\n"
        d_ = tempfile.mkdtemp(prefix="clabi-", dir=tmp)
        with open(os.path.join(d_, "a.c"), "w") as fh:
            fh.write(src)
        cc_ = shutil.which("cc") or shutil.which("gcc") or shutil.which("clang")
        rr = run([cc_, "-std=c11", "-Wall", "-Wextra", "-Werror", "-I", os.path.join(ROOT, "include"), "-I", os.path.join(ROOT, "runtime"), os.path.join(d_, "a.c"), "-o", os.path.join(d_, "a")])
        if rr.returncode != 0 or run([os.path.join(d_, "a")]).returncode != 0:
            bad.append("%s: %s" % ("/".join(order), rr.stderr[-300:]))
    if shutil.which("g++"):
        d_ = tempfile.mkdtemp(prefix="clabi-cxx-", dir=tmp)
        with open(os.path.join(d_, "a.cc"), "w") as fh:
            fh.write('#include "fascon_accel_abi.h"\nint main() { fascon_spe_host_t h{}; f20_spe_kernel_t k{}; return (int)(h.size + k.chunk_bytes) + (int)FASCON_SPE_LAYOUT_HOST - 3; }\n')
        rr = run(["g++", "-std=c++17", "-Wall", "-Wextra", "-Werror", "-I", os.path.join(ROOT, "include"), os.path.join(d_, "a.cc"), "-o", os.path.join(d_, "a")])
        if rr.returncode != 0 or run([os.path.join(d_, "a")]).returncode != 0:
            bad.append("c++: " + rr.stderr[-300:])
    report(not bad, "include/fascon_accel_abi.h cluster block (kernel table, layouts, fascon_spe_host_t agree with the runtime: both include orders, C11 and C++17)", "; ".join(bad))


def cl_run(src, tag, extra=(), env_add=None, timeout=600):
    env = dict(os.environ)
    env["FASCON_ACCEL_STATS"] = "1"
    if env_add:
        env.update(env_add)
    return run([FASCON, "run", src, "--out-dir", os.path.join(tmp, "cl-run-%s-%s" % (stem_of(src), tag)), "--lang", "en"] + list(extra), env=env, timeout=timeout)


# ローカルと同じ結果: 内蔵のノード（既定 4 つのプロセス、1 つ・3 つ、スレッド）で / the same results as local runs on the
# built-in nodes (4 processes by default, 1 and 3, threads)
if have_cc:
    bad = []
    tiles = {}
    for src in CL_SRC:
        stem = stem_of(src)
        local = cl_run(src, "local")
        if local.returncode != 0:
            bad.append("%s local: %s" % (stem, local.stderr[-300:]))
            continue
        exp = os.path.join(ROOT, "tests", "ok", stem + ".expected")
        if os.path.isfile(exp) and local.stdout != open(exp, encoding="utf-8").read():
            bad.append("%s local differs from .expected" % stem)
        for tag, env_add in (("p4", {}), ("p1", {"FASCON_CLUSTER_NODES": "1"}), ("p3", {"FASCON_CLUSTER_NODES": "3"}), ("t2", {"FASCON_CLUSTER_NODES": "2", "FASCON_CLUSTER_MODE": "threads"})):
            rr = cl_run(src, tag, ["--target", "cluster"], env_add)
            m = re.search(r"\[host\] cluster: (\d+) node (process\(es\)|thread\(s\)) .*?, (\d+) tile\(s\)", rr.stderr)
            want_n = int(env_add.get("FASCON_CLUSTER_NODES", "4"))
            if rr.returncode != 0 or rr.stdout != local.stdout or not m or int(m.group(1)) != want_n or (m.group(2) == "thread(s)") != (tag == "t2"):
                bad.append("%s %s: rc=%d same=%s %s" % (stem, tag, rr.returncode, rr.stdout == local.stdout, rr.stderr[-400:]))
                continue
            tiles[stem] = int(m.group(3))
            # ノードのプロセスはそれぞれ自分の pid で終わりを報告する / each node process reports its own pid at the end
            if tag == "p3" and not sys.platform.startswith("win") and len(set(re.findall(r"\[host\] cluster node \d+ \(pid (\d+)\)", rr.stderr))) != 3:
                bad.append("%s p3: node processes %s" % (stem, re.findall(r"\[host\] cluster node .*", rr.stderr)))
    if not bad and not all(tiles.get(stem_of(s), 0) > 0 for s in CL_SRC):
        bad.append("no tile went to a node: %s" % tiles)
    report(not bad, "--target cluster on the PC (node processes: 4 by default, 1 and 3; node threads): the same output as local runs, tiles counted per node (%s)" % ", ".join("%s %d" % (k, v) for k, v in sorted(tiles.items())), "; ".join(bad))
    # --target hpc+cluster・--spe=off・--emit-cpp・厳格形の往復も / --target hpc+cluster, --spe=off, --emit-cpp and the strict
    # form round trip too
    bad = []
    src = CL_SRC[0]
    want = open(os.path.join(ROOT, "tests", "ok", "spe_cell_quantum.expected"), encoding="utf-8").read()
    for tag, extra in (("hpc", ["--target", "hpc+cluster"]), ("off", ["--target", "cluster", "--spe=off"]), ("cpp", ["--target", "cluster", "--emit-cpp"])):
        if tag == "cpp" and not (shutil.which("c++") or shutil.which("g++") or shutil.which("clang++")):
            continue
        rr = cl_run(src, tag, extra)
        if rr.returncode != 0 or rr.stdout != want:
            bad.append("%s: rc=%d %s %s" % (tag, rr.returncode, rr.stdout[-200:], rr.stderr[-300:]))
    d1 = os.path.join(tmp, "cl-strict")
    r = run([FASCON, "build", src, "--target", "cluster", "--out-dir", d1, "--emit-strict-fascon", "--lang", "en"])
    st = os.path.join(d1, "spe_cell_quantum.strict.fsc")
    if r.returncode == 0 and os.path.isfile(st):
        d2 = os.path.join(d1, "again")
        os.makedirs(d2, exist_ok=True)
        shutil.copy(st, os.path.join(d2, "spe_cell_quantum.fsc"))
        r2 = run([FASCON, "build", os.path.join(d2, "spe_cell_quantum.fsc"), "--target", "cluster", "--out-dir", d2, "--lang", "en", "--reframing", "off"])
        if r2.returncode != 0 or norm_c(open(os.path.join(d1, "spe_cell_quantum.fascon.c"), encoding="utf-8").read()) != norm_c(open(os.path.join(d2, "spe_cell_quantum.fascon.c"), encoding="utf-8").read()):
            bad.append("strict round trip: " + r2.stderr[-200:])
    else:
        bad.append("strict build: " + r.stderr[-200:])
    report(not bad, "--target cluster with hpc+cluster, --spe=off (in place), --emit-cpp and the strict form round trip", "; ".join(bad))
    # -Wall -Wextra -Werror（gcc / clang）と ASan + UBSan・TSan（プロセスとスレッドのノード） / -Wall -Wextra -Werror (gcc /
    # clang) and ASan + UBSan, TSan (process and thread nodes)
    bad = []
    werr = ["-O2", "-Wall", "-Wextra", "-Werror", "-Werror=int-conversion", "-Werror=incompatible-pointer-types", "-Wno-missing-braces"]
    for cc_ in [c for c in ("gcc", "clang") if shutil.which(c)]:
        for src in CL_SRC:
            stem = stem_of(src)
            o, gen = cl_gen[stem]
            if not gen:
                continue
            defs = [l.split()[1] for l in gen.split("\n")[:80] if l.startswith("#define FASCON2_") and l.split()[1] != "FASCON2_RT_IMPLEMENTATION"]
            flavours = [("werror", werr)]
            if cc_ == "gcc" and stem in ("spe_cell_quantum", "quantum_cell_tiled", "photonic_cell_mesh"):
                flavours += [("asan", ["-O1", "-g", "-fsanitize=address,undefined", "-fno-sanitize-recover=all"]), ("tsan", ["-O1", "-g", "-fsanitize=thread"])]
            local = run([FASCON, "run", src, "--out-dir", os.path.join(tmp, "cl-ref-" + stem), "--lang", "en"]).stdout
            side = [src[:-4] + ".accel.c"] if os.path.isfile(src[:-4] + ".accel.c") else []
            for tag, flags in flavours:
                exe = os.path.join(o, "a-%s-%s" % (cc_, tag))
                rr = run([cc_, "-std=c11", "-pthread", "-DFASCON2_HOSTED_MMIO"] + ["-D%s=1" % d for d in defs] + ["-I" + o, os.path.join(o, stem + ".fascon.c"), os.path.join(ROOT, "bsp", "host", "fascon2_plat_host.c")] + side + ["-o", exe, "-ldl", "-lm"] + flags)
                if rr.returncode != 0:
                    if tag != "werror" and any(x in rr.stderr for x in ("sanitize", "asan", "tsan", "libclang_rt")):
                        continue
                    bad.append("%s %s %s cc: %s" % (cc_, tag, stem, rr.stderr[-300:]))
                    continue
                if tag == "werror":
                    continue
                for mode in ("processes", "threads"):
                    env = dict(os.environ)
                    env.update({"FASCON_CLUSTER_NODES": "2", "FASCON_CLUSTER_MODE": mode})
                    rr = run([exe], env=env, timeout=900)
                    if rr.returncode != 0 or rr.stdout != local or "WARNING: ThreadSanitizer" in rr.stderr or "ERROR: AddressSanitizer" in rr.stderr or "runtime error" in rr.stderr:
                        bad.append("%s %s %s: rc=%d %s" % (tag, stem, mode, rr.returncode, rr.stderr[-400:]))
    report(not bad, "--target cluster PC implementation under -Wall -Wextra -Werror (gcc / clang) and ASan + UBSan, TSan (node processes and node threads: no races, no memory errors, same output)", "; ".join(bad))
# ノードは表の外の番号・大きさの合わないタイルを拒む（ポインタは受け取らない） / nodes refuse numbers outside the kernel table
# and tiles of the wrong size (no pointer is ever received)
if have_cc and not sys.platform.startswith("win"):
    import socket
    import struct
    bad = []
    o = os.path.join(tmp, "cl-run-spe_cell_quantum-p4")
    exe = os.path.join(o, "spe_cell_quantum")
    for kernel, nbytes, why in ((999, 16, "outside the kernel table"), (0, 16, "does not fit its kernel")):
        if not os.path.isfile(exe):
            bad.append("no binary")
            break
        a, b = socket.socketpair()
        env = dict(os.environ)
        env["FASCON_SPE_NODE"] = "fd:%d" % b.fileno()
        p = subprocess.Popen([exe], env=env, pass_fds=[b.fileno()], stdout=subprocess.PIPE, stderr=subprocess.PIPE)
        b.close()
        try:
            a.sendall(struct.pack("=IIQQQQ", 0x54435346, 1, 1, kernel, 0, nbytes) + bytes(nbytes))
            got = b""
            a.settimeout(60)
            while len(got) < 40:
                chunk = a.recv(40 - len(got))
                if not chunk:
                    break
                got += chunk
        finally:
            a.close()
        try:
            out, err = p.communicate(timeout=60)
        except subprocess.TimeoutExpired:
            p.kill()
            out, err = p.communicate()
            bad.append("kernel %d: the node did not end" % kernel)
            continue
        kind = struct.unpack("=IIQQQQ", got)[1] if len(got) == 40 else -1
        if kind != 0x82 or p.returncode == 0 or why not in err.decode("utf-8", "replace") or out:
            bad.append("kernel %d: kind=%s rc=%s %s" % (kernel, kind, p.returncode, err[-300:]))
    report(not bad, "--target cluster nodes refuse a kernel number outside the table and a tile of the wrong size (REFUSED, the node ends)", "; ".join(bad))
# 外部のプラグイン: examples/spe_cluster_plugin.c（TCP の雛形）を FASCON_SPE_LIB で。ノードのプロセス（既定 2 つ・3 つ）、
# 先に起動したノードへつなぐ FASCON_CLUSTER_PEERS、前からの accel_plugin_stub.c もクラスタで同じ結果
# external plugins: examples/spe_cluster_plugin.c (the TCP template) through FASCON_SPE_LIB; node processes (2 by default, 3),
# FASCON_CLUSTER_PEERS connecting to nodes started first, and the older accel_plugin_stub.c give the same results on a cluster
if have_cc and sys.platform.startswith("linux") and shutil.which("cc"):
    bad = []
    libs = {}
    for cc_ in [c for c in ("gcc", "clang") if shutil.which(c)]:
        lib = os.path.join(tmp, "libspe_cluster-%s.so" % cc_)
        rr = run([cc_, "-shared", "-fPIC", "-O2", "-pthread", "-Wall", "-Wextra", "-Werror", "-I", os.path.join(ROOT, "include"), os.path.join(ROOT, "examples", "spe_cluster_plugin.c"), "-o", lib])
        if rr.returncode != 0:
            bad.append("%s build: %s" % (cc_, rr.stderr[-300:]))
        else:
            libs[cc_] = lib
    stub = os.path.join(tmp, "libaccstub-cl.so")
    rs = run(["cc", "-shared", "-fPIC", "-O2", "-Wall", "-Wextra", "-Werror", "-I", os.path.join(ROOT, "include"), os.path.join(ROOT, "examples", "accel_plugin_stub.c"), "-o", stub])
    counts = []
    for src in CL_SRC:
        stem = stem_of(src)
        local = run([FASCON, "run", src, "--out-dir", os.path.join(tmp, "cl-ref2-" + stem), "--lang", "en"]).stdout
        for cc_, lib in libs.items():
            for tag, env_add in (("n2", {}), ("n3", {"FASCON_CLUSTER_NODES": "3"})):
                if tag == "n3" and cc_ != "gcc":
                    continue
                env_add = dict(env_add)
                env_add["FASCON_SPE_LIB"] = lib
                rr = cl_run(src, "plug-%s-%s" % (cc_, tag), ["--target", "cluster"], env_add)
                m = re.search(r"\[spe_cluster_plugin\] (\d+) TCP node\(s\), (\d+) tile\(s\) sent", rr.stderr)
                if rr.returncode != 0 or rr.stdout != local or not m or m.group(1) != ("3" if tag == "n3" else "2") or int(m.group(2)) == 0:
                    bad.append("%s %s %s: rc=%d same=%s %s" % (stem, cc_, tag, rr.returncode, rr.stdout == local, rr.stderr[-400:]))
                elif cc_ == "gcc" and tag == "n2":
                    counts.append("%s %s" % (stem, m.group(2)))
        if rs.returncode == 0:
            rr = cl_run(src, "stub", ["--target", "cluster"], {"FASCON_SPE_LIB": stub})
            if rr.returncode != 0 or rr.stdout != local:
                bad.append("%s accel_plugin_stub: rc=%d %s" % (stem, rr.returncode, rr.stderr[-300:]))
        # --target cluster でないプログラムにクラスタのプラグイン: 番号が無いのでその場で（同じ結果） / a cluster plugin
        # with a program not built for the cluster: no numbers, so in place (the same results)
        if "gcc" in libs:
            rr = cl_run(src, "plug-local", [], {"FASCON_SPE_LIB": libs["gcc"]})
            if rr.returncode != 0 or rr.stdout != local:
                bad.append("%s plugin without --target cluster: rc=%d %s" % (stem, rr.returncode, rr.stderr[-300:]))
    if rs.returncode != 0:
        bad.append("accel_plugin_stub build: " + rs.stderr[-300:])
    # 先に起動したノード（FASCON_SPE_NODE=listen:<port>）へ FASCON_CLUSTER_PEERS でつなぐ / connect to nodes started first
    # (FASCON_SPE_NODE=listen:<port>) through FASCON_CLUSTER_PEERS
    if "gcc" in libs:
        import socket
        import time
        exe = os.path.join(tmp, "cl-run-quantum_cell_tiled-plug-gcc-n2", "quantum_cell_tiled")
        ports = []
        for _ in range(2):
            s_ = socket.socket()
            s_.bind(("127.0.0.1", 0))
            ports.append(s_.getsockname()[1])
            s_.close()
        procs = []
        for i, port in enumerate(ports):
            env = dict(os.environ)
            env.update({"FASCON_SPE_NODE": "listen:%d" % port, "FASCON_SPE_NODE_INDEX": "peer%d" % i, "FASCON_SPE_LIB": libs["gcc"], "FASCON_ACCEL_STATS": "1"})
            procs.append(subprocess.Popen([exe], env=env, stdout=subprocess.PIPE, stderr=subprocess.PIPE))
        time.sleep(1.0)
        env = dict(os.environ)
        env.update({"FASCON_CLUSTER_PEERS": ",".join("127.0.0.1:%d" % p_ for p_ in ports), "FASCON_SPE_LIB": libs["gcc"], "FASCON_ACCEL_STATS": "1"})
        rr = run([exe], env=env, timeout=300) if os.path.isfile(exe) else None
        outs = []
        for p_ in procs:
            try:
                outs.append(p_.communicate(timeout=60))
            except subprocess.TimeoutExpired:
                p_.kill()
                outs.append(p_.communicate())
        want = open(os.path.join(ROOT, "tests", "ok", "quantum_cell_tiled.expected"), encoding="utf-8").read()
        served = [re.search(r"node peer\d: (\d+) tile\(s\) served", e.decode("utf-8", "replace")) for _, e in outs]
        if rr is None or rr.returncode != 0 or rr.stdout != want or not all(served) or any(p_.returncode != 0 for p_ in procs) or sum(int(m.group(1)) for m in served if m) == 0:
            bad.append("peers: %s %s" % (rr.stderr[-300:] if rr else "no binary", [e[-200:] for _, e in outs]))
        else:
            counts.append("peers " + "+".join(m.group(1) for m in served))
    # 無いライブラリは理由を出して止まる（固まらない） / a missing library stops with the reason (no hang)
    rr = cl_run(CL_SRC[1], "missing", ["--target", "cluster"], {"FASCON_SPE_LIB": os.path.join(tmp, "missing-cluster.so")}, timeout=120)
    if rr.returncode != 70 or "FASCON PANIC 0x0014" not in rr.stderr:
        bad.append("missing library: rc=%d %s" % (rr.returncode, rr.stderr[-300:]))
    report(not bad, "--target cluster through FASCON_SPE_LIB: examples/spe_cluster_plugin.c over TCP (gcc / clang, 2 and 3 node processes, FASCON_CLUSTER_PEERS with listening nodes) and accel_plugin_stub.c give the same results as local runs; a missing library stops with 0x0014 (%s)" % ", ".join(counts), "; ".join(bad))
# fascon regions: タイルの分け方と転送の形 / fascon regions: the tile split and the transfer mode
r1 = run([FASCON, "regions", CL_SRC[0], "--target", "cluster", "--lang", "en"])
r2 = run([FASCON, "regions", CL_SRC[1], "--target", "cluster", "--lang", "en"])
r3 = run([FASCON, "regions", CL_SRC[2], "--target", "cluster", "--lang", "en"])
r4 = run([FASCON, "regions", os.path.join(ROOT, "tests", "ok", "quantum_bell.fsc"), "--target", "cluster", "--lang", "en"])
r5 = run([FASCON, "regions", CL_SRC[0], "--lang", "en"])
lines = [
    (r1, "--target cluster: one chunk = one tile (131,072 B, within #[local_store(262,144)]) sent to a compute node as #[wire(le)] little-endian bytes (nodes of any CPU); up to 2 tiles in flight per node (double buffering); kernels travel as numbers of fascon_spe_kernel_table (#0 spe.hadamard_low); transfers go through the fascon_plat_spe_* layer only"),
    (r2, "--target cluster: when a fused gate run spans two or more tiles, each tile (the contiguous re / im slices of 2^14 amplitudes = 262,144 B plus the fused gate list) goes to a compute node"),
    (r3, "--target cluster: each depth tile (the θ / φ of its columns and the contiguous field slices of a wavelength chunk) goes to a compute node"),
    (r4, "--target cluster: this program has no spe_arena, so nothing goes to compute nodes"),
]
missing = [x for (rr, x) in lines if x not in rr.stdout]
ok = all(rr.returncode == 0 for rr in (r1, r2, r3, r4, r5)) and not missing and "--target cluster" not in r5.stdout
report(ok, "--target cluster in fascon regions (tile = chunk within #[local_store], #[wire] layout, double buffering, kernel numbers, bind_spe tiles; nothing for programs without spe_arena or without --target cluster)", "missing: %s" % missing)
# パッケージのラベル: spe_arena + 分散ターゲット、ツールチェーンが読み込む C（.fault.c とプラグイン） / the package label:
# spe_arena + a distributed target, C the toolchain loads (.fault.c and plugins)
bad = []
for name, files, want, unwanted in (
    ("cl-pkg-directive", {"main.fsc": "// fascon-target: cluster\n" + open(CL_SRC[0], encoding="utf-8").read()}, ['safety = "Low-Level / Hardware"', "Cluster offload (spe_arena tiles to compute nodes) (main.fsc:1)", "Cell-SPE / Photonic / Quantum offload (main.fsc:"], []),
    ("cl-pkg-board", {"main.fsc": open(CL_SRC[0], encoding="utf-8").read(), "board.toml": '[spe]\ntransport = "cluster"\n', "native/spe_cluster_plugin.c": open(os.path.join(ROOT, "examples", "spe_cluster_plugin.c"), encoding="utf-8").read()}, ["Cluster offload (spe_arena tiles to compute nodes) (board.toml:2)", "native C: SPE / cluster plugin (loaded through FASCON_SPE_LIB) (native/spe_cluster_plugin.c:1)"], []),
    ("cl-pkg-pure", {"main.fsc": "// fascon-target: cluster\nfn main() {\n    print_int(1);\n}\n"}, ['safety = "Pure Safe"'], ["Cluster offload"]),
    ("cl-pkg-hook", {"main.fsc": open(os.path.join(ROOT, "tests", "ok", "catch_hook.fsc"), encoding="utf-8").read(), "main.fault.c": open(os.path.join(ROOT, "tests", "ok", "catch_hook.fault.c"), encoding="utf-8").read()}, ['safety = "Low-Level / Hardware"', "native C: catch_fault recovery hook (fascon_plat_fault_recovered, linked by fascon run) (main.fault.c:1)"], []),
):
    pk = os.path.join(tmp, name)
    for rel, text in files.items():
        os.makedirs(os.path.dirname(os.path.join(pk, rel)), exist_ok=True)
        with open(os.path.join(pk, rel), "w", encoding="utf-8") as fh:
            fh.write(text)
    with open(os.path.join(pk, "fascon.toml"), "w", encoding="utf-8") as fh:
        fh.write('[package]\nname = "%s"\nversion = "1.0.0"\n' % name.replace("-", "_"))
    rr = run([FASCON, "build", os.path.join(pk, "main.fsc"), "--out-dir", os.path.join(pk, "build"), "--lang", "en"])
    toml = open(os.path.join(pk, "fascon.toml"), encoding="utf-8").read()
    miss = [w for w in want if w not in toml] + [u for u in unwanted if u in toml]
    if rr.returncode != 0 or miss:
        bad.append("%s: %s %s" % (name, miss, rr.stderr[-200:]))
report(not bad, "pkg safety label with distributed targets and plugins (Cluster offload from // fascon-target: cluster or board.toml [spe] transport; native C loaded by the toolchain: .fault.c hooks and FASCON_SPE_LIB plugins; Pure Safe stays Pure Safe without spe_arena)", "; ".join(bad))

# 1 つのソースから 2 つの仮想 BIOS: --target ごとの C の形（x86_64 = in / out 命令、AArch64 = コンパイラが写した MMIO）
# one source, two virtual BIOS images: the form of the C per --target (x86_64 = in / out, AArch64 = MMIO picked by the compiler)
src = os.path.join(ROOT, "examples", "bios_dual.fsc")
gens = {}
for t in ("x86_64", "aarch64"):
    out = os.path.join(tmp, "target-" + t)
    r = run([FASCON, "build", src, "--target", t, "--out-dir", out])
    g = os.path.join(out, "bios_dual.fascon.c")
    gens[t] = open(g, encoding="utf-8").read() if r.returncode == 0 and os.path.isfile(g) else ""
ok = "fascon_outb((uint16_t)(0x3f8u + (uint32_t)i * 1u), v); /* out dx, al */" in gens["x86_64"] and "f20_com1_out" not in gens["x86_64"]
ok = ok and "f20_com1_out(0u, (uint32_t)v); break; /* COM1 THR / RBR → PL011 DR */" in gens["aarch64"] and "fascon_outb(" not in gens["aarch64"]
report(ok, "examples/bios_dual.fsc (--target x86_64: out dx, al / --target aarch64: PL011 MMIO)")

if QEMU:
    # Fascon の仮想 BIOS（x86_64: QEMU pc の -bios、AArch64: QEMU virt の -bios）で、同じソースが同じ出力になること
    # the Fascon virtual BIOS (x86_64: QEMU pc -bios, AArch64: QEMU virt -bios): the same source prints the same output
    bios_cases = [
        ("tests/ok/bump.fsc", None),
        ("tests/ok/own_alloc.fsc", None),
        ("tests/ok/infer.fsc", None),
        ("tests/ok/noat_order.fsc", None),
        ("tests/ok/frame.fsc", None),
        ("tests/ok/reframe_rust.fsc", None),
        ("examples/vruntime_scan.fsc", "1497000\n1494003\n"),
        ("examples/bios_dual.fsc", "FASCON-BIOS-OK"),
        ("examples/rust_style.rs", "FASCON-RUST-OK"),
        ("examples/kernel_core.fsc", "FASCON-KERNEL-OK"),
    ]
    out_all = os.path.join(tmp, "bios-both")
    r = run([FASCON, "bios", os.path.join(ROOT, "examples", "bios_dual.fsc"), "--out-dir", out_all])
    ok = r.returncode == 0 and all(os.path.isfile(os.path.join(out_all, "bios_dual.%s.bios.bin" % t)) for t in ("x86_64", "aarch64"))
    if ok:
        size = os.path.getsize(os.path.join(out_all, "bios_dual.x86_64.bios.bin"))
        ok = size % 65536 == 0
    report(ok, "fascon bios examples/bios_dual.fsc (both images from one source)", r.stdout[-400:] + r.stderr[-400:])
    for f, expect in bios_cases:
        path = os.path.join(ROOT, f)
        full = expect is None
        if full:
            expect = open(path.rsplit(".", 1)[0] + ".expected", encoding="utf-8").read()
        for t in ("x86_64", "aarch64"):
            out = os.path.join(tmp, "vbios-%s-%s" % (t, os.path.basename(f)))
            r = run([FASCON, "qemu", path, "--target", t, "--out-dir", out, "--timeout", "90"], stdin=subprocess.DEVNULL, timeout=200)
            text = r.stdout.replace("\r", "")
            body = "".join(l + "\n" for l in text.splitlines() if not l.startswith("[bsp]") and not l.startswith("[fascon]") and not l.startswith("generated:") and not l.startswith("strict form:"))
            ok = r.returncode == 0 and (body == expect if full or "\n" in expect else expect in body)
            ok = ok and ("Fascon virtual BIOS" in text)
            report(ok, "%s (QEMU %s, Fascon virtual BIOS)" % (f, t), text[-500:] + r.stderr[-300:])
    # GUI: x86_64 と AArch64 の両方で ramfb の画面を 3 枚保存し、キー入力（port_io の COM1）で進むこと
    # GUI: on both x86_64 and AArch64, three ramfb screens are saved and key input (port_io COM1) advances them
    for t in ("x86_64", "aarch64"):
        out = os.path.join(tmp, "gui-%s" % t)
        r = run([FASCON, "qemu", os.path.join(ROOT, "examples", "gui_dual.fsc"), "--target", t, "--out-dir", out, "--timeout", "120", "--screenshot", os.path.join(out, "shot.png"), "--frames", "3"], stdin=subprocess.DEVNULL, timeout=240)
        ok = r.returncode == 0 and "FASCON-GUI-READY 3" in r.stdout and all(os.path.isfile(os.path.join(out, "shot-%d.png" % i)) for i in (1, 2, 3))
        report(ok, "examples/gui_dual.fsc (QEMU %s, virtual BIOS, ramfb + port_io keys)" % t, r.stdout[-500:] + r.stderr[-300:])

print()
print("%d passed, %d failed" % (passed, failed))
if failed == 0:
    shutil.rmtree(tmp, ignore_errors=True)
sys.exit(1 if failed else 0)
