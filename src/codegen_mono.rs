//! 型ごとの C の形（単相化）: C の型名・構造体・Option / own の形・解放と複製の関数（glue）・ゼロ初期化・定数の初期化子・構造体と own のリテラル
//! per-type C shapes (monomorphization): C type names, structs, Option / own layouts, drop and clone functions (glue), zero initialization, constant initializers, struct and own literals
//!
//! src/codegen.rs から分けた部分（2026-12、生成 C は 1 バイトも変わらない。docs/ARCHITECTURE.md）
//! split out of src/codegen.rs (December 2026; the generated C does not change by a single byte; docs/ARCHITECTURE.md)
use super::*;

impl<'a, 'p> Cg<'a, 'p> {
    /// Option の表現: ニッチ（ポインタ / Id / Str）か、{is_some, value} 構造体か
    /// Option representation: a niche (pointer / Id / Str) or an {is_some, value} struct
    pub(super) fn opt_niche(t: &Ty) -> bool {
        // 関数ポインタは NULL にならないので NULL = None に使える / a function pointer is never NULL, so NULL can be None
        matches!(t, Ty::Own(_) | Ty::Id(_) | Ty::Dma(_) | Ty::GpuBuf(_) | Ty::Qubit(_) | Ty::QReg(..) | Ty::Str | Ty::Ref(..) | Ty::Fn(..) | Ty::DmaOwn(_))
    }

    /// own T の C の型（中身へのポインタ。配列なら先頭要素へのポインタ） / the C type of own T (a pointer to its contents; for
    /// an array, a pointer to the first element)
    pub(super) fn own_cty(&mut self, x: &Ty) -> String {
        match x {
            Ty::Array(e, _) => format!("{} *", self.elem_cty(e)),
            other => format!("{} *", self.cty(other)),
        }
    }

    /// 配列の先頭要素へのポインタが指す型: ふつうは要素の C の型。要素が配列（入れ子の配列）なら行の typedef
    /// （`uint8_t (*)[4]` を `fsc_arr4_u8 *` と書けるように）
    /// the type a pointer to an array's first element points at: normally the element's C type; for a nested array (the
    /// elements are arrays) the row typedef (so that `uint8_t (*)[4]` can be written `fsc_arr4_u8 *`)
    pub(super) fn elem_cty(&mut self, e: &Ty) -> String {
        if let Ty::Array(..) = e {
            self.row_typedef(e)
        } else {
            self.cty(e)
        }
    }

    /// 入れ子の配列の 1 行の typedef（初めて使われたときに型の節へ出す） / the typedef of one row of a nested array (emitted
    /// into the types section on first use)
    pub(super) fn row_typedef(&mut self, row: &Ty) -> String {
        let mut name = format!("fsc_{}", self.mangle(row));
        while self.s.t.structs.iter().any(|s| format!("fsc_{}", s.name) == name) {
            name.push_str("_row");
        }
        if !self.opt_done.contains(&name) {
            self.opt_done.insert(name.clone());
            self.ensure_value_type(row);
            let decl = self.cdecl(row, &name);
            let disp = self.s.t.display(row);
            let note = self.c("入れ子の配列の 1 行。配列への参照・own・引数は行へのポインタで持つ", "one row of a nested array; references, owns and parameters hold a pointer to a row");
            let _ = writeln!(self.types_out, "/* {} — {} */\ntypedef {};\n", disp, note, decl);
        }
        name
    }

    /// 入れ子の配列（要素が配列）なら、行の型と行の数 / for a nested array (its elements are arrays), the row type and the
    /// number of rows
    pub(super) fn nested_rows(t: &Ty) -> Option<(Ty, u64)> {
        match t {
            Ty::Array(e, n) if matches!(**e, Ty::Array(..)) => Some(((**e).clone(), *n)),
            _ => None,
        }
    }

    /// own の中身の C の型名（sizeof / FASCON_OWN_SPAN 用。配列は `uint8_t [16]`） / the C type name of an own's contents
    /// (for sizeof / FASCON_OWN_SPAN; an array is `uint8_t [16]`)
    pub(super) fn payload_cty(&mut self, x: &Ty) -> String {
        self.ensure_value_type(x);
        let d = self.cdecl(x, "");
        d.trim_end().to_string()
    }

    /// 関数ポインタ型の typedef（初めて使われたときに型の節へ出す） / the typedef of a function pointer type (emitted into
    /// the types section on first use)
    pub(super) fn fn_typedef(&mut self, t: &Ty) -> String {
        if let Some(n) = self.fn_types.get(t) {
            return n.clone();
        }
        let (ps, r) = match t {
            Ty::Fn(ps, r) => (ps.clone(), (**r).clone()),
            _ => return "void *".to_string(),
        };
        let name = format!("fsc_fn{}", self.fn_types.len() + 1);
        self.fn_types.insert(t.clone(), name.clone());
        for p in &ps {
            self.ensure_value_type(p);
        }
        self.ensure_value_type(&r);
        let mut pcs = Vec::new();
        for p in &ps {
            pcs.push(self.cty(p));
        }
        let rc = self.cty(&r);
        let params = if pcs.is_empty() { "void".to_string() } else { pcs.join(", ") };
        let disp = self.s.t.display(t);
        let _ = writeln!(
            self.types_out,
            "/* {} — {} */\ntypedef {} (*{})({});\n",
            disp,
            self.c("関数ポインタ（コールバック）。参照の引数は呼び出しの間だけ生きる（F0520 で検査済み）", "function pointer (callback); reference parameters live for the call only (checked by F0520)"),
            rc,
            name,
            params
        );
        name
    }

    pub(super) fn opt_name(&mut self, inner: &Ty) -> String {
        let name = format!("fsc_Opt_{}", self.mangle(inner));
        if !self.opt_done.contains(&name) {
            self.opt_done.insert(name.clone());
            self.ensure_value_type(inner);
            let decl = self.cdecl(inner, "value");
            let disp = self.s.t.display(&Ty::Option(Box::new(inner.clone())));
            let _ = writeln!(self.types_out, "/* {} */\ntypedef struct {{\n    bool is_some;\n    {};\n}} {};\n", disp, decl, name);
        }
        name
    }

    /// 値として埋め込む型の定義を先に出す / emit definitions of types embedded by value first
    pub(super) fn ensure_value_type(&mut self, t: &Ty) {
        match t {
            Ty::Struct(s) => self.emit_struct(*s),
            Ty::Option(i) => {
                if !Self::opt_niche(i) {
                    self.opt_name(i);
                }
            }
            Ty::Result(a, b) => {
                let (a, b) = ((**a).clone(), (**b).clone());
                self.res_name(&a, &b);
            }
            Ty::Array(e, _) => self.ensure_value_type(e),
            _ => {}
        }
    }

    pub fn cty(&mut self, t: &Ty) -> String {
        match t {
            Ty::Int(i) => i.c_name().to_string(),
            Ty::IntVar(_) | Ty::Var(_) => "int32_t".to_string(),
            Ty::Float(f) => f.c_name().to_string(),
            Ty::FloatVar(_) => "double".to_string(),
            // GpuBuf は Id と同じ表現（0 = なし）、GpuFence は [列番号 32 | 添字 32] の 64 ビット / GpuBuf is an Id (0 = none),
            // GpuFence a 64-bit [sequence 32 | index 32]
            Ty::GpuBuf(a) => self.id_name(*a),
            Ty::GpuFence(_) => "uint64_t".to_string(),
            // Qubit も Id と同じ表現（0 = なし）、QpuFence は [番号 32 | 添字 32] の 64 ビット / a Qubit is an Id too (0 =
            // none), a QpuFence a 64-bit [number 32 | index 32]
            Ty::Qubit(a) | Ty::QReg(a, _) => self.id_name(*a),
            Ty::QpuFence(_) => "uint64_t".to_string(),
            Ty::Bool => "bool".to_string(),
            Ty::Unit | Ty::Never | Ty::Err => "void".to_string(),
            Ty::Str => "FasconStr".to_string(),
            Ty::Slice(_) => "f20_slice_t".to_string(),
            Ty::Struct(s) => self.struct_name(*s),
            Ty::Own(i) => self.own_cty(i),
            Ty::Id(a) | Ty::Dma(a) => self.id_name(*a),
            Ty::Fn(..) => self.fn_typedef(t),
            // ユニバーサル OS 拡張の型 / types of the universal-OS extension
            Ty::Result(a, b) => {
                let (a, b) = ((**a).clone(), (**b).clone());
                self.res_name(&a, &b)
            }
            Ty::Fault => "int64_t".to_string(),
            Ty::User(i) => if matches!(**i, Ty::Str) { "f20_ustr_t".to_string() } else { "uint64_t".to_string() },
            Ty::DmaOwn(i) => self.own_cty(i),
            Ty::MmioBind(_) => "uintptr_t".to_string(),
            Ty::Option(i) => match &**i {
                Ty::Own(x) | Ty::DmaOwn(x) => self.own_cty(x),
                Ty::Id(a) | Ty::Dma(a) | Ty::GpuBuf(a) | Ty::Qubit(a) | Ty::QReg(a, _) => self.id_name(*a),
                Ty::Str => "FasconStr".to_string(),
                Ty::Ref(m, x) => self.cty(&Ty::Ref(*m, x.clone())),
                Ty::Fn(..) => self.fn_typedef(i),
                other => self.opt_name(&other.clone()),
            },
            Ty::Array(e, _) => format!("{} *", self.elem_cty(e)),
            Ty::Ref(m, i) => match &**i {
                Ty::Own(x) | Ty::DmaOwn(x) => {
                    let base = match &**x {
                        Ty::Array(e, _) => self.elem_cty(e),
                        other => self.cty(other),
                    };
                    if base.ends_with('*') {
                        if *m {
                            format!("{}*", base)
                        } else {
                            format!("{} const *", base.trim_end())
                        }
                    } else {
                        format!("{}{} *", if *m { "" } else { "const " }, base)
                    }
                }
                Ty::Array(e, _) => {
                    let ec = self.elem_cty(e);
                    if !*m && ec.ends_with('*') {
                        // ポインタ（own など）の配列への共有参照は「要素のポインタ自体が const」（`T **` から暗黙に変換できる形）
                        // a shared ref to an array of pointers (own, ...) makes the element pointers const (the form `T **`
                        // converts to implicitly)
                        format!("{} const *", ec.trim_end())
                    } else {
                        format!("{}{} *", if *m { "" } else { "const " }, ec)
                    }
                }
                other => {
                    let inner = self.cty(other);
                    if inner.ends_with('*') {
                        // ポインタ型への共有参照は「ポインタ自体が const」 / a shared ref to a pointer makes the pointer const
                        if *m {
                            format!("{}*", inner)
                        } else {
                            format!("{} const *", inner.trim_end())
                        }
                    } else {
                        format!("{}{} *", if *m { "" } else { "const " }, inner)
                    }
                }
            },
        }
    }

