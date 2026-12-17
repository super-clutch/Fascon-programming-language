//! 列（SoA）: 写しの列・集計の列・ビット列・鍵の列の計画と生成、集計の走査（reduction）、条件付き一括更新（Masked Column RMW）。完全列化（True SoA）は codegen_tsoa.rs
//! columns (SoA): planning and emitting mirrored, aggregate, bit and key columns, reduction scans and masked column RMW; True SoA lives in codegen_tsoa.rs
//!
//! src/codegen.rs から分けた部分（2026-12、生成 C は 1 バイトも変わらない。docs/ARCHITECTURE.md）
//! split out of src/codegen.rs (December 2026; the generated C does not change by a single byte; docs/ARCHITECTURE.md)
use super::*;

impl<'a, 'p> Cg<'a, 'p> {
    /// 列の写しを作る関数 3 つ（_mirror: 値から 1 スロット分、_mirror_p: 要素ポインタから、_unmirror: 死んだスロット）
    /// the three mirror functions (_mirror: one slot from a value, _mirror_p: from an element pointer, _unmirror: a dead slot)
    /// 列ごとの「1 スロット分を作り直す」C の行と「死んだスロットにする」C の行 / per column, the C line that rebuilds
    /// one slot's entry and the one that marks it dead
    pub(super) fn col_lines(&self, ai: usize) -> Vec<(String, String)> {
        let n = self.s.t.arenas[ai].name.clone();
        let mut out = Vec::new();
        for c in &self.arena_cols[ai] {
            let (cn, val, cond) = (&c.name, &c.val, &c.cond);
            let (set, clear) = match c.kind {
                ColKind::Agg { wide } => {
                    let ct = if wide { "uint64_t" } else { "uint32_t" };
                    let set = if cond.is_empty() {
                        format!("    arena_{n}.col.{cn}[i] = ({ct}){val};", n = n, cn = cn, ct = ct, val = val)
                    } else {
                        format!("    arena_{n}.col.{cn}[i] = ({cond}) ? ({ct}){val} : 0u;", n = n, cn = cn, ct = ct, val = val, cond = cond)
                    };
                    (set, format!("    arena_{}.col.{}[i] = 0u;", n, cn))
                }
                ColKind::Bits => (format!("    F20_BIT_PUT(arena_{n}.col.{cn}, i, {cond});", n = n, cn = cn, cond = cond), format!("    F20_BIT_PUT(arena_{}.col.{}, i, 0);", n, cn)),
                ColKind::FKey { ft, max } => {
                    let key = format!("f20_fkey_{}({}, {})", ft.name(), val, if max { 1 } else { 0 });
                    let set = if cond.is_empty() {
                        format!("    arena_{n}.col.{cn}[i] = {key};", n = n, cn = cn, key = key)
                    } else {
                        format!("    arena_{n}.col.{cn}[i] = ({cond}) ? {key} : F20_KEY_NONE;", n = n, cn = cn, key = key, cond = cond)
                    };
                    (set, format!("    arena_{}.col.{}[i] = F20_KEY_NONE;", n, cn))
                }
                ColKind::Key { it, max } => {
                    let key = self.key_enc(it, max, val);
                    let set = if cond.is_empty() {
                        format!("    arena_{n}.col.{cn}[i] = {key};", n = n, cn = cn, key = key)
                    } else {
                        format!("    arena_{n}.col.{cn}[i] = ({cond}) ? {key} : F20_KEY_NONE;", n = n, cn = cn, key = key, cond = cond)
                    };
                    (set, format!("    arena_{}.col.{}[i] = F20_KEY_NONE;", n, cn))
                }
            };
            out.push((set, clear));
        }
        out
    }

    /// 一部の列だけを作り直す関数（書き込みが届く列の組ごとに 1 つ。関数本体を出したあとで、使われた組だけ）
    /// rebuild functions for column subsets (one per set of columns some write can reach; emitted after the function
    /// bodies, only for the sets actually used)
    pub(super) fn gen_mirror_masks(&mut self) -> String {
        let mut o = String::new();
        for ai in 0..self.s.t.arenas.len() {
            let masks: Vec<u64> = self.mirror_masks.get(ai).map(|m| m.iter().copied().collect()).unwrap_or_default();
            if masks.is_empty() {
                continue;
            }
            let n = self.s.t.arenas[ai].name.clone();
            let et = if self.tsoa.get(ai).map_or(false, |v| !v.is_empty()) { self.ts_part(ai) } else { self.cty(&self.s.t.arenas[ai].elem.clone()) };
            let lines = self.col_lines(ai);
            for m in masks {
                let names: Vec<String> = self.arena_cols[ai].iter().enumerate().filter(|(k, _)| *k < 64 && m & (1u64 << k) != 0).map(|(_, c)| c.name.clone()).collect();
                let body: String = lines.iter().enumerate().filter(|(k, _)| *k < 64 && m & (1u64 << *k) != 0).map(|(_, (set, _))| format!("{}\n", set)).collect();
                let _ = writeln!(
                    o,
                    "/* {} */\nstatic inline FASCON_MAYBE_UNUSED void arena_{n}_mirror_m{m:x}(const {et} *F20_RESTRICT v) {{\n    const uint32_t i = F20_COL_OF_SLOT((uint32_t)((const f20_slot_{n}_t *)(const void *)v - arena_{n}.slot), ARENA_{n}_K);\n{body}}}\n",
                    self.c(&format!("書き込みが届く列だけを作り直す: {}", names.join(", ")), &format!("rebuild only the columns the write can reach: {}", names.join(", "))),
                    n = n,
                    m = m,
                    et = et,
                    body = body
                );
            }
        }
        o
    }

    pub(super) fn gen_mirror(&mut self, ai: usize, et: &str) -> String {
        let n = self.s.t.arenas[ai].name.clone();
        let mut set = String::new();
        let mut clear = String::new();
        for (st, cl) in self.col_lines(ai) {
            set.push_str(&st);
            set.push('\n');
            clear.push_str(&cl);
            clear.push('\n');
        }
        let mut o = String::new();
        let _ = writeln!(
            o,
            "/* {c} */\nstatic inline FASCON_MAYBE_UNUSED void arena_{n}_mirror(const {et} *F20_RESTRICT v, uint32_t i) {{\n{set}}}",
            c = self.c(
                "列の写しを 1 スロット分作り直す（alloc・列が読むフィールドへの Id での書き込み・&mut の借用の終わり）。条件は & でつないだ比較なので分岐なし（CMOV / CSEL）",
                "rebuild one slot's column entries (alloc, writes by Id to a field a column reads, the end of a &mut borrow); filters are comparisons joined with &, so no branch (CMOV / CSEL)"
            ),
            n = n,
            et = et,
            set = set
        );
        let _ = writeln!(
            o,
            "/* {c} */\nstatic inline FASCON_MAYBE_UNUSED void arena_{n}_mirror_p(const {et} *v) {{\n    const uint32_t i = (uint32_t)((const f20_slot_{n}_t *)(const void *)v - arena_{n}.slot);\n    arena_{n}_mirror(v, F20_COL_OF_SLOT(i, ARENA_{n}_K));\n}}",
            c = self.c(
                "要素ポインタから: 添字はポインタの差（v はスロットの先頭メンバ）。番兵へ逸れた書き込みの写しは列の番兵へ（走査は読まない）",
                "from an element pointer: the index is the pointer difference (v is the slot's first member); the mirror of a write diverted to the sentinel goes to the column sentinel (never scanned)"
            ),
            n = n,
            et = et
        );
        let _ = writeln!(
            o,
            "/* {c} */\nstatic inline FASCON_MAYBE_UNUSED void arena_{n}_unmirror(uint32_t i) {{\n{clear}}}\n",
            c = self.c("死んだスロットの列（free / remove）: 集計 0・ビット 0・鍵 NONE", "the columns of a dead slot (free / remove): aggregates 0, bits 0, keys NONE"),
            n = n,
            clear = clear
        );
        o
    }

    // ───────────── MMIO ─────────────

