//! `--emit-cpp`（`// fascon-emit: cpp`）: 生成 C を C++17 / C++20 で読める形へ書き換える（2026-12）
//! `--emit-cpp` (`// fascon-emit: cpp`): rewrites the generated C into a form C++17 / C++20 compilers read (December 2026)
//!
//! C の生成の論理（codegen*.rs）には触れず、できあがった C11 のテキストを最後に 1 回だけ書き換える。`--emit-cpp` を付けない
//! ときはこのファイルの関数を一度も呼ばないので、既存の生成 C は 1 バイトも変わらない。書き換えは次の 9 種類だけ
//! （docs/CPP-INTEROP.ja.md の表と同じ）:
//! the C generation logic (codegen*.rs) is left alone: the finished C11 text is rewritten once, at the very end. Without
//! `--emit-cpp` nothing in this file is ever called, so existing generated C does not change by a single byte. There are
//! only nine kinds of rewrite (the same table as docs/CPP-INTEROP.md):
//!
//!   1. C11 のキーワード: `_Static_assert` / `_Alignof` / `_Alignas` / `_Thread_local` / `_Bool` / `restrict` → `static_assert` /
//!      `alignof` / `alignas` / `thread_local` / `bool` / `__restrict__`
//!      C11 keywords → their C++ spellings
//!   2. 複合リテラル `(T){ .. }` → 集約初期化 `T{ .. }`
//!      compound literals `(T){ .. }` → aggregate initialization `T{ .. }`
//!   3. 呼び出しの引数の `&(T){ .. }` → `f20_cxx_tmp(T{ .. })`（一時値は呼び出しが戻るまで生きる。受け手はその場で写す）
//!      `&(T){ .. }` in a call argument → `f20_cxx_tmp(T{ .. })` (the temporary lives until the call returns; the callee
//!      copies it on the spot)
//!   4. 指示付き初期化子で省いたメンバー → 宣言順に `.m = {}` を足す（C は省いたメンバーを黙って 0 にするが、C++ は警告する）。
//!      `{ 0 }` → `{}`（どちらも全部 0）
//!      members left out of a designated initializer → `.m = {}` added in declaration order (C zeroes them silently, C++
//!      warns); `{ 0 }` → `{}` (both mean all zero)
//!   5. ファイルの外から見える定義・宣言（static でない関数・表・取り込み） → `extern "C"`（C の BSP とそのままつながる。
//!      C++ の名前空間の const は内部結合なので、const の表も `extern "C"` で外部結合のまま）
//!      definitions and declarations visible outside the file (non-static functions, tables, imports) → `extern "C"` (they
//!      link with C BSPs as they are; a namespace-scope const has internal linkage in C++, so const tables keep external
//!      linkage through `extern "C"`)
//!   6. static const の前方宣言（C の仮定義。fascon-gc の型記述子など） → 無名の名前空間の `extern` 宣言と定義
//!      forward declarations of static consts (C tentative definitions; fascon-gc type descriptors and the like) → `extern`
//!      declarations and definitions in the unnamed namespace
//!   7. C++ だけのキーワードと同じ名前（`new`・`this`・`class` …）の識別子 → `名前_cxx`
//!      identifiers spelled like C++-only keywords (`new`, `this`, `class`, ...) → `name_cxx`
//!   8. 先頭の注釈の 1 行と、C としてコンパイルしたら止める `#error`
//!      one line in the leading comment, and an `#error` that stops a C compiler
//!   9. 配列の指示子 `[i] = v` → 添字の順の並び。`A | B` の B が A の検査付き算術の書く値を読む式 → A を先の文に
//!      array designators `[i] = v` → a list in index order; `A | B` where B reads what the checked arithmetic of A
//!      writes → A becomes an earlier statement
//!
//! 字句は C のまま読む（注釈・文字列・前処理の行はそのまま写す）。括弧が前処理の分岐をまたいで対応しないなど、書き換えを
//! 確かめられない形は Err にする（呼び出し側が F3602 にする）。
//! The text is read as C tokens (comments, strings and preprocessor lines are copied as they are). Shapes the rewrite cannot
//! verify, such as brackets that pair across preprocessor branches, give Err (the caller reports F3602).

use crate::diag::Lang;
use std::collections::{HashMap, HashSet};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum K {
    /// 識別子・キーワード / identifiers and keywords
    Id,
    /// 数・文字列・文字定数 / numbers, strings, character constants
    Lit,
    /// 記号 / punctuators
    P,
    /// 空白と注釈 / whitespace and comments
    Ws,
    /// 前処理の行（続きの行を含めて 1 つ） / a preprocessor line (continuations included)
    Pp,
}

#[derive(Clone, Debug)]
struct Tok {
    k: K,
    s: String,
}

