//! 文と式の C への下ろし（関数本体・ブロック・let・代入・制御・match・ループ・値と場所・呼び出し・組み込み・メソッド）
//! lowering statements and expressions to C (function bodies, blocks, let, assignment, control flow, match, loops, values and places, calls, builtins, methods)
//!
//! src/codegen.rs から分けた部分（2026-12、生成 C は 1 バイトも変わらない。docs/ARCHITECTURE.md）
//! split out of src/codegen.rs (December 2026; the generated C does not change by a single byte; docs/ARCHITECTURE.md)
use super::*;

impl<'a, 'p> Cg<'a, 'p> {
    pub(super) fn gen_fn(&mut self, fi: usize, fd: &FnDef) -> String {
        // 1 回目: ラッチ（遅延フォールト）を使うかだけを調べる。出力・集計は捨てる
        // first pass: only find out whether the function uses the latch (deferred faults); output and counts are discarded
        let saved_report = self.report.clone();
        let saved_reduce = (self.reduce_out.clone(), self.reduce_n);
        self.flt_known = None;
        self.gc_known = None;
        let _ = self.gen_fn_pass(fi, fd);
        let used = self.flt_used;
        let gc_used = self.gc_used;
        self.report = saved_report;
        self.reduce_out = saved_reduce.0;
        self.reduce_n = saved_reduce.1;
        // 2 回目: 本番。ラッチを使わない関数にはコミット点も `_flt` も出ない
        // second pass: the real one; a function that does not use the latch gets no commit points and no `_flt`
        self.flt_known = Some(used);
        self.gc_known = Some(gc_used);
        self.gen_fn_pass(fi, fd)
    }

    /// ラッチを使う関数を生成中か（1 回目は「使う」とみなす） / whether the latch is in use (assumed in the first pass)
    pub(super) fn flt_on(&self) -> bool {
        self.flt_known.unwrap_or(true)
    }

    /// コミット点: ラッチが立っていればここで止める / a commit point: stop here if the latch is set
    pub(super) fn commit(&mut self, site: &str) {
        // このコミット点のエラーの道で解放する一時値（catch_fault の中と、そこから呼ばれる関数だけが登録する）
        // temporaries to drop on the error path of this commit point (registered only inside catch_fault and the functions
        // it calls)
        let temps = std::mem::take(&mut self.commit_temps);
        if self.flt_on() {
            // catch_fault の中: 止めずに区間の後始末へ局所的に飛ぶ（区間の中で宣言した値を解放してから goto）
            // inside catch_fault: no stop; a local jump to the section's handler (dropping the values declared inside first)
            if let Some((label, _code, depth)) = self.catch_stack.last().cloned() {
                self.emit("if (FASCON_UNLIKELY(_flt != 0u)) {");
                self.ind += 1;
                self.emit_temp_drops(&temps);
                self.emit_drops_from(depth);
                self.emit(format!("goto {};", label));
                self.ind -= 1;
                self.emit("}");
                return;
            }
            // 直前の行がすでにコミット点なら重ねない（間でラッチが立つことはない）
            // skip when the previous line is already a commit point (nothing can latch in between)
            if self.lines.last().map_or(false, |l| l.trim_start().starts_with("F20_COMMIT(_flt,")) {
                return;
            }
            // catch_fault から呼ばれうる関数: 止めずにラッチを保留へ移して戻る（呼び出し元が自分のラッチに取り込む。大域脱出なし）
            // a function catch_fault may call: move the latch to the pending word and return (the caller takes it into its
            // own latch; no non-local exit)
            if self.propagate_fns.contains(&self.cur_fn) {
                let ret = self.ret_ty.clone();
                self.emit("if (FASCON_UNLIKELY(_flt != 0u)) {");
                self.ind += 1;
                self.emit_temp_drops(&temps);
                self.emit_drops_from(0);
                self.emit_rewinds();
                let c = self.c("ラッチを呼び出し元へ渡して戻る", "hand the latch to the caller and return");
                if matches!(ret, Ty::Unit | Ty::Never) {
                    self.emit(format!("fascon__flt_pending |= _flt; return; /* {} */", c));
                } else {
                    let z = self.zero_value(&ret);
                    let rc = self.cdecl(&ret, "_z");
                    self.emit(format!("fascon__flt_pending |= _flt; {{ {} = {}; return _z; }} /* {} */", rc, z, c));
                }
                self.ind -= 1;
                self.emit("}");
                return;
            }
            // #[syscall(N)] の本体: ラッチの異常はカーネルを止めず、errno で EL0 へ返す（信頼できない値で止まらない）
            // the body of a #[syscall(N)]: a latched fault does not stop the kernel but returns an errno to EL0
            if let Some(rc) = self.syscall_v2_ret.clone() {
                self.emit("if (FASCON_UNLIKELY(_flt != 0u)) {");
                self.ind += 1;
                self.emit_drops_from(0);
                self.emit_rewinds();
                self.emit(format!("return ({}){{ .is_some = false, .err = f20_fault_errno(_flt) }}; /* {} */", rc, self.c("ラッチの異常 → Err(errno)", "a latched fault → Err(errno)")));
                self.ind -= 1;
                self.emit("}");
                return;
            }
            self.emit(format!("F20_COMMIT(_flt, {});", site));
        }
    }

    /// コミット点より前に評価を済ませる: ラッチ付きアクセスを含む値を一時変数へ出す
    /// finish evaluation before a commit point: hoist a value that contains a latched access into a temporary
    pub(super) fn effect_arg(&mut self, before: u32, t: &Ty, v: String) -> String {
        if self.flt_on() && self.at_count > before {
            self.hoist_any(t, &v)
        } else {
            v
        }
    }

    /// 型をそのまま C の型にして一時変数へ（配列は先頭要素へのポインタ） / hoist with the plain C type (arrays as element pointers)
    pub(super) fn hoist_any(&mut self, t: &Ty, v: &str) -> String {
        if is_simple_c(v) || matches!(t, Ty::Unit | Ty::Never) || v == "(void)0" {
            return v.to_string();
        }
        let n = self.new_tmp("t");
        let ct = self.cty(t);
        let d = if ct.ends_with('*') { format!("{}{}", ct, n) } else { format!("{} {}", ct, n) };
        self.emit(format!("{} = {};", d, v));
        n
    }

    pub(super) fn gen_fn_pass(&mut self, fi: usize, fd: &FnDef) -> String {
        let f = self.s.t.fns[fi].clone();
        if f.stub {
            return self.gen_svc_stub(fi, fd);
        }
        self.flt_used = false;
        self.at_count = 0;
        self.lines.clear();
        self.ind = 1;
        self.tmp = 0;
        self.names.clear();
        self.used.clear();
        self.scopes.clear();
        self.loops.clear();
        self.frame_marks.clear();
        self.exit_mirror.clear();
        self.arena_cap = None;
        self.arena_cap_out = None;
        self.own_frame = false;
        self.ret_ty = f.ret.clone();
        self.catch_stack.clear();
        self.cur_fn = fi;
        self.spectre_idx = if self.o.profile == crate::target::Profile::GenericOs { crate::universal::spectre_taint(self.s, fi) } else { HashSet::new() };
        if self.propagate_fns.contains(&fi) {
            self.flt_used = true;
        }
        self.syscall_v2_ret = if f.syscall_v2 && matches!(f.ret, Ty::Result(..)) { Some(self.cty(&f.ret.clone())) } else { None };
        if !self.s.catch_sites.is_empty() && self.fn_has_catch(fi) {
            self.flt_used = true;
        }
        self.scopes.push(Vec::new());
        self.used.insert("_flt".to_string());
        for p in &f.params {
            let n = sanitize(&p.name);
            self.used.insert(n.clone());
            self.names.insert(p.bind, n);
            if (self.s.t.needs_drop(&p.ty) || self.crypto_wipe(p.bind)) && !matches!(p.ty, Ty::Ref(..)) {
                self.scopes.last_mut().unwrap().push(p.bind);
            }
        }
        let sig = self.fn_sig(fi);
        let unit = matches!(f.ret, Ty::Unit | Ty::Never);
        // `extern "C"` で公開した関数: C から入ってきた生の Id は入口で validate する（世代 0・範囲外の添字は None = 0）
        // a function exported to C: raw Ids coming in from C are validated at entry (generation 0 or an out-of-range index → None = 0)
        if f.extern_c == Some(true) {
            for p in &f.params {
                let a = match &p.ty {
                    Ty::Id(a) => Some(*a),
                    Ty::Option(i) => match **i {
                        Ty::Id(a) => Some(a),
                        _ => None,
                    },
                    _ => None,
                };
                if let Some(a) = a {
                    let n = self.names.get(&p.bind).cloned().unwrap_or_default();
                    let v = self.validate_c(a, &n);
                    let c = self.c("C から来た生の Id を検証（偽造・古い Id は 0 = None）", "validate a raw Id from C (forged or stale Ids become 0 = None)");
                    self.emit(format!("{} = ({}){}; /* {} */", n, self.id_name(a), v, c));
                }
            }
        }
        if self.flt_known == Some(true) {
            let c = self.c(
                "遅延フォールト（ラッチ）: 0 = 正常。コミット点（外へ影響が出る直前・戻る直前・ループの出口。while / loop は終了条件にも混ぜる）で 0 か確かめる",
                "deferred faults (the latch): 0 = healthy; checked at commit points (right before external effects and returns, and at loop exits; while / loop also fold it into their exit test)"
            );
            self.emit(format!("uint32_t _flt = 0u; /* {} */", c));
        }
        if f.is_main && !self.s.user_mode {
            if let Some(u) = self.s.t.umems.first().cloned() {
                if u.task != usize::MAX {
                    let c = self.c("ユーザーメモリをプラットフォーム層へ渡す（ページ表に差すのは切り替えのとき）", "hand the user memory to the platform layer (it is mapped at task switches)");
                    let first = if self.smp_on() { "[0][0][0]" } else { "[0][0]" };
                    self.emit(format!("fascon_plat_user_register(&fsc_umem_{}{}, UMEM_{}_SIZE, UMEM_{}_VA, ARENA_{}_CAP); /* {} */", u.name, first, u.name, u.name, self.s.t.arenas[u.task].name, c));
                }
            }
            if self.s.t.fns.iter().any(|g| g.syscall.is_some() && !g.stub) {
                let c = self.c("システムコール表をプラットフォーム層へ渡す", "hand the system call table to the platform layer");
                self.emit(format!("fascon_plat_syscall_register(fascon2_syscall_table, 256u); /* {} */", c));
            }
            if let Some(tf) = self.s.t.fns.iter().position(|g| g.trap) {
                let c = self.c("EL0 の例外のハンドラ", "the handler of EL0 exceptions");
                let h = if self.s.t.fns[tf].trap_v2 && matches!(self.s.t.fns[tf].params.first().map(|p| &p.ty), Some(Ty::Id(_))) { format!("fsc_trapent_{}", self.s.t.fns[tf].name) } else { self.fn_c_names[&tf].clone() };
                self.emit(format!("fascon_plat_trap_register({}); /* {} */", h, c));
            }
        }
        if f.is_main && self.o.board {
            let c = self.c("board.toml の装置の窓を登録する（bind_mmio が受け付ける範囲）", "register the board.toml device windows (the ranges bind_mmio accepts)");
            self.emit(format!("fascon_board_init(); /* {} */", c));
        }
        if f.is_main && self.o.profile == crate::target::Profile::Hpc {
            let c = self.c("管理コア（コア 0）のピン留めと、コアごとのメモリの NUMA ローカルな固定", "pin the management core (core 0) and bind its per-core memory NUMA-locally");
            self.emit(format!("f20_hpc_core_enter(); /* {} */", c));
            let nodes: Vec<(String, u32)> = self.s.hpc.as_ref().map(|h| h.numa_arenas.iter().map(|&(a, nd)| (self.s.t.arenas[a].name.clone(), nd)).collect()).unwrap_or_default();
            for (n, nd) in nodes {
                let c = self.c(&format!("#[numa_node({})]: 表を NUMA ノード {} の物理メモリへ固定する（MPOL_BIND）", nd, nd), &format!("#[numa_node({})]: bind the table to the physical memory of NUMA node {} (MPOL_BIND)", nd, nd));
                self.emit(format!("(void)fascon_plat_numa_bind((void *)&arena_{n}, sizeof arena_{n}, {nd}u); /* {c} */", n = n, nd = nd, c = c));
            }
        }
        if f.is_main {
            for ai in 0..self.s.t.arenas.len() {
                if self.mag_arena(ai) {
                    let n = self.s.t.arenas[ai].name.clone();
                    let c = self.c("Per-CPU マガジンの記述子と、仮想番地を予約した表の管理情報の写し", "the per-CPU magazine descriptor and the mapping of the VA-reserved table's bookkeeping");
                    self.emit(format!("arena_{}_mag_init(); /* {} */", n, c));
                }
            }
        }
        if f.is_main && self.s.t.fns.iter().any(|g| g.irq.is_some()) {
            let c = self.c("割り込み表をプラットフォーム層へ渡す", "hand the interrupt table to the platform layer");
            self.emit(format!("fascon_plat_irq_register(fascon2_irq_table, fascon2_irq_count); /* {} */", c));
        }
        // fascon-gc: 根の枠（gc_arena を使わないプログラム・関数には出ない） / fascon-gc: the root frame (absent in programs
        // and functions without gc_arena)
        self.gc_used = false;
        self.gc_k = 0;
        self.gc_pending.clear();
        self.gc_prologue(fi);
        // 暗号モード: crypto:: の境界の呼び出しがある関数は、すべての出口でライブラリが使ったスタックを消す（256 バイト単位）
        // crypto mode: a function with crypto:: boundary calls zeroes the stack the library used on every exit (in
        // 256-byte steps)
        self.scrub_now = self.s.crypto.as_ref().and_then(|c| c.scrub.get(&fi).copied()).map(|b| (b + 255) / 256 * 256);
        if let Some(b) = self.scrub_now {
            self.scrub_sizes.insert(b);
        }
        // 呼び出しリージョン: 入口でバンプアリーナの先頭を印に取り、すべての出口で印へ戻す（O(1) の一括解放）
        // call regions: take the bump arenas' tops as marks at entry and reset them at every exit (an O(1) bulk free)
        self.rewinds = self.s.call_regions.get(fi).cloned().unwrap_or_default();
        for b in self.rewinds.clone() {
            let bn = self.s.t.arenas[b].name.clone();
            self.used.insert(format!("_bm_{}", bn));
            let c = self.c(
                &format!("呼び出しリージョン: この関数が {} から確保したものは、戻るときに先頭を印へ戻す 1 回の格納でまとめて解放", bn),
                &format!("call region: everything this function allocates from {} is released at once by one store that resets the top to this mark when it returns", bn),
            );
            self.emit(format!("const uint32_t _bm_{n} = arena_{n}.st.top; /* {c} */", n = bn, c = c));
            if self.flt_known.is_some() && !self.report.call_regions.iter().any(|(fname, an)| *fname == f.name && *an == bn) {
                self.report.call_regions.push((f.name.clone(), bn));
            }
        }
        let end_site = self.site(Span::new(fd.span.hi.saturating_sub(1), fd.span.hi));
        if unit {
            self.block_stmts(&fd.body, None);
            self.commit(&end_site);
            self.emit_rewinds();
            self.emit_scrub();
        } else {
            let rv = self.new_tmp("rv");
            let decl = self.cdecl(&f.ret, &rv);
            let ret_ty = f.ret.clone();
            if self.gc_on() && self.gc_own_root(&ret_ty) {
                // fascon-gc: 戻り値の入れ物も根（末尾の式を入れてから、スコープの終わりの解放の #[on_drop] が回収しても漏れない）
                // fascon-gc: the return slot is a root too (after the tail is stored, an #[on_drop] at scope end may collect)
                let z = self.zero_value(&ret_ty);
                self.emit(format!("{} = {};", decl, z));
                self.gc_root_slot(&ret_ty, &rv);
            } else {
                self.emit(format!("{};", decl));
            }
            self.block_stmts(&fd.body, Some(&rv));
            self.commit(&end_site);
            self.emit_rewinds();
            self.emit_scrub();
            let rv2 = rv.clone();
            self.emit(format!("return {};", rv2));
        }
        let body = std::mem::take(&mut self.lines).join("\n");
        let body = if body.contains("@GCN@") { body.replace("@GCN@", &format!("{}u", self.gc_k)) } else { body };
        self.gc_pending.clear();
        let kind = if f.is_main { self.c("エントリポイント（BSP から呼ばれる）", "entry point (called by the BSP)") } else { String::new() };
        format!(
            "/* {} {}: fn {}{} */\n{} {{\n{}\n}}\n\n",
            self.c("line", "line"),
            self.line_of(fd.span),
            fd.name,
            if kind.is_empty() { String::new() } else { format!(" — {}", kind) },
            if f.is_main { sig } else { format!("static {}", sig) },
            body
        )
    }

    /// 呼び出しリージョンの出口: バンプアリーナの先頭を入口の印へ戻す / the exit of a call region: reset the bump arenas'
    /// tops to the marks taken at entry
    pub(super) fn emit_rewinds(&mut self) {
        for b in self.rewinds.clone() {
            let bn = self.s.t.arenas[b].name.clone();
            let c = self.c("一括解放（1 回の格納）", "bulk release (one store)");
            self.emit(format!("arena_{n}.st.top = _bm_{n}; /* {c} */", n = bn, c = c));
        }
    }

    /// ブロックの文を出す（関数本体用・スコープの解放付き） / emit a block's statements (with scope drops)
    pub(super) fn block_stmts(&mut self, b: &Block, dest: Option<&str>) {
        let keep = b.stmts.len() - if b.tail.is_none() { self.trailing_accel_release(b) } else { 0 };
        for st in &b.stmts[..keep] {
            self.stmt(st);
        }
        if let Some(t) = &b.tail {
            self.tail_into(t, dest);
        }
        self.emit_scope_drops(self.scopes.len() - 1, "scope end");
    }

    /// 光・量子（photonic_arena / quantum_arena）: ブロックの最後で、そのブロックの let の光モード・量子ビット・光バス・レジスタを
    /// 宣言の逆順に返すだけの文（`quench` / `quench_bus` / `reset` / `reset_reg`）の数。その文は出さず、スコープの出口の自動の
    /// 返却（`if (h != 0u) { arena_N_qreset(h); }`、同じ順序）に任せる。厳格形（--emit-strict-fascon）が書き出す明示の返却が、
    /// 元のソースと同じ C に戻るように（qpu_arena と、ほかのアリーナには効かない）
    /// photonic / quantum (photonic_arena / quantum_arena): the number of statements at the end of a block that only give
    /// back the block's own optical modes, qubits, buses or registers (`quench` / `quench_bus` / `reset` / `reset_reg`) in
    /// reverse declaration order. Those statements are not emitted; the automatic give-back at the scope exit (`if (h != 0u)
    /// { arena_N_qreset(h); }`, in the same order) does the work, so the explicit give-backs written by the strict form
    /// (--emit-strict-fascon) compile to the same C as the original source (no effect on qpu_arena or any other arena)
    pub(super) fn trailing_accel_release(&self, b: &Block) -> usize {
        let decl: Vec<BindId> = b.stmts.iter().filter_map(|st| if let Stmt::Let(l) = st { Some(l.bind) } else { None }).collect();
        let mut n = 0usize;
        let mut prev: Option<usize> = None;
        for st in b.stmts.iter().rev() {
            let Stmt::Expr(e) = st else { break };
            let ExprKind::MethodCall { args, .. } = &e.kind else { break };
            let a = match self.s.methods.get(&e.id) {
                Some(MethodKind::QpuReset(a)) | Some(MethodKind::QpuResetReg(a, _)) => *a,
                _ => break,
            };
            if !self.s.t.arenas[a].accel() || args.len() != 1 {
                break;
            }
            let x = &args[0];
            if !matches!(x.kind, ExprKind::Path(_)) {
                break;
            }
            let Some(Res::Local(bind)) = self.s.res.get(&x.id) else { break };
            let Some(pos) = decl.iter().position(|v| v == bind) else { break };
            if !matches!(self.local(*bind).ty, Ty::Qubit(q) | Ty::QReg(q, _) if q == a) {
                break;
            }
            // 後ろから見て宣言の位置が増えていく（= 宣言の逆順に書いてある） / seen from the back, declaration positions grow
            // (= written in reverse declaration order)
            if prev.map_or(false, |p| pos <= p) {
                break;
            }
            prev = Some(pos);
            n += 1;
        }
        n
    }

    pub(super) fn tail_into(&mut self, t: &Expr, dest: Option<&str>) {
        let tt = self.ty(t);
        match dest {
            Some(d) if tt != Ty::Never && tt != Ty::Unit => {
                let d = d.to_string();
                self.value_into(t, &d);
            }
            _ => self.expr_stmt(t),
        }
    }

    /// 値を変数 d へ代入する（if / match / ブロックは中へ押し込む） / assign a value into d (pushing into if / match / blocks)
    pub(super) fn value_into(&mut self, e: &Expr, d: &str) {
        match &e.kind {
            ExprKind::If { .. } | ExprKind::IfLet { .. } | ExprKind::Match { .. } | ExprKind::Block(_) | ExprKind::Critical(_) | ExprKind::Atomic(_) | ExprKind::RcuRead(_) | ExprKind::CatchFault(_) => self.ctrl(e, Some(d)),
            _ => {
                let v = self.val(e);
                let v = self.coerce(&v, &self.ty(e), None);
                self.emit(format!("{} = {};", d, v));
            }
        }
    }

    pub(super) fn coerce(&self, v: &str, _from: &Ty, _to: Option<&Ty>) -> String {
        v.to_string()
    }

