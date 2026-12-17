#!/usr/bin/env python3
"""tools/cpp_bridge.py — 既存の C++ のクラスを Fascon 1.0 から使うためのグルーを作る（2026-12）
tools/cpp_bridge.py — makes the glue for using existing C++ classes from Fascon 1.0 (December 2026)

  python3 tools/cpp_bridge.py <定義.json | 定義.toml> [--out-dir <フォルダ>] [--types <表.json>] [--check]
  python3 tools/cpp_bridge.py <definition.json | definition.toml> [--out-dir <dir>] [--types <table.json>] [--check]

コンパイラから完全に独立した道具で、Python の標準ライブラリだけで動く（libclang などは要らない）。C++ のヘッダーを読み、
定義ファイルに書いたクラス・構造体・列挙だけを、次の 2 つのファイルにする:
an independent tool (the compiler is not involved) that runs on the Python standard library alone (no libclang). It reads
C++ headers and turns the classes, structs and enums listed in the definition file into two files:

  <name>_bridge.cpp  C++ 側のグルー: 固定長のスロット表（配置 new と明示のデストラクタ。new / malloc なし）と、生成・破棄・
                     メンバー関数を extern "C" で公開する関数（bridge_<Class>_new / _delete / _<method>）。例外は境界の
                     中で捕まえて番号にし、POD 構造体には sizeof / offsetof の static_assert を付ける
                     the C++ glue: fixed slot tables (placement new and explicit destructor calls; no new / malloc) and
                     extern "C" functions for construction, destruction and member functions (bridge_<Class>_new /
                     _delete / _<method>); exceptions are caught inside the boundary and turned into codes, POD structs
                     get sizeof / offsetof static_asserts
  <name>_bridge.fsc  Fascon 側のモジュール（`import <module>;` でそのまま使える）: `arena @cpp_<Class>: u32[N];`（C++ の
                     スロットの番号を持つ世代つきの表）・#[stable_abi] の構造体・const の定数・extern "C" fn の宣言・安全な包み
                     the Fascon module (usable as is with `import <module>;`): `arena @cpp_<Class>: u32[N];` (a
                     generation-tagged table holding the C++ slot numbers), #[stable_abi] structs, const constants,
                     extern "C" fn declarations and safe wrappers

C++ の生ポインタは Fascon へ渡らない。Fascon は Id<@cpp_<Class>> だけを持ち、破棄の後の古い Id は世代の検査で C++ へ届く前に
止まる（パニック 0x000D）。対応する範囲（docs/CPP-INTEROP.ja.md）:
raw C++ pointers never reach Fascon. Fascon holds Id<@cpp_<Class>> only, and a stale Id after destruction stops at the
generation check before C++ is reached (panic 0x000D). Scope (docs/CPP-INTEROP.md):

  Tier 1: コンストラクタ・デストラクタ・const / 非 const / static のメンバー関数、int8_t〜uint64_t・bool・float・double と
          それだけでできた POD 構造体、名前空間（A::B → A_B_）、enum class（基底の整数の const）
          constructors, destructors, const / non-const / static member functions, int8_t..uint64_t, bool, float, double and
          POD structs made of them, namespaces (A::B → A_B_), enum class (const constants of the underlying integer)
  Tier 2: std::span<T> / `const T *, size_t` → &[u8] / &mut [u8] / &[T; N]（呼び出しの間だけのゼロコピーのビュー）、
          例外 → Result<T, FaultError>、多重定義（型の接尾辞）、using の別名で具象化したクラステンプレート
          std::span<T> / `const T *, size_t` → &[u8] / &mut [u8] / &[T; N] (zero-copy views for the call only),
          exceptions → Result<T, FaultError>, overloads (type suffixes), class templates made concrete by a using alias
  対象外 / out of scope: 特殊化していないテンプレート、多重継承・仮想基底・RTTI、持ち主の分からないポインタ・参照・
          イテレータの返却 → C++ 側に Tier 1 / 2 に収まる薄いファサードのクラスを 1 枚書いて、それをつなぐ
          unspecialized templates, multiple inheritance, virtual bases, RTTI, returning pointers, references or
          iterators of unclear ownership → write one thin facade class on the C++ side that fits Tier 1 / 2, and bridge it

型の対応は data/cpp_bridge_types.json（全体）と定義ファイルの "types" / "exceptions"（そのプロジェクト）に書き足せる。
type mappings can be extended in data/cpp_bridge_types.json (for everyone) and in "types" / "exceptions" of a definition
file (for one project).

--check: ファイルを書かず、書かれているものと違えば終了コード 1（CI 向け） / write nothing; exit code 1 when the files on
disk differ (for CI)
"""
import argparse
import json
import os
import re
import sys

ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
DEFAULT_TYPES = os.path.join(ROOT, "data", "cpp_bridge_types.json")
VERSION = "1.0.0"

# Fascon のキーワードと組み込み（引数の名前に使えないもの） / Fascon keywords and builtins (not usable as parameter names)
FASCON_RESERVED = set(
    """fn let mut struct static const if else match while loop for in break continue return true false as arena bump_arena
    port_io mmio own type volatile_bypass async await spawn impl enum trait where pub use mod unsafe dyn ref move self Self
    extern crate super seq next done import print_int print_str put_int put_hex put_str put panic drop cpu_relax fence
    compiler_fence cpu_id halt exit min max fault select declassify random_bytes Some None Ok Err Id Option Result
    FaultError Str obj cpp_rc cpp_out cpp_r""".split()
)


class BridgeError(Exception):
    pass


# ───────────── C++ の字句 / C++ tokens ─────────────
_TOK = re.compile(
    r"""(?P<ws>[ \t\r\f\v]+)|(?P<nl>\n)|(?P<lc>//[^\n]*)|(?P<bc>/\*.*?\*/)|(?P<str>"(?:\\.|[^"\\])*"|'(?:\\.|[^'\\])*')
    |(?P<num>0[xX][0-9a-fA-F']+[uUlL]*|0[bB][01']+[uUlL]*|\d[\d']*\.?[\d']*(?:[eE][+-]?\d+)?[uUlLfF]*|\.\d+(?:[eE][+-]?\d+)?[fF]?)
    |(?P<id>[A-Za-z_]\w*)|(?P<p>::|->|\.\.\.|&&|\|\||<<|[{}()\[\]<>;:,=*&~+\-|^!%/.?#])""",
    re.S | re.X,
)


class Tok:
    __slots__ = ("k", "v", "line")

    def __init__(self, k, v, line):
        self.k, self.v, self.line = k, v, line

    def __repr__(self):
        return "%s:%r" % (self.k, self.v)


def lex(text, fname):
    out = []
    line = 1
    i = 0
    n = len(text)
    at_line_start = True
    while i < n:
        # 前処理の行（続きの行を含む）はとばす / skip preprocessor lines (with continuations)
        if at_line_start:
            j = i
            while j < n and text[j] in " \t":
                j += 1
            if j < n and text[j] == "#":
                while j < n and text[j] != "\n":
                    if text[j] == "\\" and j + 1 < n and text[j + 1] == "\n":
                        line += 1
                        j += 2
                        continue
                    j += 1
                i = j
                continue
        m = _TOK.match(text, i)
        if not m:
            raise BridgeError("%s:%d: cannot read `%s`" % (fname, line, text[i : i + 20]))
        k = m.lastgroup
        v = m.group(k)
        if k == "nl":
            line += 1
            at_line_start = True
        elif k in ("ws",):
            pass
        elif k in ("lc", "bc"):
            line += v.count("\n")
        else:
            at_line_start = False
            out.append(Tok(k, v, line))
        i = m.end()
    out.append(Tok("eof", "", line))
    return out


# ───────────── C++ の型 / C++ types ─────────────
BUILTIN_WORDS = {"void", "bool", "char", "short", "int", "long", "float", "double", "signed", "unsigned", "wchar_t", "char8_t", "char16_t", "char32_t", "auto"}
QUALS = {"const", "volatile"}
SKIP_SPECS = {"typename", "struct", "class", "enum", "union", "inline", "static", "virtual", "explicit", "constexpr", "consteval", "constinit", "friend", "mutable", "extern", "register", "thread_local"}


class CType:
    """基の名前・テンプレート引数・const・ポインタの段・参照 / base name, template args, const, pointer levels, reference"""

    def __init__(self, base, args=None, const=False, ptr=None, ref=""):
        self.base = base
        self.args = args or []  # CType か文字列（式） / CType or str (an expression)
        self.const = const
        self.ptr = ptr or []  # 段ごとの const（`T *const` なら True） / const per level (True for `T *const`)
        self.ref = ref  # "", "&", "&&"

    def copy(self):
        return CType(self.base, [a.copy() if isinstance(a, CType) else a for a in self.args], self.const, list(self.ptr), self.ref)

    def spell(self, base_override=None):
        b = base_override or self.base
        if self.args:
            b += "<" + ", ".join(a.spell() if isinstance(a, CType) else a for a in self.args) + ">"
        s = ("const " if self.const else "") + b
        for c in self.ptr:
            s += " *" + (" const" if c else "")
        return s + ((" " + self.ref) if self.ref else "")

    def __repr__(self):
        return "CType(%s)" % self.spell()


def split_top(toks, sep=","):
    """最上位の sep で分ける（() [] {} <> の中は分けない） / split at top-level sep (not inside () [] {} <>)"""
    parts, cur, d = [], [], 0
    for t in toks:
        if t.v in ("(", "[", "{", "<"):
            d += 1
        elif t.v in (")", "]", "}", ">"):
            d -= 1
        if t.v == sep and d == 0 and t.k == "p":
            parts.append(cur)
            cur = []
        else:
            cur.append(t)
    if cur or parts:
        parts.append(cur)
    return parts


