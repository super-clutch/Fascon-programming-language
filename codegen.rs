//! C コード生成（読みやすい C11） / C code generation (readable C11)
//!
//! 方針 / policy
//! - 構造体は値（インライン）。own T は所有リージョンへのポインタ、Id<@a> は uint32_t。
//!   structs are inline values; own T is a pointer to its own region; Id<@a> is a uint32_t.
//! - 構造体のフィールドにポインタが現れるのは own T（唯一の所有者）だけ。参照はローカル変数と引数にしか現れない。
//!   the only pointers stored in struct fields are own T (the unique owner); references live only in locals and parameters.
//! - 評価順は Fascon の左から右。副作用のある部分式は一時変数へ順に取り出す。
//!   evaluation order is Fascon's left-to-right; side-effecting subexpressions are hoisted into temporaries in order.

use crate::ast::*;
use crate::diag::Lang;
use crate::flow::FlowResults;
use crate::lexer::{FloatTy, IntTy};
use crate::sema::{Builtin, CallKind, LocalKind, MethodKind, Res, Sema};
use crate::span::{SourceFile, Span};
use crate::types::*;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::fmt::Write as _;

// 子のモジュール（どれも `impl Cg` の続き。親の非公開の項目が見え、移したメソッドは pub(super)） / child modules (each
// continues `impl Cg`; they see the private items of this module, and moved methods are pub(super))
#[path = "codegen_gc.rs"]
mod gc;
#[path = "codegen_tsoa.rs"]
mod tsoa;
#[path = "codegen_ir.rs"]
mod ir;
#[path = "codegen_mono.rs"]
mod mono;
#[path = "codegen_soa.rs"]
mod soa;
#[path = "codegen_kernel.rs"]
mod kernel;
// --emit-cpp の書き換え（Cg には触れない、テキストからテキストへの関数だけ） / the --emit-cpp rewrite (text-to-text
// functions only; Cg is not touched)
#[path = "codegen_cpp.rs"]
mod cpp;
pub use kernel::spe_lanes;
use tsoa::TsField;

/// 非時間的ストアの使い方（`--nontemporal=auto|on|off`） / how non-temporal stores are used (`--nontemporal=auto|on|off`)
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NtMode {
    /// 大きな完全列化の列への一括上書きだけ（割り込み・タスクと共有するアリーナと、直後に読み直す列は除く）
    /// only bulk overwrites of large True-SoA columns (not arenas shared with interrupt handlers or tasks, nor a column
    /// the next statement reads again)
    Auto,
    /// 一括上書きのループすべて（ループの出口に F20_SFENCE） / every bulk-overwrite loop (F20_SFENCE at the loop exit)
    On,
    /// 使わない / never
    Off,
}

pub struct CgOpts {
    pub lang: Lang,
    pub ptr_bits: u32,
    pub version: &'static str,
    /// `for id in @a` の集計ごとに列（集計・ビット・鍵）を表に足すか（--columns off で 1.0.0 と同じ表）
    /// whether reductions get columns (aggregate / bit / key) in the table (--columns off gives the 1.0.0 table)
    pub columns: bool,
    /// ターゲット（I/O ポートの写し方を決める） / the target (decides how I/O ports are lowered)
    pub target: crate::target::Target,
    /// OS のプロファイル（Classic の C は今までと 1 文字も変わらない） / the OS profile (Classic C is unchanged to the byte)
    pub profile: crate::target::Profile,
    /// `--board board.toml` で作った fascon_board.h を読み、main の最初に装置の窓を登録する
    /// read the fascon_board.h made from `--board board.toml` and register device windows at the start of main
    pub board: bool,
    /// 完全列化（True SoA）: 条件を満たすフィールドをスロットから外し、列を唯一の正本にする（`--columns mirrored` で切る）
    /// True SoA: eligible fields leave the slot and their column becomes the only copy (`--columns mirrored` turns it off)
    pub true_soa: bool,
    /// 非時間的ストア / non-temporal stores
    pub nontemporal: NtMode,
    /// 32 ビット（ILP32）の CPU（`--target i686` など）。Some のときだけ生成 C の先頭に FASCON2_ILP32 と CPU の印を足す
    /// （64 ビットの生成 C は 1 バイトも変わらない） / a 32-bit (ILP32) CPU (`--target i686` and the like); only when Some does
    /// the generated C get FASCON2_ILP32 and the CPU marker at the top (64-bit C does not change by a single byte)
    pub cpu32: Option<crate::target::Cpu32>,
    /// `--emit-cpp`（`// fascon-emit: cpp`）: できあがった C を最後に C++17 / C++20 の形へ書き換える（codegen_cpp.rs。偽なら
    /// 何もしないので C は 1 バイトも変わらない） / rewrite the finished C into the C++17 / C++20 form at the very end
    /// (codegen_cpp.rs; when false nothing happens, so the C does not change by a single byte)
    pub emit_cpp: bool,
    /// `--target cluster`（2026-12）: spe_arena を使うプログラムに FASCON2_SPE_CLUSTER とカーネルの表を足す（偽なら何も足さない
    /// ので C は 1 バイトも変わらない） / `--target cluster` (December 2026): programs with spe_arena get FASCON2_SPE_CLUSTER and
    /// the kernel table (when false nothing is added, so the C does not change by a single byte)
    pub cluster: bool,
}

/// `fascon regions` に出す列 1 本 / one column, as reported by `fascon regions`
#[derive(Default, Clone)]
pub struct ColReport {
    pub arena: String,
    pub name: String,
    /// 1 スロットあたりの大きさ（"8 B" / "1 bit"） / size per slot ("8 B" / "1 bit")
    pub per_slot: String,
    /// 列全体のバイト数（番兵込み） / bytes of the whole column (sentinel included)
    pub bytes: u64,
    pub kind_ja: String,
    pub kind_en: String,
    /// その列を読む集計の行 / source lines of the reductions that read it
    pub lines: Vec<usize>,
    /// True-SoA (single-write) / Mirrored-SoA (dual-write)
    pub mode_ja: String,
    pub mode_en: String,
}

#[derive(Default, Clone)]
pub struct CgReport {
    /// 実行ルートと文脈（割り込みハンドラ・タスク・モード・共有アリーナ・閉じた区間） / execution roots and contexts
    pub ctx_lines: Vec<String>,
    pub own_sites: Vec<(usize, String, usize)>,
    /// その場で止める検査（own を持つ要素の @a[id]） / checks that stop on the spot (@a[id] on elements holding own)
    pub gen_checked: usize,
    /// Option を返すルックアップ（None の腕はソースが書く） / lookups returning an Option (the source handles None)
    pub gen_lookups: usize,
    pub gen_elided: usize,
    /// 世代が合わなければ番兵スロットへ逸らしてラッチを立てる検査（分岐なし） / checks that divert to the sentinel and latch (branch-free)
    pub gen_latched: usize,
    pub bounds_checked: usize,
    pub bounds_elided: usize,
    /// 総和の特殊化を適用した `for id in @a` ループ / `for id in @a` loops lowered to the sum specialization
    pub reductions: usize,
    /// そのうちマスク付き（条件・個数・最小 / 最大） / of those, masked ones (filtered sums, counts, min / max)
    pub masked_reductions: usize,
    /// 生存ビットマップ + ctz で回す一般の `for id in @a` / general `for id in @a` loops driven by the live bitmap + ctz
    pub bitmap_loops: usize,
    /// ループの中からループの出口へ移したコミット点 / commit points moved from inside a loop to its exit
    pub hoisted_commits: usize,
    /// ループの終了条件に混ぜたラッチ（while / loop） / latches folded into a loop's exit condition (while / loop)
    pub folded_commits: usize,
    /// フレームリージョンに置いた own（エスケープしない let） / own values placed in the frame region (non-escaping lets)
    pub frame_sites: Vec<(usize, String)>,
    /// 表に足した列 / columns added to the tables
    pub columns: Vec<ColReport>,
    /// 集計のうち列だけを読むもの / reductions that read columns only
    pub column_reductions: usize,
    /// 列の写しを作り直す場所（Id での書き込み・&mut の借用の終わり・&mut を渡した呼び出し） / places that rebuild a column
    /// entry (writes by Id, ends of &mut borrows, calls that received &mut)
    pub mirror_sites: usize,
    /// バンプアリーナの呼び出しリージョン（関数名, アリーナ名） / call regions of bump arenas (function, arena)
    pub call_regions: Vec<(String, String)>,
    /// I/O ポートの読み書きの数 / I/O port reads and writes
    pub port_accesses: usize,
    /// own_alloc の場所（行, 型） / own_alloc sites (line, type)
    pub own_alloc_sites: Vec<(usize, String)>,
    /// バンプアリーナを回す `for id in B`（0..top の直線ループ） / `for id in B` over bump arenas (straight 0..top loops)
    pub bump_loops: usize,
    /// 列を作らなかった集計（アリーナ, 行, 理由 ja, en） / reductions that got no columns (arena, line, reason ja, en)
    pub column_skips: Vec<(String, usize, String, String)>,
    /// Spectre v1 のマスク（CSDB）を入れた添字 / indices that got the Spectre v1 mask (CSDB)
    pub spectre_sites: usize,
    /// PAC で署名した関数ポインタの値・認証した間接呼び出し / function-pointer values signed and indirect calls authenticated with PAC
    pub pac_signs: usize,
    pub pac_auths: usize,
    /// BTI c を付けた関数（コールバックの候補） / functions given BTI c (callback candidates)
    pub bti_fns: usize,
    /// 値として使われた関数と割り込みハンドラの C 名（fascon stack が間接呼び出しと根に使う）
    /// C names of functions used as values and of interrupt handlers (used by fascon stack for indirect calls and roots)
    pub callback_fns: Vec<String>,
    pub irq_fns: Vec<String>,
    /// `extern "C"` の取り込みの C の名前と、C がその呼び出しの間に呼び戻しうる公開の関数の C の名前（fascon stack が
    /// C の関数の予算の上に公開の関数のフレームを積む。正誤表 6、2026-12）
    /// the C names of `extern "C"` imports, and of the exported functions C may call back during such a call (fascon stack
    /// stacks the exported frames on top of the budget of the C function; errata item 6, December 2026)
    pub c_callbacks: Vec<(String, Vec<String>)>,
    /// --emit-cpp で C++ の形にできなかった理由（driver が F3602 にする） / why --emit-cpp could not produce the C++ form
    /// (the driver reports F3602)
    pub cpp_error: Option<String>,
    /// 完全列化を見送ったフィールド（アリーナ, フィールド, 理由 ja, en） / fields kept off True SoA (arena, field, reason ja, en)
    pub tsoa_skips: Vec<(String, String, String, String)>,
    /// 一括上書きのループ（アリーナ, フィールド, 行, 非時間的ストアか, 理由 ja, en） / bulk-overwrite loops (arena, fields, line,
    /// non-temporal or not, reason ja, en)
    pub nt_loops: Vec<(String, String, usize, bool, String, String)>,
    /// 条件付き一括更新（Masked Column RMW）のループ（アリーナ, フィールド, 行, 走査関数, 条件のビット列, 全部 1 の語は非時間的
    /// ストアか） / masked column RMW loops (arena, field, line, kernel, filter bit column, full words non-temporal or not)
    pub rmw_loops: Vec<(String, String, usize, String, String, bool)>,
    /// 完全列化したフィールド（アリーナ, ソースのフィールド名）: fascon regions のスロットの大きさに使う / True-SoA fields
    /// (arena, source field names), used for the slot size in fascon regions
    pub tsoa_layout: Vec<(String, Vec<String>)>,
    /// 写しの列を作り直す書き込みを含む `for id in @a`（関数, ループの場所, アリーナ）: 表ごとの作り直し（--target hpc の
    /// F3902） / `for id in @a` loops containing writes that rebuild mirror columns (function, loop site, arena): table-wide
    /// rebuilds (F3902 under --target hpc)
    pub mirror_loops: Vec<(usize, crate::span::Span, String)>,
    /// 写しの列を作り直す書き込みを持つ関数（関数, アリーナ）。`for id in @a` の中から呼ぶと、呼び出しの回数だけ作り直す
    /// = 表ごとの作り直し（--target hpc の F3902 が呼び出しグラフでたどる） / functions containing writes that rebuild mirror
    /// columns (function, arena); called from inside `for id in @a` they rebuild once per call = table-wide (F3902 under
    /// --target hpc follows them through the call graph)
    pub mirror_fns: Vec<(usize, usize)>,
    /// catch_fault の区間ごとの局所回復（fascon regions で見せる。2026-12） / local recovery per catch_fault section (shown
    /// by fascon regions; December 2026)
    pub catch_sites: Vec<CatchSite>,
}

/// 1 つの catch_fault の区間が異常のときに巻き戻すもの / what one catch_fault section rolls back on a fault
#[derive(Clone, Default)]
pub struct CatchSite {
    /// 関数の名前と区間の行 / the function name and the line of the section
    pub func: String,
    pub line: usize,
    /// 先頭を入口の印へ戻すバンプアリーナ / bump arenas whose top goes back to the entry mark
    pub bumps: Vec<String>,
    /// フレームリージョンの先頭を入口の印へ戻すか / whether the frame-region top goes back to the entry mark
    pub frame: bool,
    /// エラーの道でも解放するローカル（`名前: 型`） / locals dropped on the error path too (`name: type`)
    pub drops: Vec<String>,
    /// エラーの道で解放する一時値の数（呼び出しへ移した own・ハンドル、区間の値） / temporaries dropped on the error path
    /// (owns and handles moved into calls, the section value)
    pub temps: usize,
}

/// 生成中の catch_fault の区間の記録 / the record of a catch_fault section being generated
#[derive(Clone, Default)]
struct CatchRec {
    drops: Vec<String>,
    temps: usize,
}

/// 列の種類 / the kind of a column
#[derive(Clone, Copy, PartialEq, Eq)]
enum ColKind {
    /// 集計の列 agg[i] = 条件 ? 値 : 0（wide: u64、そうでなければ u32） / aggregate column (wide: u64, else u32)
    Agg { wide: bool },
    /// 絞り込みのビット列（生存 && 条件） / filter bit column (live && filter)
    Bits,
    /// 選択の鍵の列（生存 && 条件 ? enc(値) : NONE） / pick-key column (live && filter ? enc(value) : NONE)
    Key { it: IntTy, max: bool },
    /// 浮動小数点の選択の鍵の列（IEEE-754 の順序を保つ鍵 F20_KEY_F32 / F20_KEY_F64。NaN と死んだスロットは NONE）
    /// float pick-key column (the IEEE-754 order-preserving keys F20_KEY_F32 / F20_KEY_F64; NaN and dead slots are NONE)
    FKey { ft: FloatTy, max: bool },
}

/// 表に足す列 1 本（コンパイラが集計から決める） / one column added to a table (chosen by the compiler from the reductions)
struct DerivedCol {
    kind: ColKind,
    /// C の名前（`arena_<名前>.col.<name>`） / the C member name
    name: String,
    /// 値の C 式（要素は `(*v)`。Bits は空） / the value in C (the element is `(*v)`; empty for Bits)
    val: String,
    /// 条件の C 式（空 = 条件なし） / the filter in C (empty = none)
    cond: String,
    /// 列が読む要素のフィールドの道筋（これに届く書き込みだけが写しを作り直す） / element field paths the column reads
    /// (only writes reaching one of them rebuild the mirror)
    deps: Vec<Vec<String>>,
    lines: Vec<usize>,
}

/// `for id in @a` の集計がどの列を読むか / which columns a `for id in @a` reduction reads
#[derive(Clone)]
enum ColUse {
    /// 項ごとの集計の列 / one aggregate column per term
    Sum(Vec<usize>),
    Count(usize),
    /// last: `<=` / `>=`（同じ値なら後の添字） / last: `<=` / `>=` (the later index wins a tie)
    Pick { col: usize, last: bool },
    /// 項のどれかが完全列化の列を読む総和 / a sum where some term reads a True-SoA column
    SumT(Vec<SumSrc>),
    /// 完全列化の列の選択（mask: 条件のビット列。None なら生存ビットマップ） / a pick over a True-SoA column (mask: the
    /// filter bit column; None = the live bitmap)
    PickT { f: usize, mask: Option<usize>, last: bool },
}

