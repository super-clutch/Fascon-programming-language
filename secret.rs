//! 暗号モードの #[secret]（2026-12）: 関数をまたぐ秘密の追跡、定数時間の検査、出口での 0 埋めの対象
//! #[secret] in crypto mode (2026-12): tracking secrets across functions, constant-time checks, and what to zero on exit
//!
//! 暗号モード = `crypto::` のモジュールを取り込むか、`select`・`declassify`・`random_bytes` を使うプログラム。それ以外の
//! プログラムは今までの規則（universal.rs の F3301〜F3304）のままで、生成 C も変わらない
//! crypto mode = programs that import a `crypto::` module or use `select`, `declassify` or `random_bytes`; every other
//! program keeps the earlier rules (F3301-F3304 in universal.rs) and its generated C does not change
//!
//! しくみ / how it works
//!   1. 関数ごとの要約: 戻り値と `&mut` の引数の中身へ、どの引数（と関数の中の秘密の源）が流れ込むか。呼び出しグラフの上で
//!      変わらなくなるまで繰り返す（流れに鈍感・文脈に敏感）
//!      per-function summaries: which parameters (and secret sources inside the function) flow into the return value and
//!      into the contents of each `&mut` parameter; iterated over the call graph until nothing changes (flow-insensitive,
//!      context-sensitive at call sites)
//!   2. 秘密の源: `#[secret]` の構造体の値・`#[secret] let`・`random_bytes` で埋めた場所。`declassify(v)` の値は公開
//!      secret sources: values of `#[secret]` structs, `#[secret] let`, places filled by `random_bytes`; `declassify(v)`
//!      is public
//!   3. 引数が秘密になるのは、どこかの呼び出しで秘密が渡されたとき（呼ばれる側の検査は全部の呼び方をまとめて行う）
//!      a parameter is secret when some call passes a secret to it (callees are checked for all their callers at once)
//!   4. 検査: 秘密による分岐・大小の比較・短絡評価（F3302）、添字（F3305）、/ と %（F3306）、declassify を通さない出力・
//!      extern "C"・外の場所への書き込み・境界の関数からの戻り値（F3307）、asm のオペランド（F3303）。秘密どうしの
//!      == / != は定数時間の比較になり、結果の bool も秘密
//!      checks: branches, ordered comparisons and short-circuit evaluation on secrets (F3302), indices (F3305), / and %
//!      (F3306), output, extern "C", writes to places outside the function and returns from boundary functions without
//!      declassify (F3307), asm operands (F3303). == / != on secrets becomes a constant-time comparison whose bool is
//!      secret too
use crate::ast::*;
use crate::diag::Diag;
use crate::sema::{Builtin, CallKind, LocalKind, MethodKind, Res, Sema};
use crate::span::Span;
use crate::types::Ty;
use crate::universal::is_secret_ty;
use std::collections::{HashMap, HashSet};

/// 関数の中の秘密の源の印（ほかのビットは引数の番号） / the mark of a secret source inside the function (other bits are
/// parameter numbers)
const INT: u64 = 1 << 63;
/// 引数の印に使えるビットの数（それより後ろの引数は源と同じに扱う） / parameter bits available (later parameters are
/// treated like a source)
const PBITS: usize = 63;

/// C の生成へ渡す結果 / results handed to C generation
#[derive(Default, Clone, Debug)]
pub struct SecretInfo {
    /// 秘密を持つ束縛（ローカル・引数）: 出口で 0 で埋める / bindings holding secrets (locals and parameters): zeroed on exit
    pub binds: HashSet<BindId>,
    /// 定数時間で比べる `==` / `!=` の式 / `==` / `!=` expressions compared in constant time
    pub ct_cmp: HashSet<ExprId>,
    /// 秘密の束縛を持つ関数 / functions that hold secret bindings
    pub fns: Vec<bool>,
    /// スタックの掃除: crypto:: の外の関数 → その関数が呼ぶ、秘密を扱う crypto:: の関数が使いうるスタックの見積もり
    /// （バイト）。すべての出口でこの深さまで、自分のスタックポインタの下を 0 で消す
    /// the stack scrub: a function outside crypto:: → the estimated stack (bytes) the secret-handling crypto:: functions it
    /// calls may use. On every exit it zeroes that much below its own stack pointer
    pub scrub: HashMap<usize, u64>,
    /// C で展開させない crypto:: の関数（境界で呼ばれる。自分のフレームを保ち、呼び出し元の掃除の範囲に入る）
    /// crypto:: functions kept out of line in C (called across the boundary; they keep their own frame, inside the
    /// caller's scrub range)
    pub noinline: HashSet<usize>,
}

/// 型の大きさの見積もり（バイト。C の配置に近い値: 詰め物は 8 バイトへの切り上げで見込む） / an estimate of a type's
/// size in bytes (close to the C layout; padding is approximated by rounding up to 8 bytes)
fn ty_bytes(s: &Sema, t: &Ty, depth: u32) -> u64 {
    if depth > 16 {
        return 8;
    }
    match t {
        Ty::Int(i) => (i.bits(64) / 8) as u64,
        Ty::Bool => 1,
        Ty::Unit | Ty::Never => 0,
        Ty::Array(i, n) => ty_bytes(s, i, depth + 1).saturating_mul(*n),
        Ty::Struct(x) => {
            let sum: u64 = s.t.structs[*x].fields.iter().map(|f| ty_bytes(s, &f.ty, depth + 1)).sum();
            (sum + 7) & !7
        }
        Ty::Option(i) => ((ty_bytes(s, i, depth + 1) + 7) & !7) + 8,
        Ty::Result(a, b) => ((ty_bytes(s, a, depth + 1).max(ty_bytes(s, b, depth + 1)) + 7) & !7) + 16,
        _ => 16,
    }
}

/// 関数の要約 / a function summary
#[derive(Clone, Default, PartialEq, Debug)]
struct Sum {
    /// 戻り値へ流れ込む印 / marks flowing into the return value
    ret: u64,
    /// `&mut` の引数の（引数, 区画）ごとに、その中身へ流れ込む印 / per (parameter, slot) of a `&mut` parameter, marks flowing
    /// into its contents
    out: Vec<((usize, u16), u64)>,
}

