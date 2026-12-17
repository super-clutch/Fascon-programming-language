//! リージョンと OS・装置の層: アリーナ・バンプ・タスク・MMIO・I/O ポートの表、EL0 との境界とシステムコール、ユニバーサル OS 拡張（プロセス表・マガジン・RCU・catch_fault・アセンブリの境界）、アクセラレータ（gpu / qpu / spe / photonic / quantum）
//! regions and the OS / device layer: arena, bump, task, MMIO and I/O-port tables, the EL0 boundary and system calls, the universal-OS extension (process tables, magazines, RCU, catch_fault, the assembly boundary) and accelerators (gpu / qpu / spe / photonic / quantum)
//!
//! src/codegen.rs から分けた部分（2026-12、生成 C は 1 バイトも変わらない。docs/ARCHITECTURE.md）
//! split out of src/codegen.rs (December 2026; the generated C does not change by a single byte; docs/ARCHITECTURE.md)
use super::*;

impl<'a, 'p> Cg<'a, 'p> {
    /// task_arena: スロットごとのカーネルスタックと、生成（alloc + 文脈の用意）・終了（解放 + 切り替え）の関数
    /// task_arena: the per-slot kernel stacks and the functions for creation (alloc + context setup) and exit (free + switch)
    pub(super) fn gen_task_arena(&mut self, ai: usize) -> String {
        let a = self.s.t.arenas[ai].clone();
        let n = a.name.clone();
        let et = self.cty(&a.elem);
        let id = self.id_name(ai);
        let stack = a.task_stack.unwrap_or(16384);
        let c1 = self.c(
            "task_arena: スロットごとのカーネルスタック（下 1/4 はそのタスクのフレームリージョン）",
            "task_arena: one kernel stack per slot (its lowest quarter is the task's frame region)",
        );
        let c2 = self.c("終了: 自分のスロットを返して、ほかのタスクへ切り替える（戻らない）", "exit: free the own slot and switch to another task (never returns)");
        let c3 = self.c("生成: スロットの確保と文脈の用意を 1 つの閉じた区間で行う", "creation: allocate the slot and set up the context in one closed section");
        // generic-os: スタックは 4 KiB 境界・4 KiB の守りページ込み（BSP がフレームリージョンとスタックの間を未マップにする）
        // generic-os: stacks are 4 KiB aligned and include a 4 KiB guard page (the BSP unmaps it between the frame region and
        // the stack)
        let (sa, sz) = if self.o.profile == crate::target::Profile::GenericOs { ("4096", format!("ARENA_{n}_STACK_ALLOC", n = n)) } else { ("16", format!("ARENA_{n}_STACK", n = n)) };
        let guard_def = if self.o.profile == crate::target::Profile::GenericOs { format!("#define ARENA_{n}_STACK_ALLOC ((((ARENA_{n}_STACK) + 4095u) & ~4095u) + 4096u) /* {} */\n", self.c("守りページ 4 KiB を含む", "including a 4 KiB guard page"), n = n) } else { String::new() };
        // generic-os のスタックは別の区分（BSP が起動時に 4 KiB のページへ分ける範囲） / generic-os stacks get their own section
        // (the range the BSP splits into 4 KiB pages at boot)
        let sect = if self.o.profile == crate::target::Profile::GenericOs { ".bss.fascon_kstacks" } else { ".bss.fascon_stacks" };
        let stack_body = format!(
            "/* {c1} */\n#define ARENA_{n}_STACK {stack}u\n{gd}static uint8_t fsc_task_stacks_{n}[ARENA_{n}_CAP][{sz}] __attribute__((aligned({sa}), section(\"{sect}\")));\n",
            c1 = c1, n = n, stack = stack, gd = guard_def, sz = sz, sa = sa, sect = sect
        );
        format!(
            "{stack_body}\
/* {c2} */\nstatic FASCON_NORETURN FASCON_MAYBE_UNUSED void fsc_task_exit_{n}(void) {{\n    (void)fascon_plat_irq_save();\n    (void)arena_{n}_free(({id})fascon_plat_task_current());\n    fascon_plat_task_exit();\n}}\n\
/* {c3} */\nstatic FASCON_MAYBE_UNUSED {id} arena_{n}_start(const {et} *v, void (*entry)(uint64_t), uint64_t arg) {{\n    const uint64_t im = fascon_plat_irq_save();\n    {id} id = arena_{n}_alloc(v);\n    if (id != 0u) {{\n        const uint32_t i = F20_ID_INDEX(id, ARENA_{n}_K);\n        if (!fascon_plat_task_create(i, id, entry, arg, fsc_task_stacks_{n}[i], {sz}, fsc_task_exit_{n})) {{\n            (void)arena_{n}_free(id);\n            id = 0u;\n        }}\n    }}\n    fascon_plat_irq_restore(im);\n    return id;\n}}\n\n",
            stack_body = stack_body, c2 = c2, c3 = c3, n = n, id = id, et = et, sz = sz
        )
    }

    /// generic-os: 間接呼び出しの前に AUTIA で検証した関数ポインタ / the function pointer authenticated with AUTIA before an
    /// indirect call (generic-os)
    pub(super) fn pac_auth(&mut self, ct: &Ty, cv: String) -> String {
        if self.o.profile != crate::target::Profile::GenericOs || !matches!(ct, Ty::Fn(..)) {
            return cv;
        }
        self.report.pac_auths += 1;
        let c = self.cty(ct);
        let m = pac_modifier(&self.mangle(ct));
        format!("(({})f20_pac_auth((void *){}, {}))", c, cv, m)
    }

    /// プロファイルごとの #define（Classic は空 = 今までと同じ C） / per-profile #defines (empty for Classic = the same C as before)
    pub(super) fn profile_defines(&self) -> String {
        use crate::target::Profile;
        match self.o.profile {
            Profile::Classic => String::new(),
            Profile::Rtos => format!(
                "#define FASCON2_RTOS 1 /* {} */\n",
                self.c("--target rtos: 32 ビット Id・固定長 .fascon_arena・再帰なし（スタック消費はコンパイラが静的に証明）", "--target rtos: 32-bit Ids, fixed .fascon_arena, no recursion (stack use proven statically by the compiler)")
            ),
            Profile::GenericOs => format!(
                "#define FASCON2_GENERIC_OS 1 /* {} */\n#define FASCON2_ID64 1 /* {} */\n",
                self.c("--target generic-os: 仮想番地を予約したアリーナ・Per-CPU マガジン・RCU・PAN / PAC / BTI", "--target generic-os: VA-reserved arenas, per-CPU magazines, RCU, PAN / PAC / BTI"),
                self.c("f20_id_t = uint64_t [上位 32 = 世代 | 下位 32 = 添字]、0ULL = None", "f20_id_t = uint64_t [upper 32 = generation | lower 32 = index], 0ULL = None")
            ),
            Profile::Hpc => {
                let t = self.s.topology.unwrap_or(crate::target::Topology::HPC_DEFAULT);
                format!(
                    "#define FASCON2_HPC 1 /* {} */\n#define FASCON2_ID64 1 /* {} */\n#define FASCON2_MAX_CPUS {}u /* {} */\n",
                    self.c("--target hpc: 2 MiB 境界のアリーナ（MADV_HUGEPAGE）・計算コアの物理コアへのピン留め・コアごとのメモリの NUMA ローカルな固定", "--target hpc: 2 MiB-aligned arenas (MADV_HUGEPAGE), compute cores pinned to physical cores, per-core memory bound NUMA-locally"),
                    self.c("f20_id_t = uint64_t [上位 32 = 世代 | 下位 32 = 添字]、0ULL = None", "f20_id_t = uint64_t [upper 32 = generation | lower 32 = index], 0ULL = None"),
                    t.cores,
                    self.c(&format!("計算ノードの形: {}", t.spec()), &format!("the compute node's shape: {}", t.spec()))
                )
            }
        }
    }

    pub(super) fn gen_arena(&mut self, ai: usize) -> String {
        let a = self.s.t.arenas[ai].clone();
        let n = a.name.clone();
        let cap = a.cap;
        let k = arena_k(cap);
        let et = self.cty(&a.elem);
        let id = self.id_name(ai);
        let nd = self.s.t.needs_drop(&a.elem);
        // 完全列化: スロットの要素は残った部分の型 st（et は要素まるごとの型のまま） / True SoA: the slot element is the
        // part type st (et stays the whole element type)
        let ts = self.tsoa.get(ai).map_or(false, |v| !v.is_empty());
        let st = if ts { self.ts_part(ai) } else { et.clone() };
        // drop: (*p) を解放する（確保に失敗した値 v にも使う）。drop_slot: free でスロットの要素を解放する（完全列化なら列から
        // 組み立て直した一時値を解放する。#[on_drop] の関数は列の値を見る）
        // drop: drops (*p) (also used for the value v when alloc fails); drop_slot: drops the slot element in free (for
        // True SoA a temporary rebuilt from the columns, so the #[on_drop] function sees the column values)
        let drop = if nd { self.drop_code(&a.elem, "(*p)") } else { String::new() };
        let drop_slot = if nd && ts {
            format!("{{ {et} _tv = arena_{n}_load(F20_ID_INDEX(id, ARENA_{n}_K)); {d} }}", et = et, n = n, d = self.drop_code(&a.elem, "_tv"))
        } else {
            drop.clone()
        };
        let slots = 1u64 << k;
        // generic-os（64 ビット Id）では世代はいつも 32 ビット / with 64-bit Ids (generic-os) generations are always 32 bits
        let gbits = if self.o.profile.id64() { 32 } else { 32 - k };
        let gens = (1u64 << gbits) - 1;
        let total = cap as u64 * gens;
        let mut o = String::new();
        let _ = writeln!(
            o,
            "/* ───── arena {n}: {t}[{cap}] — {d} ───── */",
            n = n,
            t = self.s.t.display(&a.elem),
            cap = cap,
            d = self.c("Kernel リージョン（静的・.bss）", "Kernel region (static, .bss)")
        );
        let _ = writeln!(
            o,
            "/* {} */",
            self.c(
                &format!(
                    "K = {k}: Id = [世代 {g} ビット | 添字 {k} ビット]。表は 2^{k} = {slots} スロット + 番兵 1（容量を超える {pad} スロットは配らない詰め物）。\n * 1 スロットあたり {gens} 世代まで再利用し、使い切ったスロットは引退（世代は一周しない）。確保はアリーナ全体で {total} 回まで。",
                    k = k,
                    g = gbits,
                    slots = group(slots),
                    pad = group(slots - cap as u64),
                    gens = group(gens),
                    total = group(total)
                ),
                &format!(
                    "K = {k}: Id = [generation {g} bits | index {k} bits]. The table has 2^{k} = {slots} slots + 1 sentinel ({pad} slots past the capacity are padding that is never handed out).\n * Each slot is reused for up to {gens} generations, then retires (generations never wrap). {total} allocations over the arena's life.",
                    k = k,
                    g = gbits,
                    slots = group(slots),
                    pad = group(slots - cap as u64),
                    gens = group(gens),
                    total = group(total)
                )
            )
        );
        let _ = writeln!(o, "#define ARENA_{n}_K {k}u\n#define ARENA_{n}_CAP {cap}u", n = n, k = k, cap = cap);
        let al = self.s.t.type_align_attr(&a.elem).max(16);
        if ts {
            o.push_str(&self.gen_tsoa_part(ai));
        }
        let _ = writeln!(
            o,
            "typedef struct {al16}{{\n    {decl};\n}} f20_slot_{n}_t; /* {c} */",
            al16 = if ts { "" } else { "F20_ALIGN16 " },
            decl = if ts { format!("{} v", st) } else { self.cdecl(&a.elem, "v") },
            n = n,
            c = if ts {
                self.c("スロットに残る部分の自然な整列（完全列化のフィールドは列へ出た。表は FFI の境界を通らない）", "the natural alignment of the part left in the slot (the True-SoA fields moved to columns; the table never crosses an FFI boundary)")
            } else if al > 16 {
                self.c(&format!("{} バイト境界のスロット（要素の #[repr(align({}))]）", al, al), &format!("a slot on a {}-byte boundary (the element's #[repr(align({}))])", al, al))
            } else {
                self.c("16 バイト境界のスロット", "a slot on a 16-byte boundary")
            }
        );
        let has_mirror = !self.arena_cols[ai].is_empty();
        let has_cols = has_mirror || ts;
        if has_cols {
            let _ = writeln!(
                o,
                "/* {} */\ntypedef struct F20_ALIGN128 {{",
                self.c(
                    "列: この表を走査する集計が読む値だけを密に並べた写し（スロットが正本。書くのは arena_{名前}_mirror / _unmirror だけ）。どの列も 128 B 境界から",
                    "columns: dense mirrors of exactly the values the reductions over this table read (the slot stays authoritative; only arena_<name>_mirror / _unmirror write them); every column starts on 128 B"
                )
                .replace("{名前}", &n)
            );
            let cols: Vec<(String, ColKind, String, String, Vec<usize>)> = self.arena_cols[ai].iter().map(|c| (c.name.clone(), c.kind, c.val.clone(), c.cond.clone(), c.lines.clone())).collect();
            for (cn, kind, val, cond, lines) in &cols {
                let ls = lines.iter().map(|l| l.to_string()).collect::<Vec<_>>().join(", ");
                let what = match kind {
                    ColKind::Agg { .. } => {
                        if cond.is_empty() {
                            self.c(&format!("集計の列: {}（{} 行目の総和）", val, ls), &format!("aggregate column: {} (the sum on line {})", val, ls))
                        } else {
                            self.c(&format!("集計の列: {} ? {} : 0（{} 行目）", cond, val, ls), &format!("aggregate column: {} ? {} : 0 (line {})", cond, val, ls))
                        }
                    }
                    ColKind::Bits => self.c(&format!("ビット列: 生存 && {}（{} 行目の個数）", cond, ls), &format!("bit column: live && {} (the count on line {})", cond, ls)),
                    ColKind::FKey { ft, max } => {
                        let f = format!("{}F20_KEY_{}", if *max { "~" } else { "" }, ft.name().to_uppercase());
                        if cond.is_empty() {
                            self.c(&format!("浮動小数点の鍵の列: 生存 ? {}({}) : NONE（NaN も NONE、-0.0 は +0.0 の鍵。{} 行目の選択）", f, val, ls), &format!("float key column: live ? {}({}) : NONE (NaN is NONE too, -0.0 gets the key of +0.0; the pick on line {})", f, val, ls))
                        } else {
                            self.c(&format!("浮動小数点の鍵の列: 生存 && {} ? {}({}) : NONE（NaN も NONE。{} 行目の選択）", cond, f, val, ls), &format!("float key column: live && {} ? {}({}) : NONE (NaN is NONE too; the pick on line {})", cond, f, val, ls))
                        }
                    }
                    ColKind::Key { max, .. } => {
                        let f = if *max { "~enc" } else { "enc" };
                        if cond.is_empty() {
                            self.c(&format!("鍵の列: 生存 ? {}({}) : NONE（{} 行目の選択）", f, val, ls), &format!("key column: live ? {}({}) : NONE (the pick on line {})", f, val, ls))
                        } else {
                            self.c(&format!("鍵の列: 生存 && {} ? {}({}) : NONE（{} 行目の選択）", cond, f, val, ls), &format!("key column: live && {} ? {}({}) : NONE (the pick on line {})", cond, f, val, ls))
                        }
                    }
                };
                let decl = match kind {
                    ColKind::Agg { wide: true } => format!("uint64_t {}[F20_COL_LEN(ARENA_{}_K)]", cn, n),
                    ColKind::Agg { wide: false } => format!("uint32_t {}[F20_COL_LEN(ARENA_{}_K)]", cn, n),
                    ColKind::Bits => format!("uint64_t {}[F20_COL_WORDS(ARENA_{}_K)]", cn, n),
                    ColKind::Key { .. } | ColKind::FKey { .. } => format!("int64_t {}[F20_COL_LEN(ARENA_{}_K)]", cn, n),
                };
                let _ = writeln!(o, "    F20_ALIGN128 {}; /* {} */", decl, what);
            }
            o.push_str(&self.gen_tsoa_cols(ai));
            let _ = writeln!(o, "}} f20_cols_{}_t;", n);
        }
        let gpu = self.s.t.arenas[ai].gpu;
        let _ = writeln!(
            o,
            "{def}; /* {c} */\nstatic f20_arena_t({n}) arena_{n} {st}(f20_arena_t({n})); /* {pl} */\n_Static_assert(ARENA_{n}_CAP <= F20_SLOTS(ARENA_{n}_K), \"arena {n}: the capacity must fit in 2^K slots\");\n",
            st = if gpu { "F20_GPU_STORAGE" } else { "F20_ARENA_STORAGE" },
            n = n,
            def = if has_cols { format!("F20_DEFINE_TABLE_COLS({n}, ARENA_{n}_K, {gt}, f20_cols_{n}_t)", n = n, gt = self.gen_ty(k)) } else { format!("F20_DEFINE_TABLE({n}, ARENA_{n}_K, {gt})", n = n, gt = self.gen_ty(k)) },
            c = if has_cols {
                self.c(
                    &format!("管理情報（128 B を占有）| 生存ビットマップ live[{}] | 列 col | gen[2^K]（世代 {} ビットを {} に）| link[2^K] | slot[2^K + 1]（SoA・各配列は 128 B 境界）", (slots + 63) / 64, gbits, self.gen_ty(k)),
                    &format!("bookkeeping (a 128 B block of its own) | live bitmap live[{}] | columns col | gen[2^K] ({}-bit generations in {}) | link[2^K] | slot[2^K + 1] (SoA, every array on a 128 B boundary)", (slots + 63) / 64, gbits, self.gen_ty(k))
                )
            } else {
                self.c(
                    &format!("管理情報（128 B を占有）| 生存ビットマップ live[{}] | gen[2^K]（世代 {} ビットを {} に）| link[2^K] | slot[2^K + 1]（SoA・各配列は 128 B 境界）", (slots + 63) / 64, gbits, self.gen_ty(k)),
                    &format!("bookkeeping (a 128 B block of its own) | live bitmap live[{}] | gen[2^K] ({}-bit generations in {}) | link[2^K] | slot[2^K + 1] (SoA, every array on a 128 B boundary)", (slots + 63) / 64, gbits, self.gen_ty(k))
                )
            },
            pl = if gpu {
                self.c(
                    ".bss.fascon_gpu（ELF）。2 MiB 境界（PE / Mach-O は 4 KiB）: 装置と共有するピン留めできるページ（Unified Memory / Pinned Host Memory）",
                    ".bss.fascon_gpu (ELF); a 2 MiB boundary (4 KiB on PE / Mach-O): pinnable pages shared with the device (Unified Memory / Pinned Host Memory)",
                )
            } else {
                self.c(
                    ".bss.fascon_arena（ELF）。1 MiB 以上の表は 2 MiB 境界: ラージページ 1 枚で TLB 1 エントリ",
                    ".bss.fascon_arena (ELF); tables of 1 MiB or more on a 2 MiB boundary: one large page, one TLB entry",
                )
            }
        );
        let _ = writeln!(
            o,
            "/* {c} */\nstatic inline FASCON_MAYBE_UNUSED {et} *arena_{n}_get({id} id) {{\n    const uint32_t i = F20_ID_INDEX(id, ARENA_{n}_K), g = F20_ID_GEN(id, ARENA_{n}_K);\n    if (FASCON_LIKELY(arena_{n}.gen[i] == g && g != 0u)) return &arena_{n}.slot[i].v;\n    return NULL;\n}}\n",
            c = self.c(
                "ルックアップ（Option を返す。古い Id は NULL = None の腕）。呼び出し側がこの結果で分岐する（ソースに書いた if let / match）ので、\n * 比較は予測の効く分岐のまま: CPU は世代とスロットの読み出しを並行して進める。分岐を持たない検査は @a[id] 側（番兵 + ラッチ）",
                "lookup (returns an Option; a stale Id gives NULL = the None arm). The caller branches on the result (the if let / match in the source),\n * so the compare stays a predicted branch and the CPU fetches the generation and the slot in parallel; the branch-free check is the @a[id] one (sentinel + latch)"
            ),
            et = st,
            n = n,
            id = id
        );
        if nd {
            let _ = writeln!(
                o,
                "/* {c} */\nstatic inline FASCON_MAYBE_UNUSED {et} *arena_{n}_at_strict({id} id, const char *site) {{\n    {et} *p = arena_{n}_get(id);\n    if (FASCON_UNLIKELY(p == NULL)) fascon_stale_id_panic(id, ARENA_{n}_K, \"{n}\", site);\n    return p;\n}}\n",
                c = self.c(
                    "生存を証明できない @a[id]（要素が own を持つ型）: 番兵へ逸らすと own の唯一性が崩れるので、ここだけはその場で止める",
                    "an unproven @a[id] whose element holds own: diverting to the sentinel would break own's uniqueness, so this one stops on the spot"
                ),
                et = st,
                n = n,
                id = id
            );
        } else {
            let _ = writeln!(
                o,
                "/* {c} */\nstatic inline FASCON_MAYBE_UNUSED const {et} *arena_{n}_at_r({id} id, uint32_t *F20_RESTRICT flt) {{\n    const uint32_t i = F20_ID_INDEX(id, ARENA_{n}_K), g = F20_ID_GEN(id, ARENA_{n}_K);\n    *flt |= (uint32_t)(arena_{n}.gen[i] != g) | (uint32_t)(g == 0u); /* F20_FAULT_STALE */\n    return &arena_{n}.slot[i].v;\n}}\n",
                c = self.c(
                    "生存を証明できない @a[id] の読み出し: 世代の比較はラッチへ流すだけで、スロットの番地は比較を待たない（検査なしの読み出しと同じ速さ）。\n * 古い Id でも読むのは表の中の同じ型の値か 0（死んだスロット）なので、メモリは壊れない。止めるのは次のコミット点",
                    "a read of an unproven @a[id]: the generation compare only feeds the latch and the slot address does not wait for it (as fast as an unchecked read).\n * a stale Id still reads a value of the same type inside the table, or zero (a dead slot), so memory stays intact; the stop happens at the next commit point"
                ),
                et = st,
                n = n,
                id = id
            );
            let _ = writeln!(
                o,
                "/* {c} */\nstatic inline FASCON_MAYBE_UNUSED {et} *arena_{n}_at({id} id, uint32_t *F20_RESTRICT flt) {{\n    const uint32_t i = F20_ID_INDEX(id, ARENA_{n}_K), g = F20_ID_GEN(id, ARENA_{n}_K);\n    const uint32_t bad = (uint32_t)(arena_{n}.gen[i] != g) | (uint32_t)(g == 0u);\n    *flt |= bad; /* F20_FAULT_STALE */\n    return &arena_{n}.slot[(i & (bad - 1u)) | (F20_SENTINEL(ARENA_{n}_K) & (0u - bad))].v;\n}}\n",
                c = self.c(
                    "生存を証明できない @a[id] への書き込み・&mut: 世代が違えば番兵スロットへ逸らしてラッチを立てる。分岐なし。本物のスロットは汚れず、止めるのは次のコミット点（外へ影響が出る前）",
                    "a write or &mut borrow of an unproven @a[id]: a wrong generation is diverted to the sentinel slot and latched, with no branch; no real slot is touched, and the stop happens at the next commit point (before any external effect)"
                ),
                et = st,
                n = n,
                id = id
            );
        }
        let _ = writeln!(
            o,
            "/* {c} */\n#define arena_{n}_slot(id) (&arena_{n}.slot[F20_ID_INDEX((id), ARENA_{n}_K)].v)\n",
            c = self.c(
                "生存がコンパイル時に証明された Id 用: マスク 1 回だけ（世代検査なし。どんな値でも表の外は指せない）",
                "for Ids proven live at compile time: one mask only (no generation check; no value can point outside the table)"
            ),
            n = n
        );
        let fail_drop = if nd { format!("    if (id == 0u) {{ {et} *p = ({et} *)v; {d} }}\n", et = et, d = drop) } else { String::new() };
        if has_mirror {
            o.push_str(&self.gen_mirror(ai, &st));
        }
        if ts {
            o.push_str(&self.gen_tsoa_fns(ai));
        }
        if has_cols {
            let keys: Vec<String> = self.arena_cols[ai].iter().filter(|c| matches!(c.kind, ColKind::Key { .. } | ColKind::FKey { .. })).map(|c| c.name.clone()).collect();
            let fresh = if keys.is_empty() {
                String::new()
            } else {
                format!(
                    "        if ((i & 63u) == 0u && arena_{n}.st.next_unused == i + 1u) {{ /* {c} */\n{fills}        }}\n",
                    n = n,
                    c = self.c("新しい 64 スロットの語を初めて使う: 鍵の列のその語を NONE で埋める（64 回の確保に 1 回）", "first use of a fresh 64-slot word: fill that word of every key column with NONE (once per 64 allocations)"),
                    fills = keys.iter().map(|kn| format!("            f20_col_key_fresh(arena_{}.col.{}, i);\n", n, kn)).collect::<String>()
                )
            };
            let _ = writeln!(
                o,
                "static inline FASCON_MAYBE_UNUSED {id} arena_{n}_alloc(const {et} *v) {{\n    const f20_id_t id = f20_arena_acquire(&arena_{n}.st, arena_{n}.gen, arena_{n}.link, arena_{n}.live, ARENA_{n}_CAP, ARENA_{n}_K);\n    if (id != 0u) {{\n        const uint32_t i = F20_ID_INDEX(id, ARENA_{n}_K);\n{put}    }}\n{fd}    return id; /* 0 = None ({full}) */\n}}\n",
                id = id,
                n = n,
                et = et,
                put = if ts {
                    format!("{fresh}        arena_{n}_put(i, v); /* {mc} */\n", fresh = fresh, n = n, mc = self.c("スロットに残る部分と完全列化の列（初期値は列へ）・写しの列", "the part in the slot and the True-SoA columns (initial values go to the columns), and the mirrored columns"))
                } else {
                    format!("        arena_{n}.slot[i].v = *v;\n{fresh}        arena_{n}_mirror(&arena_{n}.slot[i].v, i); /* {mc} */\n", fresh = fresh, n = n, mc = self.c("列の写し", "column mirrors"))
                },
                fd = fail_drop,
                full = self.c("満杯", "full")
            );
        } else {
            let _ = writeln!(
                o,
                "static inline FASCON_MAYBE_UNUSED {id} arena_{n}_alloc(const {et} *v) {{\n    const f20_id_t id = f20_arena_acquire(&arena_{n}.st, arena_{n}.gen, arena_{n}.link, arena_{n}.live, ARENA_{n}_CAP, ARENA_{n}_K);\n    if (id != 0u) arena_{n}.slot[F20_ID_INDEX(id, ARENA_{n}_K)].v = *v;\n{fd}    return id; /* 0 = None ({full}) */\n}}\n",
                id = id,
                n = n,
                et = et,
                fd = fail_drop,
                full = self.c("満杯", "full")
            );
        }
        let mut unmirror = if has_mirror { format!("    arena_{}_unmirror(F20_ID_INDEX(id, ARENA_{}_K)); /* {} */\n", n, n, self.c("列: 集計 0・ビット 0・鍵 NONE", "columns: aggregates 0, bits 0, keys NONE")) } else { String::new() };
        if ts {
            unmirror = format!("    arena_{n}_ts_zero(F20_ID_INDEX(id, ARENA_{n}_K)); /* {c} */\n{u}", n = n, c = self.c("完全列化の列も 0（死んだスロット）", "the True-SoA columns are 0 too (a dead slot)"), u = unmirror);
        }
        let _ = writeln!(
            o,
            "static inline FASCON_MAYBE_UNUSED bool arena_{n}_free({id} id) {{\n    {st} *p = arena_{n}_get(id);\n    if (p == NULL) return false;\n{d}    __builtin_memset(p, 0, sizeof *p); /* {z} */\n    f20_arena_release(&arena_{n}.st, arena_{n}.gen, arena_{n}.link, arena_{n}.live, F20_ID_INDEX(id, ARENA_{n}_K), ARENA_{n}_K); /* {c} */\n{um}    return true;\n}}\n",
            n = n,
            id = id,
            st = st,
            d = if nd { format!("    {} /* {} */\n", drop_slot, self.c("スロットが所有する own を解放", "drop the own regions the slot owns")) } else { String::new() },
            z = self.c("死んだスロットは 0（総和の特殊化が生存印を読まずに済む）", "dead slots are zero (lets the sum specialization skip the live marks)"),
            c = self.c("世代 +1 → 古い Id はすべて無効", "generation + 1 → every older Id becomes invalid"),
            um = unmirror
        );
        let _ = writeln!(
            o,
            "static inline FASCON_MAYBE_UNUSED bool arena_{n}_remove({id} id, {et} *out) {{\n    {st} *p = arena_{n}_get(id);\n    if (p == NULL) return false;\n    *out = {mv}; /* {c} */\n    __builtin_memset(p, 0, sizeof *p);\n    f20_arena_release(&arena_{n}.st, arena_{n}.gen, arena_{n}.link, arena_{n}.live, F20_ID_INDEX(id, ARENA_{n}_K), ARENA_{n}_K);\n{um}    return true;\n}}\n",
            n = n,
            id = id,
            et = et,
            st = st,
            mv = if ts { format!("arena_{}_load(F20_ID_INDEX(id, ARENA_{}_K))", n, n) } else { "*p".to_string() },
            c = self.c("所有権ごと取り出す（解放処理は呼ばない）", "move out with ownership (no drop)"),
            um = unmirror
        );
        o
    }