/// 失わない字句解析（全部つなぐと元のテキスト） / a lossless lexer (joining every token gives the input back)
fn lex(src: &str) -> Vec<Tok> {
    let b = src.as_bytes();
    let n = b.len();
    let mut out: Vec<Tok> = Vec::new();
    let mut i = 0usize;
    let mut line_start = true;
    while i < n {
        let c = b[i];
        let start = i;
        // 前処理の行: 行頭（空白のあと）の # / a preprocessor line: # at the start of a line (after blanks)
        if line_start && c == b'#' {
            while i < n && b[i] != b'\n' {
                if b[i] == b'\\' && i + 1 < n && b[i + 1] == b'\n' {
                    i += 2;
                    continue;
                }
                if b[i] == b'/' && i + 1 < n && b[i + 1] == b'*' {
                    i += 2;
                    while i + 1 < n && !(b[i] == b'*' && b[i + 1] == b'/') {
                        i += 1;
                    }
                    i = (i + 2).min(n);
                    continue;
                }
                i += 1;
            }
            out.push(Tok { k: K::Pp, s: src[start..i].to_string() });
            continue;
        }
        if c == b' ' || c == b'\t' || c == b'\r' || c == b'\n' {
            while i < n && matches!(b[i], b' ' | b'\t' | b'\r' | b'\n') {
                if b[i] == b'\n' {
                    line_start = true;
                }
                i += 1;
            }
            out.push(Tok { k: K::Ws, s: src[start..i].to_string() });
            continue;
        }
        line_start = false;
        if c == b'/' && i + 1 < n && b[i + 1] == b'*' {
            i += 2;
            while i + 1 < n && !(b[i] == b'*' && b[i + 1] == b'/') {
                i += 1;
            }
            i = (i + 2).min(n);
            out.push(Tok { k: K::Ws, s: src[start..i].to_string() });
            continue;
        }
        if c == b'/' && i + 1 < n && b[i + 1] == b'/' {
            while i < n && b[i] != b'\n' {
                i += 1;
            }
            out.push(Tok { k: K::Ws, s: src[start..i].to_string() });
            continue;
        }
        if c == b'"' || c == b'\'' {
            i += 1;
            while i < n && b[i] != c {
                if b[i] == b'\\' {
                    i += 1;
                }
                i += 1;
            }
            i = (i + 1).min(n);
            out.push(Tok { k: K::Lit, s: src[start..i].to_string() });
            continue;
        }
        if c.is_ascii_alphabetic() || c == b'_' || c >= 0x80 {
            while i < n && (b[i].is_ascii_alphanumeric() || b[i] == b'_' || b[i] >= 0x80) {
                i += 1;
            }
            // u8"..", L'..' などの接頭辞つきの文字列 / prefixed strings such as u8".." and L'..'
            let w = &src[start..i];
            if i < n && (b[i] == b'"' || b[i] == b'\'') && matches!(w, "u8" | "u" | "U" | "L") {
                let q = b[i];
                i += 1;
                while i < n && b[i] != q {
                    if b[i] == b'\\' {
                        i += 1;
                    }
                    i += 1;
                }
                i = (i + 1).min(n);
                out.push(Tok { k: K::Lit, s: src[start..i].to_string() });
                continue;
            }
            out.push(Tok { k: K::Id, s: w.to_string() });
            continue;
        }
        if c.is_ascii_digit() || (c == b'.' && i + 1 < n && b[i + 1].is_ascii_digit()) {
            i += 1;
            while i < n {
                let d = b[i];
                if d.is_ascii_alphanumeric() || d == b'_' || d == b'.' {
                    i += 1;
                } else if (d == b'+' || d == b'-') && matches!(b[i - 1], b'e' | b'E' | b'p' | b'P') {
                    i += 1;
                } else {
                    break;
                }
            }
            out.push(Tok { k: K::Lit, s: src[start..i].to_string() });
            continue;
        }
        // 記号（長いものから） / punctuators (longest first)
        const P3: [&str; 3] = ["<<=", ">>=", "..."];
        const P2: [&str; 19] = ["->", "++", "--", "<<", ">>", "<=", ">=", "==", "!=", "&&", "||", "+=", "-=", "*=", "/=", "%=", "&=", "^=", "|="];
        let rest = &src[i..];
        let len = if P3.iter().any(|p| rest.starts_with(p)) {
            3
        } else if P2.iter().any(|p| rest.starts_with(p)) {
            2
        } else {
            1
        };
        // UTF-8 の途中で切らない（記号は ASCII だけ） / never split UTF-8 (punctuators are ASCII)
        let mut e = i + len;
        while e < n && !src.is_char_boundary(e) {
            e += 1;
        }
        i = e;
        out.push(Tok { k: K::P, s: src[start..i].to_string() });
    }
    out
}

/// C++ にあって C にないキーワード（C の生成物では識別子になりうる） / keywords of C++ that C lacks (they can be identifiers
/// in generated C). `bool`・`true`・`false`・`static_assert`・`alignas`・`alignof`・`thread_local` は C の側でも予約の綴りなので
/// 含めない / `bool`, `true`, `false`, `static_assert`, `alignas`, `alignof` and `thread_local` are reserved spellings on the
/// C side too and are not listed
const CXX_ONLY: &[&str] = &[
    "and", "and_eq", "bitand", "bitor", "catch", "char8_t", "class", "co_await", "co_return", "co_yield", "compl", "concept", "const_cast", "consteval", "constexpr", "constinit", "decltype", "delete", "dynamic_cast", "explicit", "export", "friend", "mutable", "namespace", "new", "noexcept", "not", "not_eq", "nullptr", "operator", "or", "or_eq", "private", "protected", "public", "reinterpret_cast", "requires", "static_cast", "template", "this", "throw", "try", "typeid", "typename", "using", "virtual", "xor", "xor_eq",
];

/// C11 の綴り → C++ の綴り / C11 spellings → C++ spellings
const KW_MAP: &[(&str, &str)] = &[("_Static_assert", "static_assert"), ("_Alignof", "alignof"), ("_Alignas", "alignas"), ("_Thread_local", "thread_local"), ("_Bool", "bool"), ("restrict", "__restrict__")];

/// C の宣言の始まりに来うる（型ではない）指定子 / specifiers (not types) that can start a C declaration
const SPECIFIERS: &[&str] = &["static", "const", "volatile", "inline", "extern", "register", "FASCON_MAYBE_UNUSED", "FASCON_NORETURN", "FASCON_CT_NOINLINE", "__inline__", "__extension__"];

/// 構造体の 1 メンバー（名前・基の型・配列か・ポインタか） / one struct member (name, base type, array or not, pointer or not)
#[derive(Clone, Debug)]
struct Member {
    name: String,
    base: String,
    array: bool,
    pointer: bool,
}

/// 初期化子の並びの型 / the type of an initializer list
#[derive(Clone, Debug)]
struct ListTy {
    name: String,
    array: bool,
}

