import re,sys,collections
src=open(sys.argv[1]).read().splitlines()
start=next(i for i,l in enumerate(src) if l.strip()=='while (( $# )); do')
# collect arms until 'esac' at loop indent
arms=[];cur=None
for l in src[start+2:]:
    if re.match(r'^  esac',l): break
    m=re.match(r'^    (\S[^)]*\))\s*(.*)$',l)
    if m and not l.startswith('     '):
        if cur: arms.append(cur)
        cur=[m.group(1),m.group(2)]
    elif cur: cur[1]+=' '+l.strip()
arms.append(cur)
def shape(p,b):
    b=re.sub(r'\s*#.*$','',b).rstrip(' ;')
    if re.fullmatch(r'\w+=1',b): return 'bool flag'
    if re.fullmatch(r'setmode \w+',b): return 'mode setter'
    if re.fullmatch(r'\w+=\$\{1#[^}]*\}',b): return '--x=VALUE'
    if re.fullmatch(r"\[\[ \$# -ge 2 \]\] \|\| die '[^']*' 64;? *\w+=\$2; shift",b): return 'value flag (guard+die)'
    if 'setmode' in b and '$2' in b: return 'mode + value'
    if re.search(r'exit',b): return 'immediate action'
    if '=~' in b: return 'value flag + validation'
    if '$(lower' in b: return 'value flag + transform'
    return 'irregular'
c=collections.Counter(); irr=[]
for p,b in arms:
    s=shape(p,b); c[s]+=1
    if s=='irregular': irr.append((p,b[:90]))
print(len(arms),'arms'); [print(f'  {n:3} {k}') for k,n in c.most_common()]
print('irregular:'); [print('  ',p,b) for p,b in irr]