def parse_type(toks):
    """字句の列 → CType（名前は含まない） / tokens → CType (no declarator name)"""
    toks = [t for t in toks if t.v not in ("typename",) and not (t.k == "id" and t.v in ("struct", "class", "enum", "union", "inline", "static", "constexpr", "virtual", "explicit", "mutable", "extern"))]
    const = False
    i = 0
    n = len(toks)
    while i < n and toks[i].v in QUALS:
        const = const or toks[i].v == "const"
        i += 1
    base = ""
    args = []
    if i < n and toks[i].k == "id" and toks[i].v in BUILTIN_WORDS:
        words = []
        while i < n and toks[i].k == "id" and (toks[i].v in BUILTIN_WORDS or toks[i].v in QUALS):
            if toks[i].v in QUALS:
                const = const or toks[i].v == "const"
            else:
                words.append(toks[i].v)
            i += 1
        # `signed int` → `int`、`long int` → `long` / normalize
        if words[:1] == ["signed"] and len(words) > 1:
            words = words[1:]
        if len(words) > 1 and words[-1] == "int" and words[0] in ("short", "long", "unsigned"):
            words = words[:-1]
        base = " ".join(words)
    else:
        parts = []
        if i < n and toks[i].v == "::":
            i += 1
        while i < n and toks[i].k == "id":
            parts.append(toks[i].v)
            i += 1
            if i < n and toks[i].v == "<":
                # テンプレート引数 / template arguments
                d = 0
                j = i
                while j < n:
                    if toks[j].v == "<":
                        d += 1
                    elif toks[j].v == ">":
                        d -= 1
                        if d == 0:
                            break
                    j += 1
                inner = toks[i + 1 : j]
                args = []
                for a in split_top(inner):
                    if not a:
                        continue
                    if len(a) == 1 and a[0].k == "num" or (a and a[0].k == "num"):
                        args.append(" ".join(t.v for t in a))
                    elif len(a) == 1 and a[0].k == "id" and a[0].v not in BUILTIN_WORDS and a[0].v.isupper():
                        args.append(a[0].v)  # テンプレートの値の引数（N など） / a template value argument (N and the like)
                    else:
                        args.append(parse_type(a))
                i = j + 1
            if i < n and toks[i].v == "::":
                parts.append("::")
                i += 1
                continue
            break
        base = "".join(p if p == "::" else p for p in parts)
    ptr = []
    ref = ""
    while i < n:
        v = toks[i].v
        if v == "const":
            if ptr:
                ptr[-1] = True
            else:
                const = True
        elif v == "volatile":
            pass
        elif v == "*":
            ptr.append(False)
        elif v in ("&", "&&"):
            ref = v
        else:
            break
        i += 1
    if not base:
        raise BridgeError("cannot read the type `%s`" % " ".join(t.v for t in toks))
    return CType(base, args, const, ptr, ref)


# ───────────── C++ の宣言 / C++ declarations ─────────────
class Method:
    def __init__(self, kind, name, ret, params, line):
        self.kind = kind  # "ctor" / "dtor" / "method"
        self.name = name
        self.ret = ret  # CType（ctor / dtor は None）
        self.params = params  # [(CType, name)]
        self.line = line
        self.const = False
        self.static = False
        self.noexcept = False
        self.virtual = False
        self.pure = False
        self.deleted = False
        self.access = "public"
        self.operator = False


class Field:
    def __init__(self, ty, name, dims, line):
        self.ty, self.name, self.dims, self.line = ty, name, dims, line
        self.static = False


class Entity:
    def __init__(self, kind, qname, ns, line, fname):
        self.kind = kind  # "class" / "enum" / "template" / "alias"
        self.qname = qname
        self.ns = ns  # 外側の名前空間（クラスなら名前空間 + クラス） / the enclosing scope
        self.line = line
        self.fname = fname
        self.methods = []
        self.fields = []
        self.bases = []  # [(name, virtual, access)]
        self.is_struct = False
        self.tparams = []  # テンプレートの引数の名前 / template parameter names
        self.target = None  # 別名の先（CType） / alias target (CType)
        self.underlying = None  # enum の基の型（CType） / the underlying type of an enum (CType)
        self.enumerators = []  # [(name, value)]
        self.scoped = True
        self.final = False


class Model:
    def __init__(self):
        self.ents = {}

    def add(self, e):
        if e.qname not in self.ents or self.ents[e.qname].kind == "fwd":
            self.ents[e.qname] = e

    def resolve(self, name, scope):
        """名前を外側の名前空間から順に探す / look a name up from the innermost scope outwards"""
        if name.startswith("::"):
            name = name[2:]
            return self.ents.get(name) and name
        parts = scope.split("::") if scope else []
        for k in range(len(parts), -1, -1):
            q = "::".join(parts[:k] + [name])
            if q in self.ents:
                return q
        return None