struct Rw<'a> {
    t: Vec<Tok>,
    /// 意味のある字句（空白・注釈でない）の添字 / indices of significant tokens (not whitespace or comments)
    sig: Vec<usize>,
    /// sig の位置 → 対応する括弧の sig の位置 / sig position → sig position of the matching bracket
    pair: HashMap<usize, usize>,
    layouts: &'a HashMap<String, Vec<Member>>,
    /// 処理した `{` の sig の位置 / sig positions of `{` already handled
    done: HashSet<usize>,
}

impl<'a> Rw<'a> {
    fn s(&self, p: usize) -> &str {
        &self.t[self.sig[p]].s
    }
    fn k(&self, p: usize) -> K {
        self.t[self.sig[p]].k
    }
    fn set(&mut self, p: usize, v: String) {
        let i = self.sig[p];
        self.t[i].s = v;
    }
    fn prepend(&mut self, p: usize, v: &str) {
        let i = self.sig[p];
        self.t[i].s = format!("{}{}", v, self.t[i].s);
    }
    fn append(&mut self, p: usize, v: &str) {
        let i = self.sig[p];
        self.t[i].s.push_str(v);
    }

    /// 前処理の行を除いて括弧を対応させる / pair brackets, skipping preprocessor lines
    fn match_brackets(&mut self) -> Result<(), String> {
        let mut st: Vec<(usize, char)> = Vec::new();
        for p in 0..self.sig.len() {
            if self.k(p) != K::P {
                continue;
            }
            let c = self.s(p).chars().next().unwrap_or(' ');
            match c {
                '(' | '[' | '{' => st.push((p, c)),
                ')' | ']' | '}' => {
                    let want = match c {
                        ')' => '(',
                        ']' => '[',
                        _ => '{',
                    };
                    match st.pop() {
                        Some((q, o)) if o == want => {
                            self.pair.insert(q, p);
                            self.pair.insert(p, q);
                        }
                        _ => return Err(format!("unbalanced `{}` near `{}`", c, self.context(p))),
                    }
                }
                _ => {}
            }
        }
        if let Some((p, c)) = st.pop() {
            return Err(format!("unclosed `{}` near `{}`", c, self.context(p)));
        }
        Ok(())
    }

    /// sig の位置 a から b まで（両端を含む）の元のテキスト（空白・注釈も） / the text from sig position a to b (both
    /// included), whitespace and comments too
    fn text(&self, a: usize, b: usize) -> String {
        (self.sig[a]..=self.sig[b]).map(|i| self.t[i].s.as_str()).collect()
    }

    /// sig の位置 a から b まで（両端を含む）を 1 つのテキストに置き換える / replace sig positions a to b (both included)
    /// with one text
    fn replace_range(&mut self, a: usize, b: usize, v: String) {
        let (lo, hi) = (self.sig[a], self.sig[b]);
        for i in lo..=hi {
            self.t[i].s.clear();
        }
        self.t[lo].s = v;
    }

    fn context(&self, p: usize) -> String {
        let lo = p.saturating_sub(6);
        let hi = (p + 6).min(self.sig.len());
        (lo..hi).map(|q| self.s(q).to_string()).collect::<Vec<_>>().join(" ")
    }

    // ───── 1 と 7: キーワード / keywords ─────
    fn keywords(&mut self) {
        for p in 0..self.sig.len() {
            if self.k(p) != K::Id {
                continue;
            }
            // メンバーの名前（`.new` / `->new`）も同じ名前へ（構造体の宣言と同じに書き換わる） / member names (`.new` / `->new`)
            // get the same new name (the struct declaration is rewritten the same way)
            let w = self.s(p).to_string();
            if let Some((_, to)) = KW_MAP.iter().find(|(f, _)| *f == w) {
                self.set(p, to.to_string());
            } else if CXX_ONLY.contains(&w.as_str()) {
                self.set(p, format!("{}_cxx", w));
            }
        }
    }

    // ───── 9: 評価順 / evaluation order ─────
    /// `T v = A | B;` で、A の検査付き算術（`__builtin_*_overflow(.., &x)`）が書く x を B が読む → A を先に 1 つの文にする。
    /// `|` の左右は順序づけられないので、C++ の -Wsequence-point が警告する（C の出力はそのまま）
    /// `T v = A | B;` where B reads the x that the checked arithmetic of A (`__builtin_*_overflow(.., &x)`) writes → A becomes
    /// a statement of its own first. The operands of `|` are unsequenced, so C++'s -Wsequence-point warns (the C output is
    /// left as it is)
    fn sequence(&mut self) {
        let n = self.sig.len();
        let mut p = 0usize;
        while p + 1 < n {
            if !(self.s(p) == "=" && p >= 2 && self.k(p - 1) == K::Id && self.k(p - 2) == K::Id) {
                p += 1;
                continue;
            }
            // 文の終わり（同じ深さの `;`） / the end of the statement (`;` at the same depth)
            let mut q = p + 1;
            let mut bars: Vec<usize> = Vec::new();
            let mut semi = None;
            while q < n {
                let w = self.s(q).to_string();
                if self.k(q) == K::P && (w == "(" || w == "[" || w == "{") {
                    q = self.pair[&q] + 1;
                    continue;
                }
                if w == ";" {
                    semi = Some(q);
                    break;
                }
                if w == "|" {
                    bars.push(q);
                }
                if w == "}" || w == ")" {
                    break;
                }
                q += 1;
            }
            let Some(semi) = semi else {
                p += 1;
                continue;
            };
            if bars.len() != 1 {
                p = semi + 1;
                continue;
            }
            let bar = bars[0];
            let left = self.text(p + 1, bar - 1);
            if !(left.contains("__builtin_") && left.contains("_overflow(")) {
                p = semi + 1;
                continue;
            }
            let written: Vec<String> = (p + 1..bar).filter(|&r| self.s(r) == "&" && r + 1 < bar && self.k(r + 1) == K::Id && matches!(self.s(r - 1), "," | "(")).map(|r| self.s(r + 1).to_string()).collect();
            let reads = (bar + 1..semi).any(|r| self.k(r) == K::Id && written.iter().any(|w| w == self.s(r)));
            if !reads {
                p = semi + 1;
                continue;
            }
            // 宣言の始まり（前の `;` `{` `}` のあと） / the start of the declaration (after the previous `;`, `{` or `}`)
            let mut d = p - 2;
            while d > 0 && !matches!(self.s(d - 1), ";" | "{" | "}") && self.k(d - 1) != K::Pp {
                d -= 1;
            }
            let spec = self.text(d, p - 2);
            let name = self.s(p - 1).to_string();
            let right = self.text(bar + 1, semi - 1);
            let v = format!("{spec} {name}_seq_cxx = {l}; {spec} {name} = {name}_seq_cxx | {r};", spec = spec, name = name, l = left.trim(), r = right.trim());
            self.replace_range(d, semi, v);
            p = semi + 1;
        }
    }