/// 区画: 束縛と、構造体の 1 段目のフィールド（0 = 全体、f + 1 = フィールド f） / a slot: a binding and a first-level field of a
/// struct (0 = the whole, f + 1 = field f)
type Slot = (BindId, u16);

/// 場所の根 / the root of a place
#[derive(Clone, Copy, PartialEq, Debug)]
enum Root {
    Slot(BindId, u16),
    /// アリーナのスロット・static・MMIO などの関数の外の場所 / a place outside the function (arena slot, static, MMIO ...)
    Global,
    None,
}

/// 型が（参照・own を通して）構造体なら、その番号とフィールドの数 / the struct (through references and owns) and its field count
fn struct_of(s: &Sema, t: &Ty) -> Option<(usize, usize)> {
    match t {
        Ty::Ref(_, i) | Ty::Own(i) => struct_of(s, i),
        Ty::Struct(x) => Some((*x, s.t.structs[*x].fields.len())),
        _ => None,
    }
}

/// 引数のビットの割り当て: ビット → (引数, 区画)。構造体を指す引数はフィールドごとにもビットを持つ（入りきらなければ全体だけ）
/// the parameter bit layout: bit → (parameter, slot); a parameter pointing to a struct also gets a bit per field (only the
/// whole when they do not fit)
fn layout(s: &Sema, fi: usize) -> Vec<(usize, u16)> {
    let mut bits = Vec::new();
    for (k, p) in s.t.fns[fi].params.iter().enumerate() {
        if bits.len() >= PBITS {
            break;
        }
        bits.push((k, 0u16));
        if let Some((_, nf)) = struct_of(s, &p.ty) {
            if bits.len() + nf <= PBITS {
                for f in 0..nf {
                    bits.push((k, (f + 1) as u16));
                }
            }
        }
    }
    bits
}

/// 暗号モードか / whether the program is in crypto mode
pub fn crypto_mode(s: &Sema) -> bool {
    s.crypto_import || s.calls.values().any(|k| matches!(k, CallKind::Builtin(Builtin::Select | Builtin::Declassify | Builtin::RandomBytes)))
}

/// 呼ばれる側の印を、呼び出しの場所の印へ写す / map callee marks to marks at the call site
fn map_marks(m: u64, argbits: &[u64]) -> u64 {
    let mut out = m & INT;
    for (i, a) in argbits.iter().enumerate() {
        if i < PBITS && m & (1u64 << i) != 0 {
            out |= *a;
        }
    }
    out
}

/// 1 つの関数の解析（要約づくりと検査を同じ道筋で行う） / the analysis of one function (summaries and checks share one walk)
struct Fa<'a, 'p> {
    s: &'a Sema<'p>,
    fi: usize,
    sums: &'a [Sum],
    lays: &'a [Vec<(usize, u16)>],
    /// 束縛ごとの区画の印（0 = 全体、f + 1 = フィールド f） / marks per slot of each binding (0 = whole, f + 1 = field f)
    env: HashMap<BindId, Vec<u64>>,
    /// 参照の束縛が指す区画（`let r = &mut x;`・窓の束縛） / the slot a reference binding points to
    alias: HashMap<BindId, Slot>,
    pidx: HashMap<BindId, usize>,
    out: HashMap<(usize, u16), u64>,
    ret: u64,
    changed: bool,
    /// 検査の段: 秘密の引数のビット（None なら要約の段） / the check stage: the bits of secret parameters (None = summary stage)
    check: Option<u64>,
    diags: Vec<Diag>,
    seen: HashSet<(u32, &'static str)>,
    ct_cmp: HashSet<ExprId>,
    /// 呼び出しごとの、呼ばれる側の引数のビットに当たる印（呼ばれる側, 印） / per call, the marks for the callee's parameter
    /// bits (callees, marks)
    calls: Vec<(Vec<usize>, Vec<u64>)>,
}

impl<'a, 'p> Fa<'a, 'p> {
    fn new(s: &'a Sema<'p>, fi: usize, sums: &'a [Sum], lays: &'a [Vec<(usize, u16)>]) -> Fa<'a, 'p> {
        let f = &s.t.fns[fi];
        let mut fa = Fa { s, fi, sums, lays, env: HashMap::new(), alias: HashMap::new(), pidx: HashMap::new(), out: HashMap::new(), ret: 0, changed: false, check: None, diags: Vec::new(), seen: HashSet::new(), ct_cmp: HashSet::new(), calls: Vec::new() };
        for (k, p) in f.params.iter().enumerate() {
            fa.pidx.insert(p.bind, k);
            let n = 1 + struct_of(s, &p.ty).map_or(0, |(_, nf)| nf);
            let mut v = vec![0u64; n];
            if is_secret_ty(s, &p.ty) {
                v[0] |= INT;
            }
            fa.env.insert(p.bind, v);
        }
        let mut has_bit = vec![false; f.params.len()];
        for (bit, (k, sl)) in lays[fi].iter().enumerate() {
            let b = f.params[*k].bind;
            if let Some(v) = fa.env.get_mut(&b) {
                if (*sl as usize) < v.len() {
                    v[*sl as usize] |= 1u64 << bit;
                }
            }
            has_bit[*k] = true;
        }
        // ビットが足りなかった引数は源と同じに扱う / parameters without a bit are treated like a source
        for (k, p) in f.params.iter().enumerate() {
            if !has_bit[k] {
                if let Some(v) = fa.env.get_mut(&p.bind) {
                    v[0] |= INT;
                }
            }
        }
        fa
    }

    fn ty(&self, e: &Expr) -> Ty {
        self.s.expr_ty.get(e.id as usize).cloned().unwrap_or(Ty::Err)
    }

    fn local_ty(&self, b: BindId) -> Ty {
        match self.s.locals.get(b as usize) {
            Some(Some(l)) => l.ty.clone(),
            _ => Ty::Err,
        }
    }

    fn init_vec(&self, b: BindId) -> Vec<u64> {
        let t = self.local_ty(b);
        let n = 1 + struct_of(self.s, &t).map_or(0, |(_, nf)| nf);
        let mut v = vec![0u64; n];
        if self.s.secret_binds.contains(&b) || is_secret_ty(self.s, &t) {
            v[0] = INT;
        }
        v
    }

