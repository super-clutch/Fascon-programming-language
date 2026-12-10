//! `seq`（2026-12）: コンパイル時の番号のステップで実行の順序を書く順次構文。async / await の、決定論的でオーバーヘッドの
//! ない代わり（ヒープ・ライフタイム注釈・ジェネリクス・クロージャを使わない）。
//!
//!   seq drive_job(j: &mut Job) -> bool {
//!       0 => { if let Some(b) = j.buf.take() { net.lend(b); next(1); } }
//!       1 => { if let Some(b) = net.reclaim(0) { j.buf = Some(b); next(2); } }
//!       2 => { done(); }
//!   }
//!
//! 最初の引数が状態を持つ: `st: &mut u8 | u16 | u32`（状態は `*st`）、構造体への `&mut`（`#[seq_state(名前)]` で指定した
//! フィールド、なければ `step`、なければ先頭のフィールド）、その構造体の表の `Id<表>`（状態は `表[id].step`。完全列化の列に
//! なれる）。構文解析の終わりに、ふつうの関数
//!
//!   fn drive_job(j: &mut Job) -> bool {
//!       match j.step { 0u8 => { ..; { j.step = 1u8; return false; }; false } .. 255u8 => true, _ => false }
//!   }
//!
//! へ脱糖衣する（`next(K)` = 状態を K にして false で戻る、`done()` = 完了の状態（型の最大値）にして true で戻る、どれも
//! 呼ばずにステップの終わりまで来たら同じステップのまま false）。ふつうの関数なので、効果は全ステップの和、出口の後始末・
//! ラッチ・コミット点・F0515・F2603・`fascon stack` は今までの規則がそのまま効く。C ではこの match を switch の飛び先の表に
//! し、`_`（どのステップでも完了でもない状態: ビットの反転・初期化忘れ）はパニック 0x0017 で止める。
//! 検査: F2910（形）・F2911（同じ番号）・F2912（行き先のない next）・F2913（ステップ 0 から届かない: 警告）・F2914（done に
//! 届かない）。
//!
//! `seq` (December 2026): a sequential construct whose order is written with compile-time step numbers; a deterministic,
//! zero-overhead alternative to async / await (no heap, lifetime annotations, generics or closures). The first parameter
//! holds the state: `st: &mut u8 | u16 | u32` (the state is `*st`), `&mut` of a struct (the field named by
//! `#[seq_state(name)]`, else `step`, else the first field), or `Id<table>` of a table of such structs (the state is
//! `table[id].step`, which can become a True-SoA column). At the end of parsing it is desugared into the ordinary function
//! above: `next(K)` sets the state to K and returns false, `done()` sets the done state (the largest value of the type) and
//! returns true, and reaching the end of a step without either stays in that step and returns false. Being an ordinary
//! function, its effect is the union of all steps, and the clean-up at exits, the latch, commit points, F0515, F2603 and
//! `fascon stack` keep their rules. In C the match becomes a switch jump table, and `_` (a state that is neither a step nor
//! done: a flipped bit, a missing initialization) stops with panic 0x0017. Checks: F2910 (shape), F2911 (the same number
//! twice), F2912 (next without a target), F2913 (unreachable from step 0: warning), F2914 (done never reached).

use super::*;
use crate::lexer::IntTy;
use std::collections::{HashMap, HashSet, VecDeque};

/// 読んだままの `seq` / a `seq` as read
pub(super) struct SeqRaw {
    pub name: String,
    pub name_span: Span,
    pub span: Span,
    pub ret: Option<TypeExpr>,
    pub arms: Vec<SeqArm>,
}

/// `番号 => { .. }`
pub(super) struct SeqArm {
    pub label: Expr,
    pub body: Block,
}

/// 状態の場所 / where the state lives
#[derive(Clone)]
enum Place {
    /// `st: &mut u8` → `st`（参照は自動で辿る） / references are followed automatically
    Direct(String),
    /// `j: &mut Job` → `j.step`
    Field(String, String),
    /// `id: Id<jobs>` → `jobs[id].step`
    Arena(String, String, String),
}

impl Place {
    fn text(&self) -> String {
        match self {
            Place::Direct(p) => format!("*{}", p),
            Place::Field(p, f) => format!("{}.{}", p, f),
            Place::Arena(a, p, f) => format!("{}[{}].{}", a, p, f),
        }
    }
}

fn int_ty_of(t: &TypeExpr) -> Option<IntTy> {
    match t {
        TypeExpr::Path { name, args, .. } if args.is_empty() => match name.as_str() {
            "u8" => Some(IntTy::U8),
            "u16" => Some(IntTy::U16),
            "u32" => Some(IntTy::U32),
            _ => None,
        },
        _ => None,
    }
}