/// 総和の項の読み先 / where a sum term is read from
#[derive(Clone, Copy)]
enum SumSrc {
    /// 写しの集計の列 / a mirrored aggregate column
    Col(usize),
    /// 完全列化の列（mask: 条件のビット列。None なら条件なし） / a True-SoA column (mask: the filter bit column; None = no filter)
    Ts { f: usize, mask: Option<usize> },
}

/// 総和の特殊化の項: 要素からのフィールドの道筋と、その整数型
/// a term of the sum specialization: the field path from the element and its integer type
struct RedTerm {
    path: Vec<String>,
    it: IntTy,
    /// 浮動小数点のフィールド（#[fast_math] の集計だけ。it は同じ幅の符号なし整数） / a float field (only in #[fast_math]
    /// reductions; it is the unsigned integer of the same width)
    fty: Option<FloatTy>,
}

struct RedPlan<'b> {
    acc: BindId,
    acc_it: IntTy,
    /// 浮動小数点の集計（#[fast_math]）: 列で走査できるときだけ使い、できなければふつうのループに戻す
    /// a float reduction (#[fast_math]): used only when columns serve it, otherwise the plain loop stays
    fty: Option<FloatTy>,
    kind: RedKind,
    /// Sum: 足すフィールド。MinMax: 比べて写すフィールド 1 個 / Sum: the fields added; MinMax: the one field compared and copied
    terms: Vec<RedTerm>,
    /// Count: 1 スロットあたりに足す定数 / Count: the constant added per qualifying slot
    count_c: u128,
    /// 絞り込みの条件（純粋。死んだスロットの 0 に対しても評価してよい） / the filter (pure; may be evaluated on dead, all-zero slots)
    conds: Vec<&'b Expr>,
    /// 本体が `if let Some(t) = @a.get(id)` で包まれていたか / whether the body was wrapped in `if let Some(t) = @a.get(id)`
    lookup: bool,
    elem_bind: Option<BindId>,
    var: BindId,
    /// MinMax: 最小なら true / true for a minimum
    less: bool,
    /// MinMax: `<` / `>`（最初に見つけた方が勝つ）なら true、`<=` / `>=`（最後が勝つ）なら false
    /// MinMax: true for `<` / `>` (the first one found wins), false for `<=` / `>=` (the last one wins)
    strict: bool,
    /// MinMax: `pick = Some(id)` / `pick = id` の pick / the pick of `pick = Some(id)` / `pick = id`
    pick: Option<BindId>,
}

/// マスク付き集計の文脈（どのローカルが何か） / context of a masked reduction (which local is which)
#[derive(Clone, Copy)]
struct RedCx {
    a: usize,
    var: BindId,
    elem: Option<BindId>,
    acc: Option<BindId>,
    pick: Option<BindId>,
}

struct LoopInfo {
    depth: usize,
    cont_label: Option<String>,
    /// C の 2 重ループで書いたとき、`break` の飛び先のラベル / the `break` target label when lowered to two nested C loops
    brk_label: Option<String>,
    brk_used: bool,
}

impl LoopInfo {
    fn new(depth: usize, cont_label: Option<String>) -> LoopInfo {
        LoopInfo { depth, cont_label, brk_label: None, brk_used: false }
    }
}

/// マスク付き集計の種類 / the kind of a masked reduction
/// 条件付き一括更新（Masked Column RMW）の割り当て: 完全列化のフィールド・条件のビット列・`+=` か `=` か
/// a masked column RMW assignment: the True-SoA field, the filter bit column, `+=` or `=`
#[derive(Clone, Copy)]
struct RmwUse {
    f: usize,
    mask: usize,
    add: bool,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum RedKind {
    /// フィールドの和（死んだスロットは 0 なので生存マスク不要） / a sum of fields (dead slots are zero: no live mask)
    Sum,
    /// 定数 c の和 = 条件を満たす生存スロットの数 × c / a sum of a constant c = c × the number of live slots that qualify
    Count,
    /// 最小・最大（と、その Id）。死んだスロットを生存マスクで外し、CSEL / CMOV で選ぶ
    /// minimum / maximum (and its Id): dead slots are masked out with the live bitmap and the pick is a CSEL / CMOV
    MinMax,
}

pub struct Cg<'a, 'p> {
    s: &'a Sema<'p>,
    fr: &'a FlowResults,
    src: &'a SourceFile,
    o: CgOpts,
    file_tag: String,
    types_out: String,
    glue_protos: String,
    glue_out: String,
    // 型の出力管理 / type emission bookkeeping
    emitted_structs: HashSet<usize>,
    emitting: HashSet<usize>,
    opt_done: HashSet<String>,
    need_drop: BTreeSet<usize>,
    need_own_drop: BTreeSet<usize>,
    /// fascon-gc: 解放の前に持ち主の変数・フィールドを NULL にする解放関数（fsc_own_drop_at_*） / fascon-gc: drop functions
    /// that clear the owning variable or field to NULL before freeing (fsc_own_drop_at_*)
    need_own_drop_at: BTreeSet<usize>,
    need_own_drop_at_ty: BTreeMap<String, Ty>,
    need_clone: BTreeSet<usize>,
    need_own_clone: BTreeSet<usize>,
    /// `own_alloc(T)` が使う 0 埋めの子作り（fsc_zfill_T） / zero-filled child builders used by `own_alloc(T)` (fsc_zfill_T)
    need_zfill: BTreeSet<usize>,
    /// 構造体でない own の解放・複製の糊（名前の部品 → 中身の型） / drop / clone glue of non-struct owns (name part → contents)
    need_own_drop_ty: BTreeMap<String, Ty>,
    need_own_clone_ty: BTreeMap<String, Ty>,
    /// 関数ポインタ型ごとの C の typedef 名 / the C typedef name per function pointer type
    fn_types: HashMap<Ty, String>,
    // 関数ごとの状態 / per-function state
    lines: Vec<String>,
    ind: usize,
    tmp: u32,
    names: HashMap<BindId, String>,
    used: HashSet<String>,
    scopes: Vec<Vec<BindId>>,
    loops: Vec<LoopInfo>,
    ret_ty: Ty,
    fn_c_names: HashMap<usize, String>,
    /// この関数が遅延フォールト `_flt` を使うか / whether this function uses the deferred-fault latch `_flt`
    flt_used: bool,
    /// 2 回目の生成で確定した「ラッチを使うか」（1 回目は None） / whether the latch is used, known in the second pass (None in the first)
    flt_known: Option<bool>,
    /// fascon-gc: 型記述子（前方宣言・本体・作ったもの） / type descriptors (forward declarations, bodies, done set)
    gc_desc_fwd: String,
    gc_desc_out: String,
    gc_desc_done: HashSet<String>,
    /// fascon-gc: この関数が根の枠を使うか（1 回目は None） / whether this function uses a root frame (None in the first pass)
    gc_known: Option<bool>,
    gc_used: bool,
    /// fascon-gc: この関数の根の番号・宣言の行を待っている根 / root numbers of this function, roots awaiting their declaration line
    gc_k: u32,
    gc_pending: Vec<(String, String)>,
    /// fascon-gc: gc_arena の Id 専用の射影列（列の番号, 指すヒープ） / Id-only projection columns (column, target heap)
    gc_cols: HashMap<usize, Vec<(usize, usize)>>,
    /// fascon-gc: この関数は共有の gc_arena に触れる（ループの頭に安全点）・rcu_read の深さ / this function touches a shared gc
    /// arena (safepoints at loop heads), rcu_read depth
    gc_poll_fn: bool,
    gc_rcu_depth: u32,
    /// fascon-gc: 回収を起こしうる関数（gc_collect・安全点・切り替えを推移的に含む。最初に使うときに求める）
    /// functions that may collect (gc_collect, safepoints or switches, transitively; computed on first use)
    gc_collectors: Option<Vec<bool>>,
    /// fascon-gc: いまの文で根に登録した一時値の番号（文の終わりで外す） / root numbers of temporaries registered in the
    /// current statement (removed at the end of the statement)
    gc_stmt_temps: Vec<u32>,
    /// fascon-gc: 根にした own を持つ一時値（受け手へ渡すときに根から外す） / fascon-gc: rooted temporaries holding own
    /// (removed from the roots when handed to their receiver)
    gc_own_temps: Vec<u32>,
    /// 値として読むだけの場所を下ろしている最中か（読み出しは番兵へ逸らさなくてよい）
    /// whether a place is being lowered for a pure read (reads need not be diverted to the sentinel)
    read_ctx: bool,
    /// これまでに出したラッチ付きアクセスの数（式の評価をコミット点より前へ出すための目印）
    /// latched accesses emitted so far (used to hoist their evaluation above a commit point)
    at_count: u32,
    reduce_out: String,
    reduce_n: usize,
    /// 次の own 式の根をフレームリージョンから取るか（エスケープしない let の初期化のときだけ立つ）
    /// whether the root of the next own expression comes from the frame region (set only for a non-escaping let)
    own_frame: bool,
    /// フレームに置いたローカルとその印 / locals placed in the frame region and their marks
    frame_marks: HashMap<BindId, String>,
    par_wrapped: Option<ExprId>,
    /// アリーナごとの列（collect_columns が全関数から集める） / columns per arena (collected from all functions)
    arena_cols: Vec<Vec<DerivedCol>>,
    /// 完全列化したフィールド（アリーナごと） / True-SoA fields (per arena)
    tsoa: Vec<Vec<TsField>>,
    /// 書き込みの多いフィールド（写しの列を作らない。書き込みの重み, 読み出しの重み） / write-heavy fields (no mirrored
    /// columns; write weight, read weight)
    ts_heavy: Vec<BTreeMap<String, (f64, f64)>>,
    /// ルックアップの束縛 → 完全列化のアリーナ / lookup bindings → their True-SoA arena
    bind_arena: HashMap<BindId, usize>,
    /// 非時間的ストアで書くループの中（アリーナ, フィールド） / inside a non-temporal loop (arena, fields)
    nt_cur: Option<(usize, Vec<String>)>,
    /// 直後の文が同じ列を読み直す一括上書きのループ / bulk-overwrite loops whose next statement reads the same column
    nt_reread: HashSet<ExprId>,
    /// 完全列化の表を回す `for id in @a` のループ変数 → スロットの添字の C 変数（証明済みの @a[id] は gen[] を読まずにこの添字を使う）
    /// the loop variable of a `for id in @a` over a True-SoA table → the C variable of its slot index (proven @a[id]
    /// accesses use it instead of rebuilding the index from gen[])
    loop_ix: HashMap<BindId, String>,
    /// `#[fast_math]`（ループ・関数）か --fast-math の範囲にある `for id in @a` のループ変数: 浮動小数点の集計を列で走査して
    /// よい（再結合を許す） / loop variables of `for id in @a` inside `#[fast_math]` (loop or function) or --fast-math:
    /// their float reductions may be served by columns (reassociation allowed)
    fast_vars: HashSet<BindId>,
    /// 条件付き一括更新（Masked Column RMW）に割り当てたループ / loops assigned to a masked column RMW
    rmw_use: HashMap<ExprId, RmwUse>,
    /// 整数の加算があふれる語から続ける逐次のループ: 始める語（とその間は特殊化しない） / the sequential loop that continues from
    /// the word where an integer add would overflow: the starting word (and no specialization meanwhile)
    rmw_start: Option<String>,
    rmw_off: bool,
    /// 列を読む集計（`for` の式 → 列） / reductions that read columns (`for` expression → columns)
    col_use: HashMap<ExprId, ColUse>,
    /// 次にこの式（`@a[i]`）の要素ポインタを作るとき、一時変数にも取っておく（書き込みのあとで写しを作り直すため）
    /// when the element pointer of this expression (`@a[i]`) is formed next, also keep it in a temporary (to rebuild
    /// the mirror after the write)
    arena_cap: Option<ExprId>,
    arena_cap_out: Option<String>,
    /// big-endian のフィールドの読み出しで、入れ替えを掛けている最中の式 / the big-endian field read being wrapped right now
    be_skip: Option<ExprId>,
    /// スコープの出口で出す写しの作り直し（get_mut の束縛 → C の文） / mirror rebuilds emitted at scope exits
    /// (get_mut binding → C statement)
    exit_mirror: HashMap<BindId, String>,
    /// 一部の列だけを作り直す関数が要る組（アリーナごとの列のビットの集合） / column subsets that need their own rebuild
    /// function (bit sets per arena)
    mirror_masks: Vec<BTreeSet<u64>>,
    /// この関数が呼び出しリージョンになっているバンプアリーナ（出口で先頭を巻き戻す） / bump arenas this function is a call
    /// region of (their top is rewound at its exits)
    rewinds: Vec<usize>,
    /// 暗号モード: いまの関数の出口で消すスタックの見積もり（バイト。crypto:: の境界の呼び出しがある関数だけ）
    /// crypto mode: the estimated stack (bytes) the current function zeroes on exit (only functions with crypto:: boundary
    /// calls)
    scrub_now: Option<u64>,
    /// 使ったスタックの掃除の大きさ（関数を 1 つずつ出す） / the stack-scrub sizes used (one function each)
    scrub_sizes: std::collections::BTreeSet<u64>,
    /// 生成中の catch_fault（飛び先のラベル, 失敗の符号の変数, 区間の始まりのスコープの深さ）/ the catch_fault sections being
    /// generated (target label, failure-code variable, scope depth at the start of the section)
    catch_stack: Vec<(String, String, usize)>,
    /// catch_fault の局所回復（2026-12）: 生成中の区間ごとの記録（巻き戻すバンプアリーナ・フレームの印・エラーの道で解放する値）
    /// catch_fault local recovery (December 2026): one record per section being generated (bump arenas to rewind, the
    /// frame mark, values dropped on the error path)
    catch_recs: Vec<CatchRec>,
    /// 次のコミット点のエラーの道で解放する一時値（catch_fault の中と、そこから呼ばれる関数だけ。呼び出しへ移した own・
    /// ハンドルなど） / temporaries dropped on the error path of the next commit point (inside catch_fault and the functions
    /// it calls only: owns and handles already moved into a call's arguments, ...)
    commit_temps: Vec<(Ty, String)>,
    /// どこかの catch_fault が巻き戻しを出したか（FASCON2_FAULT_RECOVERY を定義する） / whether some catch_fault emitted a
    /// rollback (FASCON2_FAULT_RECOVERY gets defined)
    fault_recovery: bool,
    /// #[syscall(N)] で Result を返す関数を生成中なら、その Result の C の型 / the C Result type while generating a #[syscall(N)]
    /// function that returns a Result
    syscall_v2_ret: Option<String>,
    /// catch_fault の区間から（推移的に）呼ばれる関数: コミット点で止まらず、ラッチをコアごとの保留に移して戻る
    /// functions called (transitively) from catch_fault sections: at commit points they move the latch into the per-core
    /// pending word and return instead of stopping
    propagate_fns: HashSet<usize>,
    cur_fn: usize,
    /// 今いる `for id in @a`（ビットマップで回すもの）のアリーナとループの場所 / the arenas and sites of the enclosing
    /// `for id in @a` loops (the bitmap-driven ones)
    arena_loops: Vec<(usize, crate::span::Span)>,
    /// generic-os: 外から来た値（ユーザー・デバイス・回線・C）に由来する添字の式（Spectre v1 のマスク + CSDB を入れる）
    /// generic-os: index expressions derived from outside data (user, device, network, C); they get the Spectre v1 mask + CSDB
    spectre_idx: HashSet<ExprId>,
    /// static の初期化子を生成中（PAC の署名をしない: 表は読み取り専用で、読み出すときに署名する）
    /// generating static initializers (no PAC signing: the tables are read-only and are signed when read)
    in_static_init: bool,
    pub report: CgReport,
}

const C_RESERVED: &[&str] = &[
    "auto", "break", "case", "char", "const", "continue", "default", "do", "double", "else", "enum", "extern", "float", "for", "goto", "if",
    "inline", "int", "long", "register", "restrict", "return", "short", "signed", "sizeof", "static", "struct", "switch", "typedef", "union",
    "unsigned", "void", "volatile", "while", "bool", "true", "false", "NULL", "errno", "stdin", "stdout", "stderr", "offsetof", "assert", "EOF",
    "main", "memcpy", "memset", "memmove", "memcmp", "exit", "abort", "printf", "malloc", "free", "int8_t", "int16_t", "int32_t", "int64_t",
    "uint8_t", "uint16_t", "uint32_t", "uint64_t", "intptr_t", "uintptr_t", "size_t",
];

fn c_escape(s: &str) -> String {
    let mut out = String::from("\"");
    for b in s.bytes() {
        match b {
            b'"' => out.push_str("\\\""),
            b'\\' => out.push_str("\\\\"),
            b'\n' => out.push_str("\\n"),
            b'\t' => out.push_str("\\t"),
            b'\r' => out.push_str("\\r"),
            0x20..=0x7e => out.push(b as char),
            // 8 進 3 桁は長さが固定なので後続の文字と混ざらない / 3-digit octal has a fixed length
            _ => out.push_str(&format!("\\{:03o}", b)),
        }
    }
    out.push('"');
    out
}

fn arith_suffix(it: IntTy) -> &'static str {
    it.name()
}