class Parser:
    def __init__(self, toks, fname, model):
        self.t = toks
        self.i = 0
        self.fname = fname
        self.m = model

    def peek(self, k=0):
        return self.t[min(self.i + k, len(self.t) - 1)]

    def err(self, msg, tok=None):
        tok = tok or self.peek()
        raise BridgeError("%s:%d: %s" % (self.fname, tok.line, msg))

    def skip_balanced(self, i):
        """t[i] は開き括弧。対応する閉じ括弧の次を返す / t[i] is an opening bracket; returns the index after its match"""
        o = self.t[i].v
        c = {"(": ")", "[": "]", "{": "}", "<": ">"}[o]
        d = 0
        while i < len(self.t):
            v = self.t[i].v
            if v == o:
                d += 1
            elif v == c:
                d -= 1
                if d == 0:
                    return i + 1
            elif self.t[i].k == "eof":
                self.err("unbalanced `%s`" % o)
            i += 1
        self.err("unbalanced `%s`" % o)

    def skip_attrs(self):
        while self.peek().v == "[" and self.peek(1).v == "[":
            self.i = self.skip_balanced(self.i)
        while self.peek().v in ("alignas", "__attribute__", "__declspec"):
            self.i += 1
            if self.peek().v == "(":
                self.i = self.skip_balanced(self.i)

    def skip_decl(self):
        """`;` か本体の `{..}` まで読み飛ばす / skip up to `;` or a body `{..}`"""
        while True:
            t = self.peek()
            if t.k == "eof":
                return
            if t.v in ("(", "["):
                self.i = self.skip_balanced(self.i)
                continue
            if t.v == "{":
                self.i = self.skip_balanced(self.i)
                if self.peek().v == ";":
                    self.i += 1
                return
            if t.v == ";":
                self.i += 1
                return
            if t.v == "}":
                return
            self.i += 1

    def parse_scope(self, ns, until_brace):
        while True:
            self.skip_attrs()
            t = self.peek()
            if t.k == "eof":
                if until_brace:
                    self.err("missing `}`")
                return
            if t.v == "}":
                if not until_brace:
                    self.err("unexpected `}`")
                self.i += 1
                return
            if t.v == ";":
                self.i += 1
                continue
            if t.v == "inline" and self.peek(1).v == "namespace":
                self.i += 1
                continue
            if t.v == "namespace":
                self.i += 1
                name = []
                while self.peek().k == "id" or self.peek().v == "::":
                    if self.peek().k == "id":
                        name.append(self.peek().v)
                    self.i += 1
                if self.peek().v == "=":  # namespace 別名 / a namespace alias
                    self.skip_decl()
                    continue
                if self.peek().v != "{":
                    self.err("expected `{` after namespace")
                self.i += 1
                if not name:
                    # 無名の名前空間: 外からは呼べないので読むだけ / an anonymous namespace: parsed, never bridged
                    sub = Model()
                    p = Parser(self.t, self.fname, sub)
                    p.i = self.i
                    p.parse_scope("<anonymous>", True)
                    self.i = p.i
                else:
                    self.parse_scope("::".join(([ns] if ns else []) + name), True)
                continue
            if t.v == "extern" and self.peek(1).k == "str":
                self.i += 2
                if self.peek().v == "{":
                    self.i = self.skip_balanced(self.i)
                else:
                    self.skip_decl()
                continue
            if t.v == "template":
                self.parse_template(ns)
                continue
            if t.v in ("class", "struct") and self.peek(1).k == "id":
                self.parse_class(ns, None)
                continue
            if t.v == "enum":
                self.parse_enum(ns)
                continue
            if t.v == "using":
                self.parse_using(ns)
                continue
            if t.v == "typedef":
                self.parse_typedef(ns)
                continue
            self.skip_decl()

    def parse_template(self, ns):
        self.i += 1
        if self.peek().v != "<":
            self.skip_decl()
            return
        end = self.skip_balanced(self.i)
        inner = self.t[self.i + 1 : end - 1]
        self.i = end
        names = []
        for p in split_top(inner):
            ids = [x.v for x in p if x.k == "id"]
            eq = [k for k, x in enumerate(p) if x.v == "="]
            if eq:
                ids = [x.v for x in p[: eq[0]] if x.k == "id"]
            if ids:
                names.append(ids[-1])
        self.skip_attrs()
        if self.peek().v in ("class", "struct") and self.peek(1).k == "id":
            self.parse_class(ns, names)
        else:
            self.skip_decl()

    def parse_class(self, ns, tparams):
        kw = self.peek().v
        line = self.peek().line
        self.i += 1
        self.skip_attrs()
        name = self.peek().v
        self.i += 1
        qname = (ns + "::" if ns else "") + name
        e = Entity("template" if tparams is not None else "class", qname, ns, line, self.fname)
        e.is_struct = kw == "struct"
        e.tparams = tparams or []
        if self.peek().v == "<":  # 部分特殊化・明示的特殊化 / a (partial) specialization
            self.i = self.skip_balanced(self.i)
            self.skip_decl()
            return
        if self.peek().v == "final":
            e.final = True
            self.i += 1
        if self.peek().v == ";":
            self.i += 1
            if qname not in self.m.ents:
                self.m.ents[qname] = Entity("fwd", qname, ns, line, self.fname)
            return
        if self.peek().v == ":":
            self.i += 1
            cur = []
            while self.peek().v != "{" and self.peek().k != "eof":
                cur.append(self.peek())
                self.i += 1
            for b in split_top(cur):
                words = [x.v for x in b]
                virtual = "virtual" in words
                acc = next((w for w in words if w in ("public", "protected", "private")), "private" if kw == "class" else "public")
                tt = [x for x in b if x.v not in ("virtual", "public", "protected", "private")]
                if tt:
                    e.bases.append((parse_type(tt).spell(), virtual, acc))
        if self.peek().v != "{":
            self.skip_decl()
            return
        self.i += 1
        access = "public" if kw == "struct" else "private"
        while True:
            self.skip_attrs()
            t = self.peek()
            if t.k == "eof":
                self.err("missing `}` of %s" % qname)
            if t.v == "}":
                self.i += 1
                break
            if t.v in ("public", "private", "protected") and self.peek(1).v == ":":
                access = t.v
                self.i += 2
                continue
            if t.v in ("friend", "using", "typedef", "static_assert"):
                self.skip_decl()
                continue
            if t.v == "template":
                self.i += 1
                if self.peek().v == "<":
                    self.i = self.skip_balanced(self.i)
                self.skip_decl()
                continue
            # 入れ子の型: 列挙とクラスは「外側::名前」で登録する（共用体は読み飛ばす） / nested types: enums and classes are
            # registered as `outer::name` (unions are skipped)
            if t.v == "enum":
                self.parse_enum(e.qname)
                continue
            if t.v in ("class", "struct") and self.peek(1).k == "id" and self.peek(2).v in ("{", ":", "final"):
                self.parse_class(e.qname, None)
                continue
            if t.v in ("class", "struct", "union") and (self.peek(1).v == "{" or (self.peek(1).k == "id" and self.peek(2).v in ("{", ":", ";"))):
                self.skip_decl()
                continue
            self.parse_member(e, access)
        # クラスの後の宣言子と `;` / declarators and `;` after the class
        self.skip_decl()
        self.m.add(e)

    def parse_member(self, e, access):
        start = self.i
        line = self.peek().line
        cls = e.qname.split("::")[-1]
        toks = []
        d = 0
        angle = 0
        fn_paren = None
        # 宣言の字句を `;` / 本体まで集める / gather the tokens of the declaration up to `;` or the body
        while True:
            t = self.peek()
            if t.k == "eof":
                self.err("unexpected end in %s" % e.qname)
            if d == 0 and angle == 0:
                if t.v == ";":
                    self.i += 1
                    break
                if t.v == "}":
                    break
                if t.v == "{":
                    # 関数の本体か、波括弧の初期化子 / a function body or a brace initializer
                    if fn_paren is not None:
                        self.i = self.skip_balanced(self.i)
                        if self.peek().v == ";":
                            self.i += 1
                        break
                    self.i = self.skip_balanced(self.i)
                    continue
                if t.v == ":" and fn_paren is not None:
                    # コンストラクタの初期化子の並び: 本体の `{` までとばす / a constructor initializer list: skip to the body
                    self.i += 1
                    while True:
                        u = self.peek()
                        if u.k == "eof":
                            self.err("unexpected end in an initializer list")
                        if u.v in ("(",):
                            self.i = self.skip_balanced(self.i)
                            continue
                        if u.v == "{":
                            prev = self.t[self.i - 1]
                            if prev.k == "id" or prev.v == ">":
                                self.i = self.skip_balanced(self.i)
                                continue
                            self.i = self.skip_balanced(self.i)
                            break
                        self.i += 1
                    if self.peek().v == ";":
                        self.i += 1
                    break
                if t.v == "(" and fn_paren is None:
                    prev = self.t[self.i - 1] if self.i > start else None
                    if prev is not None and (prev.k == "id" or prev.v in (">", "]")):
                        fn_paren = len(toks)
                    end = self.skip_balanced(self.i)
                    toks.extend(self.t[self.i : end])
                    self.i = end
                    continue
                if t.v == "=" and fn_paren is None:
                    # フィールドの初期化子 / a field initializer
                    toks.append(t)
                    self.i += 1
                    while self.peek().v not in (";",) and self.peek().k != "eof":
                        if self.peek().v in ("(", "[", "{"):
                            self.i = self.skip_balanced(self.i)
                            continue
                        self.i += 1
                    continue
            if t.v == "<":
                angle += 1
            elif t.v == ">":
                angle = max(0, angle - 1)
            elif t.v in ("(", "["):
                d += 1
            elif t.v in (")", "]"):
                d -= 1
            toks.append(t)
            self.i += 1
        if not toks:
            return
        words = [x.v for x in toks]
        if "operator" in words:
            # 演算子の多重定義はつながない（名前のあるメンバー関数をファサードに書く） / operators are not bridged (write
            # named member functions in a facade)
            m = Method("method", "operator", None, [], line)
            m.operator = True
            m.access = access
            e.methods.append(m)
            return
        if fn_paren is None:
            # フィールド / a field
            if "static" in words:
                return
            if "=" in words:
                toks = toks[: words.index("=")]
            for decl in split_top(toks):
                dims = []
                while decl and decl[-1].v == "]":
                    k = max(j for j, x in enumerate(decl) if x.v == "[")
                    dims.insert(0, " ".join(x.v for x in decl[k + 1 : -1]))
                    decl = decl[:k]
                if len(decl) < 2 or decl[-1].k != "id":
                    continue
                try:
                    ty = parse_type(decl[:-1])
                except BridgeError:
                    continue
                f = Field(ty, decl[-1].v, dims, line)
                if access == "public":
                    e.fields.append(f)
                else:
                    e.fields.append(f)
                    f.private = True
            return
        head = toks[:fn_paren]
        close = fn_paren
        dd = 0
        for k in range(fn_paren, len(toks)):
            if toks[k].v == "(":
                dd += 1
            elif toks[k].v == ")":
                dd -= 1
                if dd == 0:
                    close = k
                    break
        params_toks = toks[fn_paren + 1 : close]
        tail = [x.v for x in toks[close + 1 :]]
        hw = [x.v for x in head]
        if "operator" in hw:
            m = Method("method", "operator", None, [], line)
            m.operator = True
            m.access = access
            e.methods.append(m)
            return
        name = hw[-1] if hw else ""
        if len(hw) >= 2 and hw[-2] == "~":
            m = Method("dtor", "~" + name, None, [], line)
            spec = hw[:-2]
        elif name == cls and all(w in ("explicit", "constexpr", "inline", "virtual") or w == cls for w in hw):
            m = Method("ctor", cls, None, [], line)
            spec = hw[:-1]
        else:
            spec_toks = [x for x in head[:-1] if x.v not in ("static", "virtual", "inline", "constexpr", "explicit", "friend", "consteval")]
            rt = None
            if [x.v for x in spec_toks] == ["auto"] and "->" in tail:
                k = tail.index("->")
                rt_toks = toks[close + 1 + k + 1 :]
                rt_toks = [x for x in rt_toks if x.v not in ("const", "noexcept", "override", "final") or x is rt_toks[0]]
                rt = parse_type([x for x in rt_toks if x.v not in ("override", "final", "=", "0")])
            else:
                rt = parse_type(spec_toks) if spec_toks else CType("int")
            m = Method("method", name, rt, [], line)
            spec = hw[:-1]
        m.static = "static" in spec
        m.virtual = "virtual" in spec or "override" in tail
        m.access = access
        # 後ろの修飾 / trailing qualifiers
        k = 0
        while k < len(tail):
            w = tail[k]
            if w == "const":
                m.const = True
            elif w == "noexcept":
                m.noexcept = True
                if k + 1 < len(tail) and tail[k + 1] == "(":
                    j = k + 2
                    expr = []
                    while j < len(tail) and tail[j] != ")":
                        expr.append(tail[j])
                        j += 1
                    if expr == ["false"]:
                        m.noexcept = False
                    k = j
            elif w == "=" and k + 1 < len(tail):
                if tail[k + 1] == "0":
                    m.pure = True
                elif tail[k + 1] == "delete":
                    m.deleted = True
            k += 1
        if m.kind == "dtor":
            m.noexcept = True  # デストラクタは既定で noexcept / destructors are noexcept by default
        # 引数 / parameters
        ps = []
        if not (len(params_toks) == 1 and params_toks[0].v == "void") and params_toks:
            for idx, p in enumerate(split_top(params_toks)):
                eq = [j for j, x in enumerate(p) if x.v == "=" and sum(1 for y in p[:j] if y.v in ("(", "<")) == sum(1 for y in p[:j] if y.v in (")", ">"))]
                if eq:
                    p = p[: eq[0]]
                if p and p[-1].v == "...":
                    m.variadic = True
                    continue
                dims = []
                while p and p[-1].v == "]":
                    j = max(jj for jj, x in enumerate(p) if x.v == "[")
                    dims.insert(0, " ".join(x.v for x in p[j + 1 : -1]))
                    p = p[:j]
                pname = None
                if len(p) >= 2 and p[-1].k == "id" and p[-1].v not in BUILTIN_WORDS and p[-1].v not in QUALS and p[-2].v != "::":
                    pname = p[-1].v
                    p = p[:-1]
                ty = parse_type(p)
                if dims:
                    ty.ptr.append(False)  # 配列の引数はポインタ / an array parameter is a pointer
                ps.append((ty, pname or "arg%d" % idx))
        m.params = ps
        e.methods.append(m)

    def parse_enum(self, ns):
        line = self.peek().line
        self.i += 1
        scoped = False
        if self.peek().v in ("class", "struct"):
            scoped = True
            self.i += 1
        self.skip_attrs()
        if self.peek().k != "id":
            self.skip_decl()
            return
        name = self.peek().v
        self.i += 1
        under = None
        if self.peek().v == ":":
            self.i += 1
            ut = []
            while self.peek().v not in ("{", ";") and self.peek().k != "eof":
                ut.append(self.peek())
                self.i += 1
            under = parse_type(ut)
        if self.peek().v != "{":
            self.skip_decl()
            return
        end = self.skip_balanced(self.i)
        body = self.t[self.i + 1 : end - 1]
        self.i = end
        self.skip_decl()
        e = Entity("enum", (ns + "::" if ns else "") + name, ns, line, self.fname)
        e.underlying = under
        e.scoped = scoped
        val = -1
        known = {}
        for item in split_top(body):
            if not item:
                continue
            nm = item[0].v
            if len(item) > 2 and item[1].v == "=":
                val = eval_int(item[2:], known, self.fname, item[0].line)
            else:
                val += 1
            known[nm] = val
            e.enumerators.append((nm, val))
        self.m.add(e)

    def parse_using(self, ns):
        line = self.peek().line
        self.i += 1
        if self.peek().v == "namespace":
            self.skip_decl()
            return
        if self.peek().k == "id" and self.peek(1).v == "=":
            name = self.peek().v
            self.i += 2
            tt = []
            while self.peek().v != ";" and self.peek().k != "eof":
                tt.append(self.peek())
                self.i += 1
            self.i += 1
            e = Entity("alias", (ns + "::" if ns else "") + name, ns, line, self.fname)
            e.target = parse_type(tt)
            self.m.add(e)
            return
        self.skip_decl()

    def parse_typedef(self, ns):
        line = self.peek().line
        self.i += 1
        tt = []
        while self.peek().v != ";" and self.peek().k != "eof":
            if self.peek().v in ("(", "{"):
                self.skip_decl()
                return
            tt.append(self.peek())
            self.i += 1
        self.i += 1
        if len(tt) >= 2 and tt[-1].k == "id":
            e = Entity("alias", (ns + "::" if ns else "") + tt[-1].v, ns, line, self.fname)
            e.target = parse_type(tt[:-1])
            self.m.add(e)