    // ───── 5 と 6: ファイルの最上位の項目 / top-level items ─────
    fn top_level(&mut self) -> Result<(), String> {
        // 最上位の項目を [lo, hi] の sig の範囲に分ける / split the top level into items [lo, hi] (sig positions)
        let mut items: Vec<(usize, usize)> = Vec::new();
        let mut p = 0usize;
        let n = self.sig.len();
        while p < n {
            if self.k(p) == K::Pp {
                p += 1;
                continue;
            }
            let lo = p;
            let mut q = p;
            let mut hi = None;
            while q < n {
                if self.k(q) == K::Pp {
                    q += 1;
                    continue;
                }
                let s = self.s(q).to_string();
                if s == "(" || s == "[" {
                    q = self.pair[&q] + 1;
                    continue;
                }
                if s == "{" {
                    let close = self.pair[&q];
                    // 関数の本体（`)` の直後の `{`）: そこで項目が終わる / a function body (`{` right after `)`): the item ends there
                    if q > lo && self.s(q - 1) == ")" {
                        hi = Some(close);
                        break;
                    }
                    q = close + 1;
                    continue;
                }
                if s == ";" {
                    hi = Some(q);
                    break;
                }
                q += 1;
            }
            let Some(h) = hi else {
                return Err(format!("a top-level item without an end near `{}`", self.context(lo)));
            };
            items.push((lo, h));
            p = h + 1;
        }
        // 書き換える前の先頭の字句 / the first token of each item before any rewrite
        let firsts: Vec<String> = items.iter().map(|&(lo, _)| self.s(lo).to_string()).collect();
        // 6: static const の前方宣言 / forward declarations of static consts
        let mut fwd: HashSet<String> = HashSet::new();
        for &(lo, hi) in &items {
            if self.s(lo) != "static" || !(lo..hi).any(|q| self.s(q) == "const") {
                continue;
            }
            let plain = (lo..hi).all(|q| self.k(q) == K::Id || self.k(q) == K::Pp);
            if plain && self.s(hi) == ";" && hi >= lo + 3 {
                let name = self.s(hi - 1).to_string();
                fwd.insert(name);
                self.set(lo, "namespace { extern".to_string());
                self.append(hi, " }");
            }
        }
        for (ix, &(lo, hi)) in items.iter().enumerate() {
            let first = firsts[ix].clone();
            if first == "static" {
                if fwd.is_empty() || self.s(lo) != "static" {
                    continue;
                }
                // 前方宣言のあった static const の定義 / the definition of a forward-declared static const
                let eq = (lo..hi).find(|&q| self.s(q) == "=");
                if let Some(e) = eq {
                    let name = self.declared_name(lo, e);
                    if fwd.contains(&name) && (lo..e).any(|q| self.s(q) == "const") && self.s(hi) == ";" {
                        self.set(lo, "namespace { extern".to_string());
                        self.append(hi, " }");
                    }
                }
                continue;
            }
            if matches!(first.as_str(), "typedef" | "struct" | "union" | "enum" | "static_assert") {
                continue;
            }
            // 取り込み（`extern T f(..);`） / imports (`extern T f(..);`)
            if first == "extern" {
                self.set(lo, "extern \"C\"".to_string());
                continue;
            }
            // `F20_DEFINE_TABLE(..);` のようなマクロの呼び出し（型が前に無い） / macro invocations such as
            // `F20_DEFINE_TABLE(..);` (no type in front)
            if hi > lo && self.k(lo) == K::Id && self.s(lo + 1) == "(" && first.chars().all(|c| c.is_ascii_uppercase() || c.is_ascii_digit() || c == '_') {
                continue;
            }
            let has_body = self.s(hi) == "}";
            let has_init = (lo..hi).any(|q| self.s(q) == "=");
            // 関数の宣言子: 名前の直後の `(..)` のあとが `;` / `{` / 属性（`f20_arena_t(x) 名前` のような型のマクロは除く）
            // a function declarator: `(..)` right after a name, followed by `;` / `{` / an attribute (type macros such as
            // `f20_arena_t(x) name` are not)
            let is_fn = has_body
                || (lo..hi).any(|q| {
                    if self.s(q) != "(" || q == lo || self.k(q - 1) != K::Id || SPECIFIERS.contains(&self.s(q - 1)) || self.s(q - 1) == "__attribute__" {
                        return false;
                    }
                    let r = self.pair[&q];
                    r + 1 > hi || matches!(self.s(r + 1), ";" | "{" | "__attribute__")
                });
            if is_fn || has_init {
                self.prepend(lo, "extern \"C\" ");
            } else {
                // 初期化子のない外部の変数は、ブロックの形でないと定義にならない / an external variable without an
                // initializer stays a definition only in the block form
                self.prepend(lo, "extern \"C\" { ");
                self.append(hi, " }");
            }
        }
        Ok(())
    }