    /// 宣言子（配列は `T name[N]`） / declarator (arrays become `T name[N]`)
    pub fn cdecl(&mut self, t: &Ty, name: &str) -> String {
        match t {
            Ty::Array(e, n) => self.cdecl(e, &format!("{}[{}]", name, n)),
            _ => {
                let c = self.cty(t);
                if c.ends_with('*') {
                    format!("{}{}", c, name)
                } else {
                    format!("{} {}", c, name)
                }
            }
        }
    }

    pub(super) fn emit_struct(&mut self, sid: usize) {
        if self.emitted_structs.contains(&sid) || self.emitting.contains(&sid) {
            return;
        }
        self.emitting.insert(sid);
        let info = self.s.t.structs[sid].clone();
        for f in &info.fields {
            self.ensure_value_type(&f.ty);
        }
        let mut body = String::new();
        for f in &info.fields {
            let d = self.cdecl(&f.ty, &f.name);
            let note = match &f.ty {
                Ty::Own(i) => format!("  /* own {} — {} */", self.s.t.display(i), self.c("唯一の所有者（所有リージョンへのポインタ）", "unique owner (pointer to its own region)")),
                Ty::Option(i) if matches!(**i, Ty::Own(_)) => format!("  /* Option<own {}> — {} */", self.s.t.display(i.deref_all()), self.c("NULL = None", "NULL = None")),
                Ty::Id(a) => format!("  /* Id<{}> */", self.s.t.arenas[*a].name),
                Ty::Option(i) if matches!(**i, Ty::Id(_)) => format!("  /* Option<{}> — 0 = None */", self.s.t.display(i)),
                Ty::Array(e, _) if matches!(&**e, Ty::Option(x) if matches!(**x, Ty::Id(_))) => format!("  /* {} — 0 = None */", self.s.t.display(&f.ty)),
                _ => String::new(),
            };
            let _ = writeln!(body, "    {};{}", d, note);
        }
        let name = self.struct_name(sid);
        if info.align > 0 {
            // #[repr(align(N))]: 型の整列を N バイト以上に上げる（下げることはない） / raise the type's alignment to at least N
            let _ = writeln!(
                self.types_out,
                "/* {} {}: #[repr(align({}))] — {} */\nstruct __attribute__((aligned({}))) {} {{\n{}}};\n_Static_assert(_Alignof(struct {}) >= {}u, \"#[repr(align({}))]\");\n",
                self.c("line", "line"),
                self.line_of(info.span),
                info.align,
                self.c(&format!("{} バイト境界（アリーナのスロットも同じ境界になる）", info.align), &format!("{}-byte boundary (arena slots get the same boundary)", info.align)),
                info.align,
                name,
                body,
                name,
                info.align,
                info.align
            );
        } else if let Some(be) = info.wire {
            // ワイヤ構造体: 整列 1・詰め物なし。バイト列の上に重ねるので may_alias。big-endian の 2 バイト以上の整数は
            // 読み書きのたびに fascon_beN で入れ替える
            // a wire struct: alignment 1, no padding; laid over bytes, hence may_alias. Integers of 2 bytes or more in a
            // big-endian struct are swapped with fascon_beN at every read and write
            let _ = writeln!(
                self.types_out,
                "/* {} {}: #[wire({})] — {} */\nstruct __attribute__((packed, may_alias)) {} {{\n{}}};\n_Static_assert(_Alignof(struct {}) == 1, \"#[wire]\");\n",
                self.c("line", "line"),
                self.line_of(info.span),
                if be { "be" } else { "le" },
                self.c("整列 1・詰め物なし・バイト順固定", "alignment 1, no padding, fixed byte order"),
                name,
                body,
                name
            );
        } else {
            let _ = writeln!(self.types_out, "/* {} {} */\nstruct {} {{\n{}}};\n", self.c("line", "line"), self.line_of(info.span), name, body);
        }
        self.emitting.remove(&sid);
        self.emitted_structs.insert(sid);
    }

    // ───────────── 解放・複製の糊 / drop and clone glue ─────────────

    /// 場所 `place`（型 t の左辺値）を解放するコード / code that drops the lvalue `place` of type t
    pub(super) fn drop_code(&mut self, t: &Ty, place: &str) -> String {
        match t {
            Ty::Own(i) => {
                // fascon-gc: 持ち主（変数・フィールド）を NULL にしてから記憶域を返す（#[on_drop] の間は持ち主が根のまま、
                // 解放した先を根が指すことはない）。gc_arena の無いプログラムは今までの形
                // fascon-gc: the owner (variable or field) becomes NULL before the storage is returned (it stays a root while
                // #[on_drop] runs, and no root ever points at freed storage). Programs without gc_arena keep the old form
                let at = self.gc_any() && is_c_lvalue(place);
                if let Ty::Struct(s) = &**i {
                    if at {
                        self.need_own_drop_at.insert(*s);
                        return format!("fsc_own_drop_at_{}(&{});", self.s.t.structs[*s].name, place);
                    }
                    self.need_own_drop.insert(*s);
                    format!("fsc_own_drop_{}({});", self.s.t.structs[*s].name, place)
                } else {
                    // 構造体でない own（`own i32` / `own [u8; 4096]` / `own Option<own Node>`）: 中身を解放してから所有リージョンを返す
                    // a non-struct own: drop its contents, then return its own region
                    let m = self.mangle(i);
                    if at {
                        self.need_own_drop_at_ty.insert(m.clone(), (**i).clone());
                        return format!("fsc_own_drop_at_T_{}(&{});", m, place);
                    }
                    self.need_own_drop_ty.insert(m.clone(), (**i).clone());
                    format!("fsc_own_drop_T_{}({});", m, place)
                }
            }
            // DMA のハンドル: CPU が持っているスロットを表へ返す（貸し出し中のスロットにはハンドルが無い）
            // a DMA handle: return the slot the CPU owns to its table (a lent slot has no handle)
            Ty::Dma(a) | Ty::GpuBuf(a) => format!("if ({} != 0u) {{ (void)arena_{}_free({}); }}", place, self.s.t.arenas[*a].name, place),
            // 消えずに残った量子ビット: 装置の量子ビットを |0> へリセットしてスロットを返す（測定もリセットもされずに有効範囲を
            // 出たとき） / a qubit left over (it left its scope without measure or reset): reset the device qubit to |0> and
            // return the slot
            Ty::Qubit(a) => format!("if ({} != 0u) {{ arena_{}_qreset({}); }}", place, self.s.t.arenas[*a].name, place),
            Ty::QReg(a, n) => format!("if ({} != 0u) {{ arena_{}_qreset_reg({}, {}u); }}", place, self.s.t.arenas[*a].name, place, n),
            // dma own: 独立したページを DMA プールへ返す（中身は POD なので子の解放は無い） / return the dedicated pages to the
            // DMA pool (the contents are POD: no children to drop)
            Ty::DmaOwn(_) => format!("fascon_dma_free({});", place),
            Ty::Result(i, _) if self.s.t.needs_drop(i) => {
                let inner = self.drop_code(&i.clone(), &format!("{}.value", place));
                format!("if ({}.is_some) {{ {} }}", place, inner)
            }
            Ty::Struct(s) if self.s.t.structs[*s].needs_drop => {
                self.need_drop.insert(*s);
                format!("fsc_drop_{}(&{});", self.s.t.structs[*s].name, place)
            }
            Ty::Option(i) if self.s.t.needs_drop(i) => {
                if Self::opt_niche(i) {
                    self.drop_code(i, place)
                } else {
                    let inner = self.drop_code(&i.clone(), &format!("{}.value", place));
                    format!("if ({}.is_some) {{ {} }}", place, inner)
                }
            }
            Ty::Array(e, n) if self.s.t.needs_drop(e) => {
                let inner = self.drop_code(&e.clone(), &format!("{}[_i]", place));
                format!("for (size_t _i = 0; _i < {}u; _i++) {{ {} }}", n, inner)
            }
            _ => String::new(),
        }
    }

    pub(super) fn clone_expr(&mut self, t: &Ty, v: &str) -> String {
        match t {
            Ty::Own(i) => {
                if let Ty::Struct(s) = &**i {
                    self.need_own_clone.insert(*s);
                    format!("fsc_own_clone_{}({})", self.s.t.structs[*s].name, v)
                } else {
                    // 構造体でない own の深い複製（新しい所有リージョン） / a deep copy of a non-struct own (a new own region)
                    let m = self.mangle(i);
                    self.need_own_clone_ty.insert(m.clone(), (**i).clone());
                    format!("fsc_own_clone_T_{}({})", m, v)
                }
            }
            Ty::Struct(s) if self.s.t.structs[*s].needs_drop => {
                self.need_clone.insert(*s);
                format!("fsc_clone_{}(&{})", self.s.t.structs[*s].name, v)
            }
            _ => v.to_string(),
        }
    }