impl<'a, 'p> Cg<'a, 'p> {
    pub fn new(s: &'a Sema<'p>, fr: &'a FlowResults, src: &'a SourceFile, o: CgOpts) -> Cg<'a, 'p> {
        let file_tag = std::path::Path::new(&src.path).file_name().map(|x| x.to_string_lossy().to_string()).unwrap_or_else(|| src.path.clone());
        Cg {
            s,
            fr,
            src,
            o,
            file_tag,
            types_out: String::new(),
            glue_protos: String::new(),
            glue_out: String::new(),
            emitted_structs: HashSet::new(),
            emitting: HashSet::new(),
            opt_done: HashSet::new(),
            need_drop: BTreeSet::new(),
            need_own_drop: BTreeSet::new(),
            need_own_drop_at: BTreeSet::new(),
            need_own_drop_at_ty: BTreeMap::new(),
            need_clone: BTreeSet::new(),
            need_own_clone: BTreeSet::new(),
            need_zfill: BTreeSet::new(),
            need_own_drop_ty: BTreeMap::new(),
            need_own_clone_ty: BTreeMap::new(),
            fn_types: HashMap::new(),
            lines: Vec::new(),
            ind: 1,
            tmp: 0,
            names: HashMap::new(),
            used: HashSet::new(),
            scopes: Vec::new(),
            loops: Vec::new(),
            ret_ty: Ty::Unit,
            fn_c_names: HashMap::new(),
            flt_used: false,
            flt_known: None,
            gc_desc_fwd: String::new(),
            gc_desc_out: String::new(),
            gc_desc_done: HashSet::new(),
            gc_known: None,
            gc_used: false,
            gc_k: 0,
            gc_pending: Vec::new(),
            gc_cols: HashMap::new(),
            gc_poll_fn: false,
            gc_rcu_depth: 0,
            gc_collectors: None,
            gc_stmt_temps: Vec::new(),
            gc_own_temps: Vec::new(),
            read_ctx: false,
            at_count: 0,
            reduce_out: String::new(),
            reduce_n: 0,
            own_frame: false,
            frame_marks: HashMap::new(),
            par_wrapped: None,
            arena_cols: Vec::new(),
            tsoa: Vec::new(),
            ts_heavy: Vec::new(),
            bind_arena: HashMap::new(),
            nt_cur: None,
            nt_reread: HashSet::new(),
            loop_ix: HashMap::new(),
            fast_vars: fast_math_vars(s),
            rmw_use: HashMap::new(),
            rmw_start: None,
            rmw_off: false,
            col_use: HashMap::new(),
            arena_cap: None,
            arena_cap_out: None,
            be_skip: None,
            exit_mirror: HashMap::new(),
            mirror_masks: Vec::new(),
            rewinds: Vec::new(),
            scrub_now: None,
            scrub_sizes: std::collections::BTreeSet::new(),
            catch_stack: Vec::new(),
            catch_recs: Vec::new(),
            commit_temps: Vec::new(),
            fault_recovery: false,
            syscall_v2_ret: None,
            propagate_fns: HashSet::new(),
            cur_fn: usize::MAX,
            arena_loops: Vec::new(),
            spectre_idx: HashSet::new(),
            in_static_init: false,
            report: CgReport::default(),
        }
    }

    fn c(&self, ja: &str, en: &str) -> String {
        self.o.lang.pick(ja, en).to_string()
    }

    fn line_of(&self, sp: Span) -> usize {
        self.src.line_of(sp.lo) + 1
    }

    fn site(&self, sp: Span) -> String {
        let (l, c) = self.src.line_col(sp.lo);
        c_escape(&format!("{}:{}:{}", self.file_tag, l + 1, c + 1))
    }

    fn emit(&mut self, s: impl AsRef<str>) {
        let pad = "    ".repeat(self.ind);
        for l in s.as_ref().lines() {
            self.lines.push(format!("{}{}", pad, l));
            if !self.gc_pending.is_empty() {
                let l2 = l.to_string();
                self.gc_after_line(&l2);
            }
        }
    }

    fn new_tmp(&mut self, base: &str) -> String {
        self.tmp += 1;
        format!("_{}{}", base, self.tmp)
    }

    fn ty(&self, e: &Expr) -> Ty {
        self.s.expr_ty[e.id as usize].clone()
    }

    fn local(&self, b: BindId) -> &crate::sema::LocalInfo {
        self.s.locals[b as usize].as_ref().expect("local info")
    }

    // ───────────── 型 / types ─────────────

    fn struct_name(&self, sid: usize) -> String {
        format!("fsc_{}", self.s.t.structs[sid].name)
    }

    fn id_name(&self, a: usize) -> String {
        format!("fsc_Id_{}", self.s.t.arenas[a].name)
    }

    /// プログラムが f32 / f64 を使うか（式・ローカル・構造体のフィールド・static・関数の型のどこかに） / whether the program
    /// uses f32 / f64 (in any expression, local, struct field, static or function signature)
    /// gpu_arena を使うか / whether the program has a gpu_arena
    fn uses_gpu(&self) -> bool {
        self.s.t.arenas.iter().any(|a| a.gpu)
    }

    /// qpu_arena を使うか / whether the program has a qpu_arena
    fn uses_qpu(&self) -> bool {
        self.s.t.arenas.iter().any(|a| a.qpu && !a.accel())
    }

    fn uses_float(&self) -> bool {
        let is_f = |t: &Ty| matches!(t, Ty::Float(_) | Ty::FloatVar(_));
        let s = self.s;
        // photonic_arena / quantum_arena: 素子・ゲートはいつも実数（double）の引数を運ぶ（糖衣でも汎用の形でも同じ C）
        // photonic_arena / quantum_arena: elements and gates always carry real (double) parameters (the same C for sugar
        // and the generic form)
        s.t.arenas.iter().any(|a| a.accel())
            || s.expr_ty.iter().any(|t| crate::universal::ty_contains(s, t, &is_f))
            || s.t.structs.iter().any(|st| st.fields.iter().any(|f| crate::universal::ty_contains(s, &f.ty, &is_f)))
            || s.t.statics.iter().any(|st| crate::universal::ty_contains(s, &st.ty, &is_f))
            || s.t.fns.iter().any(|f| f.params.iter().any(|p| crate::universal::ty_contains(s, &p.ty, &is_f)) || crate::universal::ty_contains(s, &f.ret, &is_f))
    }

    fn mangle(&self, t: &Ty) -> String {
        match t {
            Ty::Int(i) => i.name().to_string(),
            Ty::Bool => "bool".to_string(),
            Ty::Str => "Str".to_string(),
            Ty::Slice(_) => "slice".to_string(),
            Ty::Unit => "unit".to_string(),
            Ty::Struct(s) => self.s.t.structs[*s].name.clone(),
            Ty::Option(i) => format!("Opt_{}", self.mangle(i)),
            Ty::Own(i) => format!("Own_{}", self.mangle(i)),
            Ty::Id(a) => format!("Id_{}", self.s.t.arenas[*a].name),
            Ty::Dma(a) => format!("Dma_{}", self.s.t.arenas[*a].name),
            Ty::Float(f) => f.name().to_string(),
            Ty::GpuBuf(a) => format!("{}_{}", if self.s.t.arenas[*a].spe { "SpeBuf" } else { "GpuBuf" }, self.s.t.arenas[*a].name),
            Ty::GpuFence(a) => format!("{}_{}", if self.s.t.arenas[*a].spe { "SpeFence" } else { "GpuFence" }, self.s.t.arenas[*a].name),
            Ty::Qubit(a) => format!("{}_{}", if self.s.t.arenas[*a].photonic { "OptMode" } else { "Qubit" }, self.s.t.arenas[*a].name),
            Ty::QReg(a, n) => format!("{}{}_{}", if self.s.t.arenas[*a].photonic { "OptBus" } else { "QReg" }, n, self.s.t.arenas[*a].name),
            Ty::QpuFence(a) => format!("{}_{}", if self.s.t.arenas[*a].photonic { "OptFence" } else { "QpuFence" }, self.s.t.arenas[*a].name),
            Ty::Array(e, n) => format!("arr{}_{}", n, self.mangle(e)),
            Ty::Ref(_, i) => format!("Ref_{}", self.mangle(i)),
            Ty::Fn(ps, r) => format!("Fn{}_{}_{}", ps.len(), ps.iter().map(|p| self.mangle(p)).collect::<Vec<_>>().join("_"), self.mangle(r)),
            Ty::Result(a, b) => format!("Res_{}_{}", self.mangle(a), self.mangle(b)),
            Ty::Fault => "Fault".to_string(),
            Ty::User(i) => format!("User_{}", self.mangle(i)),
            Ty::DmaOwn(i) => format!("DmaOwn_{}", self.mangle(i)),
            Ty::MmioBind(s) => format!("Mmio_{}", self.s.t.structs[*s].name),
            _ => "err".to_string(),
        }
    }

    /// Result<T, E> の C の型: Option と同じ並び（is_some = 成功・value = 成功値）に失敗値 err を足した構造体
    /// the C type of Result<T, E>: Option's layout (is_some = success, value = the success value) plus the failure err
    fn res_name(&mut self, t: &Ty, e: &Ty) -> String {
        let name = format!("fsc_{}", self.mangle(&Ty::Result(Box::new(t.clone()), Box::new(e.clone()))));
        if !self.opt_done.contains(&name) {
            self.opt_done.insert(name.clone());
            self.ensure_value_type(t);
            self.ensure_value_type(e);
            let vd = if matches!(t, Ty::Unit | Ty::Never | Ty::Err) { "uint8_t value".to_string() } else { self.cdecl(t, "value") };
            let ed = self.cdecl(e, "err");
            let disp = self.s.t.display(&Ty::Result(Box::new(t.clone()), Box::new(e.clone())));
            let _ = writeln!(self.types_out, "/* {} — {} */\ntypedef struct {{\n    bool is_some;\n    {};\n    {};\n}} {};\n", disp, self.c("is_some = Ok", "is_some = Ok"), vd, ed, name);
        }
        name
    }