    pub(super) fn gen_mmio(&mut self, mi: usize) -> String {
        let m = self.s.t.mmios[mi].clone();
        let n = m.name.clone();
        let et = m.elem.c_name();
        let mut o = String::new();
        let shape = m.dims.iter().rev().fold(m.elem.name().to_string(), |acc, d| format!("[{}; {}]", acc, d));
        let kind = if m.framebuffer {
            self.c("通常メモリ（フレームバッファ: 書き込みの結合・ベクトル化を許す）", "normal memory (framebuffer: write combining and vectorization allowed)")
        } else {
            self.c("デバイスメモリ（volatile + I/O バリア）", "device memory (volatile + I/O barriers)")
        };
        let _ = writeln!(
            o,
            "/* ───── mmio {n}: {shape} at {addr:#x} — {kind}, {size} bytes ───── */\n#if defined(FASCON2_HOSTED_MMIO)\n#define MMIO_{N}_BASE (fascon2_host_mmio_base[{mi}]) /* {hosted} */\n#else\n#define MMIO_{N}_BASE {va}\n#endif",
            n = n,
            shape = shape,
            addr = m.addr,
            va = if self.o.profile == crate::target::Profile::GenericOs { format!("F20_MMIO_VA({:#x}u) /* {} */", m.addr, self.c("generic-os: 高位の仮想番地の写し（仮想 0〜2 MiB は守りページ）", "generic-os: the high virtual mirror (virtual 0-2 MiB is a guard region)")) } else { format!("((uintptr_t){:#x}u)", m.addr) },
            kind = kind,
            size = m.size_bytes(),
            N = n.to_uppercase(),
            mi = mi,
            hosted = self.c("PC 実行用: プラットフォーム層が確保した番地", "PC run: address chosen by the platform layer")
        );
        let total = m.total_elems();
        if m.framebuffer {
            if m.dims.len() == 2 {
                let (h, w) = (m.dims[0], m.dims[1]);
                let _ = writeln!(o, "#define MMIO_{N}_W {w}u\n#define MMIO_{N}_H {h}u", N = n.to_uppercase(), w = w, h = h);
                let _ = writeln!(o, "static inline FASCON_MAYBE_UNUSED {et} *mmio_{n}_ptr(uintptr_t y, uintptr_t x) {{ return ({et} *)MMIO_{N}_BASE + y * {w}u + x; }}", et = et, n = n, N = n.to_uppercase(), w = w);
            } else {
                let _ = writeln!(o, "static inline FASCON_MAYBE_UNUSED {et} *mmio_{n}_ptr(uintptr_t i) {{ return ({et} *)MMIO_{N}_BASE + i; }}", et = et, n = n, N = n.to_uppercase());
            }
        } else {
            let eb = m.elem_bytes();
            let bits = m.elem.bits(64);
            if m.dims.len() == 2 {
                let w = m.dims[1];
                let _ = writeln!(o, "static inline FASCON_MAYBE_UNUSED uintptr_t mmio_{n}_addr(uintptr_t y, uintptr_t x) {{ return MMIO_{N}_BASE + (y * {w}u + x) * {eb}u; }}", n = n, N = n.to_uppercase(), w = w, eb = eb);
            } else {
                let _ = writeln!(o, "static inline FASCON_MAYBE_UNUSED uintptr_t mmio_{n}_addr(uintptr_t i) {{ return MMIO_{N}_BASE + i * {eb}u; }}", n = n, N = n.to_uppercase(), eb = eb);
            }
            let _ = writeln!(o, "/* {} */", self.c(&format!("読み書きは fascon_mmio_read{b} / write{b}（Linux の readl / writel と同じ順序保証）", b = bits), &format!("accesses go through fascon_mmio_read{b} / write{b} (same ordering as Linux readl / writel)", b = bits)));
        }
        let _ = writeln!(o, "#define MMIO_{N}_LEN {t}u\n", N = n.to_uppercase(), t = total);
        o
    }

    // ───────────── バンプアリーナ / bump arenas ─────────────

    /// バンプアリーナ: 静的な表（.bss）+ 先頭 top。確保は top を 1 進めるだけ、解放は呼び出しリージョンの出口で top を印へ
    /// 戻す 1 回の格納。Id は 64 ビット [世代 64-K | 添字 K]: スロットを確保するたびにそのスロットの世代を +1 し、
    /// 検査は「添字 < top かつ 世代が一致」。巻き戻した後の古い Id は top の外か世代違いなので、他人のデータには届かない
    /// a bump arena: a static table (.bss) + a top. Allocation advances top by one; release is one store that resets top to
    /// the call region's mark at its exit. Ids are 64 bits [generation 64-K | index K]: allocating a slot bumps that slot's
    /// generation, and the check is "index < top and the generation matches"; after a rewind an old Id is beyond top or of
    /// another generation, so it never reaches someone else's data
    pub(super) fn gen_bump(&mut self, ai: usize) -> String {
        let a = self.s.t.arenas[ai].clone();
        let n = a.name.clone();
        let cap = a.cap;
        let k = arena_k(cap);
        let et = self.cty(&a.elem);
        let id = self.id_name(ai);
        let mut o = String::new();
        let _ = writeln!(
            o,
            "/* ───── bump_arena {n}: {t}[{cap}] — {d} ───── */",
            n = n,
            t = self.s.t.display(&a.elem),
            cap = cap,
            d = self.c("呼び出しリージョンごとの O(1) 一括解放（静的・.bss）", "O(1) bulk release per call region (static, .bss)")
        );
        let _ = writeln!(
            o,
            "/* {} */",
            self.c(
                &format!("K = {k}: Id = 64 ビット [世代 {g} ビット | 添字 {k} ビット]。確保 = top を 1 進める（満杯なら None）。解放 = 呼び出しリージョンの出口で `top = 印` の 1 回の格納。\n * スロットを確保するたびに世代 +1（1 スロット 2^{g} - 1 回まで。使い切ったら確保は None = 一周しない）", k = k, g = 64 - k),
                &format!("K = {k}: Id = 64 bits [generation {g} bits | index {k} bits]. alloc = advance top by one (None when full). release = one store `top = mark` at the exit of the call region.\n * every allocation of a slot bumps its generation (up to 2^{g} - 1 per slot; after that alloc returns None, generations never wrap)", k = k, g = 64 - k)
            )
        );
        let _ = writeln!(o, "#define ARENA_{n}_K {k}u\n#define ARENA_{n}_CAP {cap}u", n = n, k = k, cap = cap);
        let _ = writeln!(o, "typedef struct F20_ALIGN16 {{\n    {decl};\n}} f20_slot_{n}_t;", decl = self.cdecl(&a.elem, "v"), n = n);
        let _ = writeln!(
            o,
            "F20_DEFINE_BUMP({n}, ARENA_{n}_K); /* {c} */\nstatic f20_arena_t({n}) arena_{n} F20_ARENA_STORAGE(f20_arena_t({n}));\n_Static_assert(ARENA_{n}_CAP <= F20_SLOTS(ARENA_{n}_K), \"bump_arena {n}: the capacity must fit in 2^K slots\");\n",
            n = n,
            c = self.c("管理情報（top・最大の深さ、128 B を占有）| gen[2^K]（64 ビット）| slot[2^K + 1]（番兵込み）", "bookkeeping (top, peak; a 128 B block of its own) | gen[2^K] (64-bit) | slot[2^K + 1] (with the sentinel)")
        );
        let _ = writeln!(
            o,
            "/* {c} */\nstatic inline FASCON_MAYBE_UNUSED {et} *arena_{n}_get({id} id) {{\n    const uint32_t i = F20_BID_INDEX(id, ARENA_{n}_K);\n    const uint64_t g = F20_BID_GEN(id, ARENA_{n}_K);\n    if (FASCON_LIKELY(i < arena_{n}.st.top && arena_{n}.gen[i] == g && g != 0u)) return &arena_{n}.slot[i].v;\n    return NULL;\n}}\n",
            c = self.c("ルックアップ（古い Id = 巻き戻された・別の世代 → NULL = None の腕）", "lookup (a stale Id = rewound or of another generation → NULL = the None arm)"),
            et = et,
            n = n,
            id = id
        );
        let _ = writeln!(
            o,
            "/* {c} */\nstatic inline FASCON_MAYBE_UNUSED const {et} *arena_{n}_at_r({id} id, uint32_t *F20_RESTRICT flt) {{\n    const uint32_t i = F20_BID_INDEX(id, ARENA_{n}_K);\n    const uint64_t g = F20_BID_GEN(id, ARENA_{n}_K);\n    *flt |= (uint32_t)(i >= arena_{n}.st.top) | (uint32_t)(arena_{n}.gen[i] != g) | (uint32_t)(g == 0u); /* F20_FAULT_STALE */\n    return &arena_{n}.slot[i].v;\n}}\n",
            c = self.c("生存を証明できない読み出し: 比較はラッチへ流すだけ（分岐なし）", "an unproven read: the compares only feed the latch (no branch)"),
            et = et,
            n = n,
            id = id
        );
        let _ = writeln!(
            o,
            "/* {c} */\nstatic inline FASCON_MAYBE_UNUSED {et} *arena_{n}_at({id} id, uint32_t *F20_RESTRICT flt) {{\n    const uint32_t i = F20_BID_INDEX(id, ARENA_{n}_K);\n    const uint64_t g = F20_BID_GEN(id, ARENA_{n}_K);\n    const uint32_t bad = (uint32_t)(i >= arena_{n}.st.top) | (uint32_t)(arena_{n}.gen[i] != g) | (uint32_t)(g == 0u);\n    *flt |= bad; /* F20_FAULT_STALE */\n    return &arena_{n}.slot[(i & (bad - 1u)) | (F20_SENTINEL(ARENA_{n}_K) & (0u - bad))].v;\n}}\n",
            c = self.c("生存を証明できない書き込み: 古い Id は番兵スロットへ逸らしてラッチ（分岐なし）", "an unproven write: a stale Id is diverted to the sentinel slot and latched (no branch)"),
            et = et,
            n = n,
            id = id
        );
        let _ = writeln!(
            o,
            "/* {c} */\n#define arena_{n}_slot(id) (&arena_{n}.slot[F20_BID_INDEX((id), ARENA_{n}_K)].v)\n",
            c = self.c("生存が証明された Id（この呼び出しリージョンで確保したもの）: マスクだけ", "an Id proven live (allocated in this call region): a mask only"),
            n = n
        );
        let _ = writeln!(
            o,
            "/* {c} */\nstatic inline FASCON_MAYBE_UNUSED {id} arena_{n}_alloc(const {et} *v) {{\n    const uint32_t i = arena_{n}.st.top;\n    if (FASCON_UNLIKELY(i >= ARENA_{n}_CAP)) return 0u; /* {full} */\n    const uint64_t g = arena_{n}.gen[i] + 1u;\n    if (FASCON_UNLIKELY(g > F20_BGEN_MAX(ARENA_{n}_K))) return 0u; /* {ret} */\n    arena_{n}.gen[i] = g;\n    arena_{n}.st.top = i + 1u;\n    arena_{n}.st.peak = arena_{n}.st.peak > i + 1u ? arena_{n}.st.peak : i + 1u;\n    arena_{n}.st.allocs++;\n    arena_{n}.slot[i].v = *v;\n    return F20_BID_MAKE(g, i, ARENA_{n}_K);\n}}\n",
            c = self.c("確保: top を 1 進めるだけ（比較 1 回 + 格納）。解放は呼び出しリージョンの出口でまとめて", "alloc: just advance top (one compare + stores); release happens all at once at the call region's exit"),
            id = id,
            n = n,
            et = et,
            full = self.c("満杯 = None", "full = None"),
            ret = self.c("このスロットの世代を使い切った = None（世代は一周しない）", "this slot's generations are used up = None (generations never wrap)")
        );
        o
    }

