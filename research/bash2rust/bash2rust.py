#!/usr/bin/env python3
"""bash2rust: annotated bash functions -> Rust (research prototype).

Bash stays the source of truth. A function opts in with one comment line right above it:

    #@rs NAME(PARAM, ...) -> KIND

PARAM   $1 / $1:name   a positional argument (Rust param `name`, default arg1)
        %var           a global the function reads, passed in as a parameter
        @tty1          the answer to [[ -t 1 ]], passed in (an effect made explicit)
KIND    str            the function's stdout is its value          -> String
        bool           the function's exit status is its value     -> bool
        str! / bool!   ...and it may call `die MSG [CODE]`          -> Result<_, Die>

A global constant opts in with `#@rs const` right above `NAME='...'`.

Usage:
    bash2rust.py emit  SCRIPT OUTDIR   # write OUTDIR/src/{generated.rs,bin/probe.rs}, list blockers
    bash2rust.py check SCRIPT          # census: every function, annotated or not, with blockers
"""
import json, re, sys
import tree_sitter_bash as tsb
from tree_sitter import Language, Parser

PARSER = Parser(Language(tsb.language()))


class Ctx:
    def __init__(self, src, name, params, kind, may_die, known):
        self.src = src; self.name = name; self.kind = kind; self.may_die = may_die
        self.params = params            # list of (bash_name, rust_name, sort) sort in pos/global/tty
        self.known = known              # annotated functions: name -> (params, kind, may_die)
        self.locals = set()
        self.blockers = []
        self.tmp = 0
        self.var = {}                   # bash name -> rust ident
        for b, r, s in params:
            if s in ('pos', 'global'):
                self.var[b] = r

    def text(self, n):
        return self.src[n.start_byte:n.end_byte].decode()

    def block(self, why, n):
        self.blockers.append(f"line {n.start_point[0] + 1}: {why}")
        return 'todo!()'


def rs_str(s):
    return json.dumps(s, ensure_ascii=False)


def fmt_escape(s):
    return s.replace('{', '{{').replace('}', '}}')


# ---------------------------------------------------------------- words -> Rust String exprs

def unescape_word(s):
    # an unquoted word: a backslash quotes the next character
    return re.sub(r'\\(.)', r'\1', s, flags=re.S)


def unescape_dq(s):
    # inside "...": backslash escapes only $ ` " \ and newline
    return re.sub(r'\\([$`"\\\n])', lambda m: '' if m.group(1) == '\n' else m.group(1), s)


def lit_parts(c, n, in_dq=False):
    """A word as a list of ('lit', text) / ('expr', rust_expr). Literals stay separate so that
    patterns can tell quoted text from glob characters."""
    t = n.type
    if t == 'raw_string':
        return [('qlit', c.text(n)[1:-1])]
    if t in ('word', 'number', 'extglob_pattern', 'regex'):
        return [('lit', unescape_word(c.text(n)))]
    if t == 'string_content':
        return [('qlit', unescape_dq(c.text(n)))]
    if t == 'string':
        out = []
        # string_content nodes drop the newlines and spaces between children: rebuild from
        # byte offsets so text between children is kept
        pos = n.start_byte + 1
        kids = [k for k in n.children if k.type != '"']
        for k in kids:
            if k.start_byte > pos:
                out.append(('qlit', unescape_dq(c.src[pos:k.start_byte].decode())))
            if k.type == 'string_content':
                out.append(('qlit', unescape_dq(c.text(k))))
            else:
                out += lit_parts(c, k, True)
            pos = k.end_byte
        if n.end_byte - 1 > pos:
            out.append(('qlit', unescape_dq(c.src[pos:n.end_byte - 1].decode())))
        return out
    if t == 'concatenation':
        out = []
        for k in n.children:
            out += lit_parts(c, k, in_dq)
        return out
    if t == 'simple_expansion':
        return [('expr', var_ref(c, c.text(n)[1:], n))]
    if t == 'expansion':
        return [('expr', expansion(c, n))]
    if t == 'command_substitution':
        return [('expr', command_subst(c, n))]
    return [('expr', c.block(f"word of type {t}: {c.text(n)[:40]!r}", n))]