/// 状態の型の最大値（完了の状態） / the largest value of the state type (the done state)
pub fn seq_done_value(t: IntTy) -> u128 {
    match t {
        IntTy::U8 => 0xFF,
        IntTy::U16 => 0xFFFF,
        _ => 0xFFFF_FFFF,
    }
}

/// 状態の型の名前 / the name of the state type
pub fn seq_ty_name(t: IntTy) -> &'static str {
    match t {
        IntTy::U8 => "u8",
        IntTy::U16 => "u16",
        _ => "u32",
    }
}

/// 書き換えの途中の情報 / the state of a rewrite
struct Cx<'s> {
    place: Place,
    ty: IntTy,
    done: u128,
    statics: &'s HashMap<String, u128>,
    labels: &'s HashSet<u128>,
    step: u128,
    edges: Vec<(u128, u128)>,
    done_from: Vec<u128>,
    jumps: Vec<(ExprId, Option<u128>)>,
    /// 行き先の分からない next があった（到達の検査を省く） / a next had no usable target (skip the reachability checks)
    bad: bool,
    /// next の行き先に書いた static / statics written as next targets
    statics_used: Vec<String>,
    /// static の名前で書いた行き先（ブロックの式 → 名前） / targets written as a static (block → name)
    target_names: Vec<(ExprId, String)>,
}

impl<'a> Parser<'a> {
    /// `seq 名前(状態, ..) [-> bool] { 番号 => { .. } .. }`。中身は構文解析の終わりに lower_seqs が埋める
    /// the body is filled in by lower_seqs at the end of parsing
    pub(super) fn parse_seq(&mut self, attrs: Vec<Attr>) -> PResult<Item> {
        let start = self.bump().span; // seq
        let (name, name_span) = self.ident("seq の名前が必要です（`seq 名前(状態: &mut u8) -> bool { 0 => { .. } }`）", "a seq name is expected (`seq name(state: &mut u8) -> bool { 0 => { .. } }`)")?;
        let params = self.parse_param_list()?;
        let ret = if self.eat(&Tok::Arrow) { Some(self.parse_type()?) } else { None };
        self.expect(Tok::LBrace, "seq の本体の `{` が必要です（`0 => { .. }` のステップを並べる）", "`{` expected for the body of the seq (a list of steps `0 => { .. }`)")?;
        let mut arms = Vec::new();
        while self.peek() != &Tok::RBrace && self.peek() != &Tok::Eof {
            let saved = self.no_struct;
            self.no_struct = true;
            let label = self.parse_unary();
            self.no_struct = saved;
            let label = label?;
            self.expect(Tok::FatArrow, "ステップの番号の後に `=>` が必要です（`0 => { .. }`）", "`=>` expected after the step number (`0 => { .. }`)")?;
            if self.peek() != &Tok::LBrace {
                self.err_here("ステップの本体は `{ .. }` のブロックです", "the body of a step is a `{ .. }` block");
                return Err(());
            }
            let body = self.parse_block()?;
            arms.push(SeqArm { label, body });
            self.eat(&Tok::Comma);
        }
        let end = self.expect(Tok::RBrace, "`}` が必要です", "`}` expected")?;
        let span = start.to(end);
        self.seq_raw.push(SeqRaw { name: name.clone(), name_span, span, ret, arms });
        let bool_ty = TypeExpr::Path { name: "bool".to_string(), args: Vec::new(), span: name_span };
        Ok(Item::Fn(FnDef { name, name_span, params, ret: Some(bool_ty), body: Block { stmts: Vec::new(), tail: None, span }, is_async: false, attrs, span, kind: FnKind::Normal }))
    }

    /// ステップの番号・next の行き先の定数（リテラルか整数の static）: (値, 接尾辞) / a constant step number (a literal or an
    /// integer static): (value, suffix)
    fn seq_const(e: &Expr, statics: &HashMap<String, u128>) -> Option<(u128, Option<IntTy>)> {
        match &e.kind {
            ExprKind::Int(v, t) => Some((*v, *t)),
            ExprKind::Path(n) => statics.get(n).map(|v| (*v, None)),
            _ => None,
        }
    }