    // ───────────── I/O ポート / I/O ports ─────────────

    /// ポートの読み書きの関数。x86_64 は in / out 命令そのもの、AArch64 はコンパイラが決めた MMIO（PL011 など）、PC 実行は
    /// プラットフォーム層（COM1 の出力は標準出力へ）。`--target` を付けると、そのターゲットの形だけを出す
    /// read / write functions of a port: x86_64 uses the in / out instructions themselves, AArch64 the MMIO the compiler picked
    /// (PL011 ...), PC runs the platform layer (COM1 output goes to stdout). With `--target` only that target's form is emitted
    pub(super) fn gen_port(&mut self, pi: usize) -> String {
        use crate::target::{aarch64_map, describe, A64Map, Target};
        let p = self.s.t.ports[pi].clone();
        let n = p.name.clone();
        let bits = p.elem.bits(64);
        let wb = p.width_bytes();
        let ct = p.elem.c_name();
        let shape = match p.len {
            Some(l) => format!("[{}; {}]", p.elem.name(), l),
            None => p.elem.name().to_string(),
        };
        let (sfx, reg) = match bits {
            8 => ("b", "al"),
            16 => ("w", "ax"),
            _ => ("l", "eax"),
        };
        let mut o = String::new();
        let _ = writeln!(
            o,
            "/* ───── port_io {n}: {shape} at_port {port:#x} — {d} ───── */",
            n = n,
            shape = shape,
            port = p.port,
            d = self.c("x86 の I/O ポート空間（in / out 命令）。AArch64 ではコンパイラが MMIO に写す", "the x86 I/O port space (in / out instructions); remapped to MMIO by the compiler on AArch64")
        );
        let count = p.len.unwrap_or(1);
        // AArch64 での写し方（レジスタごと） / the AArch64 mapping (per register)
        let maps: Vec<A64Map> = (0..count).map(|i| aarch64_map(p.port + i * wb, bits, p.port, p.mmio_map)).collect();
        let base_mmio = match maps[0] {
            A64Map::Mmio { addr, .. } => Some(addr),
            _ => None,
        };
        let uniform_mmio = base_mmio.map_or(false, |a0| maps.iter().enumerate().all(|(i, m)| *m == A64Map::Mmio { addr: a0 + i as u64 * wb, bits }));
        let (want_x86, want_a64) = match self.o.target {
            Target::Portable => (true, true),
            Target::X86_64 => (true, false),
            Target::Aarch64 => (false, true),
        };
        let addr = format!("{:#x}u + (uint32_t)i * {}u", p.port, wb);
        let err = format!("#else\n#error \"port_io {}: this target has no I/O port mapping (build with --target x86_64 or aarch64)\"\n#endif", n);
        // 読み出し / reads
        let _ = writeln!(o, "static inline FASCON_MAYBE_UNUSED {ct} pio_{n}_in(uintptr_t i) {{", ct = ct, n = n);
        let _ = writeln!(
            o,
            "#if defined(FASCON2_HOSTED_MMIO)\n    return ({ct})fascon2_host_pio_in({addr}, {bits}u); /* {c} */",
            ct = ct,
            addr = addr,
            bits = bits,
            c = self.c("PC 実行: プラットフォーム層が真似る", "PC run: emulated by the platform layer")
        );
        if want_x86 {
            let _ = writeln!(o, "#elif defined(__x86_64__) || defined(__i386__)\n    return fascon_in{sfx}((uint16_t)({addr})); /* in {reg}, dx */", sfx = sfx, addr = addr, reg = reg);
        }
        if want_a64 {
            let _ = writeln!(o, "#elif defined(__aarch64__)");
            if uniform_mmio {
                let a0 = base_mmio.unwrap_or(0);
                let _ = writeln!(o, "    return fascon_mmio_read{bits}({a0:#x}u + (uintptr_t)i * {wb}u); /* {d} */", bits = bits, a0 = a0, wb = wb, d = describe(&maps[0]));
            } else {
                let _ = writeln!(o, "    switch (i) {{");
                for (i, m) in maps.iter().enumerate() {
                    let v = match m {
                        A64Map::Mmio { addr, bits: b } => format!("({})fascon_mmio_read{}({:#x}u)", ct, b, addr),
                        A64Map::Com1(off) => format!("({})f20_com1_in({}u)", ct, off),
                        A64Map::Const(v) => format!("({}){:#x}u", ct, v),
                        A64Map::DebugExit => format!("({})0u", ct),
                    };
                    let _ = writeln!(o, "    case {}u: return {}; /* {} */", i, v, describe(m));
                }
                let _ = writeln!(o, "    default: return ({})0u;\n    }}", ct);
            }
        }
        let _ = writeln!(o, "{}\n}}", err);
        // 書き込み / writes
        let _ = writeln!(o, "static inline FASCON_MAYBE_UNUSED void pio_{n}_out(uintptr_t i, {ct} v) {{", n = n, ct = ct);
        let _ = writeln!(o, "#if defined(FASCON2_HOSTED_MMIO)\n    fascon2_host_pio_out({addr}, {bits}u, (uint32_t)v);", addr = addr, bits = bits);
        if want_x86 {
            let _ = writeln!(o, "#elif defined(__x86_64__) || defined(__i386__)\n    fascon_out{sfx}((uint16_t)({addr}), v); /* out dx, {reg} */", sfx = sfx, addr = addr, reg = reg);
        }
        if want_a64 {
            let _ = writeln!(o, "#elif defined(__aarch64__)");
            if uniform_mmio {
                let a0 = base_mmio.unwrap_or(0);
                let _ = writeln!(o, "    fascon_mmio_write{bits}({a0:#x}u + (uintptr_t)i * {wb}u, v); /* {d} */", bits = bits, a0 = a0, wb = wb, d = describe(&maps[0]));
            } else {
                let _ = writeln!(o, "    switch (i) {{");
                for (i, m) in maps.iter().enumerate() {
                    let w = match m {
                        A64Map::Mmio { addr, bits: b } => format!("fascon_mmio_write{}({:#x}u, (uint{}_t)v)", b, addr, b),
                        A64Map::Com1(off) => format!("f20_com1_out({}u, (uint32_t)v)", off),
                        A64Map::Const(_) => "(void)v".to_string(),
                        A64Map::DebugExit => "fascon_plat_exit((int)(((uint32_t)v << 1) | 1u))".to_string(),
                    };
                    let _ = writeln!(o, "    case {}u: {}; break; /* {} */", i, w, describe(m));
                }
                let _ = writeln!(o, "    default: (void)v; break;\n    }}");
            }
        }
        let _ = writeln!(o, "{}\n}}\n", err);
        o
    }

    // ───────────── static の定数初期化子 / constant initializers of statics ─────────────

    /// ユーザー側のシステムコール: 引数をレジスタに並べて svc / a system call on the user side: arguments into registers, then svc
    /// コアごとの実体とロックを使う C を出すか: spawn_on を使い、既定の起動（AArch64 の -kernel・PC）のとき。仮想 BIOS の
    /// ターゲットは 1 コアなので、1 コアの C のまま（spawn_on は実行時に止まる）
    /// whether the C uses per-core instances and locks: the program uses spawn_on and the boot path is the default one
    /// (AArch64 -kernel, or the PC). The virtual-BIOS targets run one core, so their C stays single-core (spawn_on stops
    /// at run time)
    /// マルチコアの C を出すか: spawn_on を使い、コアを起こせるターゲット（アーキテクチャを決めない C と、INIT-SIPI-SIPI で
    /// コアを起こす x86_64 の仮想 BIOS）。AArch64 の仮想 BIOS（-bios）には PSCI が無いので 1 コアのまま
    /// whether multi-core C is emitted: spawn_on is used and the target can start cores (architecture-neutral C, and the
    /// x86_64 virtual BIOS, which starts them with INIT-SIPI-SIPI); the AArch64 virtual BIOS (-bios) has no PSCI and stays
    /// single-core
    pub(super) fn smp_on(&self) -> bool {
        self.s.smp && self.o.target != crate::target::Target::Aarch64
    }

    pub(super) fn gen_svc_stub(&mut self, fi: usize, fd: &FnDef) -> String {
        let f = self.s.t.fns[fi].clone();
        let sig = self.fn_sig(fi);
        let mut regs: Vec<String> = Vec::new();
        for p in &f.params {
            let n = sanitize(&p.name);
            match &p.ty {
                Ty::Ref(_, inner) if matches!(**inner, Ty::Slice(_)) => {
                    regs.push(format!("(uint64_t)(uintptr_t){}->p", n));
                    regs.push(format!("(uint64_t){}->n", n));
                }
                Ty::Ref(..) => regs.push(format!("(uint64_t)(uintptr_t){}", n)),
                _ => regs.push(format!("(uint64_t){}", n)),
            }
        }
        regs.truncate(8);
        while regs.len() < 8 {
            regs.push("0u".to_string());
        }
        format!(
            "/* {} {}: syscall {} at {} — {} */\nstatic {} {{\n    return fascon_user_svc({}u, {});\n}}\n\n",
            self.c("line", "line"),
            self.line_of(fd.span),
            fd.name,
            f.syscall.unwrap_or(0),
            self.c("番号を x8、引数を x0〜x7 に入れて svc。戻り値は x0", "the number in x8, arguments in x0 to x7, then svc; the result comes back in x0"),
            sig,
            f.syscall.unwrap_or(0),
            regs.join(", ")
        )
    }