def var_ref(c, name, n):
    if name in c.var:
        return f"{c.var[name]}.to_string()"
    if name in c.locals:
        return f"{name}.clone()"
    if name.isdigit():
        return c.block(f"${name} is not in the signature", n)
    return c.block(f"reads global ${name} that the signature does not pass in", n)


def word(c, n):
    parts = lit_parts(c, n)
    return join_parts(parts)


def join_parts(parts):
    if not parts:
        return 'String::new()'
    if len(parts) == 1:
        k, v = parts[0]
        return v if k == 'expr' else f"{rs_str(v)}.to_string()"
    fmt = ''.join(fmt_escape(v) if k != 'expr' else '{}' for k, v in parts)
    args = ', '.join(v for k, v in parts if k == 'expr')
    if not args:
        return f"{rs_str(fmt.replace('{{', '{').replace('}}', '}'))}.to_string()"
    return f"format!({rs_str(fmt)}, {args})"


def pattern(c, n_or_parts):
    """A glob pattern as Rust source of a string literal; quoted text is escaped for the
    runtime matcher. Returns (kind, payload) for the cheapest test."""
    parts = n_or_parts if isinstance(n_or_parts, list) else lit_parts(c, n_or_parts)
    if any(k == 'expr' for k, _ in parts):
        return None
    pat = ''
    for k, v in parts:
        pat += re.sub(r'([*?\[\]\\])', r'\\\1', v) if k == 'qlit' else v
    return pat


def match_expr(pat, subject):
    """Rust bool for: SUBJECT matches glob PAT (bash case / [[ == ]] semantics)."""
    special = re.compile(r'[*?\[\\]')
    if not special.search(pat):
        return f"{subject} == {rs_str(pat)}"
    if pat == '*':
        return 'true'
    body = pat[1:]
    if pat.startswith('*') and not special.search(body):
        return f"{subject}.ends_with({rs_str(body)})"
    body = pat[:-1]
    if pat.endswith('*') and not special.search(body):
        return f"{subject}.starts_with({rs_str(body)})"
    mid = pat[1:-1]
    if pat.startswith('*') and pat.endswith('*') and len(pat) > 1 and not special.search(mid):
        return f"{subject}.contains({rs_str(mid)})"
    return f"rt::glob({rs_str(pat)}, {subject})"


def expansion(c, n):
    kids = [k for k in n.children if k.type not in ('${', '}')]
    txt = c.text(n)
    if txt.startswith('${#'):
        name = txt[3:-1]
        return f"{var_ref(c, name, n)}.chars().count().to_string()"
    if txt.startswith('${!'):
        return c.block("indirect expansion ${!...}", n)
    if not kids or kids[0].type not in ('variable_name', 'special_variable_name'):
        return c.block(f"expansion {txt!r}", n)
    v = var_ref(c, c.text(kids[0]), n)
    ops = [(n.field_name_for_child(i), k) for i, k in enumerate(n.children)]
    opnames = [c.text(k) for f, k in ops if f == 'operator']
    rest = [k for f, k in ops if f != 'operator' and k.type not in ('${', '}', 'variable_name', 'special_variable_name')]
    if not opnames:
        return v
    op = opnames[0]
    if op in (':-', '-'):
        d = join_parts(sum((lit_parts(c, k, True) for k in rest), [])) if rest else 'String::new()'
        if op == ':-':
            return f"{{ let v = {v}; if v.is_empty() {{ {d} }} else {{ v }} }}"
        return v  # every passed-in name is set
    if op in ('%', '%%', '#', '##'):
        pat = pattern(c, sum((lit_parts(c, k) for k in rest), []))
        if pat is None:
            return c.block(f"pattern with a variable in {txt!r}", n)
        fn = {'%': 'strip_suffix_short', '%%': 'strip_suffix_long', '#': 'strip_prefix_short', '##': 'strip_prefix_long'}[op]
        return f"rt::{fn}(&{v}, {rs_str(pat)})"
    if op in ('//', '/'):
        if len(rest) < 1:
            return c.block(f"replacement {txt!r}", n)
        pat = pattern(c, lit_parts(c, rest[0]))
        rep = join_parts(sum((lit_parts(c, k) for k in rest[1:]), [])) if len(rest) > 1 else 'String::new()'
        if pat is None:
            return c.block(f"pattern with a variable in {txt!r}", n)
        if re.search(r'[*?\[]', pat):
            return c.block(f"glob in a replacement pattern {txt!r}", n)
        lit = re.sub(r'\\(.)', r'\1', pat)
        if op == '//':
            return f"{v}.replace({rs_str(lit)}, &{rep})"
        return f"{v}.replacen({rs_str(lit)}, &{rep}, 1)"
    return c.block(f"expansion operator {op!r}", n)