    pub fn generate(mut self) -> (String, CgReport) {
        let prog = self.s.prog;
        // 関数の C 名 / C names of functions
        let struct_names: HashSet<String> = self.s.t.structs.iter().map(|s| format!("fsc_{}", s.name)).collect();
        for (fi, f) in self.s.t.fns.iter().enumerate() {
            let mut n = if f.is_main { "fascon2_main".to_string() } else { format!("fsc_{}", f.name) };
            if struct_names.contains(&n) {
                n.push_str("_fn");
            }
            // `extern "C" fn` の公開（本体あり）は C の名前そのまま / an export to C keeps its bare C name
            if f.extern_c == Some(true) {
                n = f.name.clone();
            }
            self.fn_c_names.insert(fi, n);
        }
        self.propagate_fns = self.compute_propagate();
        // Id の型 / Id types
        let mut ids = String::new();
        for (ai, a) in self.s.t.arenas.iter().enumerate() {
            let k = arena_k(a.cap);
            if a.bump {
                let _ = writeln!(
                    ids,
                    "typedef f20_bid_t {}; /* Id<{}> ({}): {} */",
                    self.id_name(ai),
                    a.name,
                    "bump_arena",
                    self.c(
                        &format!("64 ビット [世代 {} ビット | 添字 {} ビット]（K = {}、0 = None）", 64 - k, k, k),
                        &format!("64 bits [generation {} bits | index {} bits] (K = {}, 0 = None)", 64 - k, k, k)
                    )
                );
                continue;
            }
            if self.o.profile.id64() {
                // generic-os: 64 ビット [上位 32 = 世代 | 下位 32 = 添字]。表の大きさ（2^K）とソースの書き方は変わらない
                // generic-os: 64 bits [upper 32 = generation | lower 32 = index]; the table size (2^K) and the source are unchanged
                let _ = writeln!(
                    ids,
                    "typedef f20_id_t {}; /* Id<{}>: {} */",
                    self.id_name(ai),
                    a.name,
                    self.c(
                        &format!("64 ビット [世代 32 ビット | 添字 32 ビット（表は 2^{} スロット）]（0ULL = None）", k),
                        &format!("64 bits [generation 32 bits | index 32 bits (the table has 2^{} slots)] (0ULL = None)", k)
                    )
                );
                continue;
            }
            let _ = writeln!(
                ids,
                "typedef f20_id_t {}; /* Id<{}>: {} */",
                self.id_name(ai),
                a.name,
                self.c(
                    &format!("[世代 {} ビット | 添字 {} ビット]（K = {}、0 = None）", 32 - k, k, k),
                    &format!("[generation {} bits | index {} bits] (K = {}, 0 = None)", 32 - k, k, k)
                )
            );
        }
        // 構造体（依存順） / structs (dependency order)
        for sid in 0..self.s.t.structs.len() {
            self.emit_struct(sid);
        }
        // アリーナの要素型・static の型も先に / element types of arenas and static types too
        for a in self.s.t.arenas.clone() {
            self.ensure_value_type(&a.elem);
        }
        for st in self.s.t.statics.clone() {
            self.ensure_value_type(&st.ty);
        }
        // static の初期値が使う関数ポインタの関数は、static より前に宣言する / functions whose pointers appear in static
        // initializers are declared before the statics
        let mut early_protos = String::new();
        {
            let mut seen = Vec::new();
            let ids = self.static_init_ids();
            for (fi, eid, _) in &self.s.fn_value_sites {
                if ids.contains(eid) && !seen.contains(fi) {
                    seen.push(*fi);
                }
            }
            seen.sort_unstable();
            for fi in seen {
                let sig = self.fn_sig(fi);
                let _ = writeln!(early_protos, "static FASCON_MAYBE_UNUSED {};", sig);
            }
        }
        // static
        let mut statics = String::new();
        for item in &prog.items {
            if let Item::Static(sd) = item {
                if let Some(&si) = self.s.t.static_by_name.get(&sd.name) {
                    let ty = self.s.t.statics[si].ty.clone();
                    let init = match self.s.embeds.get(&si) {
                        // `embed("..")`: ファイルの中身（残りは 0） / the bytes of the file (the rest is zero)
                        Some(bytes) if bytes.is_empty() => "{ 0 }".to_string(),
                        Some(bytes) => {
                            let rows: Vec<String> = bytes.chunks(24).map(|c| format!("    {}", c.iter().map(|b| b.to_string()).collect::<Vec<_>>().join(","))).collect();
                            format!("{{\n{}\n}}", rows.join(",\n"))
                        }
                        None => {
                            self.in_static_init = true;
                            let v = self.const_init(&sd.value, &ty);
                            self.in_static_init = false;
                            v
                        }
                    };
                    let d = self.cdecl(&ty, &format!("fsc_{}", sd.name));
                    // seq のステップの番号・行き先に書いた static は値になって C で使われないことがある（2026-12）
                    // a static written as a seq step number or target becomes a value and may go unused in C (December 2026)
                    let mu = if self.s.prog.seqs.iter().any(|q| q.statics.contains(&sd.name)) { "FASCON_MAYBE_UNUSED " } else { "" };
                    let _ = writeln!(statics, "static {}const {} = {}; /* {} {} */", mu, d, init, self.c("line", "line"), self.line_of(sd.span));
                }
            }
        }
        // 列: 全関数の `for id in @a` の集計から、どの表にどの列を足すかを先に決める（アリーナの型を出す前に要る）
        // columns: decide from every function's `for id in @a` reductions which columns each table gets (needed before
        // the arena types are emitted)
        self.collect_columns();
        // アリーナ / arenas
        let mut arenas = String::new();
        for ai in 0..self.s.t.arenas.len() {
            let mut a = if self.s.t.arenas[ai].bump { self.gen_bump(ai) } else { self.gen_arena(ai) };
            if self.mag_arena(ai) {
                a = self.gen_mag_arena(ai, a);
            }
            if self.s.process_arenas.contains(&ai) {
                a = self.gen_process_cols(ai, a);
            }
            if self.smp_on() && !self.s.t.arenas[ai].shared && !self.s.t.arenas[ai].dma && !self.s.t.arenas[ai].gpu && !self.s.t.arenas[ai].qpu && !self.s.t.arenas[ai].spe {
                // マルチコア: ふつうのアリーナはコアごとに 1 つの実体（TLS）。アクセスのコードは 1 コアのときと同じで、ロックも
                // アトミック命令も入らない
                // multi-core: a plain arena has one instance per core (TLS); the access code is the single-core code, with no
                // locks and no atomic instructions
                let n = self.s.t.arenas[ai].name.clone();
                a = a.replace(&format!("static f20_arena_t({n}) arena_{n} F20_ARENA_STORAGE(f20_arena_t({n}))", n = n), &format!("static F20_PERCPU f20_arena_t({n}) arena_{n} F20_PERCPU_STORAGE", n = n));
            }
            arenas.push_str(&a);
            if self.s.t.arenas[ai].task_stack.is_some() {
                let t = self.gen_task_arena(ai);
                arenas.push_str(&t);
                if let Some(u) = self.s.t.umems.iter().find(|u| u.task == ai).cloned() {
                    let n = self.s.t.arenas[ai].name.clone();
                    let id = self.id_name(ai);
                    let et = self.cty(&self.s.t.arenas[ai].elem.clone());
                    let c1 = self.c(
                        "user_mem: タスクごとのユーザーメモリ（2 MiB 境界。起動時には 0 にせず、start_user がそのタスクの分だけ 0 にする）。EL0 からは全タスク同じ仮想番地に見える",
                        "user_mem: per-task user memory (2 MiB aligned; not zeroed at boot, start_user zeroes the block of its task). Every task sees it at the same virtual address from EL0",
                    );
                    let c2 = self.c("EL0 のタスクの生成: スロットの確保・ユーザーメモリの 0 埋め・EL0 の文脈の用意を 1 つの閉じた区間で行う", "creating an EL0 task: allocate the slot, zero its user memory and set up the EL0 context in one closed section");
                    let c3 = self.c("カーネルから見たそのタスクのユーザーメモリの窓（Id が無効なら NULL）", "the window over that task's user memory as seen by the kernel (NULL for an invalid Id)");
                    let _ = write!(
                        arenas,
                        "/* {c1} */\n#define UMEM_{un}_SIZE UINT64_C({size:#x})\n#define UMEM_{un}_VA UINT64_C({va:#x})\nstatic uint8_t fsc_umem_{un}[ARENA_{n}_CAP][UMEM_{un}_SIZE] __attribute__((aligned(0x200000), section(\".bss.fascon_user\")));\n\
/* {c2} */\nstatic FASCON_MAYBE_UNUSED {id} arena_{n}_start_user(const {et} *v, uint64_t entry, uint64_t sp) {{\n    const uint64_t im = fascon_plat_irq_save();\n    {id} id = arena_{n}_alloc(v);\n    if (id != 0u) {{\n        const uint32_t i = F20_ID_INDEX(id, ARENA_{n}_K);\n        if (!fascon_plat_task_create_user(i, id, entry, sp, fsc_task_stacks_{n}[i], ARENA_{n}_STACK, fsc_task_exit_{n})) {{\n            (void)arena_{n}_free(id);\n            id = 0u;\n        }}\n    }}\n    fascon_plat_irq_restore(im);\n    return id;\n}}\n\
/* {c3} */\nstatic inline FASCON_MAYBE_UNUSED f20_slice_t *umem_{un}_of(f20_slice_t *w, {id} id) {{\n    if (arena_{n}_get(id) == NULL) return NULL;\n    w->p = fsc_umem_{un}[F20_ID_INDEX(id, ARENA_{n}_K)];\n    w->n = UMEM_{un}_SIZE;\n    return w;\n}}\n\n",
                        c1 = c1, c2 = c2, c3 = c3, un = u.name, n = n, id = id, et = et, size = u.size, va = u.at
                    );
                    // generic-os: スタックは守りページ込みの大きさ（配列の要素の大きさ）で渡す / generic-os passes the size including the guard page
                    if self.o.profile == crate::target::Profile::GenericOs {
                        let from = format!("fsc_task_stacks_{n}[i], ARENA_{n}_STACK, fsc_task_exit_{n}", n = n);
                        let to = format!("fsc_task_stacks_{n}[i], sizeof fsc_task_stacks_{n}[i], fsc_task_exit_{n}", n = n);
                        arenas = arenas.replace(&from, &to);
                    }
                    if self.smp_on() {
                        // マルチコア: タスクの表はコアごとの実体なので、ユーザーメモリもコアごと（[コア][スロット][大きさ]）
                        // multi-core: the task table is per core, so user memory is per core as well ([core][slot][size])
                        let un = u.name.clone();
                        arenas = arenas
                            .replace(&format!("static uint8_t fsc_umem_{un}[ARENA_{n}_CAP][UMEM_{un}_SIZE]", un = un, n = n), &format!("static uint8_t fsc_umem_{un}[FASCON2_MAX_CPUS][ARENA_{n}_CAP][UMEM_{un}_SIZE]", un = un, n = n))
                            .replace(&format!("w->p = fsc_umem_{un}[F20_ID_INDEX(id, ARENA_{n}_K)];", un = un, n = n), &format!("w->p = fsc_umem_{un}[F20_CORE_INDEX()][F20_ID_INDEX(id, ARENA_{n}_K)];", un = un, n = n));
                    }
                }
                if self.smp_on() {
                    // マルチコア: カーネルスタックもコアごと（タスクの表のスロット i はコアごとに別のタスク）
                    // multi-core: kernel stacks per core as well (slot i of the task table is a different task on each core)
                    let n = self.s.t.arenas[ai].name.clone();
                    let decl_from = format!("static uint8_t fsc_task_stacks_{n}[ARENA_{n}_CAP]", n = n);
                    let decl_to = format!("static uint8_t fsc_task_stacks_{n}[FASCON2_MAX_CPUS][ARENA_{n}_CAP]", n = n);
                    arenas = arenas.replace(&decl_from, &decl_to).replace(&format!("fsc_task_stacks_{n}[i]", n = n), &format!("fsc_task_stacks_{n}[F20_CORE_INDEX()][i]", n = n));
                }
            }
            if self.s.t.arenas[ai].dma {
                let n = self.s.t.arenas[ai].name.clone();
                let id = self.id_name(ai);
                let c = self.c(
                    "dma_arena: スロットごとの「貸し出し中」の印。lend はハンドルを消して印を立て、reclaim は範囲内かつ印のある添字にだけハンドルを返す",
                    "dma_arena: one lent mark per slot; lend consumes the handle and sets the mark, reclaim returns a handle only for an index that is in range and marked",
                );
                let mk = if self.o.profile.id64() { format!("F20_ID_MAKE(arena_{n}.gen[raw], raw, ARENA_{n}_K)", n = n) } else { format!("((uint32_t)arena_{n}.gen[raw] << ARENA_{n}_K) | raw", n = n) };
                let _ = write!(
                    arenas,
                    "/* {c} */\nstatic uint8_t arena_{n}_lent[F20_SLOTS(ARENA_{n}_K) + 1u];\nstatic inline FASCON_MAYBE_UNUSED void arena_{n}_lend({id} h) {{\n    if (arena_{n}_get(h) != NULL) {{\n        fascon_plat_dma_sync(arena_{n}_slot(h), sizeof(arena_{n}.slot[0].v), 1);\n        arena_{n}_lent[F20_ID_INDEX(h, ARENA_{n}_K)] = 1u;\n    }}\n}}\nstatic inline FASCON_MAYBE_UNUSED {id} arena_{n}_reclaim(uint32_t raw) {{\n    if (raw >= F20_SLOTS(ARENA_{n}_K) || !arena_{n}_lent[raw]) return 0u;\n    arena_{n}_lent[raw] = 0u;\n    const {id} h = ({id})({mk});\n    if (arena_{n}_get(h) == NULL) return 0u;\n    fascon_plat_dma_sync(arena_{n}_slot(h), sizeof(arena_{n}.slot[0].v), 0);\n    return h;\n}}\n\n",
                    c = c, n = n, id = id, mk = mk
                );
            }
        }
        // gpu_arena: スロットごとの「装置にある」印（dispatch の番号）と装置の引換券。dispatch はハンドルを消して印を付け、
        // reclaim は同じ番号の引換券にだけ、仕事が終わっていればハンドルを返す
        // gpu_arena: a per-slot "on the device" mark (the dispatch's sequence number) and the platform's fence. dispatch
        // consumes the handle and sets the mark; reclaim returns the handle only for a ticket with the same number, once
        // the work is done
        let gpus: Vec<usize> = (0..self.s.t.arenas.len()).filter(|&a| self.s.t.arenas[a].gpu).collect();
        for (gi, &ai) in gpus.iter().enumerate() {
            let n = self.s.t.arenas[ai].name.clone();
            let id = self.id_name(ai);
            let mk = if self.o.profile.id64() { format!("F20_ID_MAKE(arena_{n}.gen[i], i, ARENA_{n}_K)", n = n) } else { format!("((uint32_t)arena_{n}.gen[i] << ARENA_{n}_K) | i", n = n) };
            let c1 = self.c(
                "gpu_arena: fly[i] = 0 なら CPU がスロットを持つ、それ以外は装置へ出した dispatch の番号。tok[i] はプラットフォーム層の引換券",
                "gpu_arena: fly[i] = 0 means the CPU owns the slot, otherwise it is the number of the dispatch that sent it to the device; tok[i] is the platform layer's fence",
            );
            let c2 = self.c(
                "装置へ出す: 最初の 1 回でスロットの配列を登録（ピン留め）し、ハンドルを番号付きの引換券 [番号 32 | 添字 32] に替える",
                "offload: the first call registers (pins) the slot array; the handle becomes a numbered ticket [number 32 | index 32]",
            );
            let c3 = self.c(
                "回収: 番号が合い、仕事が終わっていればハンドルを作り直して返す（wait = 1 なら終わるまで待つ）。古い・2 度目の引換券は 0（None）",
                "reclaim: when the number matches and the work is done, rebuild and return the handle (wait = 1 waits until it is done); a stale or second ticket gives 0 (None)",
            );
            let _ = write!(
                arenas,
                "/* {c1} */\n#define ARENA_{n}_GPU_ID {gi}u\nstatic uint32_t arena_{n}_gpu_seq;\nstatic uint8_t arena_{n}_gpu_on;\nstatic uint32_t arena_{n}_gpu_fly[F20_SLOTS(ARENA_{n}_K) + 1u];\nstatic uint64_t arena_{n}_gpu_tok[F20_SLOTS(ARENA_{n}_K) + 1u];\n\
/* {c2} */\nstatic FASCON_MAYBE_UNUSED uint64_t arena_{n}_dispatch(uint32_t kernel, uint64_t grid, uint64_t block, {id} h) {{\n    if (FASCON_UNLIKELY(arena_{n}_get(h) == NULL)) fascon_plat_kernel_panic(FASCON_PANIC_GPU, \"gpu_arena {n}: dispatch with a stale handle\");\n    if (FASCON_UNLIKELY(!arena_{n}_gpu_on)) {{\n        f20_gpu_register(&arena_{n}.slot[0], sizeof arena_{n}.slot, ARENA_{n}_GPU_ID);\n        arena_{n}_gpu_on = 1u;\n    }}\n    const uint32_t i = F20_ID_INDEX(h, ARENA_{n}_K);\n    uint32_t seq = arena_{n}_gpu_seq + 1u;\n    if (seq == 0u) seq = 1u;\n    arena_{n}_gpu_seq = seq;\n    arena_{n}_gpu_fly[i] = seq;\n    arena_{n}_gpu_tok[i] = f20_gpu_dispatch(ARENA_{n}_GPU_ID, i, kernel, grid, block, &arena_{n}.slot[i].v);\n    return ((uint64_t)seq << 32) | (uint64_t)i;\n}}\n\
/* {c3} */\nstatic FASCON_MAYBE_UNUSED {id} arena_{n}_reclaim(uint64_t f, int wait) {{\n    const uint32_t i = (uint32_t)f, seq = (uint32_t)(f >> 32);\n    if (i >= F20_SLOTS(ARENA_{n}_K) || seq == 0u || arena_{n}_gpu_fly[i] != seq) return 0u;\n    if (wait) {{\n        f20_gpu_wait(arena_{n}_gpu_tok[i]);\n    }} else if (!f20_gpu_poll(arena_{n}_gpu_tok[i])) {{\n        return 0u;\n    }}\n    arena_{n}_gpu_fly[i] = 0u;\n    return ({id})({mk});\n}}\n\n",
                c1 = c1, c2 = c2, c3 = c3, n = n, id = id, mk = mk, gi = gi
            );
        }
        if !gpus.is_empty() {
            let c1 = self.c(
                "gpu_arena の記述子（プラットフォーム層が arena_id と添字からスロットの要素の番地を求める: base + 添字 × stride）",
                "gpu_arena descriptors (the platform layer finds a slot's element from arena_id and the index: base + index × stride)",
            );
            let c2 = self.c(
                "カーネルの登録簿: FASCON_GPU_KERNEL(番号) が起動前に登録し、PC のワーカースレッドと --gpu=off の実行がここで引く",
                "the kernel registry: FASCON_GPU_KERNEL(id) registers before start-up; the PC worker thread and --gpu=off runs look kernels up here",
            );
            let rows: Vec<String> = gpus.iter().map(|&ai| {
                let n = self.s.t.arenas[ai].name.clone();
                format!("    {{ \"{n}\", (void *)&arena_{n}.slot[0], sizeof arena_{n}.slot, sizeof arena_{n}.slot[0], sizeof arena_{n}.slot[0].v }},", n = n)
            }).collect();
            let _ = write!(
                arenas,
                "/* {c1} */\nconst FasconGpuArena fascon2_gpu_arenas[] = {{\n{rows}\n}};\nconst uint32_t fascon2_gpu_arena_count = {cnt}u;\n\
/* {c2} */\nstatic struct {{\n    uint32_t id;\n    fascon_gpu_kernel_fn fn;\n}} fascon__gpu_kernels[FASCON2_GPU_KERNELS_MAX];\nstatic uint32_t fascon__gpu_kernel_count;\nvoid fascon_gpu_kernel_register(uint32_t kernel_id, fascon_gpu_kernel_fn fn) {{\n    for (uint32_t k = 0u; k < fascon__gpu_kernel_count; k++) {{\n        if (fascon__gpu_kernels[k].id == kernel_id) {{\n            fascon__gpu_kernels[k].fn = fn;\n            return;\n        }}\n    }}\n    if (fascon__gpu_kernel_count >= FASCON2_GPU_KERNELS_MAX) fascon_plat_kernel_panic(FASCON_PANIC_GPU, \"too many GPU kernels (FASCON2_GPU_KERNELS_MAX)\");\n    fascon__gpu_kernels[fascon__gpu_kernel_count].id = kernel_id;\n    fascon__gpu_kernels[fascon__gpu_kernel_count].fn = fn;\n    fascon__gpu_kernel_count++;\n}}\nfascon_gpu_kernel_fn fascon_gpu_kernel_lookup(uint32_t kernel_id) {{\n    for (uint32_t k = 0u; k < fascon__gpu_kernel_count; k++) {{\n        if (fascon__gpu_kernels[k].id == kernel_id) return fascon__gpu_kernels[k].fn;\n    }}\n    return NULL;\n}}\n\n",
                c1 = c1, c2 = c2, rows = rows.join("\n"), cnt = gpus.len()
            );
        }
        // qpu_arena: スロットの値は装置の量子ビット番号と本数（[本数 32 | 番号 32] の u64）。量子ビット（Qubit）とレジスタ（QReg）の
        // ハンドルは移動専用。ゲートと測定は実行層のコマンドの列（F20QpuQueue）に積まれ、measure・measure_reg・reclaim_wait・
        // 列が満杯のときに fascon_plat_qpu_flush_batch でまとめて装置へ送られる。回路のバッチ実行は仕事の表（番号 % JOBS）に
        // 引換券 [番号 32 | 添字 32] を残す
        // qpu_arena: a slot holds the device qubit number and count (a u64 [count 32 | number 32]). Qubit and register (QReg)
        // handles are move-only. Gates and measurements are put into the command queue of the runtime (F20QpuQueue) and sent to
        // the device together with fascon_plat_qpu_flush_batch at measure, measure_reg, reclaim_wait and when the queue is
        // full. Batch circuit runs leave a ticket [number 32 | index 32] in a job table (number % JOBS)
        let qpus: Vec<usize> = (0..self.s.t.arenas.len()).filter(|&a| self.s.t.arenas[a].qpu && !self.s.t.arenas[a].accel()).collect();
        for (qi, &ai) in qpus.iter().enumerate() {
            let n = self.s.t.arenas[ai].name.clone();
            let id = self.id_name(ai);
            let c1 = self.c(
                "qpu_arena: 回路のバッチ実行の仕事の表（jseq[j] は表の j 番に入った dispatch の番号、0 = 空き。jtok[j] はプラットフォーム層の引換券）、持っている量子ビットの数（レジスタは N 本）、実行層のコマンドの列",
                "qpu_arena: the job table of batch circuit runs (jseq[j] is the number of the dispatch in entry j, 0 = empty; jtok[j] the fence of the platform layer), the number of qubits held (a register counts N), and the command queue of the runtime",
            );
            let c2 = self.c(
                "確保: 量子ビットの数が容量に収まればスロットを取り、装置の連続した count 本を |0> で割り当てる。装置に空きが無ければスロットを返して 0（None）",
                "alloc: when the qubits fit in the capacity, take a slot and get count contiguous device qubits in |0>; when the device has none left, return the slot and give 0 (None)",
            );
            let c3 = self.c(
                "生きたハンドルの装置の番号（本数も確かめる）。移動検査があるので古いハンドルは来ないが、来たら止める（1 つの量子ビットに 2 つの持ち主はいない）",
                "the device number of a live handle (the count is checked too); the move checker keeps stale handles out, and one that arrives anyway stops here (a qubit never has two owners)",
            );
            let c4 = self.c(
                "ゲート: 量子ビットは &mut で借りるだけ（ハンドルは残る）。コマンドの列に積むだけで、装置へはまとめて送る。2 量子ビットのゲートは別々の量子ビットだけ（同じものは F0499 で止まり、ここでも止める: 複製不可能定理）",
                "gates: qubits are only borrowed with &mut (the handles stay); a gate only goes into the command queue and reaches the device in a batch. A two-qubit gate takes two different qubits (the same one stops at F0499, and here too: the no-cloning theorem)",
            );
            let c5 = self.c(
                "レジスタへのゲート: 添字はレジスタの中（外ならパニック 0x000C）、2 量子ビットのゲートの制御と標的は別の添字（同じならパニック 0x0014。定数・同じ変数なら F2735 で先に止まる）",
                "gates on a register: indices stay inside the register (panic 0x000C otherwise), and the control and target of a two-qubit gate are different indices (panic 0x0014 when equal; the same constant or variable stops at F2735 first)",
            );
            let c6 = self.c(
                "測定: 計算基底で測って古典ビット 0 / 1 を得る（ここで列を装置へ送る）。量子ビットは |0> に戻して装置へ返し、スロットも返す（ハンドルはここで消える）。measure_reg は量子ビット i の結果をビット i に並べる",
                "measure: measure in the computational basis for a classical bit 0 / 1 (the queue goes to the device here); the qubits go back to |0> and to the device, and the slot is freed (the handle ends here). measure_reg puts the result of qubit i into bit i",
            );
            let c7 = self.c(
                "リセット: 測らずに |0> へ戻して装置へ返し、スロットを返す（ハンドルはここで消える。測定もリセットもされずに有効範囲を出たハンドルもここへ来る: F2734）",
                "reset: return the qubits to |0> and to the device without reading them, and free the slot (the handle ends here; handles that leave their scope without measure or reset come here too: F2734)",
            );
            let c8 = self.c(
                "回路のバッチ実行: 表の j = (番号 - 1) % JOBS 番を使う。前の仕事がまだなら終わるまで待ってから使うので、表から消えた引換券の仕事は必ず終わっている",
                "a batch circuit run: entry j = (number - 1) % JOBS is used; the previous job there is waited for before reuse, so a ticket whose entry was reused is always finished",
            );
            let c9 = self.c(
                "完了の確認: 終わっていれば true（wait = 1 ならコマンドの列を送ってから、終わるまで待つ）。何度聞いても同じ答え（量子ビットを返すわけではないので 1 回きりではない）",
                "completion: true once the job is done (wait = 1 sends the command queue first, then waits until then); asking again gives the same answer (no qubit comes back, so it is not once only)",
            );
            let _ = write!(
                arenas,
                "/* {c1} */\n#define ARENA_{n}_QPU_ID {qi}u\n#define ARENA_{n}_QPU_JOBS 64u\nstatic uint32_t arena_{n}_qpu_seq;\nstatic uint32_t arena_{n}_qpu_jseq[ARENA_{n}_QPU_JOBS];\nstatic uint64_t arena_{n}_qpu_jtok[ARENA_{n}_QPU_JOBS];\nstatic uint32_t arena_{n}_qpu_used;\nstatic F20QpuQueue arena_{n}_qpu_q;\n\
/* {c2} */\nstatic FASCON_MAYBE_UNUSED {id} arena_{n}_qalloc(uint32_t count) {{\n    if (count == 0u || count > ARENA_{n}_CAP - arena_{n}_qpu_used) return 0u;\n    const uint64_t none = 0u;\n    const {id} q = arena_{n}_alloc(&none);\n    if (q == 0u) return 0u;\n    const uint32_t dev = f20_qpu_alloc(ARENA_{n}_QPU_ID, &arena_{n}_qpu_q, count, F20_ID_INDEX(q, ARENA_{n}_K));\n    if (dev == FASCON_QPU_NONE) {{\n        (void)arena_{n}_free(q);\n        return 0u;\n    }}\n    *arena_{n}_get(q) = ((uint64_t)count << 32) | (uint64_t)dev;\n    arena_{n}_qpu_used += count;\n    return q;\n}}\n\
/* {c3} */\nstatic inline FASCON_MAYBE_UNUSED uint32_t arena_{n}_qdev({id} q, uint32_t count) {{\n    const uint64_t *p = arena_{n}_get(q);\n    if (FASCON_UNLIKELY(p == NULL || (uint32_t)(*p >> 32) != count)) fascon_plat_kernel_panic(FASCON_PANIC_QPU, \"qpu_arena {n}: a stale qubit handle\");\n    return (uint32_t)*p;\n}}\n\
/* {c4} */\nstatic FASCON_MAYBE_UNUSED void arena_{n}_gate1(uint32_t op, {id} q, double param) {{\n    f20_qpu_gate1(ARENA_{n}_QPU_ID, &arena_{n}_qpu_q, op, arena_{n}_qdev(q, 1u), param);\n}}\nstatic FASCON_MAYBE_UNUSED void arena_{n}_gate2(uint32_t op, {id} q0, {id} q1, double param) {{\n    const uint32_t d0 = arena_{n}_qdev(q0, 1u), d1 = arena_{n}_qdev(q1, 1u);\n    if (FASCON_UNLIKELY(d0 == d1)) fascon_plat_kernel_panic(FASCON_PANIC_QPU, \"qpu_arena {n}: a two-qubit gate on a single qubit\");\n    f20_qpu_gate2(ARENA_{n}_QPU_ID, &arena_{n}_qpu_q, op, d0, d1, param);\n}}\n\
/* {c5} */\nstatic FASCON_MAYBE_UNUSED void arena_{n}_gate1_at(uint32_t op, {id} r, uint32_t count, uint64_t i, double param) {{\n    const uint32_t base = arena_{n}_qdev(r, count);\n    if (FASCON_UNLIKELY(i >= (uint64_t)count)) fascon_plat_kernel_panic(FASCON_PANIC_BOUNDS, \"qpu_arena {n}: a qubit index outside the register\");\n    f20_qpu_gate1(ARENA_{n}_QPU_ID, &arena_{n}_qpu_q, op, base + (uint32_t)i, param);\n}}\nstatic FASCON_MAYBE_UNUSED void arena_{n}_gate2_at(uint32_t op, {id} r, uint32_t count, uint64_t i, uint64_t j, double param) {{\n    const uint32_t base = arena_{n}_qdev(r, count);\n    if (FASCON_UNLIKELY(i >= (uint64_t)count || j >= (uint64_t)count)) fascon_plat_kernel_panic(FASCON_PANIC_BOUNDS, \"qpu_arena {n}: a qubit index outside the register\");\n    if (FASCON_UNLIKELY(i == j)) fascon_plat_kernel_panic(FASCON_PANIC_QPU_SELF, \"qpu_arena {n}: the control and the target are the same qubit of the register\");\n    f20_qpu_gate2(ARENA_{n}_QPU_ID, &arena_{n}_qpu_q, op, base + (uint32_t)i, base + (uint32_t)j, param);\n}}\n\
/* {c6} */\nstatic FASCON_MAYBE_UNUSED uint8_t arena_{n}_measure({id} q) {{\n    const uint32_t dev = arena_{n}_qdev(q, 1u);\n    const uint8_t m = f20_qpu_measure(ARENA_{n}_QPU_ID, &arena_{n}_qpu_q, dev);\n    (void)arena_{n}_free(q);\n    arena_{n}_qpu_used -= 1u;\n    return m;\n}}\nstatic FASCON_MAYBE_UNUSED uint64_t arena_{n}_measure_reg({id} r, uint32_t count) {{\n    const uint32_t base = arena_{n}_qdev(r, count);\n    const uint64_t bits = f20_qpu_measure_reg(ARENA_{n}_QPU_ID, &arena_{n}_qpu_q, base, count);\n    (void)arena_{n}_free(r);\n    arena_{n}_qpu_used -= count;\n    return bits;\n}}\n\
/* {c7} */\nstatic FASCON_MAYBE_UNUSED void arena_{n}_qreset({id} q) {{\n    const uint64_t *p = arena_{n}_get(q);\n    if (p == NULL) return;\n    const uint32_t dev = (uint32_t)*p, count = (uint32_t)(*p >> 32);\n    f20_qpu_reset(ARENA_{n}_QPU_ID, &arena_{n}_qpu_q, dev, count);\n    (void)arena_{n}_free(q);\n    arena_{n}_qpu_used -= count;\n}}\nstatic FASCON_MAYBE_UNUSED void arena_{n}_qreset_reg({id} r, uint32_t count) {{\n    (void)count;\n    arena_{n}_qreset(r);\n}}\n\
/* {c8} */\nstatic FASCON_MAYBE_UNUSED uint64_t arena_{n}_qdispatch(uint32_t circuit, uint32_t shots) {{\n    uint32_t seq = arena_{n}_qpu_seq + 1u;\n    if (seq == 0u) seq = 1u;\n    arena_{n}_qpu_seq = seq;\n    const uint32_t j = (seq - 1u) % ARENA_{n}_QPU_JOBS;\n    if (arena_{n}_qpu_jseq[j] != 0u) f20_qpu_wait(arena_{n}_qpu_jtok[j]);\n    arena_{n}_qpu_jseq[j] = seq;\n    arena_{n}_qpu_jtok[j] = f20_qpu_dispatch(ARENA_{n}_QPU_ID, circuit, shots);\n    return ((uint64_t)seq << 32) | (uint64_t)j;\n}}\n\
/* {c9} */\nstatic FASCON_MAYBE_UNUSED bool arena_{n}_qreclaim(uint64_t f, int wait) {{\n    const uint32_t j = (uint32_t)f, seq = (uint32_t)(f >> 32);\n    if (wait) f20_qpu_flush(ARENA_{n}_QPU_ID, &arena_{n}_qpu_q);\n    if (j >= ARENA_{n}_QPU_JOBS || seq == 0u || arena_{n}_qpu_jseq[j] != seq) return true;\n    if (wait) {{\n        f20_qpu_wait(arena_{n}_qpu_jtok[j]);\n        return true;\n    }}\n    return f20_qpu_poll(arena_{n}_qpu_jtok[j]) != 0;\n}}\n\n",
                c1 = c1, c2 = c2, c3 = c3, c4 = c4, c5 = c5, c6 = c6, c7 = c7, c8 = c8, c9 = c9, n = n, id = id, qi = qi
            );
        }
        if !qpus.is_empty() {
            let c1 = self.c(
                "回路の登録簿: FASCON_QPU_CIRCUIT(番号) が起動前に登録し、PC のワーカースレッドとスタブ（--qpu=off）の実行がここで引く",
                "the circuit registry: FASCON_QPU_CIRCUIT(id) registers before start-up; the PC worker thread and stub runs (--qpu=off) look circuits up here",
            );
            let _ = write!(
                arenas,
                "/* {c1} */\nstatic struct {{\n    uint32_t id;\n    fascon_qpu_circuit_fn fn;\n}} fascon__qpu_circuits[FASCON2_QPU_CIRCUITS_MAX];\nstatic uint32_t fascon__qpu_circuit_count;\nvoid fascon_qpu_circuit_register(uint32_t circuit_id, fascon_qpu_circuit_fn fn) {{\n    for (uint32_t k = 0u; k < fascon__qpu_circuit_count; k++) {{\n        if (fascon__qpu_circuits[k].id == circuit_id) {{\n            fascon__qpu_circuits[k].fn = fn;\n            return;\n        }}\n    }}\n    if (fascon__qpu_circuit_count >= FASCON2_QPU_CIRCUITS_MAX) fascon_plat_kernel_panic(FASCON_PANIC_QPU, \"too many QPU circuits (FASCON2_QPU_CIRCUITS_MAX)\");\n    fascon__qpu_circuits[fascon__qpu_circuit_count].id = circuit_id;\n    fascon__qpu_circuits[fascon__qpu_circuit_count].fn = fn;\n    fascon__qpu_circuit_count++;\n}}\nfascon_qpu_circuit_fn fascon_qpu_circuit_lookup(uint32_t circuit_id) {{\n    for (uint32_t k = 0u; k < fascon__qpu_circuit_count; k++) {{\n        if (fascon__qpu_circuits[k].id == circuit_id) return fascon__qpu_circuits[k].fn;\n    }}\n    return NULL;\n}}\n\n",
                c1 = c1
            );
        }
        // Cell・光・量子の拡張（2026-12）: spe_arena / photonic_arena / quantum_arena の実行層（静的な表・列・ローカルストア）
        // the Cell, photonic and quantum extensions (December 2026): the runtime of spe_arena / photonic_arena /
        // quantum_arena (static tables, queues and local stores)
        let (accel_part, accel_tail) = self.gen_accel_arenas();
        arenas.push_str(&accel_part);
        // --target hpc: コアの入口で 1 回、このコアを物理コアへピン留めし、コアごとのメモリ（コアごとのアリーナ・コアの
        // 文脈・既定の own ヒープ）をこのコアの NUMA ノードへ固定する（fascon_plat_* だけを呼ぶ）
        // --target hpc: once at each core's entry, pin the core to a physical core and bind its per-core memory (per-core
        // arenas, the core context, the default own heap) to the core's NUMA node (only fascon_plat_* calls)
        if self.o.profile == crate::target::Profile::Hpc {
            let smp = self.smp_on();
            let mut binds = String::new();
            for a in &self.s.t.arenas {
                let percore = !a.shared && !a.dma && !a.gpu && !a.qpu && !a.spe;
                // 1 コアのプログラムではどの表もコア 0 のもの / in a one-core program every table belongs to core 0
                if percore || !smp {
                    // #[numa_node(n)] の表は main が固定する / tables with #[numa_node(n)] are bound by main
                    if self.s.hpc.as_ref().map_or(false, |h| h.numa_arenas.iter().any(|&(x, _)| self.s.t.arenas[x].name == a.name)) {
                        continue;
                    }
                    binds.push_str(&format!("    (void)fascon_plat_numa_bind((void *)&arena_{n}, sizeof arena_{n}, node);\n", n = a.name));
                }
            }
            let c1 = self.c(
                "--target hpc: このコアの最初の 1 回だけ。ピン留め（SMT の兄弟を避ける）と、コアごとのメモリの NUMA ローカルな固定（MPOL_BIND）",
                "--target hpc: only the first time on this core; pinning (avoiding SMT siblings) and binding per-core memory NUMA-locally (MPOL_BIND)",
            );
            let percpu = if smp {
                "#if defined(FASCON2_SMP)\n    (void)fascon_plat_numa_bind((void *)&fascon__cpu[core % FASCON2_MAX_CPUS], sizeof fascon__cpu[0], node);\n    (void)fascon_plat_numa_bind((void *)fascon__default_heaps[core % FASCON2_MAX_CPUS], sizeof fascon__default_heaps[0], node);\n#endif\n"
            } else {
                ""
            };
            let _ = write!(
                arenas,
                "/* {c1} */\nstatic F20_PERCPU uint8_t fascon__hpc_entered;\nstatic FASCON_MAYBE_UNUSED void f20_hpc_core_enter(void) {{\n    if (fascon__hpc_entered) return;\n    fascon__hpc_entered = 1u;\n    const uint32_t core = fascon_plat_cpu_id();\n    fascon_plat_pin_core(core);\n    const uint32_t node = fascon_plat_numa_node(core);\n{binds}{percpu}    (void)node;\n}}\n\n",
                c1 = c1, binds = binds, percpu = percpu
            );
        }
        // `dma` リージョン: デバイスと共有する RAM（volatile。4 KiB 境界） / `dma` regions: RAM shared with devices
        for d in self.s.t.dmas.clone() {
            let decl = self.cdecl(&Ty::Array(Box::new(d.elem.clone()), d.len), &format!("dma_{}", d.name));
            let c = self.c("dma: デバイスと共有する RAM（読み書きは常に volatile）", "dma: RAM shared with a device (every access is volatile)");
            let _ = writeln!(arenas, "/* {} */\nstatic volatile {} __attribute__((aligned(4096), section(\".bss.fascon_dma\")));\n", c, decl);
        }
        // チャネル / channels
        for c in self.s.t.chans.clone() {
            self.ensure_value_type(&c.elem);
            let ct = self.cty(&c.elem);
            let note = self.c(
                "chan: コア間のロックフリーなリングバッファ（送り手・受け手が何本でもよい。セルごとの番号を acquire / release で読み書き、先頭と末尾は別のキャッシュライン）",
                "chan: a lock-free ring buffer between cores (any number of senders and receivers; per-cell sequence numbers with acquire / release, head and tail on separate cache lines)",
            );
            let _ = writeln!(arenas, "/* ───── chan {}: {}[{}] — {} ───── */\nF20_DEFINE_CHAN({}, {}, {}u);\n", c.name, self.s.t.display(&c.elem), c.cap, note, c.name, ct.trim_end(), c.cap);
        }
        // MMIO と I/O ポート / MMIO and I/O ports
        let mut mmios = String::new();
        for mi in 0..self.s.t.mmios.len() {
            mmios.push_str(&self.gen_mmio(mi));
        }
        for pi in 0..self.s.t.ports.len() {
            mmios.push_str(&self.gen_port(pi));
        }
        // 関数 / functions
        let mut protos = String::new();
        let mut bodies = String::new();
        for (fi, f) in self.s.t.fns.clone().iter().enumerate() {
            // C から取り込む関数・安全インラインアセンブリは、本体の代わりに境界の関数を出す / imports from C and asm functions
            // get a boundary function instead of a body
            if f.extern_c == Some(false) || f.asm.is_some() {
                let b = if f.asm.is_some() { self.gen_asm_fn(fi) } else { self.gen_c_import(fi) };
                protos.push_str(&b);
                continue;
            }
            let sig = self.fn_sig(fi);
            let keep = self.s.crypto.as_ref().map_or(false, |c| c.noinline.contains(&fi));
            if f.extern_c == Some(true) {
                let _ = writeln!(protos, "{}; /* extern \"C\" */", sig);
            } else if keep && !f.is_main {
                // crypto:: の境界で呼ばれる関数は C で展開させない（フレームが呼び出し元の掃除の範囲に入る）
                // a function called across the crypto:: boundary is not inlined in C (its frame stays in the caller's
                // scrub range)
                let _ = writeln!(protos, "static FASCON_MAYBE_UNUSED FASCON_CT_NOINLINE {};", sig);
            } else if !f.is_main {
                let _ = writeln!(protos, "static FASCON_MAYBE_UNUSED {};", sig);
            }
            if let Item::Fn(fd) = &prog.items[f.item] {
                let mut body = self.gen_fn(fi, fd);
                if f.extern_c == Some(true) {
                    body = body.replacen(&format!("static {}", sig), &sig, 1);
                }
                bodies.push_str(&body);
            }
        }
        self.gen_glue();
        let mirror_fns = self.gen_mirror_masks();
        // fascon-gc: 記述子・ヒープ・根の関数（型の定義が組み立てに入る前に作る） / descriptors, heaps and the root
        // function (made before the type definitions are assembled)
        let gc_block = self.gc_prepare();
        // 組み立て / assemble
        let mut out = String::new();
        let _ = writeln!(
            out,
            "/*\n * {}.c — generated by Fascon {} (1.0 engine) from {} — do not edit\n * {}\n * {}\n */",
            self.file_tag.trim_end_matches(".fsc").trim_end_matches(".rs"),
            self.o.version,
            self.file_tag,
            self.c(
                "構造体のフィールドに置かれるポインタは own T（唯一の所有者）だけ。参照は引数とローカル変数にしか現れない。",
                "the only pointers stored in struct fields are own T (unique owners); references appear only in parameters and locals."
            ),
            self.c(
                "アリーナ間のリンクはすべて Id（f20_id_t = uint32_t: [世代 32-K | 添字 K]、K はアリーナの容量から決まる）。ソースのライフタイム注釈: 0 個。",
                "every cross-arena link is an Id (f20_id_t = uint32_t: [generation 32-K | index K], K follows from the arena's capacity). lifetime annotations in the source: 0."
            )
        );
        // 割り込み・タスク・閉じた区間を使うプログラムだけ、ランタイムの割り込み対応を有効にする（使わないプログラムの C は
        // 以前と同じ）
        // only programs with interrupts, tasks or closed sections turn on the runtime's interrupt support (the C of other
        // programs is unchanged)
        if self.s.ctx.any_roots || self.s.ctx.criticals > 0 {
            let _ = writeln!(out, "#define FASCON2_PREEMPT 1 /* {} */", self.c("irq / task_arena / critical を使う", "uses irq / task_arena / critical"));
        }
        if self.smp_on() {
            let _ = writeln!(out, "#define FASCON2_SMP 1 /* {} */", self.c("spawn_on を使う: コアごとの実体（アリーナ・フレーム・own ヒープ）と、ロックとしての critical", "uses spawn_on: per-core instances (arenas, frame, own heap) and critical as a lock"));
        }
        if self.s.user_mode {
            let _ = writeln!(out, "#define FASCON2_USER 1 /* {} */", self.c("ユーザープログラム（EL0）: システムコールは svc", "a user program (EL0): system calls are svc instructions"));
        }
        out.push_str(&self.profile_defines());
        // 暗号モードは --target hpc でもユニバーサル OS の実行時の部品（秘密の消去・定数時間の比較・乱数）を使う（hpc で
        // 暗号モードでないプログラムの C は変わらない） / crypto mode uses the universal-OS runtime pieces (secret wiping,
        // constant-time comparison, random bytes) on --target hpc too (the C of hpc programs outside crypto mode does not
        // change)
        let hpc_crypto = self.o.profile == crate::target::Profile::Hpc && self.s.crypto.is_some();
        if (self.o.profile == crate::target::Profile::Classic || hpc_crypto) && self.uses_universal() {
            let _ = writeln!(out, "#define FASCON2_UNIVERSAL 1 /* {} */", self.c("ユニバーサル OS 拡張の構文を使う（user T・catch_fault・atomic・rcu_read・#[secret]・dma own・bind_mmio・asm・extern \"C\" …）", "uses the universal-OS syntax (user T, catch_fault, atomic, rcu_read, #[secret], dma own, bind_mmio, asm, extern \"C\" ...)"));
        }
        // catch_fault の局所回復（2026-12）: 巻き戻しを出した区間があるプログラムだけ（ほかのプログラムの C は変わらない）
        // catch_fault local recovery (December 2026): only programs with a section that emitted a rollback (the C of other
        // programs does not change)
        if self.fault_recovery {
            let _ = writeln!(out, "#define FASCON2_FAULT_RECOVERY 1 /* {} */", self.c("catch_fault の局所回復を使う: 異常の道でバンプアリーナとフレームリージョンを入口の印へ戻し、区間の own・ハンドルを解放して、監視フック fascon_plat_fault_recovered（弱シンボル）を呼ぶ", "uses catch_fault local recovery: the error path puts bump arenas and the frame region back to their entry marks, drops the owns and handles of the section, and calls the monitoring hook fascon_plat_fault_recovered (a weak symbol)"));
        }
        if self.s.crypto.is_some() {
            let _ = writeln!(out, "#define FASCON2_CRYPTO 1 /* {} */", self.c("暗号モード: 秘密どうしの == は定数時間、秘密の変数は関数のすべての出口で 0 埋め、乱数は fascon_plat_csprng_fill", "crypto mode: == on secrets is constant-time, secret variables are zeroed on every exit of their function, random bytes come from fascon_plat_csprng_fill"));
        }
        if self.o.board {
            let _ = writeln!(out, "#define FASCON2_BOARD 1 /* {} */\n#include \"fascon_board.h\"", self.c("--board の board.toml から作ったボード定義", "the board definition made from the board.toml given with --board"));
        }
        if self.gc_any() {
            let _ = writeln!(out, "#define FASCON2_GC 1 /* {} */", self.c("fascon-gc（gc_arena）を使う", "uses fascon-gc (gc_arena)"));
        }
        if self.uses_gpu() {
            let _ = writeln!(out, "#define FASCON2_GPU 1 /* {} */", self.c("gpu_arena を使う: 装置への貸し出しは fascon_plat_gpu_* だけを通す（PC はワーカースレッドで真似る）", "uses gpu_arena: offloading goes through fascon_plat_gpu_* only (the PC emulates it with a worker thread)"));
            if crate::universal::GPU_OFF.load(std::sync::atomic::Ordering::Relaxed) {
                let _ = writeln!(out, "#define FASCON2_GPU_OFF 1 /* {} */", self.c("--gpu=off: 装置へは出さず、dispatch は呼んだコアでその場で走る（fascon_plat_gpu_* を呼ばない）", "--gpu=off: nothing goes to a device; dispatch runs in place on the calling core (no fascon_plat_gpu_* calls)"));
            }
        }
        if self.uses_qpu() {
            let _ = writeln!(out, "#define FASCON2_QPU 1 /* {} */", self.c("qpu_arena を使う: 量子ビットの確保・ゲート・測定・回路の実行は fascon_plat_qpu_* だけを通す（PC は状態ベクトルのシミュレータで真似る）", "uses qpu_arena: qubit allocation, gates, measurement and circuit runs go through fascon_plat_qpu_* only (the PC emulates them with a state-vector simulator)"));
            if crate::universal::QPU_OFF.load(std::sync::atomic::Ordering::Relaxed) {
                let _ = writeln!(out, "#define FASCON2_QPU_OFF 1 /* {} */", self.c("--qpu=off: QPU にもシミュレータにも出さないスタブ（fascon_plat_qpu_* を呼ばない。ゲートは何もせず、測定は 0）", "--qpu=off: a stub that goes neither to a QPU nor to the simulator (no fascon_plat_qpu_* calls; gates do nothing, measurements give 0)"));
            }
        }
        // Cell・光・量子の拡張（2026-12） / the Cell, photonic and quantum extensions (December 2026)
        if self.s.t.arenas.iter().any(|a| a.spe) {
            let _ = writeln!(out, "#define FASCON2_SPE 1 /* {} */", self.c("spe_arena を使う: チャンクを DMA の形でローカルストアへ写し、仮想 SPE で走らせる（fascon_plat_spe_* だけを通す）", "uses spe_arena: chunks are copied into local stores in the DMA model and run on virtual SPEs (through fascon_plat_spe_* only)"));
            if crate::universal::SPE_OFF.load(std::sync::atomic::Ordering::Relaxed) {
                let _ = writeln!(out, "#define FASCON2_SPE_OFF 1 /* {} */", self.c("--spe=off: SPE へ出さず、メインメモリの上で呼んだコアが逐次に走らせる", "--spe=off: nothing goes to an SPE; the calling core runs the kernels one by one in main memory"));
            }
            // --target cluster（2026-12）: タイルの行き先が計算ノードになる。生成 C が足すのはこの印とカーネルの表だけで、
            // ソケット・RDMA・MPI の API は書かない（転送は fascon_plat_spe_* の層とプラグイン） / --target cluster (December
            // 2026): tiles go to compute nodes. The generated C adds only this marker and the kernel table and writes no
            // socket, RDMA or MPI API (transfers belong to the fascon_plat_spe_* layer and plugins)
            if self.o.cluster {
                let _ = writeln!(out, "#define FASCON2_SPE_CLUSTER 1 /* {} */", self.c("--target cluster: spe_arena のチャンクと bind_spe のタイルを計算ノードへ（#[local_store] の大きさのタイル・ダブルバッファリング）。転送は fascon_plat_spe_* の層だけ（PC は複数プロセスの模擬、FASCON_SPE_LIB で TCP / RDMA / MPI のプラグイン）", "--target cluster: spe_arena chunks and bind_spe tiles go to compute nodes (tiles of the #[local_store] size, double buffered). Transfers go through the fascon_plat_spe_* layer only (a multi-process simulation on the PC; TCP / RDMA / MPI plugins through FASCON_SPE_LIB)"));
            }
        }
        if self.s.t.arenas.iter().any(|a| a.accel()) {
            let _ = writeln!(out, "#define FASCON2_ACCEL 1 /* {} */", self.c("photonic_arena / quantum_arena を使う: 共通プラグイン ABI（fascon_plat_accel_*）だけを通す", "uses photonic_arena / quantum_arena: through the common plugin ABI (fascon_plat_accel_*) only"));
            if self.s.t.arenas.iter().any(|a| a.photonic) {
                let _ = writeln!(out, "#define FASCON2_PHOTONIC 1");
                if crate::universal::PHOTONIC_OFF.load(std::sync::atomic::Ordering::Relaxed) {
                    let _ = writeln!(out, "#define FASCON2_PHOTONIC_OFF 1 /* {} */", self.c("--photonic=off: 光のスタブ（素子は何もせず、検出は 0）", "--photonic=off: the photonic stub (elements do nothing, detections give 0)"));
                }
            }
            if self.s.t.arenas.iter().any(|a| a.quantum) {
                let _ = writeln!(out, "#define FASCON2_QUANTUM 1");
                if crate::universal::QUANTUM_OFF.load(std::sync::atomic::Ordering::Relaxed) {
                    let _ = writeln!(out, "#define FASCON2_QUANTUM_OFF 1 /* {} */", self.c("--quantum=off: 量子のスタブ（ゲートは何もせず、測定は 0）", "--quantum=off: the quantum stub (gates do nothing, measurements give 0)"));
                }
            }
        }
        if self.uses_float() {
            let _ = writeln!(out, "#define FASCON2_FLOAT 1 /* {} */", self.c("f32 / f64 を使う: IEEE-754 の演算をそのまま（FMA への縮約なし）、整数への変換は飽和、出力は往復できる最短の 10 進", "uses f32 / f64: IEEE-754 arithmetic as written (no contraction into FMA), saturating conversion to integers, output as the shortest decimal that reads back"));
        }
        // --nontemporal=on: 大きな完全列化の列の走査にソフトウェアのプリフェッチ（auto では入れない: このホストの x86 では
        // ハードウェアのプリフェッチで帯域の上限に届き、効果がなかった。bench/RESULTS.md）
        // --nontemporal=on: software prefetch in scans of large True-SoA columns (not under auto: on the x86 host measured,
        // hardware prefetch already reaches the bandwidth limit and it gained nothing; bench/RESULTS.md)
        if self.o.nontemporal == NtMode::On && self.tsoa.iter().enumerate().any(|(a, fs)| fs.iter().any(|f| self.s.t.arenas[a].cap as u64 * (f.it.bits(self.o.ptr_bits) as u64 / 8) >= tsoa::NT_AUTO_MIN_BYTES)) {
            let _ = writeln!(out, "#ifndef F20_PREFETCH_DIST\n#define F20_PREFETCH_DIST 1024 /* {} */\n#endif", self.c("--nontemporal=on: 列の走査で 1 KiB 先を読む合図（F20_PREFETCH_R）", "--nontemporal=on: column scans hint 1 KiB ahead (F20_PREFETCH_R)"));
        }
        // --target i686 | armv7 | armv7m | armv6m | riscv32: 32 ビット（ILP32）の印。ランタイムは F20_MASK32 で 64 スロットの語を
        // 32 ビットの半語で扱い、SIMD のない CPU では SWAR の形を選ぶ（64 ビットのターゲットの C にはこの行が無い）
        // --target i686 | armv7 | armv7m | armv6m | riscv32: the 32-bit (ILP32) markers; the runtime handles 64-slot words as
        // 32-bit halves (F20_MASK32) and picks the SWAR forms on CPUs without SIMD (64-bit C has none of these lines)
        if let Some(c) = self.o.cpu32 {
            let _ = writeln!(
                out,
                "#define FASCON2_ILP32 1 /* {} */\n#define {} 1 /* {} */",
                self.c(
                    &format!("--target {}: 32 ビット（ILP32）。usize / isize / ポインタは 4 バイト、Id は 32 ビット [世代 32-K | 添字 K]（K ≤ 20）", c.name()),
                    &format!("--target {}: 32-bit (ILP32); usize / isize / pointers are 4 bytes, an Id is 32 bits [generation 32-K | index K] (K <= 20)", c.name())
                ),
                c.define(),
                self.c(c.simd_note(true), c.simd_note(false))
            );
        }
        let _ = writeln!(out, "#define FASCON2_RT_IMPLEMENTATION\n#include \"fascon2_rt.h\"\n");
        let _ = writeln!(
            out,
            "_Static_assert(sizeof(void *) * 8 == {}, \"Fascon: --ptr-bits does not match the target pointer width\");\n",
            self.o.ptr_bits
        );

        {
            let mut done: Vec<usize> = Vec::new();
            for (_, fi, _) in &self.s.spawns {
                if !done.contains(fi) {
                    done.push(*fi);
                    let _ = writeln!(out, "static void fsc_spawn_{}(uint64_t a);", self.s.t.fns[*fi].name);
                }
            }
        }
        if !self.s.user_mode && self.s.t.fns.iter().any(|g| g.syscall.is_some() && !g.stub) {
            let _ = writeln!(out, "extern const FasconSyscallFn fascon2_syscall_table[256];\n");
        }
        if self.s.t.fns.iter().any(|g| g.irq.is_some()) {
            let _ = writeln!(out, "extern const FasconIrqEntry fascon2_irq_table[];\nextern const uint32_t fascon2_irq_count;\n");
        }
        if !ids.is_empty() {
            out.push_str(&ids);
            out.push('\n');
        }
        let _ = writeln!(out, "typedef struct fsc__unit fsc__unit;");
        for s in &self.s.t.structs {
            let _ = writeln!(out, "typedef struct fsc_{} fsc_{};", s.name, s.name);
        }
        out.push('\n');
        out.push_str(&self.types_out);
        if !self.glue_protos.is_empty() {
            let _ = writeln!(out, "/* ───── {} ───── */", self.c("解放・複製の糊（own を含む型だけ）", "drop / clone glue (only for types that contain own)"));
            out.push_str(&self.glue_protos);
            out.push('\n');
        }
        if !early_protos.is_empty() {
            let _ = writeln!(out, "/* ───── {} ───── */", self.c("static の関数ポインタの表が指す関数", "functions referenced by function-pointer tables in statics"));
            out.push_str(&early_protos);
            out.push('\n');
        }
        if !statics.is_empty() {
            let _ = writeln!(out, "/* ───── static ({}) ───── */", self.c("Kernel リージョン: 不変・全 CPU 共有", "Kernel region: immutable, shared by all CPUs"));
            out.push_str(&statics);
            out.push('\n');
        }
        out.push_str(&arenas);
        if !mirror_fns.is_empty() {
            let _ = writeln!(out, "/* ───── {} ───── */", self.c("列の写しの一部だけを作り直す関数（書き込みが届く列の組ごと）", "partial column-mirror rebuilds (one per set of columns a write can reach)"));
            out.push_str(&mirror_fns);
        }
        out.push_str(&mmios);
        if !self.reduce_out.is_empty() {
            let _ = writeln!(out, "/* ───── {} ───── */", self.c("`for id in @a` の総和の特殊化（表の直線走査・分岐なし・世代検査なし）", "sum specializations of `for id in @a` (straight table scans: no branches, no generation checks)"));
            out.push_str(&self.reduce_out);
        }
        if !self.scrub_sizes.is_empty() {
            let _ = writeln!(
                out,
                "/* ───── {} ───── */",
                self.c(
                    "スタックの掃除（暗号モード: crypto:: の呼び出しから戻った関数の出口。大きさは見積もり × FASCON_SCRUB_BYTES の倍率）",
                    "stack scrubs (crypto mode: on the exits of functions that called into crypto::; the size is the estimate scaled by FASCON_SCRUB_BYTES)"
                )
            );
            for b in self.scrub_sizes.clone() {
                let _ = writeln!(out, "FASCON_STACK_SCRUB_FN({})", b);
            }
            out.push('\n');
        }
        if !protos.is_empty() {
            let _ = writeln!(out, "/* ───── prototypes ───── */");
            out.push_str(&protos);
            out.push('\n');
        }
        if !accel_tail.is_empty() {
            let _ = writeln!(out, "/* ───── {} ───── */", self.c("仮想 SPE の DMA の踏み台（spe_arena の dispatch）", "DMA trampolines of the virtual SPEs (spe_arena dispatch)"));
            out.push_str(&accel_tail);
        }
        out.push_str(&self.glue_out);
        out.push_str(&gc_block);
        out.push_str(&bodies);
        // MMIO リージョン表 / the MMIO region table
        let _ = writeln!(out, "/* ───── {} ───── */", self.c("MMIO リージョン表（BSP が起動時に読む: フレームバッファの設定・カーネル像との重なり検査）", "MMIO region table (read by the BSP at boot: framebuffer setup, overlap check against the kernel image)"));
        let mut rows = Vec::new();
        for m in &self.s.t.mmios {
            let (w, h) = if m.dims.len() == 2 { (m.dims[1], m.dims[0]) } else { (m.dims[0], 1) };
            rows.push(format!(
                "    {{ \"{}\", {:#x}u, {}u, {}, {}u, {}u, {}u }},",
                m.name,
                m.addr,
                m.size_bytes(),
                if m.framebuffer { "FASCON_MMIO_FRAMEBUFFER" } else { "0u" },
                w,
                h,
                m.elem.bits(64)
            ));
        }
        if rows.is_empty() {
            let _ = writeln!(out, "const FasconMmioRegion fascon2_mmio_regions[1] = {{ {{ NULL, 0u, 0u, 0u, 0u, 0u, 0u }} }};\nconst uint32_t fascon2_mmio_region_count = 0u;");
        } else {
            let _ = writeln!(out, "const FasconMmioRegion fascon2_mmio_regions[] = {{\n{}\n}};\nconst uint32_t fascon2_mmio_region_count = {}u;", rows.join("\n"), rows.len());
        }
        let _ = writeln!(out, "#if defined(FASCON2_HOSTED_MMIO)\nuintptr_t fascon2_host_mmio_base[{}];\n#endif", rows.len().max(1));
        // アリーナ表 / the arena table
        let _ = writeln!(
            out,
            "/* ───── {} ───── */",
            self.c(
                "アリーナ表（BSP は起動時に TLB の覆い方を表示し、PC の実行層は 1 MiB 以上の表に大きなページを頼む）",
                "arena table (the BSP prints the TLB coverage at boot; the PC layer asks for huge pages for tables of 1 MiB or more)"
            )
        );
        let mut arows = Vec::new();
        for a in &self.s.t.arenas {
            if self.smp_on() && !a.shared && !a.gpu && !a.qpu && !a.spe {
                continue; // コアごとの実体は番地が 1 つではない / a per-core instance has no single address
            }
            arows.push(format!(
                "    {{ \"{n}\", &arena_{n}, sizeof arena_{n}, F20_SLOTS(ARENA_{n}_K) + 1u, (uint32_t)sizeof(f20_slot_t({n})) }},",
                n = a.name
            ));
        }
        if arows.is_empty() {
            let _ = writeln!(out, "const FasconArenaRegion fascon2_arena_regions[1] = {{ {{ NULL, NULL, 0u, 0u, 0u }} }};\nconst uint32_t fascon2_arena_region_count = 0u;");
        } else {
            let _ = writeln!(out, "const FasconArenaRegion fascon2_arena_regions[] = {{\n{}\n}};\nconst uint32_t fascon2_arena_region_count = {}u;", arows.join("\n"), arows.len());
        }
        // 割り込み表（irq 項目があるときだけ。BSP は起動時に読んで GIC で許可し、割り込みごとに引く）
        // the interrupt table (only with irq items; the BSP reads it at boot to enable the lines and looks handlers up in it)
        self.gen_boundary(&mut out);
        // spawn_on の入口: レジスタ 1 本で届いた引数を元の型に戻して呼ぶ / spawn_on entries: turn the one-register argument back into its type
        let mut done: Vec<usize> = Vec::new();
        for (_, fi, _) in self.s.spawns.clone() {
            if done.contains(&fi) {
                continue;
            }
            done.push(fi);
            let f = self.s.t.fns[fi].clone();
            let cname = self.fn_c_names[&fi].clone();
            let call = match f.params.first() {
                Some(p) => {
                    let ct = self.cty(&p.ty);
                    if matches!(p.ty, Ty::Own(_)) { format!("{}(({})(uintptr_t)a)", cname, ct) } else { format!("{}(({})a)", cname, ct) }
                }
                None => format!("{}()", cname),
            };
            let enter = if self.o.profile == crate::target::Profile::Hpc { "    f20_hpc_core_enter();\n" } else { "" };
            let _ = writeln!(out, "/* {} */\nstatic void fsc_spawn_{}(uint64_t a) {{\n    (void)a;\n{}    {};\n}}", self.c("spawn_on の入口", "spawn_on entry"), f.name, enter, call);
        }
        let mut irows = Vec::new();
        for (fi, f) in self.s.t.fns.iter().enumerate() {
            if let Some(intid) = f.irq {
                irows.push(format!("    {{ {}u, {}, \"{}\" }},", intid, self.fn_c_names[&fi], f.name));
            }
        }
        if !irows.is_empty() {
            let _ = writeln!(
                out,
                "/* ───── {} ───── */\nconst FasconIrqEntry fascon2_irq_table[] = {{\n{}\n}};\nconst uint32_t fascon2_irq_count = {}u;",
                self.c("割り込み表（INTID・ハンドラ・名前）", "interrupt table (INTID, handler, name)"),
                irows.join("\n"),
                irows.len()
            );
        }
        // 実行ルートと文脈の報告（`fascon regions`） / the report of execution roots and contexts
        let cx = &self.s.ctx;
        if cx.any_roots || cx.criticals > 0 {
            let names = |v: &Vec<usize>| v.iter().map(|f| self.s.t.fns[*f].name.clone()).collect::<Vec<_>>().join(", ");
            let mut lines = Vec::new();
            if !cx.irq_fns.is_empty() {
                lines.push(format!("{}: {}", self.c("割り込みハンドラ", "interrupt handlers"), names(&cx.irq_fns)));
            }
            if !cx.task_entries.is_empty() {
                lines.push(format!(
                    "{}: {}  ({})",
                    self.c("タスクの入口", "task entries"),
                    names(&cx.task_entries),
                    if cx.preemptive { self.c("プリエンプティブモード: irq が resume を呼ぶ", "preemptive mode: an irq calls resume") } else { self.c("協調モード: 切り替えは yield_to だけ", "cooperative mode: switches only at yield_to") }
                ));
            }
            lines.push(format!("{}: {}", self.c("閉じた区間（critical）", "closed sections (critical)"), cx.criticals));
            for (a, r) in &cx.shared {
                lines.push(format!("{}: {} ← {}", self.c("保護の無い共有アリーナ", "shared arena without protection"), self.s.t.arenas[*a].name, r));
            }
            self.report.ctx_lines = lines;
        }
        for (fi, f) in self.s.t.fns.iter().enumerate() {
            if let Some(n) = self.fn_c_names.get(&fi) {
                if self.s.fn_value_sites.iter().any(|(g, _, _)| *g == fi) {
                    self.report.callback_fns.push(n.clone());
                }
                if f.irq.is_some() {
                    self.report.irq_fns.push(n.clone());
                }
            }
        }
        let exports: Vec<String> = self.s.t.fns.iter().filter(|f| f.extern_c == Some(true)).map(|f| f.name.clone()).collect();
        if !exports.is_empty() {
            for f in self.s.t.fns.iter().filter(|f| f.may_call_back()) {
                self.report.c_callbacks.push((f.name.clone(), exports.clone()));
            }
        }
        // --emit-cpp: C の生成はここで終わっている。できあがった C を C++ の形へ書き換える（codegen_cpp.rs の 9 種類だけ）
        // --emit-cpp: C generation ends here; the finished C is rewritten into the C++ form (only the nine kinds of
        // codegen_cpp.rs)
        if self.o.emit_cpp {
            match cpp::to_cpp(&out, crate::assets::RUNTIME_H, self.o.lang) {
                Ok(x) => out = x,
                Err(e) => self.report.cpp_error = Some(e),
            }
        }
        (out, self.report)
    }