    /// EL0 との境界: システムコールの入口（引数の検証）と表、ユーザー側の出力・終了のフック
    /// the EL0 boundary: system call entries (argument validation) and their table; console and exit hooks on the user side
    pub(super) fn gen_boundary(&mut self, out: &mut String) {
        let fns = self.s.t.fns.clone();
        if self.s.user_mode {
            // print 系は ABI の `write(fd: u32, buf: &[u8])` の fd 1 へ、main の終わりは `exit(code)` へ流す
            // printing goes to fd 1 of the `write(fd: u32, buf: &[u8])` of the ABI, the end of main to `exit(code)`
            for (fi, f) in fns.iter().enumerate() {
                if !f.stub {
                    continue;
                }
                let nr = f.syscall.unwrap_or(0);
                let _ = fi;
                if f.name == "write" && f.params.len() == 2 && matches!(f.params[0].ty, Ty::Int(_)) && matches!(&f.params[1].ty, Ty::Ref(_, i) if matches!(**i, Ty::Slice(_))) {
                    let _ = writeln!(out, "/* {} */\nvoid fascon_user_console_write(const char *s, size_t n) {{\n    (void)fascon_user_svc({}u, 1u, (uint64_t)(uintptr_t)s, (uint64_t)n, 0u, 0u, 0u, 0u, 0u);\n}}", self.c("print 系の出力先: ABI の write の fd 1", "where printing goes: fd 1 of the write of the ABI"), nr);
                }
                if f.name == "exit" && f.params.len() == 1 && matches!(f.params[0].ty, Ty::Int(_)) {
                    let _ = writeln!(out, "/* {} */\nvoid fascon_user_exit(int code) {{\n    (void)fascon_user_svc({}u, (uint64_t)(int64_t)code, 0u, 0u, 0u, 0u, 0u, 0u, 0u);\n}}", self.c("main が戻ったとき・パニックのとき: ABI の exit", "when main returns or panics: the exit of the ABI"), nr);
                }
            }
            return;
        }
        // `#[trap] fn 名前(pid: Id<表>, addr: u64, is_write: bool)`: 例外の (ESR, FAR, PC) から引数を作る入口。
        // pid はいま走っているタスクの Id を表で validate したもの、is_write は ESR の WnR（データアボートのとき）
        // the entry that builds the arguments from the exception's (ESR, FAR, PC): pid is the running task's Id validated
        // against the table, is_write the WnR bit of the ESR (for data aborts)
        for (fi, f) in fns.iter().enumerate() {
            if !f.trap || !f.trap_v2 {
                continue;
            }
            let Some(Ty::Id(a)) = f.params.first().map(|p| p.ty.clone()) else { continue };
            let idt = self.id_name(a);
            let v = self.validate_c(a, "(f20_id_t)fascon_plat_task_current()");
            let cname = self.fn_c_names[&fi].clone();
            let _ = writeln!(
                out,
                "/* {} */\nstatic void fsc_trapent_{}(uint64_t esr, uint64_t far, uint64_t pc) {{\n    (void)pc;\n    const {} pid = ({}){};\n    const bool is_write = ((esr >> 26) == 0x24u) && ((esr >> 6) & 1u);\n    {}(pid, far, is_write);\n}}",
                self.c("#[trap] の入口: (ESR, FAR, PC) → (pid, addr, is_write)。トラップ専用のラッチは本体の _flt", "#[trap] entry: (ESR, FAR, PC) → (pid, addr, is_write); the trap's own latch is the body's _flt"),
                f.name,
                idt,
                idt,
                v,
                cname
            );
        }
        let mut rows = Vec::new();
        for (fi, f) in fns.iter().enumerate() {
            let Some(nr) = f.syscall else { continue };
            if f.stub {
                continue;
            }
            let cname = self.fn_c_names[&fi].clone();
            let mut body = String::new();
            let mut args: Vec<String> = Vec::new();
            let mut ranges: Vec<(String, String, bool)> = Vec::new(); // (番地, 長さ, &mut か)
            // マルチコア: ユーザーの窓は入口で 1 回だけカーネルの影の写しへ写す（ほかのコアの同じプロセスのスレッドが
            // 並行に書き換えても、本体は 2 回読みをしない = TOCTOU なし）。&mut の窓は本体の後で書き戻す
            // multi-core: user windows are copied once at the entry into kernel shadow buffers (even if a thread of the same
            // process rewrites them concurrently on another core, the body never reads twice = no TOCTOU); &mut windows are
            // written back after the body
            let smp = self.smp_on();
            let mut shadows: Vec<(usize, String, String, bool)> = Vec::new(); // (pi, 番地, 長さ, &mut か)
            let mut r = 0usize;
            for (pi, p) in f.params.iter().enumerate() {
                let ct = self.cty(&p.ty);
                match &p.ty {
                    Ty::Ref(m, inner) if smp && matches!(**inner, Ty::Slice(_)) => {
                        let _ = writeln!(
                            body,
                            "    if (!fascon_plat_user_window(x[{a}], x[{l}], &_chk)) return -14; /* EFAULT */\n    if (x[{l}] > FASCON2_SYSCALL_SHADOW_MAX) return -7; /* E2BIG */\n    w{pi}.n = x[{l}];\n    w{pi}.p = (uint8_t *)fascon_frame_alloc((size_t)x[{l}], \"syscall {fname}\");\n    if (fascon_plat_copy_from_user(w{pi}.p, x[{a}], x[{l}]) != 0u) return -14; /* {c} */",
                            pi = pi,
                            a = r,
                            l = r + 1,
                            fname = f.name,
                            c = self.c("EFAULT: 範囲外・写せない（1 回だけ写す。ここから先は影の写しだけを読む）", "EFAULT: out of range or not copyable (copied exactly once; only the shadow is read from here on)")
                        );
                        ranges.push((format!("x[{}]", r), format!("x[{}]", r + 1), *m));
                        shadows.push((pi, format!("x[{}]", r), format!("x[{}]", r + 1), *m));
                        args.push(format!("&w{}", pi));
                        r += 2;
                    }
                    Ty::Ref(m, inner) if smp => {
                        let st = self.cty(inner);
                        let _ = writeln!(
                            body,
                            "    if (!fascon_plat_user_window(x[{a}], sizeof({st}), &_chk)) return -14; /* EFAULT */\n    w{pi}.n = sizeof({st});\n    w{pi}.p = (uint8_t *)fascon_frame_alloc(sizeof({st}), \"syscall {fname}\");\n    if (fascon_plat_copy_from_user(w{pi}.p, x[{a}], sizeof({st})) != 0u) return -14; /* EFAULT */",
                            pi = pi,
                            a = r,
                            st = st,
                            fname = f.name
                        );
                        ranges.push((format!("x[{}]", r), format!("sizeof({})", st), *m));
                        shadows.push((pi, format!("x[{}]", r), format!("sizeof({})", st), *m));
                        args.push(format!("({})(void *)w{}.p", ct, pi));
                        r += 1;
                    }
                    Ty::Ref(m, inner) if matches!(**inner, Ty::Slice(_)) => {
                        let _ = writeln!(body, "    f20_slice_t w{pi};\n    if (!fascon_plat_user_window(x[{a}], x[{l}], &w{pi})) return -14; /* EFAULT */", pi = pi, a = r, l = r + 1);
                        ranges.push((format!("x[{}]", r), format!("x[{}]", r + 1), *m));
                        args.push(format!("&w{}", pi));
                        r += 2;
                    }
                    Ty::Ref(m, inner) => {
                        let st = self.cty(inner);
                        let _ = writeln!(body, "    f20_slice_t w{pi};\n    if (!fascon_plat_user_window(x[{a}], sizeof({st}), &w{pi})) return -14; /* EFAULT */", pi = pi, a = r, st = st);
                        ranges.push((format!("x[{}]", r), format!("sizeof({})", st), *m));
                        args.push(format!("({})(void *)w{}.p", ct, pi));
                        r += 1;
                    }
                    // 属性の形 `#[syscall(N)]`: レジスタの値を型ごとに検証してから渡す（外れたら本体を呼ばずに -EINVAL / -EBADF / -EFAULT）
                    // the attribute form: register values are validated per type before the call (else -EINVAL / -EBADF / -EFAULT
                    // without entering the body)
                    Ty::Bool if f.syscall_v2 => {
                        let _ = writeln!(body, "    if (x[{r}] > 1u) return -22; /* {c} */", r = r, c = self.c("bool は 0 か 1", "a bool is 0 or 1"));
                        args.push(format!("(x[{}] != 0u)", r));
                        r += 1;
                    }
                    Ty::Id(a) if f.syscall_v2 => {
                        let v = self.validate_c(*a, &format!("x[{}]", r));
                        let _ = writeln!(body, "    const {idt} id{pi} = ({idt}){v};
    if (id{pi} == 0u) return -9; /* {c} */", idt = ct, pi = pi, v = v, c = self.c("偽造・古い Id → EBADF", "a forged or stale Id → EBADF"));
                        args.push(format!("id{}", pi));
                        r += 1;
                    }
                    Ty::User(inner) if f.syscall_v2 => {
                        if matches!(**inner, Ty::Str) {
                            let _ = writeln!(body, "    if (!fascon_user_range_ok(x[{a}], x[{l}])) return -14; /* {c} */", a = r, l = r + 1, c = self.c("ユーザー空間の範囲の外 → EFAULT（中身はまだ読まない）", "outside user space → EFAULT (the contents are not read yet)"));
                            args.push(format!("(f20_ustr_t){{ x[{}], x[{}] }}", r, r + 1));
                            r += 2;
                        } else {
                            let n = match &**inner {
                                Ty::Array(_, n) => *n,
                                _ => 0,
                            };
                            let _ = writeln!(body, "    if (!fascon_user_range_ok(x[{a}], {n}u)) return -14; /* {c} */", a = r, n = n, c = self.c("ユーザー空間の範囲の外 → EFAULT（中身はまだ読まない）", "outside user space → EFAULT (the contents are not read yet)"));
                            args.push(format!("x[{}]", r));
                            r += 1;
                        }
                    }
                    Ty::Int(it) if f.syscall_v2 && it.bits(64) < 64 => {
                        let (lo, hi) = it.min_max(64);
                        if it.signed() {
                            let _ = writeln!(body, "    if ((int64_t)x[{r}] < INT64_C({lo}) || (int64_t)x[{r}] > INT64_C({hi})) return -22; /* {c} */", r = r, lo = lo, hi = hi, c = self.c(&format!("{} の範囲の外 → EINVAL", it.name()), &format!("outside the range of {} → EINVAL", it.name())));
                        } else {
                            let _ = writeln!(body, "    if (x[{r}] > UINT64_C({hi})) return -22; /* {c} */", r = r, hi = hi, c = self.c(&format!("{} の範囲の外 → EINVAL", it.name()), &format!("outside the range of {} → EINVAL", it.name())));
                        }
                        args.push(format!("({})x[{}]", ct, r));
                        r += 1;
                    }
                    _ => {
                        args.push(format!("({})x[{}]", ct, r));
                        r += 1;
                    }
                }
            }
            let mut overlaps = String::new();
            for i in 0..ranges.len() {
                for j in (i + 1)..ranges.len() {
                    if ranges[i].2 || ranges[j].2 {
                        let _ = writeln!(overlaps, "    if (f20_user_overlap({}, {}, {}, {})) return -14; /* {} */", ranges[i].0, ranges[i].1, ranges[j].0, ranges[j].1, self.c("&mut の窓がほかの窓と重なる", "a &mut window overlaps another window"));
                    }
                }
            }
            if smp {
                // 重なりの検査は番地だけ（中身を読む前）に行う / the overlap check looks at addresses only (before any read)
                body = format!("{}{}", overlaps, body);
            } else {
                body.push_str(&overlaps);
            }
            // 戻り値: Result<T, FaultError> は Ok(v) → v、Err(e) → -e（errno）。今までの形は i64 そのまま
            // the result: Result<T, FaultError> gives v for Ok(v) and -e (errno) for Err(e); the older form returns its i64
            let call = format!("{}({})", cname, args.join(", "));
            let ret = match &f.ret {
                Ty::Result(t, _) => {
                    let rt = self.cty(&f.ret.clone());
                    let ok = if matches!(**t, Ty::Unit) { "0".to_string() } else { "(int64_t)_r.value".to_string() };
                    format!("const {} _r = {};\n    return _r.is_some ? {} : -_r.err;", rt, call, ok)
                }
                _ => format!("return {};", call),
            };
            if smp {
                // 影の写しはこのタスクのフレームリージョンに置き、どの出口でも返す（早い return は goto で後始末へ）
                // shadow buffers live in the frame region of this task and are released on every exit (early returns jump to the cleanup)
                let mut decl = String::from("    uint8_t *const _sm = fascon_frame_mark();\n    int64_t _rc = 0;\n");
                if !shadows.is_empty() {
                    // 範囲の検査だけに使う（番地の形を見るだけで、中身は読まない） / used only for the range check (looks at
                    // the address, reads nothing)
                    decl.push_str("    f20_slice_t _chk;\n");
                }
                for (pi, _, _, _) in &shadows {
                    let _ = writeln!(decl, "    f20_slice_t w{} = {{NULL, 0u}};", pi);
                }
                let mut fixed = String::new();
                for line in body.lines() {
                    let l = match line.find("return ") {
                        Some(k) => {
                            let rest = &line[k + 7..];
                            let end = rest.find(';').unwrap_or(rest.len());
                            format!("{}{{ _rc = {}; goto fsc_out; }}{}", &line[..k], &rest[..end], &rest[end + 1..])
                        }
                        None => line.to_string(),
                    };
                    fixed.push_str(&l);
                    fixed.push('\n');
                }
                let call_rc = match &f.ret {
                    Ty::Result(t, _) => {
                        let rt = self.cty(&f.ret.clone());
                        let ok = if matches!(**t, Ty::Unit) { "0".to_string() } else { "(int64_t)_r.value".to_string() };
                        format!("    {{\n        const {} _r = {};\n        _rc = _r.is_some ? {} : -_r.err;\n    }}\n", rt, call, ok)
                    }
                    _ => format!("    _rc = {};\n", call),
                };
                let mut back = String::new();
                for (pi, a, l, m) in &shadows {
                    if *m {
                        let _ = writeln!(back, "    if (fascon_plat_copy_to_user({}, w{}.p, {}) != 0u) _rc = -14; /* {} */", a, pi, l, self.c("&mut の窓を書き戻す（1 回だけ）", "write the &mut window back (once)"));
                    }
                }
                let mut free = String::new();
                for (pi, _, _, _) in shadows.iter().rev() {
                    let _ = writeln!(free, "    fascon_own_free(w{}.p);", pi);
                }
                let label = if fixed.contains("goto fsc_out;") { "fsc_out:\n" } else { "" };
                let _ = writeln!(
                    out,
                    "/* {}: syscall {} at {} */\nstatic int64_t fsc_sysent_{}(const uint64_t *x) {{\n    (void)x;\n{}{}{}{}{}{}    fascon_frame_release(_sm);\n    return _rc;\n}}",
                    self.c("システムコールの入口（レジスタ x0〜x7 → 検証済みの引数。窓は影の写し）", "system call entry (registers x0 to x7 → validated arguments; windows are shadow copies)"),
                    f.name,
                    nr,
                    f.name,
                    decl,
                    fixed,
                    call_rc,
                    back,
                    label,
                    free
                );
                rows.push(format!("    [{}] = fsc_sysent_{},", nr, f.name));
                continue;
            }
            let _ = writeln!(
                out,
                "/* {}: syscall {} at {} */\nstatic int64_t fsc_sysent_{}(const uint64_t *x) {{\n    (void)x;\n{}    {}\n}}",
                self.c("システムコールの入口（レジスタ x0〜x7 → 検証済みの引数）", "system call entry (registers x0 to x7 → validated arguments)"),
                f.name,
                nr,
                f.name,
                body,
                ret
            );
            rows.push(format!("    [{}] = fsc_sysent_{},", nr, f.name));
        }
        if !rows.is_empty() {
            let _ = writeln!(
                out,
                "/* ───── {} ───── */\nconst FasconSyscallFn fascon2_syscall_table[256] = {{\n{}\n}};",
                self.c("システムコール表（番号 → 入口。空きは -38）", "system call table (number → entry; empty slots give -38)"),
                rows.join("\n")
            );
        }
    }

    /// I/O ポートの読み出し（`let c = com1;` → x86_64: `in al, dx`）。外への作用なのでラッチはここでコミットする
    /// a read of an I/O port (`let c = com1;` → x86_64: `in al, dx`); an external effect, so the latch commits here
    pub(super) fn port_read(&mut self, e: &Expr, p: usize, idx: Option<&Expr>) -> String {
        let info = self.s.t.ports[p].clone();
        let before = self.at_count;
        let i = match idx {
            Some(x) => {
                let len = info.len.unwrap_or(1);
                let v = self.index_c(e.id, x, len);
                self.effect_arg(before, &Ty::Int(IntTy::Usize), v)
            }
            None => "0u".to_string(),
        };
        let site = self.site(e.span);
        self.commit(&site);
        self.report.port_accesses += 1;
        format!("pio_{}_in({})", info.name, strip_parens(&i))
    }

    pub(super) fn arena_ptr(&mut self, e: &Expr, a: usize, idx: &Expr) -> String {
        let read = std::mem::replace(&mut self.read_ctx, false);
        let id = self.val(idx);
        let n = self.s.t.arenas[a].name.clone();
        let ts_ix = match &idx.kind {
            ExprKind::Path(_) if self.tsoa.get(a).map_or(false, |x| !x.is_empty()) => match self.s.res.get(&idx.id) {
                Some(Res::Local(b)) => self.loop_ix.get(b).cloned(),
                _ => None,
            },
            _ => None,
        };
        let p = if let (true, Some(ix)) = (self.fr.proven.contains(&e.id), ts_ix) {
            // 完全列化の表を回すループの、証明済みのループ変数: スロットの添字をそのまま使う（gen[] を読まない）
            // a proven loop variable of a loop over a True-SoA table: use the slot index directly (no gen[] read)
            self.report.gen_elided += 1;
            format!("(&arena_{}.slot[{}].v)", n, ix)
        } else if self.fr.proven.contains(&e.id) {
            // 生存が証明済み: マスクだけ / proven live: a mask only
            self.report.gen_elided += 1;
            format!("arena_{}_slot({})", n, id)
        } else if self.s.t.needs_drop(&self.s.t.arenas[a].elem) {
            // own を持つ要素: 番兵へ逸らすと own の唯一性が崩れるのでその場で止める / elements holding own stop on the spot
            self.report.gen_checked += 1;
            let site = self.site(e.span);
            format!("arena_{}_at_strict({}, {})", n, id, site)
        } else {
            // 分岐なし: 番兵へ逸らしてラッチ（止めるのは次のコミット点） / branch-free: divert to the sentinel and latch
            self.report.gen_latched += 1;
            self.flt_used = true;
            self.at_count += 1;
            if read {
                format!("arena_{}_at_r({}, &_flt)", n, id)
            } else {
                format!("arena_{}_at({}, &_flt)", n, id)
            }
        };
        if self.arena_cap == Some(e.id) && !read {
            // 書き込みのあとで列の写しを作り直すので、要素ポインタを一時変数にも取る。代入は場所の式の中に置く（評価の順序は
            // 1.0.0 と同じ: 右辺が先に済んでいても、ポインタはこの書き込みの時点のもの）
            // the mirror is rebuilt after the write, so the element pointer is also kept in a temporary; the assignment
            // sits inside the place expression (evaluation order as in 1.0.0: the pointer is the one of this very write)
            self.arena_cap = None;
            // 完全列化のアリーナではスロットに残る部分の型（代入式の型は左辺の型なので、ここが要素まるごとの型だと
            // `(_w = arena_<名前>_at(..))->f` のフィールドの位置がずれる）
            // for a True-SoA arena the type of the part left in the slot (an assignment expression has the type of its
            // left side, so the whole-element type here would shift the field offsets of `(_w = arena_<name>_at(..))->f`)
            let et = if self.tsoa.get(a).map_or(false, |v| !v.is_empty()) { self.ts_part(a) } else { self.cty(&self.s.t.arenas[a].elem.clone()) };
            let w = self.new_tmp("w");
            self.emit(format!("{} *{}; /* {} */", et, w, self.c("書き込む要素（列の写しの作り直しに使う）", "the element written (for rebuilding its column mirror)")));
            self.arena_cap_out = Some(w.clone());
            return format!("({} = {})", w, p);
        }
        p
    }

    pub(super) fn mmio_indices(&mut self, e: &Expr, m: usize) -> Vec<String> {
        let info = self.s.t.mmios[m].clone();
        let mut out = Vec::new();
        if info.dims.len() == 2 {
            if let ExprKind::Index(b, x) = &e.kind {
                if let ExprKind::Index(_, y) = &b.kind {
                    let yi = self.index_c(b.id, y, info.dims[0]);
                    let xi = self.index_c(e.id, x, info.dims[1]);
                    out.push(yi);
                    out.push(xi);
                }
            }
        } else if let ExprKind::Index(_, i) = &e.kind {
            let ii = self.index_c(e.id, i, info.dims[0]);
            out.push(ii);
        }
        out
    }

    pub(super) fn mmio_ptr(&mut self, e: &Expr, m: usize) -> String {
        let n = self.s.t.mmios[m].name.clone();
        let idx = self.mmio_indices(e, m);
        format!("mmio_{}_ptr({})", n, idx.join(", "))
    }

    pub(super) fn mmio_addr(&mut self, e: &Expr, m: usize) -> String {
        let n = self.s.t.mmios[m].name.clone();
        let idx = self.mmio_indices(e, m);
        format!("mmio_{}_addr({})", n, idx.join(", "))
    }

    /// この関数の本体に catch_fault があるか / whether this function's body contains a catch_fault
    pub(super) fn fn_has_catch(&self, fi: usize) -> bool {
        let item = self.s.t.fns[fi].item;
        let Item::Fn(fd) = &self.s.prog.items[item] else { return false };
        let mut found = false;
        crate::sema::walk_block(&fd.body, &mut |x: &Expr| {
            if matches!(x.kind, ExprKind::CatchFault(_)) {
                found = true;
            }
        });
        found
    }

    /// 値か参照の引数から、その中身を指す C のポインタ / a C pointer to the contents of a value or reference argument
    pub(super) fn ptr_of(&mut self, a: &Expr) -> String {
        match &a.kind {
            // 配列は先頭要素へのポインタに崩れる（リテラルでも場所でも） / an array decays to a pointer to its first element
            ExprKind::Ref { inner, .. } if matches!(self.ty(inner).strip_ref(), Ty::Array(..)) => self.val(inner),
            ExprKind::Ref { inner, .. } => self.addr_place(inner),
            _ => {
                let t = self.ty(a);
                match t.strip_ref() {
                    Ty::Array(..) => self.val(a),
                    _ if matches!(t, Ty::Ref(..)) => self.val(a),
                    _ => {
                        let v = self.val(a);
                        let h = self.hoist_force(&t, &v);
                        format!("&{}", h)
                    }
                }
            }
        }
    }

    pub(super) fn universal_builtin(&mut self, e: &Expr, b: Builtin, args: &[Expr], site: &str) -> Option<String> {
        Some(match b {
            Builtin::CopyFromUser => self.lower_copy_from_user(e, args),
            Builtin::CopyToUser => self.lower_copy_to_user(e, args),
            Builtin::SubmitDma => {
                let t = self.ty(&args[0]);
                let inner = match &t {
                    Ty::DmaOwn(i) => (**i).clone(),
                    _ => Ty::Int(IntTy::U8),
                };
                let pay = self.payload_cty(&inner);
                let v = self.val(&args[0]);
                self.commit(site);
                let c = self.c(
                    "デバイスへ貸し出す: キャッシュを掃き出し（DC CVAC + DSB SY）、generic-os では IOMMU に IOVA を一時的に写す。値は消える（以後の使用は F3401）",
                    "lend to the device: clean the cache (DC CVAC + DSB SY) and, on generic-os, map an IOVA in the IOMMU; the value is gone (later use is F3401)",
                );
                format!("fascon_dma_submit({}, sizeof({})) /* {} */", v, pay, c)
            }
            Builtin::CtEq => {
                let t = self.ty(&args[0]).strip_ref().clone();
                match t {
                    Ty::Int(_) => {
                        // 整数は値を比べる（`ct_eq(&a, &b)` の参照は中身へたどる。番地を比べない）
                        // integers compare values (the references of `ct_eq(&a, &b)` are followed; addresses are never
                        // compared)
                        let (x, y) = (self.ct_int(&args[0]), self.ct_int(&args[1]));
                        format!("fascon_ct_eq_u64((uint64_t){}, (uint64_t){})", paren(&x), paren(&y))
                    }
                    other => {
                        let pay = self.payload_cty(&other);
                        let (x, y) = (self.ptr_of(&args[0]), self.ptr_of(&args[1]));
                        format!("fascon_ct_memeq({}, {}, sizeof({}))", x, y, pay)
                    }
                }
            }
            Builtin::Schedule => {
                self.commit(site);
                "fascon_sched_yield()".to_string()
            }
            Builtin::SleepTicks => {
                let v = self.val(&args[0]);
                self.commit(site);
                format!("fascon_sleep_ticks((uint64_t){})", paren(&v))
            }
            Builtin::RcuSynchronize => {
                self.commit(site);
                "fascon_rcu_synchronize()".to_string()
            }
            Builtin::ClockMonoNs => "fascon_clock_mono_ns()".to_string(),
            Builtin::CpuThis => "fascon_cpu_this()".to_string(),
            // `select(c, a, b)`: マスク演算（マスクは asm の値の壁を通すので、C コンパイラが分岐へ戻せない）
            // `select(c, a, b)`: mask arithmetic (the mask goes through an asm value barrier, so the C compiler cannot turn it
            // back into a branch)
            Builtin::Select => {
                let t = self.ty(e);
                let c = self.val(&args[0]);
                let x = self.val(&args[1]);
                let y = self.val(&args[2]);
                if t == Ty::Bool {
                    format!("((bool)(fascon_ct_select_u64({}, (uint64_t){}, (uint64_t){}) & 1u))", strip_parens(&c), paren(&x), paren(&y))
                } else {
                    let ct = self.cty(&t);
                    format!("(({})fascon_ct_select_u64({}, (uint64_t){}, (uint64_t){}))", ct, strip_parens(&c), paren(&x), paren(&y))
                }
            }
            // `declassify(v)`: 値はそのまま（公開してよいという印だけ） / the value as it is (only a mark that it may be public)
            Builtin::Declassify => self.val(&args[0]),
            // `random_bytes(&mut buf)`: プラットフォーム層の暗号論的乱数。失敗したら buf を 0 にして EIO
            // `random_bytes(&mut buf)`: cryptographic random bytes from the platform layer; on failure buf is zeroed and the
            // result is EIO
            Builtin::RandomBytes => {
                let rt = self.ty(e);
                let rc = self.cty(&rt);
                let from = self.s.slice_args.get(&args[0].id).copied().unwrap_or(crate::sema::SliceFrom::Slice);
                let w = self.slice_arg(&args[0], from);
                let r = self.new_tmp("rb");
                let ws = self.new_tmp("w");
                self.emit(format!("{} {}; __builtin_memset(&{}, 0, sizeof {});", rc, r, r, r));
                self.emit(format!("const f20_slice_t {} = *({});", ws, w));
                let c = self.c("fascon_plat_csprng_fill で埋める（エントロピー源の異常は EIO。途中まで埋めた分は 0 に戻す）", "fill from fascon_plat_csprng_fill (a failed entropy source is EIO; anything filled so far is zeroed again)");
                self.emit(format!("if (fascon_random_bytes({ws}.p, (uint64_t){ws}.n)) {{ {r}.is_some = true; }} else {{ {r}.err = INT64_C(5); }} /* {c} */", ws = ws, r = r, c = c));
                r
            }
            Builtin::Fault => {
                let v = self.val(&args[0]);
                format!("((int64_t){})", paren(&v))
            }
            _ => return None,
        })
    }

    /// `copy_from_user(ubuf)`: ユーザー空間から 1 回だけ写す（AArch64 の generic-os は PAN を立てたまま LDTR と例外表で写す）
    /// `copy_from_user(ubuf)`: one copy from user space (on generic-os AArch64: LDTR with PAN kept set, plus an exception table)
    pub(super) fn lower_copy_from_user(&mut self, e: &Expr, args: &[Expr]) -> String {
        let rt = self.ty(e);
        let rc = self.cty(&rt);
        let ut = self.ty(&args[0]);
        let u = self.val(&args[0]);
        let r = self.new_tmp("uc");
        let line = self.line_of(e.span);
        self.emit(format!("{} {}; __builtin_memset(&{}, 0, sizeof {}); /* {} {}: copy_from_user */", rc, r, r, r, self.c("line", "line"), line));
        match ut {
            Ty::User(i) => match *i {
                Ty::Array(_, n) => {
                    let c = self.c("ユーザーメモリを 1 回だけカーネルのスタックへ写す（途中で失敗すれば EFAULT）", "copy user memory once onto the kernel stack (EFAULT if it faults halfway)");
                    self.emit(format!("if (fascon_copy_from_user({r}.value, {u}, {n}u) == 0u) {{ {r}.is_some = true; }} else {{ {r}.err = INT64_C(14); }} /* {c} */", r = r, u = u, n = n, c = c));
                }
                _ => {
                    let max = self.s.user_str_max;
                    let site = self.site(e.span);
                    let c1 = self.c("長さが上限を超える: 写さずに EFAULT とラッチ F20_FAULT_USER", "the length exceeds the limit: no copy, EFAULT and the latch F20_FAULT_USER");
                    let c2 = self.c("1 回だけの写し（own [u8; 上限]）", "the one-time copy (own [u8; limit])");
                    self.flt_used = true;
                    self.emit(format!("if ({u}.len > {max}u) {{ {r}.err = INT64_C(14); _flt |= F20_FAULT_USER; /* {c1} */ }}", u = u, max = max, r = r, c1 = c1));
                    self.emit(format!(
                        "else {{ uint8_t *_k = (uint8_t *)fascon_own_alloc({max}u, {site}); if (fascon_copy_from_user(_k, {u}.addr, {u}.len) == 0u) {{ {r}.is_some = true; {r}.value = _k; }} else {{ fascon_own_free(_k); {r}.err = INT64_C(14); }} }} /* {c2} */",
                        max = max,
                        site = site,
                        u = u,
                        r = r,
                        c2 = c2
                    ));
                }
            },
            _ => {}
        }
        r
    }

    /// `copy_to_user(ubuf, &kbuf)`: カーネルの値をユーザー空間へ写す（STTR と例外表） / copy a kernel value to user space
    pub(super) fn lower_copy_to_user(&mut self, e: &Expr, args: &[Expr]) -> String {
        let rt = self.ty(e);
        let rc = self.cty(&rt);
        let ut = self.ty(&args[0]);
        let u = self.val(&args[0]);
        let from = self.s.slice_args.get(&args[1].id).copied().unwrap_or(crate::sema::SliceFrom::Slice);
        let w = self.slice_arg(&args[1], from);
        let r = self.new_tmp("ut");
        let ws = self.new_tmp("w");
        self.emit(format!("{} {}; __builtin_memset(&{}, 0, sizeof {});", rc, r, r, r));
        self.emit(format!("const f20_slice_t {} = *({});", ws, w));
        let (addr, cap) = match ut {
            Ty::User(i) => match *i {
                Ty::Array(_, n) => (u.clone(), format!("{}u", n)),
                _ => (format!("{}.addr", u), format!("{}.len", u)),
            },
            _ => ("0".to_string(), "0u".to_string()),
        };
        let c = self.c("書き出す長さがユーザーのバッファを超えれば EINVAL、途中で失敗すれば EFAULT", "EINVAL if the length exceeds the user buffer, EFAULT if it faults halfway");
        self.emit(format!(
            "if ((uint64_t){ws}.n > (uint64_t)({cap})) {{ {r}.err = INT64_C(22); }} else if (fascon_copy_to_user({addr}, {ws}.p, (uint64_t){ws}.n) == 0u) {{ {r}.is_some = true; }} else {{ {r}.err = INT64_C(14); }} /* {c} */",
            ws = ws,
            cap = cap,
            r = r,
            addr = addr,
            c = c
        ));
        r
    }

    pub(super) fn universal_method(&mut self, e: &Expr, recv: &Expr, k: MethodKind, args: &[Expr]) -> Option<String> {
        Some(match k {
            MethodKind::ResIsOk | MethodKind::ResIsErr => {
                let v = self.val(recv);
                if k == MethodKind::ResIsOk {
                    format!("({}.is_some)", paren(&v))
                } else {
                    format!("(!{}.is_some)", paren(&v))
                }
            }
            MethodKind::ResUnwrap => {
                let t = self.ty(recv);
                let v = self.val(recv);
                let h = self.hoist_force(&t, &v);
                if let Some((label, code, depth)) = self.catch_stack.last().cloned() {
                    // catch_fault の中: 失敗値を持ったまま区間の後始末へ / inside catch_fault: go to the handler carrying the error
                    self.emit(format!("if (FASCON_UNLIKELY(!{}.is_some)) {{", h));
                    self.ind += 1;
                    self.emit(format!("{} = {}.err;", code, h));
                    self.emit_drops_from(depth);
                    self.emit(format!("goto {};", label));
                    self.ind -= 1;
                    self.emit("}");
                } else {
                    let site = self.site(e.span);
                    self.emit(format!("if (FASCON_UNLIKELY(!{}.is_some)) fascon_unwrap_panic({});", h, site));
                }
                format!("{}.value", h)
            }
            MethodKind::ResUnwrapOr => {
                let t = self.ty(recv);
                let v = self.val(recv);
                let h = self.hoist_force(&t, &v);
                let d = self.val(&args[0]);
                format!("({}.is_some ? {}.value : {})", h, h, paren(&d))
            }
            MethodKind::FaultCode => {
                let v = self.val(recv);
                format!("((int64_t){})", paren(&v))
            }
            MethodKind::UserLen => {
                let v = self.val(recv);
                format!("({}.len)", paren(&v))
            }
            MethodKind::ProcOnCpu(a) | MethodKind::ProcOffCpu(a) | MethodKind::ProcCpuMask(a) | MethodKind::ProcMapPage(a) | MethodKind::ProcSharePage(a) | MethodKind::ProcCowCopy(a) | MethodKind::ProcUnmapPage(a) | MethodKind::ProcTlbFlush(a) | MethodKind::ProcPeek(a) | MethodKind::ProcTlbCount(a, _) => {
                let _ = recv;
                return Some(self.process_method(e, k, a, args));
            }
            _ => return None,
        })
    }

    /// プロセス表のメソッド（generic-os）: 隠れ列 cpu_mask と、スロットごとのアドレス空間（ページの所有権の表）
    /// process-table methods (generic-os): the hidden cpu_mask column and a per-slot address space (a page ownership table)
    pub(super) fn process_method(&mut self, e: &Expr, k: MethodKind, a: usize, args: &[Expr]) -> String {
        let n = self.s.t.arenas[a].name.clone();
        // 古い・偽造の Id は番兵のスロット（何も持たないアドレス空間）に逸れる / stale or forged Ids land on the sentinel slot
        let slot = |cg: &mut Self, x: &Expr| -> String {
            let v = cg.val(x);
            let h = cg.hoist_force(&Ty::Id(a), &v);
            format!("(arena_{n}_get({h}) != NULL ? F20_ID_INDEX({h}, ARENA_{n}_K) : F20_SENTINEL(ARENA_{n}_K))", n = n, h = h)
        };
        let asid = |i: &str| format!("((uint64_t){} + 1u)", i);
        match k {
            MethodKind::ProcTlbCount(_, ipi) => (if ipi { "fascon_tlb_ipi_count()" } else { "fascon_tlb_local_count()" }).to_string(),
            MethodKind::ProcOnCpu(_) | MethodKind::ProcOffCpu(_) => {
                let i = slot(self, &args[0]);
                let c = self.val(&args[1]);
                let (f, m) = if matches!(k, MethodKind::ProcOnCpu(_)) { ("__atomic_fetch_or", format!("(UINT64_C(1) << ({} & 63u))", paren(&c))) } else { ("__atomic_fetch_and", format!("~(UINT64_C(1) << ({} & 63u))", paren(&c))) };
                format!("(void){}(&arena_{}_cpu_mask[{}], {}, __ATOMIC_ACQ_REL)", f, n, i, m)
            }
            MethodKind::ProcCpuMask(_) => {
                let i = slot(self, &args[0]);
                format!("__atomic_load_n(&arena_{}_cpu_mask[{}], __ATOMIC_ACQUIRE)", n, i)
            }
            MethodKind::ProcMapPage(_) => {
                let i = slot(self, &args[0]);
                let ih = self.hoist_force(&Ty::Int(IntTy::U32), &i);
                let va = self.val(&args[1]);
                let pg = self.val(&args[2]);
                let w = self.val(&args[3]);
                let rt = self.ty(e);
                let rc = self.cty(&rt);
                let r = self.new_tmp("pm");
                let c = self.c("ページの所有権をアドレス空間へ移し、PTE を書く（古いページは解放か共有の参照を 1 つ減らす）", "move the page's ownership into the address space and write the PTE (the old page is freed or loses one shared reference)");
                self.emit(format!("const int64_t {r}_e = f20_aspace_map(&arena_{n}_aspace[{ih}], {asid}, (uint64_t){va}, (uint8_t *){pg}, {w}); /* {c} */", r = r, n = n, ih = ih, asid = asid(&ih), va = paren(&va), pg = pg, w = w, c = c));
                format!("(({}){{ .is_some = {r}_e == 0, .err = {r}_e }})", rc, r = r)
            }
            MethodKind::ProcSharePage(_) => {
                let i = slot(self, &args[0]);
                let ih = self.hoist_force(&Ty::Int(IntTy::U32), &i);
                let va = self.val(&args[1]);
                let j = slot(self, &args[2]);
                let jh = self.hoist_force(&Ty::Int(IntTy::U32), &j);
                let rt = self.ty(e);
                let rc = self.cty(&rt);
                let r = self.new_tmp("ps");
                let c = self.c("同じページを両方へ読み取り専用で写す（Copy-on-Write）。元の写しの TLB は cpu_mask で掃く", "map the same page read-only into both (Copy-on-Write); the source's TLB is flushed by cpu_mask");
                self.emit(format!("const int64_t {r}_e = f20_aspace_share(&arena_{n}_aspace[{ih}], {ai}, (uint64_t){va}, &arena_{n}_aspace[{jh}], {aj}, arena_{n}_cpu_mask[{ih}]); /* {c} */", r = r, n = n, ih = ih, ai = asid(&ih), va = paren(&va), jh = jh, aj = asid(&jh), c = c));
                format!("(({}){{ .is_some = {r}_e == 0, .err = {r}_e }})", rc, r = r)
            }
            MethodKind::ProcCowCopy(_) => {
                let i = slot(self, &args[0]);
                let va = self.val(&args[1]);
                let rt = self.ty(e);
                let rc = self.cty(&rt);
                let site = self.site(e.span);
                format!("(({})f20_aspace_cow_copy(&arena_{}_aspace[{}], (uint64_t){}, {}))", rc, n, i, paren(&va), site)
            }
            MethodKind::ProcUnmapPage(_) => {
                let i = slot(self, &args[0]);
                let ih = self.hoist_force(&Ty::Int(IntTy::U32), &i);
                let va = self.val(&args[1]);
                let rt = self.ty(e);
                let rc = self.cty(&rt);
                format!("(({})f20_aspace_unmap(&arena_{}_aspace[{}], {}, (uint64_t){}))", rc, n, ih, asid(&ih), paren(&va))
            }
            MethodKind::ProcTlbFlush(_) => {
                let i = slot(self, &args[0]);
                let ih = self.hoist_force(&Ty::Int(IntTy::U32), &i);
                let va = self.val(&args[1]);
                let c = self.c("自分のコアだけで走っていればローカルの TLBI、ほかのコアのビットがあればそのコアへだけ IPI", "a local TLBI when it runs on this core only; IPIs only to the cores whose bits are set otherwise");
                format!("fascon_tlb_flush_va({}, (uint64_t){}, __atomic_load_n(&arena_{}_cpu_mask[{}], __ATOMIC_ACQUIRE)) /* {} */", asid(&ih), paren(&va), n, ih, c)
            }
            MethodKind::ProcPeek(_) => {
                let i = slot(self, &args[0]);
                let va = self.val(&args[1]);
                let off = self.val(&args[2]);
                format!("f20_aspace_peek(&arena_{}_aspace[{}], (uint64_t){}, (uint64_t){})", n, i, paren(&va), paren(&off))
            }
            _ => "0".to_string(),
        }
    }

    /// `bind_mmio(Regs, 番地)`・`dma_alloc(T)`・`complete_dma(T, iova)` / type calls
    pub(super) fn type_call_val(&mut self, e: &Expr) -> String {
        let k = self.s.type_calls.get(&e.id).cloned();
        let ExprKind::TypeCall { args, .. } = &e.kind else { return "0".into() };
        match k {
            Some(crate::sema::TypeCallKind::BindMmio(sid)) => {
                let a = self.val(&args[0]);
                let sn = self.struct_name(sid);
                self.flt_used = true;
                let c = self.c(
                    "バス列挙（DTB / ACPI / PCIe）で登録された装置の窓の中か確かめて結ぶ。外れていれば読み出しが全 1・書き込みを捨てる窓へ逸らしてラッチ",
                    "bind only inside a device window registered by bus enumeration (DTB / ACPI / PCIe); otherwise divert to a window that reads all-ones and drops writes, and latch",
                );
                format!("fascon_mmio_bind((uint64_t){}, sizeof({}), &_flt) /* {} */", paren(&a), sn, c)
            }
            Some(crate::sema::TypeCallKind::DmaAlloc(t)) => {
                let pc = self.own_cty(&t);
                let pay = self.payload_cty(&t);
                let site = self.site(e.span);
                format!("(({})fascon_dma_alloc(sizeof({}), {}))", pc.trim_end(), pay, site)
            }
            Some(crate::sema::TypeCallKind::CompleteDma(t)) => {
                let pc = self.own_cty(&t);
                let pay = self.payload_cty(&t);
                let a = self.val(&args[0]);
                format!("(({})fascon_dma_complete((uint64_t){}, sizeof({})))", pc.trim_end(), paren(&a), pay)
            }
            None => "0".to_string(),
        }
    }

    /// `atomic { 表[id].f op= v; }` → __atomic_* の 1 命令（AArch64: LSE の LDADD / LDSET / LDCLR / LDEOR / STLR）
    /// one __atomic_* operation (AArch64: LSE LDADD / LDSET / LDCLR / LDEOR / STLR)
    pub(super) fn lower_atomic(&mut self, e: &Expr, b: &Block, dest: Option<&str>) {
        let x = match (b.stmts.as_slice(), &b.tail) {
            ([Stmt::Expr(x)], None) => x,
            ([], Some(t)) => &**t,
            _ => return,
        };
        let line = self.line_of(e.span);
        // `atomic { 表[id].f }`: 不可分な読み出し（acquire。AArch64: LDAR）/ an indivisible load (acquire; AArch64: LDAR)
        if let ExprKind::Field(..) = &x.kind {
            let lt = self.ty(x);
            let ct = self.cty(&lt);
            let place = self.lv(x);
            let c = self.c("不可分な読み出し（acquire）", "an indivisible load (acquire)");
            match dest {
                Some(d) => self.emit(format!("{} = ({})__atomic_load_n(&{}, __ATOMIC_ACQUIRE); /* {} {}: atomic — {} */", d, ct, place, self.c("line", "line"), line, c)),
                None => self.emit(format!("(void)__atomic_load_n(&{}, __ATOMIC_ACQUIRE); /* {} {}: atomic — {} */", place, self.c("line", "line"), line, c)),
            }
            return;
        }
        let ExprKind::Assign { op, lhs, rhs } = &x.kind else { return };
        let lt = self.ty(lhs);
        let ct = self.cty(&lt);
        let rv = self.val(rhs);
        let rv = self.hoist(&lt, &rv);
        let place = self.lv(lhs);
        let what = self.c("不可分な読み書き（ほかのコアの atomic と混ざらない。この列は射影列から外してある）", "an indivisible read-modify-write (never torn by other cores' atomics; this field is kept out of columns)");
        // 値の形（更新前の値を返す）: AArch64 LSE の SWPAL / LDADDAL / LDSETAL / LDCLRAL / LDEORAL 1 命令
        // the value form (yields the value before the update): one AArch64 LSE SWPAL / LDADDAL / LDSETAL / LDCLRAL / LDEORAL
        if let Some(d) = dest {
            let f = match op {
                None => "__atomic_exchange_n",
                Some(BinOp::Add) => "__atomic_fetch_add",
                Some(BinOp::Sub) => "__atomic_fetch_sub",
                Some(BinOp::BitOr) => "__atomic_fetch_or",
                Some(BinOp::BitAnd) => "__atomic_fetch_and",
                _ => "__atomic_fetch_xor",
            };
            self.emit(format!("{} = ({}){}(&{}, ({}){}, __ATOMIC_ACQ_REL); /* {} {}: atomic — {} */", d, ct, f, place, ct, paren(&rv), self.c("line", "line"), line, what));
            if matches!(op, Some(BinOp::Add) | Some(BinOp::Sub)) {
                let chk = self.new_tmp("ac");
                self.flt_used = true;
                let bf = if matches!(op, Some(BinOp::Add)) { "__builtin_add_overflow" } else { "__builtin_sub_overflow" };
                self.emit(format!("{} {}; _flt |= (uint32_t){}({}, ({}){}, &{}) << 1; /* F20_FAULT_ARITH */", ct, chk, bf, d, ct, paren(&rv), chk));
            }
            return;
        }
        match op {
            None => self.emit(format!("__atomic_store_n(&{}, ({}){}, __ATOMIC_RELEASE); /* {} {}: atomic — {} */", place, ct, paren(&rv), self.c("line", "line"), line, what)),
            Some(o) => {
                let f = match o {
                    BinOp::Add => "__atomic_fetch_add",
                    BinOp::Sub => "__atomic_fetch_sub",
                    BinOp::BitOr => "__atomic_fetch_or",
                    BinOp::BitAnd => "__atomic_fetch_and",
                    _ => "__atomic_fetch_xor",
                };
                if matches!(o, BinOp::Add | BinOp::Sub) {
                    // あふれ: メモリの値は折り返すが、ラッチを立てて次のコミット点で止める（Fascon の検査付き算術のまま）
                    // overflow: the value in memory wraps, but the latch is set and the next commit point stops (Fascon's
                    // checked arithmetic is kept)
                    let old = self.new_tmp("ao");
                    let chk = self.new_tmp("ac");
                    self.flt_used = true;
                    let bf = if *o == BinOp::Add { "__builtin_add_overflow" } else { "__builtin_sub_overflow" };
                    self.emit(format!("const {} {} = {}(&{}, ({}){}, __ATOMIC_ACQ_REL); /* {} {}: atomic — {} */", ct, old, f, place, ct, paren(&rv), self.c("line", "line"), line, what));
                    self.emit(format!("{} {}; _flt |= (uint32_t){}({}, ({}){}, &{}) << 1; /* F20_FAULT_ARITH */", ct, chk, bf, old, ct, paren(&rv), chk));
                } else {
                    self.emit(format!("(void){}(&{}, ({}){}, __ATOMIC_ACQ_REL); /* {} {}: atomic — {} */", f, place, ct, paren(&rv), self.c("line", "line"), line, what));
                }
            }
        }
    }

    /// catch_fault の区間が（直接、または呼び先を通して）確保するバンプアリーナ: 異常のとき先頭を入口の印へ戻すもの
    /// the bump arenas a catch_fault section allocates from (directly or through its callees): their tops go back to the
    /// entry marks on a fault
    pub(super) fn catch_bumps(&self, b: &Block) -> Vec<usize> {
        let (eff, _) = crate::flow::block_effects(self.s, b);
        let mut v: Vec<usize> = eff.allocs.iter().copied().filter(|&a| self.s.t.arenas[a].bump).collect();
        v.sort_unstable();
        v.dedup();
        v
    }

    /// catch_fault の区間（入れ子の catch_fault を除く）が own をフレームリージョンに置くか（エスケープしない `let x = own ..`）
    /// whether a catch_fault section (nested catch_fault sections aside) places owns in the frame region (non-escaping
    /// `let x = own ..`)
    pub(super) fn catch_frame(&self, b: &Block) -> bool {
        fn blk(cg: &Cg, b: &Block) -> bool {
            b.stmts.iter().any(|st| match st {
                Stmt::Let(l) => {
                    let here = match &l.init {
                        Some(init) => {
                            matches!(init.kind, ExprKind::Own(_) | ExprKind::OwnAlloc(_)) && matches!(cg.local(l.bind).ty, Ty::Own(_)) && !cg.fr.moved_locals.contains(&l.bind)
                        }
                        None => false,
                    };
                    here || l.init.as_ref().map_or(false, |i| ex(cg, i))
                }
                Stmt::Expr(e) => ex(cg, e),
            }) || b.tail.as_ref().map_or(false, |t| ex(cg, t))
        }
        fn ex(cg: &Cg, e: &Expr) -> bool {
            if matches!(e.kind, ExprKind::CatchFault(_)) {
                return false;
            }
            crate::flow::children(e).into_iter().any(|c| match c {
                crate::flow::Child::E(x) => ex(cg, x),
                crate::flow::Child::B(bb) => blk(cg, bb),
            })
        }
        blk(self, b)
    }

    /// `catch_fault { .. }` → Result<T, FaultError>。区間の中のコミット点は止めずに局所的に飛ぶ（大域脱出なし。解放は済ませてから）
    /// inside the section, commit points jump locally instead of stopping (no non-local exit; drops run first)
    pub(super) fn lower_catch(&mut self, e: &Expr, b: &Block, dest: Option<&str>) {
        let rt = self.ty(e);
        let rc = self.cty(&rt);
        let inner = match &rt {
            Ty::Result(t, _) => (**t).clone(),
            _ => Ty::Unit,
        };
        let n = self.new_tmp("fc");
        let label = format!("{}_fault", n);
        let code = format!("{}_code", n);
        let line = self.line_of(e.span);
        self.flt_used = true;
        self.emit("{");
        self.ind += 1;
        let c = self.c(
            "catch_fault: 区間の中のラッチ異常・ユーザーメモリ例外・unwrap の失敗を Err(FaultError) にする（ローカルな goto だけ。区間で作った値は解放してから飛ぶ）",
            "catch_fault: latched faults, user-memory faults and failed unwraps inside become Err(FaultError) (a local goto only; values made in the section are dropped before the jump)",
        );
        self.emit(format!("const uint32_t {n}_save = _flt; _flt = 0u; int64_t {code} = 0; /* {l} {line}: {c} */", n = n, code = code, l = self.c("line", "line"), line = line, c = c));
        self.emit(format!("{} {}; __builtin_memset(&{}, 0, sizeof {});", rc, n, n, n));
        // 局所回復（2026-12）: 区間の中（と呼び先）が確保するバンプアリーナの先頭と、区間の中でフレームに置く own の印を入口で
        // 取る。異常の道の出口で入口の印へ戻す（O(1)、1 回の格納ずつ）。何も確保しない区間の C は今までと同じ
        // local recovery (December 2026): at the entry, mark the tops of the bump arenas the section (or its callees)
        // allocates from and, when the section places owns in the frame, the frame top; the error-path exit goes back to
        // those marks (O(1), one store each). A section that allocates nothing keeps the C it had before
        let bumps = self.catch_bumps(b);
        let frame = self.catch_frame(b);
        for &a in &bumps {
            let an = self.s.t.arenas[a].name.clone();
            let cm = self.c(&format!("局所回復の印: bump_arena {} の先頭（異常のときここへ戻す）", an), &format!("rollback mark: the top of bump_arena {} (a fault goes back here)", an));
            self.emit(format!("const uint32_t {n}_bm_{a} = arena_{a}.st.top; /* {cm} */", n = n, a = an, cm = cm));
        }
        if frame {
            let cm = self.c("局所回復の印: フレームリージョンの先頭（異常のときここへ戻す）", "rollback mark: the frame-region top (a fault goes back here)");
            self.emit(format!("uint8_t *const {n}_fm = fascon_frame_mark(); /* {cm} */", n = n, cm = cm));
        }
        self.catch_recs.push(super::CatchRec { drops: Vec::new(), temps: 0 });
        self.catch_stack.push((label.clone(), code.clone(), self.scopes.len()));
        self.emit("{");
        self.ind += 1;
        self.scopes.push(Vec::new());
        let unit = matches!(inner, Ty::Unit | Ty::Never | Ty::Err);
        let vd = format!("{}.value", n);
        self.block_stmts(b, if unit { None } else { Some(&vd) });
        let site = self.site(e.span);
        // 区間のいちばん外のスコープは block_stmts が出口で解放済み: 最後のコミット点の異常の道でもう一度解放しない（1.0.0 は
        // 2 回解放していた: own なら 0x000F）。区間の値が解放の要る型なら、その道で値を解放する
        // the outermost scope of the section was already dropped by block_stmts at its end: the error path of the last
        // commit point must not drop it again (1.0.0 dropped it twice: 0x000F for an own). When the section value needs a
        // drop, that path drops the value
        self.scopes.pop();
        if !unit && !self.gc_on() && self.s.t.needs_drop(&inner) {
            self.commit_temps.push((inner.clone(), vd.clone()));
            if let Some(r) = self.catch_recs.last_mut() {
                r.temps += 1;
            }
        }
        self.commit(&site);
        self.ind -= 1;
        self.emit("}");
        self.catch_stack.pop();
        let rec = self.catch_recs.pop().unwrap_or_default();
        self.emit(format!("{}.is_some = true;", n));
        self.emit(format!("goto {}_done;", n));
        self.ind -= 1;
        self.emit(format!("{}:", label));
        self.ind += 1;
        self.emit(format!("{n}.is_some = false; {n}.err = {code} != 0 ? {code} : f20_fault_errno(_flt);", n = n, code = code));
        let recovers = !bumps.is_empty() || frame || !rec.drops.is_empty() || rec.temps > 0;
        if recovers {
            self.fault_recovery = true;
            self.emit("{");
            self.ind += 1;
            let cm = self.c("巻き戻したバンプのスロットの数", "bump slots rolled back");
            self.emit(format!("uint32_t _rb = 0u; /* {} */", cm));
            for &a in &bumps {
                let an = self.s.t.arenas[a].name.clone();
                let cm = self.c(&format!("局所回復: bump_arena {} を入口の印へ（1 回の格納。区間の確保と、呼び先から昇格した確保をまとめて捨てる）", an), &format!("local recovery: bump_arena {} back to its entry mark (one store; drops the section's allocations and those promoted from callees at once)", an));
                self.emit(format!("_rb += f20_bump_rollback(&arena_{a}.st.top, {n}_bm_{a}); /* {cm} */", a = an, n = n, cm = cm));
            }
            if frame {
                let cm = self.c("局所回復: フレームリージョンを入口の印へ", "local recovery: the frame region back to its entry mark");
                self.emit(format!("fascon_frame_release({n}_fm); /* {cm} */", n = n, cm = cm));
            }
            let mut flags: Vec<&str> = Vec::new();
            if !bumps.is_empty() {
                flags.push("FASCON_RECOVER_BUMP");
            }
            if frame {
                flags.push("FASCON_RECOVER_FRAME");
            }
            if !rec.drops.is_empty() || rec.temps > 0 {
                flags.push("FASCON_RECOVER_DROPS");
            }
            let cm = self.c("監視フック fascon_plat_fault_recovered（弱シンボル。BSP・アプリが定義しなければ何もしない）", "monitoring hook fascon_plat_fault_recovered (a weak symbol; does nothing unless the BSP or the app defines it)");
            self.emit(format!("f20_fault_recovered({site}, {n}.err, _flt, _rb, {fl}); /* {cm} */", site = site, n = n, fl = flags.join(" | "), cm = cm));
            self.ind -= 1;
            self.emit("}");
        }
        if self.flt_known.is_some() {
            let func = self.s.t.fns.get(self.cur_fn).map(|f| f.name.clone()).unwrap_or_default();
            let bnames = bumps.iter().map(|&a| self.s.t.arenas[a].name.clone()).collect();
            self.report.catch_sites.push(super::CatchSite { func, line, bumps: bnames, frame, drops: rec.drops.clone(), temps: rec.temps });
        }
        self.ind -= 1;
        self.emit(format!("{}_done:", n));
        self.ind += 1;
        self.emit(format!("_flt = {}_save;", n));
        if let Some(d) = dest {
            self.emit(format!("{} = {};", d, n));
        }
        self.ind -= 1;
        self.emit("}");
    }

    /// アリーナ a の生の値の検証の C 式 / the C expression validating a raw value for arena a
    pub(super) fn validate_c(&self, a: usize, v: &str) -> String {
        let n = self.s.t.arenas[a].name.clone();
        if self.s.t.arenas[a].bump {
            format!("f20_bump_validate(arena_{n}.gen, arena_{n}.st.top, ARENA_{n}_K, {v})", n = n, v = v)
        } else {
            format!("f20_arena_validate(arena_{n}.gen, arena_{n}.link, ARENA_{n}_CAP, ARENA_{n}_K, {v})", n = n, v = v)
        }
    }

    /// ユニバーサル OS 拡張の構文を使うか（使わない今までのプログラムの C には何も足さない）
    /// whether the program uses universal-OS syntax (earlier programs get nothing new in their C)
    pub(super) fn uses_universal(&self) -> bool {
        let s = self.s;
        if !s.type_calls.is_empty() || !s.atomic_sites.is_empty() || !s.catch_sites.is_empty() || !s.secret_binds.is_empty() {
            return true;
        }
        if s.t.structs.iter().any(|x| x.secret || x.on_drop.is_some() || x.stable_abi) || s.t.arenas.iter().any(|a| a.gc) {
            return true;
        }
        if s.t.fns.iter().any(|f| f.syscall_v2 || f.trap_v2 || f.extern_c.is_some() || f.asm.is_some()) {
            return true;
        }
        use crate::sema::Builtin as B;
        if s.calls.values().any(|k| matches!(k, CallKind::Builtin(B::CopyFromUser | B::CopyToUser | B::SubmitDma | B::CtEq | B::Schedule | B::SleepTicks | B::RcuSynchronize | B::ClockMonoNs | B::CpuThis))) {
            return true;
        }
        // 暗号モード（select・declassify・random_bytes・crypto:: のモジュール） / crypto mode (select, declassify, random_bytes,
        // crypto:: modules)
        if s.crypto.is_some() {
            return true;
        }
        let mut found = false;
        for it in &s.prog.items {
            if let Item::Fn(fd) = it {
                crate::sema::walk_block(&fd.body, &mut |x: &Expr| {
                    if matches!(x.kind, ExprKind::RcuRead(_)) {
                        found = true;
                    }
                });
            }
        }
        found
    }

    /// `extern "C" fn 名前(..) -> T;`: C の関数の宣言と、Id を受け取るなら validate を差し込む境界の関数
    /// the declaration of the C function, plus a boundary function that inserts validate when Ids come back
    pub(super) fn gen_c_import(&mut self, fi: usize) -> String {
        let f = self.s.t.fns[fi].clone();
        let mut ps = Vec::new();
        let mut names = Vec::new();
        for (i, p) in f.params.iter().enumerate() {
            let n = format!("a{}", i);
            ps.push(self.cdecl(&p.ty, &n));
            names.push(n);
        }
        let params = if ps.is_empty() { "void".to_string() } else { ps.join(", ") };
        let ret = self.cty(&f.ret);
        let rc = if matches!(f.ret, Ty::Unit) { "void".to_string() } else { ret.clone() };
        let wrapper = self.fn_c_names[&fi].clone();
        let ida = match &f.ret {
            Ty::Id(a) => Some(*a),
            Ty::Option(i) => match **i {
                Ty::Id(a) => Some(a),
                _ => None,
            },
            _ => None,
        };
        let call = format!("{}({})", f.name, names.join(", "));
        let body = match (ida, matches!(f.ret, Ty::Unit)) {
            (Some(a), _) => format!("return ({}){};", ret, self.validate_c(a, &call)),
            (None, true) => format!("{};", call),
            (None, false) => format!("return {};", call),
        };
        let c = self.c(
            "C から取り込む関数（extern \"C\"）。返ってきた生の Id はコンパイラが validate を差し込んで検証する",
            "a function imported from C (extern \"C\"); raw Ids that come back are validated by the validate the compiler inserts",
        );
        format!("/* {} */\nextern {} {}({});\nstatic inline FASCON_MAYBE_UNUSED {} {}({}) {{ {} }}\n", c, rc, f.name, params, rc, wrapper, params, body)
    }

    /// `#[asm(..)] fn`: アーキテクチャごとの命令列を GCC / Clang の拡張 asm にした static inline 関数
    /// a static inline function with one GCC / Clang extended-asm statement per architecture
    pub(super) fn gen_asm_fn(&mut self, fi: usize) -> String {
        let f = self.s.t.fns[fi].clone();
        let spec = f.asm.clone().unwrap_or_default();
        let name = self.fn_c_names[&fi].clone();
        let mut ps = Vec::new();
        for (i, p) in f.params.iter().enumerate() {
            let _ = i;
            ps.push(self.cdecl(&p.ty, &sanitize(&p.name)));
        }
        let params = if ps.is_empty() { "void".to_string() } else { ps.join(", ") };
        let unit = matches!(f.ret, Ty::Unit);
        let rc = if unit { "void".to_string() } else { self.cty(&f.ret) };
        // {r} → %0（結果があるとき）、{名前} / {番号} → 入力のオペランド / {r} → %0 (when there is a result); {name} / {index} → inputs
        let off = if unit { 0 } else { 1 };
        let tr = |t: &str| -> String {
            let mut out = t.replace('%', "%%");
            if !unit {
                out = out.replace("{r}", "%0");
            }
            for (i, p) in f.params.iter().enumerate() {
                out = out.replace(&format!("{{{}}}", p.name), &format!("%{}", i + off));
                out = out.replace(&format!("{{{}}}", i), &format!("%{}", i + off));
            }
            out.replace('"', "\\\"")
        };
        let inputs: Vec<String> = f.params.iter().map(|p| format!("\"r\"({})", sanitize(&p.name))).collect();
        let mut clob: Vec<String> = Vec::new();
        if spec.effects.split(|c: char| c == ',' || c == ' ' || c == '|').any(|e| matches!(e, "barrier" | "mmio" | "irq" | "sleep")) || spec.effects.is_empty() {
            clob.push("\"memory\"".to_string());
        }
        for c in spec.clobbers.split(',').map(|x| x.trim()).filter(|x| !x.is_empty()) {
            clob.push(format!("\"{}\"", c));
        }
        let mk = |tmpl: &str| -> String {
            let outs = if unit { String::new() } else { format!("\"=r\"(_r)") };
            let decl = if unit { String::new() } else { format!("{} _r; ", rc) };
            let ret = if unit { String::new() } else { " return _r;".to_string() };
            format!("    {}__asm__ __volatile__(\"{}\" : {} : {} : {});{}", decl, tr(tmpl), outs, inputs.join(", "), clob.join(", "), ret)
        };
        let mut body = String::new();
        if let Some(t) = &spec.aarch64 {
            let _ = writeln!(body, "#if defined(__aarch64__) && !defined(FASCON2_HOSTED_MMIO)\n{}", mk(t));
        }
        if let Some(t) = &spec.x86_64 {
            let _ = writeln!(body, "{} defined(__x86_64__) && !defined(FASCON2_HOSTED_MMIO)\n{}", if body.is_empty() { "#if" } else { "#elif" }, mk(t));
        }
        let host = match &spec.host {
            Some(h) => {
                let mut h = h.clone();
                for (i, p) in f.params.iter().enumerate() {
                    h = h.replace(&format!("{{{}}}", p.name), &sanitize(&p.name)).replace(&format!("{{{}}}", i), &sanitize(&p.name));
                }
                if unit {
                    format!("    (void)({});", h)
                } else {
                    format!("    return ({})({});", rc, h)
                }
            }
            None => {
                let used: String = f.params.iter().map(|p| format!("(void){}; ", sanitize(&p.name))).collect();
                if unit {
                    format!("    {}/* {} */", used, self.c("このアーキテクチャの命令列は無い（何もしない）", "no template for this architecture (does nothing)"))
                } else {
                    format!("    {}return ({})0; /* {} */", used, rc, self.c("このアーキテクチャの命令列は無い（0 を返す）", "no template for this architecture (returns 0)"))
                }
            }
        };
        if body.is_empty() {
            let _ = writeln!(body, "{}", host);
        } else {
            let _ = writeln!(body, "#else\n{}\n#endif", host);
        }
        let c = self.c(
            &format!("安全インラインアセンブリの境界 #[asm]（効果: {}）。オペランドは整数だけ（メモリを指す値・#[secret] の値は渡せない）", if spec.effects.is_empty() { "none" } else { &spec.effects }),
            &format!("safe inline-assembly boundary #[asm] (effects: {}); operands are integers only (nothing pointing to memory, no #[secret] values)", if spec.effects.is_empty() { "none" } else { &spec.effects }),
        );
        format!("/* {} */\nstatic inline FASCON_MAYBE_UNUSED {} {}({}) {{\n{}}}\n", c, rc, name, params, body)
    }

    /// catch_fault の区間の中から（推移的に）呼ばれうる関数 / the functions that may be called (transitively) from inside catch_fault
    pub(super) fn compute_propagate(&self) -> HashSet<usize> {
        let mut set: HashSet<usize> = HashSet::new();
        if self.s.catch_sites.is_empty() {
            return set;
        }
        let mut work: Vec<usize> = Vec::new();
        for it in &self.s.prog.items {
            let Item::Fn(fd) = it else { continue };
            crate::sema::walk_block(&fd.body, &mut |x: &Expr| {
                if let ExprKind::CatchFault(b) = &x.kind {
                    crate::sema::walk_block(b, &mut |y: &Expr| {
                        match self.s.calls.get(&y.id) {
                            Some(CallKind::User(fi)) => work.push(*fi),
                            Some(CallKind::Indirect) => {
                                if let Some(c) = self.s.indirect_cands.get(&y.id) {
                                    work.extend(c.iter().copied());
                                }
                            }
                            _ => {}
                        }
                    });
                }
            });
        }
        while let Some(fi) = work.pop() {
            let f = &self.s.t.fns[fi];
            if f.is_main || f.extern_c == Some(false) || f.asm.is_some() || f.syscall.is_some() || !set.insert(fi) {
                continue;
            }
            work.extend(f.callees.iter().copied());
        }
        set
    }

    /// generic-os の共有アリーナ（Per-CPU マガジンと RCU の遅延回収を使う） / a generic-os shared arena (per-CPU magazines and
    /// RCU-deferred reclamation)
    pub(super) fn mag_arena(&self, a: usize) -> bool {
        let x = &self.s.t.arenas[a];
        self.o.profile == crate::target::Profile::GenericOs && x.shared && !x.bump && x.task_stack.is_none() && !x.dma
    }

    /// 生成したアリーナの C をマガジン版に書き換える: 置き場所（仮想番地の予約）・確保・解放・取り出し
    /// rewrite a generated arena into the magazine version: placement (VA reservation), alloc, free and remove
    pub(super) fn gen_mag_arena(&mut self, ai: usize, text: String) -> String {
        let a = self.s.t.arenas[ai].clone();
        let n = a.name.clone();
        let et = self.cty(&a.elem);
        let id = self.id_name(ai);
        let nd = self.s.t.needs_drop(&a.elem);
        let drop = if nd { self.drop_code(&a.elem, "(*p)") } else { String::new() };
        // 仮想番地の並び: 前の共有アリーナの後ろ（2 MiB 単位） / VA layout: after the previous shared arena (2 MiB units)
        let prev = (0..ai).rev().find(|&b| self.mag_arena(b)).map(|b| self.s.t.arenas[b].name.clone());
        let off = match prev {
            Some(p) => format!("(ARENA_{p}_VA_OFF + F20_ROUND_2M(sizeof(f20_arena_t({p}))))", p = p),
            None => "UINT64_C(0)".to_string(),
        };
        let storage_old = format!("static f20_arena_t({n}) arena_{n} F20_ARENA_STORAGE(f20_arena_t({n}));", n = n);
        let c1 = self.c(
            "generic-os: 表は最大容量ぶんの仮想番地を固定で予約する（BSP は未マップのまま置き、next_unused が 2 MiB を跨ぐときだけ写す）。番地は定数なので走査の基底の計算に間接参照は増えない",
            "generic-os: the table reserves virtual addresses for its full capacity (the BSP leaves them unmapped and maps 2 MiB only when next_unused crosses it); the address is a constant, so scans gain no indirection",
        );
        let storage_new = format!(
            "/* {c1} */\n#define ARENA_{n}_VA_OFF {off}\n#if defined(FASCON2_GENOS_VA)\n#define arena_{n} (*(f20_arena_t({n}) *)F20_ARENA_VA(ARENA_{n}_VA_OFF))\n#else\nstatic f20_arena_t({n}) arena_{n} F20_ARENA_STORAGE(f20_arena_t({n}));\n#endif\nstatic f20_magd_t arena_{n}_magd;\nstatic FASCON_MAYBE_UNUSED void arena_{n}_mag_init(void) {{\n    f20_magd_t *d = &arena_{n}_magd;\n    d->st = &arena_{n}.st;\n    d->gen = arena_{n}.gen;\n    d->link = arena_{n}.link;\n    d->live = arena_{n}.live;\n    d->cap = ARENA_{n}_CAP;\n    d->K = ARENA_{n}_K;\n    d->base = (uint8_t *)&arena_{n};\n    d->slot_off = (uint64_t)((uint8_t *)&arena_{n}.slot[0] - (uint8_t *)&arena_{n});\n    d->slot_size = sizeof(arena_{n}.slot[0]);\n    d->mapped = F20_ROUND_2M(d->slot_off);\n    fascon_plat_arena_grow(d->base, d->mapped); /* {c2} */\n    fascon_plat_arena_grow((uint8_t *)&arena_{n}.slot[F20_SENTINEL(ARENA_{n}_K)], sizeof(arena_{n}.slot[0])); /* {c3} */\n}}",
            c1 = c1,
            n = n,
            off = off,
            c2 = self.c("管理情報（st・live・gen・link）", "the bookkeeping (st, live, gen, link)"),
            c3 = self.c("番兵スロット（証明できない書き込みの逸らし先）", "the sentinel slot (where unproven writes are diverted)"),
        );
        let mut out = text.replacen(&storage_old, &storage_new, 1);
        // 確保 / alloc
        let fd = if nd { format!("    if (id == 0u) {{ {et} *p = ({et} *)v; {d} }}\n", et = et, d = drop) } else { String::new() };
        let alloc = format!(
            "static inline FASCON_MAYBE_UNUSED {id} arena_{n}_alloc(const {et} *v) {{\n    const f20_id_t id = f20_mag_acquire(&arena_{n}_magd); /* {c} */\n    if (id != 0u) {{\n        const uint32_t i = F20_ID_INDEX(id, ARENA_{n}_K);\n        arena_{n}.slot[i].v = *v;\n        f20_mag_publish(&arena_{n}_magd, i); /* {p} */\n    }}\n{fd}    return id; /* 0 = None */\n}}\n",
            id = id,
            n = n,
            et = et,
            fd = fd,
            c = self.c("自分のコアのマガジンから（ロックなし）", "from this core's magazine (no lock)"),
            p = self.c("値を書いてから生存にする（release）", "made live after the value is written (release)"),
        );
        out = replace_fn(&out, &format!("static inline FASCON_MAYBE_UNUSED {} arena_{}_alloc(", id, n), &alloc);
        // 解放（猶予期間の後で中身を解放）と取り出し（猶予期間を待ってから移動） / free (contents dropped after the grace
        // period) and remove (moves out after waiting for the grace period)
        let free = format!(
            "/* {c0} */\nstatic void arena_{n}_reclaim(uintptr_t i) {{\n    {et} *p = &arena_{n}.slot[i].v;\n{d}    __builtin_memset(p, 0, sizeof *p);\n    f20_mag_release(&arena_{n}_magd, (uint32_t)i);\n}}\nstatic inline FASCON_MAYBE_UNUSED bool arena_{n}_free({id} id) {{\n    if (arena_{n}_get(id) == NULL) return false;\n    const uint32_t i = F20_ID_INDEX(id, ARENA_{n}_K);\n    if (!f20_mag_retire(&arena_{n}_magd, i)) return false; /* {c1} */\n    fascon_rcu_defer(arena_{n}_reclaim, (uintptr_t)i); /* {c2} */\n    return true;\n}}\n",
            c0 = self.c("RCU の猶予期間の後: 中身の解放 → 0 埋め → 世代 +1 → マガジンへ", "after the RCU grace period: drop → zero → generation + 1 → back to a magazine"),
            n = n,
            et = et,
            id = id,
            d = if nd { format!("    {}\n", drop) } else { String::new() },
            c1 = self.c("LIVE → PENDING（新しいルックアップはもう通らない）", "LIVE → PENDING (new lookups fail from now on)"),
            c2 = self.c("読み手が抜けるまで中身は残る", "the contents stay until the readers have left"),
        );
        out = replace_fn(&out, &format!("static inline FASCON_MAYBE_UNUSED bool arena_{}_free(", n), &free);
        let remove = format!(
            "static void arena_{n}_reclaim_moved(uintptr_t i) {{\n    __builtin_memset(&arena_{n}.slot[i].v, 0, sizeof arena_{n}.slot[i].v);\n    f20_mag_release(&arena_{n}_magd, (uint32_t)i);\n}}\nstatic inline FASCON_MAYBE_UNUSED bool arena_{n}_remove({id} id, {et} *out) {{\n    {et} *p = arena_{n}_get(id);\n    if (p == NULL) return false;\n    const uint32_t i = F20_ID_INDEX(id, ARENA_{n}_K);\n    if (!f20_mag_retire(&arena_{n}_magd, i)) return false;\n    fascon_rcu_synchronize(); /* {c} */\n    *out = *p;\n    arena_{n}_reclaim_moved((uintptr_t)i);\n    return true;\n}}\n",
            n = n,
            id = id,
            et = et,
            c = self.c("所有権ごと取り出す前に読み手が抜けるのを待つ", "wait for the readers to leave before moving the value out"),
        );
        out = replace_fn(&out, &format!("static inline FASCON_MAYBE_UNUSED bool arena_{}_remove(", n), &remove);
        out
    }

    /// プロセス表の隠れ列: cpu_mask（そのプロセスのタスクが走っているコア）とアドレス空間。free でアドレス空間を畳む
    /// the hidden columns of a process table: cpu_mask (the cores running the process's tasks) and the address space; free
    /// tears the address space down
    pub(super) fn gen_process_cols(&mut self, ai: usize, text: String) -> String {
        let n = self.s.t.arenas[ai].name.clone();
        let c = self.c(
            "プロセス表の隠れ列（generic-os）: cpu_mask = いまこのプロセスを走らせているコアのビット（スケジューラが on_cpu / off_cpu で立てる）、aspace = ページの所有権の表（PTE の写しの元）",
            "hidden columns of a process table (generic-os): cpu_mask = bits of the cores running this process now (set by the scheduler with on_cpu / off_cpu), aspace = the page ownership table (the source of the PTEs)",
        );
        let cols = format!(
            "/* {c} */\nstatic uint64_t arena_{n}_cpu_mask[F20_SLOTS(ARENA_{n}_K) + 1u] __attribute__((aligned(F20_DESTRUCTIVE_SIZE)));\nstatic f20_aspace_t arena_{n}_aspace[F20_SLOTS(ARENA_{n}_K) + 1u];\n",
            c = c,
            n = n
        );
        // 宣言（get の前に置く必要は無い。free の中で使う） / the declarations (used inside free)
        let anchor = format!("static inline FASCON_MAYBE_UNUSED bool arena_{}_free(", n);
        let mut out = match text.find(&anchor) {
            Some(i) => format!("{}{}{}", &text[..i], cols, &text[i..]),
            None => format!("{}{}", text, cols),
        };
        // free: アドレス空間を畳み（own のページは解放、共有のページは参照を 1 つ減らす）、cpu_mask を 0 に
        // free: tear the address space down (own pages freed, shared pages lose one reference), cpu_mask back to 0
        let needle = format!("    if (p == NULL) return false;\n");
        if let Some(fi) = out.find(&anchor) {
            if let Some(rel) = out[fi..].find(&needle) {
                let at = fi + rel + needle.len();
                let ins = format!(
                    "    {{ const uint32_t i_ = F20_ID_INDEX(id, ARENA_{n}_K); f20_aspace_drop(&arena_{n}_aspace[i_], (uint64_t)i_ + 1u); __atomic_store_n(&arena_{n}_cpu_mask[i_], 0u, __ATOMIC_RELEASE); }} /* {c} */\n",
                    n = n,
                    c = self.c("アドレス空間を畳む", "tear down the address space")
                );
                out.insert_str(at, &ins);
            }
        }
        out
    }
}

// ───────────── Cell 理論（spe_arena）・光（photonic_arena）・量子（quantum_arena）の C（2026-12） ─────────────
// ───────────── C for the Cell-theory (spe_arena), photonic (photonic_arena) and quantum (quantum_arena) extensions ─────────────

/// 1 つの spe_arena のローカルストアのレーン（仮想 SPE）の数: 8 本（Cell の SPE の数）か、合わせて 64 MiB に収まる数
/// the local-store lanes (virtual SPEs) of one spe_arena: 8 (the SPEs of a Cell), or as many as fit in 64 MiB
pub fn spe_lanes(local_store: u64) -> u64 {
    ((64u64 << 20) / local_store.max(1)).clamp(1, 8)
}

impl<'a, 'p> Cg<'a, 'p> {
    /// spe_arena / photonic_arena / quantum_arena の実行層の C: (アリーナの節に置く部分, 関数の宣言のあとに置く部分 = DMA の踏み台)
    /// the runtime C of spe_arena / photonic_arena / quantum_arena: (the part for the arena section, the part placed after
    /// the function prototypes = the DMA trampolines)
    pub(super) fn gen_accel_arenas(&mut self) -> (String, String) {
        let mut out = String::new();
        let mut tail = String::new();
        let n_arenas = self.s.t.arenas.len();
        // ── spe_arena ──
        let spes: Vec<usize> = (0..n_arenas).filter(|&a| self.s.t.arenas[a].spe).collect();
        // --target cluster: カーネルの表の行（DMA の踏み台・表・チャンクのバイト数・ローカルストア・並びの形・名前）
        // --target cluster: rows of the kernel table (DMA trampoline, table, chunk bytes, local store, layout, name)
        let mut cluster_rows: Vec<String> = Vec::new();
        for (si, &ai) in spes.iter().enumerate() {
            let n = self.s.t.arenas[ai].name.clone();
            let id = self.id_name(ai);
            let ls = self.s.t.arenas[ai].local_store;
            let lanes = spe_lanes(ls);
            let elem = self.s.t.arenas[ai].elem.clone();
            let ect = self.cty(&elem);
            let mk = if self.o.profile.id64() { format!("F20_ID_MAKE(arena_{n}.gen[i], i, ARENA_{n}_K)", n = n) } else { format!("((uint32_t)arena_{n}.gen[i] << ARENA_{n}_K) | i", n = n) };
            let c1 = self.c(
                &format!("spe_arena {n}: Cell の SPE へ DMA の形で貸し出すチャンクの表（メインメモリ）。#[local_store({ls})] のローカルストアを {lanes} 本（仮想 SPE のレーン）、128 バイト境界の静的な配列として持つ。fly[i] = 0 なら PPE（管理コア）がスロットを持つ、それ以外は SPE へ出した dispatch の番号", n = n, ls = ls, lanes = lanes),
                &format!("spe_arena {n}: the table of chunks (main memory) lent to Cell SPEs in the DMA model. {lanes} local stores of #[local_store({ls})] (the lanes of the virtual SPEs) are static 128-byte-aligned arrays. fly[i] = 0 means the PPE (management core) owns the slot, otherwise it is the number of the dispatch that sent it to an SPE", n = n, ls = ls, lanes = lanes),
            );
            let c2 = self.c(
                "仮想 SPE へ出す: ハンドルを番号付きの引換券 [番号 32 | 添字 32] に替える。dma_fn はローカルストアへの DMA を含む踏み台、direct_fn は --spe=off とスタブでメインメモリの上で直接走らせる関数",
                "dispatch to a virtual SPE: the handle becomes a numbered ticket [number 32 | index 32]. dma_fn is the trampoline with the DMA into a local store, direct_fn runs directly in main memory under --spe=off and on stubs",
            );
            let c3 = self.c(
                "回収: 番号が合い、仕事が終わっていればハンドルを作り直して返す（wait = 1 なら終わるまで待つ）。古い・2 度目の引換券は 0（None）",
                "reclaim: when the number matches and the work is done, rebuild and return the handle (wait = 1 waits until done); a stale or second ticket gives 0 (None)",
            );
            let _ = write!(
                out,
                "/* {c1} */\n#define ARENA_{n}_SPE_ID {si}u\n#define ARENA_{n}_LS {ls}u\n#define ARENA_{n}_SPE_LANES {lanes}u\n_Static_assert(sizeof({ect}) <= ARENA_{n}_LS, \"one chunk of the spe_arena {n} fits in its local store (F2710)\");\nstatic uint32_t arena_{n}_spe_seq;\nstatic uint32_t arena_{n}_spe_fly[F20_SLOTS(ARENA_{n}_K) + 1u];\nstatic uint64_t arena_{n}_spe_tok[F20_SLOTS(ARENA_{n}_K) + 1u];\nstatic FASCON_MAYBE_UNUSED volatile uint32_t arena_{n}_ls_busy;\nstatic FASCON_MAYBE_UNUSED F20_ALIGN128 uint8_t arena_{n}_ls[ARENA_{n}_SPE_LANES][ARENA_{n}_LS];\n\
/* {c2} */\nstatic FASCON_MAYBE_UNUSED uint64_t arena_{n}_sdispatch(void (*dma_fn)(void *, uint64_t), void (*direct_fn)(void *, uint64_t), uint64_t arg, {id} h) {{\n    {ect} *p = arena_{n}_get(h);\n    if (FASCON_UNLIKELY(p == NULL)) fascon_plat_kernel_panic(FASCON_PANIC_SPE, \"spe_arena {n}: dispatch with a stale SpeBuf\");\n    const uint32_t i = F20_ID_INDEX(h, ARENA_{n}_K);\n    uint32_t seq = arena_{n}_spe_seq + 1u;\n    if (seq == 0u) seq = 1u;\n    arena_{n}_spe_seq = seq;\n    arena_{n}_spe_fly[i] = seq;\n    arena_{n}_spe_tok[i] = f20_spe_dispatch(ARENA_{n}_SPE_ID, i, dma_fn, direct_fn, (void *)p, sizeof *p, arg);\n    return ((uint64_t)seq << 32) | (uint64_t)i;\n}}\n\
/* {c3} */\nstatic FASCON_MAYBE_UNUSED {id} arena_{n}_sreclaim(uint64_t f, int wait) {{\n    const uint32_t i = (uint32_t)f, seq = (uint32_t)(f >> 32);\n    if (i >= F20_SLOTS(ARENA_{n}_K) || seq == 0u || arena_{n}_spe_fly[i] != seq) return 0u;\n    if (wait) {{\n        f20_spe_wait(arena_{n}_spe_tok[i]);\n    }} else if (!f20_spe_poll(arena_{n}_spe_tok[i])) {{\n        return 0u;\n    }}\n    arena_{n}_spe_fly[i] = 0u;\n    return ({id})({mk});\n}}\n\n",
                c1 = c1, c2 = c2, c3 = c3, n = n, id = id, mk = mk, si = si, ls = ls, lanes = lanes, ect = ect
            );
            // カーネルごとの DMA の踏み台（この表へ出すものだけ） / one DMA trampoline per kernel (only those sent to this table)
            let mut kernels: Vec<usize> = self.s.methods.values().filter_map(|k| match k {
                crate::sema::MethodKind::SpeDispatch(a, fi) if *a == ai && *fi != usize::MAX => Some(*fi),
                _ => None,
            }).collect();
            kernels.sort_unstable();
            kernels.dedup();
            for fi in kernels {
                let kname = self.fn_c_names.get(&fi).cloned().unwrap_or_else(|| self.s.t.fns[fi].name.clone());
                let fname = self.s.t.fns[fi].name.clone();
                let argc = match self.s.t.fns[fi].params.get(1).map(|p| p.ty.clone()) {
                    Some(Ty::Float(FloatTy::F64)) => ", f20_f64_from_bits(arg)".to_string(),
                    Some(Ty::Float(FloatTy::F32)) => ", f20_f32_from_bits((uint32_t)arg)".to_string(),
                    Some(t) => format!(", ({})arg", self.cty(&t)),
                    None => String::new(),
                };
                let unused = if argc.is_empty() { "    (void)arg;\n" } else { "" };
                let c4 = self.c(
                    &format!("仮想 SPE の上の `{f}`: ローカルストアのレーンを 1 本取り、チャンクを DMA で写し（get）、カーネルを restrict のポインタで走らせ、DMA で書き戻す（put）。レーンが空いていなければメインメモリの上で走らせる（同じ結果）", f = fname),
                    &format!("`{f}` on a virtual SPE: take a local-store lane, copy the chunk in by DMA (get), run the kernel on a restrict pointer and write it back by DMA (put); with no free lane it runs in main memory (the same result)", f = fname),
                );
                let _ = write!(
                    tail,
                    "/* {c4} */\nstatic void fsc_spe_dma_{n}_{k}(void *main_mem, uint64_t arg) {{\n{unused}    const uint32_t lane = f20_spe_lane_take(&arena_{n}_ls_busy, ARENA_{n}_SPE_LANES);\n    if (lane < ARENA_{n}_SPE_LANES) {{\n        void *ls = (void *)arena_{n}_ls[lane];\n        f20_spe_dma(ls, main_mem, sizeof({ect}));\n        {kname}(({ect} *)ls{argc});\n        f20_spe_dma(main_mem, ls, sizeof({ect}));\n        f20_spe_lane_give(&arena_{n}_ls_busy, lane);\n    }} else {{\n        {kname}(({ect} *)main_mem{argc});\n    }}\n}}\nstatic void fsc_spe_direct_{n}_{k}(void *main_mem, uint64_t arg) {{\n{unused}    {kname}(({ect} *)main_mem{argc});\n}}\n\n",
                    c4 = c4, n = n, k = fname, kname = kname, ect = ect, argc = argc, unused = unused
                );
                if self.o.cluster {
                    // #[wire] のチャンクはバイト順の決まったバイト列（違う CPU のノードへもそのまま送れる）。ほかの POD は
                    // この CPU の並び（同じ ABI のノードだけ） / a #[wire] chunk is a byte string with a fixed byte order
                    // (it can go to nodes of another CPU as it is); other POD uses this CPU's layout (nodes of the same ABI only)
                    let layout = match &elem {
                        Ty::Struct(s) => match self.s.t.structs[*s].wire {
                            Some(false) => "FASCON_SPE_LAYOUT_WIRE_LE",
                            Some(true) => "FASCON_SPE_LAYOUT_WIRE_BE",
                            None => "FASCON_SPE_LAYOUT_NATIVE",
                        },
                        _ => "FASCON_SPE_LAYOUT_NATIVE",
                    };
                    cluster_rows.push(format!("    {{ fsc_spe_dma_{n}_{k}, ARENA_{n}_SPE_ID, (uint32_t)sizeof({ect}), ARENA_{n}_LS, {layout}, \"{n}.{k}\" }},", n = n, k = fname, ect = ect, layout = layout));
                }
            }
        }
        // --target cluster: このプログラムの DMA の踏み台の表（どのプロセスでも同じ順）。ノードは受け取ったタイルをこの表の
        // 番号で走らせ、ネットワークを通ったポインタは決して呼ばない（2026-12） / --target cluster: the table of this
        // program's DMA trampolines (the same order in every process). A node runs a tile it receives by its number in this
        // table and never calls a pointer that came over the network (December 2026)
        if self.o.cluster && !spes.is_empty() {
            let c5 = self.c(
                "--target cluster のカーネルの表: 計算ノード（同じプログラムの別のプロセス・別の機械）は、タイルに付いた番号でこの表を引いて DMA の踏み台を走らせる。番号の外はノードが拒む。転送は fascon_plat_spe_* の層（PC の複数プロセスの模擬か FASCON_SPE_LIB のプラグイン）が受け持つ",
                "the --target cluster kernel table: compute nodes (other processes or machines running the same program) look a tile's number up here and run that DMA trampoline; numbers outside the table are refused by the node. Transfers belong to the fascon_plat_spe_* layer (the PC multi-process simulation or a FASCON_SPE_LIB plugin)",
            );
            let count = cluster_rows.len();
            let rows = if cluster_rows.is_empty() { "    { NULL, 0u, 0u, 0u, FASCON_SPE_LAYOUT_NATIVE, \"\" },".to_string() } else { cluster_rows.join("\n") };
            let _ = write!(tail, "/* {c5} */\nconst f20_spe_kernel_t fascon_spe_kernel_table[] = {{\n{rows}\n}};\nconst uint32_t fascon_spe_kernel_count = {count}u;\n\n", c5 = c5, rows = rows, count = count);
        }
        // ── photonic_arena / quantum_arena ──
        let accels: Vec<usize> = (0..n_arenas).filter(|&a| self.s.t.arenas[a].accel()).collect();
        let (mut opt_i, mut qtm_i) = (0u32, 0u32);
        for &ai in &accels {
            let n = self.s.t.arenas[ai].name.clone();
            let id = self.id_name(ai);
            let photonic = self.s.t.arenas[ai].photonic;
            let (kw, dom, hooks, idx) = if photonic {
                opt_i += 1;
                ("photonic_arena", "FASCON_ACCEL_DOMAIN_PHOTONIC", "F20_OPT_HOOKS", opt_i - 1)
            } else {
                qtm_i += 1;
                ("quantum_arena", "FASCON_ACCEL_DOMAIN_QUANTUM", "F20_QTM_HOOKS", qtm_i - 1)
            };
            let (spe_id, ls, lanes) = match self.s.t.arenas[ai].bind_spe {
                Some(s) => {
                    let sn = self.s.t.arenas[s].name.clone();
                    let ls = self.s.t.arenas[s].local_store;
                    (format!("ARENA_{}_SPE_ID", sn), ls, spe_lanes(ls))
                }
                None => ("FASCON_ACCEL_NO_SPE".to_string(), 0, 0),
            };
            let tile = u8::from(self.s.t.arenas[ai].bind_spe.is_some() && self.s.t.arenas[ai].bind_static);
            let (noun_ja, noun_en, self_panic) = if photonic { ("光モード", "optical mode", "FASCON_PANIC_PHOTONIC_SELF") } else { ("量子ビット", "qubit", "FASCON_PANIC_QUANTUM_SELF") };
            let c1 = self.c(
                &format!("{kw} {n}: 共通プラグイン ABI（fascon_accel_abi.h）の表。チャネル（{noun_ja}）の空きの表・コマンドの列・バッチ実行の仕事の表は静的な配列。スロットの値は [本数 32 | 先頭のチャネル 32]。bind_spe: {spe}（ローカルストア {ls} バイト × {lanes} レーン）", kw = kw, n = n, noun_ja = noun_ja, spe = spe_id, ls = ls, lanes = lanes),
                &format!("{kw} {n}: a table on the common plugin ABI (fascon_accel_abi.h). The free table of channels ({noun_en}s), the command queue and the job table of batch runs are static arrays; a slot holds [count 32 | first channel 32]. bind_spe: {spe} (local store {ls} bytes x {lanes} lanes)", kw = kw, n = n, noun_en = noun_en, spe = spe_id, ls = ls, lanes = lanes),
            );
            let c2 = self.c(
                "確保: 空きの表から連続した count 本のチャネルを取り、スロットを取る（どちらかが無ければ 0 = None）",
                "alloc: take count contiguous channels from the free table and a slot (0 = None when either is missing)",
            );
            let c3 = self.c(
                "生きたハンドルの先頭のチャネル（本数も確かめる）。移動検査があるので古いハンドルは来ないが、来たら止める",
                "the first channel of a live handle (the count is checked too); the move checker keeps stale handles out, and one that arrives anyway stops here",
            );
            let c4 = self.c(
                &format!("素子・ゲート: チャネルは &mut で借りるだけ。コマンドの列に積むだけで、装置へはまとめて送る。光バス・レジスタの添字は範囲の中（外ならパニック 0x000C）、2 つの添字は別（同じならパニック {}）", if photonic { "0x0015" } else { "0x0016" }),
                &format!("elements and gates: channels are only borrowed with &mut; an operation only goes into the command queue and reaches the device in a batch. Bus / register indices stay in range (panic 0x000C otherwise) and two indices differ (panic {} when equal)", if photonic { "0x0015" } else { "0x0016" }),
            );
            let c5 = self.c(
                "読み出し（測定・検出・ホモダイン）: 列を送って値を読み、チャネルを返してスロットも返す（ハンドルはここで消える）",
                "reads (measure, detect, homodyne): send the queue, read the value, give the channels back and free the slot (the handle ends here)",
            );
            let c6 = self.c(
                &format!("返す（{}）: 読まずに |0> / 真空へ戻して返し、スロットを返す（測定・検出も返却もされずに有効範囲を出たハンドルもここへ来る: {}）", if photonic { "quench" } else { "reset" }, if photonic { "F2724" } else { "F2734" }),
                &format!("give back ({}): return the channels in |0> / the vacuum without reading them and free the slot (handles that leave their scope without a read or a release come here too: {})", if photonic { "quench" } else { "reset" }, if photonic { "F2724" } else { "F2734" }),
            );
            let c7 = self.c(
                "バッチ実行（登録した回路・メッシュ）: 表の j = (番号 - 1) % JOBS 番を使い、前の仕事がまだなら待ってから使う。完了の確認は何度聞いても同じ答え",
                "a batch run (a registered circuit / mesh): entry j = (number - 1) % JOBS is used after the previous job there is done; asking for completion again gives the same answer",
            );
            let reads = if photonic {
                format!("static FASCON_MAYBE_UNUSED uint32_t arena_{n}_detect({id} m) {{\n    const uint32_t ch = arena_{n}_qdev(m, 1u);\n    const double v = f20_accel_read(&arena_{n}_acc, FASCON_ACCEL_OP_DETECT, ch, 0.0);\n    (void)arena_{n}_free(m);\n    return v > 0.0 ? (uint32_t)(v + 0.5) : 0u;\n}}\nstatic FASCON_MAYBE_UNUSED double arena_{n}_homodyne({id} m, double theta) {{\n    const uint32_t ch = arena_{n}_qdev(m, 1u);\n    const double v = f20_accel_read(&arena_{n}_acc, FASCON_ACCEL_OP_HOMODYNE, ch, theta);\n    (void)arena_{n}_free(m);\n    return v;\n}}\nstatic FASCON_MAYBE_UNUSED uint64_t arena_{n}_detect_bus({id} b, uint32_t count) {{\n    const uint32_t base = arena_{n}_qdev(b, count);\n    const uint64_t bits = f20_accel_read_bus(&arena_{n}_acc, FASCON_ACCEL_OP_DETECT, base, count);\n    (void)arena_{n}_free(b);\n    return bits;\n}}\n", n = n, id = id)
            } else {
                format!("static FASCON_MAYBE_UNUSED uint8_t arena_{n}_measure({id} q) {{\n    const uint32_t ch = arena_{n}_qdev(q, 1u);\n    const double v = f20_accel_read(&arena_{n}_acc, FASCON_ACCEL_OP_MEASURE, ch, 0.0);\n    (void)arena_{n}_free(q);\n    return (uint8_t)(v > 0.5);\n}}\nstatic FASCON_MAYBE_UNUSED uint64_t arena_{n}_measure_reg({id} r, uint32_t count) {{\n    const uint32_t base = arena_{n}_qdev(r, count);\n    const uint64_t bits = f20_accel_read_bus(&arena_{n}_acc, FASCON_ACCEL_OP_MEASURE, base, count);\n    (void)arena_{n}_free(r);\n    return bits;\n}}\n", n = n, id = id)
            };
            let _ = write!(
                out,
                "/* {c1} */\n#define ARENA_{n}_ACC_ID {idx}u\n#define ARENA_{n}_ACC_JOBS 64u\nstatic uint64_t arena_{n}_acc_map[(ARENA_{n}_CAP + 63u) / 64u];\nstatic F20AccelQueue arena_{n}_acc_q;\nstatic uint32_t arena_{n}_acc_seq;\nstatic uint32_t arena_{n}_acc_jseq[ARENA_{n}_ACC_JOBS];\nstatic uint64_t arena_{n}_acc_jtok[ARENA_{n}_ACC_JOBS];\nstatic F20AccelArena arena_{n}_acc = {{ {hooks}, &arena_{n}_acc_q, arena_{n}_acc_map, ARENA_{n}_CAP, ARENA_{n}_ACC_ID, (uint16_t){dom}, (uint16_t)({spe}), {ls}u, {lanes}u, 0u, 0u, {tile}u }};\n#define arena_{n}_qpu_used (arena_{n}_acc.used)\n\
/* {c2} */\nstatic FASCON_MAYBE_UNUSED {id} arena_{n}_qalloc(uint32_t count) {{\n    const uint32_t base = f20_accel_alloc(&arena_{n}_acc, count);\n    if (base == FASCON_ACCEL_NONE) return 0u;\n    const uint64_t none = 0u;\n    const {id} q = arena_{n}_alloc(&none);\n    if (q == 0u) {{\n        f20_accel_release(&arena_{n}_acc, base, count);\n        return 0u;\n    }}\n    *arena_{n}_get(q) = ((uint64_t)count << 32) | (uint64_t)base;\n    return q;\n}}\n\
/* {c3} */\nstatic inline FASCON_MAYBE_UNUSED uint32_t arena_{n}_qdev({id} q, uint32_t count) {{\n    const uint64_t *p = arena_{n}_get(q);\n    if (FASCON_UNLIKELY(p == NULL || (uint32_t)(*p >> 32) != count)) fascon_plat_kernel_panic(FASCON_PANIC_ACCEL, \"{kw} {n}: a stale handle\");\n    return (uint32_t)*p;\n}}\n\
/* {c4} */\nstatic FASCON_MAYBE_UNUSED void arena_{n}_op1(uint32_t op, {id} q, double p0, double p1, double p2) {{\n    f20_accel_op1(&arena_{n}_acc, op, arena_{n}_qdev(q, 1u), p0, p1, p2);\n}}\nstatic FASCON_MAYBE_UNUSED void arena_{n}_op2(uint32_t op, {id} q0, {id} q1, double p0, double p1, double p2) {{\n    const uint32_t c0 = arena_{n}_qdev(q0, 1u), c1 = arena_{n}_qdev(q1, 1u);\n    if (FASCON_UNLIKELY(c0 == c1)) fascon_plat_kernel_panic(FASCON_PANIC_ACCEL, \"{kw} {n}: a two-channel operation on a single channel\");\n    f20_accel_op2(&arena_{n}_acc, op, c0, c1, p0, p1, p2);\n}}\nstatic FASCON_MAYBE_UNUSED void arena_{n}_op1_at(uint32_t op, {id} r, uint32_t count, uint64_t i, double p0, double p1, double p2) {{\n    const uint32_t base = arena_{n}_qdev(r, count);\n    if (FASCON_UNLIKELY(i >= (uint64_t)count)) fascon_plat_kernel_panic(FASCON_PANIC_BOUNDS, \"{kw} {n}: a channel index outside the bus / register\");\n    f20_accel_op1(&arena_{n}_acc, op, base + (uint32_t)i, p0, p1, p2);\n}}\nstatic FASCON_MAYBE_UNUSED void arena_{n}_op2_at(uint32_t op, {id} r, uint32_t count, uint64_t i, uint64_t j, double p0, double p1, double p2) {{\n    const uint32_t base = arena_{n}_qdev(r, count);\n    if (FASCON_UNLIKELY(i >= (uint64_t)count || j >= (uint64_t)count)) fascon_plat_kernel_panic(FASCON_PANIC_BOUNDS, \"{kw} {n}: a channel index outside the bus / register\");\n    if (FASCON_UNLIKELY(i == j)) fascon_plat_kernel_panic({self_panic}, \"{kw} {n}: the two channels of the operation are the same\");\n    f20_accel_op2(&arena_{n}_acc, op, base + (uint32_t)i, base + (uint32_t)j, p0, p1, p2);\n}}\n\
/* {c5} */\n{reads}\
/* {c6} */\nstatic FASCON_MAYBE_UNUSED void arena_{n}_qreset({id} q) {{\n    const uint64_t *p = arena_{n}_get(q);\n    if (p == NULL) return;\n    const uint32_t base = (uint32_t)*p, count = (uint32_t)(*p >> 32);\n    f20_accel_release(&arena_{n}_acc, base, count);\n    (void)arena_{n}_free(q);\n}}\nstatic FASCON_MAYBE_UNUSED void arena_{n}_qreset_reg({id} r, uint32_t count) {{\n    (void)count;\n    arena_{n}_qreset(r);\n}}\n\
/* {c7} */\nstatic FASCON_MAYBE_UNUSED uint64_t arena_{n}_qdispatch(uint32_t kernel, uint32_t batch) {{\n    uint32_t seq = arena_{n}_acc_seq + 1u;\n    if (seq == 0u) seq = 1u;\n    arena_{n}_acc_seq = seq;\n    const uint32_t j = (seq - 1u) % ARENA_{n}_ACC_JOBS;\n    if (arena_{n}_acc_jseq[j] != 0u) f20_accel_wait(&arena_{n}_acc, arena_{n}_acc_jtok[j]);\n    arena_{n}_acc_jseq[j] = seq;\n    arena_{n}_acc_jtok[j] = f20_accel_dispatch(&arena_{n}_acc, kernel, batch);\n    return ((uint64_t)seq << 32) | (uint64_t)j;\n}}\nstatic FASCON_MAYBE_UNUSED bool arena_{n}_qreclaim(uint64_t f, int wait) {{\n    const uint32_t j = (uint32_t)f, seq = (uint32_t)(f >> 32);\n    if (j >= ARENA_{n}_ACC_JOBS || seq == 0u || arena_{n}_acc_jseq[j] != seq) return true;\n    if (wait) {{\n        f20_accel_wait(&arena_{n}_acc, arena_{n}_acc_jtok[j]);\n        return true;\n    }}\n    return f20_accel_poll(&arena_{n}_acc, arena_{n}_acc_jtok[j]) != 0;\n}}\nstatic FASCON_MAYBE_UNUSED void arena_{n}_bind_spe(void) {{\n    f20_accel_bind(&arena_{n}_acc);\n}}\n\n",
                c1 = c1, c2 = c2, c3 = c3, c4 = c4, c5 = c5, c6 = c6, c7 = c7, n = n, id = id, idx = idx, hooks = hooks, dom = dom, spe = spe_id, ls = ls, lanes = lanes, tile = tile, kw = kw, self_panic = self_panic, reads = reads
            );
        }
        if !accels.is_empty() {
            let c1 = self.c(
                "回路・メッシュの登録簿: FASCON_QUANTUM_CIRCUIT(番号) / FASCON_OPT_MESH(番号) が起動前に登録し、PC のワーカースレッドとスタブの実行がここで引く",
                "the registry of circuits and meshes: FASCON_QUANTUM_CIRCUIT(id) / FASCON_OPT_MESH(id) register before start-up; the PC worker threads and stub runs look them up here",
            );
            let _ = write!(
                out,
                "/* {c1} */\nstatic struct {{\n    uint16_t domain;\n    uint32_t id;\n    fascon_accel_kernel_fn fn;\n}} fascon__accel_kernels[FASCON2_ACCEL_KERNELS_MAX];\nstatic uint32_t fascon__accel_kernel_count;\nvoid fascon_accel_kernel_register(uint16_t domain, uint32_t kernel_id, fascon_accel_kernel_fn fn) {{\n    for (uint32_t k = 0u; k < fascon__accel_kernel_count; k++) {{\n        if (fascon__accel_kernels[k].domain == domain && fascon__accel_kernels[k].id == kernel_id) {{\n            fascon__accel_kernels[k].fn = fn;\n            return;\n        }}\n    }}\n    if (fascon__accel_kernel_count >= FASCON2_ACCEL_KERNELS_MAX) fascon_plat_kernel_panic(FASCON_PANIC_ACCEL, \"too many circuits / meshes (FASCON2_ACCEL_KERNELS_MAX)\");\n    fascon__accel_kernels[fascon__accel_kernel_count].domain = domain;\n    fascon__accel_kernels[fascon__accel_kernel_count].id = kernel_id;\n    fascon__accel_kernels[fascon__accel_kernel_count].fn = fn;\n    fascon__accel_kernel_count++;\n}}\nfascon_accel_kernel_fn fascon_accel_kernel_lookup(uint16_t domain, uint32_t kernel_id) {{\n    for (uint32_t k = 0u; k < fascon__accel_kernel_count; k++) {{\n        if (fascon__accel_kernels[k].domain == domain && fascon__accel_kernels[k].id == kernel_id) return fascon__accel_kernels[k].fn;\n    }}\n    return NULL;\n}}\n\n",
                c1 = c1
            );
        }
        (out, tail)
    }