def eval_int(toks, known, fname, line):
    """列挙子の値の小さな式（整数・+ - * | & ^ << >> ~ ( )・前の列挙子） / small enumerator expressions"""
    pos = [0]

    def num(v):
        v = v.replace("'", "").rstrip("uUlL")
        if v.lower().startswith("0x"):
            return int(v, 16)
        if v.lower().startswith("0b"):
            return int(v[2:], 2)
        if len(v) > 1 and v.startswith("0"):
            return int(v, 8)
        return int(v)

    def peek():
        return toks[pos[0]].v if pos[0] < len(toks) else ""

    def unary():
        v = peek()
        pos[0] += 1
        if v == "-":
            return -unary()
        if v == "+":
            return unary()
        if v == "~":
            return ~unary()
        if v == "(":
            x = expr(0)
            pos[0] += 1
            return x
        t = toks[pos[0] - 1]
        if t.k == "num":
            return num(v)
        if v in known:
            return known[v]
        if t.k == "id" and pos[0] < len(toks) and toks[pos[0]].v == "::":
            # Enum::Name / Enum::Name
            pos[0] += 1
            n2 = peek()
            pos[0] += 1
            if n2 in known:
                return known[n2]
        raise BridgeError("%s:%d: cannot evaluate the enumerator value `%s`" % (fname, line, " ".join(t.v for t in toks)))

    prec = {"|": 1, "^": 2, "&": 3, "<<": 4, ">>": 4, "+": 5, "-": 5, "*": 6}

    def expr(minp):
        x = unary()
        while True:
            op = peek()
            if op == ">" and pos[0] + 1 < len(toks) and toks[pos[0] + 1].v == ">":
                op = ">>"
            p = prec.get(op)
            if p is None or p <= minp:
                return x
            pos[0] += 2 if (op == ">>" and toks[pos[0]].v == ">") else 1
            y = expr(p)
            x = {"|": x | y, "^": x ^ y, "&": x & y, "<<": x << y, ">>": x >> y, "+": x + y, "-": x - y, "*": x * y}[op]

    return expr(0)


# ───────────── 写し方の計画 / the mapping plan ─────────────
def flat(qname):
    """A::B::C → A_B_C（Fascon と extern "C" の名前） / the Fascon and extern "C" spelling"""
    return re.sub(r"[^A-Za-z0-9_]", "_", qname.replace("::", "_"))


def fs_ident(name, used):
    n = re.sub(r"[^A-Za-z0-9_]", "_", name)
    if n in FASCON_RESERVED or n.startswith("cpp_") or n[0].isdigit():
        n = n + "_arg"
    while n in used:
        n += "_"
    used.add(n)
    return n


class Param:
    def __init__(self):
        self.fs_name = ""
        self.fs_type = ""  # 包みの引数の型 / type in the wrapper signature
        self.ext_type = ""  # extern "C" の宣言の型 / type in the extern "C" declaration
        self.ext_arg = ""  # 包みから extern へ渡す式 / expression passed from the wrapper to the extern
        self.c_params = []  # [(C の型, 名前)] / [(C type, name)]
        self.cpp_arg = ""  # C++ の関数へ渡す式 / expression passed to the C++ function
        self.tag = ""
        self.consumes = 1


class Ret:
    def __init__(self, kind, fs_type="", c_type="", conv="%s"):
        self.kind = kind  # "void" / "scalar" / "pod"
        self.fs_type = fs_type
        self.c_type = c_type
        self.conv = conv  # C++ の値 → C の値 / a C++ value → a C value