    /// `for id in @a { if 条件 { @a[id].f += x; } }` / `.. { @a[id].f = x; }` の形を読む: f は完全列化の 1 段のフィールド
    /// （u32 / u64 / i32 / i64、浮動小数点は #[fast_math] の下だけ）、x はループの中で変わらず失敗もしない値（リテラル・
    /// ローカル・static・定数とその as）、条件は条件のビット列にできるもの。表のアリーナで、ほかと共有しないものだけ
    /// read `for id in @a { if cond { @a[id].f += x; } }` / `.. { @a[id].f = x; }`: f is a single-step True-SoA field (u32 /
    /// u64 / i32 / i64; floats only under #[fast_math]), x a value that neither changes in the loop nor can fail (a literal,
    /// local, static or constant, possibly with `as`), and the condition one a filter bit column can hold; table arenas
    /// nobody else shares only
    pub(super) fn rmw_plan<'b>(&self, a: usize, var: BindId, body: &'b Block) -> Option<(Vec<&'b Expr>, String, bool, &'b Expr)> {
        let x = &self.s.t.arenas[a];
        if x.bump || x.dma || x.gpu || x.qpu || x.spe || x.gc || x.shared || x.task_stack.is_some() {
            return None;
        }
        if self.s.ctx.env_all.touches(a) || self.s.ctx.env_all.allocs.contains(&a) || self.s.ctx.shared.iter().any(|s| s.0 == a) {
            return None;
        }
        let one = single_expr(body)?;
        let ExprKind::If { cond, then, els: None } = &one.kind else { return None };
        let mut conds: Vec<&'b Expr> = Vec::new();
        flatten_and(cond, &mut conds);
        let act = single_expr(then)?;
        let ExprKind::Assign { op, lhs, rhs } = &act.kind else { return None };
        let add = match op {
            None => false,
            Some(BinOp::Add) => true,
            _ => return None,
        };
        let cx = RedCx { a, var, elem: None, acc: None, pick: None };
        let path = self.slot_path(lhs, &cx)?;
        if path.len() != 1 {
            return None;
        }
        self.ts_index(a, &path[0])?;
        match self.ty(lhs) {
            Ty::Int(IntTy::U32 | IntTy::U64 | IntTy::I32 | IntTy::I64) => {}
            Ty::Float(_) if self.fast_vars.contains(&var) => {}
            _ => return None,
        }
        if !self.rmw_value_ok(rhs, var) || !conds.iter().all(|c| self.cond_ok(c, &cx)) {
            return None;
        }
        Some((conds, path[0].clone(), add, &**rhs))
    }

    /// ループの中で変わらず、失敗しない値 / a value that does not change in the loop and cannot fail
    pub(super) fn rmw_value_ok(&self, e: &Expr, var: BindId) -> bool {
        match &e.kind {
            ExprKind::Int(..) | ExprKind::Float(..) | ExprKind::Bool(_) => true,
            ExprKind::Unary(UnOp::Neg, x) => matches!(x.kind, ExprKind::Int(..) | ExprKind::Float(..)),
            ExprKind::Path(_) => match self.s.res.get(&e.id) {
                Some(Res::Local(b)) => *b != var,
                Some(Res::Static(_)) | Some(Res::FloatConst(..)) => true,
                _ => false,
            },
            ExprKind::Cast(x, _) => self.rmw_value_ok(x, var),
            _ => false,
        }
    }

    /// 条件付き一括更新に条件のビット列を割り当てる（条件が完全列化のフィールドを読む・外のローカルを読む・列を作れない・
    /// 書き込みの多いフィールドを読むときはふつうのループのまま） / give a masked column RMW its filter bit column (it stays a
    /// plain loop when the condition reads a True-SoA field or an outer local, columns are vetoed, or it reads a write-heavy
    /// field)
    pub(super) fn plan_rmw(&mut self, a: usize, var: BindId, conds: Vec<&Expr>, f: &str, add: bool, e: &Expr) {
        let cx = RedCx { a, var, elem: None, acc: None, pick: None };
        let mut caps: Vec<BindId> = Vec::new();
        let cond = conds.iter().map(|c| self.cond_c(c, &cx, "(*v)", &mut caps)).collect::<Vec<_>>().join(" & ");
        if !caps.is_empty() {
            return;
        }
        let mut deps: Vec<Vec<String>> = Vec::new();
        for c in &conds {
            self.cond_paths(c, &cx, &mut deps);
        }
        if deps.iter().any(|p| p.first().map_or(false, |x| self.ts_index(a, x).is_some())) {
            return;
        }
        let heavy = self.ts_heavy.get(a).map_or(false, |h| deps.iter().filter_map(|p| p.first()).any(|x| h.contains_key(x)));
        if heavy || self.column_veto(a, &deps).is_some() {
            return;
        }
        let Some(fi) = self.ts_index(a, f) else { return };
        let line = self.line_of(e.span);
        let k = self.add_col(a, ColKind::Bits, String::new(), cond, deps, line, &[]);
        self.rmw_use.insert(e.id, RmwUse { f: fi, mask: k, add });
    }

    /// 条件付き一括更新を出す: 条件のビット列を語ごとに読む走査関数 1 回（整数の加算があふれる語があれば、その語から逐次の
    /// ループで続けて同じ panic にする） / emit a masked column RMW: one call of the scan function that reads the filter bit
    /// column word by word (when an integer add would overflow in some word, the sequential loop continues from that word
    /// and panics the same way)
    pub(super) fn emit_rmw(&mut self, a: usize, u: RmwUse, e: &Expr, var: BindId, body: &Block) {
        let an = self.s.t.arenas[a].name.clone();
        let Some((_, f, _, x)) = self.rmw_plan(a, var, body) else { return };
        let tf = self.tsoa[a][u.f].clone();
        let (suf, cty) = match (tf.fty, tf.it) {
            (Some(FloatTy::F32), _) => ("f32", "float"),
            (Some(FloatTy::F64), _) => ("f64", "double"),
            (None, IntTy::U32) => ("u32", "uint32_t"),
            (None, IntTy::I32) => ("i32", "int32_t"),
            (None, IntTy::I64) => ("i64", "int64_t"),
            _ => ("u64", "uint64_t"),
        };
        let mask = self.arena_cols[a][u.mask].name.clone();
        let line = self.line_of(e.span);
        let (nt, _, _) = self.nt_decide(a, &[f.clone()], self.nt_reread.contains(&e.id));
        let kernel = format!("f20_col_masked_{}_{}", if u.add { "add" } else { "set" }, suf);
        self.report.rmw_loops.push((an.clone(), f.clone(), line, kernel.clone(), mask.clone(), nt));
        let xs = self.val(x);
        let xn = self.new_tmp("x");
        let nn = self.new_tmp("n");
        self.emit(format!(
            "/* for .. in {}: {} */",
            an,
            self.c(
                &format!("条件付き一括更新（Masked Column RMW）: 条件のビット列 {} を 1 語（64 スロット）ずつ読み、0 の語は列 ts_{} の行に触れず、全部 1 の語はマスクなしのベクトル演算{}、それ以外は述語付きのベクトル演算でその場で更新（{}）", mask, tf.name, if nt { "と非時間的ストア" } else { "" }, kernel),
                &format!("masked column RMW: read the filter bit column {} one word (64 slots) at a time; all-zero words never touch the lines of column ts_{}, all-one words use an unmasked vector operation{}, the rest a predicated vector update in place ({})", mask, tf.name, if nt { " with non-temporal stores" } else { "" }, kernel)
            )
        ));
        self.emit("{");
        self.ind += 1;
        self.emit(format!("const {} {} = {};", cty, xn, strip_parens(&xs)));
        self.emit(format!("const uint32_t {} = F20_COL_SCAN_END(arena_{}.st.next_unused);", nn, an));
        let int_add = u.add && tf.fty.is_none();
        if int_add {
            let stop = self.new_tmp("stop");
            self.emit(format!("const uint32_t {} = {}(arena_{}.col.ts_{}, arena_{}.col.{}, {}, {}, {});", stop, kernel, an, tf.name, an, mask, nn, xn, if nt { 1 } else { 0 }));
            self.emit(format!("if (FASCON_UNLIKELY({} != F20_RMW_NONE)) {{ /* {} */", stop, self.c("あふれる語: そこから逐次のループで続ける（その前の語は更新済み、その語より後は手つかず。同じ場所で同じ panic になる）", "an overflowing word: continue from it with the sequential loop (earlier words are updated, it and later ones untouched; the panic happens at the same place, the same way)")));
            self.ind += 1;
            self.rmw_start = Some(format!("({} >> 6)", stop));
            self.rmw_off = true;
            self.loop_stmt(e);
            self.rmw_off = false;
            self.rmw_start = None;
            self.ind -= 1;
            self.emit("}");
        } else {
            self.emit(format!("{}(arena_{}.col.ts_{}, arena_{}.col.{}, {}, {}, {});", kernel, an, tf.name, an, mask, nn, xn, if nt { 1 } else { 0 }));
        }
        if nt {
            self.emit(format!("F20_SFENCE(); /* {} */", self.c("非時間的ストアを、このあとのストアより先に見えるようにする", "make the non-temporal stores visible before any later store")));
        }
        self.ind -= 1;
        self.emit("}");
    }

    // ───────────── 総和の特殊化 / the sum specialization ─────────────

    pub(super) fn local_of(&self, e: &Expr) -> Option<BindId> {
        match (&e.kind, self.s.res.get(&e.id)) {
            (ExprKind::Path(_), Some(Res::Local(b))) => Some(*b),
            _ => None,
        }
    }

    /// `for id in @a { 本体 }` を表の直線走査（分岐なし）にできるなら、その形を返す。
    ///   Sum:    `acc += 項 + ..` / `acc = acc + 項 + ..`（項は生存スロットの符号なし整数フィールド。拡大キャスト可）
    ///   Count:  `acc += 定数`（= 条件を満たす生存スロットの数 × 定数）
    ///   MinMax: `if フィールド < acc { acc = フィールド; pick = Some(id); }`（< <= > >=。pick は省略可）
    /// どれも `if 条件 { .. }`（入れ子・&& 可・else なし）で絞り込める。条件にはスロットのフィールド・整数 / bool の定数・
    /// static・外のローカルの比較と、論理演算・ビット演算だけを使える（純粋なので死んだスロットの 0 に対して評価してもよい）。
    /// 全体を `if let Some(t) = @a.get(id) { .. }` で包んでもよい。
    /// returns the shape when `for id in @a { body }` can become a straight, branch-free table scan:
    ///   Sum:    `acc += term + ..` / `acc = acc + term + ..` (terms: unsigned integer fields of the live slot, widening casts allowed)
    ///   Count:  `acc += constant` (= the number of qualifying live slots × the constant)
    ///   MinMax: `if field < acc { acc = field; pick = Some(id); }` (< <= > >=; pick is optional)
    /// each may be filtered by `if cond { .. }` (nested, &&, no else); a condition may only compare slot fields, integer /
    /// bool constants, statics and outer locals, with logical and bitwise operators (pure, so evaluating it on a dead,
    /// all-zero slot is harmless); the whole body may be wrapped in `if let Some(t) = @a.get(id) { .. }`.
    pub(super) fn reduction_plan<'b>(&self, a: usize, var: BindId, body: &'b Block) -> Option<RedPlan<'b>> {
        // バンプアリーナは [0, top) が全部生きているので、ふつうの直線のループで足りる（集計の特殊化・列は表のアリーナだけ）
        // in a bump arena all of [0, top) is live, so a plain straight loop suffices (reductions and columns are for table arenas)
        if self.s.t.arenas[a].bump {
            return None;
        }
        let one = single_expr(body)?;
        let (inner, elem_bind) = match &one.kind {
            ExprKind::IfLet { pat: Pattern::Some(Some((_, tb, _)), _), scrut, then, els: None } => {
                if !self.s.lookup_scrut.contains(&scrut.id) || !self.fr.proven.contains(&scrut.id) {
                    return None;
                }
                match (&scrut.kind, self.s.methods.get(&scrut.id)) {
                    (ExprKind::MethodCall { args, .. }, Some(MethodKind::ArenaGet(x))) | (ExprKind::MethodCall { args, .. }, Some(MethodKind::ArenaGetMut(x))) if *x == a => {
                        if args.len() != 1 || self.local_of(&args[0]) != Some(var) {
                            return None;
                        }
                    }
                    _ => return None,
                }
                (single_expr(then)?, Some(*tb))
            }
            _ => (one, None),
        };
        // 入れ子の if（else なし）を条件の列にほどく / unwrap nested ifs (without else) into a list of conditions
        let mut conds: Vec<&'b Expr> = Vec::new();
        let mut cur = inner;
        let action: Vec<&'b Expr> = loop {
            match &cur.kind {
                ExprKind::If { cond, then, els: None } => {
                    flatten_and(cond, &mut conds);
                    if let Some(y) = single_expr(then) {
                        if let ExprKind::If { els: None, .. } = &y.kind {
                            cur = y;
                            continue;
                        }
                    }
                    break block_exprs(then)?;
                }
                _ => break vec![cur],
            }
        };
        let cx0 = RedCx { a, var, elem: elem_bind, acc: None, pick: None };
        if action.len() == 1 {
            if let Some((acc, acc_it, kind, terms, c)) = self.sum_action(action[0], &cx0) {
                let cx = RedCx { acc: Some(acc), ..cx0 };
                if !conds.iter().all(|x| self.cond_ok(x, &cx)) {
                    return None;
                }
                let fty = terms.first().and_then(|t: &RedTerm| t.fty);
                return Some(RedPlan { acc, acc_it, fty, kind, terms, count_c: c, conds, lookup: elem_bind.is_some(), elem_bind, var, less: false, strict: false, pick: None });
            }
        }
        self.minmax_plan(&cx0, conds, &action)
    }

    /// 足し込みの文 `acc += ..` を読む（Sum か Count） / read the accumulation `acc += ..` (Sum or Count)
    pub(super) fn sum_action(&self, x: &Expr, cx: &RedCx) -> Option<(BindId, IntTy, RedKind, Vec<RedTerm>, u128)> {
        let (acc, leaves) = match &x.kind {
            ExprKind::Assign { op: Some(BinOp::Add), lhs, rhs } => {
                let acc = self.local_of(lhs)?;
                let mut v = Vec::new();
                flatten_add(rhs, &mut v);
                (acc, v)
            }
            ExprKind::Assign { op: None, lhs, rhs } => {
                let acc = self.local_of(lhs)?;
                let mut v = Vec::new();
                flatten_add(rhs, &mut v);
                let pos: Vec<usize> = v.iter().enumerate().filter(|(_, x)| self.local_of(x) == Some(acc)).map(|(i, _)| i).collect();
                if pos.len() != 1 {
                    return None;
                }
                v.remove(pos[0]);
                (acc, v)
            }
            _ => return None,
        };
        if leaves.is_empty() || leaves.len() > 16 || acc == cx.var || Some(acc) == cx.elem {
            return None;
        }
        let li = self.local(acc);
        if li.kind != LocalKind::Let {
            return None;
        }
        // 浮動小数点の総和（#[fast_math] の範囲だけ。項は同じ型のフィールド、キャストなし）: 列の走査は並列のレーンで
        // 足すので結合の順序が変わる。属性がなければ書いた順のループのまま（ビット一致）
        // a float sum (only inside #[fast_math]; terms are fields of the same type, no casts): the column scan adds in
        // parallel lanes, which changes the association order; without the attribute the loop stays in written order
        // (bit-identical)
        if let Ty::Float(ft) = li.ty {
            if !self.fast_vars.contains(&cx.var) {
                return None;
            }
            let mut terms = Vec::new();
            for leaf in leaves {
                if self.ty(leaf) != Ty::Float(ft) {
                    return None;
                }
                let tcx = RedCx { a: cx.a, var: cx.var, elem: cx.elem, acc: None, pick: None };
                let path = self.slot_path(leaf, &tcx)?;
                terms.push(RedTerm { path, it: ft.bits_int(), fty: Some(ft) });
            }
            return Some((acc, ft.bits_int(), RedKind::Sum, terms, 0));
        }
        let acc_it = match li.ty {
            Ty::Int(it) if !it.signed() => it,
            _ => return None,
        };
        // 定数だけなら Count / constants only: Count
        if leaves.iter().all(|l| matches!(l.kind, ExprKind::Int(..)) && !self.s.neg_lits.contains(&l.id)) {
            let mut c: u128 = 0;
            for l in &leaves {
                if let ExprKind::Int(v, _) = l.kind {
                    c = c.checked_add(v)?;
                }
            }
            if c == 0 || c > u64::MAX as u128 {
                return None;
            }
            return Some((acc, acc_it, RedKind::Count, Vec::new(), c));
        }
        let mut terms = Vec::new();
        for leaf in leaves {
            terms.push(self.red_term(leaf, cx.a, cx.var, cx.elem, acc_it)?);
        }
        Some((acc, acc_it, RedKind::Sum, terms, 0))
    }

    /// `if フィールド < acc { acc = フィールド; pick = Some(id); }` を読む / read the min / max-with-pick shape
    pub(super) fn minmax_plan<'b>(&self, cx0: &RedCx, mut conds: Vec<&'b Expr>, action: &[&'b Expr]) -> Option<RedPlan<'b>> {
        if action.is_empty() || action.len() > 2 {
            return None;
        }
        let mut acc: Option<BindId> = None;
        let mut field: Option<&Expr> = None;
        let mut pick: Option<BindId> = None;
        for x in action {
            match &x.kind {
                ExprKind::Assign { op: None, lhs, rhs } => {
                    let l = self.local_of(lhs)?;
                    if self.is_id_of_var(rhs, cx0.var) {
                        if pick.is_some() {
                            return None;
                        }
                        pick = Some(l);
                    } else {
                        if acc.is_some() {
                            return None;
                        }
                        acc = Some(l);
                        field = Some(&**rhs);
                    }
                }
                _ => return None,
            }
        }
        let (acc, field) = (acc?, field?);
        if Some(acc) == pick || acc == cx0.var || Some(acc) == cx0.elem {
            return None;
        }
        let li = self.local(acc);
        if li.kind != LocalKind::Let {
            return None;
        }
        // 浮動小数点の最小 / 最大（#[fast_math] の範囲だけ）: 鍵の列の走査（NaN は選ばれず、-0.0 と +0.0 は同じ鍵）
        // a float min / max (only inside #[fast_math]): a key-column scan (NaN is never picked, -0.0 and +0.0 share a key)
        let fty = match li.ty {
            Ty::Float(ft) if self.fast_vars.contains(&cx0.var) => Some(ft),
            Ty::Float(_) => return None,
            _ => None,
        };
        let acc_it = match (li.ty.clone(), fty) {
            (Ty::Int(it), _) => it,
            (_, Some(ft)) => ft.bits_int(),
            _ => return None,
        };
        let acc_ty = match fty {
            Some(ft) => Ty::Float(ft),
            None => Ty::Int(acc_it),
        };
        if let Some(p) = pick {
            let pl = self.local(p);
            if pl.kind != LocalKind::Let || p == cx0.var || Some(p) == cx0.elem {
                return None;
            }
            let ok = match &pl.ty {
                Ty::Id(x) => *x == cx0.a,
                Ty::Option(i) => matches!(&**i, Ty::Id(x) if *x == cx0.a),
                _ => false,
            };
            if !ok {
                return None;
            }
        }
        let cx = RedCx { acc: Some(acc), pick, ..*cx0 };
        if self.ty(field) != acc_ty {
            return None;
        }
        let path = self.slot_path(field, &cx)?;
        // 条件の中から acc との比較を 1 個だけ探す / find exactly one comparison against acc among the conditions
        let mut found: Option<(usize, BinOp)> = None;
        for (k, c) in conds.iter().enumerate() {
            if let ExprKind::Binary(op, l, r) = &c.kind {
                let (fe, op2) = if self.local_of(r) == Some(acc) {
                    (&**l, *op)
                } else if self.local_of(l) == Some(acc) {
                    (&**r, mirror_cmp(*op))
                } else {
                    continue;
                };
                if !matches!(op2, BinOp::Lt | BinOp::Le | BinOp::Gt | BinOp::Ge) {
                    return None;
                }
                if self.slot_path(fe, &cx).as_ref() != Some(&path) || self.ty(fe) != acc_ty {
                    return None;
                }
                if found.is_some() {
                    return None;
                }
                found = Some((k, op2));
            }
        }
        let (k, op) = found?;
        conds.remove(k);
        if !conds.iter().all(|x| self.cond_ok(x, &cx)) {
            return None;
        }
        Some(RedPlan {
            acc,
            acc_it,
            fty,
            kind: RedKind::MinMax,
            terms: vec![RedTerm { path, it: acc_it, fty }],
            count_c: 0,
            conds,
            lookup: cx0.elem.is_some(),
            elem_bind: cx0.elem,
            var: cx0.var,
            less: matches!(op, BinOp::Lt | BinOp::Le),
            strict: matches!(op, BinOp::Lt | BinOp::Gt),
            pick,
        })
    }

    /// `id` か `Some(id)`（id はループ変数） / `id` or `Some(id)` where id is the loop variable
    pub(super) fn is_id_of_var(&self, e: &Expr, var: BindId) -> bool {
        if self.local_of(e) == Some(var) {
            return true;
        }
        if let ExprKind::Call { args, .. } = &e.kind {
            if matches!(self.s.calls.get(&e.id), Some(CallKind::Some)) && args.len() == 1 {
                return self.local_of(&args[0]) == Some(var);
            }
        }
        false
    }

    /// 要素のフィールドへの道筋（`@a[id].f.g` か `t.f.g`。途中は値として埋め込んだ構造体だけ）
    /// the path to a field of the element (`@a[id].f.g` or `t.f.g`; intermediate bases must be inline structs)
    pub(super) fn slot_path(&self, e: &Expr, cx: &RedCx) -> Option<Vec<String>> {
        let mut path = Vec::new();
        let mut cur = e;
        while let ExprKind::Field(base, name, _) = &cur.kind {
            path.push(sanitize_field(name));
            cur = base;
            if let ExprKind::Field(..) = &cur.kind {
                if !matches!(self.ty(cur), Ty::Struct(_)) {
                    return None;
                }
            }
        }
        path.reverse();
        if path.is_empty() {
            return None;
        }
        match &cur.kind {
            ExprKind::Index(b, idx) => {
                if self.s.arena_index.get(&cur.id) != Some(&cx.a) || !matches!(b.kind, ExprKind::ArenaRef(_)) || self.local_of(idx) != Some(cx.var) || !self.fr.proven.contains(&cur.id) {
                    return None;
                }
            }
            ExprKind::Path(_) => {
                if cx.elem.is_none() || self.local_of(cur) != cx.elem {
                    return None;
                }
            }
            _ => return None,
        }
        Some(path)
    }

    /// 絞り込みの条件として使えるか / can this be a filter condition?
    pub(super) fn cond_ok(&self, e: &Expr, cx: &RedCx) -> bool {
        match &e.kind {
            ExprKind::Binary(op, l, r) => match op {
                BinOp::And | BinOp::Or => self.cond_ok(l, cx) && self.cond_ok(r, cx),
                BinOp::Eq | BinOp::Ne | BinOp::Lt | BinOp::Le | BinOp::Gt | BinOp::Ge => {
                    matches!(self.ty(l), Ty::Int(_) | Ty::Bool | Ty::Float(_)) && self.cond_val_ok(l, cx) && self.cond_val_ok(r, cx)
                }
                _ => false,
            },
            ExprKind::Unary(UnOp::Not, x) if self.ty(x) == Ty::Bool => self.cond_ok(x, cx),
            _ => self.ty(e) == Ty::Bool && self.cond_val_ok(e, cx),
        }
    }

    pub(super) fn cond_val_ok(&self, e: &Expr, cx: &RedCx) -> bool {
        let scalar = |t: Ty| matches!(t, Ty::Int(_) | Ty::Bool | Ty::Float(_));
        match &e.kind {
            ExprKind::Int(..) | ExprKind::Bool(_) | ExprKind::Float(..) => true,
            ExprKind::Unary(UnOp::Neg, x) if matches!(x.kind, ExprKind::Float(..)) => true,
            ExprKind::Unary(UnOp::Neg, x) => matches!(x.kind, ExprKind::Int(..)),
            ExprKind::Path(_) => match self.s.res.get(&e.id) {
                Some(Res::Static(si)) => scalar(self.s.t.statics[*si].ty.clone()),
                Some(Res::Local(b)) => {
                    *b != cx.var && Some(*b) != cx.elem && Some(*b) != cx.acc && Some(*b) != cx.pick && scalar(self.local(*b).ty.clone()) && !self.s.auto_deref.contains(&e.id)
                }
                _ => false,
            },
            ExprKind::Field(..) => scalar(self.ty(e)) && self.slot_path(e, cx).is_some(),
            ExprKind::Cast(x, _) => matches!(self.ty(e), Ty::Int(_)) && matches!(self.ty(x), Ty::Int(_)) && self.cond_val_ok(x, cx),
            ExprKind::Binary(BinOp::BitAnd | BinOp::BitOr | BinOp::BitXor, l, r) => matches!(self.ty(e), Ty::Int(_)) && self.cond_val_ok(l, cx) && self.cond_val_ok(r, cx),
            ExprKind::Unary(UnOp::Not, x) => scalar(self.ty(e)) && self.cond_val_ok(x, cx),
            _ => false,
        }
    }

    /// 条件を C に（`place` は 1 スロットの要素、例 `p[j + 1u].v`。&& / || は & / | にする: 副作用がないので同じ値）
    /// a condition in C (`place` is one slot's element, e.g. `p[j + 1u].v`; && / || become & / |: no side effects, same value)
    pub(super) fn cond_c(&self, e: &Expr, cx: &RedCx, place: &str, caps: &mut Vec<BindId>) -> String {
        match &e.kind {
            ExprKind::Binary(op, l, r) => {
                let lc = self.cond_c(l, cx, place, caps);
                let rc = self.cond_c(r, cx, place, caps);
                match op {
                    BinOp::And => format!("({} & {})", lc, rc),
                    BinOp::Or => format!("({} | {})", lc, rc),
                    BinOp::BitAnd | BinOp::BitOr | BinOp::BitXor => match self.ty(e) {
                        Ty::Int(it) => format!("(({})({} {} {}))", it.c_name(), lc, op.text(), rc),
                        _ => format!("({} {} {})", lc, op.text(), rc),
                    },
                    _ => format!("({} {} {})", lc, op.text(), rc),
                }
            }
            ExprKind::Unary(UnOp::Not, x) => {
                let xc = self.cond_c(x, cx, place, caps);
                match self.ty(e) {
                    Ty::Int(it) => format!("(({})~{})", it.c_name(), xc),
                    _ => format!("(!{})", xc),
                }
            }
            ExprKind::Unary(UnOp::Neg, x) => match (&x.kind, self.ty(e)) {
                (ExprKind::Int(v, _), Ty::Int(it)) => self.int_lit_c(-(*v as i128), it, None),
                (ExprKind::Float(t, _), ty @ Ty::Float(_)) => format!("(-{})", float_lit_c(t, &ty)),
                _ => "0".to_string(),
            },
            ExprKind::Float(t, _) => float_lit_c(t, &self.ty(e)),
            ExprKind::Cast(x, _) => {
                let xc = self.cond_c(x, cx, place, caps);
                match self.ty(e) {
                    Ty::Int(it) => format!("(({}){})", it.c_name(), xc),
                    _ => xc,
                }
            }
            ExprKind::Int(v, _) => {
                let val = if self.s.neg_lits.contains(&e.id) { -(*v as i128) } else { *v as i128 };
                match self.ty(e) {
                    Ty::Int(it) => self.int_lit_c(val, it, Some(e.span)),
                    _ => format!("{}", val),
                }
            }
            ExprKind::Bool(b) => if *b { "1".to_string() } else { "0".to_string() },
            ExprKind::Path(_) => match self.s.res.get(&e.id) {
                Some(Res::Static(si)) => format!("fsc_{}", self.s.t.statics[*si].name),
                Some(Res::Local(b)) => {
                    let k = match caps.iter().position(|x| x == b) {
                        Some(k) => k,
                        None => {
                            caps.push(*b);
                            caps.len() - 1
                        }
                    };
                    format!("_c{}", k)
                }
                _ => "0".to_string(),
            },
            ExprKind::Field(..) => {
                let path = self.slot_path(e, cx).unwrap_or_default();
                format!("{}{}", place, path.iter().map(|p| format!(".{}", p)).collect::<String>())
            }
            _ => "0".to_string(),
        }
    }

    pub(super) fn red_term(&self, e: &Expr, a: usize, var: BindId, elem_bind: Option<BindId>, acc_it: IntTy) -> Option<RedTerm> {
        let pb = self.o.ptr_bits;
        let uint = |t: Ty| match t {
            Ty::Int(it) if !it.signed() => Some(it),
            _ => None,
        };
        if uint(self.ty(e))?.bits(pb) > acc_it.bits(pb) {
            return None;
        }
        // 外側のキャストは符号なしの拡大だけ / outer casts: unsigned widening only
        let mut x = e;
        while let ExprKind::Cast(inner, _) = &x.kind {
            let to = uint(self.ty(x))?;
            let from = uint(self.ty(inner))?;
            if from.bits(pb) > to.bits(pb) {
                return None;
            }
            x = inner;
        }
        let it = uint(self.ty(x))?;
        let cx = RedCx { a, var, elem: elem_bind, acc: None, pick: None };
        let path = self.slot_path(x, &cx)?;
        Some(RedTerm { path, it, fty: None })
    }

    // ───────────── 列（集計の列・ビット列・鍵の列） / columns (aggregate, bit and key columns) ─────────────

    /// 全関数の `for id in @a` のうち集計になるものを探し、列で走査できるものに列を割り当てる。
    /// 条件が外のローカルを読むもの（前もって作れない）と、64 ビットの `<=` / `>=` の選択（鍵が NONE とぶつかる）は 1.0.0 の走査のまま
    /// find every `for id in @a` that is a reduction and give the ones a column can serve their columns; reductions whose
    /// filter reads a local (cannot be built ahead of time) and 64-bit `<=` / `>=` picks (the key would collide with NONE)
    /// keep the 1.0.0 scan
    pub(super) fn collect_columns(&mut self) {
        self.arena_cols = (0..self.s.t.arenas.len()).map(|_| Vec::new()).collect();
        self.mirror_masks = (0..self.s.t.arenas.len()).map(|_| BTreeSet::new()).collect();
        self.col_use.clear();
        if !self.o.columns {
            return;
        }
        // 完全列化するフィールドを先に決める（`--columns mirrored` なら何もしない） / decide the True-SoA fields first
        // (nothing with `--columns mirrored`)
        if self.o.true_soa {
            self.plan_tsoa();
        } else {
            self.tsoa = (0..self.s.t.arenas.len()).map(|_| Vec::new()).collect();
            self.ts_heavy = (0..self.s.t.arenas.len()).map(|_| BTreeMap::new()).collect();
        }
        let s = self.s;
        let prog = s.prog;
        for f in &s.t.fns {
            if let Item::Fn(fd) = &prog.items[f.item] {
                self.cols_block(&fd.body);
            }
        }
        // fascon-gc: gc_arena の Id のフィールドに Id 専用の射影列 / Id-only projection columns for gc arena Id fields
        self.gc_columns();
        // 報告 / the report
        let mut rows = Vec::new();
        for (ai, cols) in self.arena_cols.iter().enumerate() {
            let a = &self.s.t.arenas[ai];
            let len = {
                let k = arena_k(a.cap);
                (1u64 << k).max(64) + 1
            };
            for f in &self.tsoa[ai] {
                let w = f.it.bits(self.o.ptr_bits) as u64 / 8;
                rows.push(ColReport {
                    arena: a.name.clone(),
                    name: format!("ts_{}", f.name),
                    per_slot: format!("{} B", w),
                    bytes: len * w,
                    kind_ja: format!("値の列（{}）", f.fty.map_or(f.it.name(), |ft| ft.name())),
                    kind_en: format!("value column ({})", f.fty.map_or(f.it.name(), |ft| ft.name())),
                    lines: f.lines.clone(),
                    mode_ja: "True-SoA (single-write)".to_string(),
                    mode_en: "True-SoA (single-write)".to_string(),
                });
            }
            for c in cols {
                let (per, bytes, ja, en) = match c.kind {
                    ColKind::Agg { wide: true } => ("8 B", len * 8, "集計の列（u64）", "aggregate column (u64)"),
                    ColKind::Agg { wide: false } => ("4 B", len * 4, "集計の列（u32）", "aggregate column (u32)"),
                    ColKind::Bits => ("1 bit", (len - 1) / 64 * 8 + 8, "絞り込みのビット列", "filter bit column"),
                    ColKind::Key { max: false, .. } => ("8 B", len * 8, "選択の鍵の列（最小）", "pick-key column (min)"),
                    ColKind::Key { max: true, .. } => ("8 B", len * 8, "選択の鍵の列（最大）", "pick-key column (max)"),
                    ColKind::FKey { max: false, .. } => ("8 B", len * 8, "浮動小数点の鍵の列（最小）", "float pick-key column (min)"),
                    ColKind::FKey { max: true, .. } => ("8 B", len * 8, "浮動小数点の鍵の列（最大）", "float pick-key column (max)"),
                };
                rows.push(ColReport {
                    arena: a.name.clone(),
                    name: c.name.clone(),
                    per_slot: per.to_string(),
                    bytes,
                    kind_ja: ja.to_string(),
                    kind_en: en.to_string(),
                    lines: c.lines.clone(),
                    mode_ja: "Mirrored-SoA (dual-write)".to_string(),
                    mode_en: "Mirrored-SoA (dual-write)".to_string(),
                });
            }
        }
        self.report.columns = rows;
    }

    pub(super) fn cols_block(&mut self, b: &'p Block) {
        for st in &b.stmts {
            match st {
                Stmt::Let(l) => {
                    if let Some(i) = &l.init {
                        self.cols_expr(i);
                    }
                }
                Stmt::Expr(e) => self.cols_expr(e),
            }
        }
        if let Some(t) = &b.tail {
            self.cols_expr(t);
        }
    }

    pub(super) fn cols_expr(&mut self, e: &'p Expr) {
        if let ExprKind::For { bind, iter: ForIter::Arena(name, _), body, .. } = &e.kind {
            if let Some(a) = self.s.t.arena_of_name(name) {
                if let Some(plan) = self.reduction_plan(a, *bind, body) {
                    self.plan_columns(a, &plan, e);
                } else if !self.s.par_fors.contains_key(&e.id) {
                    if let Some((conds, f, add, _)) = self.rmw_plan(a, *bind, body) {
                        self.plan_rmw(a, *bind, conds, &f, add, e);
                    }
                }
            }
        }
        for c in crate::flow::children(e) {
            match c {
                crate::flow::Child::E(x) => self.cols_expr(x),
                crate::flow::Child::B(b) => self.cols_block(b),
            }
        }
    }

    /// 1 つの集計に列を割り当てる / assign columns to one reduction
    pub(super) fn plan_columns(&mut self, a: usize, plan: &RedPlan, e: &Expr) {
        let pb = self.o.ptr_bits;
        let cx = RedCx { a, var: plan.var, elem: plan.elem_bind, acc: Some(plan.acc), pick: plan.pick };
        let mut caps: Vec<BindId> = Vec::new();
        let cond = plan.conds.iter().map(|c| self.cond_c(c, &cx, "(*v)", &mut caps)).collect::<Vec<_>>().join(" & ");
        if !caps.is_empty() {
            // 条件が外のローカルを読む: 書き込みの時点では値が分からない / the filter reads a local: unknown at write time
            return;
        }
        let mut deps: Vec<Vec<String>> = Vec::new();
        for c in &plan.conds {
            self.cond_paths(c, &cx, &mut deps);
        }
        let line = self.line_of(e.span);
        // atomic で更新されるフィールド・#[no_column] のフィールド・#[stable_abi] の要素が関わる集計は、エラーにせず列を作らない
        // （生存ビットマップ + スロットを直接読むフェーズ 1 の走査へ自動で戻す。理由は fascon regions に出る）
        // reductions touching fields updated under atomic, #[no_column] fields or #[stable_abi] elements get no columns and
        // no error (they fall back to the phase-1 scan of the live bitmap + slots; the reason shows in fascon regions)
        let mut all: Vec<Vec<String>> = deps.clone();
        for t in &plan.terms {
            all.push(t.path.clone());
        }
        let veto = self.column_veto(a, &all).or_else(|| {
            // 書き込みの多いフィールド（写しの列に残るもの）: 二重書き込みのほうが走査の利益より重い
            // a write-heavy field (one that would stay on mirrored columns): the dual writes outweigh the scan's gain
            let heavy = self.ts_heavy.get(a)?;
            all.iter().filter_map(|p| p.first()).find_map(|f| heavy.get(f).map(|(w, r)| (f.clone(), *w, *r))).map(|(f, w, r)| {
                (
                    format!("`{}` は書き込みの多いフィールド（一括書き込みの重み {:.2} > 走査の重み {:.2}。写しの二重書き込みのほうが重い）", f, w, r),
                    format!("`{}` is write-heavy (bulk-write weight {:.2} > scan weight {:.2}; the mirror's dual write would cost more)", f, w, r),
                )
            })
        });
        if let Some((ja, en)) = veto {
            let an = self.s.t.arenas[a].name.clone();
            if !self.report.column_skips.iter().any(|(x, l, _, _)| *x == an && *l == line) {
                self.report.column_skips.push((an, line, ja, en));
            }
            return;
        }
        let path_c = |p: &[String]| p.iter().map(|x| format!(".{}", x)).collect::<String>();
        // 完全列化した 1 段のフィールド / a single-step True-SoA field
        let ts_of = |cg: &Self, p: &[String]| if p.len() == 1 { cg.ts_index(a, &p[0]) } else { None };
        // 浮動小数点の集計（#[fast_math]）: 総和は完全列化の float / double の列だけ（写しの集計の列は作らない。項のどれかが
        // 列にならなければふつうのループ）、最小 / 最大は IEEE-754 の順序を保つ鍵の列（f20_col_pick_key をそのまま使う）
        // float reductions (#[fast_math]): sums only over True-SoA float / double columns (no mirrored aggregate column;
        // if any term is not a column the plain loop stays), min / max over an IEEE-754 order-preserving key column (the
        // existing f20_col_pick_key)
        if let Some(ft) = plan.fty {
            match plan.kind {
                RedKind::Sum => {
                    if !plan.terms.iter().all(|t| ts_of(self, &t.path).is_some()) {
                        return;
                    }
                    let mask = if plan.conds.is_empty() { None } else { Some(self.add_col(a, ColKind::Bits, String::new(), cond.clone(), deps.clone(), line, &[])) };
                    let srcs: Vec<SumSrc> = plan.terms.iter().filter_map(|t| ts_of(self, &t.path)).map(|fi| SumSrc::Ts { f: fi, mask }).collect();
                    self.col_use.insert(e.id, ColUse::SumT(srcs));
                }
                RedKind::MinMax => {
                    let t = &plan.terms[0];
                    if ts_of(self, &t.path).is_some() {
                        return;
                    }
                    let mut d = deps.clone();
                    d.push(t.path.clone());
                    let val = format!("(*v){}", path_c(&t.path));
                    let k = self.add_col(a, ColKind::FKey { ft, max: !plan.less }, val, cond, d, line, &t.path);
                    self.col_use.insert(e.id, ColUse::Pick { col: k, last: !plan.strict });
                }
                RedKind::Count => {}
            }
            return;
        }
        match plan.kind {
            RedKind::Sum if plan.terms.iter().any(|t| ts_of(self, &t.path).is_some()) => {
                // 条件はビット列（生存 && 条件）にして、走査の時点でマスクにする / the filter becomes a bit column (live &&
                // filter) used as a mask at scan time
                let mask = if plan.conds.is_empty() { None } else { Some(self.add_col(a, ColKind::Bits, String::new(), cond.clone(), deps.clone(), line, &[])) };
                let mut srcs = Vec::new();
                for t in &plan.terms {
                    if let Some(fi) = ts_of(self, &t.path) {
                        srcs.push(SumSrc::Ts { f: fi, mask });
                    } else {
                        let mut d = deps.clone();
                        d.push(t.path.clone());
                        let wide = t.it.bits(pb) > 32;
                        let val = format!("(*v){}", path_c(&t.path));
                        srcs.push(SumSrc::Col(self.add_col(a, ColKind::Agg { wide }, val, cond.clone(), d, line, &t.path)));
                    }
                }
                self.col_use.insert(e.id, ColUse::SumT(srcs));
            }
            RedKind::MinMax if ts_of(self, &plan.terms[0].path).is_some() && (plan.strict || plan.acc_it.bits(pb) <= 32) => {
                let fi = ts_of(self, &plan.terms[0].path).unwrap_or(0);
                let mask = if plan.conds.is_empty() { None } else { Some(self.add_col(a, ColKind::Bits, String::new(), cond.clone(), deps.clone(), line, &[])) };
                self.col_use.insert(e.id, ColUse::PickT { f: fi, mask, last: !plan.strict });
            }
            RedKind::Sum => {
                let mut cols = Vec::new();
                for t in &plan.terms {
                    let mut d = deps.clone();
                    d.push(t.path.clone());
                    let wide = t.it.bits(pb) > 32;
                    let val = format!("(*v){}", path_c(&t.path));
                    cols.push(self.add_col(a, ColKind::Agg { wide }, val, cond.clone(), d, line, &t.path));
                }
                self.col_use.insert(e.id, ColUse::Sum(cols));
            }
            RedKind::Count => {
                if plan.conds.is_empty() {
                    // 条件なしの個数は st.live だけで決まる（O(1)、列は要らない） / an unfiltered count is st.live (O(1), no column)
                    return;
                }
                let k = self.add_col(a, ColKind::Bits, String::new(), cond, deps, line, &[]);
                self.col_use.insert(e.id, ColUse::Count(k));
            }
            RedKind::MinMax => {
                if !plan.strict && plan.acc_it.bits(pb) > 32 {
                    // `<=` / `>=` の 64 ビットの選択は NONE と同じ鍵の値（最大値 / 最小値）も選ばれうる / a 64-bit `<=` / `>=` pick
                    // may select the one value whose key equals NONE
                    return;
                }
                let t = &plan.terms[0];
                let mut d = deps.clone();
                d.push(t.path.clone());
                let val = format!("(*v){}", path_c(&t.path));
                let k = self.add_col(a, ColKind::Key { it: plan.acc_it, max: !plan.less }, val, cond, d, line, &t.path);
                self.col_use.insert(e.id, ColUse::Pick { col: k, last: !plan.strict });
            }
        }
    }

    /// 列を足す（同じ種類・値・条件の列はほかの集計と共有する） / add a column (shared with any reduction that needs the
    /// same kind, value and filter)
    pub(super) fn add_col(&mut self, a: usize, kind: ColKind, val: String, cond: String, deps: Vec<Vec<String>>, line: usize, path: &[String]) -> usize {
        if let Some(k) = self.arena_cols[a].iter().position(|c| c.kind == kind && c.val == val && c.cond == cond) {
            if !self.arena_cols[a][k].lines.contains(&line) {
                self.arena_cols[a][k].lines.push(line);
            }
            return k;
        }
        let k = self.arena_cols[a].len();
        let p = path.join("_");
        let name = match kind {
            ColKind::Agg { .. } => format!("agg{}_{}", k, p),
            ColKind::Bits => format!("fb{}", k),
            ColKind::Key { max: false, .. } | ColKind::FKey { max: false, .. } => format!("min{}_{}", k, p),
            ColKind::Key { max: true, .. } | ColKind::FKey { max: true, .. } => format!("max{}_{}", k, p),
        };
        let mut uniq: Vec<Vec<String>> = Vec::new();
        for d in deps {
            if !uniq.contains(&d) {
                uniq.push(d);
            }
        }
        self.arena_cols[a].push(DerivedCol { kind, name, val, cond, deps: uniq, lines: vec![line] });
        k
    }

    /// 条件が読む要素のフィールドの道筋 / the element field paths a filter reads
    pub(super) fn cond_paths(&self, e: &Expr, cx: &RedCx, out: &mut Vec<Vec<String>>) {
        if let ExprKind::Field(..) = &e.kind {
            if let Some(p) = self.slot_path(e, cx) {
                out.push(p);
                return;
            }
        }
        for c in crate::flow::children(e) {
            if let crate::flow::Child::E(x) = c {
                self.cond_paths(x, cx, out);
            }
        }
    }

    /// 書き込み先が `@a[i]` の要素の中なら（アリーナ, 根の `@a[i]`, 要素からのフィールドの道筋）。道筋は配列の要素の手前で
    /// 打ち切る（列は配列の中を読まない）。own・参照の先へ進む場所はスロットの外なので None
    /// when a write target lies inside an element `@a[i]`: (arena, the root `@a[i]`, the field path from the element). The
    /// path stops before an array element (columns never read inside arrays); a place behind own or a reference is
    /// outside the slot, so None
    pub(super) fn arena_write_root<'e>(&self, e: &'e Expr) -> Option<(usize, &'e Expr, Vec<String>)> {
        let mut path: Vec<String> = Vec::new();
        let mut cur = e;
        loop {
            match &cur.kind {
                ExprKind::Field(base, name, _) => {
                    if !matches!(self.ty(base), Ty::Struct(_)) {
                        return None;
                    }
                    path.push(sanitize_field(name));
                    cur = base;
                }
                ExprKind::Index(base, _) => {
                    if let Some(&a) = self.s.arena_index.get(&cur.id) {
                        path.reverse();
                        return Some((a, cur, path));
                    }
                    path.clear();
                    cur = base;
                }
                _ => return None,
            }
        }
    }

    /// 要素の道筋 paths への書き込みが届く列（ビットの集合。path が列の読む道筋の先頭部分なら届く）。64 本を超える列は
    /// まとめて「全部」 / the columns a write to the element paths can reach (a bit set; a write reaches a column when its
    /// path is a prefix of a path the column reads); past 64 columns everything counts as reached
    pub(super) fn col_mask(&self, a: usize, paths: &[Vec<String>]) -> u64 {
        let cols = match self.arena_cols.get(a) {
            Some(c) => c,
            None => return 0,
        };
        let mut m = 0u64;
        for (k, c) in cols.iter().enumerate() {
            if paths.iter().any(|p| c.deps.iter().any(|d| d.starts_with(p))) {
                if k >= 64 {
                    return u64::MAX;
                }
                m |= 1u64 << k;
            }
        }
        m
    }

    /// その arena のすべての列 / every column of the arena
    pub(super) fn col_all(&self, a: usize) -> u64 {
        let n = self.arena_cols.get(a).map_or(0, |c| c.len());
        if n >= 64 {
            u64::MAX
        } else {
            (1u64 << n) - 1
        }
    }

    /// 場所の根の参照（ローカル）と、その先の要素の中の道筋（配列の要素の手前で打ち切る。own の先へ進むなら道筋は None:
    /// スロットの外）。根がローカルでなければ None
    /// the local reference at the root of a place, and the path inside its referent (stopped before an array element;
    /// None for the path when the place goes through own, i.e. outside the slot); None when the root is not a local
    pub(super) fn place_root_path(&self, e: &Expr) -> Option<(BindId, Option<Vec<String>>)> {
        let mut path: Vec<String> = Vec::new();
        let mut inside = true;
        let mut cur = e;
        loop {
            match &cur.kind {
                ExprKind::Field(base, name, _) => {
                    if !matches!(self.ty(base), Ty::Struct(_)) && !matches!(base.kind, ExprKind::Path(_)) {
                        inside = false;
                    }
                    if let ExprKind::Path(_) = &base.kind {
                        // 参照のローカルの直下のフィールド（`p.f` は `(*p).f`） / a field right below a reference local
                        if let Some(b) = self.local_of(base) {
                            if !matches!(self.local(b).ty, Ty::Ref(..)) {
                                return None;
                            }
                        }
                    }
                    path.push(sanitize_field(name));
                    cur = base;
                }
                ExprKind::Index(base, _) => {
                    if self.s.arena_index.contains_key(&cur.id) {
                        return None;
                    }
                    path.clear();
                    cur = base;
                }
                ExprKind::Path(_) => {
                    let b = self.local_of(cur)?;
                    path.reverse();
                    return Some((b, if inside { Some(path) } else { None }));
                }
                _ => return None,
            }
        }
    }

    /// 参照 b（get_mut の束縛）を通した書き込みの道筋を集める。分からない使い方（参照そのものを別の形で使う）が
    /// あれば false（そのときは全部の列を作り直す） / collect the paths written through the reference b (a get_mut
    /// binding); false when b is used in a way this cannot follow (then every column is rebuilt)
    pub(super) fn ref_writes_block(&self, b: BindId, blk: &Block, out: &mut Vec<Vec<String>>) -> bool {
        for st in &blk.stmts {
            let ok = match st {
                Stmt::Let(l) => l.init.as_ref().map_or(true, |i| self.ref_writes(b, i, out)),
                Stmt::Expr(e) => self.ref_writes(b, e, out),
            };
            if !ok {
                return false;
            }
        }
        blk.tail.as_ref().map_or(true, |t| self.ref_writes(b, t, out))
    }

    pub(super) fn ref_writes(&self, b: BindId, e: &Expr, out: &mut Vec<Vec<String>>) -> bool {
        let rooted = |cg: &Cg, x: &Expr| -> Option<Option<Vec<String>>> {
            match cg.place_root_path(x) {
                Some((r, p)) if r == b => Some(p),
                _ => None,
            }
        };
        match &e.kind {
            ExprKind::Assign { lhs, rhs, .. } => {
                if let Some(p) = rooted(self, lhs) {
                    if let Some(p) = p {
                        out.push(p);
                    }
                    return self.ref_index_exprs(b, lhs, out) && self.ref_writes(b, rhs, out);
                }
            }
            ExprKind::Path(_) => {
                if self.local_of(e) == Some(b) {
                    return false;
                }
                return true;
            }
            ExprKind::Field(..) | ExprKind::Index(..) => {
                if rooted(self, e).is_some() {
                    // 読み出し: 添字の式だけを見る / a read: only the index expressions matter
                    return self.ref_index_exprs(b, e, out);
                }
            }
            ExprKind::Ref { inner, mutable } => {
                if let Some(p) = rooted(self, inner) {
                    if *mutable {
                        if let Some(p) = p {
                            out.push(p);
                        }
                    }
                    return self.ref_index_exprs(b, inner, out);
                }
            }
            ExprKind::Call { args, .. } => {
                let params = match self.s.calls.get(&e.id) {
                    Some(CallKind::User(fi)) => self.s.t.fns[*fi].params.iter().map(|p| p.ty.clone()).collect::<Vec<_>>(),
                    _ => Vec::new(),
                };
                for (i, a) in args.iter().enumerate() {
                    if self.local_of(a) == Some(b) {
                        // 参照そのものを渡す: 可変参照の引数なら要素全体が書かれうる / the reference itself is passed: a mutable
                        // reference parameter may write the whole element
                        match params.get(i) {
                            Some(Ty::Ref(false, _)) => continue,
                            Some(Ty::Ref(true, _)) => {
                                out.push(Vec::new());
                                continue;
                            }
                            _ => return false,
                        }
                    }
                    if !self.ref_writes(b, a, out) {
                        return false;
                    }
                }
                return true;
            }
            ExprKind::MethodCall { recv, args, .. } => {
                if let Some(p) = rooted(self, recv) {
                    if matches!(self.s.methods.get(&e.id), Some(MethodKind::Take)) {
                        if let Some(p) = p {
                            out.push(p);
                        }
                    }
                    if !self.ref_index_exprs(b, recv, out) {
                        return false;
                    }
                    return args.iter().all(|a| self.ref_writes(b, a, out));
                }
            }
            ExprKind::IfLet { scrut, .. } | ExprKind::Match { scrut, .. } => {
                if let Some(p) = rooted(self, scrut) {
                    // 場所を借りる束縛は、その場所の下を書きうる / a binding that borrows the place may write below it
                    if let Some(p) = p {
                        out.push(p);
                    }
                }
            }
            _ => {}
        }
        crate::flow::children(e).into_iter().all(|c| match c {
            crate::flow::Child::E(x) => self.ref_writes(b, x, out),
            crate::flow::Child::B(bl) => self.ref_writes_block(b, bl, out),
        })
    }

    /// 場所の式の中の添字の式（根の参照の使い方には数えない） / the index expressions inside a place (not uses of the root)
    pub(super) fn ref_index_exprs(&self, b: BindId, e: &Expr, out: &mut Vec<Vec<String>>) -> bool {
        match &e.kind {
            ExprKind::Field(base, _, _) => self.ref_index_exprs(b, base, out),
            ExprKind::Index(base, i) => self.ref_index_exprs(b, base, out) && self.ref_writes(b, i, out),
            _ => true,
        }
    }

    /// 選択の鍵（最小: enc(v)、最大: ~enc(v)。enc は u64 なら v ^ 2^63、ほかは int64 への拡大） / the pick key
    pub(super) fn key_enc(&self, it: IntTy, max: bool, x: &str) -> String {
        let base = if !it.signed() && it.bits(self.o.ptr_bits) == 64 { format!("F20_KEY_U64({})", x) } else { format!("((int64_t)({}))", x) };
        if max {
            format!("(~{})", base)
        } else {
            base
        }
    }

    /// 鍵から値へ / from a key back to the value
    pub(super) fn key_dec(&self, it: IntTy, max: bool, k: &str) -> String {
        let ct = it.c_name();
        let k2 = if max { format!("(~{})", k) } else { k.to_string() };
        if !it.signed() && it.bits(self.o.ptr_bits) == 64 {
            format!("(({})F20_UNKEY_U64({}))", ct, k2)
        } else {
            format!("(({}){})", ct, k2)
        }
    }

    /// 列を読む集計の走査関数の本体 / the body of a reduction that reads columns
    pub(super) fn emit_col_reduction(&mut self, a: usize, plan: &RedPlan, e: &Expr, u: &ColUse) {
        self.report.reductions += 1;
        self.report.column_reductions += 1;
        if plan.kind != RedKind::Sum || !plan.conds.is_empty() {
            self.report.masked_reductions += 1;
        }
        self.report.gen_elided += if plan.lookup { 1 } else { plan.terms.len().max(1) };
        self.reduce_n += 1;
        let an = self.s.t.arenas[a].name.clone();
        let fname = format!("fsc_reduce_{}_{}", an, self.reduce_n);
        let act = match plan.fty {
            Some(ft) => ft.c_name().to_string(),
            None => self.cty(&Ty::Int(plan.acc_it)),
        };
        let snippet = self.snippet(e.span);
        let accn = self.names.get(&plan.acc).cloned().unwrap_or_else(|| "/*?*/acc".to_string());
        let mut f = String::new();
        let _ = writeln!(f, "/* {} {}: {}", self.c("line", "line"), self.line_of(e.span), snippet);
        let mut body = String::new();
        let cols: Vec<(String, ColKind, String)> = self.arena_cols[a].iter().map(|c| (c.name.clone(), c.kind, c.cond.clone())).collect();
        let what;
        match u {
            ColUse::Sum(ks) => {
                let names: Vec<String> = ks.iter().map(|k| cols[*k].0.clone()).collect();
                let filtered = !plan.conds.is_empty();
                let notes = [
                    if filtered {
                        self.c(
                            &format!("集計の列 {} だけを読む（agg[i] = 条件 ? 値 : 0 を書き込みの時点で作ってある）。条件もスロットも読まない。", names.join(", ")),
                            &format!("reads only the aggregate column {} (agg[i] = filter ? value : 0 is built at write time); neither the filter nor the slots are read.", names.join(", ")),
                        )
                    } else {
                        self.c(&format!("集計の列 {} だけを読む（値の写し）。スロットは読まない。", names.join(", ")), &format!("reads only the aggregate column {} (a mirror of the value); the slots are not read.", names.join(", ")))
                    },
                    self.c(
                        "死んだスロットと条件を満たさないスロットは列で 0。64 スロットの塊ごとにベクトルで足し、生存ビットマップの語が 0 の塊は飛ばす（f20_col_sum_u64 / f20_col_sum_u32）。",
                        "dead and filtered-out slots are 0 in the column; each 64-slot block is added with vectors, and blocks whose live-bitmap word is 0 are skipped (f20_col_sum_u64 / f20_col_sum_u32).",
                    ),
                    self.c(
                        "あふれ: u64 の列は値の OR のビット長 + 個数のビット長 ≤ 64 なら素の和が正確、そうでなければ正確な走査をやり直す。最後に acc へ足すときの検査はラッチへ（逐次の検査付き加算と同じ判定）。",
                        "overflow: for a u64 column the plain sum is exact when bit length of the OR of the values + bit length of the count ≤ 64, otherwise the exact pass reruns; the final add into acc is checked into the latch (the verdict of sequential checked additions).",
                    ),
                ];
                for nt in notes.iter() {
                    let _ = writeln!(f, " *   {}", nt);
                }
                let _ = writeln!(body, "    const uint32_t n = F20_COL_SCAN_END(arena->st.next_unused); /* {} */", self.c("64 の倍数へ切り上げ（next_unused から先は一度も使われていない 0）", "rounded up to a multiple of 64 (slots from next_unused on were never used and are 0)"));
                for (j, k) in ks.iter().enumerate() {
                    let (nm, kind, _) = &cols[*k];
                    match kind {
                        ColKind::Agg { wide: true } => {
                            let _ = writeln!(body, "    const uint64_t s{} = f20_col_sum_u64(arena->col.{}, arena->live, n, flt);", j, nm);
                        }
                        _ => {
                            let _ = writeln!(body, "    const uint64_t s{} = f20_col_sum_u32(arena->col.{}, arena->live, n);", j, nm);
                        }
                    }
                }
                let _ = writeln!(body, "    {} r = acc;\n    uint32_t ov = 0u;", act);
                for j in 0..ks.len() {
                    let _ = writeln!(body, "    ov |= (uint32_t)__builtin_add_overflow(r, s{}, &r);", j);
                }
                let _ = writeln!(body, "    *flt |= ov << 1; /* F20_FAULT_ARITH */\n    return r;");
                what = if filtered { self.c("条件付き総和（集計の列）", "filtered sum (aggregate column)") } else { self.c("総和（集計の列）", "sum (aggregate column)") };
            }
            ColUse::Count(k) => {
                let nm = cols[*k].0.clone();
                let _ = writeln!(
                    f,
                    " *   {}",
                    self.c(
                        &format!("絞り込みのビット列 {} だけを読む（i ビット目 = 生存 && 条件 を書き込みの時点で作ってある）。64 スロットに popcount 1 回（x86-64: POPCNT、AArch64: CNT）。", nm),
                        &format!("reads only the filter bit column {} (bit i = live && filter is built at write time): one popcount per 64 slots (x86-64: POPCNT, AArch64: CNT).", nm)
                    )
                );
                let _ = writeln!(body, "    const uint64_t cnt = f20_col_count_bits(arena->col.{}, F20_LIVE_WORDS_USED(arena->st.next_unused));", nm);
                let _ = writeln!(body, "    uint64_t total;\n    {} r;", act);
                let _ = writeln!(body, "    const uint32_t ov = (uint32_t)__builtin_mul_overflow(cnt, UINT64_C({}), &total) | (uint32_t)__builtin_add_overflow(acc, total, &r);", plan.count_c);
                let _ = writeln!(body, "    *flt |= ov << 1; /* F20_FAULT_ARITH */\n    return r;");
                what = self.c("個数（ビット列の popcount）", "count (popcount of a bit column)");
            }
            ColUse::Pick { col, last } if matches!(cols[*col].1, ColKind::FKey { .. }) => {
                let (nm, kind, _) = cols[*col].clone();
                let (ft, max) = match kind {
                    ColKind::FKey { ft, max } => (ft, max),
                    _ => (FloatTy::F64, false),
                };
                let fname_s = ft.name();
                let path: String = plan.terms[0].path.iter().map(|x| format!(".{}", x)).collect();
                let _ = writeln!(
                    f,
                    " *   {}",
                    self.c(
                        &format!("#[fast_math] の浮動小数点の{}: 鍵の列 {} だけを読む（key[i] = 生存 && 条件 ? {}F20_KEY_{}(値) : NONE を書き込みの時点で作ってある。IEEE-754 の順序を保つ鍵: 符号 0 なら符号ビットだけ、1 なら全ビットを反転。NaN は NONE で選ばれず、-0.0 は +0.0 と同じ鍵）。走査は f20_col_pick_key（整数の鍵の列と同じ）。", if max { "最大" } else { "最小" }, nm, if max { "~" } else { "" }, fname_s.to_uppercase()),
                        &format!("a #[fast_math] float {}: reads only the key column {} (key[i] = live && filter ? {}F20_KEY_{}(value) : NONE is built at write time; IEEE-754 order-preserving keys: sign 0 flips only the sign bit, sign 1 flips every bit; NaN is NONE and never picked, -0.0 shares the key of +0.0). The scan is f20_col_pick_key (as for integer key columns).", if max { "max" } else { "min" }, nm, if max { "~" } else { "" }, fname_s.to_uppercase())
                    )
                );
                let _ = writeln!(
                    f,
                    " *   {}",
                    self.c(
                        "選んだあとの値はスロットから読む（-0.0 の符号もそのまま）。同じ鍵なら `<` は先の添字、`<=` は後の添字（逐次のループと同じ結果）。今の値が NaN なら比較は常に偽なので何も選ばない。",
                        "the value is then read from the chosen slot (the sign of -0.0 included); among equal keys `<` takes the earlier index and `<=` the later one (the result of the sequential loop); when the current value is NaN every compare is false, so nothing is picked."
                    )
                );
                let _ = writeln!(body, "    if (f20_{}_is_nan(*acc)) return; /* {} */", fname_s, self.c("NaN との < / > は偽（逐次のループも何も選ばない）", "< / > against NaN is false (the sequential loop picks nothing either)"));
                let _ = writeln!(body, "    int64_t best = f20_fkey_{}(*acc, {}); /* {} */", fname_s, if max { 1 } else { 0 }, self.c("今の値の鍵（これより良いものだけが選ばれる）", "the key of the current value (only better ones are picked)"));
                let _ = writeln!(body, "    const uint32_t i = f20_col_pick_key(arena->col.{}, arena->live, F20_COL_SCAN_END(arena->st.next_unused), &best, {});", nm, if *last { 1 } else { 0 });
                if plan.pick.is_some() {
                    let _ = writeln!(body, "    if (i != 0xFFFFFFFFu) {{\n        *acc = arena->slot[i].v{};\n        *pick = F20_ID_MAKE(arena->gen[i], i, ARENA_{}_K);\n    }}", path, an);
                } else {
                    let _ = writeln!(body, "    if (i != 0xFFFFFFFFu) *acc = arena->slot[i].v{};", path);
                }
                what = self.c("浮動小数点の最小 / 最大の選択（鍵の列）", "float min / max pick (key column)");
            }
            ColUse::Pick { col, last } => {
                let (nm, kind, _) = cols[*col].clone();
                let (it, max) = match kind {
                    ColKind::Key { it, max } => (it, max),
                    _ => (plan.acc_it, !plan.less),
                };
                let _ = writeln!(
                    f,
                    " *   {}",
                    self.c(
                        &format!("選択の鍵の列 {} だけを読む（key[i] = 生存 && 条件 ? {} : NONE を書き込みの時点で作ってある）。走査は鍵の符号付き最小だけで、条件も生存ビットも比較の向きも走査に出てこない。", nm, if max { "~enc(値)" } else { "enc(値)" }),
                        &format!("reads only the pick-key column {} (key[i] = live && filter ? {} : NONE is built at write time); the scan is a signed minimum of the keys, with no filter, live bit or compare direction in it.", nm, if max { "~enc(value)" } else { "enc(value)" })
                    )
                );
                let _ = writeln!(
                    f,
                    " *   {}",
                    self.c(
                        &format!("段 1: 64 スロットの塊ごとにベクトルの最小、塊の選び直しは CMOV / CSEL。段 2: 勝った塊で「鍵 == 最小」のビットを作り、{}（逐次のループと同じ結果）。", if *last { "最後の 1 を CLZ で（`<=` / `>=`: 同じ値なら後の添字）" } else { "最初の 1 を TZCNT / RBIT+CLZ で（`<` / `>`: 同じ値なら先の添字）" }),
                        &format!("stage 1: a vector minimum per 64-slot block, the block re-selected with CMOV / CSEL; stage 2: one bit per \"key == minimum\" in the winning block, then {} (the same result as the sequential loop).", if *last { "the last set bit via CLZ (`<=` / `>=`: the later index wins a tie)" } else { "the first set bit via TZCNT / RBIT+CLZ (`<` / `>`: the earlier index wins a tie)" })
                    )
                );
                let enc = self.key_enc(it, max, "*acc");
                let dec = self.key_dec(it, max, "best");
                let _ = writeln!(body, "    int64_t best = {}; /* {} */", enc, self.c("今の値の鍵（これより良いものだけが選ばれる）", "the key of the current value (only better ones are picked)"));
                let _ = writeln!(body, "    const uint32_t i = f20_col_pick_key(arena->col.{}, arena->live, F20_COL_SCAN_END(arena->st.next_unused), &best, {});", nm, if *last { 1 } else { 0 });
                if plan.pick.is_some() {
                    let _ = writeln!(body, "    if (i != 0xFFFFFFFFu) {{\n        *acc = {};\n        *pick = F20_ID_MAKE(arena->gen[i], i, ARENA_{}_K);\n    }}", dec, an);
                } else {
                    let _ = writeln!(body, "    if (i != 0xFFFFFFFFu) *acc = {};", dec);
                }
                what = self.c("最小 / 最大の選択（鍵の列）", "min / max pick (pick-key column)");
            }
            ColUse::SumT(_) | ColUse::PickT { .. } => {
                what = self.ts_red_body(a, plan, u, &mut f, &mut body);
            }
        }
        let _ = writeln!(f, " */");
        if plan.kind == RedKind::MinMax {
            let pick_param = if plan.pick.is_some() { format!(", fsc_Id_{} *__restrict__ pick", an) } else { String::new() };
            let _ = writeln!(f, "static FASCON_MAYBE_UNUSED void {fname}(const f20_arena_t({an}) *__restrict__ arena, {act} *__restrict__ acc{pp}) {{", fname = fname, an = an, act = act, pp = pick_param);
        } else {
            self.flt_used = true;
            let _ = writeln!(f, "static FASCON_MAYBE_UNUSED {act} {fname}(const f20_arena_t({an}) *__restrict__ arena, uint32_t *__restrict__ flt, {act} acc) {{", act = act, fname = fname, an = an);
            if plan.fty.is_some() {
                let _ = writeln!(f, "    (void)flt; /* {} */", self.c("浮動小数点の総和はあふれの検査がない（IEEE-754 の無限大になる）", "a float sum has no overflow check (it becomes an IEEE-754 infinity)"));
            }
        }
        f.push_str(&body);
        f.push_str("}\n\n");
        self.reduce_out.push_str(&f);
        self.emit(format!("/* for .. in {}: {} ({}) */", an, what, fname));
        if plan.kind == RedKind::MinMax {
            let pick_arg = match plan.pick {
                Some(p) => format!(", &{}", self.names.get(&p).cloned().unwrap_or_default()),
                None => String::new(),
            };
            self.emit(format!("{f}(&arena_{an}, &{acc}{pa});", f = fname, an = an, acc = accn, pa = pick_arg));
        } else {
            self.emit(format!("{acc} = {f}(&arena_{an}, &_flt, {acc});", acc = accn, f = fname, an = an));
        }
    }

    /// 集計の特殊化を出す: 走査関数を 1 個作り、ループの場所には呼び出し 1 行だけを置く
    /// emit a reduction: one scan function, and a single call where the loop was
    pub(super) fn emit_reduction(&mut self, a: usize, plan: &RedPlan, e: &Expr) {
        if let Some(u) = self.col_use.get(&e.id).cloned() {
            self.emit_col_reduction(a, plan, e, &u);
            return;
        }
        self.report.reductions += 1;
        if plan.kind != RedKind::Sum || !plan.conds.is_empty() {
            self.report.masked_reductions += 1;
        }
        self.report.gen_elided += if plan.lookup { 1 } else { plan.terms.len().max(1) };
        self.reduce_n += 1;
        let an = self.s.t.arenas[a].name.clone();
        let k = arena_k(self.s.t.arenas[a].cap);
        let fname = format!("fsc_reduce_{}_{}", an, self.reduce_n);
        let act = self.cty(&Ty::Int(plan.acc_it));
        let snippet = self.snippet(e.span);
        let cx = RedCx { a, var: plan.var, elem: plan.elem_bind, acc: Some(plan.acc), pick: plan.pick };
        let mut caps: Vec<BindId> = Vec::new();
        // 条件を 1 スロット分の C に / the filter for one slot, in C
        let cond_for = |cg: &Cg, place: &str, caps: &mut Vec<BindId>| -> String {
            if plan.conds.is_empty() {
                return String::new();
            }
            plan.conds.iter().map(|c| cg.cond_c(c, &cx, place, caps)).collect::<Vec<_>>().join(" & ")
        };
        let mut f = String::new();
        let _ = writeln!(f, "/* {} {}: {}", self.c("line", "line"), self.line_of(e.span), snippet);
        let mut body = String::new();
        let accn = self.names.get(&plan.acc).cloned().unwrap_or_else(|| "/*?*/acc".to_string());
        match plan.kind {
            RedKind::Sum => {
                let lanes = (1u32 << k).min(4);
                let pb = self.o.ptr_bits;
                let wide = plan.terms.iter().any(|t| t.it.bits(pb) > 32);
                let lane_names = |p: &str| (0..lanes).map(|l| format!("{}{} = 0u", p, l)).collect::<Vec<_>>().join(", ");
                let tree = |p: &str| match lanes {
                    1 => format!("{}0", p),
                    2 => format!("({p}0 + {p}1)", p = p),
                    _ => format!("({p}0 + {p}1) + ({p}2 + {p}3)", p = p),
                };
                let notes = [
                    self.c(
                        "死んだスロットは必ず 0（_free / _remove が 0 で埋める）。生存印を読まず先頭 n スロットを足せば、生存スロットの総和になる。",
                        "dead slots are always zero (_free / _remove zero-fill them), so adding the first n slots without reading the live marks gives the sum over live slots.",
                    ),
                    if plan.conds.is_empty() {
                        self.c("世代検査なし（ループ変数の生存は証明済み）。境界検査なし（n ≤ 2^K、表は 2^K + 1）。", "no generation checks (the loop variable is proven live), no bounds checks (n ≤ 2^K and the table has 2^K + 1 slots).")
                    } else {
                        self.c(
                            "条件はジャンプにせず全ビット 1 / 0 のマスクにして AND（m = 0 - 条件）。条件が偽のスロットと死んだスロットは 0 を足す。",
                            "the filter is not a jump: it becomes an all-ones / all-zeros mask that is ANDed in (m = 0 - cond); slots that fail it, and dead slots, add 0.",
                        )
                    },
                    self.c(&format!("{} 本の独立した足し込みに展開。本体に分岐はなく、あるのはループの戻り 1 本だけ。", lanes), &format!("unrolled into {} independent accumulations; the body has no branch, only the loop's back edge.", lanes)),
                    self.c(
                        "あふれは 64 ビット値を上位・下位 32 ビットに分けて正確に足し、最後に 1 回だけ判定してラッチへ（符号なしなので逐次の検査付き加算と同じ判定）。",
                        "overflow: 64-bit values are added exactly as high and low 32-bit halves and checked once at the end into the latch (for unsigned values this equals the sequential checked additions).",
                    ),
                ];
                for nt in notes.iter() {
                    let _ = writeln!(f, " *   {}", nt);
                }
                let _ = writeln!(body, "    const uint32_t n = (arena->st.next_unused + {m}u) & ~{m}u; /* {c} */", m = lanes - 1, c = self.c(&format!("{} の倍数へ切り上げ（≤ 2^K。next_unused から先は一度も使われていない 0 のスロット）", lanes), &format!("rounded up to a multiple of {} (≤ 2^K; slots from next_unused on were never used and are zero)", lanes)));
                let _ = writeln!(body, "    const f20_slot_t({an}) *p = arena->slot, *const end = arena->slot + n;", an = an);
                let _ = writeln!(body, "    uint64_t {}; /* {} */", lane_names("lo"), self.c(if wide { "下位 32 ビットの和" } else { "和（どの項も 32 ビット以下なので 64 ビットで正確）" }, if wide { "sums of the low 32 bits" } else { "sums (every term has 32 bits or fewer, so 64 bits hold them exactly)" }));
                if wide {
                    let _ = writeln!(body, "    uint64_t {}; /* {} */", lane_names("hi"), self.c("上位 32 ビットの和", "sums of the high 32 bits"));
                }
                let _ = writeln!(body, "    for (; p < end; p += {}) {{", lanes);
                for l in 0..lanes {
                    let place_v = format!("p[{}].v", l);
                    let mut st = Vec::new();
                    let masked = !plan.conds.is_empty();
                    if masked {
                        let c = cond_for(self, &place_v, &mut caps);
                        st.push(format!("const uint64_t m{l} = UINT64_C(0) - (uint64_t)({c});", l = l, c = c));
                    }
                    for t in &plan.terms {
                        let place = format!("{}{}", place_v, t.path.iter().map(|p| format!(".{}", p)).collect::<String>());
                        if t.it.bits(pb) > 32 {
                            if masked {
                                st.push(format!("lo{l} += (uint32_t){p} & m{l}; hi{l} += ((uint64_t){p} >> 32) & m{l};", l = l, p = place));
                            } else {
                                st.push(format!("lo{l} += (uint32_t){p}; hi{l} += (uint64_t){p} >> 32;", l = l, p = place));
                            }
                        } else if masked {
                            st.push(format!("lo{l} += (uint64_t){p} & m{l};", l = l, p = place));
                        } else {
                            st.push(format!("lo{} += {};", l, place));
                        }
                    }
                    let _ = writeln!(body, "        {}", st.join(" "));
                }
                let _ = writeln!(body, "    }}");
                if wide {
                    let _ = writeln!(body, "    const uint64_t lo = {};", tree("lo"));
                    let _ = writeln!(body, "    const uint64_t hi = {} + (lo >> 32);", tree("hi"));
                    let _ = writeln!(body, "    const uint64_t sum = (hi << 32) | (lo & 0xFFFFFFFFu);");
                    let _ = writeln!(body, "    {} r;", act);
                    let _ = writeln!(body, "    const uint32_t ov = (uint32_t)((hi >> 32) != 0u) | (uint32_t)__builtin_add_overflow(acc, sum, &r);");
                } else {
                    let _ = writeln!(body, "    const uint64_t sum = {};", tree("lo"));
                    let _ = writeln!(body, "    {} r;", act);
                    let _ = writeln!(body, "    const uint32_t ov = (uint32_t)__builtin_add_overflow(acc, sum, &r);");
                }
                let _ = writeln!(body, "    *flt |= ov << 1; /* F20_FAULT_ARITH */\n    return r;");
            }
            RedKind::Count if plan.conds.is_empty() => {
                let _ = writeln!(f, " *   {}", self.c("条件なしの個数: 生存スロットの数（st.live）× 定数。走査は要らない（O(1)）。", "an unfiltered count: the number of live slots (st.live) × the constant; no scan at all (O(1))."));
                let _ = writeln!(body, "    uint64_t total;\n    {} r;", act);
                let _ = writeln!(body, "    const uint32_t ov = (uint32_t)__builtin_mul_overflow((uint64_t)arena->st.live, UINT64_C({}), &total) | (uint32_t)__builtin_add_overflow(acc, total, &r);", plan.count_c);
                let _ = writeln!(body, "    *flt |= ov << 1; /* F20_FAULT_ARITH */\n    return r;");
            }
            RedKind::Count | RedKind::MinMax => {
                let per = (1u32 << k).min(64);
                // 最小 / 最大は 2 レーン（値と添字で 4 本のレジスタ）。4 レーンにすると x86-64 の GCC がレジスタを使い切り、
                // メモリへ逃がしたレーンの選択を分岐に戻すため。比較 → 選択の依存の鎖は 1 スロット 1 サイクル未満に収まる
                // min / max uses 2 lanes (value + index = 4 registers): with 4 lanes GCC runs out of x86-64 registers and turns
                // the select of a spilled lane back into a branch; the compare → select chain stays under one cycle per slot
                let lanes = if plan.kind == RedKind::MinMax { per.min(2) } else { per.min(4) };
                let notes = [
                    self.c(
                        "生存ビットマップを 1 語（64 スロット）ずつ読む。各スロットの生存ビットはシフトと AND で取り出し、条件と一緒にマスクにする（死んだスロットは 0 なので条件だけでは外せない）。",
                        "the live bitmap is read one word (64 slots) at a time; each slot's live bit is taken out with a shift and an AND and combined with the filter into a mask (a dead slot is all zero, which the filter alone cannot exclude).",
                    ),
                    if plan.kind == RedKind::Count {
                        self.c(&format!("個数は {} 本の独立したカウンタへマスクを足すだけ。スロットごとの分岐はない。", lanes), &format!("the count just adds masks into {} independent counters; no per-slot branch.", lanes))
                    } else {
                        self.c(
                            &format!("選択は {} 本の独立したレーン。k = 生存ビット AND 条件 AND 比較 は分岐なしで作り、更新（F20_PICK）は既定でめったに真にならない分岐 1 本、FASCON2_PICK_BRANCHLESS なら条件付き選択（AArch64: CSEL / x86-64: CMOV）。最後にレーンを 1 つにまとめる。", lanes),
                            &format!("the pick runs in {} independent lanes; k = live bit AND filter AND compare is built without a branch, and the update (F20_PICK) is one rarely-taken branch by default, or a conditional select (AArch64: CSEL / x86-64: CMOV) with FASCON2_PICK_BRANCHLESS; the lanes are merged once at the end.", lanes),
                        )
                    },
                    self.c("語がすべて 0（64 スロットとも死んでいる）ならその 64 スロットは読まない（語ごとの予測の効く分岐 1 本）。", "a word that is all zero (64 dead slots) skips those 64 slots entirely (one well-predicted branch per word)."),
                ];
                for nt in notes.iter() {
                    let _ = writeln!(f, " *   {}", nt);
                }
                let _ = writeln!(body, "    const uint32_t nw = F20_LIVE_WORDS_USED(arena->st.next_unused);");
                if plan.kind == RedKind::Count {
                    let _ = writeln!(body, "    uint64_t {};", (0..lanes).map(|l| format!("c{} = 0u", l)).collect::<Vec<_>>().join(", "));
                } else {
                    let _ = writeln!(body, "    {} {};", act, (0..lanes).map(|l| format!("b{} = *acc", l)).collect::<Vec<_>>().join(", "));
                    let _ = writeln!(
                        body,
                        "    uint32_t {}; /* {} */",
                        (0..lanes).map(|l| format!("i{} = 0xFFFFFFFFu", l)).collect::<Vec<_>>().join(", "),
                        self.c("0xFFFFFFFF = そのレーンはまだ何も選んでいない（添字は 24 ビット以下）", "0xFFFFFFFF = this lane has not picked anything yet (indices have at most 24 bits)")
                    );
                }
                let _ = writeln!(body, "    for (uint32_t w = 0u; w < nw; w++) {{");
                let _ = writeln!(body, "        const uint64_t lw = arena->live[w];");
                let _ = writeln!(body, "        if (lw == 0u) continue;");
                let _ = writeln!(body, "        const f20_slot_t({an}) *const p = arena->slot + ((size_t)w << 6);", an = an);
                if plan.kind == RedKind::MinMax {
                    let _ = writeln!(body, "        const uint32_t base = w << 6;");
                }
                let _ = writeln!(body, "        for (uint32_t j = 0u; j < {}u; j += {}u) {{", per, lanes);
                let cmp = match (plan.less, plan.strict) {
                    (true, true) => "<",
                    (true, false) => "<=",
                    (false, true) => ">",
                    (false, false) => ">=",
                };
                for l in 0..lanes {
                    let jl = if l == 0 { "j".to_string() } else { format!("j + {}u", l) };
                    let place_v = format!("p[{}].v", jl);
                    let c = cond_for(self, &place_v, &mut caps);
                    let livebit = format!("((uint32_t)(lw >> ({})) & 1u)", jl);
                    let m = if c.is_empty() { livebit } else { format!("{} & (uint32_t)({})", livebit, c) };
                    if plan.kind == RedKind::Count {
                        let _ = writeln!(body, "            c{l} += {m};", l = l, m = m);
                    } else {
                        let fp = format!("{}{}", place_v, plan.terms[0].path.iter().map(|p| format!(".{}", p)).collect::<String>());
                        let _ = writeln!(
                            body,
                            "            {{ const {act} v = {fp}; const uint32_t k = {m} & (uint32_t)(v {cmp} b{l}); F20_PICK(k, {act}, b{l}, v, i{l}, base + {jl}); }}",
                            act = act,
                            fp = fp,
                            m = m,
                            cmp = cmp,
                            l = l,
                            jl = jl
                        );
                    }
                }
                let _ = writeln!(body, "        }}\n    }}");
                if plan.kind == RedKind::Count {
                    let tree = match lanes {
                        1 => "c0".to_string(),
                        2 => "(c0 + c1)".to_string(),
                        _ => "(c0 + c1) + (c2 + c3)".to_string(),
                    };
                    let _ = writeln!(body, "    const uint64_t cnt = {};", tree);
                    let _ = writeln!(body, "    uint64_t total;\n    {} r;", act);
                    let _ = writeln!(body, "    const uint32_t ov = (uint32_t)__builtin_mul_overflow(cnt, UINT64_C({}), &total) | (uint32_t)__builtin_add_overflow(acc, total, &r);", plan.count_c);
                    let _ = writeln!(body, "    *flt |= ov << 1; /* F20_FAULT_ARITH */\n    return r;");
                } else {
                    let better = if plan.less { "<" } else { ">" };
                    let tie = if plan.strict { "<" } else { ">" };
                    let _ = writeln!(
                        body,
                        "    /* {} */",
                        self.c(
                            &format!("レーンを 1 つに: 値が{}方、同じ値なら添字が{}方（逐次のループと同じ結果）", if plan.less { "小さい" } else { "大きい" }, if plan.strict { "小さい" } else { "大きい" }),
                            &format!("merge the lanes: the {} value, on a tie the {} index (the same result as the sequential loop)", if plan.less { "smaller" } else { "larger" }, if plan.strict { "smaller" } else { "larger" })
                        )
                    );
                    let _ = writeln!(body, "    {act} best = *acc;\n    uint32_t bi = 0xFFFFFFFFu;", act = act);
                    for l in 0..lanes {
                        let _ = writeln!(
                            body,
                            "    if (i{l} != 0xFFFFFFFFu && (bi == 0xFFFFFFFFu || b{l} {b} best || (b{l} == best && i{l} {t} bi))) {{ best = b{l}; bi = i{l}; }}",
                            l = l,
                            b = better,
                            t = tie
                        );
                    }
                    if plan.pick.is_some() {
                        let _ = writeln!(body, "    if (bi != 0xFFFFFFFFu) {{\n        *acc = best;\n        *pick = F20_ID_MAKE(arena->gen[bi], bi, ARENA_{an}_K);\n    }}", an = an);
                    } else {
                        let _ = writeln!(body, "    if (bi != 0xFFFFFFFFu) *acc = best;");
                    }
                }
            }
        }
        let _ = writeln!(f, " */");
        // 引数: 外のローカル（条件が読むもの） / parameters: outer locals the filter reads
        let mut cap_params = String::new();
        let mut cap_args = String::new();
        for (i, b) in caps.iter().enumerate() {
            let t = self.local(*b).ty.clone();
            let ct = self.cty(&t);
            let _ = write!(cap_params, ", const {} _c{}", ct, i);
            let n = self.names.get(b).cloned().unwrap_or_else(|| "0".to_string());
            let _ = write!(cap_args, ", {}", n);
        }
        if plan.kind == RedKind::MinMax {
            let pick_param = if plan.pick.is_some() { format!(", fsc_Id_{} *__restrict__ pick", an) } else { String::new() };
            let _ = writeln!(f, "static FASCON_MAYBE_UNUSED void {fname}(const f20_arena_t({an}) *__restrict__ arena, {act} *__restrict__ acc{pp}{cp}) {{", fname = fname, an = an, act = act, pp = pick_param, cp = cap_params);
        } else {
            self.flt_used = true;
            let _ = writeln!(f, "static FASCON_MAYBE_UNUSED {act} {fname}(const f20_arena_t({an}) *__restrict__ arena, uint32_t *__restrict__ flt, {act} acc{cp}) {{", act = act, fname = fname, an = an, cp = cap_params);
        }
        f.push_str(&body);
        f.push_str("}\n\n");
        self.reduce_out.push_str(&f);
        let what = match plan.kind {
            RedKind::Sum if plan.conds.is_empty() => self.c("総和の特殊化", "sum specialization"),
            RedKind::Sum => self.c("条件付き総和（マスク）", "filtered sum (masked)"),
            RedKind::Count => self.c("個数（生存ビットマップ × 条件のマスク）", "count (live bitmap × filter mask)"),
            RedKind::MinMax => self.c("最小 / 最大の選択（条件はマスク、更新は F20_PICK）", "min / max pick (filter as a mask, update via F20_PICK)"),
        };
        self.emit(format!("/* for .. in {}: {} ({}) */", an, what, fname));
        if plan.kind == RedKind::MinMax {
            let pick_arg = match plan.pick {
                Some(p) => format!(", &{}", self.names.get(&p).cloned().unwrap_or_default()),
                None => String::new(),
            };
            self.emit(format!("{f}(&arena_{an}, &{acc}{pa}{ca});", f = fname, an = an, acc = accn, pa = pick_arg, ca = cap_args));
        } else {
            self.emit(format!("{acc} = {f}(&arena_{an}, &_flt, {acc}{ca});", acc = accn, f = fname, an = an, ca = cap_args));
        }
    }

    /// 書き込み先が列の読むフィールドに届くなら、その `@a[i]` の要素ポインタを取っておくよう印を付ける（アリーナを返す）
    /// when a write target reaches a field a column reads, mark its `@a[i]` so the element pointer is kept (returns the arena)
    pub(super) fn mirror_target(&mut self, place: &Expr) -> Option<(usize, u64)> {
        let (a, root, path) = self.arena_write_root(place)?;
        let mask = self.col_mask(a, &[path]);
        if mask == 0 {
            return None;
        }
        self.arena_cap = Some(root.id);
        self.arena_cap_out = None;
        Some((a, mask))
    }

    /// 写しを作り直す C の文（mask の列だけ。全部なら arena_<名前>_mirror_p） / the C statement that rebuilds the mirror
    /// (only the columns in mask; arena_<name>_mirror_p when that is all of them)
    pub(super) fn mirror_call(&mut self, a: usize, w: &str, mask: u64) -> String {
        let n = self.s.t.arenas[a].name.clone();
        if mask == self.col_all(a) || mask == u64::MAX {
            format!("arena_{}_mirror_p({});", n, w)
        } else {
            self.mirror_masks[a].insert(mask);
            format!("arena_{}_mirror_m{:x}({});", n, mask, w)
        }
    }

    /// 書き込みのあとの写しの作り直し / rebuild the mirror after a write
    pub(super) fn emit_mirror(&mut self, a: usize, w: &str, mask: u64, why_ja: &str, why_en: &str) {
        self.report.mirror_sites += 1;
        if !self.report.mirror_fns.contains(&(self.cur_fn, a)) {
            self.report.mirror_fns.push((self.cur_fn, a));
        }
        // 同じ表を回すループの中の作り直し = 表ごとの作り直し / a rebuild inside a loop over the same table = a table-wide
        // rebuild
        if let Some(&(_, sp)) = self.arena_loops.iter().rev().find(|(x, _)| *x == a) {
            let n = self.s.t.arenas[a].name.clone();
            if !self.report.mirror_loops.iter().any(|(f, s2, _)| *f == self.cur_fn && *s2 == sp) {
                self.report.mirror_loops.push((self.cur_fn, sp, n));
            }
        }
        let call = self.mirror_call(a, w, mask);
        let c = self.c(why_ja, why_en);
        self.emit(format!("{} /* {} */", call, c));
    }

    /// 列を作ってはいけない理由（atomic のフィールド・#[no_column]・#[stable_abi]） / why a column must not be made
    pub(super) fn column_veto(&self, a: usize, paths: &[Vec<String>]) -> Option<(String, String)> {
        let elem = self.s.t.arenas[a].elem.clone();
        if self.mag_arena(a) {
            let n = self.s.t.arenas[a].name.clone();
            return Some((format!("generic-os の共有アリーナ `{}`（ロックフリーの確保・解放と列の同期は両立しない）", n), format!("the generic-os shared arena `{}` (lock-free alloc / free cannot keep columns in step)", n)));
        }
        if let Ty::Struct(sid) = &elem {
            if self.s.t.structs[*sid].stable_abi {
                let n = self.s.t.structs[*sid].name.clone();
                return Some((format!("要素 `{}` が #[stable_abi]（レイアウト固定・射影列なし）", n), format!("the element `{}` is #[stable_abi] (fixed layout, no columns)", n)));
            }
        }
        for p in paths {
            // atomic で書かれるフィールド（道筋の接頭辞が重なれば同じ場所） / a field written under atomic (overlapping prefixes)
            for (x, q) in &self.s.atomic_fields {
                if *x == a && (p.starts_with(q) || q.starts_with(p)) {
                    let f = q.join(".");
                    return Some((format!("`{}` は atomic {{ .. }} で更新される（コア間の不可分な更新と写しの同期は両立しない）", f), format!("`{}` is updated under atomic {{ .. }} (indivisible cross-core updates cannot keep a mirror in step)", f)));
                }
            }
            // #[no_column]: 道筋の途中のどのフィールドでも / #[no_column] on any field along the path
            let mut t = elem.clone();
            for (k, f) in p.iter().enumerate() {
                let Ty::Struct(sid) = t else { break };
                let info = &self.s.t.structs[sid];
                let Some((fi, fd)) = info.field(f) else { break };
                if info.no_column.get(fi).copied().unwrap_or(false) {
                    let fname = p[..=k].join(".");
                    return Some((format!("`{}` に #[no_column]（書き込みの多いフィールド）", fname), format!("`{}` is #[no_column] (a write-heavy field)", fname)));
                }
                t = fd.ty.clone();
            }
        }
        None
    }
}