    fn seq_place_expr(&mut self, p: &Place, sp: Span) -> Expr {
        match p {
            Place::Direct(n) => self.new_expr(ExprKind::Path(n.clone()), sp),
            Place::Field(n, f) => {
                let b = self.new_expr(ExprKind::Path(n.clone()), sp);
                self.new_expr(ExprKind::Field(Box::new(b), f.clone(), sp), sp)
            }
            Place::Arena(a, n, f) => {
                let ar = self.new_expr(ExprKind::ArenaRef(a.clone()), sp);
                let i = self.new_expr(ExprKind::Path(n.clone()), sp);
                let ix = self.new_expr(ExprKind::Index(Box::new(ar), Box::new(i)), sp);
                self.new_expr(ExprKind::Field(Box::new(ix), f.clone(), sp), sp)
            }
        }
    }

    /// 構造体の中の状態のフィールド: `#[seq_state(名前)]` > `step` > 先頭 / the state field of a struct
    fn seq_pick_field(&mut self, fields: &[(String, TypeExpr)], want: &Option<(String, Span)>, sname: &str, sp: Span) -> Option<(String, IntTy)> {
        let pick = match want {
            Some((w, wsp)) => match fields.iter().find(|f| &f.0 == w) {
                Some(f) => f.clone(),
                None => {
                    self.diags.push(Diag::error("F2910", *wsp, format!("構造体 `{}` にフィールド `{}` はありません（`#[seq_state(..)]` に書いた状態のフィールド）", sname, w), format!("struct `{}` has no field `{}` (the state field named by `#[seq_state(..)]`)", sname, w)));
                    return None;
                }
            },
            None => match fields.iter().find(|f| f.0 == "step").or_else(|| fields.first()) {
                Some(f) => f.clone(),
                None => {
                    self.diags.push(Diag::error("F2910", sp, format!("構造体 `{}` に状態のフィールドがありません", sname), format!("struct `{}` has no state field", sname)).hint("`step: u8` のフィールドを足すか、`#[seq_state(名前)]` で状態のフィールドを指定します", "add a field `step: u8`, or name the state field with `#[seq_state(name)]`"));
                    return None;
                }
            },
        };
        match int_ty_of(&pick.1) {
            Some(t) => Some((pick.0, t)),
            None => {
                self.diags.push(
                    Diag::error("F2910", pick.1.span(), format!("seq の状態 `{}.{}` は u8 / u16 / u32 でなければなりません", sname, pick.0), format!("the seq state `{}.{}` must be u8 / u16 / u32", sname, pick.0))
                        .hint("状態は小さな符号なしの整数です（完了は型の最大値）。`step: u8` を先頭に置くか、`#[seq_state(名前)]` で整数のフィールドを指定します", "the state is a small unsigned integer (done is the largest value of the type); put `step: u8` first, or name an integer field with `#[seq_state(name)]`"),
                );
                None
            }
        }
    }