def command_subst(c, n):
    inner = [k for k in n.children if k.type == 'command']
    if len(inner) == 1:
        name, args = cmd_parts(c, inner[0])
        if name in c.known and c.known[name][1] == 'str':
            return call_known(c, name, args, inner[0])
    return c.block(f"command substitution {c.text(n)[:50]!r}", n)


# ---------------------------------------------------------------- statements

def cmd_parts(c, n):
    name = n.child_by_field_name('name')
    nm = c.text(name) if name is not None else ''
    args = [k for i, k in enumerate(n.children) if n.field_name_for_child(i) == 'argument']
    return nm, args


def call_known(c, name, args, n):
    params, kind, may_die = c.known[name]
    actual = []
    for b, r, s in params:
        if s == 'pos':
            i = int(b) - 1
            actual.append(f"&{word(c, args[i])}" if i < len(args) else '""')
        elif s == 'global':
            actual.append(f"&{var_ref(c, b, n)}")
        else:
            actual.append('tty1' if any(p[2] == 'tty' for p in c.params) else c.block('needs @tty1', n))
    call = f"{name}({', '.join(actual)})"
    if may_die:
        if not c.may_die:
            return c.block(f"calls {name}, which may die, from a function that may not", n)
        call += '?'
    return call


def printf(c, args, n):
    if not args:
        return c.block('printf with no format', n)
    fparts = lit_parts(c, args[0])
    if any(k == 'expr' for k, _ in fparts):
        return c.block('printf format with a variable', n)
    f = ''.join(v for _, v in fparts)
    if f.startswith('-'):
        return c.block('printf option', n)
    out, ai, i = '', 1, 0
    vals = []
    while i < len(f):
        ch = f[i]
        if ch == '\\' and i + 1 < len(f):
            e = f[i + 1]
            out += {'n': '\n', 't': '\t', '\\': '\\', "'": "'", '"': '"'}.get(e, '\\' + e); i += 2; continue
        if ch == '%' and i + 1 < len(f):
            e = f[i + 1]
            if e == '%':
                out += '%'; i += 2; continue
            if e == 's':
                out += '{}'
                vals.append(word(c, args[ai]) if ai < len(args) else 'String::new()'); ai += 1; i += 2; continue
            return c.block(f"printf conversion %{e}", n)
        out += fmt_escape(ch); i += 1
    if ai < len(args):
        return c.block('printf with more arguments than conversions (bash repeats the format)', n)
    if not vals:
        return f'out.push_str({rs_str(out.replace("{{", "{").replace("}}", "}"))});'
    return f'out.push_str(&format!({rs_str(out)}, {", ".join(vals)}));'


def stmts(c, nodes, ind):
    out = []
    for k in nodes:
        if k.type in (';', '{', '}', 'comment', '\n'):
            continue
        out += stmt(c, k, ind)
    return out