    pub(super) fn emit_scope_drops(&mut self, depth: usize, _why: &str) {
        let locals = self.scopes[depth].clone();
        for b in locals.iter().rev() {
            if let Some(m) = self.exit_mirror.get(b).cloned() {
                self.emit(m);
            }
            let t = self.local(*b).ty.clone();
            let n = self.names.get(b).cloned().unwrap_or_default();
            // フレームに置いた不変の own: 根は差し替えられないので、根の解放（ヘッダの確認）を省き、子だけ解放する
            // an immutable own in the frame: its root cannot be replaced, so skip freeing the root (the header check) and
            // drop only the children
            let frame_imm = self.frame_marks.contains_key(b) && !self.local(*b).mutable;
            let code = if frame_imm {
                match &t {
                    Ty::Own(i) | Ty::DmaOwn(i) => match &**i {
                        Ty::Struct(s) if self.s.t.structs[*s].needs_drop => {
                            self.need_drop.insert(*s);
                            format!("fsc_drop_{}({});", self.s.t.structs[*s].name, n)
                        }
                        // 構造体でない own の中身が own を持つ（`own Option<own Node>` など）: 中身だけ解放する
                        // a non-struct own whose contents hold own (`own Option<own Node>` ...): drop the contents only
                        other if !matches!(other, Ty::Struct(_)) && self.s.t.needs_drop(other) => {
                            let other = other.clone();
                            let place = if matches!(other, Ty::Array(..)) { n.clone() } else { format!("(*{})", n) };
                            self.drop_code(&other, &place)
                        }
                        _ => String::new(),
                    },
                    _ => String::new(),
                }
            } else {
                self.drop_code(&t, &n)
            };
            if !code.is_empty() {
                let moved = self.fr.moved_locals.contains(b);
                let note = if self.s.has_qubit(&t) {
                    // 量子ビット: 測定もリセットもされずに残った量子ビットは |0> へリセットしてスロットを返す / qubits: one left
                    // without measure or reset is reset to |0> and its slot returned
                    self.c(&format!("`{}` のスコープ終了: 残った量子ビットを |0> へリセットしてスロットを返す（測定・リセット・移動済みなら 0 なので何もしない）", self.local(*b).name), &format!("at the end of the scope of `{}`: a qubit still held is reset to |0> and its slot returned (after measure, reset or a move it is 0, so nothing happens)", self.local(*b).name))
                } else if moved {
                    self.c(&format!("`{}` のスコープ終了: 所有リージョンを一括解放（移動済みなら NULL なので何もしない）", self.local(*b).name), &format!("end of `{}`'s scope: bulk-free its own region (a moved value is NULL, so nothing happens)", self.local(*b).name))
                } else {
                    self.c(&format!("`{}` のスコープ終了: 所有リージョンを一括解放", self.local(*b).name), &format!("end of `{}`'s scope: bulk-free its own region", self.local(*b).name))
                };
                self.emit(format!("{} /* {} */", code, note));
                // fascon-gc: 解放した構造体・Option・配列の変数は 0 にする（中の Id も、もう根ではない。own は解放関数が
                // NULL にしている） / fascon-gc: a dropped struct, Option or array variable is cleared to 0 (its Ids stop
                // being roots too; owns were already set to NULL by the drop functions)
                if !frame_imm && self.gc_on() && self.gc_own_root(&t) && !matches!(&t, Ty::Own(_) | Ty::DmaOwn(_)) && !matches!(&t, Ty::Option(i) if Self::opt_niche(i)) {
                    let z = if matches!(t, Ty::Array(..)) { format!("__builtin_memset({}, 0, sizeof {});", n, n) } else { format!("__builtin_memset(&{}, 0, sizeof {});", n, n) };
                    self.emit(format!("{} /* {} */", z, self.c("fascon-gc: 解放した値は根から外れる", "fascon-gc: a dropped value is no longer a root")));
                }
            }
            // fascon-gc: フレームに置いた own は、領域を戻す前に変数を NULL にする（戻した領域を根が指さない）
            // fascon-gc: an own placed in the frame has its variable cleared to NULL before the space is popped (no root
            // points into popped space)
            if frame_imm && self.gc_on() && self.gc_own_root(&t) {
                let z = self.zero_value(&t);
                self.emit(format!("{} = {}; /* {} */", n, z, self.c("fascon-gc: フレームの領域を戻す前に根から外す", "fascon-gc: off the roots before the frame space is popped")));
            }
            if let Some(mark) = self.frame_marks.get(b).cloned() {
                let note = self.c(
                    &format!("`{}` のフレーム領域を印まで戻す（スタックと同じ。ページテーブルには触らない）", self.local(*b).name),
                    &format!("pop `{}`'s frame space back to its mark (like a stack; no page-table work)", self.local(*b).name),
                );
                self.emit(format!("fascon_frame_release({}); /* {} */", mark, note));
            }
            // 暗号モード: 秘密を持つ変数を 0 で埋める（#[secret] の構造体は解放関数が埋める） / crypto mode: zero a variable
            // that holds secrets (#[secret] structs are zeroed by their drop function)
            if self.crypto_wipe(*b) {
                let glue = matches!(&t, Ty::Struct(x) if self.s.t.structs[*x].secret);
                let z = match &t {
                    Ty::Int(_) | Ty::Bool => Some(format!("FASCON_WIPE({});", n)),
                    Ty::Array(..) => Some(format!("fascon_secure_zero({}, sizeof {});", n, n)),
                    Ty::Struct(_) | Ty::Option(_) | Ty::Result(..) if !glue => Some(format!("fascon_secure_zero(&{}, sizeof {});", n, n)),
                    _ => None,
                };
                if let Some(z) = z {
                    let note = if matches!(&t, Ty::Int(_) | Ty::Bool) {
                        self.c(&format!("`{}` は秘密: 0 を入れて asm の壁でレジスタ・置き場を上書き", self.local(*b).name), &format!("`{}` holds a secret: store 0 and overwrite its register or slot behind an asm barrier", self.local(*b).name))
                    } else {
                        self.c(&format!("`{}` は秘密: 揮発性の 0 埋め + バリア", self.local(*b).name), &format!("`{}` holds a secret: volatile zeroing + barrier", self.local(*b).name))
                    };
                    self.emit(format!("{} /* {} */", z, note));
                }
            }
        }
    }

    /// 暗号モードで出口に 0 で埋める変数か（参照は指す先の持ち主が埋める） / whether crypto mode zeroes this variable on exit
    /// (a reference is zeroed by the owner of what it points to)
    pub(super) fn crypto_wipe(&self, b: BindId) -> bool {
        match &self.s.crypto {
            Some(c) => c.binds.contains(&b) && !matches!(self.local(b).ty, Ty::Ref(..)),
            None => false,
        }
    }

    /// エラーの道でだけ出す一時値の解放（コミット点の手前で呼び出しの引数へ移した own・ハンドル、区間の値）。値はまだどの
    /// ローカルにも属さないので、スコープの解放とは重ならない / drops emitted on the error path only (owns and handles
    /// already moved into a call's arguments before its commit point, the section value); the values belong to no local
    /// yet, so they never overlap the scope drops
    pub(super) fn emit_temp_drops(&mut self, temps: &[(Ty, String)]) {
        for (t, v) in temps.iter().rev() {
            let code = self.drop_code(t, v);
            if !code.is_empty() {
                let note = self.c("異常の道: 呼び出しへ渡す前の値を解放（catch_fault の局所回復）", "error path: drop the value not yet handed to its call (catch_fault local recovery)");
                self.emit(format!("{} /* {} */", code, note));
            }
        }
    }

    /// catch_fault の中と、そこから呼ばれる関数で: 次のコミット点のエラーの道で解放する値（呼び出しへ移す一時値）を登録する。
    /// ローカルのまま（スコープの解放が受け持つ）・解放の要らない型・fascon-gc のプログラム（根の扱いは今までどおり）は登録しない
    /// inside catch_fault and the functions it calls: register a value (a temporary about to be handed to a call) to drop
    /// on the error path of the next commit point. Locals (their scope drop owns them), types without drops and fascon-gc
    /// programs (roots stay as they were) are not registered
    pub(super) fn pend_drop(&mut self, t: &Ty, v: &str) {
        if self.gc_on() || !self.s.t.needs_drop(t) || !super::is_c_ident(v) {
            return;
        }
        if self.catch_stack.is_empty() && !self.propagate_fns.contains(&self.cur_fn) {
            return;
        }
        if self.names.values().any(|n| n == v) || self.commit_temps.iter().any(|(_, x)| x == v) {
            return;
        }
        self.commit_temps.push((t.clone(), v.to_string()));
        if let Some(r) = self.catch_recs.last_mut() {
            r.temps += 1;
        }
    }

    pub(super) fn emit_drops_from(&mut self, depth: usize) {
        let n = self.scopes.len();
        for d in (depth..n).rev() {
            self.emit_scope_drops(d, "exit");
        }
        if depth == 0 {
            self.emit_scrub();
        }
    }

    /// ct_eq の整数の引数の値（`&x` なら x、参照の型の式なら中身） / the value of an integer ct_eq argument (x for `&x`, the
    /// referent for an expression of reference type)
    pub(super) fn ct_int(&mut self, a: &Expr) -> String {
        if let ExprKind::Ref { inner, .. } = &a.kind {
            return self.val(inner);
        }
        let x = self.val(a);
        if matches!(self.ty(a), Ty::Ref(..)) {
            format!("(*{})", paren(&x))
        } else {
            x
        }
    }

    /// 暗号モード: 関数の出口で、crypto:: の呼び先が使ったスタック（見積もり）を自分の下で 0 に消す
    /// crypto mode: on a function exit, zero the stack (the estimate) the crypto:: callees used, below this function
    pub(super) fn emit_scrub(&mut self) {
        if let Some(b) = self.scrub_now {
            let c = self.c(
                "crypto:: の呼び先が使ったスタック（退避された秘密の一時値を含む）を 0 で消す",
                "zero the stack the crypto:: callees used (spilled secret temporaries included)",
            );
            self.emit(format!("fascon_stack_scrub_{}(); /* {} */", b, c));
        }
    }

    pub(super) fn declare_local(&mut self, b: BindId) -> String {
        let l = self.local(b).clone();
        let mut base = sanitize(&l.name);
        if base.starts_with('_') && base[1..].chars().next().map_or(false, |c| c.is_ascii_alphabetic()) && base[1..].chars().skip(1).all(|c| c.is_ascii_digit()) {
            base.push_str("_v");
        }
        let mut n = base.clone();
        let mut k = 2;
        while self.used.contains(&n) {
            n = format!("{}_{}", base, k);
            k += 1;
        }
        self.used.insert(n.clone());
        self.names.insert(b, n.clone());
        if (self.s.t.needs_drop(&l.ty) || self.crypto_wipe(b)) && !matches!(l.ty, Ty::Ref(..)) {
            self.scopes.last_mut().unwrap().push(b);
            self.note_catch_drop(b);
        }
        self.gc_note_local(&n, &l.ty);
        n
    }

    /// catch_fault の区間の中で宣言した、解放の要るローカル（エラーの道でも解放される: fascon regions の報告）
    /// a local needing a drop declared inside a catch_fault section (dropped on the error path too: the fascon regions
    /// report)
    pub(super) fn note_catch_drop(&mut self, b: BindId) {
        if self.catch_recs.is_empty() || !self.s.t.needs_drop(&self.local(b).ty) {
            return;
        }
        let l = self.local(b).clone();
        let shown = format!("{}: {}", l.name, self.s.t.display(&l.ty));
        if let Some(r) = self.catch_recs.last_mut() {
            r.drops.push(shown);
        }
    }

    pub(super) fn stmt(&mut self, st: &Stmt) {
        let mark = self.gc_stmt_temps.len();
        self.stmt_inner(st);
        // fascon-gc: 一時値の根は文の終わりまで（値は行き先の変数・スロットへ移っている） / temporaries stay roots until the
        // end of their statement (by then the value lives in its destination variable or slot)
        if self.gc_stmt_temps.len() > mark {
            let ks: Vec<u32> = self.gc_stmt_temps.drain(mark..).collect();
            let c = self.c("文の終わり: 一時値の根を外す", "end of statement: the temporaries stop being roots");
            let list: Vec<String> = ks.iter().map(|k| format!("_gcp[{}] = NULL;", k)).collect();
            self.emit(format!("{} /* {} */", list.join(" "), c));
        }
    }

    pub(super) fn stmt_inner(&mut self, st: &Stmt) {
        match st {
            Stmt::Let(l) => {
                let t = self.local(l.bind).ty.clone();
                match &l.init {
                    Some(init) => {
                        let it = self.ty(init);
                        if it == Ty::Never {
                            self.expr_stmt(init);
                            let n = self.declare_local(l.bind);
                            let d = self.cdecl(&t, &n);
                            self.emit(format!("{}; (void){};", d, n));
                            return;
                        }
                        if let Ty::Array(..) = t {
                            self.let_array(l, init, &t);
                            return;
                        }
                        if let (ExprKind::Own(_) | ExprKind::OwnAlloc(_), Ty::Own(_)) = (&init.kind, &t) {
                            if !self.fr.moved_locals.contains(&l.bind) {
                                // エスケープしない own: フレームリージョンに置く（印を取り、スコープの終わりに戻す）
                                // a non-escaping own: placed in the frame region (take a mark, pop back to it at scope end)
                                let mark = self.new_tmp("fm");
                                let note = self.c(
                                    &format!("`{}` はどこへも移動しない（エスケープ解析）→ フレームリージョンから確保", self.local(l.bind).name),
                                    &format!("`{}` is never moved (escape analysis) → allocated from the frame region", self.local(l.bind).name),
                                );
                                self.emit(format!("uint8_t *{} = fascon_frame_mark(); /* {} */", mark, note));
                                self.own_frame = true;
                                let v = self.val(init);
                                self.own_frame = false;
                                let n = self.declare_local(l.bind);
                                let d = self.cdecl(&t, &n);
                                self.emit(format!("{} = {};", d, v));
                                self.frame_marks.insert(l.bind, mark);
                                let line = self.line_of(init.span);
                                let sname = self.s.t.display(&t);
                                self.report.frame_sites.push((line, sname));
                                return;
                            }
                        }
                        match &init.kind {
                            ExprKind::If { .. } | ExprKind::IfLet { .. } | ExprKind::Match { .. } | ExprKind::Block(_) | ExprKind::Critical(_) | ExprKind::Atomic(_) | ExprKind::RcuRead(_) | ExprKind::CatchFault(_) => {
                                let n = self.declare_local_deferred(l.bind);
                                let d = self.cdecl(&t, &n);
                                // fascon-gc: own の先まで根にする変数は、値が入る前（分岐の中で回収が起きても）NULL / 0
                                // fascon-gc: a variable followed behind own is NULL / 0 until it gets its value (even if
                                // a branch collects first)
                                if self.gc_on() && self.gc_own_root(&t) {
                                    let z = self.zero_value(&t);
                                    self.emit(format!("{} = {};", d, z));
                                } else {
                                    self.emit(format!("{};", d));
                                }
                                self.ctrl(init, Some(&n));
                                self.activate_local(l.bind);
                            }
                            _ => {
                                let v = self.val(init);
                                let n = self.declare_local(l.bind);
                                let d = self.cdecl(&t, &n);
                                self.emit(format!("{} = {};", d, v));
                            }
                        }
                    }
                    None => {
                        let n = self.declare_local(l.bind);
                        let d = self.cdecl(&t, &n);
                        if self.s.t.needs_drop(&t) {
                            let z = self.zero_value(&t);
                            self.emit(format!("{} = {};", d, z));
                        } else {
                            self.emit(format!("{};", d));
                        }
                    }
                }
            }
            Stmt::Expr(e) => self.expr_stmt(e),
        }
    }

    /// 初期化が終わるまで解放対象にしない宣言 / a declaration not registered for drop until initialized
    pub(super) fn declare_local_deferred(&mut self, b: BindId) -> String {
        let n = self.declare_local(b);
        if let Some(s) = self.scopes.last_mut() {
            s.retain(|x| *x != b);
        }
        n
    }

    pub(super) fn activate_local(&mut self, b: BindId) {
        let t = self.local(b).ty.clone();
        if self.s.t.needs_drop(&t) {
            self.scopes.last_mut().unwrap().push(b);
        }
    }

    /// 文として評価する（値は捨てる） / evaluate as a statement (value discarded)
    pub(super) fn expr_stmt(&mut self, e: &Expr) {
        match &e.kind {
            ExprKind::If { .. } | ExprKind::IfLet { .. } | ExprKind::Match { .. } | ExprKind::Block(_) | ExprKind::Critical(_) | ExprKind::Atomic(_) | ExprKind::RcuRead(_) | ExprKind::CatchFault(_) => self.ctrl(e, None),
            ExprKind::While { .. } | ExprKind::Loop { .. } | ExprKind::For { .. } => self.loop_stmt(e),
            ExprKind::VolatileBypass(b) => {
                self.emit("{");
                self.ind += 1;
                self.emit("FASCON_BYPASS_ENTER();");
                self.scopes.push(Vec::new());
                self.block_stmts(b, None);
                self.scopes.pop();
                self.emit("FASCON_BYPASS_EXIT();");
                self.ind -= 1;
                self.emit("}");
            }
            ExprKind::Assign { op, lhs, rhs } => self.assign(*op, lhs, rhs),
            ExprKind::Break => {
                let (depth, label) = match self.loops.last() {
                    Some(l) => (l.depth, l.brk_label.clone()),
                    None => (0, None),
                };
                self.emit_drops_from(depth);
                match label {
                    Some(lb) => {
                        if let Some(l) = self.loops.last_mut() {
                            l.brk_used = true;
                        }
                        self.emit(format!("goto {};", lb));
                    }
                    None => self.emit("break;"),
                }
            }
            ExprKind::Continue => {
                let (depth, label) = match self.loops.last() {
                    Some(l) => (l.depth, l.cont_label.clone()),
                    None => (0, None),
                };
                self.emit_drops_from(depth);
                match label {
                    Some(lb) => self.emit(format!("goto {};", lb)),
                    None => self.emit("continue;"),
                }
            }
            ExprKind::Return(v) => {
                let site = self.site(e.span);
                match v {
                    Some(v) => {
                        let rt = self.ret_ty.clone();
                        if self.ty(v) == Ty::Never {
                            self.expr_stmt(v);
                            return;
                        }
                        let before = self.at_count;
                        let val = self.val(v);
                        let latched = self.flt_on() && self.at_count > before;
                        // 巻き戻す前に戻り値を求め終える（戻り値の式がバンプアリーナを読んでもよいように）
                        // finish computing the return value before rewinding (the expression may read a bump arena)
                        let drops = self.scopes.iter().any(|s| !s.is_empty());
                        let wipes = self.s.crypto.is_some() && (self.scopes.iter().flatten().any(|b| self.crypto_wipe(*b)) || self.scrub_now.is_some());
                        let tmp = if wipes {
                            // 戻り値を先に写してから秘密の変数を 0 で埋める / copy the return value first, then zero the secret variables
                            self.hoist_force(&rt, &val)
                        } else if drops && self.gc_on() && self.gc_own_root(&rt) {
                            // fascon-gc: 戻り値を根にしてから残りのローカルを解放する（#[on_drop] が回収しうる）
                            // fascon-gc: root the return value, then drop the remaining locals (an #[on_drop] may collect)
                            let n = self.hoist_force(&rt, &val);
                            self.gc_root_slot(&rt, &n);
                            n
                        } else if drops || latched || !self.rewinds.is_empty() {
                            self.hoist(&rt, &val)
                        } else {
                            val
                        };
                        self.commit(&site);
                        self.emit_drops_from(0);
                        self.emit_rewinds();
                        self.emit(format!("return {};", tmp));
                    }
                    None => {
                        self.commit(&site);
                        self.emit_drops_from(0);
                        self.emit_rewinds();
                        self.emit("return;");
                    }
                }
            }
            _ => {
                let t = self.ty(e);
                let v = self.val(e);
                if v.is_empty() {
                    return;
                }
                if self.s.t.needs_drop(&t) && !crate::sema::is_place_expr(e) {
                    // 使わない own の値はその場で解放 / an unused own value is dropped immediately
                    let tmp = self.hoist(&t, &v);
                    let d = self.gc_drop_temp(&t, &tmp);
                    self.emit(format!("{} /* {} */", d, self.c("使われない値をその場で解放", "drop an unused value immediately")));
                } else if t == Ty::Unit || t == Ty::Never || t.is_err() {
                    if v != "(void)0" {
                        self.emit(format!("{};", v));
                    }
                } else if crate::sema::is_place_expr(e) || matches!(e.kind, ExprKind::Int(..) | ExprKind::Float(..) | ExprKind::Bool(_) | ExprKind::Str(_)) {
                    self.emit(format!("(void){};", v));
                } else if v.ends_with(')') && !v.starts_with('(') {
                    self.emit(format!("(void){};", v));
                } else {
                    self.emit(format!("(void)({});", v));
                }
            }
        }
    }

    pub(super) fn hoist(&mut self, t: &Ty, v: &str) -> String {
        if is_simple_c(v) {
            return v.to_string();
        }
        let n = self.new_tmp("t");
        let d = self.cdecl(t, &n);
        self.emit(format!("{} = {};", d, v));
        n
    }

    // ───────────── 制御構造 / control flow ─────────────

    pub(super) fn ctrl(&mut self, e: &Expr, dest: Option<&str>) {
        match &e.kind {
            ExprKind::Block(b) => {
                self.emit("{");
                self.ind += 1;
                self.scopes.push(Vec::new());
                self.block_stmts(b, dest);
                self.scopes.pop();
                self.ind -= 1;
                self.emit("}");
            }
            // 閉じた区間: 割り込みの状態を退避し、ブロックのどの出口（末尾・break・continue・return）でも戻す。出口の
            // 復帰は C の cleanup 属性に任せるので、出口ごとのコードは要らない
            // a closed section: save the interrupt state and restore it at every exit of the block (its end, break,
            // continue, return). The restore is left to the C cleanup attribute, so no per-exit code is needed
            ExprKind::Critical(b) => {
                let n = self.new_tmp("cs");
                let c = self.c("閉じた区間: 割り込まれない", "closed section: not interrupted");
                self.emit("{");
                self.ind += 1;
                self.emit(format!("F20_CRITICAL({}); /* critical — {} */", n, c));
                self.scopes.push(Vec::new());
                self.block_stmts(b, dest);
                self.scopes.pop();
                self.ind -= 1;
                self.emit("}");
            }
            ExprKind::Atomic(b) => self.lower_atomic(e, b, dest),
            ExprKind::RcuRead(b) => {
                let n = self.new_tmp("rcu");
                let c = self.c(
                    "RCU の読み手: プリエンプション禁止。&T の読み出しだけ（書き込み・解放は F3202 でコンパイル時に拒否済み）。区間のどの出口でも抜ける",
                    "RCU reader: preemption disabled; &T reads only (writes and frees were rejected at compile time by F3202); left at every exit of the section",
                );
                self.emit("{");
                self.ind += 1;
                self.emit(format!("F20_RCU_READ({}); /* rcu_read — {} */", n, c));
                self.scopes.push(Vec::new());
                self.gc_rcu_depth += 1;
                self.block_stmts(b, dest);
                self.gc_rcu_depth -= 1;
                self.scopes.pop();
                self.ind -= 1;
                self.emit("}");
            }
            ExprKind::CatchFault(b) => self.lower_catch(e, b, dest),
            ExprKind::If { cond, then, els } => {
                let c = self.val(cond);
                self.emit(format!("if ({}) {{", strip_all_parens(&c)));
                self.branch_block(then, dest);
                match els {
                    Some(el) => {
                        match &el.kind {
                            ExprKind::Block(b) => {
                                self.emit("} else {");
                                self.branch_block(b, dest);
                            }
                            _ => {
                                self.emit("} else {");
                                self.ind += 1;
                                self.scopes.push(Vec::new());
                                self.tail_into(el, dest);
                                self.scopes.pop();
                                self.ind -= 1;
                            }
                        }
                        self.emit("}");
                    }
                    None => self.emit("}"),
                }
            }
            ExprKind::IfLet { pat, scrut, then, els } => {
                let arms: Vec<(Pattern, ArmBody)> = vec![(pat.clone(), ArmBody::B(then)), (Pattern::Wild(e.span), match els {
                    Some(x) => ArmBody::E(x),
                    None => ArmBody::Empty,
                })];
                self.lower_match(scrut, &arms, dest, e.span);
            }
            // seq の本体（2026-12）: 状態の switch の飛び先の表 / the body of a seq (December 2026): a switch jump table on the
            // state
            ExprKind::Match { scrut, arms } if self.s.prog.seq_matches.contains_key(&e.id) => {
                let si = self.s.prog.seq_matches[&e.id];
                self.lower_seq_switch(si, scrut, arms, dest, e.span);
            }
            ExprKind::Match { scrut, arms } => {
                let a: Vec<(Pattern, ArmBody)> = arms.iter().map(|a| (a.pat.clone(), ArmBody::E(&a.body))).collect();
                self.lower_match(scrut, &a, dest, e.span);
            }
            _ => {
                if let Some(d) = dest {
                    let d = d.to_string();
                    self.value_into(e, &d);
                } else {
                    self.expr_stmt(e);
                }
            }
        }
    }

    pub(super) fn branch_block(&mut self, b: &Block, dest: Option<&str>) {
        self.ind += 1;
        self.scopes.push(Vec::new());
        self.block_stmts(b, dest);
        self.scopes.pop();
        self.ind -= 1;
    }

    /// seq の本体: `switch (状態)` の飛び先の表。ステップは case、完了の状態は true を返す case、それ以外（ビットの反転・
    /// 初期化忘れで壊れた状態）は default でパニック 0x0017。各 case の本体はふつうのブロックとして下ろす（next / done は
    /// 状態を書いてからふつうの return と同じ出口の後始末・コミット点を通る）
    /// the body of a seq: a `switch (state)` jump table. Steps are cases, the done state is a case returning true, and
    /// anything else (a state corrupted by a flipped bit or a missing initialization) stops in default with panic 0x0017.
    /// Each case body is lowered as an ordinary block (next / done write the state, then go through the same exit clean-up
    /// and commit point as any return)
    pub(super) fn lower_seq_switch(&mut self, si: usize, scrut: &Expr, arms: &[Arm], dest: Option<&str>, sp: Span) {
        let info = self.s.prog.seqs[si].clone();
        let it = match self.ty(scrut).strip_ref() {
            Ty::Int(i) => *i,
            _ => info.state_ty,
        };
        let v = self.val(scrut);
        let c = self.c(
            &format!("seq {}: 状態 {} の飛び先の表（ステップ {} 個 + 完了 {} + 壊れた状態のパニック）", info.name, info.state_text, info.steps.len(), info.done),
            &format!("seq {}: the jump table on the state {} ({} steps + done {} + a panic for a corrupted state)", info.name, info.state_text, info.steps.len(), info.done),
        );
        self.emit(format!("switch ({}) {{ /* {} */", v, c));
        for arm in arms {
            match &arm.pat {
                Pattern::Int(k, _) => {
                    let lit = self.int_lit_c(*k, it, None);
                    if *k as u128 == info.done {
                        let c = self.c("完了: もう一度呼んでも true", "done: calling again gives true");
                        self.emit(format!("case {}: {{ /* {} */", lit, c));
                    } else {
                        let c = self.c(&format!("ステップ {}", k), &format!("step {}", k));
                        self.emit(format!("case {}: {{ /* {} */", lit, c));
                    }
                    self.ind += 1;
                    self.scopes.push(Vec::new());
                    match &arm.body.kind {
                        ExprKind::Block(b) => self.block_stmts(b, dest),
                        _ => {
                            self.tail_into(&arm.body, dest);
                            self.emit_scope_drops(self.scopes.len() - 1, "arm end");
                        }
                    }
                    self.scopes.pop();
                    self.emit("break;");
                    self.ind -= 1;
                    self.emit("}");
                }
                _ => {
                    let c = self.c("どのステップでも完了でもない状態（ビットの反転・初期化忘れ）: その場で止める", "a state that is neither a step nor done (a flipped bit, a missing initialization): stop here");
                    self.emit(format!("default: {{ /* {} */", c));
                    self.ind += 1;
                    let site = self.site(sp);
                    self.commit(&site);
                    let msg = c_escape(&format!("seq {}: the state {} is not one of its steps", info.name, info.state_text));
                    self.emit(format!("fascon_panic(FASCON_PANIC_SEQ, {}, {});", msg, site));
                    if let Some(d) = dest {
                        self.emit(format!("{} = false;", d));
                    }
                    self.emit("break;");
                    self.ind -= 1;
                    self.emit("}");
                }
            }
        }
        self.emit("}");
    }