    /// 区画の印を読む（全体は全部のフィールドを合わせる） / read a slot's marks (the whole combines every field)
    fn read(&self, b: BindId, sl: u16) -> u64 {
        let v = match self.env.get(&b) {
            Some(v) => v.clone(),
            None => self.init_vec(b),
        };
        if sl == 0 || sl as usize >= v.len() {
            v.iter().fold(0u64, |x, y| x | y)
        } else {
            v[0] | v[sl as usize]
        }
    }

    /// 区画そのものの印（全体の区画は全体へ書かれた印だけ。呼び出しの引数のビットへ写すとき） / a slot's own marks (the whole
    /// slot holds only marks written to the whole; used when mapping to a callee's parameter bits)
    fn raw(&self, b: BindId, sl: u16) -> u64 {
        let v = match self.env.get(&b) {
            Some(v) => v.clone(),
            None => self.init_vec(b),
        };
        if (sl as usize) < v.len() {
            v[sl as usize]
        } else {
            v[0]
        }
    }

    /// 区画へ印を書く / write marks into a slot
    fn set(&mut self, b: BindId, sl: u16, m: u64) {
        if !self.env.contains_key(&b) {
            let v = self.init_vec(b);
            self.env.insert(b, v);
        }
        if m == 0 {
            return;
        }
        let v = self.env.get_mut(&b).unwrap();
        let i = if (sl as usize) < v.len() { sl as usize } else { 0 };
        if v[i] | m != v[i] {
            v[i] |= m;
            self.changed = true;
        }
        // `&mut` の引数の中身へ書いた: 呼び出し元へ流れる / written into a `&mut` parameter's contents: flows to the caller
        if let Some(&k) = self.pidx.get(&b) {
            if matches!(self.s.t.fns[self.fi].params[k].ty, Ty::Ref(true, _)) {
                let e = self.out.entry((k, i as u16)).or_insert(0);
                if *e | m != *e {
                    *e |= m;
                    self.changed = true;
                }
            }
        }
    }

    fn concrete(&self, m: u64) -> bool {
        match self.check {
            Some(sm) => m & INT != 0 || m & sm & !INT != 0,
            None => false,
        }
    }

    fn err(&mut self, d: Diag) {
        if self.check.is_some() && self.seen.insert((d.span.lo, d.code)) {
            self.diags.push(d);
        }
    }

    // ───── 場所 / places ─────

    fn root(&self, e: &Expr) -> Root {
        match &e.kind {
            ExprKind::Path(_) => match self.s.res.get(&e.id) {
                Some(Res::Local(b)) => match self.alias.get(b) {
                    Some((t, sl)) => Root::Slot(*t, *sl),
                    None => Root::Slot(*b, 0),
                },
                Some(Res::Static(_)) => Root::Global,
                _ => Root::None,
            },
            ExprKind::Field(base, _, _) => match self.root(base) {
                Root::Slot(b, 0) => {
                    // 束縛そのもの（か参照の先）の構造体の 1 段目のフィールド / a first-level field of the binding's struct (or
                    // of what it refers to)
                    match (self.s.fields.get(&e.id), struct_of(self.s, &self.local_ty(b))) {
                        (Some((sx, fidx)), Some((bx, _))) if *sx == bx => Root::Slot(b, (*fidx + 1) as u16),
                        _ => Root::Slot(b, 0),
                    }
                }
                r => r,
            },
            ExprKind::Index(b, _) => {
                if self.s.arena_index.contains_key(&e.id) || self.s.mmio_index.contains_key(&e.id) {
                    Root::Global
                } else {
                    self.root(b)
                }
            }
            ExprKind::ArenaRef(_) => Root::Global,
            ExprKind::Ref { inner, .. } => self.root(inner),
            ExprKind::Unary(_, x) | ExprKind::Cast(x, _) => self.root(x),
            ExprKind::MethodCall { recv, .. } => match self.s.methods.get(&e.id) {
                Some(MethodKind::Window(_)) | Some(MethodKind::View(..)) | Some(MethodKind::Unwrap) | Some(MethodKind::ResUnwrap) => self.root(recv),
                Some(MethodKind::ArenaGet(_)) | Some(MethodKind::ArenaGetMut(_)) => Root::Global,
                _ => Root::None,
            },
            ExprKind::Block(b) => match &b.tail {
                Some(t) => self.root(t),
                None => Root::None,
            },
            _ => Root::None,
        }
    }

    /// 場所へ印を書く（外の場所への秘密は F3307） / write marks into a place (a secret into an outside place is F3307)
    fn write(&mut self, place: &Expr, m: u64, sp: Span) {
        match self.root(place) {
            Root::Slot(b, sl) => self.set(b, sl, m),
            Root::Global => {
                if self.concrete(m) && !self.in_secret(place) {
                    self.f3307(sp, "関数の外の場所（アリーナのスロット・static・MMIO）への書き込み", "a write to a place outside the function (an arena slot, a static, MMIO)");
                }
            }
            Root::None => {}
        }
    }

    /// 場所が #[secret] の値の中にあるか（`keys[id].k[i]` のように、外側の行・フィールドの型が秘密なら秘密の場所）
    /// whether a place lies inside a #[secret] value (`keys[id].k[i]` is a secret place when an enclosing row or field has
    /// a secret type)
    fn in_secret(&self, place: &Expr) -> bool {
        let mut e = place;
        loop {
            if is_secret_ty(self.s, &self.ty(e)) {
                return true;
            }
            e = match &e.kind {
                ExprKind::Field(b, _, _) | ExprKind::Index(b, _) => b,
                ExprKind::Unary(_, x) | ExprKind::Cast(x, _) => x,
                ExprKind::Ref { inner, .. } => inner,
                _ => return false,
            };
        }
    }

    fn f3307(&mut self, sp: Span, ja: &str, en: &str) {
        self.err(
            Diag::error(
                "F3307",
                sp,
                format!("#[secret] の値が declassify を通らずに外へ出ます（{}）", ja),
                format!("a #[secret] value leaves without declassify ({})", en),
            )
            .hint(
                "仕様上公開してよい値（公開鍵・暗号文・署名・公開の行列の種など）だけを `declassify(v)` で外してから出してください。秘密のままの値は出せません",
                "pass only values that are public by design (public keys, ciphertexts, signatures, public matrix seeds ...) through `declassify(v)` before they leave; values that stay secret cannot leave",
            ),
        );
    }