def set_st(c, expr, ind):
    return [ind + f"st = {expr};"] if c.kind == 'bool' else ([ind + f"let _ = {expr};"] if expr not in ('true', 'false') else [])


def ret(c, status_expr):
    v = ('out' if c.kind == 'str' else status_expr)
    return f"return Ok({v});" if c.may_die else f"return {v};"


def stmt(c, n, ind):
    t = n.type
    if t == 'command':
        name, args = cmd_parts(c, n)
        if n.child_by_field_name('name') is None:
            return [ind + c.block(f"command with no name: {c.text(n)[:40]!r}", n) + ';']
        if any(k.type in ('file_redirect', 'herestring_redirect') for k in n.children):
            return [ind + c.block('redirection', n) + ';']
        if name == 'printf':
            return [ind + printf(c, args, n)] + set_st(c, 'true', ind)
        if name == 'die':
            msg = word(c, args[0]) if args else 'String::new()'
            code = c.text(args[1]) if len(args) > 1 else '1'
            if not code.isdigit():
                return [ind + c.block('die with a computed code', n) + ';']
            if not c.may_die:
                return [ind + c.block('die in a function whose kind has no !', n) + ';']
            return [ind + f"return Err(Die {{ code: {code}, msg: {msg} }});"]
        if name == 'return':
            if not args:
                return [ind + ret(c, 'st')]
            code = c.text(args[0])
            if not code.isdigit():
                return [ind + c.block('return with a computed status', n) + ';']
            return [ind + ret(c, 'true' if code == '0' else 'false')]
        if name in ('true', ':'):
            return set_st(c, 'true', ind)
        if name == 'false':
            return set_st(c, 'false', ind)
        if name in c.known:
            params, kind, _ = c.known[name]
            call = call_known(c, name, args, n)
            if kind == 'str':
                return [ind + f"out.push_str(&{call});"] + set_st(c, 'true', ind)
            return set_st(c, call, ind)
        return [ind + c.block(f"external or unannotated command `{name}`", n) + ';']
    if t == 'declaration_command':
        if c.text(n.children[0]) != 'local':
            return [ind + c.block(f"{c.text(n.children[0])} declaration", n) + ';']
        out = []
        for k in n.children[1:]:
            if k.type == 'variable_assignment':
                nm = c.text(k.child_by_field_name('name'))
                val = k.child_by_field_name('value')
                expr = word(c, val) if val is not None else 'String::new()'
                c.locals.add(nm)
                out.append(ind + f"let mut {nm}: String = {expr};")
            elif k.type == 'variable_name':
                c.locals.add(c.text(k)); out.append(ind + f"let mut {c.text(k)} = String::new();")
            else:
                out.append(ind + c.block(f"local {c.text(k)}", k) + ';')
        return out + set_st(c, 'true', ind)
    if t == 'variable_assignment':
        nm = c.text(n.child_by_field_name('name'))
        if nm not in c.locals:
            return [ind + c.block(f"assigns global {nm}", n) + ';']
        val = n.child_by_field_name('value')
        return [ind + f"{nm} = {word(c, val) if val is not None else 'String::new()'};"] + set_st(c, 'true', ind)
    if t == 'test_command':
        return set_st(c, cond(c, n), ind)
    if t == 'list':
        a, op, b = n.children[0], c.text(n.children[1]), n.children[2]
        ca = cond(c, a)
        body = stmt(c, b, ind + '    ')
        if c.kind == 'bool':
            return [ind + f"st = {ca};", ind + ('if st {' if op == '&&' else 'if !st {')] + body + [ind + '}']
        return [ind + (f"if {ca} {{" if op == '&&' else f"if !({ca}) {{")] + body + [ind + '}']
    if t == 'if_statement':
        return if_stmt(c, n, ind)
    if t == 'case_statement':
        return case_stmt(c, n, ind)
    if t == 'compound_statement':
        return stmts(c, n.children, ind)
    return [ind + c.block(f"statement {t}: {c.text(n)[:40]!r}", n) + ';']