    /// 構文解析の終わり: seq をふつうの関数へ脱糖衣し、形・番号・行き先・到達を検査する
    /// the end of parsing: desugar every seq into an ordinary function and check its shape, numbers, targets and reachability
    pub(super) fn lower_seqs(&mut self, items: &mut Vec<Item>) -> (Vec<SeqInfo>, HashMap<ExprId, usize>, HashMap<ExprId, (usize, Option<u128>)>) {
        let raws = std::mem::take(&mut self.seq_raw);
        let mut infos: Vec<SeqInfo> = Vec::new();
        let mut matches: HashMap<ExprId, usize> = HashMap::new();
        let mut jumps: HashMap<ExprId, (usize, Option<u128>)> = HashMap::new();
        if raws.is_empty() {
            return (infos, matches, jumps);
        }
        let mut structs: HashMap<String, Vec<(String, TypeExpr)>> = HashMap::new();
        let mut arenas: HashMap<String, TypeExpr> = HashMap::new();
        let mut statics: HashMap<String, u128> = HashMap::new();
        for it in items.iter() {
            match it {
                Item::Struct(s) => {
                    structs.insert(s.name.clone(), s.fields.iter().map(|f| (f.name.clone(), f.ty.clone())).collect());
                }
                Item::Arena(a) => {
                    arenas.insert(a.name.clone(), a.elem.clone());
                }
                Item::Static(s) => {
                    if let ExprKind::Int(v, _) = s.value.kind {
                        statics.insert(s.name.clone(), v);
                    }
                }
                _ => {}
            }
        }
        for raw in raws {
            let Some(pos) = items.iter().position(|it| matches!(it, Item::Fn(f) if f.name_span == raw.name_span)) else { continue };
            let (params, attrs) = match &items[pos] {
                Item::Fn(f) => (f.params.clone(), f.attrs.clone()),
                _ => continue,
            };
            let want: Option<(String, Span)> = attrs.iter().find(|a| a.name == "seq_state").map(|a| (a.ident_arg.clone().unwrap_or_default(), a.span));
            let shape_hint = (
                "最初の引数が状態です: `st: &mut u8`（u16 / u32 も）、状態のフィールドを持つ構造体への `&mut`（`j: &mut Job`）、その構造体の表の `Id<表>`（`id: Id<jobs>`）",
                "the first parameter is the state: `st: &mut u8` (or u16 / u32), `&mut` of a struct with a state field (`j: &mut Job`), or `Id<table>` of a table of such structs (`id: Id<jobs>`)",
            );
            // 1. 状態 / the state
            let mut state: Option<(Place, IntTy)> = None;
            match params.first() {
                None => {
                    self.diags.push(Diag::error("F2910", raw.name_span, format!("seq `{}` に状態の引数がありません", raw.name), format!("seq `{}` has no state parameter", raw.name)).hint(shape_hint.0, shape_hint.1));
                }
                Some(p) => match &p.ty {
                    TypeExpr::Ref { mutable: true, inner, .. } => {
                        if let Some(t) = int_ty_of(inner) {
                            state = Some((Place::Direct(p.name.clone()), t));
                        } else if let TypeExpr::Path { name: sn, args, .. } = &**inner {
                            match structs.get(sn).cloned() {
                                Some(fields) if args.is_empty() => {
                                    if let Some((f, t)) = self.seq_pick_field(&fields, &want, sn, p.span) {
                                        state = Some((Place::Field(p.name.clone(), f), t));
                                    }
                                }
                                _ => self.diags.push(Diag::error("F2910", p.ty.span(), format!("seq `{}` の状態 `{}` の型が状態になりません", raw.name, p.name), format!("the state `{}` of seq `{}` has a type that cannot hold a state", p.name, raw.name)).hint(shape_hint.0, shape_hint.1)),
                            }
                        } else {
                            self.diags.push(Diag::error("F2910", p.ty.span(), format!("seq `{}` の状態 `{}` の型が状態になりません", raw.name, p.name), format!("the state `{}` of seq `{}` has a type that cannot hold a state", p.name, raw.name)).hint(shape_hint.0, shape_hint.1));
                        }
                    }
                    TypeExpr::Ref { mutable: false, .. } => {
                        self.diags.push(
                            Diag::error("F2910", p.ty.span(), format!("seq `{}` の状態 `{}` は `&mut` で受けます（`next` が書き換える）", raw.name, p.name), format!("the state `{}` of seq `{}` is taken by `&mut` (`next` writes it)", p.name, raw.name))
                                .hint(shape_hint.0, shape_hint.1),
                        );
                    }
                    TypeExpr::Path { name, args, .. } if name == "Id" && args.len() == 1 => {
                        let an = match &args[0] {
                            GenericArg::Arena(a, _) => Some(a.clone()),
                            GenericArg::Type(TypeExpr::Path { name, args, .. }) if args.is_empty() => Some(name.clone()),
                            _ => None,
                        };
                        let elem = an.as_ref().and_then(|a| arenas.get(a)).cloned();
                        match (an, elem) {
                            (Some(a), Some(TypeExpr::Path { name: sn, args: eargs, .. })) if eargs.is_empty() && structs.contains_key(&sn) => {
                                let fields = structs.get(&sn).cloned().unwrap_or_default();
                                if let Some((f, t)) = self.seq_pick_field(&fields, &want, &sn, p.span) {
                                    state = Some((Place::Arena(a, p.name.clone(), f), t));
                                }
                            }
                            _ => self.diags.push(Diag::error("F2910", p.ty.span(), format!("seq `{}` の状態 `{}`: `Id<..>` の表の要素が構造体ではありません", raw.name, p.name), format!("the state `{}` of seq `{}`: the table of the `Id<..>` does not hold structs", p.name, raw.name)).hint(shape_hint.0, shape_hint.1)),
                        }
                    }
                    _ => {
                        self.diags.push(
                            Diag::error("F2910", p.ty.span(), format!("seq `{}` の最初の引数 `{}` が状態になりません", raw.name, p.name), format!("the first parameter `{}` of seq `{}` cannot hold the state", p.name, raw.name))
                                .hint(shape_hint.0, shape_hint.1),
                        );
                    }
                },
            }
            // 2. 戻り値は bool（true = 完了） / the result is bool (true = done)
            if let Some(r) = &raw.ret {
                if !matches!(r, TypeExpr::Path { name, args, .. } if name == "bool" && args.is_empty()) {
                    self.diags.push(Diag::error("F2910", r.span(), format!("seq `{}` の戻り値は bool です（true = 完了、false = まだ）", raw.name), format!("a seq returns bool (true = done, false = not yet): `{}`", raw.name)).hint("`-> bool` と書くか、省きます", "write `-> bool`, or leave it out"));
                }
            }
            let Some((place, ty)) = state else {
                // 形が決まらない: 本体は false だけにして、ほかの検査を続ける / no shape: the body is just false
                let sp = raw.span;
                let f = self.new_expr(ExprKind::Bool(false), sp);
                if let Item::Fn(fd) = &mut items[pos] {
                    fd.body = Block { stmts: Vec::new(), tail: Some(Box::new(f)), span: sp };
                }
                continue;
            };
            let done = seq_done_value(ty);
            // 3. ステップの番号 / step numbers
            let mut steps: Vec<(u128, Span)> = Vec::new();
            let mut seen: HashMap<u128, Span> = HashMap::new();
            let mut arm_steps: Vec<Option<u128>> = Vec::new();
            let label_statics: Vec<String> = raw.arms.iter().filter_map(|a| if let ExprKind::Path(n) = &a.label.kind { statics.contains_key(n).then(|| n.clone()) } else { None }).collect();
            let label_names: Vec<(u128, String)> = raw.arms.iter().filter_map(|a| if let ExprKind::Path(n) = &a.label.kind { statics.get(n).map(|v| (*v, n.clone())) } else { None }).collect();
            for arm in &raw.arms {
                let sp = arm.label.span;
                let v = match Self::seq_const(&arm.label, &statics) {
                    Some((v, sfx)) => {
                        if let Some(s) = sfx.filter(|s| *s != ty) {
                            self.diags.push(Diag::error("F2910", sp, format!("ステップの番号の型 {} が状態の型 {} と違います", seq_ty_name_any(s), seq_ty_name(ty)), format!("the step number has type {} but the state is {}", seq_ty_name_any(s), seq_ty_name(ty))));
                            None
                        } else if v >= done {
                            self.diags.push(
                                Diag::error("F2910", sp, format!("ステップ {} は {} の状態に入りません（{} は完了の状態）", v, seq_ty_name(ty), done), format!("step {} does not fit a {} state ({} is the done state)", v, seq_ty_name(ty), done))
                                    .hint("番号を小さくするか、状態を u16 / u32 にします", "use a smaller number, or make the state u16 / u32"),
                            );
                            None
                        } else if let Some(prev) = seen.get(&v) {
                            self.diags.push(Diag::error("F2911", sp, format!("ステップ {} が 2 回あります", v), format!("step {} appears twice", v)).note(*prev, "最初のステップ", "the first one").hint("番号を付け直します（1 つの番号に 1 つのステップ）", "renumber the steps (one step per number)"));
                            None
                        } else {
                            seen.insert(v, sp);
                            steps.push((v, sp));
                            Some(v)
                        }
                    }
                    None => {
                        self.diags.push(
                            Diag::error("F2910", sp, "ステップの番号はコンパイル時の 0 以上の整数です（リテラルか整数の static）", "a step number is a compile-time non-negative integer (a literal or an integer static)")
                                .hint("`0 => { .. }`、`1 => { .. }` のように書きます", "write `0 => { .. }`, `1 => { .. }` and so on"),
                        );
                        None
                    }
                };
                arm_steps.push(v);
            }
            if !raw.arms.is_empty() && !seen.contains_key(&0) && steps.len() == arm_steps.iter().filter(|x| x.is_some()).count() {
                self.diags.push(Diag::error("F2910", raw.name_span, format!("seq `{}` にステップ 0（最初の状態）がありません", raw.name), format!("seq `{}` has no step 0 (the initial state)", raw.name)).hint("状態は 0 から始まります。最初のステップを `0 => { .. }` にします", "the state starts at 0; make the first step `0 => { .. }`"));
            }
            if raw.arms.is_empty() {
                self.diags.push(Diag::error("F2910", raw.name_span, format!("seq `{}` にステップがありません", raw.name), format!("seq `{}` has no steps", raw.name)).hint("`0 => { .. done(); }` のようにステップを書きます", "write steps such as `0 => { ..; done(); }`"));
            }
            let labels: HashSet<u128> = seen.keys().copied().collect();
            // 4. 本体: match 状態 { K => { ..; false } .., 完了 => true, _ => false } / the body
            let seq_index = infos.len();
            let scrut = self.seq_place_expr(&place, raw.name_span);
            let mut arms: Vec<Arm> = Vec::new();
            let mut cx = Cx { place: place.clone(), ty, done, statics: &statics, labels: &labels, step: 0, edges: Vec::new(), done_from: Vec::new(), jumps: Vec::new(), bad: false, statics_used: Vec::new(), target_names: Vec::new() };
            for (arm, v) in raw.arms.into_iter().zip(arm_steps.iter()) {
                let Some(v) = *v else { continue };
                let mut b = arm.body;
                cx.step = v;
                self.seq_rewrite_block(&mut b, &mut cx);
                // 末尾の式は文にして、ステップの終わりは false（同じステップのまま） / the tail becomes a statement; the end of
                // a step is false (stay in the step)
                if let Some(t) = b.tail.take() {
                    b.stmts.push(Stmt::Expr(*t));
                }
                let bsp = b.span;
                let f = self.new_expr(ExprKind::Bool(false), bsp);
                b.tail = Some(Box::new(f));
                let body = self.new_expr(ExprKind::Block(b), bsp);
                arms.push(Arm { pat: Pattern::Int(v as i128, arm.label.span), body, span: arm.label.span.to(bsp) });
            }
            let sp = raw.name_span;
            let t = self.new_expr(ExprKind::Bool(true), sp);
            arms.push(Arm { pat: Pattern::Int(done as i128, sp), body: t, span: sp });
            let f = self.new_expr(ExprKind::Bool(false), sp);
            arms.push(Arm { pat: Pattern::Wild(sp), body: f, span: sp });
            let m = self.new_expr(ExprKind::Match { scrut: Box::new(scrut), arms }, raw.span);
            let match_id = m.id;
            let Cx { edges, done_from, jumps: js, bad, statics_used: cx_statics, target_names, .. } = cx;
            // 番号か行き先に誤りがあれば、遷移の図が欠けているので到達の検査（F2913 / F2914）は省く
            // with a wrong number or target the transition graph is incomplete, so the reachability checks are skipped
            let label_error = arm_steps.iter().any(|x| x.is_none()) || bad;
            if let Item::Fn(fd) = &mut items[pos] {
                fd.body = Block { stmts: Vec::new(), tail: Some(Box::new(m)), span: raw.span };
            }
            // 5. 到達: ステップ 0 から幅優先で、done へ届くか / reachability: breadth-first from step 0, and whether done is
            // reached
            let mut reach: HashSet<u128> = HashSet::new();
            let mut unreachable: Vec<u128> = Vec::new();
            if labels.contains(&0) && !label_error {
                let mut q: VecDeque<u128> = VecDeque::new();
                reach.insert(0);
                q.push_back(0);
                while let Some(s) = q.pop_front() {
                    for &(a, b) in &edges {
                        if a == s && labels.contains(&b) && reach.insert(b) {
                            q.push_back(b);
                        }
                    }
                }
                for &(v, sp) in &steps {
                    if !reach.contains(&v) {
                        unreachable.push(v);
                        self.diags.push(
                            Diag::warning("F2913", sp, format!("ステップ {} にはステップ 0 から届きません（どの next もここへ来ない）", v), format!("step {} is never reached from step 0 (no next leads here)", v))
                                .hint("要らないなら消し、要るならどこかのステップで `next(番号)` を呼びます", "remove it if unused, or call `next(number)` from some step"),
                        );
                    }
                }
                if !done_from.iter().any(|d| reach.contains(d)) {
                    let (ja, en) = if done_from.is_empty() {
                        (format!("seq `{}` はどのステップでも `done()` を呼びません（終わらない）", raw.name), format!("seq `{}` never calls `done()` in any step (it never finishes)", raw.name))
                    } else {
                        (format!("seq `{}` はステップ 0 から `done()` のステップへ届きません（終わらない）", raw.name), format!("seq `{}` never reaches a step that calls `done()` from step 0 (it never finishes)", raw.name))
                    };
                    let mut d = Diag::error("F2914", raw.name_span, ja, en).hint("最後のステップで `done();` を呼び、そこへ `next(番号)` でつなぎます", "call `done();` in the last step and lead there with `next(number)`");
                    for &dv in &done_from {
                        if let Some((_, dsp)) = steps.iter().find(|x| x.0 == dv) {
                            d = d.note(*dsp, format!("ステップ {} は done() を呼ぶが、0 から届かない", dv), format!("step {} calls done() but is not reached from 0", dv));
                        }
                    }
                    self.diags.push(d);
                }
            }
            for (id, tgt) in js {
                jumps.insert(id, (seq_index, tgt));
            }
            matches.insert(match_id, seq_index);
            let mut e2 = edges.clone();
            e2.sort_unstable();
            e2.dedup();
            let mut df = done_from.clone();
            df.sort_unstable();
            df.dedup();
            let mut used: Vec<String> = label_statics;
            used.extend(cx_statics);
            used.sort();
            used.dedup();
            infos.push(SeqInfo { name: raw.name.clone(), name_span: raw.name_span, span: raw.span, state_text: place.text(), state_ty: ty, done, steps, edges: e2, done_from: df, unreachable, match_id, statics: used, label_names, target_names });
        }
        (infos, matches, jumps)
    }