    fn set_alias(&mut self, b: BindId, r: Root) {
        if let Root::Slot(t, sl) = r {
            if t != b && self.alias.get(&b) != Some(&(t, sl)) {
                self.alias.insert(b, (t, sl));
                self.changed = true;
            }
        }
    }

    // ───── 本体の歩き / walking the body ─────

    fn block(&mut self, b: &Block) -> u64 {
        for st in &b.stmts {
            match st {
                Stmt::Let(l) => {
                    if let Some(i) = &l.init {
                        let m = self.expr(i);
                        // `let r = &mut x;` / `let r = &x;`: 参照は x を指す / the reference points to x
                        if let ExprKind::Ref { inner, .. } = &i.kind {
                            let r = self.root(inner);
                            self.set_alias(l.bind, r);
                        }
                        self.set(l.bind, 0, m);
                    } else {
                        self.set(l.bind, 0, 0);
                    }
                }
                Stmt::Expr(e) => {
                    self.expr(e);
                }
            }
        }
        match &b.tail {
            Some(t) => self.expr(t),
            None => 0,
        }
    }

    fn bind_pat(&mut self, p: &Pattern, scrut: &Expr, m: u64) {
        if let Some((_, b, _)) = p.binding() {
            let is_ref = matches!(self.s.locals.get(b as usize), Some(Some(l)) if l.kind == LocalKind::PatRef || matches!(l.ty, Ty::Ref(..)));
            if is_ref {
                let r = self.root(scrut);
                self.set_alias(b, r);
            }
            self.set(b, 0, m);
        }
    }

    /// 分岐の条件の検査 / checking a branch condition
    fn branch(&mut self, cond: &Expr, m: u64, what: &str) {
        if self.concrete(m) {
            self.err(
                Diag::error(
                    "F3302",
                    cond.span,
                    format!("#[secret] の値で分岐しています（`{}`）。分岐と早期リターンは、かかる時間から値を漏らします", what),
                    format!("branching on a #[secret] value (`{}`); branches and early returns leak the value through timing", what),
                )
                .hint(
                    "両方の値を計算して `select(cond, a, b)` で選んでください（秘密どうしの == の結果も select に渡せます）。仕様上公開してよい判定だけは `declassify(cond)` で外せます",
                    "compute both values and choose with `select(cond, a, b)` (the result of == on secrets can go into select too); only a decision that is public by design may be taken out with `declassify(cond)`",
                ),
            );
        }
    }

    /// 窓・ビュー・ルックアップ（範囲の判定は公開の長さだけで決まる）か / a window, view or lookup (whether it fits depends only
    /// on public lengths)
    fn bounds_scrut(&self, scrut: &Expr) -> bool {
        self.s.lookup_scrut.contains(&scrut.id)
            || matches!(self.s.methods.get(&scrut.id), Some(MethodKind::Window(_)) | Some(MethodKind::View(..)) | Some(MethodKind::ArenaGet(_)) | Some(MethodKind::ArenaGetMut(_)))
    }

    fn expr(&mut self, e: &Expr) -> u64 {
        let m = self.expr_inner(e);
        let t = self.ty(e);
        // () と ! の値は何も運ばない（if / match の条件の印を値として持ち出さない） / () and ! carry nothing (the marks of an
        // if / match condition do not leave as a value)
        if matches!(t, Ty::Unit | Ty::Never) {
            return 0;
        }
        if is_secret_ty(self.s, &t) {
            m | INT
        } else {
            m
        }
    }