    pub(super) fn gen_glue(&mut self) {
        // 依存を閉じるまで繰り返す / iterate until all dependencies are generated
        let mut done_drop = HashSet::new();
        let mut done_own_drop = HashSet::new();
        let mut done_clone = HashSet::new();
        let mut done_own_clone = HashSet::new();
        let mut done_zfill = HashSet::new();
        let mut done_own_drop_ty: HashSet<String> = HashSet::new();
        let mut done_own_drop_at: HashSet<usize> = HashSet::new();
        let mut done_own_drop_at_ty: HashSet<String> = HashSet::new();
        let mut done_own_clone_ty: HashSet<String> = HashSet::new();
        loop {
            let mut progressed = false;
            for s in self.need_drop.clone() {
                if done_drop.insert(s) {
                    self.gen_drop(s);
                    progressed = true;
                }
            }
            for s in self.need_own_drop.clone() {
                if done_own_drop.insert(s) {
                    let n = self.s.t.structs[s].name.clone();
                    let sn = self.struct_name(s);
                    let nd = self.s.t.structs[s].needs_drop;
                    if nd {
                        self.need_drop.insert(s);
                    }
                    let _ = writeln!(self.glue_protos, "static inline void fsc_own_drop_{}({} *x);", n, sn);
                    let _ = writeln!(
                        self.glue_out,
                        "/* own {n}: {c} */\nstatic inline void fsc_own_drop_{n}({sn} *x) {{\n    if (x != NULL) {{\n{inner}        fascon_own_free(x);\n    }}\n}}\n",
                        n = n,
                        sn = sn,
                        c = self.c("子を解放してから自分の所有リージョンを返す（詰めた子は親と一緒に消える）", "drop the children, then return its own region (packed children go with the parent)"),
                        inner = if nd { format!("        fsc_drop_{}(x);\n", n) } else { String::new() }
                    );
                    progressed = true;
                }
            }
            for s in self.need_clone.clone() {
                if done_clone.insert(s) {
                    self.gen_clone(s);
                    progressed = true;
                }
            }
            for s in self.need_zfill.clone() {
                if done_zfill.insert(s) {
                    self.gen_zfill(s);
                    progressed = true;
                }
            }
            for (m, it) in self.need_own_drop_ty.clone() {
                if done_own_drop_ty.insert(m.clone()) {
                    self.gen_own_drop_ty(&m, &it);
                    progressed = true;
                }
            }
            for s in self.need_own_drop_at.clone() {
                if done_own_drop_at.insert(s) {
                    self.gen_own_drop_at(s);
                    progressed = true;
                }
            }
            for (m, it) in self.need_own_drop_at_ty.clone() {
                if done_own_drop_at_ty.insert(m.clone()) {
                    self.gen_own_drop_at_ty(&m, &it);
                    progressed = true;
                }
            }
            for (m, it) in self.need_own_clone_ty.clone() {
                if done_own_clone_ty.insert(m.clone()) {
                    self.gen_own_clone_ty(&m, &it);
                    progressed = true;
                }
            }
            for s in self.need_own_clone.clone() {
                if done_own_clone.insert(s) {
                    let n = self.s.t.structs[s].name.clone();
                    let sn = self.struct_name(s);
                    let nd = self.s.t.structs[s].needs_drop;
                    if nd {
                        self.need_clone.insert(s);
                    }
                    let _ = writeln!(self.glue_protos, "static {sn} *fsc_own_clone_{n}(const {sn} *x);", sn = sn, n = n);
                    let _ = writeln!(
                        self.glue_out,
                        "static {sn} *fsc_own_clone_{n}(const {sn} *x) {{\n    if (x == NULL) return NULL;\n    {sn} *y = ({sn} *)fascon_own_alloc(FASCON_OWN_SPAN({sn}), \"clone\");\n    *y = {v};\n    return y;\n}}\n",
                        sn = sn,
                        n = n,
                        v = if nd { format!("fsc_clone_{}(x)", n) } else { "*x".to_string() }
                    );
                    progressed = true;
                }
            }
            if !progressed {
                break;
            }
        }
    }

    pub(super) fn gen_drop(&mut self, sid: usize) {
        let info = self.s.t.structs[sid].clone();
        let n = info.name.clone();
        let sn = self.struct_name(sid);
        let _ = writeln!(self.glue_protos, "static void fsc_drop_{}({} *p);", n, sn);
        // 自己再帰の Option<own Self> は再帰せずループで解放する（長いリストでもスタックを使わない）
        // a self-recursive Option<own Self> field is freed with a loop (no stack growth even for long lists)
        let rec_field = info.fields.iter().position(|f| matches!(&f.ty, Ty::Option(i) if matches!(&**i, Ty::Own(x) if **x == Ty::Struct(sid))));
        let mut body = String::new();
        let mut shallow = String::new();
        for (i, f) in info.fields.iter().enumerate() {
            if Some(i) == rec_field {
                continue;
            }
            let c = self.drop_code(&f.ty.clone(), &format!("p->{}", f.name));
            if !c.is_empty() {
                let _ = writeln!(shallow, "    {}", c);
            }
        }
        match rec_field {
            Some(ri) if self.gc_any() => {
                // fascon-gc: 残りの鎖は p から届いたまま 1 つずつ外す（解放中の #[on_drop] が回収しても、まだ解放していない
                // 要素は根から届き、解放した要素へ届く道は無い） / fascon-gc: the rest of the chain stays reachable from p
                // and nodes are unlinked one at a time (if an #[on_drop] collects meanwhile, nodes not yet freed are still
                // reached from the roots and nothing reaches a freed node)
                let rf = info.fields[ri].name.clone();
                body.push_str(&shallow);
                let inner: String = shallow.lines().filter(|l| !l.trim().is_empty()).map(|l| format!("        {}\n", l.trim().replace("p->", "n->"))).collect();
                let _ = writeln!(
                    body,
                    "    /* {c} */\n    while (p->{rf} != NULL) {{\n        {sn} *n = p->{rf};\n{inner}        p->{rf} = n->{rf};\n        n->{rf} = NULL;\n        fascon_own_free(n);\n    }}",
                    c = self.c("再帰的なリストは反復で解放（fascon-gc: 残りの鎖は p から届いたまま外す）", "a recursive list is freed iteratively (fascon-gc: the rest of the chain stays reachable from p while nodes are unlinked)"),
                    sn = sn,
                    rf = rf,
                    inner = inner
                );
            }
            Some(ri) => {
                let rf = info.fields[ri].name.clone();
                body.push_str(&shallow);
                let inner: String = shallow.lines().filter(|l| !l.trim().is_empty()).map(|l| format!("        {}\n", l.trim().replace("p->", "n->"))).collect();
                let _ = writeln!(
                    body,
                    "    /* {c} */\n    {sn} *next = p->{rf};\n    p->{rf} = NULL;\n    while (next != NULL) {{\n        {sn} *n = next;\n        next = n->{rf};\n{inner}        fascon_own_free(n);\n    }}",
                    c = self.c("再帰的なリストは再帰せず反復で解放（長いリストでもスタックを消費しない）", "a recursive list is freed iteratively (no stack growth for long lists)"),
                    sn = sn,
                    rf = rf,
                    inner = inner
                );
            }
            None => body.push_str(&shallow),
        }
        // #[on_drop(f)]: 最初に f を呼ぶ → 子の解放 → #[secret] の揮発性 0 埋め + バリア → （呼び出し元が）記憶域を返す
        // #[on_drop(f)]: call f first → drop the children → #[secret] volatile zeroing + barrier → (the caller) frees the storage
        if let Some(f) = info.on_drop.clone() {
            let cn = self.s.t.fn_by_name.get(&f).and_then(|fi| self.fn_c_names.get(fi).cloned()).unwrap_or_else(|| format!("fsc_{}", f));
            body = format!("    {}(p); /* {} */\n{}", cn, self.c("#[on_drop]: 1. 後始末（0 埋め・解放より前）", "#[on_drop]: 1. clean-up (before zeroing and freeing)"), body);
        }
        if info.secret {
            let _ = writeln!(body, "    fascon_secure_zero(p, sizeof *p); /* {} */", self.c("#[secret]: 2. 揮発性の 0 埋め + メモリバリア（最適化で消えない）。3. 記憶域の解放は呼び出し元", "#[secret]: 2. volatile zeroing + a memory barrier (never optimized away); 3. the storage is freed by the caller"));
        }
        let _ = writeln!(self.glue_out, "static void fsc_drop_{}({} *p) {{\n{}}}\n", n, sn, body);
    }

    pub(super) fn gen_clone(&mut self, sid: usize) {
        let info = self.s.t.structs[sid].clone();
        let n = info.name.clone();
        let sn = self.struct_name(sid);
        let _ = writeln!(self.glue_protos, "static {} fsc_clone_{}(const {} *p);", sn, n, sn);
        let mut body = format!("    {} r = *p;\n", sn);
        for f in &info.fields {
            if !self.s.t.needs_drop(&f.ty) {
                continue;
            }
            match &f.ty {
                Ty::Own(_) | Ty::Struct(_) => {
                    let c = self.clone_expr(&f.ty.clone(), &format!("p->{}", f.name));
                    let _ = writeln!(body, "    r.{} = {};", f.name, c);
                }
                Ty::Option(i) => {
                    if Self::opt_niche(i) {
                        let c = self.clone_expr(&(**i).clone(), &format!("p->{}", f.name));
                        let _ = writeln!(body, "    r.{} = {};", f.name, c);
                    } else {
                        let c = self.clone_expr(&(**i).clone(), &format!("p->{}.value", f.name));
                        let _ = writeln!(body, "    if (p->{f}.is_some) r.{f}.value = {c};", f = f.name, c = c);
                    }
                }
                Ty::Array(e, len) => {
                    let et = (**e).clone();
                    let c = match &et {
                        Ty::Option(i) if Self::opt_niche(i) => self.clone_expr(&(**i).clone(), &format!("p->{}[_i]", f.name)),
                        other => self.clone_expr(other, &format!("p->{}[_i]", f.name)),
                    };
                    let _ = writeln!(body, "    for (size_t _i = 0; _i < {}u; _i++) r.{}[_i] = {};", len, f.name, c);
                }
                _ => {}
            }
        }
        body.push_str("    return r;\n");
        let _ = writeln!(self.glue_out, "static {} fsc_clone_{}(const {} *p) {{\n{}}}\n", sn, n, sn, body);
    }

    /// 構造体でない own の解放関数 fsc_own_drop_T_<型>: 中身（own を含むなら）を解放してから所有リージョンを返す
    /// the drop function of a non-struct own, fsc_own_drop_T_<type>: drop the contents (when they hold own), then return
    /// the own region
    pub(super) fn gen_own_drop_ty(&mut self, m: &str, it: &Ty) {
        let pc = self.own_cty(it);
        let place = if matches!(it, Ty::Array(..)) { "x".to_string() } else { "(*x)".to_string() };
        let inner = if self.s.t.needs_drop(it) { self.drop_code(it, &place) } else { String::new() };
        let disp = self.s.t.display(it);
        let _ = writeln!(self.glue_protos, "static inline void fsc_own_drop_T_{}({}x);", m, pc);
        let _ = writeln!(
            self.glue_out,
            "/* own {d}: {c} */\nstatic inline void fsc_own_drop_T_{m}({pc}x) {{\n    if (x != NULL) {{\n{inner}        fascon_own_free(x);\n    }}\n}}\n",
            d = disp,
            c = self.c("中身を解放してから所有リージョンを返す（親に詰めた子・フレームの中身なら返す処理は何もしない）", "drop the contents, then return the own region (nothing to return for a child packed into its parent or a frame block)"),
            m = m,
            pc = pc,
            inner = if inner.is_empty() { String::new() } else { format!("        {}\n", inner) }
        );
    }