    pub(super) fn lower_match(&mut self, scrut: &Expr, arms: &[(Pattern, ArmBody)], dest: Option<&str>, _sp: Span) {
        let st = self.ty(scrut);
        let is_lookup = self.s.lookup_scrut.contains(&scrut.id);
        // Result は常に {is_some, value, err} の構造体（ニッチを使わない）。成功値の型を Option の中身と同じに扱う
        // a Result is always an {is_some, value, err} struct (no niche); its success type is handled like an Option payload
        let is_res = matches!(st.strip_ref(), Ty::Result(..));
        let sline = self.line_of(scrut.span);
        // 対象の表現: (C 式, 種類) / representation of the scrutinee
        enum SK {
            /// NULL かどうかで判定するポインタ（ルックアップ・own のニッチ） / a pointer tested against NULL
            Ptr,
            /// Option 構造体へのポインタ（場所の借用） / pointer to an Option struct (borrowed place)
            OptPtr,
            /// 値として持つ（一時値・コピー） / held by value (temporary or copy)
            Val,
        }
        // get_mut の束縛（列を持つアリーナ）: スコープのどの出口でも写しを作り直す / a get_mut binding into an arena with
        // columns: rebuild the mirror at every exit of its scope
        let mut lookup_mut: Option<usize> = None;
        // 完全列化のアリーナのルックアップ / a lookup into a True-SoA arena
        let mut lookup_ts: Option<usize> = None;
        // 値全体を参照で受ける束縛に渡す、場所への参照（C 式） / the reference to the place (a C expression) given to a
        // binding that takes the whole value by reference
        let mut whole: Option<String> = None;
        // アリーナのスロットの中を指す &mut の束縛（`match @a[i].f { x => .. }`・`if let Some(x) = @a[i].o` など）: 束縛を
        // 通した書き込みが届く列の写しを、そのスコープのどの出口でも作り直す（get_mut の束縛と同じ。借用中は F2502 が
        // その場所と重なる読み出しを禁止しているので、古い写しは誰にも見えない）。ここでは束縛ごとの列の集合を先に求め、
        // 要素ポインタを取っておくよう印を付ける
        // a &mut binding pointing into an arena slot (`match @a[i].f { x => .. }`, `if let Some(x) = @a[i].o`, ...):
        // rebuild the mirrors of the columns its writes reach at every exit of its scope (as for get_mut bindings; F2502
        // forbids reads overlapping the place during the borrow, so the stale mirror is never seen). The column set of
        // each binding is computed first, and the element pointer is marked to be kept
        let mut place_mirror: Vec<(BindId, u64)> = Vec::new();
        let mut place_arena: Option<usize> = None;
        if !is_lookup && crate::sema::is_place_expr(scrut) {
            if let Some((a, root, path)) = self.arena_write_root(scrut) {
                if self.arena_cols.get(a).map_or(false, |c| !c.is_empty()) {
                    for (pat, body) in arms {
                        let b = match pat {
                            Pattern::Some(Some((_, b, _)), _) | Pattern::Bind(_, b, _) | Pattern::Ok(Some((_, b, _)), _) => *b,
                            _ => continue,
                        };
                        if self.local(b).kind != LocalKind::PatRef || !matches!(self.local(b).ty, Ty::Ref(true, _)) {
                            continue;
                        }
                        let mut paths: Vec<Vec<String>> = Vec::new();
                        let known = match body {
                            ArmBody::B(bl) => self.ref_writes_block(b, bl, &mut paths),
                            ArmBody::E(x) => self.ref_writes(b, x, &mut paths),
                            ArmBody::Empty => true,
                        };
                        // 束縛からの道筋の前に、要素から場所までの道筋を付ける（分からない使い方なら場所の下のすべて）
                        // prefix the paths with the path from the element to the place (everything below the place when
                        // the use cannot be followed)
                        let full: Vec<Vec<String>> = if known {
                            paths
                                .iter()
                                .map(|p| {
                                    let mut q = path.clone();
                                    q.extend(p.iter().cloned());
                                    q
                                })
                                .collect()
                        } else {
                            vec![path.clone()]
                        };
                        let mask = self.col_mask(a, &full);
                        if mask != 0 {
                            place_mirror.push((b, mask));
                        }
                    }
                    if !place_mirror.is_empty() {
                        self.arena_cap = Some(root.id);
                        self.arena_cap_out = None;
                        place_arena = Some(a);
                    }
                }
            }
        }
        let bytes_scrut = matches!(self.s.methods.get(&scrut.id), Some(MethodKind::View(..)) | Some(MethodKind::Window(_)));
        let umem_scrut = match self.s.methods.get(&scrut.id) {
            Some(MethodKind::UserMemOf(u)) => Some(*u),
            _ => None,
        };
        let (m, kind, owns) = if let (true, Some(u)) = (is_lookup, umem_scrut) {
            // `@u.of(id)`: そのタスクのユーザーメモリ（カーネルの番地で見た窓）。Id が古ければ NULL → None の腕
            // the user memory of that task (a window at its kernel address); NULL → the None arm for a stale Id
            let idv = match &scrut.kind {
                ExprKind::MethodCall { args, .. } => self.val(&args[0]),
                _ => unreachable!(),
            };
            let un = self.s.t.umems[u].name.clone();
            let n = self.new_tmp("m");
            let w = self.new_tmp("w");
            self.emit(format!("f20_slice_t {};", w));
            self.emit(format!(
                "f20_slice_t *{} = umem_{}_of(&{}, {}); /* {} {}: {} */",
                n,
                un,
                w,
                idv,
                self.c("line", "line"),
                sline,
                self.c("タスクのユーザーメモリの窓（Id が無効なら NULL → None の腕）", "the window over a task's user memory (NULL → the None arm for an invalid Id)")
            ));
            (n, SK::Ptr, false)
        } else if is_lookup && bytes_scrut {
            // ビュー・窓: 収まれば番地、収まらなければ NULL（None の腕） / a view or window: an address when it fits, NULL otherwise
            let (brecv, bargs, mk) = match &scrut.kind {
                ExprKind::MethodCall { recv, args, .. } => (&**recv, args, self.s.methods.get(&scrut.id).copied()),
                _ => unreachable!(),
            };
            let (p, len) = self.bytes_of(brecv);
            let n = self.new_tmp("m");
            match mk {
                Some(MethodKind::View(mutable, sid)) => {
                    let off = self.val(&bargs[1]);
                    let st_name = self.struct_name(sid);
                    self.emit(format!(
                        "{}{} *{} = ({} *)f20_view((uint8_t *)({}), {}, {}, sizeof({})); /* {} {}: {} */",
                        if mutable { "" } else { "const " },
                        st_name,
                        n,
                        st_name,
                        p,
                        len,
                        off,
                        st_name,
                        self.c("line", "line"),
                        sline,
                        self.c("バイト列の上のビュー（範囲外なら NULL → None の腕）", "a view over bytes (NULL → the None arm when out of range)")
                    ));
                }
                _ => {
                    let mutable = matches!(mk, Some(MethodKind::Window(true)));
                    let off = self.val(&bargs[0]);
                    let wl = self.val(&bargs[1]);
                    let w = self.new_tmp("w");
                    self.emit(format!("f20_slice_t {};", w));
                    self.emit(format!(
                        "{}f20_slice_t *{} = f20_window(&{}, (uint8_t *)({}), {}, {}, {}); /* {} {}: {} */",
                        if mutable { "" } else { "const " },
                        n,
                        w,
                        p,
                        len,
                        off,
                        wl,
                        self.c("line", "line"),
                        sline,
                        self.c("窓（範囲外なら NULL → None の腕）", "a window (NULL → the None arm when out of range)")
                    ));
                }
            }
            (n, SK::Ptr, false)
        } else if is_lookup {
            let (recv_args, mk) = match &scrut.kind {
                ExprKind::MethodCall { args, .. } => (args, self.s.methods.get(&scrut.id).copied()),
                _ => unreachable!(),
            };
            let (a, mutable) = match mk {
                Some(MethodKind::ArenaGet(a)) => (a, false),
                Some(MethodKind::ArenaGetMut(a)) => (a, true),
                _ => (0, false),
            };
            if mutable && self.arena_cols.get(a).map_or(false, |c| !c.is_empty()) {
                lookup_mut = Some(a);
            }
            let id = self.val(&recv_args[0]);
            // 完全列化のアリーナ: ルックアップが返すのはスロットに残る部分へのポインタ（束縛のフィールドは列へ行く）
            // a True-SoA arena: the lookup returns a pointer to the part left in the slot (the binding's fields go to the columns)
            let et = if self.tsoa.get(a).map_or(false, |v| !v.is_empty()) {
                lookup_ts = Some(a);
                self.ts_part(a)
            } else {
                self.cty(&self.s.t.arenas[a].elem.clone())
            };
            let n = self.new_tmp("m");
            let an = self.s.t.arenas[a].name.clone();
            if self.fr.proven.contains(&scrut.id) {
                self.emit(format!(
                    "{}{} *{} = arena_{}_slot({}); /* {} {}: {} */",
                    if mutable { "" } else { "const " },
                    et,
                    n,
                    an,
                    id,
                    self.c("line", "line"),
                    sline,
                    self.c("生存が静的に証明された Id なので世代検査なし", "the Id is proven live statically: no generation check")
                ));
                self.report.gen_elided += 1;
            } else {
                self.emit(format!(
                    "{}{} *{} = arena_{}_get({}); /* {} {}: {} */",
                    if mutable { "" } else { "const " },
                    et,
                    n,
                    an,
                    id,
                    self.c("line", "line"),
                    sline,
                    self.c("一時的なルックアップ（古い Id なら NULL → None の腕）", "temporary lookup (a stale Id gives NULL → the None arm)")
                ));
                self.report.gen_lookups += 1;
            }
            (n, SK::Ptr, false)
        } else if crate::sema::is_place_expr(scrut) {
            let inner = match st.strip_ref() {
                Ty::Option(i) => Some((**i).clone()),
                // Result はニッチを使わないので、中身はいつも「ニッチでない Option」と同じ扱い（Unit は uint8_t に置き換える）
                // a Result never uses a niche, so its payload is handled like a non-niche Option payload
                Ty::Result(..) => Some(Ty::Int(IntTy::U8)),
                _ => None,
            };
            // 値全体を束縛するアームの型（コピーできない場所は参照で束縛される: 構造体・own・コピーできない配列や Option）
            // the type of an arm binding the whole value (a place that cannot be copied is bound by reference: structs,
            // own, arrays and Options that cannot be copied)
            let whole_ref: Option<Ty> = arms.iter().find_map(|(p, _)| match p {
                Pattern::Bind(_, b, _) if self.local(*b).kind == LocalKind::PatRef => Some(self.local(*b).ty.clone()),
                _ => None,
            });
            // 書き換えうる参照の束縛があるか（無ければ場所へのポインタは const でよい） / is any binding a mutable reference?
            // (if none, the pointer to the place can be const)
            let any_mut = arms.iter().any(|(p, _)| match p {
                Pattern::Some(Some((_, b, _)), _) | Pattern::Bind(_, b, _) | Pattern::Ok(Some((_, b, _)), _) => matches!(self.local(*b).ty, Ty::Ref(true, _)),
                _ => false,
            });
            if let Some(rt) = whole_ref {
                // 場所への参照を一度だけ作る。参照の C の形は cty(&T)（構造体・Option は場所のアドレス、own・配列は中身への
                // ポインタ）で、addr_place が返す形と同じ。判定と Some(..) の束縛はこの参照を通して読む
                // take the reference to the place once. Its C form is cty(&T) (the address of the place for structs and
                // Options, the pointer to the contents for own and arrays), which is the form addr_place returns; the
                // tests and the Some(..) bindings read through it
                let p = self.addr_place(scrut);
                let r = self.new_tmp("m");
                let d = self.cdecl(&rt, &r);
                let c = self.c("場所を参照で束縛（値は写さない）", "the place, bound by reference (no copy)");
                self.emit(format!("{} = {}; /* {} */", d, p, c));
                whole = Some(r.clone());
                match inner {
                    // Option<Dma<..>>: ハンドル（0 = None）の置き場へのポインタ。None なら NULL
                    // Option<Dma<..>>: the pointer to where the handle (0 = None) is stored; NULL when None
                    Some(Ty::Dma(_) | Ty::GpuBuf(_) | Ty::Qubit(_) | Ty::QReg(..)) => (format!("((*{r}) != 0u ? {r} : NULL)", r = r), SK::Ptr, false),
                    // Option<own T>: 所有ポインタは *r / the owning pointer is *r
                    Some(i) if Self::opt_niche(&i) => (format!("(*{})", r), SK::Ptr, false),
                    Some(_) => (r, SK::OptPtr, false),
                    None => (r, SK::Val, false),
                }
            } else {
                match inner {
                    // Option<Dma<..>> の場所: ハンドルは参照で束縛する（置き場へのポインタ。None なら NULL）
                    // an Option<Dma<..>> place: the handle is bound by reference (a pointer to its storage; NULL when None)
                    Some(Ty::Dma(a) | Ty::GpuBuf(a) | Ty::Qubit(a) | Ty::QReg(a, _)) => {
                        let p = self.addr_place(scrut);
                        let ct = self.id_name(a);
                        let q = self.new_tmp("p");
                        self.emit(format!("{}{} *{} = {};", if any_mut { "" } else { "const " }, ct, q, p));
                        let n = self.new_tmp("m");
                        self.emit(format!("{}{} *{} = (*{} != 0u) ? {} : NULL;", if any_mut { "" } else { "const " }, ct, n, q, q));
                        (n, SK::Ptr, false)
                    }
                    Some(_) if is_res && !self.s.t.is_copy(&st.strip_ref().clone()) => {
                        let p = self.addr_place(scrut);
                        let ct = self.cty(&st.strip_ref().clone());
                        let n = self.new_tmp("m");
                        self.emit(format!("{}{} *{} = {};", if any_mut { "" } else { "const " }, ct, n, p));
                        (n, SK::OptPtr, false)
                    }
                    Some(i) if !self.s.t.is_copy(&i) => {
                        if Self::opt_niche(&i) {
                            let v = self.val(scrut);
                            let ct = self.cty(&st.strip_ref().clone());
                            let n = self.new_tmp("m");
                            self.emit(format!("{}{} = {};", ct, n, v));
                            (n, SK::Ptr, false)
                        } else {
                            let p = self.addr_place(scrut);
                            let ct = self.cty(&st.strip_ref().clone());
                            let n = self.new_tmp("m");
                            self.emit(format!("{}{} *{} = {};", if any_mut { "" } else { "const " }, ct, n, p));
                            (n, SK::OptPtr, false)
                        }
                    }
                    _ => {
                        let v = self.val(scrut);
                        if is_simple_c(&v) && v.chars().next().map_or(false, |c| c.is_ascii_alphabetic()) {
                            // 単純な変数はそのまま判定に使う / a plain variable is tested directly
                            (v, SK::Val, false)
                        } else if let Ty::Array(..) = st.strip_ref() {
                            // C の配列は値で写せないので、先頭要素へのポインタで持つ（値の束縛は memcpy で写す）
                            // a C array cannot be copied by value: hold a pointer to its first element (a by-value
                            // binding copies with memcpy)
                            let at = Ty::Ref(false, Box::new(st.strip_ref().clone()));
                            let n = self.new_tmp("m");
                            let d = self.cdecl(&at, &n);
                            self.emit(format!("{} = {};", d, v));
                            (n, SK::Val, false)
                        } else {
                            let ct = self.cdecl(&st.strip_ref().clone(), "");
                            let n = self.new_tmp("m");
                            self.emit(format!("{}{} = {};", ct, n, v));
                            (n, SK::Val, false)
                        }
                    }
                }
            }
        } else {
            let v = self.val(scrut);
            let n = self.new_tmp("m");
            let d = self.cdecl(&st, &n);
            self.emit(format!("{} = {};", d, v));
            let owns = self.s.t.needs_drop(&st);
            (n, SK::Val, owns)
        };
        // 場所の式の中で取った要素ポインタ（列の写しの作り直しに使う） / the element pointer kept inside the place expression
        // (used to rebuild the column mirrors)
        let place_w: Option<String> = if place_arena.is_some() {
            self.arena_cap = None;
            self.arena_cap_out.take()
        } else {
            None
        };
        let inner_ty = match st.strip_ref() {
            Ty::Option(i) => Some((**i).clone()),
            Ty::Result(i, _) => Some((**i).clone()),
            _ => None,
        };
        // 各アームの条件 / the condition of each arm
        let n_arms = arms.len();
        let mut first = true;
        let mut closed = false;
        let has_catch_all = arms.iter().any(|(p, _)| matches!(p, Pattern::Wild(_) | Pattern::Bind(..)));
        for (k, (pat, body)) in arms.iter().enumerate() {
            let is_last_needed = !has_catch_all && k + 1 == n_arms;
            let cond: Option<String> = match pat {
                Pattern::Wild(_) | Pattern::Bind(..) => None,
                Pattern::Int(v, _) => {
                    let it = match st.strip_ref() {
                        Ty::Int(i) => *i,
                        _ => IntTy::I32,
                    };
                    Some(format!("{} == {}", m, self.int_lit_c(*v, it, None)))
                }
                Pattern::Bool(b, _) => Some(if *b { m.clone() } else { format!("!{}", m) }),
                Pattern::None(_) | Pattern::Some(..) | Pattern::Ok(..) | Pattern::Err(..) => {
                    let some = match kind {
                        SK::Ptr => format!("{} != NULL", m),
                        SK::OptPtr => format!("{}->is_some", m),
                        SK::Val => match &inner_ty {
                            Some(i) if Self::opt_niche(i) && !is_res => match i {
                                Ty::Id(_) | Ty::Dma(_) | Ty::GpuBuf(_) | Ty::Qubit(_) | Ty::QReg(..) => format!("{} != 0u", m),
                                Ty::Str => format!("{}.ptr != NULL", m),
                                _ => format!("{} != NULL", m),
                            },
                            _ => format!("{}.is_some", m),
                        },
                    };
                    if matches!(pat, Pattern::Some(..) | Pattern::Ok(..)) {
                        Some(some)
                    } else {
                        Some(negate(&some))
                    }
                }
            };
            // 網羅済みなら最後のアームは else / when exhaustive, the last arm is a plain else
            let cond = if is_last_needed && !first { None } else { cond };
            match (&cond, first) {
                (Some(c), true) => self.emit(format!("if ({}) {{", c)),
                (Some(c), false) => self.emit(format!("}} else if ({}) {{", c)),
                (None, true) => self.emit("{"),
                (None, false) => self.emit("} else {"),
            }
            first = false;
            self.ind += 1;
            self.scopes.push(Vec::new());
            // 束縛 / bindings
            let mut consumed = false;
            match pat {
                // `Err(e)`: 失敗値（コピーできる型）を値で受ける / the failure value (copyable), bound by value
                Pattern::Err(Some((_, b, _)), _) => {
                    let l = self.local(*b).clone();
                    let n = self.declare_local(*b);
                    let src = match kind {
                        SK::OptPtr => format!("{}->err", m),
                        _ => format!("{}.err", m),
                    };
                    let d = self.cdecl(&l.ty, &n);
                    self.emit(format!("{} = {};", d, src));
                }
                Pattern::Some(Some((_, b, _)), _) | Pattern::Bind(_, b, _) | Pattern::Ok(Some((_, b, _)), _) => {
                    let l = self.local(*b).clone();
                    let n = self.declare_local(*b);
                    let is_some_pat = matches!(pat, Pattern::Some(..) | Pattern::Ok(..));
                    let src = if !is_some_pat {
                        match (&whole, l.kind == LocalKind::PatRef) {
                            (Some(r), true) => r.clone(),
                            _ => m.clone(),
                        }
                    } else {
                        match kind {
                            SK::Ptr => m.clone(),
                            // 配列への参照は先頭要素へのポインタ（配列そのもののアドレスではない） / a reference to an
                            // array is the pointer to its first element (not the address of the array)
                            SK::OptPtr => match &l.ty {
                                Ty::Ref(_, x) if matches!(**x, Ty::Array(..)) => format!("{}->value", m),
                                _ => format!("&{}->value", m),
                            },
                            SK::Val => match &inner_ty {
                                Some(i) if Self::opt_niche(i) && !is_res => m.clone(),
                                _ => format!("{}.value", m),
                            },
                        }
                    };
                    let d = match (&l.ty, lookup_ts) {
                        // `Ok(())` の値（`e?` で Result<(), E> を受けたとき）: C の変数は要らない / the value of `Ok(())`
                        // (when `e?` takes a Result<(), E>): no C variable is needed
                        (Ty::Unit, _) => String::new(),
                        (Ty::Array(..), _) => {
                            let d = self.cdecl(&l.ty, &n);
                            self.emit(format!("{};", d));
                            self.emit(format!("__builtin_memcpy({}, {}, sizeof {});", n, src, n));
                            String::new()
                        }
                        (Ty::Ref(m, _), Some(ta)) if is_some_pat && matches!(kind, SK::Ptr) => {
                            self.bind_arena.insert(*b, ta);
                            format!("{}{} *{}", if *m { "" } else { "const " }, self.ts_part(ta), n)
                        }
                        _ => self.cdecl(&l.ty, &n),
                    };
                    if !d.is_empty() {
                        self.emit(format!("{} = {};", d, src));
                    }
                    if l.kind == LocalKind::PatValue && owns {
                        consumed = true;
                    }
                    if let (Some(a), true) = (lookup_mut, is_some_pat) {
                        // 借用の終わり（このスコープのすべての出口）で、借用中の書き込みが届く列の写しを作り直す（届かなければ
                        // 何もしない）。借用中は F2502 がこのアリーナの読み出しを禁止しているので、古い写しは誰にも見えない
                        // when the borrow ends (every exit of this scope), rebuild the mirrors of the columns the writes made
                        // during the borrow can reach (nothing when none); F2502 forbids reading the arena during the borrow,
                        // so the stale mirror is never seen
                        let mut paths: Vec<Vec<String>> = Vec::new();
                        let known = match body {
                            ArmBody::B(bl) => self.ref_writes_block(*b, bl, &mut paths),
                            ArmBody::E(x) => self.ref_writes(*b, x, &mut paths),
                            ArmBody::Empty => true,
                        };
                        let mask = if known { self.col_mask(a, &paths) } else { self.col_all(a) };
                        if mask != 0 {
                            let call = self.mirror_call(a, &n, mask);
                            let c = self.c(
                                &format!("`{}` の &mut の借用の終わり → 書き込みが届く列の写しを作り直す", l.name),
                                &format!("end of the &mut borrow `{}` → rebuild the column mirrors its writes reach", l.name),
                            );
                            self.exit_mirror.insert(*b, format!("{} /* {} */", call, c));
                            self.scopes.last_mut().unwrap().push(*b);
                            self.report.mirror_sites += 1;
                        }
                    }
                    if let (Some(a), Some(w)) = (place_arena, place_w.clone()) {
                        if let Some(&(_, mask)) = place_mirror.iter().find(|(x, _)| *x == *b) {
                            // スロットの中の場所を指す &mut の束縛: 上と同じく、スコープのどの出口でも写しを作り直す
                            // a &mut binding pointing at a place inside a slot: as above, rebuild at every exit of its scope
                            let call = self.mirror_call(a, &w, mask);
                            let c = self.c(
                                &format!("`{}` の &mut の借用（スロットの中の場所）の終わり → 書き込みが届く列の写しを作り直す", l.name),
                                &format!("end of the &mut borrow `{}` (a place inside the slot) → rebuild the column mirrors its writes reach", l.name),
                            );
                            self.exit_mirror.insert(*b, format!("{} /* {} */", call, c));
                            self.scopes.last_mut().unwrap().push(*b);
                            self.report.mirror_sites += 1;
                        }
                    }
                }
                _ => {}
            }
            if owns && !consumed {
                let d = self.drop_code(&st, &m);
                if !d.is_empty() {
                    self.emit(format!("{} /* {} */", d, self.c("このアームでは使わない値を解放", "drop the value unused in this arm")));
                }
            }
            match body {
                ArmBody::B(b) => self.block_stmts(b, dest),
                ArmBody::E(x) => {
                    match &x.kind {
                        ExprKind::Block(b) => self.block_stmts(b, dest),
                        _ => {
                            self.tail_into(x, dest);
                            self.emit_scope_drops(self.scopes.len() - 1, "arm end");
                        }
                    }
                }
                ArmBody::Empty => {
                    self.emit_scope_drops(self.scopes.len() - 1, "arm end");
                    if self.lines.last().map_or(false, |l| l.trim() == "} else {") {
                        self.lines.pop();
                        self.ind -= 1;
                        self.scopes.pop();
                        self.emit("}");
                        closed = true;
                        break;
                    }
                }
            }
            self.scopes.pop();
            self.ind -= 1;
            if cond.is_none() {
                self.emit("}");
                closed = true;
                break;
            }
        }
        if !closed {
            self.emit("}");
        }
    }