    /// `[lo, eq)` の宣言で宣言される名前 / the name declared by the declaration in `[lo, eq)`
    fn declared_name(&self, lo: usize, eq: usize) -> String {
        let mut q = eq;
        while q > lo {
            q -= 1;
            if self.s(q) == "]" {
                q = self.pair[&q];
                continue;
            }
            if self.k(q) == K::Id {
                return self.s(q).to_string();
            }
        }
        String::new()
    }

    // ───── 2・3・4: 複合リテラルと初期化子 / compound literals and initializers ─────
    fn literals(&mut self) -> Result<(), String> {
        let n = self.sig.len();
        for p in 0..n {
            if self.k(p) != K::P || self.s(p) != "(" {
                continue;
            }
            let close = self.pair[&p];
            if close + 1 >= n || self.s(close + 1) != "{" || close == p + 1 {
                continue;
            }
            // 括弧の中が型の名前だけ（識別子 1〜3 個） / only a type name inside (one to three identifiers)
            if close - p - 1 > 3 || !(p + 1..close).all(|q| self.k(q) == K::Id) {
                continue;
            }
            // 前が識別子（関数名・if・while …）や `)` `]` なら複合リテラルではない（return は除く）
            // after an identifier (a function name, if, while, ...) or `)` / `]` it is no compound literal (return aside)
            if p > 0 {
                let prev = self.s(p - 1).to_string();
                let pk = self.k(p - 1);
                if (pk == K::Id && prev != "return") || prev == ")" || prev == "]" || pk == K::Lit {
                    continue;
                }
            }
            let ty = (p + 1..close).map(|q| self.s(q).to_string()).filter(|w| w != "const" && w != "struct" && w != "volatile").last().unwrap_or_default();
            let open = close + 1;
            let end = self.pair[&open];
            // 3: 番地を取る複合リテラル。呼び出しの引数（`(` か `,` の直後）でだけ受け付ける / 3: a compound literal whose
            // address is taken; accepted only as a call argument (right after `(` or `,`)
            if p > 0 && self.s(p - 1) == "&" {
                let ctx = if p >= 2 { self.s(p - 2).to_string() } else { String::new() };
                let after = if end + 1 < n { self.s(end + 1).to_string() } else { String::new() };
                if !(ctx == "(" || ctx == ",") || !(after == ")" || after == ",") {
                    return Err(format!("the address of a compound literal outside a call argument near `{}`", self.context(p)));
                }
                self.set(p - 1, "f20_cxx_tmp(".to_string());
                self.append(end, ")");
            }
            self.set(p, String::new());
            self.set(close, String::new());
            self.list(open, Some(ListTy { name: ty, array: false }));
        }
        // 宣言の初期化子 `T x = { .. }` / initializers of declarations `T x = { .. }`
        for p in 0..n {
            if self.k(p) != K::P || self.s(p) != "=" || p + 1 >= n || self.s(p + 1) != "{" || self.done.contains(&(p + 1)) {
                continue;
            }
            let ty = self.decl_type(p);
            self.list(p + 1, ty);
        }
        // 残りの `{ 0 }`（型の分からない入れ子） / the remaining `{ 0 }` (nested lists of unknown types)
        for p in 0..n.saturating_sub(2) {
            if self.s(p) == "{" && self.s(p + 1) == "0" && self.s(p + 2) == "}" && !self.done.contains(&p) {
                self.zero(p);
            }
        }
        Ok(())
    }

    /// `=` の前の宣言の型（配列なら要素の型と array = true） / the type of the declaration before `=` (an array gives the
    /// element type and array = true)
    fn decl_type(&self, eq: usize) -> Option<ListTy> {
        let mut q = eq.checked_sub(1)?;
        let mut array = false;
        while self.s(q) == "]" {
            array = true;
            q = self.pair[&q].checked_sub(1)?;
        }
        if self.k(q) != K::Id {
            return None;
        }
        let t = q.checked_sub(1)?;
        if self.k(t) != K::Id || SPECIFIERS.contains(&self.s(t)) {
            return None;
        }
        Some(ListTy { name: self.s(t).to_string(), array })
    }

    /// `{ 0 }` → `{}` / `{ 0 }` → `{}`
    fn zero(&mut self, open: usize) {
        self.done.insert(open);
        // `{` と `}` のあいだの空白も消す（`{}` に） / drop the blanks between `{` and `}` too (giving `{}`)
        let (a, b) = (self.sig[open], self.sig[open + 2]);
        for i in a + 1..b {
            self.t[i].s.clear();
        }
    }