    /// fascon-gc: fsc_own_drop_at_<構造体>(&持ち主): 子を解放（#[on_drop] はこの間も持ち主から届く）→ 持ち主を NULL →
    /// 記憶域を返す。解放した記憶域を指す根は一瞬も無い
    /// fascon-gc: fsc_own_drop_at_<struct>(&owner): drop the children (#[on_drop] still reaches it through the owner) →
    /// owner = NULL → return the storage. No root ever points at freed storage, not even for an instant
    pub(super) fn gen_own_drop_at(&mut self, s: usize) {
        let n = self.s.t.structs[s].name.clone();
        let sn = self.struct_name(s);
        let nd = self.s.t.structs[s].needs_drop;
        if nd {
            self.need_drop.insert(s);
        }
        let _ = writeln!(self.glue_protos, "static inline void fsc_own_drop_at_{}({} **pp);", n, sn);
        let _ = writeln!(
            self.glue_out,
            "/* own {n}: {c} */\nstatic inline void fsc_own_drop_at_{n}({sn} **pp) {{\n    {sn} *x = *pp;\n    if (x != NULL) {{\n{inner}        *pp = NULL;\n        fascon_own_free(x);\n    }}\n}}\n",
            n = n,
            sn = sn,
            c = self.c("fascon-gc: 子を解放し、持ち主を NULL にしてから所有リージョンを返す", "fascon-gc: drop the children, clear the owner to NULL, then return the own region"),
            inner = if nd { format!("        fsc_drop_{}(x);\n", n) } else { String::new() }
        );
    }

    /// fascon-gc: 構造体でない own の fsc_own_drop_at_T_<型>(&持ち主) / fascon-gc: fsc_own_drop_at_T_<type>(&owner) of a
    /// non-struct own
    pub(super) fn gen_own_drop_at_ty(&mut self, m: &str, it: &Ty) {
        let pc = self.own_cty(it);
        let place = if matches!(it, Ty::Array(..)) { "x".to_string() } else { "(*x)".to_string() };
        let inner = if self.s.t.needs_drop(it) { self.drop_code(it, &place) } else { String::new() };
        let disp = self.s.t.display(it);
        let _ = writeln!(self.glue_protos, "static inline void fsc_own_drop_at_T_{}({}*pp);", m, pc);
        let _ = writeln!(
            self.glue_out,
            "/* own {d}: {c} */\nstatic inline void fsc_own_drop_at_T_{m}({pc}*pp) {{\n    {pc}x = *pp;\n    if (x != NULL) {{\n{inner}        *pp = NULL;\n        fascon_own_free(x);\n    }}\n}}\n",
            d = disp,
            c = self.c("fascon-gc: 中身を解放し、持ち主を NULL にしてから所有リージョンを返す", "fascon-gc: drop the contents, clear the owner to NULL, then return the own region"),
            m = m,
            pc = pc,
            inner = if inner.is_empty() { String::new() } else { format!("        {}\n", inner) }
        );
    }

    /// 構造体でない own の深い複製 fsc_own_clone_T_<型> / the deep copy of a non-struct own, fsc_own_clone_T_<type>
    pub(super) fn gen_own_clone_ty(&mut self, m: &str, it: &Ty) {
        let pc = self.own_cty(it);
        let pay = self.payload_cty(it);
        let mut body = String::new();
        match it {
            Ty::Array(e, n) => {
                let _ = writeln!(body, "    __builtin_memcpy(y, x, sizeof({}));", pay);
                if self.s.t.needs_drop(e) {
                    let mut inner = String::new();
                    self.clone_into(&(**e).clone(), "y[_i]", "x[_i]", &mut inner, 2);
                    let _ = writeln!(body, "    for (size_t _i = 0; _i < {}u; _i++) {{\n{}    }}", n, inner);
                }
            }
            other => {
                let other = other.clone();
                self.clone_into(&other, "(*y)", "(*x)", &mut body, 1);
            }
        }
        let cpc = if pc.trim_end().ends_with("* *") || pc.contains("* *") { pc.clone() } else { format!("const {}", pc) };
        let _ = writeln!(self.glue_protos, "static {}fsc_own_clone_T_{}({}x);", pc, m, cpc);
        let _ = writeln!(
            self.glue_out,
            "static {pc}fsc_own_clone_T_{m}({cpc}x) {{\n    if (x == NULL) return NULL;\n    {pc}y = ({pc})fascon_own_alloc(FASCON_OWN_SPAN({pay}), \"clone\");\n{body}    return y;\n}}\n",
            pc = pc,
            cpc = cpc,
            m = m,
            pay = pay,
            body = body
        );
    }

    /// 値の深い複製を文として書く（dst = src の複製） / write a deep copy of a value as statements (dst = copy of src)
    pub(super) fn clone_into(&mut self, t: &Ty, dst: &str, src: &str, body: &mut String, ind: usize) {
        let pad = "    ".repeat(ind);
        if !self.s.t.needs_drop(t) {
            if let Ty::Array(..) = t {
                let _ = writeln!(body, "{}__builtin_memcpy({}, {}, sizeof({}));", pad, if dst.starts_with("(*") { dst.to_string() } else { format!("&{}", dst) }, src, dst);
            } else {
                let _ = writeln!(body, "{}{} = {};", pad, dst, src);
            }
            return;
        }
        match t {
            Ty::Own(_) | Ty::Struct(_) => {
                let c = self.clone_expr(t, src);
                let _ = writeln!(body, "{}{} = {};", pad, dst, c);
            }
            Ty::Option(i) => {
                if Self::opt_niche(i) {
                    let c = self.clone_expr(i, src);
                    let _ = writeln!(body, "{}{} = {};", pad, dst, c);
                } else {
                    let _ = writeln!(body, "{}{} = {};", pad, dst, src);
                    let mut inner = String::new();
                    self.clone_into(&(**i).clone(), &format!("{}.value", dst), &format!("{}.value", src), &mut inner, ind + 1);
                    let _ = writeln!(body, "{}if ({}.is_some) {{\n{}{}}}", pad, src, inner, pad);
                }
            }
            Ty::Array(e, n) => {
                let iv = format!("_i{}", ind);
                let mut inner = String::new();
                self.clone_into(&(**e).clone(), &format!("{}[{}]", dst, iv), &format!("{}[{}]", src, iv), &mut inner, ind + 1);
                let _ = writeln!(body, "{}for (size_t {iv} = 0; {iv} < {n}u; {iv}++) {{\n{inner}{pad}}}", pad, iv = iv, n = n, inner = inner, pad = pad);
            }
            _ => {
                let _ = writeln!(body, "{}{} = {};", pad, dst, src);
            }
        }
    }

    /// `own_alloc(T)` の子の数（中身の型ごと・初めて出た順）。own の子（Option でないフィールド。配列・値として埋め込んだ
    /// 構造体・構造体でない own の中も）を 0 で作る / the children `own_alloc(T)` creates (per contents type, in first-seen
    /// order): own fields that are not Option, including those inside arrays, inline structs and non-struct owns, are
    /// created zero-filled
    pub(super) fn zero_children(&self, sid: usize, mult: u64, out: &mut Vec<(Ty, u64)>, depth: u32) {
        if depth > 64 {
            return;
        }
        for f in &self.s.t.structs[sid].fields {
            self.zero_children_ty(&f.ty, mult, out, depth + 1);
        }
    }

    pub(super) fn zero_children_ty(&self, t: &Ty, mult: u64, out: &mut Vec<(Ty, u64)>, depth: u32) {
        if depth > 64 {
            return;
        }
        match t {
            Ty::Own(i) => {
                match out.iter_mut().find(|(s, _)| s == &**i) {
                    Some(x) => x.1 = x.1.saturating_add(mult),
                    None => out.push(((**i).clone(), mult)),
                }
                match &**i {
                    Ty::Struct(c) => self.zero_children(*c, mult, out, depth + 1),
                    other => self.zero_children_ty(other, mult, out, depth + 1),
                }
            }
            Ty::Array(e, n) => self.zero_children_ty(e, mult.saturating_mul(*n), out, depth + 1),
            Ty::Struct(c) => self.zero_children(*c, mult, out, depth + 1),
            _ => {}
        }
    }

    /// 0 埋めの子作り関数 fsc_zfill_T(p, cur): p の own の子を cur から順に詰め、次の空きを返す（ブロックは呼ぶ前に 0 埋め）
    /// the zero-fill builder fsc_zfill_T(p, cur): packs p's own children from cur onward and returns the next free byte (the
    /// block is zero-filled before the call)
    pub(super) fn gen_zfill(&mut self, sid: usize) {
        let n = self.s.t.structs[sid].name.clone();
        let sn = self.struct_name(sid);
        let _ = writeln!(self.glue_protos, "static char *fsc_zfill_{}({} *p, char *cur);", n, sn);
        let mut body = String::new();
        let fields = self.s.t.structs[sid].fields.clone();
        let mut k = 0usize;
        for f in &fields {
            let place = format!("p->{}", sanitize_field(&f.name));
            self.zfill_ty(&f.ty, &place, &mut body, 1, &mut k);
        }
        let _ = writeln!(
            self.glue_out,
            "/* own_alloc({n}): {c} */\nstatic char *fsc_zfill_{n}({sn} *p, char *cur) {{\n{body}    return cur;\n}}\n",
            n = n,
            sn = sn,
            c = self.c("0 で埋めたブロックに own の子を順に詰める（子の見出しは EMBEDDED = 親と一緒に解放）", "pack the own children into the zero-filled block in order (child headers are EMBEDDED = freed with the parent)"),
            body = body
        );
    }

    pub(super) fn zfill_ty(&mut self, t: &Ty, place: &str, body: &mut String, ind: usize, k: &mut usize) {
        let pad = "    ".repeat(ind);
        match t {
            Ty::Own(i) | Ty::DmaOwn(i) => match &**i {
                Ty::Struct(c) => {
                    let csn = self.struct_name(*c);
                    let cn = self.s.t.structs[*c].name.clone();
                    let v = format!("c{}", *k);
                    *k += 1;
                    let _ = writeln!(body, "{pad}{{\n{pad}    {csn} *{v} = ({csn} *)fascon_own_embed(cur, 0u);\n{pad}    cur += FASCON_OWN_CHILD_SPAN({csn});", pad = pad, csn = csn, v = v);
                    let mut grand = Vec::new();
                    self.zero_children(*c, 1, &mut grand, 0);
                    if !grand.is_empty() {
                        self.need_zfill.insert(*c);
                        let _ = writeln!(body, "{pad}    cur = fsc_zfill_{cn}({v}, cur);", pad = pad, cn = cn, v = v);
                    }
                    let _ = writeln!(body, "{pad}    {place} = {v};\n{pad}}}", pad = pad, place = place, v = v);
                }
                // 構造体でない own の子（`own i32` / `own [own Leaf; 3]`）: 0 の中身を詰め、中の own の子も作る
                // a non-struct own child (`own i32` / `own [own Leaf; 3]`): pack zeroed contents and create the own children
                // inside them
                other => {
                    let other = other.clone();
                    let pc = self.own_cty(&other);
                    let pay = self.payload_cty(&other);
                    let v = format!("c{}", *k);
                    *k += 1;
                    let _ = writeln!(body, "{pad}{{\n{pad}    {pc}{v} = ({pc})fascon_own_embed(cur, 0u);\n{pad}    cur += FASCON_OWN_CHILD_SPAN({pay});", pad = pad, pc = pc, v = v, pay = pay);
                    let inner_place = if matches!(other, Ty::Array(..)) { v.clone() } else { format!("(*{})", v) };
                    self.zfill_ty(&other, &inner_place, body, ind + 1, k);
                    let _ = writeln!(body, "{pad}    {place} = {v};\n{pad}}}", pad = pad, place = place, v = v);
                }
            },
            Ty::Array(e, len) => {
                let mut probe = Vec::new();
                self.zero_children_ty(e, 1, &mut probe, 0);
                if probe.is_empty() {
                    return;
                }
                let iv = format!("i{}", *k);
                *k += 1;
                let _ = writeln!(body, "{pad}for (size_t {iv} = 0; {iv} < {len}u; {iv}++) {{", pad = pad, iv = iv, len = len);
                self.zfill_ty(e, &format!("{}[{}]", place, iv), body, ind + 1, k);
                let _ = writeln!(body, "{pad}}}", pad = pad);
            }
            Ty::Struct(c) => {
                let mut probe = Vec::new();
                self.zero_children(*c, 1, &mut probe, 0);
                if probe.is_empty() {
                    return;
                }
                self.need_zfill.insert(*c);
                let _ = writeln!(body, "{pad}cur = fsc_zfill_{cn}(&{place}, cur);", pad = pad, cn = self.s.t.structs[*c].name, place = place);
            }
            _ => {}
        }
    }