    /// 回数の決まらないループ（loop）の各周回の先頭: ラッチが立っていればループを出る（出口のコミット点で止まる）。
    /// ループ自身の出口と同じ飛び先なので、C コンパイラはこの 2 本を 1 本の分岐にまとめられる
    /// the top of each iteration of a loop without a fixed trip count (`loop`): leave the loop if the latch is set (the
    /// commit point at the exit stops it); it jumps to the same place as the loop's own exits, so the C compiler can merge them
    pub(super) fn loop_latch_exit(&mut self) {
        if self.flt_on() {
            self.report.folded_commits += 1;
            self.ind += 1;
            let c = self.c("ラッチ → ループの出口（出口のコミット点で止める）", "latch → loop exit (stopped by the commit point there)");
            self.emit(format!("if (FASCON_UNLIKELY(!F20_LATCH_OK(_flt))) break; /* {} */", c));
            self.ind -= 1;
        }
    }

    /// 回数の決まったループを出たところのコミット点（中には置かない） / the commit point at the exit of a loop with a fixed
    /// trip count (none inside)
    pub(super) fn exit_commit(&mut self, site: &str) {
        if self.flt_on() {
            self.report.hoisted_commits += 1;
            self.commit(site);
        }
    }

    /// 本体（呼び出し先も含む）が @a の生存スロットの集合を変えるか（alloc / free / remove）
    /// whether the body (callees included) changes the set of live slots of @a (alloc / free / remove)
    pub(super) fn body_changes_liveness(&self, a: usize, b: &Block) -> bool {
        fn ex(cg: &Cg, a: usize, e: &Expr) -> bool {
            match &e.kind {
                ExprKind::MethodCall { .. } => {
                    if let Some(MethodKind::ArenaAlloc(x)) | Some(MethodKind::ArenaFree(x)) | Some(MethodKind::ArenaRemove(x)) = cg.s.methods.get(&e.id) {
                        if *x == a {
                            return true;
                        }
                    }
                }
                ExprKind::Call { .. } => {
                    if let Some(CallKind::User(f)) = cg.s.calls.get(&e.id) {
                        let ef = &cg.s.t.fns[*f].effects;
                        if ef.frees.contains(&a) || ef.allocs.contains(&a) {
                            return true;
                        }
                    }
                }
                _ => {}
            }
            crate::flow::children(e).into_iter().any(|c| match c {
                crate::flow::Child::E(x) => ex(cg, a, x),
                crate::flow::Child::B(b) => bl(cg, a, b),
            })
        }
        fn bl(cg: &Cg, a: usize, b: &Block) -> bool {
            b.stmts.iter().any(|st| match st {
                Stmt::Let(l) => l.init.as_ref().map_or(false, |i| ex(cg, a, i)),
                Stmt::Expr(e) => ex(cg, a, e),
            }) || b.tail.as_ref().map_or(false, |t| ex(cg, a, t))
        }
        bl(self, a, b)
    }

    pub(super) fn loop_stmt(&mut self, e: &Expr) {
        // 並列走査: 読み手として入る（ほかのコアの走査と同時に進む。書き手 = critical は待つ）。どの出口でも抜ける
        // a parallel scan enters as a reader (it runs alongside the scans of other cores; writers = critical wait); it
        // leaves at every exit
        if self.s.par_fors.contains_key(&e.id) && self.par_wrapped != Some(e.id) {
            let n = self.new_tmp("rs");
            let c = self.c("並列走査: 読み手の区間", "parallel scan: a reader section");
            self.emit("{");
            self.ind += 1;
            self.emit(format!("F20_READ_SECTION({}); /* par() — {} */", n, c));
            self.par_wrapped = Some(e.id);
            self.loop_stmt(e);
            self.par_wrapped = None;
            self.ind -= 1;
            self.emit("}");
            return;
        }
        let site = self.site(e.span);
        match &e.kind {
            ExprKind::While { cond, body } => {
                let saved = std::mem::take(&mut self.lines);
                let saved_ind = self.ind;
                self.ind = 0;
                let c = self.val(cond);
                let pre = std::mem::replace(&mut self.lines, saved);
                self.ind = saved_ind;
                let latch = self.flt_on();
                if latch {
                    self.report.folded_commits += 1;
                }
                if pre.is_empty() {
                    if latch {
                        // 条件を評価してからラッチを見る（&& は順序点）。C コンパイラは 2 つの比較を 1 本の分岐にまとめる
                        // evaluate the condition, then look at the latch (&& is a sequence point); the C compiler merges both
                        // compares into one branch
                        self.emit(format!(
                            "while (({}) && F20_LATCH_OK(_flt)) {{ /* {} */",
                            strip_all_parens(&c),
                            self.c("ラッチは終了条件に混ぜる（出口のコミット点で止める）", "the latch is folded into the exit condition (stopped by the commit point at the exit)")
                        ));
                    } else {
                        self.emit(format!("while ({}) {{", strip_all_parens(&c)));
                    }
                } else {
                    self.emit("for (;;) {");
                    self.ind += 1;
                    for l in pre {
                        self.emit(l);
                    }
                    if latch {
                        self.emit(format!("if (!(({}) && F20_LATCH_OK(_flt))) break;", c));
                    } else {
                        self.emit(format!("if (!({})) break;", c));
                    }
                    self.ind -= 1;
                }
                self.loops.push(LoopInfo::new(self.scopes.len(), None));
                self.gc_loop_poll();
                self.branch_block(body, None);
                self.loops.pop();
                self.emit("}");
                self.commit(&site);
            }
            ExprKind::Loop { body } => {
                self.emit("for (;;) {");
                self.loop_latch_exit();
                self.loops.push(LoopInfo::new(self.scopes.len(), None));
                self.gc_loop_poll();
                self.branch_block(body, None);
                self.loops.pop();
                self.emit("}");
                self.commit(&site);
            }
            ExprKind::For { bind, iter, body, .. } => match iter {
                ForIter::Range { lo, hi, inclusive } => {
                    let t = self.local(*bind).ty.clone();
                    let ct = self.cty(&t);
                    let l = self.val(lo);
                    let l = self.hoist(&t, &l);
                    let h = self.val(hi);
                    let h = self.hoist(&t, &h);
                    if !*inclusive {
                        // ループ変数は C の for の中だけで有効（外側の波括弧は不要） / the loop variable lives inside the C for
                        // 回数が決まっているので本体にコミット点は置かず、出口で 1 回 / fixed trip count: one commit at the exit
                        self.scopes.push(Vec::new());
                        let v = self.declare_local(*bind);
                        // #[spe_kernel] の中のループ: ベクトル化の合図（clang。GCC は関数の属性で） / a loop inside a
                        // #[spe_kernel]: a vectorization hint (clang; GCC gets it from the function attribute)
                        if self.s.spe_kernels.contains(&self.cur_fn) {
                            self.emit("F20_SPE_SIMD");
                        }
                        self.emit(format!("for ({} {} = {}; {} < {}; {}++) {{", ct, v, l, v, h, v));
                        self.loops.push(LoopInfo::new(self.scopes.len(), None));
                        self.gc_loop_poll();
                        self.branch_block(body, None);
                        self.loops.pop();
                        self.emit("}");
                        self.scopes.pop();
                        self.exit_commit(&site);
                        return;
                    }
                    self.emit("{");
                    self.ind += 1;
                    self.scopes.push(Vec::new());
                    let v = self.declare_local(*bind);
                    {
                        let lab = self.new_tmp("cont");
                        self.emit(format!("if ({} <= {}) {{", l, h));
                        self.ind += 1;
                        self.emit(format!("{} {} = {};", ct, v, l));
                        self.emit("for (;;) {");
                        self.loops.push(LoopInfo::new(self.scopes.len(), Some(lab.clone())));
                        self.gc_loop_poll();
                        self.branch_block(body, None);
                        self.loops.pop();
                        self.ind += 1;
                        self.emit(format!("{}:", lab));
                        self.emit(format!("if ({} == {}) break;", v, h));
                        self.emit(format!("{}++;", v));
                        self.ind -= 1;
                        self.emit("}");
                        self.ind -= 1;
                        self.emit("}");
                    }
                    self.scopes.pop();
                    self.ind -= 1;
                    self.emit("}");
                    self.exit_commit(&site);
                }
                ForIter::Arena(name, _) => {
                    let a = self.s.t.arena_of_name(name).unwrap_or(0);
                    if self.s.t.arenas[a].bump {
                        // バンプアリーナ: 生きているスロットは 0..top の連続した範囲（ビットマップも世代の検査も要らない）
                        // a bump arena: the live slots are the contiguous range 0..top (no bitmap, no generation check)
                        let idt = self.id_name(a);
                        let i = self.new_tmp("i");
                        self.emit(format!(
                            "/* for .. in {}: {} */",
                            name,
                            self.c(
                                "バンプアリーナは 0..top が生きているスロット。先頭から順に回す（本体が確保すれば top が伸び、その分も回る）",
                                "the live slots of a bump arena are 0..top; visit them in order (when the body allocates, top grows and those are visited too)"
                            )
                        ));
                        self.emit(format!("for (uint32_t {i} = 0u; {i} < arena_{n}.st.top; {i}++) {{", i = i, n = name));
                        self.ind += 1;
                        self.scopes.push(Vec::new());
                        let v = self.declare_local(*bind);
                        self.emit(format!("const {} {} = F20_BID_MAKE(arena_{n}.gen[{i}], {i}, ARENA_{n}_K);", idt, v, n = name, i = i));
                        self.loops.push(LoopInfo::new(self.scopes.len(), None));
                        self.gc_loop_poll();
                        self.emit("{");
                        self.branch_block(body, None);
                        self.emit("}");
                        self.loops.pop();
                        self.scopes.pop();
                        self.ind -= 1;
                        self.emit("}");
                        self.report.bump_loops += 1;
                        self.exit_commit(&site);
                        return;
                    }
                    if let Some(plan) = self.reduction_plan(a, *bind, body) {
                        // 浮動小数点の集計は列で走査できるときだけ（できなければ書いた順のふつうのループ = ビット一致）
                        // a float reduction only when columns serve it (otherwise the plain loop in written order = bit-identical)
                        if plan.fty.is_none() || self.col_use.contains_key(&e.id) {
                            self.emit_reduction(a, &plan, e);
                            return;
                        }
                    }
                    if !self.rmw_off {
                        if let Some(u) = self.rmw_use.get(&e.id).copied() {
                            self.emit_rmw(a, u, e, *bind, body);
                            self.exit_commit(&site);
                            return;
                        }
                    }
                    self.report.bitmap_loops += 1;
                    let idt = self.id_name(a);
                    let dynamic = self.body_changes_liveness(a, body);
                    let w = self.new_tmp("w");
                    let m = self.new_tmp("lm");
                    let i = self.new_tmp("i");
                    let brk = self.new_tmp("brk");
                    self.emit(format!(
                        "/* for .. in {}: {} */",
                        name,
                        self.c(
                            "生存ビットマップを 1 語（64 スロット）ずつ読み、次の生存スロットを ctz で求める（x86-64: TZCNT / AArch64: RBIT + CLZ）。スロットごとの分岐も link[] の読み出しもない",
                            "read the live bitmap one word (64 slots) at a time and find the next live slot with ctz (x86-64: TZCNT / AArch64: RBIT + CLZ); no per-slot branch, no link[] reads"
                        )
                    ));
                    let next = if dynamic {
                        // 本体が @a を確保・解放する: 語を読み直し、今の添字より上の生存スロットだけ残す（解放したものは飛ばし、
                        // 新しく確保したものは今より後ろなら回る = 以前の一般ループと同じ意味）
                        // the body allocates / frees in @a: reload the word and keep only live slots above the current index
                        // (freed ones are skipped, new ones further on are visited = the same meaning as before)
                        format!("{m} = arena_{n}.live[{w}] & f20_above_lowest64({m})", m = m, n = name, w = w)
                    } else {
                        format!("{m} = f20_blsr64({m})", m = m)
                    };
                    let note = if dynamic {
                        self.c("本体が生存スロットを変えるので語を読み直す", "the body changes live slots, so the word is reloaded")
                    } else {
                        self.c("最下位の 1 を消すだけ（BLSR）", "just clear the lowest set bit (BLSR)")
                    };
                    let start = self.rmw_start.take().unwrap_or_else(|| "0u".to_string());
                    self.emit(format!("for (uint32_t {w} = {start}; {w} < F20_LIVE_WORDS_USED(arena_{n}.st.next_unused); {w}++) {{", w = w, n = name, start = start));
                    self.ind += 1;
                    self.emit(format!("for (uint64_t {m} = arena_{n}.live[{w}]; {m} != 0u; {next}) {{ /* {note} */", m = m, n = name, w = w, next = next, note = note));
                    self.ind += 1;
                    self.emit(format!("const uint32_t {i} = ({w} << 6) | f20_ctz64({m});", i = i, w = w, m = m));
                    self.scopes.push(Vec::new());
                    let v = self.declare_local(*bind);
                    self.emit(format!("const {} {} = F20_ID_MAKE(arena_{n}.gen[{i}], {i}, ARENA_{n}_K);", idt, v, n = name, i = i));
                    if self.tsoa.get(a).map_or(false, |x| !x.is_empty()) {
                        self.loop_ix.insert(*bind, i.clone());
                        self.emit(format!("(void){}; /* {} */", v, self.c("証明済みの @a[id] はスロットの添字で引く（Id は使わないこともある）", "proven @a[id] accesses use the slot index (the Id may go unused)")));
                    }
                    self.loops.push(LoopInfo { depth: self.scopes.len(), cont_label: None, brk_label: Some(brk.clone()), brk_used: false });
                    self.gc_loop_poll();
                    // 完全列化の列への一括上書き: 大きな列なら非時間的ストア（出口に F20_SFENCE） / a bulk overwrite of True-SoA
                    // columns: non-temporal stores for large columns (F20_SFENCE at the exit)
                    let nt = match self.nt_fields(a, *bind, body) {
                        Some(fs) => {
                            let (on, ja, en) = self.nt_decide(a, &fs, self.nt_reread.contains(&e.id));
                            let line = self.line_of(e.span);
                            self.report.nt_loops.push((name.clone(), fs.join(", "), line, on, ja, en));
                            if on {
                                self.nt_cur = Some((a, fs));
                            }
                            on
                        }
                        None => false,
                    };
                    self.emit("{");
                    self.arena_loops.push((a, e.span));
                    self.branch_block(body, None);
                    self.arena_loops.pop();
                    self.emit("}");
                    self.nt_cur = None;
                    let li = self.loops.pop().unwrap();
                    self.scopes.pop();
                    self.ind -= 1;
                    self.emit("}");
                    self.ind -= 1;
                    self.emit("}");
                    if nt {
                        self.emit(format!("F20_SFENCE(); /* {} */", self.c("非時間的ストアを、このあとのストアより先に見えるようにする", "make the non-temporal stores visible before any later store")));
                    }
                    if li.brk_used {
                        self.emit(format!("{}:;", brk));
                    }
                    self.exit_commit(&site);
                }
            },
            _ => {}
        }
    }

    // ───────────── 条件付き一括更新（Masked Column RMW） / masked column RMW ─────────────

    /// ソースの一部を 1 行に（C のコメント用） / a piece of the source on one line (for C comments)
    pub(super) fn snippet(&self, sp: Span) -> String {
        let text = self.src.text.get(sp.lo as usize..sp.hi as usize).unwrap_or("");
        let one: String = text.split_whitespace().collect::<Vec<_>>().join(" ");
        let mut out: String = one.chars().take(140).collect();
        if one.chars().count() > 140 {
            out.push_str(" ...");
        }
        out.replace("*/", "* /")
    }

    // ───────────── 代入 / assignment ─────────────

    pub(super) fn assign(&mut self, op: Option<BinOp>, lhs: &Expr, rhs: &Expr) {
        // 書き込み先は読み出しの文脈ではない（古い Id の書き込みは番兵へ） / a write target is never a read context
        self.read_ctx = false;
        let lt = self.ty(lhs);
        // I/O ポートへの書き込み（`com1 = c;` → x86_64: `out dx, al` / AArch64: コンパイラが決めた MMIO）
        // a write to an I/O port (`com1 = c;` → x86_64: `out dx, al` / AArch64: the MMIO the compiler picked)
        let port = match &lhs.kind {
            ExprKind::ArenaRef(_) => self.s.port_reads.get(&lhs.id).map(|p| (*p, None)),
            ExprKind::Index(_, idx) => self.s.port_index.get(&lhs.id).map(|p| (*p, Some(&**idx))),
            _ => None,
        };
        if let Some((p, idx)) = port {
            let info = self.s.t.ports[p].clone();
            let before = self.at_count;
            let i = match idx {
                Some(x) => {
                    let len = info.len.unwrap_or(1);
                    let v = self.index_c(lhs.id, x, len);
                    self.hoist(&Ty::Int(IntTy::Usize), &v)
                }
                None => "0u".to_string(),
            };
            let rt = self.ty(rhs);
            let r = self.val(rhs);
            let r = self.effect_arg(before, &rt, r);
            let site = self.site(lhs.span);
            self.commit(&site);
            self.report.port_accesses += 1;
            let v = match op {
                None => r,
                Some(o) => {
                    let cur = format!("pio_{}_in({})", info.name, i);
                    self.binop_c(o, &cur, &r, &lt, &rt)
                }
            };
            self.emit(format!("pio_{}_out({}, {});", info.name, i, v));
            return;
        }
        // MMIO（デバイス）への書き込み / a write to a device MMIO region
        if let Some(&(m, depth)) = self.s.mmio_index.get(&lhs.id) {
            let info = self.s.t.mmios[m].clone();
            if !info.framebuffer && depth == info.dims.len() {
                let before = self.at_count;
                let addr = self.mmio_addr(lhs, m);
                let addr = self.hoist(&Ty::Int(IntTy::Usize), &addr);
                let bits = info.elem.bits(64);
                let rt = self.ty(rhs);
                let r = self.val(rhs);
                let r = self.effect_arg(before, &rt, r);
                let site = self.site(lhs.span);
                self.commit(&site);
                let v = match op {
                    None => r,
                    Some(o) => {
                        let cur = format!("fascon_mmio_read{}({})", bits, addr);
                        self.binop_c(o, &cur, &r, &lt, &rt)
                    }
                };
                self.emit(format!("fascon_mmio_write{}({}, {});", bits, addr, v));
                return;
            }
        }
        // big-endian のワイヤ構造体の 2 バイト以上の整数への書き込み: バイト順を入れ替えて格納する
        // a write to an integer of 2 bytes or more in a big-endian wire struct: stored byte-swapped
        if let Some((it, true)) = self.s.wire_int_field(lhs) {
            let place = self.lv(lhs);
            let rt = self.ty(rhs);
            let r = self.val(rhs);
            let f = format!("fascon_be{}", it.bits(64));
            let v = match op {
                None => r,
                Some(o) => {
                    let cur = format!("(({}){}({}))", it.c_name(), f, place);
                    self.binop_c(o, &cur, &r, &lt, &rt)
                }
            };
            self.emit(format!("{} = ({}){}({});", place, it.c_name(), f, v));
            return;
        }
        // 参照を通した書き込み（`p = v` は `*p = v`） / a write through a reference
        // 配列への参照は先頭要素へのポインタなので、配列全体の書き込みは下の配列の代入で行い、大きさは型から取る
        // a reference to an array is the pointer to its first element, so a whole-array write goes through the array
        // assignment below, with the size taken from the type
        let mut arr_ref: Option<(String, Ty)> = None;
        let own_deref = self.s.own_derefs.contains(&lhs.id);
        if let (ExprKind::Path(_), false) = (&lhs.kind, own_deref) {
            if let Some(Res::Local(b)) = self.s.res.get(&lhs.id) {
                if let Ty::Ref(_, inner) = self.local(*b).ty.clone() {
                    let n = self.names[b].clone();
                    if let Ty::Array(..) = *inner {
                        arr_ref = Some((n, (*inner).clone()));
                    } else {
                        let place = format!("(*{})", n);
                        self.assign_into(op, &place, &inner, rhs);
                        return;
                    }
                }
            }
        }
        let arr_ty = match &arr_ref {
            Some((_, t)) => t.clone(),
            None => lt.clone(),
        };
        if let Ty::Array(_, len) = &arr_ty {
            let len = *len;
            let (place, size) = match &arr_ref {
                Some((n, t)) => (n.clone(), format!("sizeof({})", self.cdecl(t, ""))),
                None => {
                    let p = self.lv(lhs);
                    // own の配列の中身はポインタで指すので、大きさは型から取る / the contents of an own array are reached through
                    // a pointer, so the size comes from the type
                    let s = if own_deref { format!("sizeof({})", self.cdecl(&arr_ty, "").trim_end()) } else { format!("sizeof({})", p) };
                    (p, s)
                }
            };
            match &rhs.kind {
                // 入れ子の配列の繰り返し: 行を 1 回だけ評価する。場所から読む行は先に一時配列へ写す（書き込み先と重なり
                // うる: `a = [a[0]; 2]`）。C では配列に代入できないので行ごとに写す / a repeated row of a nested array:
                // evaluated once; a row read from a place is first copied into a temporary (it may overlap the destination:
                // `a = [a[0]; 2]`); C cannot assign arrays, so it is copied row by row
                ExprKind::ArrayRepeat(v, _) if Self::nested_rows(&arr_ty).is_some() => {
                    let (row_ty, len) = Self::nested_rows(&arr_ty).unwrap_or((Ty::Err, 0));
                    let row = self.val(v);
                    let row = if matches!(v.kind, ExprKind::ArrayLit(_) | ExprKind::ArrayRepeat(..)) { row } else { self.row_snapshot(&row_ty, &row) };
                    let d = self.drop_code(&arr_ty, &place);
                    if !d.is_empty() {
                        self.emit(d);
                    }
                    self.emit_row_fill(&place, &row_ty, len, &row);
                }
                // 入れ子の配列リテラル: 値を一時配列に作り終えてから写す（右辺が書き込み先の行を読んでも、書いた順の値になる）
                // a nested array literal: the value is built in a temporary array first, then copied (right even when the
                // right side reads rows of the destination)
                ExprKind::ArrayLit(_) if Self::nested_rows(&arr_ty).is_some() => {
                    let src = self.val(rhs);
                    let d = self.drop_code(&arr_ty, &place);
                    if !d.is_empty() {
                        self.emit(d);
                    }
                    self.emit(format!("__builtin_memcpy({}, {}, {});", place, src, size));
                }
                ExprKind::ArrayRepeat(v, _) => {
                    let val = self.val(v);
                    let val = self.hoist(&self.ty(v), &val);
                    let d = self.drop_code(&arr_ty, &place);
                    if !d.is_empty() {
                        self.emit(d);
                    }
                    self.emit(format!("for (size_t _i = 0; _i < {}u; _i++) {}[_i] = {};", len, place, val));
                }
                ExprKind::ArrayLit(elems) => {
                    let refs: Vec<&Expr> = elems.iter().collect();
                    let vals = self.operands(&refs);
                    let d = self.drop_code(&arr_ty, &place);
                    if !d.is_empty() {
                        self.emit(d);
                    }
                    for (i, v) in vals.iter().enumerate() {
                        self.emit(format!("{}[{}] = {};", place, i, v));
                    }
                }
                _ => {
                    let src = self.lv(rhs);
                    self.emit(format!("__builtin_memcpy({}, {}, {});", place, src, size));
                }
            }
            return;
        }
        // 完全列化のアリーナの要素まるごとの書き込み: 場所（添字）が先、次に新しい値、古い値の解放、スロットと列への分解
        // a whole-element write to a True-SoA arena: the place (index) first, then the new value, the old value's drop,
        // and the split into the slot and the columns
        if let (None, ExprKind::Index(_, idx)) = (op, &lhs.kind) {
            if let Some(&a) = self.s.arena_index.get(&lhs.id) {
                if self.tsoa.get(a).map_or(false, |v| !v.is_empty()) {
                    self.read_ctx = false;
                    let ix = self.arena_ix(lhs, a, idx);
                    let ixv = self.hoist_force(&Ty::Int(IntTy::U32), &ix);
                    let et = self.s.t.arenas[a].elem.clone();
                    let v = self.val(rhs);
                    let tmp = self.hoist_force(&et, &v);
                    let n = self.s.t.arenas[a].name.clone();
                    let c = self.c("要素まるごと: スロットに残る部分と完全列化の列へ分ける", "the whole element: split into the slot part and the True-SoA columns");
                    if self.s.t.needs_drop(&et) && self.gc_any() {
                        // fascon-gc: 新しい値を先に置いてから古い値を解放する（解放中の #[on_drop] が回収しても、スロットが
                        // 解放済みの own を指さない） / fascon-gc: store the new value first, then drop the old one (if an
                        // #[on_drop] collects during the drop, the slot never points at a freed own)
                        let ect = self.cty(&et);
                        let old = self.new_tmp("old");
                        self.emit(format!("{} {} = arena_{}_load({});", ect, old, n, ixv));
                        self.emit(format!("arena_{}_put({}, &{}); /* {} */", n, ixv, tmp, c));
                        let d = self.gc_drop_temp(&et, &old);
                        self.emit(d);
                        return;
                    }
                    if self.s.t.needs_drop(&et) {
                        let ect = self.cty(&et);
                        let d = self.drop_code(&et, "_old");
                        self.emit(format!("{{ {} _old = arena_{}_load({}); {} }}", ect, n, ixv, d));
                    }
                    self.emit(format!("arena_{}_put({}, &{}); /* {} */", n, ixv, tmp, c));
                    return;
                }
            }
        }
        // 非時間的ストアのループの中の、完全列化の列への上書き / an overwrite of a True-SoA column inside a non-temporal loop
        if op.is_none() {
            if let (Some((na, fs)), ExprKind::Field(base, name, _)) = (self.nt_cur.clone(), &lhs.kind) {
                let f = sanitize_field(name);
                if self.ts_base(base) == Some(na) && fs.contains(&f) {
                    if let Some(k) = self.ts_index(na, &f) {
                        let it = self.tsoa[na][k].it;
                        let fty = self.tsoa[na][k].fty;
                        let place = self.lv(lhs);
                        let v = self.val(rhs);
                        let m = match (fty, it.signed(), it.bits(self.o.ptr_bits) > 32) {
                            (Some(FloatTy::F32), _, _) => "F20_NT_STORE_F32",
                            (Some(FloatTy::F64), _, _) => "F20_NT_STORE_F64",
                            (None, false, true) => "F20_NT_STORE_U64",
                            (None, false, false) => "F20_NT_STORE_U32",
                            (None, true, true) => "F20_NT_STORE_I64",
                            (None, true, false) => "F20_NT_STORE_I32",
                        };
                        self.emit(format!("{}(&{}, {});", m, place, v));
                        return;
                    }
                }
            }
        }
        let cap = self.mirror_target(lhs);
        let place = self.lv(lhs);
        self.arena_cap = None;
        let w = self.arena_cap_out.take();
        self.assign_into(op, &place, &lt, rhs);
        if let (Some((a, mask)), Some(w)) = (cap, w) {
            self.emit_mirror(a, &w, mask, "Id での書き込み → 書き込みが届く列の写しを作り直す", "a write by Id → rebuild the column mirrors it reaches");
        }
    }