    /// 初期化子の並び 1 つ（入れ子も） / one initializer list (nested ones too)
    fn list(&mut self, open: usize, ty: Option<ListTy>) {
        if self.done.contains(&open) {
            return;
        }
        let close = self.pair[&open];
        if close == open + 2 && self.s(open + 1) == "0" {
            self.zero(open);
            return;
        }
        self.done.insert(open);
        // 要素に分ける（最上位の `,`） / split into elements (top-level commas)
        let mut elems: Vec<(usize, usize)> = Vec::new();
        let mut q = open + 1;
        let mut lo = q;
        while q < close {
            let s = self.s(q).to_string();
            if s == "(" || s == "[" || s == "{" {
                q = self.pair[&q] + 1;
                continue;
            }
            if s == "," {
                elems.push((lo, q));
                lo = q + 1;
            }
            q += 1;
        }
        if lo < close {
            elems.push((lo, close));
        }
        // 配列の指示子 `[i] = v`（C++ に無い）→ 添字の順の位置の並び、すきまは `{}`（添字は整数の定数だけ）
        // array designators `[i] = v` (not in C++) → a positional list in index order, gaps `{}` (integer-literal indices only)
        if !elems.is_empty() && elems.iter().all(|&(a, b)| self.s(a) == "[" && self.pair[&a] + 1 < b && self.s(self.pair[&a] + 1) == "=") {
            let mut slots: Vec<(u64, String)> = Vec::new();
            for &(a, b) in &elems {
                let rb = self.pair[&a];
                let idx: Option<u64> = if rb == a + 2 { self.s(a + 1).trim_end_matches(|c| c == 'u' || c == 'U').parse().ok() } else { None };
                let Some(i) = idx else {
                    return;
                };
                if self.s(rb + 2) == "{" {
                    self.list(rb + 2, lt_elem(&ty));
                }
                slots.push((i, self.text(rb + 2, b - 1).trim().to_string()));
            }
            slots.sort_by_key(|x| x.0);
            if slots.windows(2).any(|w| w[0].0 == w[1].0) {
                return;
            }
            let max = slots.last().map(|x| x.0).unwrap_or(0);
            let mut vals: Vec<String> = vec!["{}".to_string(); max as usize + 1];
            for (i, v) in slots {
                vals[i as usize] = v;
            }
            let body: Vec<String> = vals.chunks(8).map(|c| format!("    {}", c.join(", "))).collect();
            self.replace_range(open, close, format!("{{\n{}\n}}", body.join(",\n")));
            return;
        }
        let lt = ty.and_then(|t| if t.name.is_empty() { None } else { Some(t) });
        // 配列: 要素はどれも要素の型 / an array: every element has the element type
        if let Some(t) = lt.as_ref().filter(|t| t.array) {
            let et = ListTy { name: t.name.clone(), array: false };
            for &(a, _) in &elems {
                if self.s(a) == "{" {
                    self.list(a, Some(et.clone()));
                }
            }
            return;
        }
        let members = lt.as_ref().and_then(|t| self.layouts.get(&t.name)).cloned();
        let designated: Vec<Option<String>> = elems.iter().map(|&(a, b)| if self.s(a) == "." && a + 2 < b && self.k(a + 1) == K::Id && self.s(a + 2) == "=" { Some(self.s(a + 1).to_string()) } else { None }).collect();
        let all_designated = !elems.is_empty() && designated.iter().all(|d| d.is_some());
        let Some(ms) = members else {
            // 型が分からない: 入れ子の並びの `{ 0 }` だけ / type unknown: only `{ 0 }` in nested lists
            for &(a, b) in &elems {
                let v = if self.s(a) == "." && a + 2 < b && self.s(a + 2) == "=" { a + 3 } else { a };
                if v < b && self.s(v) == "{" {
                    self.list(v, None);
                }
            }
            return;
        };
        let member_ty = |m: &Member| -> Option<ListTy> {
            if m.pointer {
                None
            } else {
                Some(ListTy { name: m.base.clone(), array: m.array })
            }
        };
        if all_designated {
            let names: Vec<String> = designated.iter().map(|d| d.clone().unwrap_or_default()).collect();
            for (k, &(a, b)) in elems.iter().enumerate() {
                let v = a + 3;
                if v < b && self.s(v) == "{" {
                    let mt = ms.iter().find(|m| m.name == names[k]).and_then(member_ty);
                    self.list(v, mt);
                }
            }
            // 宣言順に並んでいるか（C++ の決まり。Fascon の C はいつも宣言順） / declaration order (a C++ rule; Fascon's C
            // always follows it)
            let order: Vec<usize> = names.iter().filter_map(|n| ms.iter().position(|m| &m.name == n)).collect();
            if order.len() != names.len() || order.windows(2).any(|w| w[0] >= w[1]) {
                return;
            }
            // 抜けたメンバーを足す: 次にある要素の前、最後のものは並びの最後 / add the missing members: before the next present
            // element, the trailing ones at the end of the list
            let mut next = 0usize;
            let mut pending: Vec<String> = Vec::new();
            for (mi, m) in ms.iter().enumerate() {
                if next < order.len() && order[next] == mi {
                    if !pending.is_empty() {
                        let at = elems[next].0;
                        let fill: String = pending.drain(..).map(|f| format!("{}, ", f)).collect();
                        self.prepend(at, &fill);
                    }
                    next += 1;
                    continue;
                }
                pending.push(format!(".{} = {{}}", m.name));
            }
            if !pending.is_empty() {
                let last = elems.last().map(|e| e.1 - 1).unwrap_or(open);
                let fill: String = pending.iter().map(|f| format!(", {}", f)).collect();
                self.append(last, &fill);
            }
            return;
        }
        // 位置で並べた要素: k 番目のメンバーの型で入れ子を読む / positional elements: nested lists read with the k-th
        // member's type
        if designated.iter().all(|d| d.is_none()) {
            for (k, &(a, _)) in elems.iter().enumerate() {
                if self.s(a) == "{" {
                    let mt = ms.get(k).and_then(member_ty);
                    self.list(a, mt);
                }
            }
        }
    }
}

/// 配列の並びの要素の型（配列でなければ None） / the element type of an array list (None when it is no array)
fn lt_elem(ty: &Option<ListTy>) -> Option<ListTy> {
    ty.as_ref().filter(|t| t.array && !t.name.is_empty()).map(|t| ListTy { name: t.name.clone(), array: false })
}

