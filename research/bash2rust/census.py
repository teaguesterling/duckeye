import sys, tree_sitter_bash as tsb
from tree_sitter import Language, Parser
L = Language(tsb.language()); P = Parser(L)
src = open(sys.argv[1],'rb').read(); tree = P.parse(src)
BUILTIN_OK = {'printf','local','return','die','[[','[','test','true','false','shift','echo'}
def walk(n):
    yield n
    for c in n.children: yield from walk(c)
def cmds(n):
    out=[]
    for x in walk(n):
        if x.type=='command':
            nm = x.child_by_field_name('name')
            if nm is not None: out.append(src[nm.start_byte:nm.end_byte].decode())
    return out
root = tree.root_node
fn_lines = 0; rows=[]
for ch in root.children:
    if ch.type=='function_definition':
        name = src[ch.child_by_field_name('name').start_byte:ch.child_by_field_name('name').end_byte].decode()
        body = ch.child_by_field_name('body')
        n_lines = ch.end_point[0]-ch.start_point[0]+1; fn_lines += n_lines
        cs = cmds(body); ext = sorted(set(c for c in cs if c not in BUILTIN_OK))
        types = {x.type for x in walk(body)}
        has_case = 'case_statement' in types
        subshell = bool(types & {'command_substitution','process_substitution','pipeline','subshell'})
        redirect = bool(types & {'file_redirect','heredoc_redirect','herestring_redirect'})
        globals_written = 0
        kind = 'pure-table' if has_case and not ext and not subshell else ('pure-template' if not ext and not subshell and not redirect else 'effects')
        rows.append((name, n_lines, kind, ','.join(ext)[:70]))
total = src.count(b'\n')
for r in rows: print('%-22s %5d  %-14s %s'%r)
from collections import Counter
c=Counter(); 
for r in rows: c[r[2]]+=r[1]
print('\nfunctions:',len(rows),'fn lines',fn_lines,'of',total,'; top-level lines',total-fn_lines)
print({k:(v) for k,v in c.items()}, Counter(r[2] for r in rows))
# top-level: count case statements and their arms
tl_case = [x for ch in root.children if ch.type!='function_definition' for x in walk(ch) if x.type=='case_statement']
print('top-level case statements:', len(tl_case), 'lines', sum(x.end_point[0]-x.start_point[0]+1 for x in tl_case))
tl_dq=[x for ch in root.children if ch.type!='function_definition' for x in walk(ch) if x.type=='heredoc_redirect']
print('top-level heredocs:', len(tl_dq), 'lines', sum(x.end_point[0]-x.start_point[0]+1 for x in tl_dq))