    pub(super) fn assign_into(&mut self, op: Option<BinOp>, place: &str, lt: &Ty, rhs: &Expr) {
        match op {
            None => {
                let v = self.val(rhs);
                if self.s.t.needs_drop(lt) {
                    // 新しい値を先に作り、古い値を解放してから置き換える / build the new value, drop the old one, then store
                    let tmp = self.hoist(lt, &v);
                    let old = self.new_tmp("old");
                    let d = self.cdecl(lt, &old);
                    self.emit(format!("{} = {}; /* {} */", d, place, self.c("差し替え前の値（所有リージョンごと解放する）", "the previous value (its own region is freed)")));
                    self.emit(format!("{} = {};", place, tmp));
                    let dc = self.gc_drop_temp(lt, &old);
                    self.emit(dc);
                } else {
                    self.emit(format!("{} = {};", place, v));
                }
            }
            Some(o) => {
                let r = self.val(rhs);
                let rt = self.ty(rhs);
                let p = if is_simple_c(place) || place_is_stable(place) {
                    place.to_string()
                } else {
                    let ct = self.cty(lt);
                    let pt = self.new_tmp("p");
                    self.emit(format!("{} *{} = &{};", ct, pt, place));
                    format!("(*{})", pt)
                };
                let v = self.binop_c(o, &p, &r, lt, &rt);
                self.emit(format!("{} = {};", p, v));
            }
        }
    }

    // ───────────── 値の式 / value expressions ─────────────

    pub(super) fn pure(&self, e: &Expr) -> bool {
        // I/O ポートの読み出しは副作用（UART の受信レジスタは読むと次の文字へ進む）: 書いた順のまま評価する
        // reading an I/O port is a side effect (reading a UART's receive register advances it): keep the written order
        if self.s.port_reads.contains_key(&e.id) || self.s.port_index.contains_key(&e.id) {
            return false;
        }
        match &e.kind {
            ExprKind::Int(..) | ExprKind::Float(..) | ExprKind::Bool(_) | ExprKind::Str(_) | ExprKind::Unit | ExprKind::Path(_) | ExprKind::ArenaRef(_) => true,
            ExprKind::Field(b, _, _) => self.pure(b),
            ExprKind::Index(b, i) => self.pure(b) && self.pure(i),
            ExprKind::Unary(_, x) | ExprKind::Cast(x, _) => self.pure(x),
            ExprKind::Binary(_, a, b) => self.pure(a) && self.pure(b),
            ExprKind::Call { args, .. } => match self.s.calls.get(&e.id) {
                Some(CallKind::Some) => args.iter().all(|a| self.pure(a)),
                Some(CallKind::Builtin(Builtin::CpuId)) | Some(CallKind::Builtin(Builtin::HeapLiveBlocks)) | Some(CallKind::Builtin(Builtin::HeapLiveBytes)) => true,
                _ => false,
            },
            ExprKind::MethodCall { recv, args, .. } => {
                let k = self.s.methods.get(&e.id).copied();
                let ok = match k {
                    Some(MethodKind::IsSome) | Some(MethodKind::IsNone) | Some(MethodKind::StrLen) | Some(MethodKind::StrByte) | Some(MethodKind::ArrLen) | Some(MethodKind::IdIndex) | Some(MethodKind::IdGeneration) | Some(MethodKind::IdRaw) | Some(MethodKind::ArenaContains(_)) | Some(MethodKind::ArenaLen(_)) | Some(MethodKind::ArenaCapacity(_)) | Some(MethodKind::ArenaValidate(_)) | Some(MethodKind::MmioLen(_)) | Some(MethodKind::MmioWidth(_)) | Some(MethodKind::MmioHeight(_)) => true,
                    Some(MethodKind::Clone) => !self.s.t.needs_drop(&self.ty(e)),
                    _ => false,
                };
                ok && self.pure(recv) && args.iter().all(|a| self.pure(a))
            }
            ExprKind::StructLit { fields, .. } => fields.iter().all(|(_, _, v)| self.pure(v)),
            ExprKind::ArrayLit(v) => v.iter().all(|x| self.pure(x)),
            ExprKind::ArrayRepeat(v, _) => self.pure(v),
            _ => false,
        }
    }

    /// 左から右への評価順を保って複数の値を下ろす / lower several values keeping left-to-right order
    pub(super) fn operands(&mut self, xs: &[&Expr]) -> Vec<String> {
        let imp: Vec<bool> = xs.iter().map(|x| !self.pure(x)).collect();
        let coll = self.gc_collect_flags(xs);
        let own_mark = self.gc_own_temps.len();
        let mut out = Vec::new();
        for (i, x) in xs.iter().enumerate() {
            let v = self.val(x);
            let later = imp[i + 1..].iter().any(|b| *b);
            let gc_later = coll.get(i + 1..).map_or(false, |c| c.iter().any(|b| *b));
            // fascon-gc: この式の中で作った値（own の確保・移動した own・一時変数に入った値）は、名前だけの C 式でも、後ろの
            // 被演算子が回収しうるなら根にする / fascon-gc: a value made inside this expression (an own allocation, a moved
            // own, a value in a temporary) becomes a root even as a plain C name when a later operand may collect
            let fresh = gc_later && is_simple_c(&v) && self.gc_root_ty(&self.ty(x)) && self.gc_fresh_value(x);
            if (later && !is_simple_c(&v)) || fresh {
                let t = self.ty(x);
                let t = if let Ty::Ref(..) = t { t } else { t };
                if t == Ty::Unit || t == Ty::Never {
                    self.emit(format!("{};", v));
                    out.push("(void)0".to_string());
                } else {
                    let h = self.hoist_operand(&t, &v, gc_later);
                    out.push(h);
                }
            } else {
                out.push(v);
            }
        }
        self.gc_settle_operands(xs, &coll, &mut out, own_mark);
        out
    }

    /// fascon-gc: 並びの中で own の一時値を根にしたなら、そのあとの回収しうる被演算子も先に評価してから（根のまま回収を
    /// 越える）、一時値を受け手へ渡す（根から外す） / fascon-gc: when own temporaries were rooted in the list, the later
    /// operands that may collect are evaluated first as well (the collection happens while they are roots), then the
    /// temporaries are handed to their receiver (removed from the roots)
    pub(super) fn gc_settle_operands(&mut self, xs: &[&Expr], coll: &[bool], out: &mut [String], own_mark: usize) {
        if self.gc_own_temps.len() <= own_mark {
            return;
        }
        for (j, x) in xs.iter().enumerate() {
            if coll.get(j).copied().unwrap_or(false) && !is_simple_c(&out[j]) && !out[j].trim_start().starts_with('{') && !matches!(self.ty(x), Ty::Array(..)) {
                let t = self.ty(x);
                if t == Ty::Unit || t == Ty::Never {
                    let v = std::mem::replace(&mut out[j], "(void)0".to_string());
                    self.emit(format!("{};", v));
                } else {
                    let v = std::mem::take(&mut out[j]);
                    out[j] = self.hoist_force(&t, &v);
                }
            }
        }
        self.gc_hand_over(own_mark);
    }

    pub(super) fn hoist_force(&mut self, t: &Ty, v: &str) -> String {
        let n = self.new_tmp("t");
        let d = self.cdecl(t, &n);
        if Self::nested_rows(t).is_some() {
            // 入れ子の配列は配列で初期化できないので写す / a nested array cannot be initialized from an array: copy it
            self.emit(format!("{}; __builtin_memcpy({}, {}, sizeof {});", d, n, v, n));
            return n;
        }
        self.emit(format!("{} = {};", d, v));
        n
    }

    /// 値の C 式 / the C expression of a value
    pub fn val(&mut self, e: &Expr) -> String {
        if self.s.own_derefs.contains(&e.id) {
            return self.own_deref_val(e);
        }
        let v = self.val_raw(e);
        // fascon-gc: エスケープ解析による自動昇格（bump_arena → gc_arena） / automatic promotion by escape analysis
        if let Some(&(g, b)) = self.s.auto_promote.get(&e.id) {
            self.gc_used = true;
            return format!("fsc_gc_promote_{}_{}({})", self.s.t.arenas[g].name, self.s.t.arenas[b].name, v);
        }
        // generic-os: 読み取り専用の static の表から読んだ関数ポインタは、読んだ時点で署名する（値はいつも署名済み）
        // generic-os: a function pointer read from a read-only static table is signed when read (values are always signed)
        if self.o.profile == crate::target::Profile::GenericOs && !self.in_static_init {
            let t = self.ty(e);
            if matches!(t, Ty::Fn(..)) && self.rooted_at_static(e) {
                self.report.pac_signs += 1;
                let ct = self.cty(&t);
                return format!("(({})f20_pac_sign((void *){}, {}))", ct, v, pac_modifier(&self.mangle(&t)));
            }
        }
        v
    }

    /// 場所の根が static か / whether a place is rooted at a static
    pub(super) fn rooted_at_static(&self, e: &Expr) -> bool {
        match &e.kind {
            ExprKind::Path(_) => matches!(self.s.res.get(&e.id), Some(Res::Static(_))),
            ExprKind::Index(b, _) | ExprKind::Field(b, _, _) => self.rooted_at_static(b),
            _ => false,
        }
    }

    /// `*b`（own の中身）の値。場所なら `(*p)`（配列は先頭要素へのポインタ）。一時的な own（`*make()`）は中身を写してから
    /// own を解放する / the value of `*b` (the contents of an own): `(*p)` for a place (an array is the pointer to its first
    /// element); a temporary own (`*make()`) is copied out and then freed
    pub(super) fn own_deref_val(&mut self, e: &Expr) -> String {
        let t = self.ty(e);
        if crate::sema::is_place_expr(e) {
            self.read_ctx = true;
            let p = self.lv_raw(e);
            self.read_ctx = false;
            return if matches!(t, Ty::Array(..)) { p } else { format!("(*{})", p) };
        }
        let own_t = Ty::Own(Box::new(t.clone()));
        let pv = self.val_raw(e);
        let p = self.hoist_force(&own_t, &pv);
        let note = self.c("一時的な own の中身を写してから own を解放する", "copy the contents of a temporary own, then free it");
        let out = if let Ty::Array(..) = t {
            let n = self.new_tmp("arr");
            let d = self.cdecl(&t, &n);
            self.emit(format!("{}; __builtin_memcpy({}, {}, sizeof {}); /* {} */", d, n, p, n, note));
            n
        } else {
            let n = self.new_tmp("t");
            let d = self.cdecl(&t, &n);
            self.emit(format!("{} = *{}; /* {} */", d, p, note));
            n
        };
        let dc = self.gc_drop_temp(&own_t, &p);
        self.emit(dc);
        out
    }

    pub(super) fn val_raw(&mut self, e: &Expr) -> String {
        // 入れ子の評価には読み出しの文脈を持ち込まない / never carry the read context into nested evaluation
        self.read_ctx = false;
        let t = self.ty(e);
        match &e.kind {
            ExprKind::Int(v, _) => {
                let val = if self.s.neg_lits.contains(&e.id) { -(*v as i128) } else { *v as i128 };
                match t {
                    Ty::Int(it) => self.int_lit_c(val, it, Some(e.span)),
                    _ => format!("{}", val),
                }
            }
            ExprKind::Float(text, _) => float_lit_c(text, &t),
            ExprKind::Bool(b) => if *b { "true".to_string() } else { "false".to_string() },
            ExprKind::Str(s) => format!("FASCON_STR({})", c_escape(s)),
            ExprKind::Unit => "(void)0".to_string(),
            ExprKind::TypeCall { .. } => self.type_call_val(e),
            ExprKind::Path(_) => match self.s.res.get(&e.id) {
                Some(Res::Local(b)) if self.local(*b).ty == Ty::Unit => "(void)0".to_string(),
                Some(Res::Local(b)) => {
                    let n = self.names.get(b).cloned().unwrap_or_else(|| "/*?*/0".to_string());
                    if self.s.auto_deref.contains(&e.id) {
                        // 配列への参照の「値」は先頭要素へのポインタそのもの（配列は memcpy で写す。`*p` は先頭要素になってしまう）
                        // the value of a reference to an array is the pointer to its first element itself (arrays are
                        // copied with memcpy; `*p` would be the first element)
                        if matches!(&self.local(*b).ty, Ty::Ref(_, x) if matches!(**x, Ty::Array(..))) {
                            return n;
                        }
                        return format!("(*{})", n);
                    }
                    if let Ty::Ref(_, inner) = &self.local(*b).ty {
                        // 参照の束縛の「値」は参照先（own・配列はペイロード / 先頭要素へのポインタそのもの）
                        // the value of a reference binding is its referent (for own / arrays the pointer itself)
                        return match &**inner {
                            Ty::Own(_) | Ty::DmaOwn(_) | Ty::Array(..) => n,
                            _ => format!("(*{})", n),
                        };
                    }
                    if self.fr.move_exprs.contains(&e.id) && self.s.t.needs_drop(&t) && self.fr.moved_locals.contains(b) {
                        // 移動: 移動元を NULL / 0 にして二重解放を防ぐ / move: clear the source to prevent a double free
                        let tmp = self.new_tmp("mv");
                        let d = self.cdecl(&t, &tmp);
                        let z = self.zero_value(&t);
                        let zs = if matches!(t, Ty::Own(_) | Ty::DmaOwn(_)) || matches!(&t, Ty::Option(i) if Self::opt_niche(i)) { format!("{} = {};", n, z) } else { format!("__builtin_memset(&{}, 0, sizeof {});", n, n) };
                        self.emit(format!("{} = {}; {} /* {} */", d, n, zs, self.c(&format!("`{}` を移動（所有権の受け渡し）", self.local(*b).name), &format!("move `{}` (ownership hand-off)", self.local(*b).name))));
                        return tmp;
                    }
                    n
                }
                Some(Res::Static(si)) => format!("fsc_{}", self.s.t.statics[*si].name),
                Some(Res::NoneLit) => self.zero_value(&t),
                // 関数の名前 = 関数ポインタ（C の関数の番地） / a function name = a function pointer (the C function's address)
                Some(Res::Fn(fi)) => self.fn_c_names.get(fi).cloned().unwrap_or_else(|| "NULL".to_string()),
                // `EINVAL` など（errno と同じ値） / `EINVAL` etc. (the errno values)
                Some(Res::FaultConst(c)) => format!("INT64_C({})", c),
                Some(Res::FloatConst(ft, c)) => float_const_c(*ft, c),
                None => "0".to_string(),
            },
            // big-endian のワイヤ構造体の 2 バイト以上の整数: 読むたびにバイト順を入れ替える
            // an integer of 2 bytes or more in a big-endian wire struct: byte-swapped at every read
            ExprKind::Field(..) if self.be_skip != Some(e.id) && matches!(self.s.wire_int_field(e), Some((_, true))) => {
                let it = self.s.wire_int_field(e).map(|x| x.0).unwrap_or(IntTy::U16);
                self.be_skip = Some(e.id);
                let raw = self.val(e);
                self.be_skip = None;
                format!("(({})fascon_be{}({}))", it.c_name(), it.bits(64), raw)
            }
            ExprKind::Field(..) | ExprKind::Index(..) => {
                if let (Some(&p), ExprKind::Index(_, idx)) = (self.s.port_index.get(&e.id), &e.kind) {
                    return self.port_read(e, p, Some(idx));
                }
                if let Some(&(m, depth)) = self.s.mmio_index.get(&e.id) {
                    let info = self.s.t.mmios[m].clone();
                    if depth == info.dims.len() {
                        if info.framebuffer {
                            let p = self.mmio_ptr(e, m);
                            return format!("(*{})", p);
                        }
                        let before = self.at_count;
                        let a = self.mmio_addr(e, m);
                        let a = self.effect_arg(before, &Ty::Int(IntTy::Usize), a);
                        let site = self.site(e.span);
                        self.commit(&site);
                        return format!("fascon_mmio_read{}({})", info.elem.bits(64), a);
                    }
                }
                // 右辺値として読むだけ: この場所の鎖の上のアリーナ参照は読み出し用でよい
                // read as an rvalue: arena accesses on this place's own chain may use the read form
                self.read_ctx = true;
                let base = self.lv(e);
                self.read_ctx = false;
                base
            }
            ExprKind::ArenaRef(_) => match self.s.port_reads.get(&e.id) {
                Some(&p) => self.port_read(e, p, None),
                None => "0".to_string(),
            },
            ExprKind::OwnAlloc(_) => self.own_alloc_expr(e),
            ExprKind::Call { callee, args, .. } => self.call(e, callee, args),
            ExprKind::CallIndirect { callee, args } => {
                // 呼ばれる式を先に評価する（C では関数の式と引数の評価順が決まっていないため一時変数へ）
                // evaluate the callee first (C leaves the order of the function designator and the arguments unspecified,
                // so it goes into a temporary)
                let ct = self.ty(callee);
                let cv = self.val(callee);
                let cv = if is_simple_c(&cv) { cv } else { self.hoist_force(&ct, &cv) };
                let cv = self.pac_auth(&ct, cv);
                let params = match &ct {
                    Ty::Fn(ps, _) => ps.clone(),
                    _ => Vec::new(),
                };
                let ret = match &ct {
                    Ty::Fn(_, r) => (**r).clone(),
                    _ => Ty::Unit,
                };
                self.emit_call(e, &cv, &params, &ret, args)
            }
            ExprKind::MethodCall { recv, method, args, .. } => self.method(e, recv, method, args),
            ExprKind::StructLit { .. } => self.struct_lit(e, None),
            ExprKind::ArrayLit(_) | ExprKind::ArrayRepeat(..) => {
                // 配列リテラルの値は一時配列にする（配列は C では値で渡せない） / an array literal becomes a temporary array
                let n = self.new_tmp("arr");
                let d = self.cdecl(&t, &n);
                match &e.kind {
                    // 入れ子の配列: 定数だけなら入れ子の初期化子、ほかは行を順に評価して行ごとに写す（配列で配列の要素を
                    // 初期化できない） / a nested array: a nested initializer for constants only, otherwise the rows are
                    // evaluated in order and copied row by row (an array element cannot be initialized with an array)
                    ExprKind::ArrayLit(elems) if Self::nested_rows(&t).is_some() => {
                        let (row_ty, _) = Self::nested_rows(&t).unwrap_or((Ty::Err, 0));
                        if self.nested_lit_const(e) {
                            let v = self.nested_lit_init(e);
                            self.emit(format!("{} = {};", d, v));
                        } else {
                            let rows = self.nested_row_vals(elems, &row_ty, false);
                            self.emit(format!("{};", d));
                            self.emit_row_copies(&n, &row_ty, &rows);
                        }
                    }
                    ExprKind::ArrayLit(elems) => {
                        let refs: Vec<&Expr> = elems.iter().collect();
                        let vals = self.operands(&refs);
                        self.emit(format!("{} = {{ {} }};", d, vals.join(", ")));
                    }
                    ExprKind::ArrayRepeat(v, _) => {
                        if self.is_zero_value(v) {
                            self.emit(format!("{} = {{ 0 }};", d));
                        } else if let Some((row_ty, len)) = Self::nested_rows(&t) {
                            // 入れ子の配列の繰り返し: 行を 1 回だけ評価し、どの行にも写す / a repeated row: evaluated once,
                            // copied into every row
                            let row = self.val(v);
                            self.emit(format!("{};", d));
                            self.emit_row_fill(&n, &row_ty, len, &row);
                        } else {
                            let val = self.val(v);
                            let val = self.hoist(&self.ty(v), &val);
                            let len = if let Ty::Array(_, k) = &t { *k } else { 0 };
                            self.emit(format!("{};", d));
                            self.emit(format!("for (size_t _i = 0; _i < {}u; _i++) {}[_i] = {};", len, n, val));
                        }
                    }
                    _ => {}
                }
                n
            }
            ExprKind::Own(inner) => self.own_expr(e, inner),
            ExprKind::Unary(op, x) => {
                let v = self.val(x);
                match (op, &t) {
                    (UnOp::Neg, Ty::Int(it)) => {
                        if let ExprKind::Int(..) = x.kind {
                            v
                        } else {
                            format!("fascon_neg_{}({})", arith_suffix(*it), v)
                        }
                    }
                    (UnOp::Not, Ty::Bool) => format!("!{}", paren(&v)),
                    (UnOp::Not, Ty::Int(it)) => format!("(({})~{})", it.c_name(), paren(&v)),
                    // 浮動小数点の符号反転（-0.0 も作る。検査は要らない） / float negation (makes -0.0 too; nothing to check)
                    (UnOp::Neg, Ty::Float(_)) => format!("(-{})", paren(&v)),
                    _ => v,
                }
            }
            ExprKind::Binary(op, a, b) => {
                if matches!(op, BinOp::And | BinOp::Or) {
                    return self.short_circuit(*op, a, b);
                }
                let at = self.ty(a);
                let bt = self.ty(b);
                let vs = self.operands(&[a, b]);
                // 暗号モード: 秘密どうしの == / != は定数時間（早く抜けない比較。結果の bool も秘密）
                // crypto mode: == / != on secrets is constant-time (no early exit; the bool is secret too)
                if matches!(op, BinOp::Eq | BinOp::Ne) && self.s.crypto.as_ref().map_or(false, |c| c.ct_cmp.contains(&e.id)) {
                    let eq = match &at {
                        Ty::Int(_) | Ty::Bool => Some(format!("fascon_ct_eq_u64((uint64_t){}, (uint64_t){})", paren(&vs[0]), paren(&vs[1]))),
                        Ty::Array(el, _) if el.is_int() => Some(format!("fascon_ct_memeq({a}, {b}, sizeof({a}))", a = vs[0], b = vs[1])),
                        _ => None,
                    };
                    if let Some(eq) = eq {
                        return if *op == BinOp::Eq { eq } else { format!("(!{})", eq) };
                    }
                }
                self.binop_c(*op, &vs[0], &vs[1], &at, &bt)
            }
            ExprKind::Cast(x, _) => {
                let v = self.val(x);
                let xt = self.ty(x);
                if xt == t {
                    v
                } else if let (Ty::Float(_), Ty::Int(it)) = (&xt, &t) {
                    // 浮動小数点 → 整数は飽和（NaN は 0）: C の範囲外の変換（未定義動作）を出さない
                    // float to integer saturates (NaN becomes 0): never the out-of-range conversion of C (undefined behaviour)
                    let (lo, hi) = int_limits_c(*it);
                    if it.signed() {
                        format!("(({})f20_f2s((double){}, {}, {}))", it.c_name(), paren(&v), lo, hi)
                    } else {
                        format!("(({})f20_f2u((double){}, {}))", it.c_name(), paren(&v), hi)
                    }
                } else {
                    format!("({}){}", self.cty(&t), paren(&v))
                }
            }
            ExprKind::Ref { inner, .. } => self.addr_place(inner),
            ExprKind::If { .. } | ExprKind::IfLet { .. } | ExprKind::Match { .. } | ExprKind::Block(_) | ExprKind::Critical(_) | ExprKind::Atomic(_) | ExprKind::RcuRead(_) | ExprKind::CatchFault(_) => {
                if t == Ty::Unit || t == Ty::Never || t.is_err() {
                    self.ctrl(e, None);
                    return "(void)0".to_string();
                }
                let n = self.new_tmp("v");
                let d = self.cdecl(&t, &n);
                self.emit(format!("{};", d));
                self.ctrl(e, Some(&n));
                n
            }
            ExprKind::Assign { op, lhs, rhs } => {
                self.assign(*op, lhs, rhs);
                "(void)0".to_string()
            }
            ExprKind::While { .. } | ExprKind::Loop { .. } | ExprKind::For { .. } | ExprKind::Break | ExprKind::Continue | ExprKind::Return(_) | ExprKind::VolatileBypass(_) => {
                self.expr_stmt(e);
                "(void)0".to_string()
            }
            ExprKind::Unsupported(_) => "0".to_string(),
        }
    }