    /// photonic_arena / quantum_arena の素子・ゲート（AccelOp）の C: `arena_<表>_op1(番号, h, p0, p1, p2)` など。糖衣と汎用の形は
    /// 同じ C になる（番号は定数、足りない実数は 0.0。厳格形の往復で同じ C）
    /// the C of a photonic_arena / quantum_arena element or gate (AccelOp): `arena_<table>_op1(number, h, p0, p1, p2)` and so
    /// on; sugar and the generic form give the same C (a constant number, missing reals are 0.0: the strict-form round trip
    /// gives the same C)
    pub(super) fn accel_op_c(&mut self, e: &Expr, a: usize, op: crate::sema::AccelOp, args: &[Expr]) -> String {
        let n = self.s.t.arenas[a].name.clone();
        let (chans, id_pos, first_param) = op.layout();
        let mut hs: Vec<String> = Vec::new();
        if op.at {
            let r = match args.first().map(|x| &x.kind) {
                Some(ExprKind::Ref { inner, .. }) => self.val(inner),
                _ => match args.first() {
                    Some(x) => self.val(x),
                    None => "0u".to_string(),
                },
            };
            let r = self.hoist_any(&Ty::QReg(a, op.width), &r);
            hs.push(r);
            for x in args.iter().skip(1).take(op.modes as usize) {
                let v = self.val(x);
                let v = self.hoist_any(&Ty::Int(IntTy::U64), &format!("(uint64_t)({})", v));
                hs.push(v);
            }
        } else {
            for x in args.iter().take(chans) {
                let v = match &x.kind {
                    ExprKind::Ref { inner, .. } => self.val(inner),
                    _ => self.val(x),
                };
                let v = self.hoist_any(&Ty::Qubit(a), &v);
                hs.push(v);
            }
        }
        let idc = match (op.id, id_pos) {
            (Some(v), _) => format!("{}u", v),
            (None, Some(p)) => match args.get(p) {
                Some(x) => {
                    let v = self.val(x);
                    let v = self.hoist_any(&Ty::Int(IntTy::U32), &format!("(uint32_t)({})", v));
                    v
                }
                None => "0u".to_string(),
            },
            (None, None) => "0u".to_string(),
        };
        let mut ps: Vec<String> = Vec::new();
        for k in 0..3usize {
            if k < op.nparams as usize {
                match args.get(first_param + k) {
                    Some(x) => {
                        let v = self.val(x);
                        ps.push(format!("(double)({})", v));
                    }
                    None => ps.push("(double)(0.0)".to_string()),
                }
            } else {
                ps.push("(double)(0.0)".to_string());
            }
        }
        let site = self.site(e.span);
        self.commit(&site);
        match (op.at, op.modes) {
            (false, 1) => format!("arena_{}_op1({}, {}, {}, {}, {})", n, idc, hs[0], ps[0], ps[1], ps[2]),
            (false, _) => format!("arena_{}_op2({}, {}, {}, {}, {}, {})", n, idc, hs[0], hs.get(1).cloned().unwrap_or_else(|| "0u".to_string()), ps[0], ps[1], ps[2]),
            (true, 1) => format!("arena_{}_op1_at({}, {}, {}u, {}, {}, {}, {})", n, idc, hs[0], op.width, hs.get(1).cloned().unwrap_or_else(|| "0u".to_string()), ps[0], ps[1], ps[2]),
            (true, _) => format!("arena_{}_op2_at({}, {}, {}u, {}, {}, {}, {}, {})", n, idc, hs[0], op.width, hs.get(1).cloned().unwrap_or_else(|| "0u".to_string()), hs.get(2).cloned().unwrap_or_else(|| "0u".to_string()), ps[0], ps[1], ps[2]),
        }
    }
}