    fn expr_inner(&mut self, e: &Expr) -> u64 {
        match &e.kind {
            ExprKind::Int(..) | ExprKind::Float(..) | ExprKind::Bool(_) | ExprKind::Str(_) | ExprKind::Unit | ExprKind::Break | ExprKind::Continue | ExprKind::Unsupported(_) | ExprKind::OwnAlloc(_) => 0,
            ExprKind::Path(_) => match self.root(e) {
                Root::Slot(b, sl) => self.read(b, sl),
                _ => 0,
            },
            ExprKind::ArenaRef(_) => 0,
            ExprKind::Call { args, .. } => self.call(e, args),
            ExprKind::CallIndirect { callee, args } => {
                self.expr(callee);
                self.call(e, args)
            }
            ExprKind::MethodCall { recv, args, .. } => self.method(e, recv, args),
            ExprKind::Field(b, _, _) => {
                let bm = self.expr(b);
                match self.root(e) {
                    Root::Slot(x, sl) if sl > 0 => {
                        // 1 段目のフィールドはその区画だけ（土台の式の中の添字などの印は足す） / a first-level field reads its
                        // slot only (plus marks of indices inside the base expression)
                        let whole = self.read(x, 0);
                        let field = self.read(x, sl);
                        (bm & !whole) | field
                    }
                    _ => bm,
                }
            }
            ExprKind::Index(b, i) => {
                let bm = self.expr(b);
                let im = self.expr(i);
                if self.concrete(im) {
                    self.err(
                        Diag::error("F3305", i.span, "#[secret] の値を添字に使っています（どの番地を読んだかがキャッシュの時間から漏れます）", "a #[secret] value is used as an index (which address was read leaks through cache timing)")
                            .hint(
                                "表の全要素を読み、`select(ct_eq(&k, &i), t[k], acc)` で 1 つを選ぶ定数時間の引き方にしてください（`fascon explain` に例）",
                                "read every element and pick one with `select(ct_eq(&k, &i), t[k], acc)`, a constant-time lookup (`fascon explain` has an example)",
                            )
                            .note(e.span, "この表引き（全要素を読む select の引き方に直せます）", "this lookup (it can read every element and pick with select)"),
                    );
                }
                bm | im
            }
            ExprKind::StructLit { fields, .. } => {
                let mut m = 0;
                for (_, _, x) in fields {
                    m |= self.expr(x);
                }
                m
            }
            ExprKind::ArrayLit(xs) => {
                let mut m = 0;
                for x in xs {
                    m |= self.expr(x);
                }
                m
            }
            ExprKind::ArrayRepeat(x, n) => self.expr(x) | self.expr(n),
            ExprKind::Own(x) => self.expr(x),
            ExprKind::Unary(_, x) | ExprKind::Cast(x, _) => self.expr(x),
            ExprKind::Ref { inner, .. } => self.expr(inner),
            ExprKind::Binary(op, l, r) => {
                let lm = self.expr(l);
                let rm = self.expr(r);
                let m = lm | rm;
                if self.concrete(m) {
                    match op {
                        BinOp::Eq | BinOp::Ne => {
                            self.ct_cmp.insert(e.id);
                        }
                        BinOp::Lt | BinOp::Le | BinOp::Gt | BinOp::Ge => {
                            self.err(
                                Diag::error("F3302", e.span, format!("#[secret] の値を `{}` で比べています（大小の比較は分岐や条件付きの命令になり、時間から値が漏れえます）", op.text()), format!("a #[secret] value is compared with `{}` (an ordered comparison may become a branch or a conditional instruction and leak through timing)", op.text()))
                                    .hint("差の符号ビットで判定してください（例: `((b as i64) - (a as i64)) >> 63` は a > b のとき -1）。等しいかどうかは == で定数時間に比べられます", "decide with the sign bit of a difference (e.g. `((b as i64) - (a as i64)) >> 63` is -1 when a > b); equality can use == in constant time"),
                            );
                        }
                        BinOp::And | BinOp::Or => {
                            self.err(
                                Diag::error("F3302", e.span, format!("#[secret] の値を `{}` でつないでいます（短絡評価は分岐です）", op.text()), format!("#[secret] values are joined with `{}` (short-circuit evaluation is a branch)", op.text()))
                                    .hint("bool を整数にして `&` / `|` で組み合わせ、`select` に渡してください", "turn the bools into integers, combine them with `&` / `|`, and pass the result to `select`"),
                            );
                        }
                        BinOp::Div | BinOp::Rem => self.f3306(e.span, op.text()),
                        _ => {}
                    }
                }
                m
            }
            ExprKind::Assign { op, lhs, rhs } => {
                let rm = self.expr(rhs);
                let lm = self.expr(lhs);
                if let Some(o) = op {
                    if matches!(o, BinOp::Div | BinOp::Rem) && self.concrete(rm | lm) {
                        self.f3306(e.span, if *o == BinOp::Div { "/=" } else { "%=" });
                    }
                }
                let m = rm | if op.is_some() { lm } else { 0 };
                self.write(lhs, m, rhs.span);
                0
            }
            ExprKind::If { cond, then, els } => {
                let c = self.expr(cond);
                self.branch(cond, c, "if");
                let t = self.block(then);
                let x = match els {
                    Some(x) => self.expr(x),
                    None => 0,
                };
                c | t | x
            }
            ExprKind::IfLet { pat, scrut, then, els } => {
                let sm = self.expr(scrut);
                if !self.bounds_scrut(scrut) {
                    self.branch(scrut, sm, "if let");
                }
                self.bind_pat(pat, scrut, sm);
                let t = self.block(then);
                let x = match els {
                    Some(x) => self.expr(x),
                    None => 0,
                };
                sm | t | x
            }
            ExprKind::Match { scrut, arms } => {
                let sm = self.expr(scrut);
                // `e?` の脱糖衣は失敗の有無で分けるだけ（失敗の有無は秘密ではない） / the desugared `e?` only splits on
                // failure, which is not secret
                if !self.s.prog.question_marks.contains(&e.id) && !self.bounds_scrut(scrut) {
                    self.branch(scrut, sm, "match");
                }
                let mut m = sm;
                for a in arms {
                    self.bind_pat(&a.pat, scrut, sm);
                    m |= self.expr(&a.body);
                }
                m
            }
            ExprKind::While { cond, body } => {
                let c = self.expr(cond);
                self.branch(cond, c, "while");
                self.block(body);
                0
            }
            ExprKind::Loop { body } => {
                self.block(body);
                0
            }
            ExprKind::For { bind, iter, body, .. } => {
                if let ForIter::Range { lo, hi, .. } = iter {
                    let lm = self.expr(lo);
                    let hm = self.expr(hi);
                    let m = lm | hm;
                    if self.concrete(m) {
                        let at = if self.concrete(hm) { hi } else { lo };
                        self.branch(at, m, "for");
                    }
                    self.set(*bind, 0, m);
                }
                self.block(body);
                0
            }
            ExprKind::Return(x) => {
                if let Some(x) = x {
                    let m = self.expr(x);
                    self.ret_mark(m, x.span);
                }
                0
            }
            ExprKind::Block(b) | ExprKind::VolatileBypass(b) | ExprKind::Critical(b) | ExprKind::Atomic(b) | ExprKind::RcuRead(b) | ExprKind::CatchFault(b) => self.block(b),
            ExprKind::TypeCall { args, .. } => {
                for a in args {
                    self.expr(a);
                }
                0
            }
        }
    }

    fn ret_mark(&mut self, m: u64, sp: Span) {
        if self.ret | m != self.ret {
            self.ret |= m;
            self.changed = true;
        }
        let f = &self.s.t.fns[self.fi];
        let boundary = f.is_main || f.syscall.is_some() || f.trap || f.syscall_v2 || f.trap_v2 || f.extern_c == Some(true) || f.irq.is_some();
        if boundary && self.concrete(m) {
            self.f3307(sp, "境界の関数（main・システムコール・例外・extern \"C\"）の戻り値", "the return value of a boundary function (main, a system call, a trap, extern \"C\")");
        }
    }

    fn f3306(&mut self, sp: Span, op: &str) {
        self.err(
            Diag::error("F3306", sp, format!("#[secret] の値に `{}` を使っています（除算の命令はかかる時間が値で変わります）", op), format!("`{}` is used on a #[secret] value (division instructions take value-dependent time)", op))
                .hint(
                    "定数での割り算・剰余は `wrapping_mul` とシフトの Barrett / Montgomery 還元にしてください（例: q = 3329 なら `(x * 20159) >> 26` が x / 3329 の近似）",
                    "turn division and remainder by a constant into a Barrett / Montgomery reduction with `wrapping_mul` and shifts (e.g. for q = 3329, `(x * 20159) >> 26` approximates x / 3329)",
                ),
        );
    }

