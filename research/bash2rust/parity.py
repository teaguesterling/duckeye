#!/usr/bin/env python3
"""parity: run each generated function and its bash original on the same inputs.

Compares stdout, stderr and exit status, case by case. Inputs: every literal the function's
own patterns name (globs filled in a few ways), plus hostile strings. tty1 is tested both
ways: bash gets a real pty on stdout when tty1 is 1.

    parity.py SCRIPT OUTDIR
"""
import itertools, json, os, pty, random, re, subprocess, sys
sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import bash2rust as b2r

EDGE = ["", "x", "it's", "a'b''c", "with space", "$(echo hi)", "back\\slash", "%s", "{}", "-n",
        "UPPER.PY", "é.md", "a\nb", "git://repo@v1", "git://a@b@c", "x@y", "dir/sub/f.rs", ".git", "*"]


def literals(src, node):
    """Strings to try: each case/== pattern with its globs filled in."""
    out = set()
    txt = src[node.start_byte:node.end_byte].decode()
    pats = re.findall(r'^\s*\(?([^()\n#]*?)\)\s', txt, re.M)  # case arms
    pats += re.findall(r'==\s+([^\s\]]+)', txt)
    for p in pats:
        for alt in p.split('|'):
            alt = alt.strip().strip('"\'')
            if not alt or '$' in alt:
                continue
            for fill in ('', 'f', 'dir/f', 'A'):
                out.add(alt.replace('*', fill, 1).replace('*', ''))
    return sorted(out)


def run_bash(lib, name, params, vals):
    assigns, pos = [], []
    for (b, r, s), v in zip(params, vals):
        if s == 'global':
            assigns.append((b, v))
        elif s == 'pos':
            pos.append(v)
    tty = any(s == 'tty' and v == '1' for (b, r, s), v in zip(params, vals))
    script = 'set -uo pipefail; source "$1"; shift; ' + ''.join(
        f'{b}="$1"; shift; ' for b, _ in assigns) + f'{name} "$@"'
    argv = ['bash', '-c', script, '_', lib] + [v for _, v in assigns] + pos
    if tty:
        m, s = pty.openpty()
        p = subprocess.run(argv, stdout=s, stderr=subprocess.PIPE)
        os.close(s); os.close(m)
        return ('<tty>', p.stderr, p.returncode)
    p = subprocess.run(argv, capture_output=True)
    return (p.stdout, p.stderr, p.returncode)


def run_rust(probe, name, params, vals, tty):
    p = subprocess.run([probe, name] + list(vals), capture_output=True)
    return ('<tty>' if tty else p.stdout, p.stderr, p.returncode)


def main(script, outdir):
    src = open(script, 'rb').read()
    fns, consts = b2r.functions(src)
    man = json.load(open(f"{outdir}/manifest.json"))
    lib = f"{outdir}/lib.sh"
    parts = []
    for k in consts:
        parts.append(src[k.start_byte:k.end_byte].decode())
    for nm, node, sig in fns:
        if nm == 'die' or (sig and not man['blockers'].get(nm)):
            parts.append(src[node.start_byte:node.end_byte].decode())
    open(lib, 'w').write('\n'.join(parts) + '\n')
    probe = f"{outdir}/target/release/probe"
    random.seed(7)
    total = bad = 0
    for nm, node, sig in fns:
        if not sig or man['blockers'].get(nm):
            continue
        _, params, kind, _ = sig
        lits = literals(src, node)
        domains = []
        for b, r, s in params:
            if s == 'tty':
                domains.append(['0', '1'])
            elif s == 'global' and not lits:
                domains.append(['', '1'] + EDGE[:6])
            else:
                domains.append(sorted(set(lits + EDGE + ['', '1'])))
        full = list(itertools.product(*domains))
        if len(full) <= 1500:
            cases = full
        else:
            # every value of every parameter, each against a few settings of the others,
            # then random combinations up to 1500
            cases = set()
            for i, dom in enumerate(domains):
                for v in dom:
                    for _ in range(3):
                        cases.add(tuple(v if j == i else random.choice(d) for j, d in enumerate(domains)))
            cases = sorted(cases)
            cases += random.sample(full, max(0, 1500 - len(cases)))
        n_bad = 0
        for vals in cases:
            tty = any(s == 'tty' and v == '1' for (b, r, s), v in zip(params, vals))
            a = run_bash(lib, nm, params, vals)
            # str functions get no pty; only bool ones read tty1
            bvals = [('0' if s == 'tty' else v) for (b, r, s), v in zip(params, vals)] if kind == 'str' else vals
            r = run_rust(probe, nm, params, vals, tty)
            total += 1
            if a != r:
                n_bad += 1; bad += 1
                if n_bad <= 3:
                    print(f"  DIFF {nm}{vals}: bash={a!r} rust={r!r}")
        print(f"{nm:16s} {len(cases):5d} cases  {'all match' if not n_bad else str(n_bad) + ' differ'}")
    print(f"\n{total} cases, {bad} differ")
    return 1 if bad else 0


if __name__ == '__main__':
    sys.exit(main(sys.argv[1], sys.argv[2]))