/// 構造体の定義からメンバーの並びを読む（生成 C と実行層のヘッダーの両方） / read member lists from struct definitions (in
/// the generated C and in the runtime header)
fn parse_layouts(text: &str, into: &mut HashMap<String, Vec<Member>>) {
    let t = lex(text);
    let sig: Vec<usize> = (0..t.len()).filter(|&i| t[i].k != K::Ws && t[i].k != K::Pp).collect();
    let s = |p: usize| -> &str { &t[sig[p]].s };
    let n = sig.len();
    // 対応する `}` / the matching `}`
    let close_of = |open: usize| -> Option<usize> {
        let mut d = 0i32;
        for q in open..n {
            match s(q) {
                "{" => d += 1,
                "}" => {
                    d -= 1;
                    if d == 0 {
                        return Some(q);
                    }
                }
                _ => {}
            }
        }
        None
    };
    let mut alias: Vec<(String, String)> = Vec::new();
    let mut p = 0usize;
    while p + 2 < n {
        // typedef struct TAG NAME; / typedef struct TAG NAME;
        if s(p) == "typedef" && s(p + 1) == "struct" && p + 4 < n && t[sig[p + 2]].k == K::Id && t[sig[p + 3]].k == K::Id && s(p + 4) == ";" {
            alias.push((s(p + 3).to_string(), s(p + 2).to_string()));
            p += 5;
            continue;
        }
        if s(p) == "struct" {
            // struct TAG { .. } / typedef struct [TAG] { .. } NAME;
            let (tag, open) = if t[sig[p + 1]].k == K::Id && s(p + 2) == "{" { (Some(s(p + 1).to_string()), p + 2) } else if s(p + 1) == "{" { (None, p + 1) } else { (None, usize::MAX) };
            if open != usize::MAX {
                if let Some(close) = close_of(open) {
                    let ms = members(&t, &sig, open, close);
                    let typedef_name = if p > 0 && s(p - 1) == "typedef" && close + 2 < n && t[sig[close + 1]].k == K::Id && s(close + 2) == ";" { Some(s(close + 1).to_string()) } else { None };
                    if let Some(tg) = &tag {
                        into.entry(tg.clone()).or_insert_with(|| ms.clone());
                    }
                    if let Some(tn) = typedef_name {
                        into.entry(tn).or_insert_with(|| ms.clone());
                    }
                    p = close + 1;
                    continue;
                }
            }
        }
        p += 1;
    }
    for (name, tag) in alias {
        if let Some(ms) = into.get(&tag).cloned() {
            into.entry(name).or_insert(ms);
        }
    }
}

/// `{` .. `}` の中のメンバー宣言 / the member declarations between `{` and `}`
fn members(t: &[Tok], sig: &[usize], open: usize, close: usize) -> Vec<Member> {
    let s = |p: usize| -> &str { &t[sig[p]].s };
    let mut out = Vec::new();
    let mut p = open + 1;
    while p < close {
        // 1 つの宣言（`;` まで。入れ子の `{}` `()` `[]` はとばす） / one declaration (up to `;`, skipping nested brackets)
        let lo = p;
        let mut d = 0i32;
        while p < close {
            match s(p) {
                "{" | "(" | "[" => d += 1,
                "}" | ")" | "]" => d -= 1,
                ";" if d == 0 => break,
                _ => {}
            }
            p += 1;
        }
        let hi = p;
        p += 1;
        // 無名の struct / union を含む宣言は扱わない（その型の並びは中身を読めない） / declarations with anonymous structs or
        // unions are skipped (their lists cannot be read)
        if (lo..hi).any(|q| s(q) == "{") {
            return Vec::new();
        }
        // `,` で並んだ宣言子 / declarators separated by `,`
        let mut base = String::new();
        let mut q = lo;
        let mut decl_lo = lo;
        let mut first = true;
        while q <= hi {
            let at_end = q == hi;
            if at_end || (s(q) == "," && depth_at(t, sig, lo, q) == 0) {
                // 宣言子 [decl_lo, q) / the declarator [decl_lo, q)
                let mut name = String::new();
                let mut array = false;
                let mut pointer = false;
                let mut r = decl_lo;
                let mut last_type = String::new();
                // 関数ポインタ `T (*名前)(..)` / a function pointer `T (*name)(..)`
                if let Some(f) = (decl_lo..q).find(|&x| s(x) == "(" && x + 2 < q && s(x + 1) == "*" && t[sig[x + 2]].k == K::Id) {
                    out.push(Member { name: s(f + 2).to_string(), base: String::new(), array: false, pointer: true });
                    decl_lo = q + 1;
                    q += 1;
                    continue;
                }
                while r < q {
                    let w = s(r);
                    if w == "__attribute__" {
                        // __attribute__((..)) をとばす / skip __attribute__((..))
                        let mut dd = 0i32;
                        r += 1;
                        while r < q {
                            match s(r) {
                                "(" => dd += 1,
                                ")" => {
                                    dd -= 1;
                                    if dd == 0 {
                                        break;
                                    }
                                }
                                _ => {}
                            }
                            r += 1;
                        }
                        r += 1;
                        continue;
                    }
                    if w == "[" {
                        array = true;
                        let mut dd = 0i32;
                        while r < q {
                            match s(r) {
                                "[" => dd += 1,
                                "]" => {
                                    dd -= 1;
                                    if dd == 0 {
                                        break;
                                    }
                                }
                                _ => {}
                            }
                            r += 1;
                        }
                        r += 1;
                        continue;
                    }
                    if w == ":" {
                        break;
                    }
                    if w == "*" {
                        pointer = true;
                    } else if t[sig[r]].k == K::Id && !matches!(w, "const" | "volatile" | "struct" | "union" | "unsigned" | "signed") && !w.starts_with("F20_ALIGN") {
                        if !name.is_empty() {
                            last_type = name.clone();
                        }
                        name = w.to_string();
                    }
                    r += 1;
                }
                if first {
                    base = last_type.clone();
                    first = false;
                }
                if !name.is_empty() {
                    out.push(Member { name, base: if last_type.is_empty() { base.clone() } else { last_type }, array, pointer });
                }
                decl_lo = q + 1;
            }
            q += 1;
        }
    }
    out
}

fn depth_at(t: &[Tok], sig: &[usize], lo: usize, at: usize) -> i32 {
    let mut d = 0i32;
    for q in lo..at {
        match t[sig[q]].s.as_str() {
            "(" | "[" | "{" => d += 1,
            ")" | "]" | "}" => d -= 1,
            _ => {}
        }
    }
    d
}