    /// own の子の中身の型の名前（コメント用） / the name of an own child's contents type (for comments)
    pub(super) fn kid_name(&self, t: &Ty) -> String {
        match t {
            Ty::Struct(c) => self.s.t.structs[*c].name.clone(),
            other => self.s.t.display(other),
        }
    }

    /// `own_alloc(T)`: 0 で埋めた T を新しい所有リージョンに作る（ジェネリクスを使わない動的確保）。own の子（Option で
    /// ないフィールド）も同じブロックに 0 で詰めるので、確保 1 回・解放 1 回。スコープの終わりで自動的に解放される
    /// `own_alloc(T)`: a zero-filled T in a new own region (dynamic allocation without generics). Its own children (non-Option
    /// fields) are zero-filled into the same block, so it is one allocation and one free; it is released automatically at
    /// the end of its owner's scope
    pub(super) fn own_alloc_expr(&mut self, e: &Expr) -> String {
        if let Some(t) = self.s.own_alloc_tys.get(&e.id).cloned() {
            return self.own_alloc_value(e, &t);
        }
        let frame = std::mem::replace(&mut self.own_frame, false);
        let alloc_fn = if frame { "fascon_frame_alloc" } else { "fascon_own_alloc" };
        let sid = match self.s.own_allocs.get(&e.id) {
            Some(&s) => s,
            None => return "NULL".to_string(),
        };
        let sn = self.struct_name(sid);
        let name = self.s.t.structs[sid].name.clone();
        let line = self.line_of(e.span);
        let site = self.site(e.span);
        let mut kids = Vec::new();
        self.zero_children(sid, 1, &mut kids, 0);
        self.report.own_alloc_sites.push((line, name.clone()));
        if kids.is_empty() {
            let o = self.new_tmp("o");
            self.emit(format!(
                "{sn} *{o} = ({sn} *){af}(FASCON_OWN_SPAN({sn}), {site}); /* {l} {line}: own_alloc({name}) — {c} */",
                sn = sn,
                o = o,
                af = alloc_fn,
                site = site,
                l = self.c("line", "line"),
                line = line,
                name = name,
                c = self.c("0 で埋めた新しい所有リージョン", "a new zero-filled own region")
            ));
            self.emit(format!("__builtin_memset({o}, 0, sizeof({sn}));", o = o, sn = sn));
            self.report.own_sites.push((line, name, 0));
            return o;
        }
        let mut terms = vec![format!("FASCON_OWN_SPAN({})", sn)];
        let mut nkids = 0u64;
        let mut names = Vec::new();
        for (c, m) in &kids {
            let csn = self.payload_cty(c);
            terms.push(if *m == 1 { format!("FASCON_OWN_CHILD_SPAN({})", csn) } else { format!("{}u * FASCON_OWN_CHILD_SPAN({})", m, csn) });
            nkids += m;
            for _ in 0..(*m).min(8) {
                names.push(self.kid_name(c));
            }
        }
        let total = self.new_tmp("sz");
        let blk = self.new_tmp("blk");
        self.emit(format!("const size_t {} = {};", total, terms.join(" + ")));
        self.emit(format!(
            "char *{blk} = (char *){af}({total}, {site}); /* {l} {line}: own_alloc({name}) — {c} */",
            blk = blk,
            af = alloc_fn,
            total = total,
            site = site,
            l = self.c("line", "line"),
            line = line,
            name = name,
            c = self.c(&format!("{} と own の子 {} 個を 0 で埋めて 1 つの所有リージョンに詰める", name, nkids), &format!("{} and its {} own children, zero-filled and packed into one own region", name, nkids))
        ));
        self.emit(format!("__builtin_memset({blk}, 0, {total});", blk = blk, total = total));
        self.need_zfill.insert(sid);
        self.emit(format!("(void)fsc_zfill_{n}(({sn} *){blk}, {blk} + FASCON_OWN_SPAN({sn}));", n = name, sn = sn, blk = blk));
        self.report.own_sites.push((line, name, nkids as usize));
        format!("(({} *){})", sn, blk)
    }

    /// 構造体でない `own_alloc(T)`（`own_alloc(i32)` / `own_alloc([u8; 4096])`）: 0 の中身を新しい所有リージョンに作り、
    /// 中の own の子も同じブロックに詰める / a non-struct `own_alloc(T)`: zeroed contents in a new own region, with the own
    /// children inside packed into the same block
    pub(super) fn own_alloc_value(&mut self, e: &Expr, t: &Ty) -> String {
        let frame = std::mem::replace(&mut self.own_frame, false);
        let alloc_fn = if frame { "fascon_frame_alloc" } else { "fascon_own_alloc" };
        let pc = self.own_cty(t);
        let pay = self.payload_cty(t);
        let disp = self.s.t.display(t);
        let line = self.line_of(e.span);
        let site = self.site(e.span);
        let mut kids = Vec::new();
        self.zero_children_ty(t, 1, &mut kids, 0);
        self.report.own_alloc_sites.push((line, disp.clone()));
        let mut terms = vec![format!("FASCON_OWN_SPAN({})", pay)];
        for (c, m) in &kids {
            let csn = self.payload_cty(c);
            terms.push(if *m == 1 { format!("FASCON_OWN_CHILD_SPAN({})", csn) } else { format!("{}u * FASCON_OWN_CHILD_SPAN({})", m, csn) });
        }
        let total = self.new_tmp("sz");
        let o = self.new_tmp("o");
        self.emit(format!("const size_t {} = {};", total, terms.join(" + ")));
        self.emit(format!(
            "{pc}{o} = ({pc}){af}({total}, {site}); /* {l} {line}: own_alloc({d}) — {c} */",
            pc = pc,
            o = o,
            af = alloc_fn,
            total = total,
            site = site,
            l = self.c("line", "line"),
            line = line,
            d = disp,
            c = self.c("0 で埋めた新しい所有リージョン", "a new zero-filled own region")
        ));
        self.emit(format!("__builtin_memset({}, 0, {});", o, total));
        if !kids.is_empty() {
            let mut body = String::new();
            let mut k = 0usize;
            let place = if matches!(t, Ty::Array(..)) { o.clone() } else { format!("(*{})", o) };
            body.push_str(&format!("char *cur = (char *){} + FASCON_OWN_SPAN({});\n", o, pay));
            self.zfill_ty(t, &place, &mut body, 0, &mut k);
            self.emit("{");
            self.ind += 1;
            for l in body.lines() {
                self.emit(l);
            }
            self.emit("(void)cur;");
            self.ind -= 1;
            self.emit("}");
        }
        self.report.own_sites.push((line, disp, kids.iter().map(|x| x.1 as usize).sum()));
        o
    }

    // ───────────── 全体 / whole program ─────────────