    pub(super) fn short_circuit(&mut self, op: BinOp, a: &Expr, b: &Expr) -> String {
        let av = self.val(a);
        let saved = std::mem::take(&mut self.lines);
        let saved_ind = self.ind;
        self.ind = 0;
        let bv = self.val(b);
        let pre = std::mem::replace(&mut self.lines, saved);
        self.ind = saved_ind;
        let cop = if op == BinOp::And { "&&" } else { "||" };
        if pre.is_empty() {
            return format!("({} {} {})", av, cop, bv);
        }
        let t = self.new_tmp("b");
        self.emit(format!("bool {} = {};", t, av));
        self.emit(format!("if ({}{}) {{", if op == BinOp::And { "" } else { "!" }, t));
        self.ind += 1;
        for l in pre {
            self.emit(l);
        }
        self.emit(format!("{} = {};", t, bv));
        self.ind -= 1;
        self.emit("}");
        t
    }

    pub(super) fn binop_c(&self, op: BinOp, a: &str, b: &str, at: &Ty, bt: &Ty) -> String {
        let it = match at {
            Ty::Int(i) => Some(*i),
            _ => None,
        };
        match op {
            BinOp::Add | BinOp::Sub | BinOp::Mul | BinOp::Div | BinOp::Rem => {
                let f = match op {
                    BinOp::Add => "add",
                    BinOp::Sub => "sub",
                    BinOp::Mul => "mul",
                    BinOp::Div => "div",
                    _ => "rem",
                };
                match it {
                    Some(i) => format!("fascon_{}_{}({}, {})", f, arith_suffix(i), strip_parens(a), strip_parens(b)),
                    None => format!("({} {} {})", a, op.text(), b),
                }
            }
            BinOp::Shl | BinOp::Shr => {
                let f = if op == BinOp::Shl { "shl" } else { "shr" };
                let bcast = match bt {
                    Ty::Int(IntTy::U32) => strip_parens(b).to_string(),
                    _ => format!("(uint32_t){}", paren(b)),
                };
                match it {
                    Some(i) => format!("fascon_{}_{}({}, {})", f, arith_suffix(i), strip_parens(a), bcast),
                    None => format!("({} {} {})", a, op.text(), b),
                }
            }
            BinOp::BitAnd | BinOp::BitOr | BinOp::BitXor => match it {
                Some(i) if matches!(i, IntTy::I8 | IntTy::I16 | IntTy::U8 | IntTy::U16) => format!("(({})({} {} {}))", i.c_name(), a, op.text(), b),
                _ => format!("({} {} {})", a, op.text(), b),
            },
            BinOp::Eq | BinOp::Ne if matches!(at.deref_all(), Ty::Slice(_)) => {
                let e = format!("f20_slice_eq({}, {})", a, b);
                if op == BinOp::Eq {
                    e
                } else {
                    format!("!{}", e)
                }
            }
            BinOp::Eq | BinOp::Ne if matches!(at, Ty::Array(..)) => {
                let e = format!("(__builtin_memcmp({a}, {b}, sizeof({a})) == 0)", a = a, b = b);
                if op == BinOp::Eq {
                    e
                } else {
                    format!("!{}", e)
                }
            }
            BinOp::Eq | BinOp::Ne if *at == Ty::Str => {
                let e = format!("fascon_str_eq({}, {})", a, b);
                if op == BinOp::Eq {
                    e
                } else {
                    format!("!{}", e)
                }
            }
            BinOp::Eq | BinOp::Ne if matches!(at, Ty::Option(i) if !Self::opt_niche(i)) => {
                let e = format!("({a}.is_some == {b}.is_some && (!{a}.is_some || {a}.value == {b}.value))", a = a, b = b);
                if op == BinOp::Eq {
                    e
                } else {
                    format!("!{}", e)
                }
            }
            _ => format!("({} {} {})", a, op.text(), b),
        }
    }

    // ───────────── 場所 / places ─────────────

    /// 場所の左辺値 / the lvalue of a place
    pub(super) fn lv(&mut self, e: &Expr) -> String {
        // `*b`: own の中身（配列は先頭要素へのポインタのまま） / `*b`: the contents of an own (an array stays the pointer to
        // its first element)
        if self.s.own_derefs.contains(&e.id) {
            if !crate::sema::is_place_expr(e) {
                return self.own_deref_val(e);
            }
            let p = self.lv_raw(e);
            return if matches!(self.ty(e), Ty::Array(..)) { p } else { format!("(*{})", p) };
        }
        self.lv_raw(e)
    }

    pub(super) fn lv_raw(&mut self, e: &Expr) -> String {
        match &e.kind {
            ExprKind::Path(_) => match self.s.res.get(&e.id) {
                Some(Res::Local(b)) => {
                    let n = self.names.get(b).cloned().unwrap_or_default();
                    if matches!(&self.local(*b).ty, Ty::Ref(_, x) if matches!(**x, Ty::Array(..))) {
                        // 配列への参照は先頭要素へのポインタのまま使う / a reference to an array stays the pointer to its first element
                        return n;
                    }
                    if self.s.auto_deref.contains(&e.id) || matches!(self.local(*b).ty, Ty::Ref(_, ref x) if !matches!(**x, Ty::Own(_) | Ty::DmaOwn(_) | Ty::Array(..)) && !self.s.t.is_copy(x)) {
                        return format!("(*{})", n);
                    }
                    n
                }
                Some(Res::Static(si)) => format!("fsc_{}", self.s.t.statics[*si].name),
                _ => self.val(e),
            },
            ExprKind::Field(base, name, _) => {
                // 完全列化したフィールド: 列の 1 要素（唯一の正本） / a True-SoA field: one column element (the only copy)
                if let Some(a) = self.ts_base(base) {
                    let f = sanitize_field(name);
                    if self.ts_index(a, &f).is_some() {
                        return self.ts_lv(base, a, &f);
                    }
                }
                let (b, arrow) = self.field_base(base);
                format!("{}{}{}", b, if arrow { "->" } else { "." }, sanitize_field(name))
            }
            ExprKind::Index(base, idx) => {
                if let Some(&a) = self.s.arena_index.get(&e.id) {
                    if self.tsoa.get(a).map_or(false, |v| !v.is_empty()) {
                        // 完全列化のアリーナの要素まるごと（読み出し）: スロットに残る部分と列から組み立て直す。書き込みは assign が
                        // arena_<名前>_put で分ける（参照・メソッド・束縛は完全列化の判定で除いてある）
                        // a whole element of a True-SoA arena (a read): rebuilt from the slot part and the columns; writes
                        // are split by assign through arena_<name>_put (references, methods and bindings were ruled out)
                        self.read_ctx = true;
                        let ix = self.arena_ix(e, a, idx);
                        let n = self.s.t.arenas[a].name.clone();
                        let et = self.s.t.arenas[a].elem.clone();
                        return self.hoist_force(&et, &format!("arena_{}_load({})", n, strip_parens(&ix)));
                    }
                    let p = self.arena_ptr(e, a, idx);
                    return format!("(*{})", p);
                }
                if let Some(&(m, _)) = self.s.mmio_index.get(&e.id) {
                    if self.s.t.mmios[m].framebuffer {
                        let p = self.mmio_ptr(e, m);
                        return format!("(*{})", p);
                    }
                }
                if let Some(&d) = self.s.dma_index.get(&e.id) {
                    let info = self.s.t.dmas[d].clone();
                    let i = self.index_c(e.id, idx, info.len);
                    return format!("dma_{}[{}]", info.name, i);
                }
                let bt = self.ty(base);
                if let Ty::Slice(_) = bt.deref_all() {
                    return self.slice_index(base, idx);
                }
                let len = match bt.deref_all() {
                    Ty::Array(_, n) => *n,
                    _ => 0,
                };
                let b = self.lv_array_base(base);
                let i = self.index_c(e.id, idx, len);
                format!("{}[{}]", b, i)
            }
            _ => {
                let t = self.ty(e);
                let v = self.val(e);
                self.hoist_force(&t, &v)
            }
        }
    }

    /// バイト列の式（窓か `[u8; N]`）→（先頭の番地の C 式, 長さの C 式） / a bytes expression → (start address, length) in C
    pub(super) fn bytes_of(&mut self, recv: &Expr) -> (String, String) {
        let t = self.ty(recv);
        match t.deref_all() {
            Ty::Slice(_) => {
                let s = self.slice_ptr(recv);
                (format!("{}->p", s), format!("{}->n", s))
            }
            Ty::Array(_, n) => {
                let n = *n;
                (self.lv_array_base(recv), format!("UINT64_C({})", n))
            }
            _ => ("NULL".to_string(), "0u".to_string()),
        }
    }

    /// 窓の束縛・引数の C 式（f20_slice_t へのポインタ） / the C expression of a window binding or parameter
    pub(super) fn slice_ptr(&mut self, e: &Expr) -> String {
        if let ExprKind::Path(_) = &e.kind {
            if let Some(Res::Local(b)) = self.s.res.get(&e.id) {
                return self.names.get(b).cloned().unwrap_or_default();
            }
        }
        self.val(e)
    }

    /// 窓の引数（`&[u8]` / `&mut [u8]`）の C 式: f20_slice_t へのポインタ / a window argument: a pointer to an f20_slice_t
    pub(super) fn slice_arg(&mut self, a: &Expr, from: crate::sema::SliceFrom) -> String {
        use crate::sema::SliceFrom;
        match from {
            SliceFrom::Slice => self.slice_ptr(a),
            SliceFrom::Array(n) => {
                let p = match &a.kind {
                    ExprKind::Ref { inner, .. } => self.lv_array_base(inner),
                    _ => self.slice_ptr(a),
                };
                let w = self.new_tmp("w");
                self.emit(format!("f20_slice_t {} = {{ (uint8_t *)({}), UINT64_C({}) }};", w, p, n));
                format!("&{}", w)
            }
            SliceFrom::Str => {
                let v = self.val(a);
                let sv = self.new_tmp("s");
                self.emit(format!("const FasconStr {} = {};", sv, v));
                let w = self.new_tmp("w");
                self.emit(format!("f20_slice_t {} = {{ (uint8_t *)(uintptr_t){}.ptr, {}.len }};", w, sv, sv));
                format!("&{}", w)
            }
        }
    }

    pub(super) fn lv_array_base(&mut self, base: &Expr) -> String {
        // 配列への参照は先頭要素へのポインタ / a reference to an array is a pointer to its first element
        match &base.kind {
            ExprKind::Path(_) => match self.s.res.get(&base.id) {
                Some(Res::Local(b)) => self.names.get(b).cloned().unwrap_or_default(),
                Some(Res::Static(si)) => format!("fsc_{}", self.s.t.statics[*si].name),
                _ => self.lv(base),
            },
            _ => self.lv(base),
        }
    }

    /// フィールドの土台: (C 式, `->` を使うか) / field base: (C expr, whether to use `->`)
    pub(super) fn field_base(&mut self, base: &Expr) -> (String, bool) {
        let bt = self.ty(base);
        if let Some(&a) = self.s.arena_index.get(&base.id) {
            if let ExprKind::Index(_, idx) = &base.kind {
                let p = self.arena_ptr(base, a, idx);
                return (p, true);
            }
        }
        match &bt {
            // bind_mmio のハンドル: volatile なレジスタ構造体へのポインタ（すべてのフィールドの読み書きが volatile）
            // a bind_mmio handle: a pointer to a volatile register struct (every field access is volatile)
            Ty::MmioBind(sid) => {
                let sn = self.struct_name(*sid);
                let v = self.val(base);
                (format!("((volatile {} *)({}))", sn, v), true)
            }
            Ty::Own(_) | Ty::Ref(..) | Ty::DmaOwn(_) => {
                let v = match &base.kind {
                    ExprKind::Path(_) => match self.s.res.get(&base.id) {
                        Some(Res::Local(b)) => self.names.get(b).cloned().unwrap_or_default(),
                        _ => self.lv(base),
                    },
                    _ => self.lv(base),
                };
                (v, true)
            }
            _ => (self.lv(base), false),
        }
    }

    /// 窓の要素 `s[i]`: 長さは実行時の値なので、境界の検査は毎回（範囲外はパニック 0x000C）
    /// a window element `s[i]`: the length is a run-time value, so the bounds check always runs (panic 0x000C when out)
    pub(super) fn slice_index(&mut self, base: &Expr, idx: &Expr) -> String {
        let s = self.slice_ptr(base);
        let v = self.val(idx);
        let signed = matches!(self.ty(idx), Ty::Int(i) if i.signed());
        self.report.bounds_checked += 1;
        let site = self.site(idx.span);
        let ns = if self.spectre_idx.contains(&idx.id) {
            self.report.spectre_sites += 1;
            "_ns"
        } else {
            ""
        };
        format!("{}->p[fascon_idx_{}{}({}, {}->n, {})]", s, if signed { "s" } else { "u" }, ns, strip_parens(&v), s, site)
    }

    pub(super) fn index_c(&mut self, eid: ExprId, idx: &Expr, len: u64) -> String {
        let v = self.val(idx);
        let it = match self.ty(idx) {
            Ty::Int(i) => i,
            _ => IntTy::Usize,
        };
        if self.fr.bounds_elided.contains(&eid) {
            self.report.bounds_elided += 1;
            if it == IntTy::Usize {
                return strip_parens(&v).to_string();
            }
            return format!("(uintptr_t){}", paren(&v));
        }
        self.report.bounds_checked += 1;
        let site = self.site(idx.span);
        // generic-os: 外から来た値の添字は、検査の後に推測実行でも範囲外を読まないマスク（AArch64: CSDB）を掛ける
        // generic-os: an index from outside data also gets a mask that holds under speculation (AArch64: CSDB)
        let ns = if self.spectre_idx.contains(&idx.id) {
            self.report.spectre_sites += 1;
            "_ns"
        } else {
            ""
        };
        if it.signed() {
            format!("fascon_idx_s{}({}, {}u, {})", ns, strip_parens(&v), len, site)
        } else {
            format!("fascon_idx_u{}({}, {}u, {})", ns, strip_parens(&v), len, site)
        }
    }

    /// 場所へのポインタ（参照引数として渡す） / a pointer to a place (passed as a reference argument)
    pub(super) fn addr_place(&mut self, e: &Expr) -> String {
        // 借用した場所は書かれうる / a borrowed place may be written through
        self.read_ctx = false;
        let t = self.ty(e);
        if let Some(&a) = self.s.arena_index.get(&e.id) {
            if let ExprKind::Index(_, idx) = &e.kind {
                return self.arena_ptr(e, a, idx);
            }
        }
        if let ExprKind::Path(_) = &e.kind {
            if let Some(Res::Local(b)) = self.s.res.get(&e.id) {
                let n = self.names.get(b).cloned().unwrap_or_default();
                let lt = self.local(*b).ty.clone();
                return match lt {
                    Ty::Ref(..) | Ty::Own(_) | Ty::DmaOwn(_) | Ty::Array(..) => n,
                    _ => format!("&{}", n),
                };
            }
        }
        if !crate::sema::is_place_expr(e) {
            // 一時値への参照: 値を一時変数に置いて借りる / reference to a temporary
            let v = self.val(e);
            // 入れ子の配列リテラルの値はもう新しい一時配列なので、そのまま借りる / the value of a nested array literal is
            // already a new temporary array: borrow it as is
            if Self::nested_rows(&t).is_some() && matches!(e.kind, ExprKind::ArrayLit(_) | ExprKind::ArrayRepeat(..)) {
                return v;
            }
            // 1 段の配列リテラル（`f(&[1.0, 2.0])`）も同じ: C の配列は `T t[N] = 配列;` で写せないので、一時配列をそのまま借りる
            // a one-level array literal (`f(&[1.0, 2.0])`) as well: a C array cannot be copied with `T t[N] = array;`, so the
            // temporary array is borrowed as is
            if matches!(t, Ty::Array(..)) && matches!(e.kind, ExprKind::ArrayLit(_)) && v.chars().all(|c| c.is_ascii_alphanumeric() || c == '_') {
                return v;
            }
            let tmp = self.hoist_force(&t, &v);
            return match t {
                Ty::Own(_) | Ty::DmaOwn(_) | Ty::Array(..) => tmp,
                _ => format!("&{}", tmp),
            };
        }
        match t {
            Ty::Own(_) | Ty::DmaOwn(_) | Ty::Ref(..) => self.lv(e),
            Ty::Array(..) => self.lv(e),
            _ => format!("&{}", self.lv(e)),
        }
    }

    // ───────────── 呼び出し / calls ─────────────

    pub(super) fn call(&mut self, e: &Expr, callee: &str, args: &[Expr]) -> String {
        if let Some(c) = self.gc_call(e, args) {
            return c;
        }
        let kind = self.s.calls.get(&e.id).copied();
        match kind {
            Some(CallKind::Some) => {
                let t = self.ty(e);
                let v = self.val(&args[0]);
                self.some_value(&t, &v)
            }
            // Result の構築: {is_some = 成功, value, err} / building a Result: {is_some = success, value, err}
            Some(CallKind::Ok) | Some(CallKind::Err) => {
                let t = self.ty(e);
                let c = self.cty(&t);
                let ok = matches!(kind, Some(CallKind::Ok));
                let at = self.ty(&args[0]);
                if matches!(at, Ty::Unit | Ty::Never) {
                    let _ = self.val(&args[0]);
                    return format!("({}){{ .is_some = {} }}", c, ok);
                }
                let v = self.val(&args[0]);
                if ok {
                    if let Ty::Array(..) = at {
                        let n = self.new_tmp("r");
                        self.emit(format!("{} {} = {{ .is_some = true }};", c, n));
                        self.emit(format!("__builtin_memcpy({}.value, {}, sizeof {}.value);", n, v, n));
                        return n;
                    }
                    format!("({}){{ .is_some = true, .value = {} }}", c, v)
                } else {
                    format!("({}){{ .is_some = false, .err = {} }}", c, v)
                }
            }
            Some(CallKind::User(fi)) => {
                let params: Vec<Ty> = self.s.t.fns[fi].params.iter().map(|p| p.ty.clone()).collect();
                let ret = self.s.t.fns[fi].ret.clone();
                let name = self.fn_c_names[&fi].clone();
                let v = self.emit_call(e, &name, &params, &ret, args);
                if self.propagate_fns.contains(&fi) && self.flt_on() {
                    // 呼び出し先のラッチを自分のラッチへ取り込む（直後のコミット点で扱う） / take the callee's latch into ours
                    let r = if matches!(ret, Ty::Unit | Ty::Never) {
                        self.emit(format!("{};", v));
                        "(void)0".to_string()
                    } else {
                        self.hoist_force(&ret, &v)
                    };
                    self.flt_used = true;
                    self.emit(format!("_flt |= fascon__flt_pending; fascon__flt_pending = 0u; /* {} */", self.c("呼び出し先のラッチ", "the callee's latch")));
                    return r;
                }
                v
            }
            // 関数ポインタのローカル・引数・static を名前で呼ぶ / calling a function-pointer local, parameter or static by name
            Some(CallKind::Indirect) => {
                let (cv, ct) = match self.s.call_targets.get(&e.id) {
                    Some(Res::Local(b)) => (self.names.get(b).cloned().unwrap_or_default(), self.local(*b).ty.clone()),
                    Some(Res::Static(si)) => (format!("fsc_{}", self.s.t.statics[*si].name), self.s.t.statics[*si].ty.clone()),
                    _ => ("NULL".to_string(), Ty::Err),
                };
                // static の関数ポインタは読み取り専用の表の生の値（W^X で守られる）なので認証しない / a static function pointer is
                // a raw value in a read-only table (protected by W^X), so it is not authenticated
                let cv = if matches!(self.s.call_targets.get(&e.id), Some(Res::Static(_))) { cv } else { self.pac_auth(&ct, cv) };
                let (params, ret) = match ct {
                    Ty::Fn(ps, r) => (ps, *r),
                    _ => (Vec::new(), Ty::Unit),
                };
                self.emit_call(e, &cv, &params, &ret, args)
            }
            Some(CallKind::Builtin(b)) => self.builtin(e, b, args),
            None => format!("/* unresolved {} */ 0", callee),
        }
    }