    fn call(&mut self, e: &Expr, args: &[Expr]) -> u64 {
        match self.s.calls.get(&e.id).copied() {
            Some(CallKind::User(g)) => self.user_call(&[g], args),
            Some(CallKind::Indirect) => {
                let cands = self.s.indirect_cands.get(&e.id).cloned().unwrap_or_default();
                self.user_call(&cands, args)
            }
            Some(CallKind::Builtin(b)) => self.builtin(b, args),
            Some(CallKind::Some) | Some(CallKind::Ok) | Some(CallKind::Err) => {
                let mut m = 0;
                for a in args {
                    m |= self.expr(a);
                }
                m
            }
            None => {
                for a in args {
                    self.expr(a);
                }
                0
            }
        }
    }

    /// 呼び出しの引数が、呼ばれる側の構造体の引数と同じ構造体の束縛を丸ごと指すなら、その束縛 / when a call argument refers to
    /// a whole binding of the same struct the callee parameter points to, that binding
    fn whole_struct_arg(&self, a: &Expr, pty: &Ty) -> Option<BindId> {
        let (px, _) = struct_of(self.s, pty)?;
        match self.root(a) {
            Root::Slot(b, 0) => match struct_of(self.s, &self.local_ty(b)) {
                Some((bx, _)) if bx == px => Some(b),
                _ => None,
            },
            _ => None,
        }
    }

    fn user_call(&mut self, cands: &[usize], args: &[Expr]) -> u64 {
        let ls: Vec<u64> = args.iter().map(|a| self.expr(a)).collect();
        let mut ret = 0u64;
        let mut rec: Vec<u64> = Vec::new();
        for &g in cands {
            let gf = &self.s.t.fns[g];
            if gf.asm.is_some() {
                for (a, m) in args.iter().zip(&ls) {
                    if self.concrete(*m) {
                        self.err(
                            Diag::error("F3303", a.span, "#[secret] の値を asm のオペランドに渡しています（命令列がレジスタに残したり時間で漏らしたりしうる）", "a #[secret] value is passed as an asm operand (the instructions may leave it in registers or leak it through timing)")
                                .hint("秘密の値は Fascon の中の定数時間の処理（select・==・マスク）だけで扱ってください", "handle secrets only with constant-time Fascon code (select, ==, masks)"),
                        );
                    }
                }
                ret |= ls.iter().fold(0, |x, y| x | y);
                continue;
            }
            if gf.extern_c == Some(false) {
                for (a, m) in args.iter().zip(&ls) {
                    if self.concrete(*m) {
                        let gn = gf.name.clone();
                        self.f3307(a.span, &format!("extern \"C\" の関数 `{}` への引数", gn), &format!("an argument of the extern \"C\" function `{}`", gn));
                    }
                }
                continue;
            }
            // 呼ばれる側の引数のビットごとの、ここでの印 / for each callee parameter bit, the marks here
            let lay = &self.lays[g];
            let mut argbits = vec![0u64; lay.len()];
            for (bit, (j, sl)) in lay.iter().enumerate() {
                let Some(a) = args.get(*j) else { continue };
                argbits[bit] = match self.whole_struct_arg(a, &gf.params[*j].ty) {
                    // 全体のビットは全体へ書かれた印だけ、フィールドのビットはそのフィールドの印（呼ばれる側はフィールドを読むとき
                    // 全体のビットも足す） / the whole bit gets only marks written to the whole, a field bit that field's marks
                    // (the callee adds the whole bit when it reads a field)
                    Some(b) => self.raw(b, *sl),
                    None => ls[*j],
                };
            }
            // ビットを持たない引数（多すぎる引数）は全部の印を源として足す / parameters without a bit add all their marks
            let covered: HashSet<usize> = lay.iter().map(|(j, _)| *j).collect();
            let mut extra = 0u64;
            for (j, m) in ls.iter().enumerate() {
                if !covered.contains(&j) {
                    extra |= *m;
                }
            }
            let sum = self.sums.get(g).cloned().unwrap_or_default();
            ret |= map_marks(sum.ret, &argbits) | if sum.ret & INT != 0 { extra } else { 0 };
            for ((j, sl), w) in &sum.out {
                let Some(a) = args.get(*j) else { continue };
                let m = map_marks(*w, &argbits);
                match self.whole_struct_arg(a, &gf.params[*j].ty) {
                    Some(b) => self.set(b, *sl, m),
                    None => self.write(a, m, a.span),
                }
            }
            if rec.len() < argbits.len() {
                rec.resize(argbits.len(), 0);
            }
            for (i, m) in argbits.iter().enumerate() {
                rec[i] |= *m;
            }
        }
        self.calls.push((cands.to_vec(), rec));
        ret
    }

    fn builtin(&mut self, b: Builtin, args: &[Expr]) -> u64 {
        let ls: Vec<u64> = args.iter().map(|a| self.expr(a)).collect();
        let all = ls.iter().fold(0u64, |x, y| x | y);
        match b {
            Builtin::Select | Builtin::Min | Builtin::Max => all,
            Builtin::Declassify | Builtin::CtEq => 0,
            Builtin::RandomBytes => {
                if let Some(a) = args.first() {
                    self.write(a, INT, a.span);
                }
                0
            }
            Builtin::PrintInt | Builtin::PrintStr | Builtin::PutInt | Builtin::PutHex | Builtin::PutStr | Builtin::PutBytes | Builtin::Put | Builtin::Panic | Builtin::Exit | Builtin::CopyToUser | Builtin::MmioWrite(_) | Builtin::SubmitDma | Builtin::Fault => {
                for (a, m) in args.iter().zip(&ls) {
                    if self.concrete(*m) {
                        self.f3307(a.span, "出力・終了コード・ユーザー空間・装置への受け渡し", "output, the exit code, user space or a device");
                    }
                }
                if b == Builtin::Fault {
                    all
                } else {
                    0
                }
            }
            _ => 0,
        }
    }