/// 生成 C → C++ の形。rt は実行層のヘッダーの本文（構造体のメンバーの並びを読む） / generated C → the C++ form; rt is the
/// text of the runtime header (for the member lists of its structs)
pub fn to_cpp(c: &str, rt: &str, lang: Lang) -> Result<String, String> {
    let mut layouts: HashMap<String, Vec<Member>> = HashMap::new();
    parse_layouts(c, &mut layouts);
    parse_layouts(rt, &mut layouts);
    let toks = lex(c);
    debug_assert_eq!(toks.iter().map(|t| t.s.as_str()).collect::<String>(), c);
    let sig: Vec<usize> = (0..toks.len()).filter(|&i| toks[i].k != K::Ws).collect();
    let mut rw = Rw { t: toks, sig, pair: HashMap::new(), layouts: &layouts, done: HashSet::new() };
    // 前処理の行は括弧の対応から外す（sig には残す） / preprocessor lines are left out of bracket pairing (kept in sig)
    rw.match_brackets()?;
    rw.keywords();
    rw.literals()?;
    rw.sequence();
    rw.top_level()?;
    let mut out: String = rw.t.iter().map(|t| t.s.as_str()).collect();
    // 8: 先頭の注釈と #error / 8: the leading comment and #error
    let note = lang.pick(
        " * C++17 / C++20 の形（--emit-cpp）: g++ / clang++ -std=c++17 以上で翻訳する。C の出力との違いは docs/CPP-INTEROP.ja.md の 9 種類の書き換えだけ",
        " * the C++17 / C++20 form (--emit-cpp): compile with g++ / clang++ -std=c++17 or later. It differs from the C output only by the nine rewrites of docs/CPP-INTEROP.md",
    );
    if let Some(i) = out.find(".c — generated by Fascon ") {
        out.replace_range(i..i + 2, ".cpp");
    }
    if let Some(i) = out.find("\n */\n") {
        let guard = lang.pick(
            "#ifndef __cplusplus\n#error \"このファイルは Fascon の C++ の形（--emit-cpp）です。g++ / clang++ -std=c++17 以上で翻訳してください\"\n#endif\n",
            "#ifndef __cplusplus\n#error \"this is the C++ form of Fascon output (--emit-cpp): compile it with g++ / clang++ -std=c++17 or later\"\n#endif\n",
        );
        out.insert_str(i + 5, guard);
        out.insert_str(i, &format!("\n{}", note));
    }
    Ok(out)
}

// 単体テスト（cargo test）。F3602 は Fascon のソースからは届かない守り（いまのコード生成は書き換えられない形を出さない）
// なので、ここで C の断片から確かめる / unit tests (cargo test). F3602 is a guard that Fascon source cannot reach (the
// current code generation emits no shape the rewrite refuses), so it is checked here on C fragments
#[cfg(test)]
mod tests {
    use super::to_cpp;
    use crate::diag::Lang;

    fn cpp(c: &str) -> Result<String, String> {
        to_cpp(c, crate::assets::RUNTIME_H, Lang::En)
    }

    #[test]
    fn rewrites_a_small_unit() {
        let c = "/* t.fascon.c \u{2014} generated by Fascon 1.0\n */\n#include <stdint.h>\n\
                 typedef struct { uint32_t a; uint32_t b; } fsc_P;\n\
                 _Static_assert(sizeof(fsc_P) == 8u, \"p\");\n\
                 static fsc_P mk(void) { return (fsc_P){ .b = 2u }; }\n\
                 static void g(const fsc_P *p);\n\
                 static void h(void) { g(&(fsc_P){ .a = 1u, .b = 2u }); }\n\
                 void fsc_pub(void) { h(); }\n\
                 static const uint32_t K;\n\
                 static const uint32_t K = 3u;\n\
                 uint32_t counter;\n";
        let o = cpp(c).expect("rewrites");
        for want in [
            "/* t.fascon.cpp \u{2014} generated by Fascon 1.0",
            "#ifndef __cplusplus\n#error",
            "static_assert(sizeof(fsc_P) == 8u, \"p\");",
            "return fsc_P{ .a = {}, .b = 2u };",
            "g(f20_cxx_tmp(fsc_P{ .a = 1u, .b = 2u }));",
            "extern \"C\" void fsc_pub(void) { h(); }",
            "namespace { extern const uint32_t K; }",
            "namespace { extern const uint32_t K = 3u; }",
            "extern \"C\" { uint32_t counter; }",
        ] {
            assert!(o.contains(want), "missing {:?} in\n{}", want, o);
        }
    }

    #[test]
    fn keywords_outside_strings_and_comments_only() {
        let c = "static void f(uint8_t *restrict p, _Bool b) { (void)p; (void)b; (void)_Alignof(int); }\n\
                 static const char *s = \"(fsc_P){ _Static_assert restrict }\"; /* (fsc_P){ .a = 1 } _Bool */\n";
        let o = cpp(c).expect("rewrites");
        assert!(o.contains("uint8_t *__restrict__ p, bool b"), "{}", o);
        assert!(o.contains("alignof(int)"), "{}", o);
        assert!(o.contains("\"(fsc_P){ _Static_assert restrict }\""), "a string literal changed: {}", o);
        assert!(o.contains("/* (fsc_P){ .a = 1 } _Bool */"), "a comment changed: {}", o);
    }

    #[test]
    fn address_of_a_literal_outside_a_call_is_refused() {
        let e = cpp("static void f(void) { struct X *p = &(fsc_P){ .a = 1u }; (void)p; }\n").unwrap_err();
        assert!(e.contains("compound literal outside a call argument"), "{}", e);
    }

    #[test]
    fn brackets_paired_across_preprocessor_branches_are_refused() {
        let c = "static void f(int a, int b) {\n#if X\n    if (a) {\n#else\n    if (b) {\n#endif\n    }\n}\n";
        let e = cpp(c).unwrap_err();
        assert!(e.contains("unclosed") || e.contains("unbalanced"), "{}", e);
    }
}