class Bridge:
    def __init__(self, definition, defpath, types_path):
        self.d = definition
        self.defdir = os.path.dirname(os.path.abspath(defpath))
        self.defname = os.path.basename(defpath)
        with open(types_path, encoding="utf-8") as f:
            self.tt = json.load(f)
        self.scalars = {k: v for k, v in self.tt["scalars"].items() if k != "about"}
        for k, v in (self.d.get("types") or {}).items():
            if isinstance(v, str):
                v = {"fascon": v, "c": self.tt["fascon"][v]["c"]}
            self.scalars[k] = v
        self.fsinfo = {k: v for k, v in self.tt["fascon"].items() if k != "about"}
        self.faults = {k: v for k, v in self.tt["faults"].items() if k != "about"}
        self.name = self.d.get("name") or os.path.splitext(self.defname)[0].split(".")[0]
        if not re.match(r"^[A-Za-z_][A-Za-z0-9_]*$", self.name):
            raise BridgeError("%s: \"name\" must be an identifier (got `%s`)" % (self.defname, self.name))
        self.module = self.d.get("module") or (self.name + "_bridge")
        if not re.match(r"^[A-Za-z_][A-Za-z0-9_]*(::[A-Za-z_][A-Za-z0-9_]*)*$", self.module):
            raise BridgeError("%s: \"module\" must be an import path such as `counter_bridge` or `cpp::counter_bridge`" % self.defname)
        # import a::b のとき C の名前は a_b__名前 / with `import a::b` the C names are a_b__name
        self.cprefix = self.module.replace("::", "_") + "__"
        self.cap_default = int(self.d.get("capacity", 16))
        self.lengths = self.d.get("lengths") or {}
        self.model = Model()
        self.warnings = []
        self.used_size_checks = []
        self.uses_span = False
        self.uses_window = False
        self.throws = False
        self.exc_headers = set()

    def warn(self, msg):
        self.warnings.append(msg)

    def load_headers(self):
        hs = self.d.get("headers") or []
        if not hs:
            raise BridgeError("%s: \"headers\" lists no C++ header" % self.defname)
        for h in hs:
            p = os.path.join(self.defdir, h)
            if not os.path.isfile(p):
                raise BridgeError("%s: header not found: %s" % (self.defname, h))
            with open(p, encoding="utf-8") as f:
                text = f.read()
            Parser(lex(text, h), h, self.model).parse_scope("", False)

    # ───── 型の解決 / type resolution ─────
    def resolve_ent(self, ty, scope):
        q = self.model.resolve(ty.base, scope)
        if q is None:
            return None
        e = self.model.ents[q]
        # 別名をたどる（テンプレートの別名は呼び出し側で扱う） / follow aliases (template aliases are handled by the caller)
        seen = 0
        while e.kind == "alias" and not e.target.args and seen < 8:
            q2 = self.model.resolve(e.target.base, e.ns)
            if q2 is None:
                break
            e = self.model.ents[q2]
            seen += 1
        return e

    def scalar_of(self, ty, scope):
        """値で渡る型なら (fascon, c, size) / (fascon, c, size) for types passed by value"""
        if ty.ptr or ty.args:
            return None
        info = self.scalars.get(ty.base)
        if info is None:
            e = self.resolve_ent(ty, scope)
            if e is not None and e.kind == "alias" and e.target is not None and not e.target.args:
                info = self.scalars.get(e.target.base)
        if info is None:
            return None
        if info.get("size"):
            chk = "static_assert(sizeof(%s) == %d, \"cpp_bridge: %s must be %d bytes (data/cpp_bridge_types.json)\");" % (ty.base, info["size"], ty.base, info["size"])
            if chk not in self.used_size_checks:
                self.used_size_checks.append(chk)
        return info["fascon"], info["c"]

    # ───── 計画 / planning ─────
    def plan(self):
        self.load_headers()
        self.enums = []
        for q in self.d.get("enums") or []:
            e = self.model.ents.get(q)
            if e is None or e.kind != "enum":
                raise BridgeError("%s: enum `%s` not found in the headers" % (self.defname, q))
            self.enums.append(e)
        self.enum_names = {e.qname for e in self.enums}
        self.structs = []
        for q in self.d.get("structs") or []:
            e = self.model.ents.get(q)
            if e is None or e.kind not in ("class",):
                raise BridgeError("%s: struct `%s` not found in the headers" % (self.defname, q))
            self.structs.append(e)
        self.struct_names = {e.qname for e in self.structs}
        classes = self.d.get("classes") or {}
        if isinstance(classes, list):
            classes = {c if isinstance(c, str) else c["name"]: ({} if isinstance(c, str) else c) for c in classes}
        self.classes = []
        for q, spec in classes.items():
            self.classes.append(self.class_of(q, spec or {}))
        self.class_names = {c["qname"]: c for c in self.classes}
        # POD 構造体の並び（入れ子の POD も先に） / POD layouts (nested PODs first)
        self.pods = []
        for e in self.structs:
            self.pod_layout(e, [])
        for c in self.classes:
            self.plan_class(c)

    def class_of(self, q, spec):
        e = self.model.ents.get(q)
        if e is None:
            raise BridgeError("%s: class `%s` not found in the headers" % (self.defname, q))
        cap = int(spec.get("capacity", self.cap_default))
        if cap < 1 or cap > 1 << 20:
            raise BridgeError("%s: the capacity of `%s` must be 1 to 1048576" % (self.defname, q))
        subst = {}
        if e.kind == "template":
            raise BridgeError(
                "%s:%d: `%s` is a class template: Fascon bridges only concrete instances. Add `using Name = %s<...>;` in C++ and list that alias (Tier 2)"
                % (e.fname, e.line, q, q.split("::")[-1])
            )
        cpp_type = q
        body = e
        if e.kind == "alias":
            tgt = e.target
            tq = self.model.resolve(tgt.base, e.ns)
            if tq is None:
                raise BridgeError("%s:%d: the alias `%s` names `%s`, which is not in the headers" % (e.fname, e.line, q, tgt.spell()))
            te = self.model.ents[tq]
            if te.kind == "template":
                if len(tgt.args) != len(te.tparams):
                    raise BridgeError("%s:%d: `%s` gives %d template arguments, `%s` takes %d" % (e.fname, e.line, q, len(tgt.args), tq, len(te.tparams)))
                subst = dict(zip(te.tparams, tgt.args))
            body = te
        elif e.kind != "class":
            raise BridgeError("%s: `%s` is not a class" % (self.defname, q))
        # 継承: 単一の公開の基底だけ / inheritance: a single public base only
        virt = [b for b in body.bases if b[1]]
        if virt:
            raise BridgeError("%s:%d: `%s` has a virtual base class (out of scope): bridge a thin facade class instead" % (body.fname, body.line, q))
        if len(body.bases) > 1:
            raise BridgeError("%s:%d: `%s` uses multiple inheritance (out of scope): bridge a thin facade class instead" % (body.fname, body.line, q))
        methods = list(body.methods)
        if body.bases and body.bases[0][2] == "public":
            bq = self.model.resolve(body.bases[0][0], body.ns)
            if bq is not None and self.model.ents[bq].kind == "class":
                methods += [m for m in self.model.ents[bq].methods if m.kind == "method"]
        only = spec.get("methods")
        return {"qname": q, "e": e, "body": body, "cpp": cpp_type, "flat": flat(q), "cap": cap, "subst": subst, "methods": methods, "only": only, "scope": body.qname}

    def subst_type(self, ty, subst):
        if not subst:
            return ty
        t = ty.copy()
        if t.base in subst and isinstance(subst[t.base], CType):
            s = subst[t.base]
            r = s.copy()
            r.const = r.const or t.const
            r.ptr = s.ptr + t.ptr
            r.ref = t.ref or s.ref
            return r
        t.args = [subst.get(a, a) if isinstance(a, str) else self.subst_type(a, subst) for a in t.args]
        t.args = [a.copy() if isinstance(a, CType) else a for a in t.args]
        return t

    def pod_layout(self, e, stack):
        if e.qname in [p["qname"] for p in self.pods]:
            return
        if e.qname in stack:
            raise BridgeError("%s:%d: `%s` contains itself" % (e.fname, e.line, e.qname))
        if e.bases:
            raise BridgeError("%s:%d: the POD struct `%s` has a base class (Tier 1 takes plain structs only)" % (e.fname, e.line, e.qname))
        if any(getattr(f, "private", False) for f in e.fields):
            raise BridgeError("%s:%d: the POD struct `%s` has private fields (Tier 1 takes plain structs only)" % (e.fname, e.line, e.qname))
        fields = []
        for f in e.fields:
            if f.static:
                continue
            ty = f.ty
            ent = None
            sc = self.scalar_of(ty, e.qname) if not ty.ref else None
            if sc is None and not ty.ptr and not ty.ref:
                ent = self.resolve_ent(ty, e.qname)
            dims = []
            for dexpr in f.dims:
                try:
                    dims.append(int(dexpr.replace("'", "").rstrip("uUlL")))
                except ValueError:
                    raise BridgeError("%s:%d: the array size `%s` of `%s::%s` must be an integer literal" % (e.fname, f.line, dexpr, e.qname, f.name))
            if sc is not None:
                fs, c = sc
                kind = ("scalar", fs, c)
            elif ent is not None and ent.kind == "enum":
                if ent.qname not in self.enum_names:
                    self.enums.append(ent)
                    self.enum_names.add(ent.qname)
                fs, c = self.enum_under(ent)
                kind = ("scalar", fs, c)
            elif ent is not None and ent.kind == "class":
                self.pod_layout(ent, stack + [e.qname])
                kind = ("pod", flat(ent.qname), flat(ent.qname) + "_fascon")
            else:
                raise BridgeError(
                    "%s:%d: the field `%s::%s` has the type `%s`, which is not a Tier 1 type (int8_t..uint64_t, bool, float, double, enums, POD structs)"
                    % (e.fname, f.line, e.qname, f.name, ty.spell())
                )
            fields.append({"name": f.name, "kind": kind, "dims": dims})
        if not fields:
            raise BridgeError("%s:%d: the POD struct `%s` has no fields" % (e.fname, e.line, e.qname))
        self.pods.append({"qname": e.qname, "flat": flat(e.qname), "fields": fields, "line": e.line, "fname": e.fname})
        if e.qname not in self.struct_names:
            self.struct_names.add(e.qname)

    def enum_under(self, ent):
        if ent.underlying is None:
            return "i32", "int32_t"
        sc = self.scalar_of(ent.underlying, ent.ns)
        if sc is None:
            raise BridgeError("%s:%d: the underlying type `%s` of `%s` is not an integer type of the table" % (ent.fname, ent.line, ent.underlying.spell(), ent.qname))
        return sc

    def is_pod(self, ent):
        return ent is not None and ent.qname in self.struct_names

    # ───── 引数 / parameters ─────
    def map_params(self, c, m, raw, used):
        """C++ の引数の列 → Param の列（ポインタ + 長さは 1 つにまとめる） / C++ parameters → Params (pointer + length merge)"""
        out = []
        k = 0
        scope = c["scope"]
        while k < len(raw):
            ty, pname = raw[k]
            ty = self.subst_type(ty, c["subst"])
            p = Param()
            key = "%s::%s.%s" % (c["qname"], m.name, pname)
            nxt = raw[k + 1] if k + 1 < len(raw) else None
            nxt_ty = self.subst_type(nxt[0], c["subst"]) if nxt else None
            # ポインタ + 長さ / pointer + length
            if len(ty.ptr) == 1 and not ty.ref and nxt is not None and not nxt_ty.ptr and not nxt_ty.ref and self.scalar_of(nxt_ty, scope) is not None and self.is_length_name(nxt[1], pname):
                el = CType(ty.base, ty.args, False)
                elem = self.elem_of(el, scope, m, c)
                writable = not ty.const
                fsn = fs_ident(pname, used)
                if elem["fs"] == "u8" and key not in self.lengths:
                    self.window(p, fsn, writable)
                    p.cpp_arg = "%s->p, static_cast<%s>(%s->n)" % (fsn, nxt_ty.spell(), fsn)
                else:
                    n = self.length_of(key, c, m, pname)
                    self.array(p, fsn, elem, n, writable)
                    p.cpp_arg = "%s, static_cast<%s>(%d)" % (self.cpp_ptr_arg(fsn, elem, writable), nxt_ty.spell(), n)
                p.consumes = 2
                out.append(p)
                k += 2
                continue
            fsn = fs_ident(pname, used)
            p.fs_name = fsn
            # std::span<T> / std::span<T, N>
            if ty.base in self.tt["spans"]["templates"] and ty.args and not ty.ptr:
                self.uses_span = True
                et = ty.args[0]
                if not isinstance(et, CType):
                    raise BridgeError("%s: %s: cannot read the span `%s`" % (c["qname"], m.name, ty.spell()))
                writable = not et.const
                el = CType(et.base, et.args, False)
                elem = self.elem_of(el, scope, m, c)
                extent = None
                if len(ty.args) > 1:
                    try:
                        extent = int(str(ty.args[1]).replace("'", "").rstrip("uUlL"))
                    except ValueError:
                        extent = None
                span_t = "std::span<%s%s%s>" % ("" if writable else "const ", elem["cpp"], (", %d" % extent) if extent else "")
                if elem["fs"] == "u8" and extent is None and key not in self.lengths:
                    self.window(p, fsn, writable)
                    p.cpp_arg = "%s(%s->p, static_cast<std::size_t>(%s->n))" % (span_t, fsn, fsn)
                else:
                    n = extent or self.length_of(key, c, m, pname)
                    self.array(p, fsn, elem, n, writable)
                    p.cpp_arg = "%s(%s, %d)" % (span_t, self.cpp_ptr_arg(fsn, elem, writable), n)
                out.append(p)
                k += 1
                continue
            base_ent = None
            sc = self.scalar_of(CType(ty.base, ty.args), scope) if not ty.args else None
            if sc is None:
                base_ent = self.resolve_ent(CType(ty.base), scope)
            # 値・const 参照のスカラー / scalars by value or const reference
            if sc is not None and not ty.ptr and (ty.ref == "" or (ty.ref == "&" and ty.const)):
                fs, cty = sc
                p.fs_type = p.ext_type = fs
                p.ext_arg = fsn
                p.c_params = [(cty, fsn)]
                p.cpp_arg = "static_cast<%s>(%s)" % (ty.base, fsn) if self.scalars.get(ty.base, {}).get("size") else fsn
                p.tag = fs
            # スカラーへの非 const 参照・ポインタ（1 つの値） / a non-const reference or pointer to one scalar
            elif sc is not None and ((ty.ref == "&" and not ty.const) or (len(ty.ptr) == 1 and not ty.ref)):
                fs, cty = sc
                writable = not ty.const
                if len(ty.ptr) == 1 and key in self.lengths:
                    elem = {"fs": fs, "c": cty, "cpp": ty.base, "pod": False}
                    self.array(p, fsn, elem, int(self.lengths[key]), writable)
                    p.cpp_arg = self.cpp_ptr_arg(fsn, elem, writable)
                else:
                    p.fs_type = p.ext_type = ("&mut " if writable else "&") + fs
                    p.ext_arg = fsn
                    p.c_params = [(("" if writable else "const ") + cty + " *", fsn)]
                    # 幅が処理系で変わる型（int など）は C の型と同じ幅を static_assert で確かめてから読み替える
                    # types whose width depends on the platform (int and the like) are reinterpreted after the static_assert
                    # on their width
                    ptr = ("reinterpret_cast<%s%s *>(%s)" % ("" if writable else "const ", ty.base, fsn)) if self.scalars.get(ty.base, {}).get("size") else fsn
                    p.cpp_arg = ("*" + ptr) if ty.ref else ptr
                    p.tag = ("mut_" if writable else "ref_") + fs
            elif base_ent is not None and base_ent.kind == "enum" and not ty.ptr and (ty.ref == "" or ty.const):
                if base_ent.qname not in self.enum_names:
                    self.enums.append(base_ent)
                    self.enum_names.add(base_ent.qname)
                fs, cty = self.enum_under(base_ent)
                p.fs_type = p.ext_type = fs
                p.ext_arg = fsn
                p.c_params = [(cty, fsn)]
                p.cpp_arg = "static_cast<%s>(%s)" % (base_ent.qname, fsn)
                p.tag = flat(base_ent.qname).split("_")[-1]
            elif base_ent is not None and self.is_pod(base_ent) and len(ty.ptr) <= 1 and not (ty.ptr and ty.ref):
                pod = flat(base_ent.qname)
                writable = (ty.ref == "&" and not ty.const) or (len(ty.ptr) == 1 and not ty.const)
                if ty.ref == "" and not ty.ptr:
                    writable = False
                p.fs_type = p.ext_type = ("&mut " if writable else "&") + pod
                p.ext_arg = fsn
                p.c_params = [(("" if writable else "const ") + base_ent.qname + " *", fsn)]
                p.cpp_arg = fsn if ty.ptr else "*" + fsn
                p.tag = ("mut_" if writable else "") + pod.split("_")[-1]
            elif base_ent is not None and base_ent.qname in self.class_names and not ty.ptr and ty.ref == "&":
                oc = self.class_names[base_ent.qname]
                p.fs_type = "Id<@cpp_%s>" % oc["flat"]
                p.ext_type = "u32"
                p.ext_arg = "@cpp_%s[%s]" % (oc["flat"], fsn)
                p.c_params = [("uint32_t", fsn)]
                p.cpp_arg = "*%s_at(%s)" % (oc["flat"], fsn)
                p.tag = oc["flat"].split("_")[-1]
            else:
                return None, "the parameter `%s %s` is not a Tier 1 / 2 type" % (ty.spell(), pname)
            out.append(p)
            k += 1
        return out, None

    def is_length_name(self, n, ptr_name):
        names = self.tt["spans"]["length_names"]
        return n in names or n in (ptr_name + "_len", ptr_name + "_size", ptr_name + "_count", ptr_name + "_n") or n.startswith("num_")

    def length_of(self, key, c, m, pname):
        if key not in self.lengths:
            raise BridgeError(
                "%s: `%s::%s` takes `%s` as a pointer and a length of elements other than uint8_t: give the fixed length in \"lengths\": {\"%s\": N} (it becomes &[T; N])"
                % (self.defname, c["qname"], m.name, pname, key)
            )
        return int(self.lengths[key])

    def elem_of(self, el, scope, m, c):
        sc = self.scalar_of(el, scope)
        if sc is not None:
            return {"fs": sc[0], "c": sc[1], "cpp": el.base, "pod": False}
        ent = self.resolve_ent(el, scope)
        if ent is not None and self.is_pod(ent):
            return {"fs": flat(ent.qname), "c": ent.qname, "cpp": ent.qname, "pod": True}
        raise BridgeError("%s: `%s::%s`: the element type `%s` of a view is not a Tier 1 type" % (self.defname, c["qname"], m.name, el.spell()))

    def window(self, p, fsn, writable):
        self.uses_window = True
        p.fs_name = fsn
        p.fs_type = p.ext_type = "&mut [u8]" if writable else "&[u8]"
        p.ext_arg = fsn
        p.c_params = [(("" if writable else "const ") + "f20_slice_t *", fsn)]
        p.tag = "mut_u8s" if writable else "u8s"

    def array(self, p, fsn, elem, n, writable):
        p.fs_name = fsn
        p.fs_type = p.ext_type = "%s[%s; %d]" % ("&mut " if writable else "&", elem["fs"], n)
        p.ext_arg = fsn
        p.c_params = [(("" if writable else "const ") + elem["c"] + " *", fsn)]
        p.tag = "%s%sx%d" % ("mut_" if writable else "", elem["fs"].split("_")[-1], n)

    def cpp_ptr_arg(self, fsn, elem, writable):
        if elem["c"] != elem["cpp"] and not elem["pod"]:
            return "reinterpret_cast<%s%s *>(%s)" % ("" if writable else "const ", elem["cpp"], fsn)
        return fsn

    # ───── 戻り値 / results ─────
    def map_ret(self, c, ty):
        ty = self.subst_type(ty, c["subst"])
        scope = c["scope"]
        if ty.base == "void" and not ty.ptr:
            return Ret("void"), None
        if ty.ptr or ty.ref:
            return None, "returns `%s`: a pointer or reference of unclear ownership (out of scope; return a value or a POD struct from a facade)" % ty.spell()
        sc = self.scalar_of(ty, scope)
        if sc is not None:
            return Ret("scalar", sc[0], sc[1], "static_cast<%s>(%%s)" % sc[1] if self.scalars.get(ty.base, {}).get("size") else "%s"), None
        ent = self.resolve_ent(ty, scope)
        if ent is not None and ent.kind == "enum":
            if ent.qname not in self.enum_names:
                self.enums.append(ent)
                self.enum_names.add(ent.qname)
            fs, cty = self.enum_under(ent)
            return Ret("scalar", fs, cty, "static_cast<%s>(%%s)" % cty), None
        if ent is not None and self.is_pod(ent):
            return Ret("pod", flat(ent.qname), ent.qname), None
        return None, "returns `%s`, which is not a Tier 1 / 2 type (objects, strings, containers and iterators stay on the C++ side; use a facade)" % ty.spell()

    # ───── クラス / classes ─────
    def plan_class(self, c):
        fns = []
        body = c["body"]
        cname_short = c["e"].qname.split("::")[-1]
        dtors = [m for m in body.methods if m.kind == "dtor"]
        if dtors and (dtors[0].access != "public" or dtors[0].deleted):
            raise BridgeError("%s:%d: the destructor of `%s` is not public (the slot table must be able to destroy objects)" % (body.fname, dtors[0].line, c["qname"]))
        groups = {}
        cands = []
        for m in c["methods"]:
            if m.access != "public" or m.deleted or m.operator:
                if m.operator and m.access == "public":
                    self.warn("%s: operators are not bridged (write named member functions in a facade)" % c["qname"])
                continue
            if m.kind == "dtor":
                continue
            if c["only"] is not None and m.kind == "method" and m.name not in c["only"]:
                continue
            if m.kind == "ctor":
                # コピー・ムーブのコンストラクタは対象外 / copy and move constructors are left out
                if len(m.params) == 1 and m.params[0][0].base.split("::")[-1] in (cname_short, body.qname.split("::")[-1]) and m.params[0][0].ref:
                    continue
                if any(x.pure for x in body.methods):
                    self.warn("%s: abstract (pure virtual members): no constructor is bridged" % c["qname"])
                    continue
            if getattr(m, "variadic", False):
                self.warn("%s::%s: variadic functions are not bridged" % (c["qname"], m.name))
                continue
            cands.append(m)
            key = "new" if m.kind == "ctor" else m.name
            groups.setdefault(key, []).append(m)
        if not any(m.kind == "ctor" for m in cands) and not any(m.kind == "ctor" for m in body.methods):
            # 暗黙の既定コンストラクタ / the implicit default constructor
            imp = Method("ctor", cname_short, None, [], body.line)
            imp.noexcept = False
            cands.insert(0, imp)
            groups.setdefault("new", []).insert(0, imp)
        for m in cands:
            key = "new" if m.kind == "ctor" else m.name
            used = set()
            ps, why = self.map_params(c, m, m.params, used)
            if ps is None:
                self.warn("%s::%s (line %d) not bridged: %s" % (c["qname"], m.name, m.line, why))
                continue
            ret = Ret("void")
            if m.kind == "method":
                ret, why = self.map_ret(c, m.ret)
                if ret is None:
                    self.warn("%s::%s (line %d) not bridged: %s" % (c["qname"], m.name, m.line, why))
                    continue
            suffix = ""
            if len(groups[key]) > 1:
                suffix = "_" + ("_".join(p.tag for p in ps) or "void")
            fname = key + suffix
            if not m.noexcept:
                self.throws = True
            fns.append({"m": m, "params": ps, "ret": ret, "name": fname, "used": used})
        names = [f["name"] for f in fns]
        dup = sorted(set(n for n in names if names.count(n) > 1))
        if dup:
            raise BridgeError("%s: the overloads of `%s` map to the same Fascon types: %s" % (self.defname, c["qname"], ", ".join(dup)))
        c["fns"] = fns

    # ───────────── C++ のグルー / the C++ glue ─────────────
    def cpp_sig_comment(self, c, m):
        def one(t, n):
            s = self.subst_type(t, c["subst"]).spell()
            return (s + n) if s.endswith("*") or s.endswith("&") else (s + " " + n)

        ps = ", ".join(one(t, n) for t, n in m.params)
        if m.kind == "ctor":
            return "%s(%s)%s" % (c["qname"].split("::")[-1], ps, " noexcept" if m.noexcept else "")
        r = self.subst_type(m.ret, c["subst"]).spell() if m.ret else ""
        return "%s%s %s(%s)%s%s" % ("static " if m.static else "", r, m.name, ps, " const" if m.const else "", " noexcept" if m.noexcept else "")

    def emit_cpp(self):
        L = []
        w = L.append
        w("// %s_bridge.cpp — tools/cpp_bridge.py (Fascon %s) が %s から作った C++ 側のグルー。手で直さない" % (self.name, VERSION, self.defname))
        w("// %s_bridge.cpp — the C++ glue made by tools/cpp_bridge.py (Fascon %s) from %s; do not edit" % (self.name, VERSION, self.defname))
        w("//")
        w("// 境界の決まり / the rules of the boundary:")
        w("//   - C++ のオブジェクトは下の固定長のスロット表に配置 new で置く（new / malloc なし）。Fascon は Id<@cpp_<Class>> だけを持つ")
        w("//     C++ objects live in the fixed slot tables below, built with placement new (no new / malloc); Fascon holds")
        w("//     Id<@cpp_<Class>> only")
        w("//   - Fascon の世代の検査が古い Id を止める（0x000D）。ここに届いたスロットも確かめ、無効なら同じ 0x000D で止める")
        w("//     the Fascon generation check stops stale Ids (0x000D); slots arriving here are checked again and stop with the")
        w("//     same 0x000D when invalid")
        w("//   - 例外は境界の外へ出さない: noexcept でない関数は try / catch で捕まえ、FaultError の番号（errno と同じ値）を返す")
        w("//     exceptions never leave the boundary: functions that are not noexcept catch them and return a FaultError code")
        w("//     (the errno values)")
        w("//   - ビュー（f20_slice_t * と T *）は呼び出しの間だけ使い、ポインタをどこにも残さない")
        w("//     views (f20_slice_t * and T *) are used for the call only and the pointers are never kept")
        w("//")
        w("// 翻訳 / build: c++ -std=c++%s -c %s_bridge.cpp -I<the folder of fascon2_rt.h> -I<the folder of the headers>" % ("20" if self.uses_span else "17", self.name))
        w("")
        inc = self.d.get("include") or self.d.get("headers") or []
        for h in inc:
            w('#include "%s"' % h)
        w("")
        std = {"<cstddef>", "<cstdint>", "<memory>", "<new>", "<type_traits>"}
        if self.uses_span:
            std.add("<span>")
        if self.throws:
            for x in self.exc_list():
                if x.get("header"):
                    std.add(x["header"])
        for h in sorted(std):
            w("#include %s" % h)
        w("")
        w('#include "fascon2_rt.h"  // f20_slice_t・fascon_plat_kernel_panic・FASCON_PANIC_STALE_ID（C のリンケージ / C linkage）')
        w("")
        if self.used_size_checks:
            w("// 幅が処理系で変わる型の確認（data/cpp_bridge_types.json の size） / checks for types whose width depends on the")
            w("// platform (size in data/cpp_bridge_types.json)")
            for chk in self.used_size_checks:
                w(chk)
            w("")
        # POD
        for pd in self.pods:
            self.emit_pod_checks(w, pd)
        for e in self.enums:
            fs, cty = self.enum_under(e)
            w("static_assert(sizeof(%s) == sizeof(%s), \"cpp_bridge: enum %s crosses as %s\");" % (e.qname, cty, e.qname, fs))
        if self.enums:
            w("")
        w("namespace {")
        w("")
        if self.throws:
            w("// いま捕まえている例外 → FaultError の番号（上から順。派生クラスが先） / the exception being handled → a FaultError")
            w("// code (top to bottom; derived classes first)")
            w("int32_t fault_of_exception() noexcept {")
            w("    try {")
            w("        throw;")
            for x in self.exc_list():
                w("    } catch (const %s &) {" % x["cpp"])
                w("        return %d;  // %s" % (self.faults[x["fault"]], x["fault"]))
            w("    } catch (...) {")
            w("        return %d;  // EIO" % self.faults["EIO"])
            w("    }")
            w("}")
            w("")
        for c in self.classes:
            f, q, cap = c["flat"], c["cpp"], c["cap"]
            w("// ───── %s: %d スロット / %d slots ─────" % (q, cap, cap))
            w("constexpr uint32_t %s_CAP = %du;" % (f, cap))
            w("alignas(%s) unsigned char %s_store[%s_CAP][sizeof(%s)];" % (q, f, f, q))
            w("bool %s_live[%s_CAP];" % (f, f))
            w("")
            w("// 生きているスロットのオブジェクト（無効なら 0x000D で止める） / the object of a live slot (0x000D when invalid)")
            w("%s *%s_at(uint32_t slot) {" % (q, f))
            w("    if (slot >= %s_CAP || !%s_live[slot]) {" % (f, f))
            w('        fascon_plat_kernel_panic(FASCON_PANIC_STALE_ID, "cpp_bridge %s: a slot that holds no object");' % q)
            w("    }")
            w("    return std::launder(reinterpret_cast<%s *>(%s_store[slot]));" % (q, f))
            w("}")
            if any(fn["m"].kind == "ctor" for fn in c["fns"]):
                w("")
                w("// 空いているスロット（無ければ -1） / a free slot (-1 when there is none)")
                w("int64_t %s_free_slot() {" % f)
                w("    for (uint32_t i = 0; i < %s_CAP; i++) {" % f)
                w("        if (!%s_live[i]) {" % f)
                w("            return static_cast<int64_t>(i);")
                w("        }")
                w("    }")
                w("    return -1;")
                w("}")
            w("")
        w("}  // namespace")
        w("")
        w('extern "C" {')
        for c in self.classes:
            f, q = c["flat"], c["cpp"]
            w("")
            w("// ════ %s ════" % q)
            for fn in c["fns"]:
                self.emit_cpp_fn(w, c, fn)
            w("")
            w("// ~%s()" % q.split("::")[-1])
            w("void %sbridge_%s_delete(uint32_t cpp_slot) {" % (self.cprefix, f))
            w("    %s *self = %s_at(cpp_slot);" % (q, f))
            w("    std::destroy_at(self);")
            w("    %s_live[cpp_slot] = false;" % f)
            w("}")
        w("")
        w('}  // extern "C"')
        return "\n".join(L) + "\n"

    def exc_list(self):
        out = []
        for x in self.d.get("exceptions") or []:
            if x.get("fault") not in self.faults:
                raise BridgeError("%s: unknown fault `%s` for `%s` (one of %s)" % (self.defname, x.get("fault"), x.get("cpp"), ", ".join(sorted(self.faults))))
            out.append(x)
        out += self.tt["exceptions"]["list"]
        return out

    def emit_pod_checks(self, w, pd):
        q = pd["qname"]
        f = pd["flat"]
        w("// POD %s ↔ Fascon #[stable_abi] struct %s: Fascon の生成 C と同じ並びの写し / a copy with the layout of the" % (q, f))
        w("// struct in the generated C")
        w("struct %s_fascon {" % f)
        for fd in pd["fields"]:
            k = fd["kind"]
            dims = "".join("[%d]" % n for n in fd["dims"])
            w("    %s %s%s;" % (k[2], fd["name"], dims))
        w("};")
        w("static_assert(std::is_standard_layout_v<%s> && std::is_trivially_copyable_v<%s>, \"cpp_bridge: %s must be a POD struct\");" % (q, q, q))
        w("static_assert(sizeof(%s) == sizeof(%s_fascon) && alignof(%s) == alignof(%s_fascon), \"cpp_bridge: the size of %s differs from #[stable_abi] %s\");" % (q, f, q, f, q, f))
        for fd in pd["fields"]:
            w("static_assert(offsetof(%s, %s) == offsetof(%s_fascon, %s), \"cpp_bridge: %s::%s is not where #[stable_abi] %s has it\");" % (q, fd["name"], f, fd["name"], q, fd["name"], f))
        w("")

    def emit_cpp_fn(self, w, c, fn):
        m, ps, ret = fn["m"], fn["params"], fn["ret"]
        f, q = c["flat"], c["cpp"]
        cname = "%sbridge_%s_%s" % (self.cprefix, f, fn["name"])
        cparams = []
        if m.kind == "method" and not m.static:
            cparams.append("uint32_t cpp_slot")
        for p in ps:
            for ct, n in p.c_params:
                cparams.append("%s%s%s" % (ct, "" if ct.endswith("*") else " ", n))
        args = ", ".join(p.cpp_arg for p in ps)
        w("")
        w("// %s" % self.cpp_sig_comment(c, m))
        if m.kind == "ctor":
            w("// → スロットの番号（0〜%d）か -errno / the slot number (0..%d) or -errno" % (c["cap"] - 1, c["cap"] - 1))
            w("int64_t %s(%s) {" % (cname, ", ".join(cparams) or "void"))
            w("    const int64_t cpp_slot = %s_free_slot();" % f)
            w("    if (cpp_slot < 0) {")
            w("        return -%d;  // ENOMEM: スロットが満杯 / the slots are full" % self.faults["ENOMEM"])
            w("    }")
            new = "::new (static_cast<void *>(%s_store[cpp_slot])) %s(%s);" % (f, q, args)
            if m.noexcept:
                w("    %s" % new)
            else:
                w("    try {")
                w("        %s" % new)
                w("    } catch (...) {")
                w("        return -fault_of_exception();")
                w("    }")
            w("    %s_live[cpp_slot] = true;" % f)
            w("    return cpp_slot;")
            w("}")
            return
        call = ("%s::%s(%s)" % (q, m.name, args)) if m.static else ("self->%s(%s)" % (m.name, args))
        self_line = None if m.static else "    %s%s *self = %s_at(cpp_slot);" % ("const " if m.const else "", q, f)
        if m.noexcept:
            if ret.kind == "void":
                w("void %s(%s) {" % (cname, ", ".join(cparams) or "void"))
                if self_line:
                    w(self_line)
                w("    %s;" % call)
            elif ret.kind == "scalar":
                w("%s %s(%s) {" % (ret.c_type, cname, ", ".join(cparams) or "void"))
                if self_line:
                    w(self_line)
                w("    return %s;" % (ret.conv % call))
            else:
                cparams.append("%s *cpp_out" % ret.c_type)
                w("void %s(%s) {" % (cname, ", ".join(cparams)))
                if self_line:
                    w(self_line)
                w("    *cpp_out = %s;" % call)
            w("}")
            return
        # 例外を捕まえる形 / the form that catches exceptions
        if ret.kind != "void":
            cparams.append("%s *cpp_out" % ret.c_type)
        w("// → 0 = 成功、ほか = FaultError の番号 / 0 = success, others = a FaultError code")
        w("int32_t %s(%s) {" % (cname, ", ".join(cparams) or "void"))
        if self_line:
            w(self_line)
        w("    try {")
        if ret.kind == "void":
            w("        %s;" % call)
        elif ret.kind == "scalar":
            w("        *cpp_out = %s;" % (ret.conv % call))
        else:
            w("        *cpp_out = %s;" % call)
        w("    } catch (...) {")
        w("        return fault_of_exception();")
        w("    }")
        w("    return 0;")
        w("}")

    # ───────────── Fascon の包み / the Fascon bindings ─────────────
    def emit_fsc(self):
        L = []
        w = L.append
        w("// %s_bridge.fsc — tools/cpp_bridge.py (Fascon %s) が %s から作った Fascon 側のモジュール。手で直さない" % (self.name, VERSION, self.defname))
        w("// %s_bridge.fsc — the Fascon module made by tools/cpp_bridge.py (Fascon %s) from %s; do not edit" % (self.name, VERSION, self.defname))
        w("//")
        w("// 使い方 / usage: `import %s;` を書いて %s::<名前> で呼ぶ。C++ 側は %s_bridge.cpp と一緒にリンクする" % (self.module, self.module, self.name))
        w("//   write `import %s;` and call %s::<name>; link %s_bridge.cpp on the C++ side" % (self.module, self.module, self.name))
        w("//   (import の道を変えたら定義ファイルの \"module\" も変えて作り直す。C の名前の接頭辞 %s が変わるため)" % self.cprefix)
        w("//   (if the import path changes, change \"module\" in the definition file and regenerate: the C name prefix %s" % self.cprefix)
        w("//   follows it)")
        w("//")
        w("// C++ のオブジェクトは C++ 側のスロット表にあり、ここでは arena @cpp_<Class>: u32[N] の世代つきの Id がその番号を")
        w("// 持つ。破棄した後の古い Id は @cpp_<Class>[id] の世代の検査で C++ へ届く前に止まる（パニック 0x000D）")
        w("// C++ objects live in the slot tables on the C++ side; here the generation-tagged Ids of arena @cpp_<Class>: u32[N]")
        w("// hold their numbers. A stale Id after destruction stops at the generation check of @cpp_<Class>[id] before C++ is")
        w("// reached (panic 0x000D)")
        w("")
        for pd in self.pods:
            w("// ───── POD %s ─────" % pd["qname"])
            w("#[stable_abi]")
            fields = []
            for fd in pd["fields"]:
                t = fd["kind"][1]
                for n in reversed(fd["dims"]):
                    t = "[%s; %d]" % (t, n)
                fields.append("%s: %s" % (fd["name"], t))
            w("struct %s { %s }" % (pd["flat"], ", ".join(fields)))
            w("")
            w("// すべて 0 の %s / %s with every field zero" % (pd["flat"], pd["flat"]))
            w("fn %s_zero() -> %s {" % (pd["flat"], pd["flat"]))
            w("    %s" % self.zero_of_pod(pd))
            w("}")
            w("")
        for e in self.enums:
            fs, _ = self.enum_under(e)
            w("// ───── enum %s%s : %s ─────" % ("class " if e.scoped else "", e.qname, fs))
            for nm, v in e.enumerators:
                w("const %s_%s: %s = %d;" % (flat(e.qname), nm, fs, v))
            w("")
        for c in self.classes:
            f = c["flat"]
            w("// ════ %s（%d スロット / %d slots） ════" % (c["cpp"], c["cap"], c["cap"]))
            w("arena @cpp_%s: u32[%d];" % (f, c["cap"]))
            w("")
            # extern 宣言 / extern declarations
            for fn in c["fns"]:
                w(self.fsc_extern(c, fn))
            w("extern \"C\" fn bridge_%s_delete(cpp_slot: u32);" % f)
            w("")
            for fn in c["fns"]:
                self.fsc_wrapper(w, c, fn)
            w("// %s を破棄してスロットを返す。この後の古い Id は 0x000D で止まる / destroy the %s and give the" % (c["cpp"], c["cpp"]))
            w("// slot back; the stale Id stops with 0x000D afterwards")
            w("fn %s_delete(obj: Id<@cpp_%s>) {" % (f, f))
            w("    bridge_%s_delete(@cpp_%s[obj]);" % (f, f))
            w("    @cpp_%s.free(obj);" % f)
            w("}")
            w("")
        text = "\n".join(L).rstrip("\n") + "\n"
        if "'" in text:
            raise BridgeError("internal: a single quote slipped into the Fascon output")
        return text

    def zero_of_pod(self, pd):
        parts = []
        for fd in pd["fields"]:
            k = fd["kind"]
            if k[0] == "pod":
                z = "%s_zero()" % k[1]
            else:
                z = self.fsinfo[k[1]]["zero"]
            for n in reversed(fd["dims"]):
                z = "[%s; %d]" % (z, n)
            parts.append("%s: %s" % (fd["name"], z))
        return "%s { %s }" % (pd["flat"], ", ".join(parts))

    def fsc_extern(self, c, fn):
        m, ps, ret = fn["m"], fn["params"], fn["ret"]
        f = c["flat"]
        args = []
        if m.kind == "method" and not m.static:
            args.append("cpp_slot: u32")
        for p in ps:
            args.append("%s: %s" % (p.fs_name, p.ext_type))
        if m.kind == "ctor":
            r = " -> i64"
        elif m.noexcept:
            if ret.kind == "scalar":
                r = " -> %s" % ret.fs_type
            elif ret.kind == "pod":
                args.append("cpp_out: &mut %s" % ret.fs_type)
                r = ""
            else:
                r = ""
        else:
            if ret.kind != "void":
                args.append("cpp_out: &mut %s" % ret.fs_type)
            r = " -> i32"
        return "extern \"C\" fn bridge_%s_%s(%s)%s;" % (f, fn["name"], ", ".join(args), r)

    def fsc_wrapper(self, w, c, fn):
        m, ps, ret = fn["m"], fn["params"], fn["ret"]
        f = c["flat"]
        sig = []
        ext_args = []
        if m.kind == "method" and not m.static:
            sig.append("obj: Id<@cpp_%s>" % f)
            ext_args.append("@cpp_%s[obj]" % f)
        for p in ps:
            sig.append("%s: %s" % (p.fs_name, p.fs_type))
            ext_args.append(p.ext_arg)
        name = "%s_%s" % (f, fn["name"])
        w("// C++: %s" % self.cpp_sig_comment(c, m).replace("'", ""))
        if m.kind == "ctor":
            w("fn %s(%s) -> Result<Id<@cpp_%s>, FaultError> {" % (name, ", ".join(sig), f))
            w("    let cpp_r = bridge_%s_%s(%s);" % (f, fn["name"], ", ".join(ext_args)))
            w("    if cpp_r < 0 {")
            w("        return Err(fault(0 - cpp_r));")
            w("    }")
            w("    match @cpp_%s.alloc(cpp_r as u32) {" % f)
            w("        Some(id) => Ok(id),")
            w("        None => {")
            w("            bridge_%s_delete(cpp_r as u32);" % f)
            w("            Err(ENOMEM)")
            w("        }")
            w("    }")
            w("}")
            w("")
            return
        call = "bridge_%s_%s(%s)" % (f, fn["name"], ", ".join(ext_args))
        if m.noexcept:
            if ret.kind == "void":
                w("fn %s(%s) {" % (name, ", ".join(sig)))
                w("    %s;" % call)
            elif ret.kind == "scalar":
                w("fn %s(%s) -> %s {" % (name, ", ".join(sig), ret.fs_type))
                w("    %s" % call)
            else:
                w("fn %s(%s) -> %s {" % (name, ", ".join(sig), ret.fs_type))
                w("    let mut cpp_out = %s_zero();" % ret.fs_type)
                w("    bridge_%s_%s(%s);" % (f, fn["name"], ", ".join(ext_args + ["&mut cpp_out"])))
                w("    cpp_out")
            w("}")
            w("")
            return
        if ret.kind == "void":
            w("fn %s(%s) -> Result<(), FaultError> {" % (name, ", ".join(sig)))
            w("    let cpp_rc = %s;" % call)
            w("    if cpp_rc != 0 {")
            w("        return Err(fault(cpp_rc as i64));")
            w("    }")
            w("    Ok(())")
        else:
            w("fn %s(%s) -> Result<%s, FaultError> {" % (name, ", ".join(sig), ret.fs_type))
            if ret.kind == "scalar":
                w("    let mut cpp_out: %s = %s;" % (ret.fs_type, self.fsinfo[ret.fs_type]["zero"]))
            else:
                w("    let mut cpp_out = %s_zero();" % ret.fs_type)
            w("    let cpp_rc = bridge_%s_%s(%s);" % (f, fn["name"], ", ".join(ext_args + ["&mut cpp_out"])))
            w("    if cpp_rc != 0 {")
            w("        return Err(fault(cpp_rc as i64));")
            w("    }")
            w("    Ok(cpp_out)")
        w("}")
        w("")

    def summary(self):
        lines = []
        for c in self.classes:
            lines.append("  %s → arena @cpp_%s: u32[%d], %d function(s) + %s_delete" % (c["cpp"], c["flat"], c["cap"], len(c["fns"]), c["flat"]))
            for fn in c["fns"]:
                lines.append("    %s_%s%s" % (c["flat"], fn["name"], "" if fn["m"].noexcept else "  (Result<.., FaultError>: may throw)"))
        for pd in self.pods:
            lines.append("  POD %s → #[stable_abi] struct %s" % (pd["qname"], pd["flat"]))
        for e in self.enums:
            lines.append("  enum %s → %d const(s)" % (e.qname, len(e.enumerators)))
        return "\n".join(lines)