    /// 呼び出しを下ろす（関数の直接呼び出しと関数ポインタの呼び出しで共通）: 参照引数は場所のアドレス、値引数は値。
    /// 呼ぶ前にコミット点、&mut @a[id] を渡したら直後に列の写しを作り直す
    /// lower a call (shared by direct calls and calls through function pointers): reference arguments are addresses of
    /// places, value arguments are values; a commit point before the call, and column mirrors rebuilt right after a call
    /// that received &mut @a[id]
    pub(super) fn emit_call(&mut self, e: &Expr, name: &str, params: &[Ty], ret: &Ty, args: &[Expr]) -> String {
        let before = self.at_count;
        let refs: Vec<&Expr> = args.iter().collect();
        // 参照引数は場所のアドレス、値引数は値 / reference args are addresses, value args are values
        let imp: Vec<bool> = refs.iter().map(|x| !self.pure(x)).collect();
        let coll = self.gc_collect_flags(&refs);
        let own_mark = self.gc_own_temps.len();
        let mut vals = Vec::new();
        let mut temps_to_drop: Vec<(Ty, String)> = Vec::new();
        // &mut @a[id]（列が読むフィールドに届くもの）を渡したら、呼び出しの直後に写しを作り直す
        // a &mut @a[id] argument reaching a field a column reads: rebuild the mirror right after the call
        let mut mirrors: Vec<(usize, u64, String)> = Vec::new();
        for (i, a) in refs.iter().enumerate() {
            let is_ref = matches!(params.get(i), Some(Ty::Ref(..)));
            let v = if let Some(from) = self.s.slice_args.get(&a.id).copied() {
                self.slice_arg(a, from)
            } else if is_ref {
                match &a.kind {
                    ExprKind::Ref { inner, mutable } => {
                        let it = self.ty(inner);
                        let cap = if *mutable { self.mirror_target(inner) } else { None };
                        let r = self.addr_place(inner);
                        self.arena_cap = None;
                        if let (Some((ma, mask)), Some(w)) = (cap, self.arena_cap_out.take()) {
                            mirrors.push((ma, mask, w));
                        }
                        if !crate::sema::is_place_expr(inner) && self.s.t.needs_drop(&it) {
                            let base = r.trim_start_matches('&').to_string();
                            temps_to_drop.push((it, base));
                        }
                        r
                    }
                    ExprKind::Path(_) => match self.s.res.get(&a.id) {
                        Some(Res::Local(b)) => self.names.get(b).cloned().unwrap_or_default(),
                        _ => self.val(a),
                    },
                    _ => self.val(a),
                }
            } else {
                self.val(a)
            };
            let later = imp[i + 1..].iter().any(|b| *b);
            let gc_later = coll.get(i + 1..).map_or(false, |c| c.iter().any(|b| *b));
            let fresh = !is_ref && gc_later && is_simple_c(&v) && self.gc_root_ty(&self.ty(a)) && self.gc_fresh_value(a);
            if (later && !is_simple_c(&v) && !is_ref) || fresh {
                let t = self.ty(a);
                let h = self.hoist_operand(&t, &v, gc_later);
                vals.push(h);
            } else {
                vals.push(v);
            }
        }
        // fascon-gc: 値渡しの own の一時値は、回収しうる被演算子を評価し終えてから呼び出し先の引数へ渡す（根から外す）
        // fascon-gc: by-value own temporaries go to the callee's parameters (leaving the roots) once the operands that may
        // collect have been evaluated
        if self.gc_own_temps.len() > own_mark {
            let ok: Vec<bool> = refs.iter().enumerate().map(|(i, _)| !matches!(params.get(i), Some(Ty::Ref(..)))).collect();
            let coll2: Vec<bool> = coll.iter().enumerate().map(|(i, c)| *c && ok[i]).collect();
            self.gc_settle_operands(&refs, &coll2, &mut vals, own_mark);
        }
        // 呼び出し先はこの関数のラッチを知らないので、呼ぶ前にコミット（引数の評価は先に済ませる）
        // the callee cannot see this function's latch: commit before the call (arguments are evaluated first)
        if self.flt_on() && self.at_count > before {
            for (i, a) in refs.iter().enumerate() {
                let t = self.ty(a);
                let v = std::mem::take(&mut vals[i]);
                vals[i] = self.hoist_any(&t, &v);
            }
        }
        // catch_fault の局所回復: 値渡しで呼び出し先へ移す own・ハンドルと、借りるだけの一時値は、手前のコミット点で異常の道へ
        // 抜けるとどのローカルにも属さないので、その道で解放する / catch_fault local recovery: owns and handles moved into the
        // callee by value, and borrowed temporaries, belong to no local when the commit point before the call takes the
        // error path, so that path drops them
        for (i, a) in refs.iter().enumerate() {
            if !matches!(params.get(i), Some(Ty::Ref(..))) {
                let t = self.ty(a);
                let v = vals[i].clone();
                self.pend_drop(&t, &v);
            }
        }
        for (t, tmp) in temps_to_drop.clone() {
            self.pend_drop(&t, &tmp);
        }
        let site = self.site(e.span);
        self.commit(&site);
        let call = format!("{}({})", name, vals.join(", "));
        if temps_to_drop.is_empty() && mirrors.is_empty() {
            call
        } else {
            let rt = ret.clone();
            let res = if rt == Ty::Unit || rt == Ty::Never {
                self.emit(format!("{};", call));
                "(void)0".to_string()
            } else {
                self.hoist_force(&rt, &call)
            };
            for (ma, mask, w) in mirrors {
                self.emit_mirror(ma, &w, mask, "&mut @a[id] を渡した呼び出しの直後 → 届く列の写しを作り直す", "right after a call that received &mut @a[id] → rebuild the column mirrors it reaches");
            }
            for (t, tmp) in temps_to_drop {
                let d = self.gc_drop_temp(&t, &tmp);
                self.emit(format!("{} /* {} */", d, self.c("借用した一時値を呼び出し直後に解放", "drop the borrowed temporary right after the call")));
            }
            res
        }
    }

    pub(super) fn some_value(&mut self, t: &Ty, v: &str) -> String {
        match t {
            Ty::Option(i) if Self::opt_niche(i) => v.to_string(),
            Ty::Option(i) => {
                let c = self.cty(t);
                if let Ty::Array(..) = **i {
                    let n = self.new_tmp("o");
                    self.emit(format!("{} {} = {{ .is_some = true }};", c, n));
                    self.emit(format!("__builtin_memcpy({}.value, {}, sizeof {}.value);", n, v, n));
                    n
                } else {
                    format!("({}){{ .is_some = true, .value = {} }}", c, v)
                }
            }
            _ => v.to_string(),
        }
    }

    pub(super) fn builtin(&mut self, e: &Expr, b: Builtin, args: &[Expr]) -> String {
        let refs: Vec<&Expr> = args.iter().collect();
        // 外へ影響が出る組み込み（出力・停止・MMIO）の直前はコミット点 / builtins with external effects are commit points
        let before = self.at_count;
        let site = self.site(e.span);
        if let Some(v) = self.universal_builtin(e, b, args, &site) {
            return v;
        }
        match b {
            Builtin::FloatFromBits(ft) => {
                let v = self.val(&args[0]);
                format!("f20_{}_from_bits({})", ft.name(), strip_parens(&v))
            }
            Builtin::PrintInt | Builtin::PutInt | Builtin::PutHex => {
                let at = self.ty(&args[0]);
                let v = self.val(&args[0]);
                let v = self.effect_arg(before, &at, v);
                self.commit(&site);
                let signed = matches!(at, Ty::Int(i) if i.signed());
                match b {
                    Builtin::PrintInt => {
                        if signed {
                            format!("fascon_print_i64((int64_t){})", paren(&v))
                        } else {
                            format!("fascon_print_u64((uint64_t){})", paren(&v))
                        }
                    }
                    Builtin::PutInt => {
                        if signed {
                            format!("fascon_put_i64((int64_t){})", paren(&v))
                        } else {
                            format!("fascon_put_u64((uint64_t){})", paren(&v))
                        }
                    }
                    _ => format!("fascon_put_hex((uint64_t){})", paren(&v)),
                }
            }
            Builtin::Put => {
                let at = self.ty(&args[0]);
                let v = self.val(&args[0]);
                let v = self.effect_arg(before, &at, v);
                self.commit(&site);
                match at {
                    Ty::Int(i) if i.signed() => format!("fascon_put_i64((int64_t){})", paren(&v)),
                    Ty::Int(_) => format!("fascon_put_u64((uint64_t){})", paren(&v)),
                    Ty::Float(ft) => format!("fascon_put_{}({})", ft.name(), strip_parens(&v)),
                    Ty::Str => format!("fascon_put_str({})", v),
                    Ty::Bool => format!("fascon_put_str({} ? FASCON_STR(\"true\") : FASCON_STR(\"false\"))", paren(&v)),
                    _ => format!("fascon_put_i64((int64_t){})", paren(&v)),
                }
            }
            Builtin::PutBytes => {
                let from = self.s.slice_args.get(&args[0].id).copied().unwrap_or(crate::sema::SliceFrom::Slice);
                let v = self.slice_arg(&args[0], from);
                self.commit(&site);
                format!("fascon_put_bytes({})", v)
            }
            Builtin::PrintStr | Builtin::PutStr => {
                let v = self.val(&args[0]);
                let v = self.effect_arg(before, &Ty::Str, v);
                self.commit(&site);
                if b == Builtin::PrintStr {
                    format!("fascon_print_str({})", v)
                } else {
                    format!("fascon_put_str({})", v)
                }
            }
            Builtin::Panic => {
                let msg = match &args[0].kind {
                    ExprKind::Str(s) => c_escape(s),
                    _ => {
                        let v = self.val(&args[0]);
                        let v = self.effect_arg(before, &Ty::Str, v);
                        format!("{}.ptr", v)
                    }
                };
                self.commit(&site);
                format!("fascon_panic(FASCON_PANIC_USER, {}, {})", msg, site)
            }
            Builtin::Drop => {
                let t = self.ty(&args[0]);
                let v = self.val(&args[0]);
                if self.s.t.needs_drop(&t) {
                    let tmp = self.hoist_force(&t, &v);
                    let d = self.gc_drop_temp(&t, &tmp);
                    self.emit(format!("{} /* drop(): {} */", d, self.c("ここで所有リージョンを一括解放", "bulk-free the own region here")));
                }
                "(void)0".to_string()
            }
            Builtin::CpuRelax => "fascon_cpu_relax()".to_string(),
            Builtin::Min | Builtin::Max => {
                let op = if matches!(b, Builtin::Min) { "<" } else { ">" };
                let t = self.ty(e);
                let x = self.val(&args[0]);
                let x = self.hoist_any(&t, &x);
                let y = self.val(&args[1]);
                let y = self.hoist_any(&t, &y);
                format!("(({x}) {op} ({y}) ? ({x}) : ({y}))", x = x, y = y, op = op)
            }
            Builtin::TimerFreq => "fascon_plat_timer_freq()".to_string(),
            Builtin::TimerNow => "fascon_plat_timer_now()".to_string(),
            Builtin::TimerArm => {
                let t = self.ty(&args[0]);
                let v = self.val(&args[0]);
                let v = self.effect_arg(before, &t, v);
                self.commit(&site);
                format!("fascon_plat_timer_arm({})", v)
            }
            Builtin::IrqOpen => {
                self.commit(&site);
                "fascon_plat_irq_open()".to_string()
            }
            Builtin::WaitIrq => {
                self.commit(&site);
                "fascon_plat_wait_irq()".to_string()
            }
            Builtin::Fence => "fascon_hw_fence()".to_string(),
            Builtin::CompilerFence => "fascon_compiler_fence()".to_string(),
            Builtin::CpuId => "fascon_plat_cpu_id()".to_string(),
            Builtin::CpuCount => "fascon_plat_cpu_count()".to_string(),
            Builtin::SpawnOn => {
                let fi = self.s.spawns.iter().find(|x| x.0 == e.id).map(|x| x.1).unwrap_or(0);
                let fname = self.s.t.fns[fi].name.clone();
                let core = self.val(&args[0]);
                let core = self.hoist_any(&Ty::Int(IntTy::U32), &core);
                let arg = match args.get(2) {
                    Some(a) => {
                        let at = self.ty(a);
                        let v = self.val(a);
                        let v = self.hoist_any(&at, &v);
                        if matches!(at, Ty::Own(_) | Ty::DmaOwn(_)) { format!("(uint64_t)(uintptr_t){}", v) } else { format!("(uint64_t){}", v) }
                    }
                    None => "0u".to_string(),
                };
                self.commit(&site);
                format!("fascon_plat_spawn_on({}, fsc_spawn_{}, {})", core, fname, arg)
            }
            Builtin::HeapLiveBlocks => "fascon_heap_live_blocks()".to_string(),
            Builtin::HeapLiveBytes => "fascon_heap_live_bytes()".to_string(),
            Builtin::Halt => {
                self.commit(&site);
                "fascon_halt()".to_string()
            }
            Builtin::Exit => {
                let t = self.ty(&args[0]);
                let v = self.val(&args[0]);
                let v = self.effect_arg(before, &t, v);
                self.commit(&site);
                format!("fascon_exit({})", v)
            }
            // ユニバーサル OS 拡張（universal_builtin が先に処理する） / universal-OS extension (handled first by universal_builtin)
            Builtin::CopyFromUser | Builtin::CopyToUser | Builtin::SubmitDma | Builtin::CtEq | Builtin::Schedule | Builtin::SleepTicks | Builtin::RcuSynchronize | Builtin::ClockMonoNs | Builtin::CpuThis | Builtin::Fault | Builtin::Select | Builtin::Declassify | Builtin::RandomBytes => "0".to_string(),
            Builtin::MmioRead(bits) => {
                let t = self.ty(&args[0]);
                let v = self.val(&args[0]);
                let v = self.effect_arg(before, &t, v);
                self.commit(&site);
                format!("fascon_mmio_read{}((uintptr_t){})", bits, paren(&v))
            }
            Builtin::MmioWrite(bits) => {
                let mut vs = self.operands(&refs);
                for (i, a) in refs.iter().enumerate() {
                    let t = self.ty(a);
                    let v = std::mem::take(&mut vs[i]);
                    vs[i] = self.effect_arg(before, &t, v);
                }
                self.commit(&site);
                format!("fascon_mmio_write{}((uintptr_t){}, {})", bits, paren(&vs[0]), vs[1])
            }
        }
    }