    fn seq_rewrite_block(&mut self, b: &mut Block, cx: &mut Cx) {
        for st in b.stmts.iter_mut() {
            match st {
                Stmt::Let(l) => {
                    if let Some(i) = l.init.as_mut() {
                        self.seq_rewrite(i, cx);
                    }
                }
                Stmt::Expr(e) => self.seq_rewrite(e, cx),
            }
        }
        if let Some(t) = b.tail.as_mut() {
            self.seq_rewrite(t, cx);
        }
    }

    /// `next(K)` → `{ 状態 = K; return false; }`、`done()` → `{ 状態 = 完了; return true; }` / the rewrite of next and done
    fn seq_rewrite(&mut self, e: &mut Expr, cx: &mut Cx) {
        if let ExprKind::Call { callee, args, .. } = &e.kind {
            if callee == "next" || callee == "done" {
                let sp = e.span;
                let target: Option<Option<u128>> = if callee == "done" {
                    if !args.is_empty() {
                        self.diags.push(Diag::error("F2910", sp, "`done()` は引数を取りません（完了の状態にして true で戻る）", "`done()` takes no argument (it sets the done state and returns true)"));
                    }
                    Some(None)
                } else if args.len() != 1 {
                    self.diags.push(Diag::error("F2912", sp, "`next(番号)` は行き先のステップの番号を 1 つ取ります", "`next(number)` takes one step number, the target"));
                    None
                } else {
                    if let ExprKind::Path(n) = &args[0].kind {
                        if cx.statics.contains_key(n) {
                            cx.statics_used.push(n.clone());
                            cx.target_names.push((e.id, n.clone()));
                        }
                    }
                    match Self::seq_const(&args[0], cx.statics) {
                        Some((k, _)) if cx.labels.contains(&k) => Some(Some(k)),
                        Some((k, _)) => {
                            let mut have: Vec<u128> = cx.labels.iter().copied().collect();
                            have.sort_unstable();
                            let list: Vec<String> = have.iter().map(|x| x.to_string()).collect();
                            self.diags.push(
                                Diag::error("F2912", args[0].span, format!("`next({})` の行き先のステップ {} がありません（ステップは {}）", k, k, list.join(", ")), format!("`next({})` leads to step {}, which does not exist (the steps are {})", k, k, list.join(", ")))
                                    .hint("あるステップの番号にするか、そのステップを足します", "use the number of an existing step, or add that step"),
                            );
                            None
                        }
                        None => {
                            self.diags.push(
                                Diag::error("F2912", args[0].span, "`next(..)` の行き先はコンパイル時の番号です（リテラルか整数の static）", "the target of `next(..)` is a compile-time number (a literal or an integer static)")
                                    .hint("行き先を実行時に選ぶなら、`if` で分けてそれぞれ `next(1)` / `next(2)` と書きます（遷移がコンパイル時に見えるので、到達と完了を検査できる）", "to choose at run time, branch with `if` and write `next(1)` / `next(2)` in the branches (the transitions stay visible at compile time, so reachability and completion are checked)"),
                            );
                            None
                        }
                    }
                };
                let Some(target) = target else {
                    // 行き先の分からない next は、状態を変えずに false で戻る（後で「next が見つからない」と重ねて言わない）
                    // a next without a usable target returns false without touching the state (no second error about a
                    // missing function next)
                    let rv = self.new_expr(ExprKind::Bool(false), sp);
                    let r = self.new_expr(ExprKind::Return(Some(Box::new(rv))), sp);
                    e.kind = ExprKind::Block(Block { stmts: vec![Stmt::Expr(r)], tail: None, span: sp });
                    cx.bad = true;
                    return;
                };
                let (val, ret) = match target {
                    Some(k) => {
                        cx.edges.push((cx.step, k));
                        (k, false)
                    }
                    None => {
                        cx.done_from.push(cx.step);
                        (cx.done, true)
                    }
                };
                let place = cx.place.clone();
                let lhs = self.seq_place_expr(&place, sp);
                let rhs = self.new_expr(ExprKind::Int(val, Some(cx.ty)), sp);
                let asg = self.new_expr(ExprKind::Assign { op: None, lhs: Box::new(lhs), rhs: Box::new(rhs) }, sp);
                let rv = self.new_expr(ExprKind::Bool(ret), sp);
                let r = self.new_expr(ExprKind::Return(Some(Box::new(rv))), sp);
                e.kind = ExprKind::Block(Block { stmts: vec![Stmt::Expr(asg), Stmt::Expr(r)], tail: None, span: sp });
                cx.jumps.push((e.id, target));
                return;
            }
        }
        match &mut e.kind {
            ExprKind::Int(..) | ExprKind::Float(..) | ExprKind::Bool(_) | ExprKind::Str(_) | ExprKind::Unit | ExprKind::Path(_) | ExprKind::ArenaRef(_) | ExprKind::Break | ExprKind::Continue | ExprKind::Unsupported(_) | ExprKind::OwnAlloc(_) => {}
            ExprKind::Call { args, .. } | ExprKind::TypeCall { args, .. } => {
                for a in args.iter_mut() {
                    self.seq_rewrite(a, cx);
                }
            }
            ExprKind::CallIndirect { callee, args } => {
                self.seq_rewrite(callee, cx);
                for a in args.iter_mut() {
                    self.seq_rewrite(a, cx);
                }
            }
            ExprKind::MethodCall { recv, args, .. } => {
                self.seq_rewrite(recv, cx);
                for a in args.iter_mut() {
                    self.seq_rewrite(a, cx);
                }
            }
            ExprKind::Field(b, _, _) | ExprKind::Own(b) | ExprKind::Unary(_, b) | ExprKind::Cast(b, _) | ExprKind::Ref { inner: b, .. } => self.seq_rewrite(b, cx),
            ExprKind::Index(a, b) | ExprKind::Binary(_, a, b) | ExprKind::ArrayRepeat(a, b) => {
                self.seq_rewrite(a, cx);
                self.seq_rewrite(b, cx);
            }
            ExprKind::Assign { lhs, rhs, .. } => {
                self.seq_rewrite(lhs, cx);
                self.seq_rewrite(rhs, cx);
            }
            ExprKind::StructLit { fields, .. } => {
                for f in fields.iter_mut() {
                    self.seq_rewrite(&mut f.2, cx);
                }
            }
            ExprKind::ArrayLit(xs) => {
                for x in xs.iter_mut() {
                    self.seq_rewrite(x, cx);
                }
            }
            ExprKind::If { cond, then, els } => {
                self.seq_rewrite(cond, cx);
                self.seq_rewrite_block(then, cx);
                if let Some(x) = els.as_mut() {
                    self.seq_rewrite(x, cx);
                }
            }
            ExprKind::IfLet { scrut, then, els, .. } => {
                self.seq_rewrite(scrut, cx);
                self.seq_rewrite_block(then, cx);
                if let Some(x) = els.as_mut() {
                    self.seq_rewrite(x, cx);
                }
            }
            ExprKind::Match { scrut, arms } => {
                self.seq_rewrite(scrut, cx);
                for a in arms.iter_mut() {
                    self.seq_rewrite(&mut a.body, cx);
                }
            }
            ExprKind::While { cond, body } => {
                self.seq_rewrite(cond, cx);
                self.seq_rewrite_block(body, cx);
            }
            ExprKind::Loop { body } => self.seq_rewrite_block(body, cx),
            ExprKind::For { iter, body, .. } => {
                if let ForIter::Range { lo, hi, .. } = iter {
                    self.seq_rewrite(lo, cx);
                    self.seq_rewrite(hi, cx);
                }
                self.seq_rewrite_block(body, cx);
            }
            ExprKind::Return(x) => {
                if let Some(x) = x.as_mut() {
                    self.seq_rewrite(x, cx);
                }
            }
            ExprKind::Block(b) | ExprKind::VolatileBypass(b) | ExprKind::Critical(b) | ExprKind::Atomic(b) | ExprKind::RcuRead(b) | ExprKind::CatchFault(b) => self.seq_rewrite_block(b, cx),
        }
    }
}

/// 番号の接尾辞の型の名前（違う型を報告するとき） / the name of a suffix type (for reporting a mismatch)
fn seq_ty_name_any(t: IntTy) -> &'static str {
    match t {
        IntTy::I8 => "i8",
        IntTy::I16 => "i16",
        IntTy::I32 => "i32",
        IntTy::I64 => "i64",
        IntTy::Isize => "isize",
        IntTy::U8 => "u8",
        IntTy::U16 => "u16",
        IntTy::U32 => "u32",
        IntTy::U64 => "u64",
        IntTy::Usize => "usize",
    }
}