def load_definition(path):
    if path.endswith(".toml"):
        try:
            import tomllib
        except ImportError:
            raise BridgeError("TOML definitions need Python 3.11 or later (tomllib); use JSON instead")
        with open(path, "rb") as f:
            return tomllib.load(f)
    with open(path, encoding="utf-8") as f:
        return json.load(f)


def main(argv=None):
    ap = argparse.ArgumentParser(description="make the C++ glue and the Fascon bindings for C++ classes (Fascon 1.0)")
    ap.add_argument("definition", help="the definition file (.json or .toml)")
    ap.add_argument("--out-dir", default=None, help="where to write <name>_bridge.cpp / .fsc (default: next to the definition)")
    ap.add_argument("--types", default=DEFAULT_TYPES, help="the type table (default: data/cpp_bridge_types.json)")
    ap.add_argument("--check", action="store_true", help="write nothing; exit 1 when the files on disk differ")
    a = ap.parse_args(argv)
    try:
        d = load_definition(a.definition)
        b = Bridge(d, a.definition, a.types)
        b.plan()
        cpp = b.emit_cpp()
        fsc = b.emit_fsc()
    except (BridgeError, OSError, ValueError, KeyError) as e:
        print("cpp_bridge: error: %s" % e, file=sys.stderr)
        return 2
    out = a.out_dir or os.path.dirname(os.path.abspath(a.definition))
    files = {os.path.join(out, "%s_bridge.cpp" % b.name): cpp, os.path.join(out, "%s_bridge.fsc" % b.name): fsc}
    for msg in b.warnings:
        print("cpp_bridge: note: %s" % msg, file=sys.stderr)
    if a.check:
        bad = 0
        for p, text in files.items():
            old = open(p, encoding="utf-8").read() if os.path.isfile(p) else None
            if old != text:
                bad += 1
                print("cpp_bridge: differs: %s" % p)
        return 1 if bad else 0
    os.makedirs(out, exist_ok=True)
    for p, text in files.items():
        with open(p, "w", encoding="utf-8", newline="\n") as f:
            f.write(text)
        print("generated: %s" % p)
    print(b.summary())
    return 0


if __name__ == "__main__":
    sys.exit(main())