def cond(c, n):
    """A condition (test or command) as a Rust bool expression."""
    t = n.type
    if t == 'test_command':
        inner = [k for k in n.children if k.type not in ('[[', ']]', '[', ']')]
        if c.text(n).startswith('[ '):
            return c.block('[ ] test (use [[ ]])', n)
        return texpr(c, inner[0])
    if t == 'negated_command':
        return f"!({cond(c, n.children[-1])})"
    if t == 'list':
        op = c.text(n.children[1])
        return f"({cond(c, n.children[0])} {op} {cond(c, n.children[2])})"
    if t == 'command':
        name, args = cmd_parts(c, n)
        if name in c.known and c.known[name][1] == 'bool':
            return call_known(c, name, args, n)
        if name == 'true':
            return 'true'
        if name == 'false':
            return 'false'
    return c.block(f"condition {t}: {c.text(n)[:40]!r}", n)


def texpr(c, n):
    t = n.type
    if t == 'parenthesized_expression':
        return f"({texpr(c, n.children[1])})"
    if t == 'binary_expression':
        op = c.text(n.child_by_field_name('operator'))
        l, r = n.child_by_field_name('left'), n.child_by_field_name('right')
        if op in ('&&', '||'):
            return f"({texpr(c, l)} {op} {texpr(c, r)})"
        lw = word(c, l)
        if op in ('==', '=', '!='):
            pat = pattern(c, r)
            if pat is None:
                e = f"{lw} == {word(c, r)}"
            else:
                e = match_expr(pat, f"{lw}.as_str()")
            return e if op != '!=' else f"!({e})"
        if op == '=~':
            return c.block('=~ regex match', n)
        return c.block(f"test operator {op}", n)
    if t == 'unary_expression':
        op = c.text(n.child_by_field_name('operator') or n.children[0])
        arg = n.children[-1]
        if op == '-n':
            return f"!{word(c, arg)}.is_empty()"
        if op == '-z':
            return f"{word(c, arg)}.is_empty()"
        if op == '-t' and c.text(arg) == '1':
            if any(p[2] == 'tty' for p in c.params):
                return 'tty1'
            return c.block('[[ -t 1 ]] needs @tty1 in the signature', n)
        if op == '!':
            return f"!({texpr(c, arg)})"
        return c.block(f"file or other test {op}", n)
    if t == 'negated_expression' or (t == 'unary_expression' and c.text(n).startswith('!')):
        return f"!({texpr(c, n.children[-1])})"
    if t in ('word', 'string', 'simple_expansion', 'expansion', 'concatenation', 'raw_string'):
        return f"!{word(c, n)}.is_empty()"
    return c.block(f"test expression {t}", n)


def if_stmt(c, n, ind):
    out = []
    conds, bodies, cur = [], [], None
    kids = n.children
    i = 0
    first = True
    body = []
    condn = None
    for idx, k in enumerate(kids):
        f = n.field_name_for_child(idx)
        if f == 'condition':
            if k.type not in (';', '\n'):
                condn = k
            continue
        if k.type in ('if', 'then', 'fi', ';'):
            continue
        if k.type == 'elif_clause' or k.type == 'else_clause':
            break
        body.append(k)
    out.append(ind + f"if {cond(c, condn)} {{")
    out += stmts(c, body, ind + '    ')
    for k in kids:
        if k.type == 'elif_clause':
            ec, eb, seen_then = None, [], False
            for kk in k.children:
                if kk.type == 'then':
                    seen_then = True
                elif kk.type in ('elif', ';'):
                    continue
                elif not seen_then:
                    ec = kk
                else:
                    eb.append(kk)
            out.append(ind + f"}} else if {cond(c, ec)} {{")
            out += stmts(c, eb, ind + '    ')
        if k.type == 'else_clause':
            out.append(ind + "} else {")
            out += stmts(c, [kk for kk in k.children if kk.type != 'else'], ind + '    ')
    if c.kind == 'bool' and not any(k.type == 'else_clause' for k in kids):
        out.append(ind + "} else { st = true; }")
    else:
        out.append(ind + "}")
    return out