    /// static の初期値の中の式の番号 / the expression ids inside static initializers
    fn static_init_ids(&self) -> HashSet<ExprId> {
        let mut out = HashSet::new();
        fn ex(e: &Expr, out: &mut HashSet<ExprId>) {
            out.insert(e.id);
            for c in crate::flow::children(e) {
                if let crate::flow::Child::E(x) = c {
                    ex(x, out);
                }
            }
        }
        for item in &self.s.prog.items {
            if let Item::Static(sd) = item {
                ex(&sd.value, &mut out);
            }
        }
        out
    }

    fn fn_sig(&mut self, fi: usize) -> String {
        let f = self.s.t.fns[fi].clone();
        let name = self.fn_c_names[&fi].clone();
        if f.is_main {
            return format!("void {}(void)", name);
        }
        let ret = self.cty(&f.ret);
        let mut ps = Vec::new();
        // #[spe_kernel]: チャンクのポインタは restrict（ローカルストアの 1 つのバッファだけを指す） / #[spe_kernel]: the chunk
        // pointer is restrict (it points to one local-store buffer only)
        let kernel = self.s.spe_kernels.contains(&fi);
        for (k, p) in f.params.iter().enumerate() {
            let n = sanitize(&p.name);
            match &p.ty {
                Ty::Ref(true, inner) if kernel && k == 0 => {
                    let it = self.cty(inner);
                    ps.push(format!("{} *F20_RESTRICT {}", it, n));
                }
                _ => ps.push(self.cdecl(&p.ty, &n)),
            }
        }
        let params = if ps.is_empty() { "void".to_string() } else { ps.join(", ") };
        // generic-os: コールバックの候補（値として使われた関数）の入口に BTI c / BTI c at the entry of callback candidates
        let bti = if self.o.profile == crate::target::Profile::GenericOs && self.s.fn_value_sites.iter().any(|(g, _, _)| *g == fi) { "F20_BTI_C " } else if kernel { "F20_SPE_KERNEL " } else { "" };
        if ret.ends_with('*') {
            format!("{}{}{}({})", bti, ret, name, params)
        } else {
            format!("{}{} {}({})", bti, ret, name, params)
        }
    }
}