    // ───────────── アリーナ / arenas ─────────────
    /// 世代の配列の型（generic-os はいつも 32 ビット） / the generation array type (always 32 bits on generic-os)
    pub(super) fn gen_ty(&self, k: u32) -> &'static str {
        if self.o.profile.id64() {
            "f20_gen32_t"
        } else {
            gen_type(k)
        }
    }

    pub(super) fn const_init(&mut self, e: &Expr, t: &Ty) -> String {
        match (&e.kind, t) {
            (ExprKind::Str(s), _) => format!("{{ {}, {}u }}", c_escape(s), s.len()),
            (ExprKind::StructLit { fields, .. }, Ty::Struct(sid)) => {
                let info = self.s.t.structs[*sid].clone();
                let mut parts = Vec::new();
                for f in &info.fields {
                    if let Some((_, _, v)) = fields.iter().find(|(n, _, _)| *n == f.name) {
                        parts.push(format!(".{} = {}", f.name, self.const_init(v, &f.ty)));
                    }
                }
                format!("{{ {} }}", parts.join(", "))
            }
            (ExprKind::ArrayLit(v), Ty::Array(et, _)) => {
                let et = (**et).clone();
                let parts: Vec<String> = v.iter().map(|x| self.const_init(x, &et)).collect();
                // 長い表は 1 行 16 個ずつ折り返す / wrap long tables at 16 entries per line
                if parts.len() > 16 {
                    let rows: Vec<String> = parts.chunks(16).map(|c| format!("    {}", c.join(", "))).collect();
                    format!("{{\n{}\n}}", rows.join(",\n"))
                } else {
                    format!("{{ {} }}", parts.join(", "))
                }
            }
            (ExprKind::ArrayRepeat(v, _), Ty::Array(et, n)) => {
                if self.is_zero_like(v) {
                    "{ 0 }".to_string()
                } else {
                    let one = self.const_init(v, &(**et).clone());
                    format!("{{ {} }}", vec![one; *n as usize].join(", "))
                }
            }
            (ExprKind::Path(p), Ty::Option(i)) if p == "None" => {
                if Self::opt_niche(i) {
                    match &**i {
                        Ty::Str => "{ NULL, 0u }".to_string(),
                        Ty::Id(_) | Ty::GpuBuf(_) | Ty::Qubit(_) | Ty::QReg(..) => "0u".to_string(),
                        _ => "NULL".to_string(),
                    }
                } else {
                    "{ .is_some = false }".to_string()
                }
            }
            (ExprKind::Call { callee, args, .. }, Ty::Option(i)) if callee == "Some" && args.len() == 1 => {
                let inner = self.const_init(&args[0], &(**i).clone());
                if Self::opt_niche(i) {
                    inner
                } else {
                    format!("{{ .is_some = true, .value = {} }}", inner)
                }
            }
            (ExprKind::Bool(b), _) => if *b { "true".to_string() } else { "false".to_string() },
            // 関数ポインタの表（`static OPS: [fn(i32) -> i32; 2] = [inc, dbl];`）: C の関数の番地 / tables of function
            // pointers: the C functions' addresses
            (ExprKind::Path(_), Ty::Fn(..)) => match self.s.res.get(&e.id) {
                Some(Res::Fn(fi)) => {
                    let n = self.fn_c_names.get(fi).cloned().unwrap_or_else(|| "NULL".to_string());
                    // generic-os: 関数ポインタは値になった時点で PACIA 署名（修飾子は関数の型から）。呼ぶ前に AUTIA で検証
                    // generic-os: a function pointer is signed with PACIA when it becomes a value (modifier from its type)
                    if self.o.profile == crate::target::Profile::GenericOs && !self.in_static_init {
                        self.report.pac_signs += 1;
                        let ct = self.cty(&t);
                        format!("(({})f20_pac_sign((void *){}, {}))", ct, n, pac_modifier(&self.mangle(&t)))
                    } else {
                        n
                    }
                }
                _ => "NULL".to_string(),
            },
            _ => match t {
                Ty::Int(it) => {
                    let val = const_eval_simple(self.s, e).unwrap_or(0);
                    self.int_lit_c(val, *it, Some(e.span))
                }
                // 浮動小数点の定数式は C の定数式のまま（C コンパイラが同じ IEEE-754 の規則で畳む）
                // a float constant expression stays a C constant expression (the C compiler folds it by the same IEEE-754 rules)
                Ty::Float(_) => self.float_const_expr(e),
                _ => "{ 0 }".to_string(),
            },
        }
    }

    /// static の初期値の浮動小数点の定数式（リテラル・f32::NAN など・単項 -・四則・as） / a float constant expression in a
    /// static initializer (literals, f32::NAN and the like, unary -, arithmetic, as)
    pub(super) fn float_const_expr(&self, e: &Expr) -> String {
        match &e.kind {
            ExprKind::Float(text, _) => float_lit_c(text, &self.ty(e)),
            ExprKind::Int(v, _) => {
                let val = if self.s.neg_lits.contains(&e.id) { -(*v as i128) } else { *v as i128 };
                format!("{}", val)
            }
            ExprKind::Path(_) => match self.s.res.get(&e.id) {
                Some(Res::FloatConst(ft, c)) => float_const_c(*ft, c),
                _ => format!("{}", const_eval_simple(self.s, e).unwrap_or(0)),
            },
            ExprKind::Unary(UnOp::Neg, x) => {
                if let ExprKind::Int(..) = x.kind {
                    self.float_const_expr(x)
                } else {
                    format!("(-{})", self.float_const_expr(x))
                }
            }
            ExprKind::Binary(op, a, b) => format!("({} {} {})", self.float_const_expr(a), op.text(), self.float_const_expr(b)),
            ExprKind::Cast(x, _) => match self.ty(e) {
                Ty::Float(ft) => format!("(({}){})", ft.c_name(), self.float_const_expr(x)),
                _ => self.float_const_expr(x),
            },
            _ => "0".to_string(),
        }
    }

    pub(super) fn is_zero_like(&self, e: &Expr) -> bool {
        match &e.kind {
            ExprKind::Int(0, _) => true,
            ExprKind::Bool(false) => true,
            ExprKind::Path(p) => p == "None" && matches!(self.s.res.get(&e.id), Some(Res::NoneLit)),
            _ => false,
        }
    }

    /// 繰り返しの要素がゼロか: is_zero_like に、入れ子の配列 `[[0; N]; M]` の行（行がゼロなら全体もゼロ）を足したもの。
    /// 配列リテラルと 0.0 は足さない（スカラーの要素の配列の C が変わる）。static の初期化子（const_init）は今までどおり
    /// is_zero_like で、行ごとの `{ { 0 }, { 0 } }` のまま
    /// whether a repeated element is zero: is_zero_like plus the rows of a nested `[[0; N]; M]` (zero rows make a zero array).
    /// Array literals and 0.0 are not added (that would change the C of arrays of scalars). Static initializers
    /// (const_init) keep is_zero_like and their per-row `{ { 0 }, { 0 } }`
    pub(super) fn is_zero_value(&self, e: &Expr) -> bool {
        match &e.kind {
            ExprKind::ArrayRepeat(x, _) => self.is_zero_value(x),
            _ => self.is_zero_like(e),
        }
    }

    /// ゼロの初期化子をどの段にも中括弧を付けて書く（構造体のフィールドなど、初期化子の途中では GCC の -Wmissing-braces が
    /// `{ 0 }` だけを許さない）。`[[u8; 4]; 2]` → `{ { 0 } }`
    /// a zero initializer with braces at every level (in the middle of an initializer, a struct field say, GCC
    /// -Wmissing-braces accepts no bare `{ 0 }`): `[[u8; 4]; 2]` → `{ { 0 } }`
    pub(super) fn zero_braces(t: &Ty) -> String {
        match t {
            Ty::Array(e, _) => format!("{{ {} }}", Cg::zero_braces(e)),
            Ty::Option(i) if !Cg::opt_niche(i) => "{ 0 }".to_string(),
            Ty::Struct(_) | Ty::Result(..) => "{ 0 }".to_string(),
            _ => "0".to_string(),
        }
    }

    /// 入れ子の配列リテラルの葉がすべてリテラルの定数か（入れ子の初期化子 `{ { 1u, 2u }, { 3u, 4u } }` にできる）
    /// whether every leaf of a nested array literal is a literal constant (it can become a nested initializer)
    pub(super) fn nested_lit_const(&self, e: &Expr) -> bool {
        match &e.kind {
            ExprKind::ArrayLit(xs) => xs.iter().all(|x| self.nested_lit_const(x)),
            ExprKind::ArrayRepeat(x, _) => self.is_zero_value(x),
            ExprKind::Int(..) | ExprKind::Float(..) | ExprKind::Bool(_) => true,
            ExprKind::Unary(UnOp::Neg, x) => matches!(x.kind, ExprKind::Int(..) | ExprKind::Float(..)),
            _ => false,
        }
    }

    /// 定数だけの入れ子の配列リテラルの初期化子（nested_lit_const のときだけ呼ぶ） / the initializer of a nested array literal
    /// made of constants only (call only when nested_lit_const holds)
    pub(super) fn nested_lit_init(&mut self, e: &Expr) -> String {
        match &e.kind {
            ExprKind::ArrayLit(xs) => {
                let parts: Vec<String> = xs.iter().map(|x| self.nested_lit_init(x)).collect();
                format!("{{ {} }}", parts.join(", "))
            }
            ExprKind::ArrayRepeat(..) => Self::zero_braces(&self.ty(e)),
            _ => self.val(e),
        }
    }

    pub(super) fn int_lit_c(&self, v: i128, it: IntTy, sp: Option<Span>) -> String {
        let hex = sp.map(|s| self.src.snippet(s).starts_with("0x") || self.src.snippet(s).starts_with("0X")).unwrap_or(false);
        let body = if hex && v >= 0 { format!("{:#x}", v) } else { format!("{}", v) };
        match it {
            IntTy::I32 => {
                if v == i32::MIN as i128 {
                    "INT32_MIN".to_string()
                } else {
                    body
                }
            }
            IntTy::U32 => format!("{}u", body),
            IntTy::I64 => {
                if v == i64::MIN as i128 {
                    "INT64_MIN".to_string()
                } else {
                    format!("INT64_C({})", body)
                }
            }
            IntTy::U64 => format!("UINT64_C({})", body),
            // 32 ビットに収まる小さな型は素のリテラル（C の暗黙変換で正しく広がる） / small types use plain literals
            IntTy::I8 | IntTy::I16 => body,
            IntTy::U8 | IntTy::U16 => format!("{}u", body),
            IntTy::Isize => {
                if v >= i32::MIN as i128 && v <= i32::MAX as i128 {
                    body
                } else {
                    format!("(intptr_t)INT64_C({})", body)
                }
            }
            IntTy::Usize => {
                if v >= 0 && v <= u32::MAX as i128 {
                    format!("{}u", body)
                } else {
                    format!("(uintptr_t)UINT64_C({})", body)
                }
            }
        }
    }

    // ───────────── 関数本体 / function bodies ─────────────

    pub(super) fn zero_value(&mut self, t: &Ty) -> String {
        match t {
            Ty::Own(_) | Ty::Ref(..) | Ty::DmaOwn(_) => "NULL".to_string(),
            Ty::Result(..) => {
                let c = self.cty(t);
                format!("({}){{ .is_some = false }}", c)
            }
            Ty::User(i) if matches!(**i, Ty::Str) => "(f20_ustr_t){ 0u, 0u }".to_string(),
            Ty::Option(i) if Self::opt_niche(i) => match &**i {
                Ty::Id(_) | Ty::Dma(_) | Ty::GpuBuf(_) | Ty::Qubit(_) | Ty::QReg(..) => "0u".to_string(),
                Ty::Str => "(FasconStr){ NULL, 0u }".to_string(),
                _ => "NULL".to_string(),
            },
            Ty::Option(_) => {
                let c = self.cty(t);
                format!("({}){{ .is_some = false }}", c)
            }
            Ty::Struct(_) => {
                let c = self.cty(t);
                format!("({}){{ 0 }}", c)
            }
            Ty::Int(_) => "0".to_string(),
            Ty::Bool => "false".to_string(),
            _ => "0".to_string(),
        }
    }

    pub(super) fn let_array(&mut self, l: &LetStmt, init: &Expr, t: &Ty) {
        match &init.kind {
            // 入れ子の配列（要素が配列）: C では配列で配列の要素を初期化できない。定数だけなら入れ子の初期化子、ほかは行を
            // 順に評価してから行ごとに写す / a nested array (its elements are arrays): C cannot initialize an array element
            // with an array. Constants only become a nested initializer; otherwise the rows are evaluated in order, then
            // copied row by row
            ExprKind::ArrayLit(elems) if Self::nested_rows(t).is_some() => {
                let (row_ty, _) = Self::nested_rows(t).unwrap_or((Ty::Err, 0));
                if self.nested_lit_const(init) {
                    let v = self.nested_lit_init(init);
                    let n = self.declare_local(l.bind);
                    let d = self.cdecl(t, &n);
                    self.emit(format!("{} = {};", d, v));
                } else {
                    let rows = self.nested_row_vals(elems, &row_ty, false);
                    let n = self.declare_local(l.bind);
                    let d = self.cdecl(t, &n);
                    self.emit(format!("{};", d));
                    self.emit_row_copies(&n, &row_ty, &rows);
                }
            }
            // 入れ子の配列の繰り返し: 行を 1 回だけ評価し、どの行にも写す / a repeated row: evaluated once, copied into every row
            ExprKind::ArrayRepeat(v, _) if Self::nested_rows(t).is_some() && !self.is_zero_value(v) => {
                let (row_ty, len) = Self::nested_rows(t).unwrap_or((Ty::Err, 0));
                let n = self.declare_local(l.bind);
                let d = self.cdecl(t, &n);
                let row = self.val(v);
                self.emit(format!("{};", d));
                self.emit_row_fill(&n, &row_ty, len, &row);
            }
            ExprKind::ArrayLit(elems) => {
                let et = match t {
                    Ty::Array(e, _) => (**e).clone(),
                    _ => Ty::Err,
                };
                let refs: Vec<&Expr> = elems.iter().collect();
                let vals = self.operands(&refs);
                let vals: Vec<String> = vals.iter().zip(elems).map(|(v, x)| self.array_elem_init(v, x, &et)).collect();
                let n = self.declare_local(l.bind);
                let d = self.cdecl(t, &n);
                self.emit(format!("{} = {{ {} }};", d, vals.join(", ")));
            }
            ExprKind::ArrayRepeat(v, _) => {
                let n = self.declare_local(l.bind);
                let d = self.cdecl(t, &n);
                if self.is_zero_value(v) {
                    self.emit(format!("{} = {{ 0 }};", d));
                } else {
                    let val = self.val(v);
                    let tmpv = self.hoist(&self.ty(v), &val);
                    self.emit(format!("{};", d));
                    let len = if let Ty::Array(_, k) = t { *k } else { 0 };
                    self.emit(format!("for (size_t _i = 0; _i < {}u; _i++) {}[_i] = {};", len, n, tmpv));
                }
            }
            _ => {
                let src = self.lv(init);
                let n = self.declare_local(l.bind);
                let d = self.cdecl(t, &n);
                self.emit(format!("{};", d));
                self.emit(format!("__builtin_memcpy({}, {}, sizeof {});", n, src, n));
            }
        }
    }

    pub(super) fn array_elem_init(&mut self, v: &str, _x: &Expr, _et: &Ty) -> String {
        v.to_string()
    }

    /// 入れ子の配列の行を 1 つずつ評価する（ソースの順）。あとに副作用のある式（あとの行・あとのフィールド = later）が
    /// あれば、場所から読む行はその場で一時配列に写す（あとの式がその場所を変えても、書いた順の値になる）
    /// evaluate the rows of a nested array one by one (source order); when an expression with side effects follows (a later
    /// row, or a later field = later), a row read from a place is copied into a temporary array right away (it keeps the
    /// value of its turn even if a later expression changes the place)
    pub(super) fn nested_row_vals(&mut self, xs: &[Expr], row_ty: &Ty, later: bool) -> Vec<String> {
        let imp: Vec<bool> = xs.iter().map(|x| !self.pure(x)).collect();
        let mut out = Vec::new();
        for (i, x) in xs.iter().enumerate() {
            let v = self.val(x);
            let fresh = matches!(x.kind, ExprKind::ArrayLit(_) | ExprKind::ArrayRepeat(..));
            if !fresh && (later || imp[i + 1..].iter().any(|b| *b)) {
                out.push(self.row_snapshot(row_ty, &v));
            } else {
                out.push(v);
            }
        }
        out
    }

    /// 行の値を新しい一時配列へ写す / copy a row value into a new temporary array
    pub(super) fn row_snapshot(&mut self, row_ty: &Ty, v: &str) -> String {
        let n = self.new_tmp("row");
        let d = self.cdecl(row_ty, &n);
        self.emit(format!("{}; __builtin_memcpy({}, {}, sizeof {});", d, n, v, n));
        n
    }

    /// dst の行 0..len のどれにも同じ行 row（1 回だけ評価した値）を写す / copy the same row (a value evaluated once) into
    /// rows 0..len of dst
    pub(super) fn emit_row_fill(&mut self, dst: &str, row_ty: &Ty, len: u64, row: &str) {
        let rc = self.payload_cty(row_ty);
        self.emit(format!("for (size_t _i = 0; _i < {}u; _i++) __builtin_memcpy({}[_i], {}, sizeof({}));", len, dst, row, rc));
    }

    /// dst の行 i へ rows[i] を写す / copy rows[i] into row i of dst
    pub(super) fn emit_row_copies(&mut self, dst: &str, row_ty: &Ty, rows: &[String]) {
        let rc = self.payload_cty(row_ty);
        for (i, r) in rows.iter().enumerate() {
            self.emit(format!("__builtin_memcpy({}[{}], {}, sizeof({}));", dst, i, r, rc));
        }
    }

    pub(super) fn struct_lit(&mut self, e: &Expr, packed_children: Option<&HashMap<ExprId, String>>) -> String {
        let (sid, fields) = match (&e.kind, self.ty(e)) {
            (ExprKind::StructLit { fields, .. }, Ty::Struct(s)) => (s, fields),
            _ => return "0".to_string(),
        };
        let info = self.s.t.structs[sid].clone();
        // ソース順に値を評価 / evaluate values in source order
        let imp: Vec<bool> = fields.iter().map(|(_, _, v)| !self.pure(v) && !packed_children.map_or(false, |m| m.contains_key(&v.id))).collect();
        let fexprs: Vec<&Expr> = fields.iter().map(|(_, _, v)| v).collect();
        let coll = self.gc_collect_flags(&fexprs);
        let own_mark = self.gc_own_temps.len();
        let mut vals: Vec<(String, String)> = Vec::new();
        let mut array_moves: Vec<(String, FieldCopy)> = Vec::new();
        for (k, (fname, _, v)) in fields.iter().enumerate() {
            let fty = info.field(fname).map(|x| x.1.ty.clone()).unwrap_or(Ty::Err);
            if let Some(p) = packed_children.and_then(|m| m.get(&v.id)) {
                vals.push((fname.clone(), p.clone()));
                continue;
            }
            let val = match (&v.kind, &fty) {
                (ExprKind::ArrayRepeat(x, _), Ty::Array(..)) if self.is_zero_like(x) => "{ 0 }".to_string(),
                // 入れ子の配列のゼロ: どの段にも中括弧（フィールドの初期化子に裸の { 0 } は GCC の -Wmissing-braces が出る）
                // a zero nested array: braces at every level (a bare { 0 } in a field initializer trips GCC -Wmissing-braces)
                (ExprKind::ArrayRepeat(x, _), Ty::Array(..)) if self.is_zero_value(x) => Self::zero_braces(&fty),
                // 入れ子の配列のフィールド: ゼロで作り、構造体を作った直後に行ごとに写す（行の数によらない）。場所から読む
                // 行は、あとのフィールドに副作用があればその場で一時配列へ写す / a nested-array field: built as zero and copied
                // row by row right after the struct is built (whatever the row count); a row read from a place is copied into
                // a temporary right away when a later field has side effects
                (ExprKind::ArrayRepeat(x, _), Ty::Array(et, n)) if matches!(**et, Ty::Array(..)) => {
                    let later = imp[k + 1..].iter().any(|b| *b);
                    let row = self.val(x);
                    let fresh = matches!(x.kind, ExprKind::ArrayLit(_) | ExprKind::ArrayRepeat(..));
                    let row = if later && !fresh { self.row_snapshot(et, &row) } else { row };
                    array_moves.push((fname.clone(), FieldCopy::Fill((**et).clone(), *n, row)));
                    Self::zero_braces(&fty)
                }
                (ExprKind::ArrayLit(xs), Ty::Array(et, _)) if matches!(**et, Ty::Array(..)) => {
                    if self.nested_lit_const(v) {
                        self.nested_lit_init(v)
                    } else {
                        let later = imp[k + 1..].iter().any(|b| *b);
                        let rows = self.nested_row_vals(xs, et, later);
                        array_moves.push((fname.clone(), FieldCopy::Rows((**et).clone(), rows)));
                        Self::zero_braces(&fty)
                    }
                }
                (ExprKind::ArrayRepeat(x, _), Ty::Array(et, n)) if *n <= 32 => {
                    let one = self.val(x);
                    let one = self.hoist(&(**et).clone(), &one);
                    format!("{{ {} }}", vec![one; *n as usize].join(", "))
                }
                (ExprKind::ArrayLit(xs), Ty::Array(..)) => {
                    let refs: Vec<&Expr> = xs.iter().collect();
                    let vs = self.operands(&refs);
                    format!("{{ {} }}", vs.join(", "))
                }
                (_, Ty::Array(..)) => {
                    let src = self.val(v);
                    array_moves.push((fname.clone(), FieldCopy::Whole(src)));
                    // 入れ子の配列はどの段にも中括弧 / a nested array gets braces at every level
                    if Self::nested_rows(&fty).is_some() {
                        Self::zero_braces(&fty)
                    } else {
                        "{ 0 }".to_string()
                    }
                }
                _ => {
                    let x = self.val(v);
                    let later = imp[k + 1..].iter().any(|b| *b);
                    let gc_later = coll.get(k + 1..).map_or(false, |c| c.iter().any(|b| *b));
                    let fresh = gc_later && is_simple_c(&x) && self.gc_root_ty(&fty) && self.gc_fresh_value(v);
                    if (later && !is_simple_c(&x)) || fresh {
                        self.hoist_operand(&fty, &x, gc_later)
                    } else {
                        x
                    }
                }
            };
            vals.push((fname.clone(), val));
        }
        let c = self.struct_name(sid);
        // 構造体の宣言順に並べ替え（読みやすさ） / reorder into declaration order (readability)
        let mut ordered = Vec::new();
        for f in &info.fields {
            if let Some((_, v)) = vals.iter().find(|(n, _)| *n == f.name) {
                ordered.push(format!(".{} = {}", sanitize_field(&f.name), v));
            }
        }
        let lit = format!("({}){{ {} }}", c, ordered.join(", "));
        // fascon-gc: フィールドへ入る own の一時値を根にしたなら、リテラルを一時変数に作り終えてから（後ろのフィールドの回収は
        // 根のまま越える）受け手へ渡す / fascon-gc: when own temporaries going into fields were rooted, the literal is built
        // into a temporary first (collections in later fields happen while they are roots), then they are handed over
        let hand_over = self.gc_own_temps.len() > own_mark;
        if array_moves.is_empty() && !hand_over {
            return lit;
        }
        let tmp = self.new_tmp("s");
        self.emit(format!("{} {} = {};", c, tmp, lit));
        for (f, mv) in array_moves {
            match mv {
                FieldCopy::Whole(src) => self.emit(format!("__builtin_memcpy({t}.{f}, {s}, sizeof {t}.{f});", t = tmp, f = f, s = src)),
                FieldCopy::Fill(row_ty, n, row) => {
                    let dst = format!("{}.{}", tmp, sanitize_field(&f));
                    self.emit_row_fill(&dst, &row_ty, n, &row);
                }
                FieldCopy::Rows(row_ty, rows) => {
                    let dst = format!("{}.{}", tmp, sanitize_field(&f));
                    self.emit_row_copies(&dst, &row_ty, &rows);
                }
            }
        }
        if hand_over {
            self.gc_hand_over(own_mark);
        }
        tmp
    }

    /// own 式。構築式の中の `own` の子（Option でないフィールド）は同じブロックへ詰める
    /// an own expression; `own` children inside the construction (non-Option fields) are packed into the same block
    pub(super) fn own_expr(&mut self, e: &Expr, inner: &Expr) -> String {
        // フレームに置くのはこの式の根だけ（中の own 式はふつうに確保する） / only this expression's root goes to the frame
        let frame = std::mem::replace(&mut self.own_frame, false);
        let alloc_fn = if frame { "fascon_frame_alloc" } else { "fascon_own_alloc" };
        let t = self.ty(e);
        let sid = match &t {
            Ty::Own(i) | Ty::DmaOwn(i) => match &**i {
                Ty::Struct(s) => *s,
                other => {
                    let other = other.clone();
                    return self.own_value_expr(e, inner, &other, alloc_fn);
                }
            },
            _ => return "NULL".to_string(),
        };
        let sn = self.struct_name(sid);
        let line = self.line_of(e.span);
        let site = self.site(e.span);
        if let ExprKind::StructLit { .. } = inner.kind {
            // 詰める子を集める（前順） / collect the packed children (pre-order)
            let mut plan: Vec<(ExprId, ExprId, usize)> = Vec::new(); // (own expr id, struct lit id, struct id)
            self.collect_packed(inner, &mut plan);
            if plan.is_empty() {
                let v = self.struct_lit(inner, None);
                let n = self.new_tmp("o");
                self.emit(format!("{sn} *{n} = ({sn} *){af}(FASCON_OWN_SPAN({sn}), {site}); /* {l} {line}: own {s} {{ .. }} — {c} */", sn = sn, n = n, af = alloc_fn, site = site, l = self.c("line", "line"), line = line, s = self.s.t.structs[sid].name, c = self.c("新しい所有リージョン", "a new own region")));
                self.emit(format!("*{} = {};", n, v));
                self.report.own_sites.push((line, self.s.t.structs[sid].name.clone(), 0));
                return n;
            }
            // 1 回の割り当て: 根 + 子の見出し・ペイロード / one allocation: root + children headers and payloads
            let mut span_terms = vec![format!("FASCON_OWN_SPAN({})", sn)];
            for (_, _, cs) in &plan {
                span_terms.push(format!("FASCON_OWN_CHILD_SPAN({})", self.struct_name(*cs)));
            }
            let blk = self.new_tmp("blk");
            let child_names: Vec<String> = plan.iter().map(|(_, _, cs)| self.s.t.structs[*cs].name.clone()).collect();
            let summary = summarize_names(&child_names);
            self.emit(format!(
                "char *{blk} = (char *){af}({total}, {site}); /* {l} {line}: own {s} {{ .. }} — {c} */",
                af = alloc_fn,
                blk = blk,
                total = span_terms.join(" + "),
                site = site,
                l = self.c("line", "line"),
                line = line,
                s = self.s.t.structs[sid].name,
                c = self.c(&format!("{} + {} を 1 つの所有リージョンに詰める（1 回の確保・1 回の解放）", self.s.t.structs[sid].name, summary), &format!("pack {} + {} into one own region (one allocation, one free)", self.s.t.structs[sid].name, summary))
            ));
            self.report.own_sites.push((line, self.s.t.structs[sid].name.clone(), plan.len()));
            // 子のポインタ（オフセット順） / child pointers (in offset order)
            let mut ptrs: HashMap<ExprId, String> = HashMap::new();
            let mut offset_terms = vec![format!("FASCON_OWN_SPAN({})", sn)];
            for (own_id, _, cs) in &plan {
                let csn = self.struct_name(*cs);
                let pn = self.new_tmp("c");
                self.emit(format!("{csn} *{pn} = ({csn} *)fascon_own_embed({blk}, {off});", csn = csn, pn = pn, blk = blk, off = offset_terms.join(" + ")));
                offset_terms.push(format!("FASCON_OWN_CHILD_SPAN({})", csn));
                ptrs.insert(*own_id, pn);
            }
            // 子の中身（ソース順の評価を保つため、根から順に構築） / child contents, root first to keep source order
            let root_val = self.packed_lit(inner, &plan, &ptrs);
            let root = format!("(({} *){})", sn, blk);
            self.emit(format!("*{} = {};", root, root_val));
            return root;
        }
        // own <値>: 値を新しい所有リージョンへ移す / own <value>: move a value into a new own region
        let v = self.val(inner);
        let n = self.new_tmp("o");
        self.emit(format!("{sn} *{n} = ({sn} *){af}(FASCON_OWN_SPAN({sn}), {site}); /* {l} {line}: own */", sn = sn, n = n, af = alloc_fn, site = site, l = self.c("line", "line"), line = line));
        self.emit(format!("*{} = {};", n, v));
        self.report.own_sites.push((line, self.s.t.structs[sid].name.clone(), 0));
        n
    }

    /// 構造体でない値の own（`own 5` / `own [0u8; 4096]` / `own Some(own Node { .. })`）: 新しい所有リージョンへ値を移す
    /// an own of a non-struct value (`own 5` / `own [0u8; 4096]` / `own Some(own Node { .. })`): move the value into a new own
    /// region
    pub(super) fn own_value_expr(&mut self, e: &Expr, inner: &Expr, payload: &Ty, alloc_fn: &str) -> String {
        let pc = self.own_cty(payload);
        let pay = self.payload_cty(payload);
        let line = self.line_of(e.span);
        let site = self.site(e.span);
        let disp = self.s.t.display(payload);
        // 中身の値を先に評価する（評価の順序はソースのとおり） / evaluate the contents first (source order)
        let arr = match (&inner.kind, payload) {
            (ExprKind::ArrayRepeat(v, _), Ty::Array(..)) if self.is_zero_value(v) => Some(None),
            // 入れ子の配列: 行を 1 回だけ評価し、確保した領域のどの行にも写す（行は配列なので代入できない）
            // a nested array: the row is evaluated once and copied into every row of the new region (rows are arrays and
            // cannot be assigned)
            (ExprKind::ArrayRepeat(v, _), Ty::Array(et, _)) if matches!(**et, Ty::Array(..)) => {
                let one = self.val(v);
                Some(Some(("rows", one)))
            }
            (ExprKind::ArrayRepeat(v, _), Ty::Array(et, _)) => {
                let one = self.val(v);
                let one = self.hoist(&(**et).clone(), &one);
                Some(Some(("repeat", one)))
            }
            (_, Ty::Array(..)) => {
                let src = match &inner.kind {
                    ExprKind::ArrayLit(_) => self.val(inner),
                    _ => self.lv(inner),
                };
                Some(Some(("copy", src)))
            }
            _ => None,
        };
        let v = if arr.is_none() { Some(self.val(inner)) } else { None };
        let o = self.new_tmp("o");
        self.emit(format!(
            "{pc}{o} = ({pc}){af}(FASCON_OWN_SPAN({pay}), {site}); /* {l} {line}: own {d} — {c} */",
            pc = pc,
            o = o,
            af = alloc_fn,
            pay = pay,
            site = site,
            l = self.c("line", "line"),
            line = line,
            d = disp,
            c = self.c("新しい所有リージョン（スコープの終わり・差し替え・drop で解放）", "a new own region (freed at scope end, on replacement or by drop)")
        ));
        match (arr, v) {
            (Some(None), _) => self.emit(format!("__builtin_memset({}, 0, sizeof({}));", o, pay)),
            (Some(Some(("rows", one))), _) => {
                let (row_ty, len) = Self::nested_rows(payload).unwrap_or((Ty::Err, 0));
                self.emit_row_fill(&o, &row_ty, len, &one);
            }
            (Some(Some(("repeat", one))), _) => {
                let len = if let Ty::Array(_, n) = payload { *n } else { 0 };
                self.emit(format!("for (size_t _i = 0; _i < {}u; _i++) {}[_i] = {};", len, o, one));
            }
            (Some(Some((_, src))), _) => self.emit(format!("__builtin_memcpy({}, {}, sizeof({}));", o, src, pay)),
            (None, Some(v)) => self.emit(format!("*{} = {};", o, v)),
            (None, None) => {}
        }
        self.report.own_sites.push((line, disp, 0));
        o
    }

    pub(super) fn collect_packed(&self, lit: &Expr, plan: &mut Vec<(ExprId, ExprId, usize)>) {
        if let (ExprKind::StructLit { fields, .. }, Ty::Struct(sid)) = (&lit.kind, self.ty(lit)) {
            let info = &self.s.t.structs[sid];
            for (fname, _, v) in fields {
                let fty = info.field(fname).map(|x| x.1.ty.clone());
                if let (Some(Ty::Own(_)), ExprKind::Own(inner)) = (fty, &v.kind) {
                    if let (ExprKind::StructLit { .. }, Ty::Struct(cs)) = (&inner.kind, self.ty(inner)) {
                        plan.push((v.id, inner.id, cs));
                        self.collect_packed(inner, plan);
                    }
                }
            }
        }
    }

    /// 詰めた子を含む構造体リテラルを構築する（子は埋め込み先へ直接書く）
    /// build a struct literal containing packed children (children are written straight into their slots)
    pub(super) fn packed_lit(&mut self, lit: &Expr, plan: &[(ExprId, ExprId, usize)], ptrs: &HashMap<ExprId, String>) -> String {
        // まず子孫を（ソース順に）構築 / first build the descendants (in source order)
        if let ExprKind::StructLit { fields, .. } = &lit.kind {
            for (_, _, v) in fields {
                if let Some(p) = ptrs.get(&v.id) {
                    if let ExprKind::Own(inner) = &v.kind {
                        let cv = self.packed_lit(inner, plan, ptrs);
                        let p = p.clone();
                        self.emit(format!("*{} = {};", p, cv));
                    }
                }
            }
        }
        self.struct_lit(lit, Some(ptrs))
    }
}