    pub(super) fn method(&mut self, e: &Expr, recv: &Expr, _name: &str, args: &[Expr]) -> String {
        if let Some(k) = self.s.methods.get(&e.id).copied() {
            if let Some(v) = self.universal_method(e, recv, k, args) {
                return v;
            }
        }
        let k = match self.s.methods.get(&e.id) {
            Some(k) => *k,
            None => return "0".to_string(),
        };
        let t = self.ty(e);
        let rt = self.ty(recv);
        let opt_inner = match rt.strip_ref() {
            Ty::Option(i) => Some((**i).clone()),
            _ => None,
        };
        match k {
            MethodKind::FloatToBits(ft) => format!("f20_{}_to_bits({})", ft.name(), strip_parens(&self.val(recv))),
            MethodKind::FloatIsNan(ft) => format!("f20_{}_is_nan({})", ft.name(), strip_parens(&self.val(recv))),
            MethodKind::FloatIsFinite(ft) => format!("f20_{}_is_finite({})", ft.name(), strip_parens(&self.val(recv))),
            MethodKind::FloatAbs(ft) => format!("f20_{}_abs({})", ft.name(), strip_parens(&self.val(recv))),
            MethodKind::ResIsOk | MethodKind::ResIsErr | MethodKind::ResUnwrap | MethodKind::ResUnwrapOr | MethodKind::FaultCode | MethodKind::UserLen => "0".to_string(),
            MethodKind::ProcOnCpu(_) | MethodKind::ProcOffCpu(_) | MethodKind::ProcCpuMask(_) | MethodKind::ProcMapPage(_) | MethodKind::ProcSharePage(_) | MethodKind::ProcCowCopy(_) | MethodKind::ProcUnmapPage(_) | MethodKind::ProcTlbFlush(_) | MethodKind::ProcPeek(_) | MethodKind::ProcTlbCount(..) => "0".to_string(),
            MethodKind::IsSome | MethodKind::IsNone => {
                let v = self.val(recv);
                let i = opt_inner.unwrap_or(Ty::Err);
                let some = if Self::opt_niche(&i) {
                    match i {
                        Ty::Id(_) | Ty::GpuBuf(_) | Ty::Qubit(_) | Ty::QReg(..) => format!("({} != 0u)", v),
                        Ty::Str => format!("({}.ptr != NULL)", v),
                        _ => format!("({} != NULL)", v),
                    }
                } else {
                    format!("{}.is_some", paren(&v))
                };
                if k == MethodKind::IsSome {
                    some
                } else {
                    negate(&some)
                }
            }
            MethodKind::Take => {
                let place = self.lv(recv);
                let n = self.new_tmp("tk");
                let ot = rt.strip_ref().clone();
                let d = self.cdecl(&ot, &n);
                let z = self.zero_value(&ot);
                self.emit(format!("{} = {}; {} = {}; /* .take() */", d, place, place, z));
                n
            }
            MethodKind::Unwrap | MethodKind::UnwrapOr => {
                let v = self.val(recv);
                let ot = rt.strip_ref().clone();
                let i = opt_inner.unwrap_or(Ty::Err);
                let tmp = self.hoist_force(&ot, &v);
                let (test, value) = if Self::opt_niche(&i) {
                    (
                        match i {
                            Ty::Id(_) | Ty::GpuBuf(_) | Ty::Qubit(_) | Ty::QReg(..) => format!("{} == 0u", tmp),
                            Ty::Str => format!("{}.ptr == NULL", tmp),
                            _ => format!("{} == NULL", tmp),
                        },
                        tmp.clone(),
                    )
                } else {
                    (format!("!{}.is_some", tmp), format!("{}.value", tmp))
                };
                if k == MethodKind::Unwrap {
                    let site = self.site(e.span);
                    self.emit(format!("if (FASCON_UNLIKELY({})) fascon_unwrap_panic({});", test, site));
                    value
                } else {
                    let d = self.val(&args[0]);
                    format!("({} ? {} : {})", test, d, value)
                }
            }
            MethodKind::Clone => {
                let base = rt.strip_ref().clone();
                let v = match &rt {
                    Ty::Ref(..) => match &recv.kind {
                        ExprKind::Path(_) => match self.s.res.get(&recv.id) {
                            Some(Res::Local(b)) if !self.s.auto_deref.contains(&recv.id) => {
                                let n = self.names.get(b).cloned().unwrap_or_default();
                                if matches!(base, Ty::Own(_) | Ty::DmaOwn(_)) {
                                    n
                                } else {
                                    format!("(*{})", n)
                                }
                            }
                            _ => self.val(recv),
                        },
                        _ => self.val(recv),
                    },
                    _ => self.lv_or_val(recv),
                };
                let _ = t;
                self.clone_expr(&base, &v)
            }
            MethodKind::StrLen => {
                let v = self.val(recv);
                format!("(uintptr_t){}.len", paren(&v))
            }
            MethodKind::StrByte => {
                let v = self.val(recv);
                let i = self.val(&args[0]);
                format!("fascon_str_byte({}, (uint64_t){}, {})", v, paren(&i), self.site(args[0].span))
            }
            MethodKind::ArrLen => match rt.deref_all() {
                Ty::Array(_, n) => format!("((uintptr_t){}u)", n),
                _ => "0".to_string(),
            },
            MethodKind::IdIndex | MethodKind::IdGeneration => {
                let (n, bump) = match rt.deref_all() {
                    Ty::Id(a) | Ty::Dma(a) | Ty::GpuBuf(a) | Ty::Qubit(a) | Ty::QReg(a, _) => (self.s.t.arenas[*a].name.clone(), self.s.t.arenas[*a].bump),
                    _ => (String::new(), false),
                };
                // バンプアリーナの Id は 64 ビット（F20_BID_*） / Ids of bump arenas are 64 bits (F20_BID_*)
                let m = match (k, bump) {
                    (MethodKind::IdIndex, false) => "F20_ID_INDEX",
                    (MethodKind::IdIndex, true) => "F20_BID_INDEX",
                    (_, false) => "F20_ID_GEN",
                    (_, true) => "F20_BID_GEN",
                };
                format!("{}({}, ARENA_{}_K)", m, self.val(recv), n)
            }
            MethodKind::IdRaw => self.val(recv),
            MethodKind::ArenaAlloc(a) => {
                let n = self.s.t.arenas[a].name.clone();
                let et = self.s.t.arenas[a].elem.clone();
                let v = self.val(&args[0]);
                let arg = if (v.starts_with('(') && v.contains("){")) || (is_simple_c(&v) && v.chars().next().map_or(false, |c| c.is_ascii_alphabetic() || c == '_')) {
                    format!("&{}", v)
                } else {
                    let tmp = self.hoist_force(&et, &v);
                    format!("&{}", tmp)
                };
                if self.s.user_starts.contains(&e.id) {
                    // `@t.start_user(値, 入口の番地, スタックの番地)`: 確保 + EL0 の文脈の用意 / alloc + an EL0 context
                    let (t1, t2) = (self.ty(&args[1]), self.ty(&args[2]));
                    let ev = self.val(&args[1]);
                    let ev = self.hoist_any(&t1, &ev);
                    let sv = self.val(&args[2]);
                    let sv = self.hoist_any(&t2, &sv);
                    let site = self.site(e.span);
                    self.commit(&site);
                    return format!("arena_{}_start_user({}, {}, {})", n, arg, ev, sv);
                }
                if self.s.task_starts.contains(&e.id) {
                    // `@t.start(値, 入口, 引数)`: 確保 + 文脈の用意 / alloc + context setup
                    let entry = self.val(&args[1]);
                    let ta = self.ty(&args[2]);
                    let av = self.val(&args[2]);
                    let av = self.hoist_any(&ta, &av);
                    let site = self.site(e.span);
                    self.commit(&site);
                    return format!("arena_{}_start({}, {}, {})", n, arg, entry, av);
                }
                format!("arena_{}_alloc({})", n, arg)
            }
            MethodKind::ArenaFree(a) => {
                let n = self.s.t.arenas[a].name.clone();
                format!("arena_{}_free({})", n, self.val(&args[0]))
            }
            MethodKind::ArenaRemove(a) => {
                let n = self.s.t.arenas[a].name.clone();
                let id = self.val(&args[0]);
                let ot = t.clone();
                let c = self.cty(&ot);
                let tmp = self.new_tmp("rm");
                self.emit(format!("{} {} = {{ .is_some = false }};", c, tmp));
                self.emit(format!("{}.is_some = arena_{}_remove({}, &{}.value);", tmp, n, id, tmp));
                tmp
            }
            MethodKind::ArenaContains(a) => {
                let n = self.s.t.arenas[a].name.clone();
                format!("(arena_{}_get({}) != NULL)", n, self.val(&args[0]))
            }
            MethodKind::DmaRegionPhys(d) => format!("((uint64_t)(uintptr_t)dma_{})", self.s.t.dmas[d].name),
            MethodKind::DmaRegionLen(d) => format!("UINT64_C({})", self.s.t.dmas[d].len),
            MethodKind::DmaLend(a) => {
                let n = self.s.t.arenas[a].name.clone();
                let h = self.val(&args[0]);
                let ht = self.ty(&args[0]).clone();
                self.pend_drop(&ht, &h);
                let site = self.site(e.span);
                self.commit(&site);
                format!("arena_{}_lend({})", n, h)
            }
            MethodKind::DmaReclaim(a) => {
                let n = self.s.t.arenas[a].name.clone();
                let raw = self.val(&args[0]);
                format!("arena_{}_reclaim((uint32_t)({}))", n, raw)
            }
            // 装置へ出す前に、それまでの検査の結果（ラッチ）を確かめる / check the latched results before offloading
            MethodKind::GpuDispatch(a) => {
                let n = self.s.t.arenas[a].name.clone();
                let k = self.val(&args[0]);
                let g = self.val(&args[1]);
                let b = self.val(&args[2]);
                let h = self.val(&args[3]);
                let ht = self.ty(&args[3]).clone();
                self.pend_drop(&ht, &h);
                let site = self.site(e.span);
                self.commit(&site);
                format!("arena_{}_dispatch((uint32_t)({}), (uint64_t)({}), (uint64_t)({}), {})", n, k, g, b, h)
            }
            MethodKind::GpuReclaim(a) | MethodKind::GpuReclaimWait(a) => {
                let n = self.s.t.arenas[a].name.clone();
                let f = self.val(&args[0]);
                format!("arena_{}_reclaim({}, {})", n, f, if matches!(k, MethodKind::GpuReclaimWait(_)) { 1 } else { 0 })
            }
            // quantum_arena（2026-12）: ゲートは共通プラグイン ABI の op1 / op2（汎用の gate1 / gate2 と同じ C）
            // quantum_arena (December 2026): gates go through op1 / op2 of the common plugin ABI (the same C as the generic
            // gate1 / gate2)
            MethodKind::QpuGate(a, op) if self.s.t.arenas[a].accel() => {
                let (nq, angle) = crate::sema::qpu_gate(op).map_or((1u8, false), |g| (g.1, g.2));
                let aop = crate::sema::AccelOp { modes: nq, at: false, width: 0, id: Some(op), generic: false, nparams: u8::from(angle) };
                self.accel_op_c(e, a, aop, args)
            }
            MethodKind::QpuGateAt(a, op, count) if self.s.t.arenas[a].accel() => {
                let (nq, angle) = crate::sema::qpu_gate(op).map_or((1u8, false), |g| (g.1, g.2));
                let aop = crate::sema::AccelOp { modes: nq, at: true, width: count, id: Some(op), generic: false, nparams: u8::from(angle) };
                self.accel_op_c(e, a, aop, args)
            }
            MethodKind::AccelElem(a, op) => self.accel_op_c(e, a, op, args),
            // photonic_arena の検出: 光モード（光バス）は値で消える / photonic detection: the mode (bus) is consumed by value
            MethodKind::OptDetect(a) | MethodKind::OptHomodyne(a) | MethodKind::OptDetectBus(a, _) => {
                let n = self.s.t.arenas[a].name.clone();
                let m = self.val(&args[0]);
                let m = self.hoist_any(&self.ty(&args[0]).clone(), &m);
                let mt = self.ty(&args[0]).clone();
                self.pend_drop(&mt, &m);
                match k {
                    MethodKind::OptHomodyne(_) => {
                        let th = match args.get(1) {
                            Some(x) => self.val(x),
                            None => "0.0".to_string(),
                        };
                        let site = self.site(e.span);
                        self.commit(&site);
                        format!("arena_{}_homodyne({}, (double)({}))", n, m, th)
                    }
                    MethodKind::OptDetectBus(_, count) => {
                        let site = self.site(e.span);
                        self.commit(&site);
                        format!("arena_{}_detect_bus({}, {}u)", n, m, count)
                    }
                    _ => {
                        let site = self.site(e.span);
                        self.commit(&site);
                        format!("arena_{}_detect({})", n, m)
                    }
                }
            }
            MethodKind::AccelBindSpe(a, _) => {
                let n = self.s.t.arenas[a].name.clone();
                let site = self.site(e.span);
                self.commit(&site);
                format!("arena_{}_bind_spe()", n)
            }
            // spe_arena: カーネルを仮想 SPE へ出す（DMA の踏み台と直接の関数の 2 つを渡す） / send a kernel to a virtual SPE (the
            // DMA trampoline and the direct function are both passed)
            MethodKind::SpeDispatch(a, fi) => {
                let n = self.s.t.arenas[a].name.clone();
                let kname = if fi == usize::MAX { "?".to_string() } else { self.s.t.fns[fi].name.clone() };
                let at = self.ty(&args[1]).clone();
                let av = self.val(&args[1]);
                let av = match at {
                    Ty::Float(FloatTy::F64) => format!("f20_f64_to_bits({})", av),
                    Ty::Float(FloatTy::F32) => format!("(uint64_t)f20_f32_to_bits({})", av),
                    _ => format!("(uint64_t)({})", av),
                };
                let av = self.hoist_any(&Ty::Int(IntTy::U64), &av);
                let h = self.val(&args[2]);
                let ht = self.ty(&args[2]).clone();
                self.pend_drop(&ht, &h);
                let site = self.site(e.span);
                self.commit(&site);
                format!("arena_{n}_sdispatch(fsc_spe_dma_{n}_{k}, fsc_spe_direct_{n}_{k}, {av}, {h})", n = n, k = kname, av = av, h = h)
            }
            MethodKind::SpeReclaim(a) | MethodKind::SpeReclaimWait(a) => {
                let n = self.s.t.arenas[a].name.clone();
                let f = self.val(&args[0]);
                format!("arena_{}_sreclaim({}, {})", n, f, if matches!(k, MethodKind::SpeReclaimWait(_)) { 1 } else { 0 })
            }
            MethodKind::SpeLocalStore(a) => format!("((uintptr_t)ARENA_{}_LS)", self.s.t.arenas[a].name),
            // qpu_arena: 装置に触る前に、それまでの検査の結果（ラッチ）を確かめる / qpu_arena: check the latched results
            // before touching the device
            MethodKind::QpuAlloc(a) => {
                let n = self.s.t.arenas[a].name.clone();
                let site = self.site(e.span);
                self.commit(&site);
                format!("arena_{}_qalloc(1u)", n)
            }
            MethodKind::QpuAllocReg(a, count) => {
                let n = self.s.t.arenas[a].name.clone();
                let site = self.site(e.span);
                self.commit(&site);
                format!("arena_{}_qalloc({}u)", n, count)
            }
            // レジスタへのゲート: レジスタは借りるだけなので、ハンドルの値（`&mut r` の r、`&mut QReg` の引数なら `*r`）を渡す。
            // 添字は uint64_t にして範囲を確かめる（負の値は大きな値になって範囲外）
            // a gate on a register: the register is only borrowed, so the handle value is passed (r of `&mut r`, `*r` for a
            // `&mut QReg` parameter); indices become uint64_t and are range-checked (a negative value turns into a large one)
            MethodKind::QpuGateAt(a, op, count) => {
                let n = self.s.t.arenas[a].name.clone();
                let (nq, angle) = crate::sema::qpu_gate(op).map_or((1u8, false), |g| (g.1, g.2));
                let r = match args.first().map(|x| &x.kind) {
                    Some(ExprKind::Ref { inner, .. }) => self.val(inner),
                    _ => match args.first() {
                        Some(x) => self.val(x),
                        None => "0u".to_string(),
                    },
                };
                let r = self.hoist_any(&Ty::QReg(a, count), &r);
                let mut idx: Vec<String> = Vec::new();
                for x in args.iter().skip(1).take(nq as usize) {
                    let v = self.val(x);
                    let v = self.hoist_any(&Ty::Int(IntTy::U64), &format!("(uint64_t)({})", v));
                    idx.push(v);
                }
                let param = if angle {
                    match args.get(1 + nq as usize) {
                        Some(x) => {
                            let v = self.val(x);
                            format!("(double)({})", v)
                        }
                        None => "0.0".to_string(),
                    }
                } else {
                    "0.0".to_string()
                };
                let site = self.site(e.span);
                self.commit(&site);
                let op_c = crate::sema::qpu_gate_macro(op);
                if nq == 2 && idx.len() == 2 {
                    format!("arena_{}_gate2_at({}, {}, {}u, {}, {}, {})", n, op_c, r, count, idx[0], idx[1], param)
                } else {
                    format!("arena_{}_gate1_at({}, {}, {}u, {}, {})", n, op_c, r, count, idx.first().cloned().unwrap_or_else(|| "0u".to_string()), param)
                }
            }
            MethodKind::QpuMeasureReg(a, count) | MethodKind::QpuResetReg(a, count) => {
                let n = self.s.t.arenas[a].name.clone();
                let r = self.val(&args[0]);
                let rt0 = self.ty(&args[0]).clone();
                self.pend_drop(&rt0, &r);
                let site = self.site(e.span);
                self.commit(&site);
                if matches!(k, MethodKind::QpuMeasureReg(..)) {
                    format!("arena_{}_measure_reg({}, {}u)", n, r, count)
                } else {
                    format!("arena_{}_qreset_reg({}, {}u)", n, r, count)
                }
            }
            // ゲート: 量子ビットは借りるだけなので、ハンドルの値（`&mut q` の q、`&mut Qubit` の引数なら `*q`）を渡す
            // gates: qubits are only borrowed, so the handle values are passed (q of `&mut q`, `*q` for a `&mut Qubit` parameter)
            MethodKind::QpuGate(a, op) => {
                let n = self.s.t.arenas[a].name.clone();
                let (nq, angle) = crate::sema::qpu_gate(op).map_or((1u8, false), |g| (g.1, g.2));
                let mut qs: Vec<String> = Vec::new();
                for x in args.iter().take(nq as usize) {
                    let v = match &x.kind {
                        ExprKind::Ref { inner, .. } => self.val(inner),
                        _ => self.val(x),
                    };
                    let v = self.hoist_any(&Ty::Qubit(a), &v);
                    qs.push(v);
                }
                let param = if angle {
                    match args.get(nq as usize) {
                        Some(x) => {
                            let v = self.val(x);
                            format!("(double)({})", v)
                        }
                        None => "0.0".to_string(),
                    }
                } else {
                    "0.0".to_string()
                };
                let site = self.site(e.span);
                self.commit(&site);
                let op_c = crate::sema::qpu_gate_macro(op);
                if nq == 2 && qs.len() == 2 {
                    format!("arena_{}_gate2({}, {}, {}, {})", n, op_c, qs[0], qs[1], param)
                } else {
                    format!("arena_{}_gate1({}, {}, {})", n, op_c, qs.first().cloned().unwrap_or_else(|| "0u".to_string()), param)
                }
            }
            MethodKind::QpuMeasure(a) | MethodKind::QpuReset(a) => {
                let n = self.s.t.arenas[a].name.clone();
                let q = self.val(&args[0]);
                let qt = self.ty(&args[0]).clone();
                self.pend_drop(&qt, &q);
                let site = self.site(e.span);
                self.commit(&site);
                if matches!(k, MethodKind::QpuMeasure(_)) {
                    format!("arena_{}_measure({})", n, q)
                } else {
                    format!("arena_{}_qreset({})", n, q)
                }
            }
            MethodKind::QpuDispatch(a) => {
                let n = self.s.t.arenas[a].name.clone();
                let c = self.val(&args[0]);
                let c = self.hoist_any(&Ty::Int(IntTy::U32), &c);
                let s = self.val(&args[1]);
                let site = self.site(e.span);
                self.commit(&site);
                format!("arena_{}_qdispatch((uint32_t)({}), (uint32_t)({}))", n, c, s)
            }
            MethodKind::QpuReclaim(a) | MethodKind::QpuReclaimWait(a) => {
                let n = self.s.t.arenas[a].name.clone();
                let f = self.val(&args[0]);
                if matches!(k, MethodKind::QpuReclaimWait(_)) {
                    format!("(void)arena_{}_qreclaim({}, 1)", n, f)
                } else {
                    format!("arena_{}_qreclaim({}, 0)", n, f)
                }
            }
            MethodKind::DmaPhys(a) => {
                let n = self.s.t.arenas[a].name.clone();
                let h = self.val(recv);
                format!("((uint64_t)(uintptr_t)arena_{}_slot({}))", n, h)
            }
            MethodKind::SliceLen => {
                let s = self.slice_ptr(recv);
                format!("{}->n", s)
            }
            MethodKind::Window(_) | MethodKind::View(..) | MethodKind::UserMemOf(_) => "NULL".to_string(),
            // チャネル: 送信は空きができるまで、recv_wait は届くまで待つ（どちらもロックなし）。recv は無ければ None
            // channels: send waits for room and recv_wait for a value (both lock-free); recv gives None when empty
            MethodKind::ChanSend(c) => {
                let n = self.s.t.chans[c].name.clone();
                let et = self.s.t.chans[c].elem.clone();
                let v = self.val(&args[0]);
                let v = self.hoist_any(&et, &v);
                self.pend_drop(&et, &v);
                let site = self.site(e.span);
                self.commit(&site);
                format!("chan_{}_send({})", n, v)
            }
            MethodKind::ChanRecvWait(c) => {
                let site = self.site(e.span);
                self.commit(&site);
                format!("chan_{}_recv_wait()", self.s.t.chans[c].name)
            }
            MethodKind::ChanRecv(c) => {
                let n = self.s.t.chans[c].name.clone();
                let et = self.s.t.chans[c].elem.clone();
                let ct = self.cty(&et);
                let (tmp, ok) = (self.new_tmp("cv"), self.new_tmp("ck"));
                let d = if ct.ends_with('*') { format!("{}{}", ct, tmp) } else { format!("{} {}", ct, tmp) };
                self.emit(format!("{};", d));
                self.emit(format!("__builtin_memset(&{}, 0, sizeof {});", tmp, tmp));
                self.emit(format!("const bool {} = chan_{}_try_recv(&{});", ok, n, tmp));
                if Self::opt_niche(&et) {
                    format!("({} ? {} : ({})0)", ok, tmp, ct)
                } else {
                    let ot = self.cty(&Ty::Option(Box::new(et)));
                    format!("(({}){{ .is_some = {}, .value = {} }})", ot, ok, tmp)
                }
            } // 対象の位置でだけ使う（lower_match） / scrutinee only
            MethodKind::ReadAt(sid) => {
                let (p, len) = self.bytes_of(recv);
                let off = self.val(&args[1]);
                let st_name = self.struct_name(sid);
                let m = self.new_tmp("r");
                self.emit(format!("const {} *{} = (const {} *)f20_view((uint8_t *)({}), {}, {}, sizeof({}));", st_name, m, st_name, p, len, off, st_name));
                let oc = self.cty(&t);
                let o = self.new_tmp("o");
                self.emit(format!("{} {} = {{ .is_some = false }};", oc, o));
                self.emit(format!("if ({} != NULL) {{ {}.is_some = true; {}.value = *{}; }}", m, o, o, m));
                o
            }
            MethodKind::CopyFrom => {
                let (dp, dl) = self.bytes_of(recv);
                let from = self.s.slice_args.get(&args[0].id).copied().unwrap_or(crate::sema::SliceFrom::Slice);
                let s = self.slice_arg(&args[0], from);
                let s = s.trim_start_matches('&').to_string();
                let (sp, sl) = if s == self.slice_ptr(&args[0]) && from == crate::sema::SliceFrom::Slice { (format!("{}->p", s), format!("{}->n", s)) } else { (format!("{}.p", s), format!("{}.n", s)) };
                format!("(void)f20_bytes_copy((uint8_t *)({}), {}, {}, {})", dp, dl, sp, sl)
            }
            MethodKind::IntOp(code) => {
                let it = match rt.deref_all() {
                    Ty::Int(i) => *i,
                    _ => IntTy::U64,
                };
                let ity = Ty::Int(it);
                let a = self.val(recv);
                let a = self.hoist_any(&ity, &a);
                let b = self.val(&args[0]);
                let b = self.hoist_any(&ity, &b);
                let ct = it.c_name();
                let f = ["add", "sub", "mul"][(code % 3) as usize];
                match code {
                    // 結果を捨てずに切り詰める（符号付きでも未定義動作にならない） / truncating, never undefined even when signed
                    0..=2 => {
                        let r = self.new_tmp("w");
                        self.emit(format!("{} {}; (void)__builtin_{}_overflow({}, {}, &{});", ct, r, f, a, b, r));
                        r
                    }
                    3..=5 => {
                        let r = self.new_tmp("c");
                        let ov = self.new_tmp("ov");
                        self.emit(format!("{} {}; const bool {} = __builtin_{}_overflow({}, {}, &{});", ct, r, ov, f, a, b, r));
                        let some = self.some_value(&t, &r);
                        let oc = self.cty(&t);
                        format!("({} ? ({}){{ .is_some = false }} : {})", ov, oc, some)
                    }
                    _ => {
                        let f = if code == 6 { "add" } else { "sub" };
                        let r = self.new_tmp("s");
                        let (lo, hi) = if it.signed() {
                            (format!("(({ct})(UINT64_C(1) << (sizeof({ct}) * 8u - 1u)))", ct = ct), format!("(({ct})((UINT64_C(1) << (sizeof({ct}) * 8u - 1u)) - 1u))", ct = ct))
                        } else {
                            (format!("(({})0)", ct), format!("(({ct})~({ct})0)", ct = ct))
                        };
                        let sat = if code == 6 {
                            if it.signed() { format!("(({}) < 0 ? {} : {})", b, lo, hi) } else { hi.clone() }
                        } else if it.signed() {
                            format!("(({}) < 0 ? {} : {})", b, hi, lo)
                        } else {
                            lo.clone()
                        };
                        self.emit(format!("{} {}; if (__builtin_{}_overflow({}, {}, &{})) {} = {};", ct, r, f, a, b, r, r, sat));
                        r
                    }
                }
            }
            MethodKind::TaskCurrent(a) => format!("(({})fascon_plat_task_current())", self.id_name(a)),
            MethodKind::TaskYield(a) | MethodKind::TaskResume(a) | MethodKind::TaskEnter(a) => {
                let n = self.s.t.arenas[a].name.clone();
                let it = self.ty(&args[0]);
                let id = self.val(&args[0]);
                let id = self.hoist_any(&it, &id);
                let site = self.site(e.span);
                self.commit(&site);
                let f = match k {
                    MethodKind::TaskYield(_) => "fascon_plat_task_yield",
                    MethodKind::TaskResume(_) => "fascon_plat_task_resume",
                    _ => "fascon_plat_task_enter",
                };
                format!("{}(F20_ID_INDEX({}, ARENA_{}_K), {})", f, id, n, id)
            }
            MethodKind::TaskExit(a) => {
                let n = self.s.t.arenas[a].name.clone();
                let site = self.site(e.span);
                self.commit(&site);
                format!("fsc_task_exit_{}()", n)
            }
            MethodKind::ArenaLen(a) if self.s.t.arenas[a].bump => format!("((uintptr_t)arena_{}.st.top)", self.s.t.arenas[a].name),
            // qpu_arena: 持っている量子ビットの数（レジスタは N 本と数える） / qpu_arena: the number of qubits held (a register counts N)
            MethodKind::ArenaLen(a) if self.s.t.arenas[a].qpu => format!("((uintptr_t)arena_{}_qpu_used)", self.s.t.arenas[a].name),
            MethodKind::ArenaLen(a) => format!("((uintptr_t)arena_{}.st.live)", self.s.t.arenas[a].name),
            MethodKind::ArenaCapacity(a) => format!("((uintptr_t){}u)", self.s.t.arenas[a].cap),
            MethodKind::ArenaValidate(a) => {
                let n = self.s.t.arenas[a].name.clone();
                let v = self.val(&args[0]);
                if self.s.t.arenas[a].bump {
                    format!("f20_bump_validate(arena_{n}.gen, arena_{n}.st.top, ARENA_{n}_K, {v})", n = n, v = v)
                } else {
                    format!("f20_arena_validate(arena_{n}.gen, arena_{n}.link, ARENA_{n}_CAP, ARENA_{n}_K, {v})", n = n, v = v)
                }
            }
            MethodKind::ArenaGet(a) | MethodKind::ArenaGetMut(a) => {
                let n = self.s.t.arenas[a].name.clone();
                format!("arena_{}_get({})", n, self.val(&args[0]))
            }
            MethodKind::MmioLen(m) => format!("((uintptr_t)MMIO_{}_LEN)", self.s.t.mmios[m].name.to_uppercase()),
            MethodKind::MmioWidth(m) => format!("((uintptr_t)MMIO_{}_W)", self.s.t.mmios[m].name.to_uppercase()),
            MethodKind::MmioHeight(m) => format!("((uintptr_t)MMIO_{}_H)", self.s.t.mmios[m].name.to_uppercase()),
            MethodKind::MmioFill(m) => {
                let info = self.s.t.mmios[m].clone();
                let n = info.name.clone();
                let v = self.val(&args[0]);
                let v = self.hoist(&Ty::Int(info.elem), &v);
                if info.framebuffer {
                    self.emit(format!("for (uintptr_t _i = 0; _i < MMIO_{N}_LEN; _i++) (({et} *)MMIO_{N}_BASE)[_i] = {v}; /* {n}.fill */", N = n.to_uppercase(), et = info.elem.c_name(), v = v, n = n));
                } else {
                    let site = self.site(e.span);
                    self.commit(&site);
                    self.emit(format!("for (uintptr_t _i = 0; _i < MMIO_{N}_LEN; _i++) fascon_mmio_write{b}(MMIO_{N}_BASE + _i * {eb}u, {v}); /* {n}.fill */", N = n.to_uppercase(), b = info.elem.bits(64), eb = info.elem_bytes(), v = v, n = n));
                }
                "(void)0".to_string()
            }
            MethodKind::MmioPut(m) => {
                let info = self.s.t.mmios[m].clone();
                let n = info.name.clone();
                let refs: Vec<&Expr> = args.iter().collect();
                let vs = self.operands(&refs);
                let xt = self.ty(&args[0]);
                let yt = self.ty(&args[1]);
                let x = self.hoist(&xt, &vs[0]);
                let y = self.hoist(&yt, &vs[1]);
                let r = self.new_tmp("ok");
                #[allow(non_snake_case)]
                let (N, w, h) = (n.to_uppercase(), info.dims[1], info.dims[0]);
                let xs = matches!(xt, Ty::Int(i) if i.signed());
                let ys = matches!(yt, Ty::Int(i) if i.signed());
                let xc = if xs { format!("{x} >= 0 && (uint64_t){x} < {w}u", x = x, w = w) } else { format!("(uint64_t){x} < {w}u", x = x, w = w) };
                let yc = if ys { format!("{y} >= 0 && (uint64_t){y} < {h}u", y = y, h = h) } else { format!("(uint64_t){y} < {h}u", y = y, h = h) };
                self.emit(format!("bool {r} = {xc} && {yc}; /* {n}.put: {c} */", r = r, xc = xc, yc = yc, n = n, c = self.c("範囲外は書かずに false（クリップ）", "out of range: no write, returns false (clipped)")));
                if info.framebuffer {
                    self.emit(format!("if ({r}) mmio_{n}_ptr((uintptr_t){y}, (uintptr_t){x})[0] = {v};", r = r, n = n, x = x, y = y, v = vs[2]));
                } else {
                    let vt = self.ty(&args[2]);
                    let v = if self.flt_on() { self.hoist_any(&vt, &vs[2]) } else { vs[2].clone() };
                    let site = self.site(e.span);
                    self.commit(&site);
                    self.emit(format!("if ({r}) fascon_mmio_write{b}(mmio_{n}_addr((uintptr_t){y}, (uintptr_t){x}), {v});", r = r, b = info.elem.bits(64), n = n, x = x, y = y, v = v));
                }
                let _ = N;
                r
            }
            MethodKind::MmioFillRect(m) => {
                let info = self.s.t.mmios[m].clone();
                let n = info.name.clone();
                let refs: Vec<&Expr> = args.iter().collect();
                let vs = self.operands(&refs);
                if info.framebuffer && info.elem.bits(64) == 32 {
                    format!(
                        "fascon_fill_rect32((uint32_t *)MMIO_{N}_BASE, (int32_t)MMIO_{N}_W, (int32_t)MMIO_{N}_H, {}, {}, {}, {}, {})",
                        vs[0],
                        vs[1],
                        vs[2],
                        vs[3],
                        vs[4],
                        N = n.to_uppercase()
                    )
                } else {
                    // 汎用（クリップ付き二重ループ） / generic (clipped double loop)
                    let (w, h) = (info.dims[1], info.dims[0]);
                    let tmp: Vec<String> = vs.iter().take(4).map(|v| self.hoist(&Ty::Int(IntTy::I32), v)).collect();
                    let c = self.hoist(&Ty::Int(info.elem), &vs[4]);
                    if !info.framebuffer {
                        let site = self.site(e.span);
                        self.commit(&site);
                    }
                    self.emit(format!(
                        "for (int64_t _y = ({y} < 0 ? 0 : {y}); _y < (int64_t){y} + {hh} && _y < {h}; _y++) for (int64_t _x = ({x} < 0 ? 0 : {x}); _x < (int64_t){x} + {ww} && _x < {w}; _x++) {wr};",
                        x = tmp[0],
                        y = tmp[1],
                        ww = tmp[2],
                        hh = tmp[3],
                        w = w,
                        h = h,
                        wr = if info.framebuffer {
                            format!("mmio_{}_ptr((uintptr_t)_y, (uintptr_t)_x)[0] = {}", n, c)
                        } else {
                            format!("fascon_mmio_write{}(mmio_{}_addr((uintptr_t)_y, (uintptr_t)_x), {})", info.elem.bits(64), n, c)
                        }
                    ));
                    "(void)0".to_string()
                }
            }
        }
    }

    pub(super) fn lv_or_val(&mut self, e: &Expr) -> String {
        if crate::sema::is_place_expr(e) {
            self.lv(e)
        } else {
            let t = self.ty(e);
            let v = self.val(e);
            self.hoist_force(&t, &v)
        }
    }

    // ───────────── 構造体リテラルと own / struct literals and own ─────────────
}