enum ArmBody<'a> {
    B(&'a Block),
    E(&'a Expr),
    Empty,
}

/// 構造体リテラルを作った直後に配列のフィールドへ写すもの / what is copied into an array field right after a struct literal
/// is built
enum FieldCopy {
    /// 配列まるごと（memcpy） / the whole array (memcpy)
    Whole(String),
    /// 入れ子の配列: 同じ行（1 回だけ評価した値）をどの行にも / a nested array: the same row (evaluated once) into every row
    Fill(Ty, u64, String),
    /// 入れ子の配列: 行ごと / a nested array: row by row
    Rows(Ty, Vec<String>),
}

fn summarize_names(v: &[String]) -> String {
    let mut counts: Vec<(String, usize)> = Vec::new();
    for n in v {
        if let Some(x) = counts.iter_mut().find(|(m, _)| m == n) {
            x.1 += 1;
        } else {
            counts.push((n.clone(), 1));
        }
    }
    counts.iter().map(|(n, c)| if *c > 1 { format!("{}×{}", n, c) } else { n.clone() }).collect::<Vec<_>>().join(" + ")
}

fn sanitize(n: &str) -> String {
    let lower = n.to_string();
    if C_RESERVED.contains(&n) || n.starts_with("fsc_") || n.starts_with("fascon") || n.starts_with("arena_") || n.starts_with("mmio_") || n.starts_with("FASCON") || n.starts_with("MMIO_") {
        format!("{}_", lower)
    } else {
        lower
    }
}

fn sanitize_field(n: &str) -> String {
    if C_RESERVED.contains(&n) {
        format!("{}_", n)
    } else {
        n.to_string()
    }
}

/// C の左辺値か（`&v` を取れるか）: 名前・メンバ・添字・`(*p)`。定数・呼び出し・キャストは違う
/// whether a C expression is an lvalue (`&v` can be taken): names, members, subscripts, `(*p)`; not constants, calls or
/// casts
pub(crate) fn is_c_lvalue(v: &str) -> bool {
    let v = v.trim();
    if v.is_empty() || v == "NULL" || v.starts_with(|c: char| c.is_ascii_digit() || c == '-' || c == '{') {
        return false;
    }
    if v.starts_with("(*") && v.ends_with(')') {
        return true;
    }
    if v.starts_with('(') || v.ends_with(')') {
        return false;
    }
    v.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '.' | '-' | '>' | '[' | ']' | '*' | '(' | ')' | ' '))
}