def case_stmt(c, n, ind):
    subj = word(c, n.child_by_field_name('value'))
    out = [ind + f"let subject = {subj};", ind + "let subject = subject.as_str();"]
    first = True
    had_default = False
    for item in [k for k in n.children if k.type == 'case_item']:
        pats, body = [], []
        for j, k in enumerate(item.children):
            f = item.field_name_for_child(j)
            if f == 'value':
                p = pattern(c, k)
                pats.append(match_expr(p, 'subject') if p is not None else c.block('case pattern with a variable', k))
            elif f == 'termination':
                if c.text(k) != ';;':
                    out.append(ind + c.block(f"case fallthrough {c.text(k)}", k) + ';')
            elif k.type not in ('|', ')', '(', ';;'):
                body.append(k)
        test = ' || '.join(pats) if pats else 'true'
        if 'true' in pats:
            test = 'true'
        if test == 'true' and not first:
            out.append(ind + '} else {'); had_default = True
        else:
            out.append(ind + ('if ' if first else '} else if ') + test + ' {')
        b = stmts(c, body, ind + '    ')
        out += b if b else ([ind + '    st = true;'] if c.kind == 'bool' else [])
        first = False
    if not first:
        out.append(ind + ('} else { st = true; }' if c.kind == 'bool' and not had_default else '}'))
    return out


# ---------------------------------------------------------------- functions

def parse_sig(line):
    m = re.match(r'#@rs\s+(\w+)\((.*)\)\s*->\s*(str|bool)(!?)\s*$', line.strip())
    if not m:
        return None
    name, plist, kind, bang = m.groups()
    params = []
    for p in [x.strip() for x in plist.split(',') if x.strip()]:
        if p.startswith('$'):
            b, _, r = p[1:].partition(':')
            params.append((b, r or f"arg{b}", 'pos'))
        elif p.startswith('%'):
            params.append((p[1:], p[1:].lower(), 'global'))
        elif p == '@tty1':
            params.append(('tty1', 'tty1', 'tty'))
        else:
            raise SystemExit(f"bad param {p!r} in {line}")
    return name, params, kind, bool(bang)


def functions(src):
    root = PARSER.parse(src).root_node
    lines = src.decode().split('\n')
    fns, consts = [], []
    for ch in root.children:
        if ch.type == 'function_definition':
            nm = src[ch.child_by_field_name('name').start_byte:ch.child_by_field_name('name').end_byte].decode()
            prev = lines[ch.start_point[0] - 1] if ch.start_point[0] else ''
            fns.append((nm, ch, parse_sig(prev) if prev.startswith('#@rs ') else None))
        elif ch.type == 'variable_assignment':
            prev = lines[ch.start_point[0] - 1] if ch.start_point[0] else ''
            if prev.strip() == '#@rs const':
                consts.append(ch)
    return fns, consts


def emit_fn(src, node, sig, known, consts):
    name, params, kind, may_die = sig
    c = Ctx(src, name, params, kind, may_die, known)
    for k in consts:
        c.var[k] = k
    body = node.child_by_field_name('body')
    lines = stmts(c, body.children, '    ')
    rparams = ', '.join(f"{r}: bool" if s == 'tty' else f"{r}: &str" for b, r, s in params)
    rty = 'String' if kind == 'str' else 'bool'
    if may_die:
        rty = f"Result<{rty}, Die>"
    head = [f"/// Generated from `{name}` (duckeye line {node.start_point[0] + 1}). Edit the bash, not this.",
            "#[allow(unused_mut, unused_variables, unused_assignments, clippy::all)]",
            f"pub fn {name}({rparams}) -> {rty} {{"]
    pre = ['    let mut out = String::new();'] if kind == 'str' else ['    let mut st = true;']
    tail = ['    Ok(' + ('out' if kind == 'str' else 'st') + ')'] if may_die else ['    ' + ('out' if kind == 'str' else 'st')]
    return [tidy(l) for l in head + pre + lines + tail + ['}']], c.blockers