    fn method(&mut self, e: &Expr, recv: &Expr, args: &[Expr]) -> u64 {
        let rm = self.expr(recv);
        let ls: Vec<u64> = args.iter().map(|a| self.expr(a)).collect();
        let all = ls.iter().fold(0u64, |x, y| x | y);
        match self.s.methods.get(&e.id).copied() {
            Some(MethodKind::IntOp(_)) | Some(MethodKind::Unwrap) | Some(MethodKind::UnwrapOr) | Some(MethodKind::Clone) | Some(MethodKind::ResUnwrap) | Some(MethodKind::ResUnwrapOr) | Some(MethodKind::Take) | Some(MethodKind::StrByte) | Some(MethodKind::ReadAt(_)) | Some(MethodKind::FaultCode) | Some(MethodKind::FloatToBits(_)) | Some(MethodKind::FloatAbs(_)) => rm | all,
            Some(MethodKind::Window(_)) | Some(MethodKind::View(..)) => rm | all,
            Some(MethodKind::IsSome) | Some(MethodKind::IsNone) | Some(MethodKind::ResIsOk) | Some(MethodKind::ResIsErr) | Some(MethodKind::FloatIsNan(_)) | Some(MethodKind::FloatIsFinite(_)) => rm,
            Some(MethodKind::CopyFrom) => {
                self.write(recv, all, e.span);
                0
            }
            // 表へ置く値: 要素の型が #[secret] でない表へ秘密を置くと外へ出る / a value stored into a table: putting a secret
            // into a table whose element type is not #[secret] lets it out
            Some(MethodKind::ArenaAlloc(a)) => {
                if self.concrete(all) && !is_secret_ty(self.s, &self.s.t.arenas[a].elem) {
                    self.f3307(e.span, "関数の外の場所（アリーナのスロット）への書き込み", "a write to a place outside the function (an arena slot)");
                }
                0
            }
            Some(MethodKind::ChanSend(_)) => {
                if self.concrete(all) {
                    self.f3307(e.span, "チャネルで別のタスク・コアへ送る", "sending it over a channel to another task or core");
                }
                0
            }
            Some(MethodKind::MmioPut(_)) | Some(MethodKind::MmioFill(_)) | Some(MethodKind::MmioFillRect(_)) | Some(MethodKind::DmaLend(_)) | Some(MethodKind::GpuDispatch(_)) => {
                if self.concrete(all) {
                    self.f3307(e.span, "装置（MMIO・DMA・GPU）への受け渡し", "handing it to a device (MMIO, DMA, GPU)");
                }
                0
            }
            // QPU へ渡す値（ゲートの角度・回路の番号・ショット数）: 装置へ出る / values handed to a QPU (gate angles, circuit
            // numbers, shot counts) leave for a device
            Some(MethodKind::QpuGate(..)) | Some(MethodKind::QpuGateAt(..)) | Some(MethodKind::QpuDispatch(_)) | Some(MethodKind::AccelElem(..)) | Some(MethodKind::OptHomodyne(_)) | Some(MethodKind::SpeDispatch(..)) => {
                if self.concrete(all) {
                    self.f3307(e.span, "QPU（量子ゲートの角度・回路の実行）への受け渡し", "handing it to a QPU (a gate angle or a circuit run)");
                }
                0
            }
            _ => 0,
        }
    }
}

/// 解析の本体: 診断を s.diags へ足し、結果を s.crypto へ置く / the analysis: adds diagnostics to s.diags and puts the
/// results in s.crypto
pub fn analyze(s: &mut Sema) {
    if !crypto_mode(s) {
        return;
    }
    let (diags, info) = compute(s);
    s.diags.extend(diags);
    s.crypto = Some(info);
}

fn compute(s: &Sema) -> (Vec<Diag>, SecretInfo) {
    let n = s.t.fns.len();
    let live: Vec<bool> = (0..n)
        .map(|fi| {
            let f = &s.t.fns[fi];
            s.fn_ok.get(fi).copied().unwrap_or(false) && f.asm.is_none() && f.extern_c != Some(false) && !f.stub && matches!(s.prog.items.get(f.item), Some(Item::Fn(_)))
        })
        .collect();
    let lays: Vec<Vec<(usize, u16)>> = (0..n).map(|fi| layout(s, fi)).collect();
    // 1. 要約（変わらなくなるまで） / 1. summaries (until nothing changes)
    let mut sums: Vec<Sum> = vec![Sum::default(); n];
    let mut rounds = 0;
    loop {
        rounds += 1;
        let mut changed = false;
        for fi in 0..n {
            if !live[fi] {
                continue;
            }
            let ns = {
                let fa = run_fn(s, fi, &sums, &lays, None);
                let mut out: Vec<((usize, u16), u64)> = fa.out.iter().map(|(k, v)| (*k, *v)).collect();
                out.sort();
                Sum { ret: fa.ret, out }
            };
            if ns != sums[fi] {
                sums[fi] = ns;
                changed = true;
            }
        }
        if !changed || rounds > 64 {
            break;
        }
    }
    // 2. 秘密の引数のビット（どこかの呼び出しで秘密が渡されたもの） / 2. secret parameter bits (those some call passes a secret to)
    let mut smask: Vec<u64> = vec![0u64; n];
    for fi in 0..n {
        // 型で秘密の引数（#[secret] の構造体） / parameters secret by type (#[secret] structs)
        for (bit, (k, _)) in lays[fi].iter().enumerate() {
            if is_secret_ty(s, &s.t.fns[fi].params[*k].ty) {
                smask[fi] |= 1u64 << bit;
            }
        }
    }
    let calls: Vec<Vec<(Vec<usize>, Vec<u64>)>> = (0..n).map(|fi| if live[fi] { run_fn(s, fi, &sums, &lays, None).calls } else { Vec::new() }).collect();
    loop {
        let mut changed = false;
        for fi in 0..n {
            let sm = smask[fi];
            for (cands, ls) in &calls[fi] {
                for (bit, m) in ls.iter().enumerate() {
                    let sec = m & INT != 0 || m & sm & !INT != 0;
                    if sec && bit < PBITS {
                        for &g in cands {
                            if smask[g] & (1u64 << bit) == 0 {
                                smask[g] |= 1u64 << bit;
                                changed = true;
                            }
                        }
                    }
                }
            }
        }
        if !changed {
            break;
        }
    }
    // 3. 検査と結果 / 3. checks and results
    let mut info = SecretInfo { binds: HashSet::new(), ct_cmp: HashSet::new(), fns: vec![false; n], scrub: HashMap::new(), noinline: HashSet::new() };
    let mut diags = Vec::new();
    for fi in 0..n {
        if !live[fi] {
            continue;
        }
        let fa = run_fn(s, fi, &sums, &lays, Some(smask[fi]));
        let sm = smask[fi];
        let conc = |m: u64| m & INT != 0 || m & sm & !INT != 0;
        for (b, v) in &fa.env {
            if v.iter().any(|m| conc(*m)) {
                info.binds.insert(*b);
                info.fns[fi] = true;
            }
        }
        for (b, (t, _)) in &fa.alias {
            if info.binds.contains(t) {
                info.binds.insert(*b);
            }
        }
        info.ct_cmp.extend(fa.ct_cmp.iter().copied());
        diags.extend(fa.diags);
    }
    scrub_plan(s, &live, &mut info);
    (diags, info)
}

/// 4. スタックの掃除の計画: crypto:: の外の関数が、秘密を扱う（自分か呼び先が秘密の束縛を持つ）crypto:: の関数を呼ぶ
///    とき、その関数の出口で、呼び先が使いうるスタック（フレームの見積もりの和の最大）を自分の下で 0 に消す。C の
///    コンパイラが退避した秘密の一時値（レジスタの退避先）も、ライブラリのフレームごと消える
/// 4. the stack-scrub plan: when a function outside crypto:: calls a secret-handling crypto:: function (it or something it
///    calls holds secret bindings), the caller zeroes, on its exits, the stack the callee may use (the largest sum of frame
///    estimates) below itself. Secret temporaries the C compiler spilled (register save slots) vanish with the library
///    frames
fn scrub_plan(s: &Sema, live: &[bool], info: &mut SecretInfo) {
    let n = s.t.fns.len();
    // いまのファイルが crypto:: のモジュールそのものなら、全体がライブラリで境界はない / when this file is a crypto::
    // module itself, the whole program is library code and there is no boundary
    if s.crypto_spans.iter().any(|&(lo, hi)| lo == 0 && hi == u32::MAX) {
        return;
    }
    // crypto:: のモジュールの関数は名前で見分ける（モジュールの取り込みが付ける接頭辞 crypto_<名前>__。厳格形
    // --emit-strict-fascon に書き出した 1 つのファイルでも同じ名前なので、往復しても同じ C になる）
    // functions of crypto:: modules are told by name (the prefix crypto_<name>__ the module import adds; the strict form
    // written by --emit-strict-fascon keeps the same names in one file, so the round trip gives the same C)
    let in_crypto = |fi: usize| {
        let nm = &s.t.fns[fi].name;
        nm.starts_with("crypto_") && nm.contains("__")
    };
    // 秘密を扱う関数（呼び先をたどって） / secret-handling functions (following callees)
    let mut touches = info.fns.clone();
    loop {
        let mut changed = false;
        for fi in 0..n {
            if !touches[fi] && s.t.fns[fi].callees.iter().any(|&g| g < n && touches[g]) {
                touches[fi] = true;
                changed = true;
            }
        }
        if !changed {
            break;
        }
    }
    // フレームの見積もり: 宣言がその関数の中にあるローカル・引数の大きさの和 + 128 バイト / frame estimates: the sizes of
    // the locals and parameters declared inside the function + 128 bytes
    let mut order: Vec<usize> = (0..n).collect();
    order.sort_by_key(|&fi| s.t.fns[fi].span.lo);
    let mut frame = vec![128u64; n];
    for l in s.locals.iter().flatten() {
        let at = l.span.lo;
        let k = order.partition_point(|&fi| s.t.fns[fi].span.lo <= at);
        if k > 0 {
            let fi = order[k - 1];
            if at < s.t.fns[fi].span.hi {
                frame[fi] = frame[fi].saturating_add(ty_bytes(s, &l.ty, 0).max(8));
            }
        }
    }
    // 深さ = 自分のフレーム + 呼び先の深さの最大（再帰は打ち切る） / depth = own frame + the deepest callee (recursion is cut)
    let mut depth: Vec<Option<u64>> = vec![None; n];
    fn dfs(fi: usize, s: &Sema, frame: &[u64], depth: &mut Vec<Option<u64>>, on: &mut Vec<bool>) -> u64 {
        if let Some(d) = depth[fi] {
            return d;
        }
        if on[fi] {
            return frame[fi];
        }
        on[fi] = true;
        let mut m = 0u64;
        for &g in &s.t.fns[fi].callees {
            if g < frame.len() {
                m = m.max(dfs(g, s, frame, depth, on));
            }
        }
        on[fi] = false;
        let d = frame[fi].saturating_add(m);
        depth[fi] = Some(d);
        d
    }
    let mut on = vec![false; n];
    for fi in 0..n {
        if !live[fi] || in_crypto(fi) {
            continue;
        }
        for &g in &s.t.fns[fi].callees {
            if g < n && in_crypto(g) && touches[g] {
                let d = dfs(g, s, &frame, &mut depth, &mut on);
                let e = info.scrub.entry(fi).or_insert(0);
                *e = (*e).max(d);
                info.noinline.insert(g);
            }
        }
    }
}

/// 1 つの関数を、印が変わらなくなるまで歩く / walk one function until its marks stop changing
fn run_fn<'a, 'p>(s: &'a Sema<'p>, fi: usize, sums: &'a [Sum], lays: &'a [Vec<(usize, u16)>], check: Option<u64>) -> Fa<'a, 'p> {
    let f = &s.t.fns[fi];
    let mut fa = Fa::new(s, fi, sums, lays);
    let Some(Item::Fn(fd)) = s.prog.items.get(f.item) else { return fa };
    let mut guard = 0;
    loop {
        fa.changed = false;
        fa.calls.clear();
        let t = fa.block(&fd.body);
        let sp = fd.body.tail.as_ref().map_or(fd.body.span, |x| x.span);
        fa.ret_mark(t, sp);
        guard += 1;
        if !fa.changed || guard > 32 {
            break;
        }
    }
    if let Some(sm) = check {
        // 検査の段: 変わらなくなった印の上でもう 1 回歩き、診断を集める / the check stage: one more walk over the settled marks,
        // collecting diagnostics
        fa.check = Some(sm);
        fa.diags.clear();
        fa.seen.clear();
        fa.ct_cmp.clear();
        fa.calls.clear();
        let t = fa.block(&fd.body);
        if let Some(x) = &fd.body.tail {
            fa.ret_mark(t, x.span);
        }
    }
    fa
}