/// C の名前 1 つか（一時変数・ローカル） / whether a C expression is a single name (a temporary or a local)
fn is_c_ident(v: &str) -> bool {
    let v = v.trim();
    !v.is_empty() && v.starts_with(|c: char| c.is_ascii_alphabetic() || c == '_') && v.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
}

fn is_simple_c(v: &str) -> bool {
    let v = v.trim();
    if v.is_empty() {
        return true;
    }
    // 整数定数のマクロ・キャスト（`INT64_C(5)`、`((uint8_t)5u)`） / integer-constant macros and casts
    for m in ["INT64_C(", "UINT64_C("] {
        if let Some(rest) = v.strip_prefix(m) {
            if let Some(num) = rest.strip_suffix(')') {
                if num.chars().all(|c| c.is_ascii_hexdigit() || c == 'x' || c == '-') {
                    return true;
                }
            }
        }
    }
    if v.starts_with("((") && v.ends_with("u)") || v.starts_with("((") && v.ends_with(')') && v.matches('(').count() == 2 {
        if let Some(i) = v.find(')') {
            let num = &v[i + 1..v.len() - 1];
            if !num.is_empty() && num.trim_end_matches('u').chars().all(|c| c.is_ascii_hexdigit() || c == 'x' || c == '-') {
                return true;
            }
        }
    }
    v.chars().all(|c| c.is_ascii_alphanumeric() || c == '_') || v.parse::<i64>().is_ok() || (v.ends_with('u') && v[..v.len() - 1].chars().all(|c| c.is_ascii_hexdigit() || c == 'x'))
}