def tidy(l):
    # readability only: drop no-op conversions the word-at-a-time emitter leaves behind
    l = re.sub(r'\b([a-z_][A-Za-z0-9_]*)\.to_string\(\)\.as_str\(\)', r'\1', l)
    l = re.sub(r'\b([A-Za-z_][A-Za-z0-9_]*)\.to_string\(\)\.is_empty\(\)', r'\1.is_empty()', l)
    l = re.sub(r'&format!\("\{\}", ([A-Za-z_][A-Za-z0-9_]*)\.to_string\(\)\)', r'\1', l)
    l = re.sub(r'&format!\("\{\}", (.*)\)\);$', r'&\1);', l)
    l = re.sub(r'(format!\(.*)', lambda m: re.sub(r'\b([a-z_][A-Za-z0-9_]*)\.to_string\(\)', r'\1', m.group(1)), l)
    l = re.sub(r'(Die \{.*)', lambda m: re.sub(r'\b([A-Z_][A-Z0-9_]*)\.to_string\(\)', r'\1', m.group(1)), l)
    l = l.replace('&"\'\'".to_string()', '"\'\'"')
    return l


def const_rs(src, n):
    nm = src[n.child_by_field_name('name').start_byte:n.child_by_field_name('name').end_byte].decode()
    c = Ctx(src, nm, [], 'str', False, {})
    val = word(c, n.child_by_field_name('value'))
    m = re.match(r'^"(.*)"\.to_string\(\)$', val, re.S)
    return nm, (f"pub const {nm}: &str = \"{m.group(1)}\";" if m else c.block('const that is not a literal', n))


def cmd_emit(script, outdir):
    import os
    src = open(script, 'rb').read()
    fns, consts = functions(src)
    known = {nm: (sig[1], sig[2], sig[3]) for nm, _, sig in fns if sig}
    cnames = []
    out = ["// @generated by bash2rust.py from the duckeye script. Do not edit.", "use crate::rt::{self, Die};", ""]
    for k in consts:
        nm, line = const_rs(src, k); cnames.append(nm); out += [line, ""]
    report = {}
    for nm, node, sig in fns:
        if not sig:
            continue
        lines, blockers = emit_fn(src, node, sig, known, cnames)
        report[nm] = blockers
        if blockers:
            out += [f"// {nm}: not generated, {len(blockers)} blocker(s):"] + [f"//   {b}" for b in blockers] + [""]
        else:
            out += lines + [""]
    os.makedirs(f"{outdir}/src/bin", exist_ok=True)
    open(f"{outdir}/src/generated.rs", 'w').write('\n'.join(out))
    # the probe: run one generated function from argv, behave as the bash function does
    probe = ["// @generated: runs one generated function the way the bash function behaves.",
             "use b2r::generated::*;", "use std::io::Write;", "",
             "fn main() {", "    let a: Vec<String> = std::env::args().collect();",
             "    let mut o = std::io::stdout();", "    match a[1].as_str() {"]
    for nm, node, sig in fns:
        if not sig or report.get(nm):
            continue
        _, params, kind, may_die = sig
        args = []
        for i, (b, r, s) in enumerate(params):
            args.append(f'a[{i + 2}] == "1"' if s == 'tty' else f"&a[{i + 2}]")
        call = f"{nm}({', '.join(args)})"
        if may_die:
            call = f"match {call} {{ Ok(v) => v, Err(d) => {{ o.flush().ok(); eprintln!(\"duckeye: {{}}\", d.msg); std::process::exit(d.code) }} }}"
        if kind == 'str':
            probe.append(f'        "{nm}" => {{ let v = {call}; o.write_all(v.as_bytes()).unwrap(); }}')
        else:
            probe.append(f'        "{nm}" => {{ let v = {call}; std::process::exit(if v {{ 0 }} else {{ 1 }}); }}')
    probe += ['        f => panic!("no function {f}"),', '    }', '}']
    open(f"{outdir}/src/bin/probe.rs", 'w').write('\n'.join(probe) + '\n')
    sigs = {nm: {'params': sig[1], 'kind': sig[2], 'die': sig[3]} for nm, _, sig in fns if sig}
    json.dump({'sigs': sigs, 'blockers': report, 'consts': cnames}, open(f"{outdir}/manifest.json", 'w'), indent=1)
    for nm, b in report.items():
        print(f"{nm:20s} {'generated' if not b else 'BLOCKED: ' + '; '.join(b)}")