fn place_is_stable(p: &str) -> bool {
    // 世代検査なしのスロット参照（`arena_x_slot(id)->f`）は 2 回書いても安い / an unchecked slot reference is cheap to repeat
    let q = p.replace("_slot(", "");
    let calls = q.matches('(').count();
    let paren_only = q.matches("(*").count();
    (!p.contains("_at(") && !p.contains("fascon_idx") && calls == paren_only) || !p.contains('(')
}

fn paren(v: &str) -> String {
    if is_simple_c(v) || (v.starts_with('(') && v.ends_with(')') && balanced_outer(v)) {
        v.to_string()
    } else {
        format!("({})", v)
    }
}

fn strip_parens(v: &str) -> &str {
    if v.starts_with('(') && v.ends_with(')') && balanced_outer(v) && !v.starts_with("((") {
        &v[1..v.len() - 1]
    } else {
        v
    }
}

fn strip_all_parens(v: &str) -> &str {
    let mut cur = v;
    while cur.starts_with('(') && cur.ends_with(')') && balanced_outer(cur) {
        let inner = &cur[1..cur.len() - 1];
        // キャスト `(T)x` の括弧は外さない / never strip the parentheses of a cast
        if inner.ends_with(" *") || inner.chars().all(|c| c.is_ascii_alphanumeric() || c == '_') {
            break;
        }
        cur = inner;
    }
    cur
}

/// 最初の `(` が最後の `)` と対応しているか / does the first `(` match the last `)`?
fn balanced_outer(v: &str) -> bool {
    let mut depth = 0i32;
    for (i, c) in v.char_indices() {
        match c {
            '(' => depth += 1,
            ')' => {
                depth -= 1;
                if depth == 0 && i != v.len() - 1 {
                    return false;
                }
            }
            _ => {}
        }
    }
    depth == 0
}

fn negate(c: &str) -> String {
    if let Some(x) = c.strip_suffix(" != NULL") {
        return format!("{} == NULL", x);
    }
    if let Some(x) = c.strip_suffix(" != 0u") {
        return format!("{} == 0u", x);
    }
    if c.starts_with('(') && c.ends_with(')') && balanced_outer(c) {
        let inner = &c[1..c.len() - 1];
        if let Some(x) = inner.strip_suffix(" != NULL") {
            return format!("({} == NULL)", x);
        }
        if let Some(x) = inner.strip_suffix(" != 0u") {
            return format!("({} == 0u)", x);
        }
    }
    format!("!{}", paren(c))
}

fn const_eval_simple(s: &Sema, e: &Expr) -> Option<i128> {
    match &e.kind {
        ExprKind::Int(v, _) => Some(if s.neg_lits.contains(&e.id) { -(*v as i128) } else { *v as i128 }),
        ExprKind::Path(n) => s.t.static_by_name.get(n).and_then(|&i| s.t.statics[i].int_value),
        ExprKind::Unary(UnOp::Neg, x) => {
            if let ExprKind::Int(..) = x.kind {
                const_eval_simple(s, x)
            } else {
                const_eval_simple(s, x).map(|v| -v)
            }
        }
        ExprKind::Unary(UnOp::Not, x) => const_eval_simple(s, x).map(|v| !v),
        ExprKind::Cast(x, _) => const_eval_simple(s, x),
        ExprKind::Binary(op, a, b) => {
            let x = const_eval_simple(s, a)?;
            let y = const_eval_simple(s, b)?;
            match op {
                BinOp::Add => x.checked_add(y),
                BinOp::Sub => x.checked_sub(y),
                BinOp::Mul => x.checked_mul(y),
                BinOp::Div if y != 0 => Some(x / y),
                BinOp::Rem if y != 0 => Some(x % y),
                BinOp::Shl if (0..64).contains(&y) => x.checked_shl(y as u32),
                BinOp::Shr if (0..128).contains(&y) => Some(x >> y),
                BinOp::BitAnd => Some(x & y),
                BinOp::BitOr => Some(x | y),
                BinOp::BitXor => Some(x ^ y),
                _ => None,
            }
        }
        _ => None,
    }
}

/// アリーナの添字のビット数 K = ceil(log2(容量))（1〜24） / index bits of an arena: K = ceil(log2(capacity)) (1..24)
pub fn arena_k(cap: u32) -> u32 {
    let mut k = 1u32;
    while (1u64 << k) < cap as u64 {
        k += 1;
    }
    k
}

/// 3 桁ごとのカンマ区切り / thousands separators
fn group(v: u64) -> String {
    let s = v.to_string();
    let mut out = String::new();
    for (i, ch) in s.chars().enumerate() {
        if i > 0 && (s.len() - i) % 3 == 0 {
            out.push(',');
        }
        out.push(ch);
    }
    out
}

/// ブロックがただ 1 個の式（文または末尾）だけなら、その式 / the single expression of a block (a statement or the tail)
fn single_expr(b: &Block) -> Option<&Expr> {
    match (b.stmts.as_slice(), &b.tail) {
        ([Stmt::Expr(e)], None) => Some(e),
        ([], Some(t)) => Some(t),
        _ => None,
    }
}

/// `a && b && c` を項に分ける / split `a && b && c` into its conjuncts
fn flatten_and<'e>(e: &'e Expr, out: &mut Vec<&'e Expr>) {
    match &e.kind {
        ExprKind::Binary(BinOp::And, l, r) => {
            flatten_and(l, out);
            flatten_and(r, out);
        }
        _ => out.push(e),
    }
}

/// ブロックの文がすべて式文（let なし）なら、その式の列 / the expressions of a block made only of expression statements
fn block_exprs(b: &Block) -> Option<Vec<&Expr>> {
    let mut v = Vec::new();
    for st in &b.stmts {
        match st {
            Stmt::Expr(e) => v.push(e),
            Stmt::Let(_) => return None,
        }
    }
    if let Some(t) = &b.tail {
        v.push(t);
    }
    if v.is_empty() {
        None
    } else {
        Some(v)
    }
}

/// 比較の左右を入れ替えた演算子 / the comparison with its operands swapped
fn mirror_cmp(op: BinOp) -> BinOp {
    match op {
        BinOp::Lt => BinOp::Gt,
        BinOp::Gt => BinOp::Lt,
        BinOp::Le => BinOp::Ge,
        BinOp::Ge => BinOp::Le,
        o => o,
    }
}

/// `a + b + c` を葉に分ける / split `a + b + c` into its leaves
fn flatten_add<'e>(e: &'e Expr, out: &mut Vec<&'e Expr>) {
    match &e.kind {
        ExprKind::Binary(BinOp::Add, l, r) => {
            flatten_add(l, out);
            flatten_add(r, out);
        }
        _ => out.push(e),
    }
}

/// 世代を収める最小の型（世代は 32-K ビット） / the narrowest type that holds a generation (32-K bits)
pub fn gen_type(k: u32) -> &'static str {
    match 32 - k {
        0..=8 => "f20_gen8_t",
        9..=16 => "f20_gen16_t",
        _ => "f20_gen32_t",
    }
}

/// その型の大きさ（バイト） / its size in bytes
pub fn gen_bytes(k: u32) -> u64 {
    match 32 - k {
        0..=8 => 1,
        9..=16 => 2,
        _ => 4,
    }
}

// ───────────── ユニバーサル OS 拡張の C 生成 / C generation for the universal-OS extension ─────────────

/// PAC の修飾子: 関数の型の名前から作る 64 ビットの定数（型の違う関数ポインタへすり替えると AUTIA が失敗する）
/// the PAC modifier: a 64-bit constant made from the function type's name (substituting a pointer of another type makes
/// AUTIA fail)
pub fn pac_modifier(type_name: &str) -> String {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for b in type_name.bytes() {
        h ^= b as u64;
        h = h.wrapping_mul(0x0000_0100_0000_01b3);
    }
    format!("UINT64_C({:#018x})", h)
}

/// `start` で始まる C の関数（次の行頭の `}` まで）を置き換える / replace the C function starting with `start` (up to the next
/// `}` at the start of a line)
fn replace_fn(text: &str, start: &str, new: &str) -> String {
    let Some(a) = text.find(start) else { return text.to_string() };
    let Some(rel) = text[a..].find("\n}\n") else { return text.to_string() };
    let b = a + rel + 3;
    format!("{}{}{}", &text[..a], new, &text[b..])
}

/// 浮動小数点のリテラルを C に: 小数点も指数も無ければ `.0` を足し、f32 は `f` を付ける（C コンパイラが型ごとに正しく丸める）
/// a float literal in C: add `.0` when there is neither a point nor an exponent, and `f` for f32 (the C compiler rounds it
/// correctly per type)
pub fn float_lit_c(text: &str, t: &Ty) -> String {
    let mut s = text.to_string();
    if !s.contains('.') && !s.contains('e') && !s.contains('E') {
        s.push_str(".0");
    }
    match t {
        Ty::Float(crate::lexer::FloatTy::F32) => format!("{}f", s),
        _ => s,
    }
}

/// `f32::NAN` などの定数の C（GCC / Clang の組み込みと、往復できる 10 進） / the C of constants such as `f32::NAN` (GCC /
/// Clang builtins and decimals that read back exactly)
pub fn float_const_c(ft: crate::lexer::FloatTy, c: &str) -> String {
    use crate::lexer::FloatTy;
    let s = match (ft, c) {
        (FloatTy::F32, "NAN") => "__builtin_nanf(\"\")",
        (FloatTy::F32, "INFINITY") => "__builtin_inff()",
        (FloatTy::F32, "NEG_INFINITY") => "(-__builtin_inff())",
        (FloatTy::F32, "MAX") => "3.40282347e+38f",
        (FloatTy::F32, "MIN") => "(-3.40282347e+38f)",
        (FloatTy::F32, "MIN_POSITIVE") => "1.17549435e-38f",
        (FloatTy::F32, _) => "1.1920929e-07f",
        (FloatTy::F64, "NAN") => "__builtin_nan(\"\")",
        (FloatTy::F64, "INFINITY") => "__builtin_inf()",
        (FloatTy::F64, "NEG_INFINITY") => "(-__builtin_inf())",
        (FloatTy::F64, "MAX") => "1.7976931348623157e+308",
        (FloatTy::F64, "MIN") => "(-1.7976931348623157e+308)",
        (FloatTy::F64, "MIN_POSITIVE") => "2.2250738585072014e-308",
        (FloatTy::F64, _) => "2.220446049250313e-16",
    };
    s.to_string()
}

/// 整数型の下限・上限の C の定数（飽和変換の範囲） / the C constants of an integer type's bounds (the saturation range)
fn int_limits_c(it: IntTy) -> (&'static str, &'static str) {
    match it {
        IntTy::I8 => ("INT8_MIN", "INT8_MAX"),
        IntTy::I16 => ("INT16_MIN", "INT16_MAX"),
        IntTy::I32 => ("INT32_MIN", "INT32_MAX"),
        IntTy::I64 => ("INT64_MIN", "INT64_MAX"),
        IntTy::Isize => ("INTPTR_MIN", "INTPTR_MAX"),
        IntTy::U8 => ("0", "UINT8_MAX"),
        IntTy::U16 => ("0", "UINT16_MAX"),
        IntTy::U32 => ("0", "UINT32_MAX"),
        IntTy::U64 => ("0", "UINT64_MAX"),
        IntTy::Usize => ("0", "UINTPTR_MAX"),
    }
}

/// `#[fast_math]` の範囲にある `for id in @a` のループ変数を集める（関数の属性・ループの属性はその中の入れ子のループにも
/// 効く。--fast-math はプログラム全体） / collect the loop variables of `for id in @a` loops inside `#[fast_math]` (a
/// function or loop attribute also covers the loops nested in it; --fast-math covers the whole program)
fn fast_math_vars(s: &Sema) -> HashSet<BindId> {
    fn walk(e: &Expr, on: bool, prog: &crate::ast::Program, out: &mut HashSet<BindId>) {
        let here = on || prog.fast_math_loops.contains_key(&e.id);
        if let ExprKind::For { bind, iter: ForIter::Arena(..), .. } = &e.kind {
            if here {
                out.insert(*bind);
            }
        }
        let inner = if matches!(e.kind, ExprKind::For { .. } | ExprKind::While { .. } | ExprKind::Loop { .. }) { here } else { on };
        for c in crate::flow::children(e) {
            match c {
                crate::flow::Child::E(x) => walk(x, inner, prog, out),
                crate::flow::Child::B(b) => {
                    for st in &b.stmts {
                        match st {
                            Stmt::Let(l) => {
                                if let Some(i) = &l.init {
                                    walk(i, inner, prog, out);
                                }
                            }
                            Stmt::Expr(x) => walk(x, inner, prog, out),
                        }
                    }
                    if let Some(t) = &b.tail {
                        walk(t, inner, prog, out);
                    }
                }
            }
        }
    }
    let global = crate::universal::FAST_MATH.load(std::sync::atomic::Ordering::Relaxed);
    let mut out = HashSet::new();
    for f in &s.t.fns {
        if let Item::Fn(fd) = &s.prog.items[f.item] {
            let on = global || fd.attrs.iter().any(|a| a.name == "fast_math");
            for st in &fd.body.stmts {
                match st {
                    Stmt::Let(l) => {
                        if let Some(i) = &l.init {
                            walk(i, on, s.prog, &mut out);
                        }
                    }
                    Stmt::Expr(x) => walk(x, on, s.prog, &mut out),
                }
            }
            if let Some(t) = &fd.body.tail {
                walk(t, on, s.prog, &mut out);
            }
        }
    }
    out
}