def infer_sig(src, node, name):
    """For the census: a signature from what the function reads."""
    txt = src[node.start_byte:node.end_byte].decode()
    pos = sorted(set(re.findall(r'\$\{?([1-9])', txt)))
    reads = set(re.findall(r'\$\{?([A-Za-z_][A-Za-z0-9_]*)', txt))
    locs = set(re.findall(r'local\s+(?:-\w+\s+)?([^=;\n]+)', txt))
    locnames = set()
    for l in locs:
        locnames |= set(re.findall(r'([A-Za-z_]\w*)(?:=|\s|$)', l))
    glob = sorted(reads - locnames)
    params = [(p, f"arg{p}", 'pos') for p in pos] + [(g, g, 'global') for g in glob]
    if re.search(r'\[\[ -t 1 \]\]', txt):
        params.append(('tty1', 'tty1', 'tty'))
    kind = 'str' if 'printf' in txt or 'echo' in txt else 'bool'
    return name, params, kind, 'die ' in txt or txt.strip().startswith('die')


def cmd_check(script):
    src = open(script, 'rb').read()
    fns, consts = functions(src)
    sigs = {nm: (sig or infer_sig(src, node, nm)) for nm, node, sig in fns}
    known = {nm: (s[1], s[2], s[3]) for nm, s in sigs.items()}
    fit, total_lines, fit_lines = 0, 0, 0
    from collections import Counter
    reasons = Counter()
    rows = []
    for nm, node, sig in fns:
        _, blockers = emit_fn(src, node, sigs[nm], known, [src[k.child_by_field_name('name').start_byte:k.child_by_field_name('name').end_byte].decode() for k in consts])
        n = node.end_point[0] - node.start_point[0] + 1
        total_lines += n
        if not blockers:
            fit += 1; fit_lines += n
        for b in blockers:
            r = re.sub(r'^line \d+: ', '', b)
            r = re.sub(r"`[^`]*`", '`X`', r); r = re.sub(r"\$\w+", '$X', r); r = re.sub(r"'.*", '', r); r = re.sub(r'\b(assigns global) \w+', r'\1 X', r)
            reasons[r.strip()] += 1
        rows.append((nm, n, 'annotated' if sig else 'inferred', len(blockers)))
    for r in rows:
        print(f"{r[0]:22s} {r[1]:4d} lines  {r[2]:9s}  {'fits' if r[3] == 0 else str(r[3]) + ' blockers'}")
    print(f"\n{fit} of {len(fns)} functions fit ({fit_lines} of {total_lines} function lines)")
    print("top blockers:")
    for r, k in reasons.most_common(15):
        print(f"  {k:4d}  {r}")


if __name__ == '__main__':
    if sys.argv[1] == 'emit':
        cmd_emit(sys.argv[2], sys.argv[3])
    else:
        cmd_check(sys.argv[2])
