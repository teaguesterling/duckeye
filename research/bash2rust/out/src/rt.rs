//! The small runtime the generated code uses: bash glob matching and the pattern strips.
//! Characters, not bytes, as bash does in a UTF-8 locale.

#[derive(Debug, PartialEq)]
pub struct Die { pub code: i32, pub msg: String }

/// bash `case` / `[[ == ]]` glob: `*`, `?`, `[...]` (with `!`/`^` and ranges), `\x` literal.
/// `*` matches `/` too, as it does in `case`.
pub fn glob(pat: &str, s: &str) -> bool {
    let p: Vec<char> = pat.chars().collect();
    let t: Vec<char> = s.chars().collect();
    m(&p, &t)
}

fn m(p: &[char], t: &[char]) -> bool {
    if p.is_empty() { return t.is_empty(); }
    match p[0] {
        '*' => (0..=t.len()).any(|i| m(&p[1..], &t[i..])),
        '?' => !t.is_empty() && m(&p[1..], &t[1..]),
        '\\' if p.len() > 1 => !t.is_empty() && t[0] == p[1] && m(&p[2..], &t[1..]),
        '[' => match class(p) {
            Some((hit, len)) => !t.is_empty() && hit(t[0]) && m(&p[len..], &t[1..]),
            None => !t.is_empty() && t[0] == '[' && m(&p[1..], &t[1..]),
        },
        c => !t.is_empty() && t[0] == c && m(&p[1..], &t[1..]),
    }
}

#[allow(clippy::type_complexity)]
fn class(p: &[char]) -> Option<(Box<dyn Fn(char) -> bool>, usize)> {
    let mut i = 1;
    let neg = i < p.len() && (p[i] == '!' || p[i] == '^');
    if neg { i += 1; }
    let start = i;
    let mut items: Vec<(char, char)> = vec![];
    while i < p.len() && (p[i] != ']' || i == start) {
        if i + 2 < p.len() && p[i + 1] == '-' && p[i + 2] != ']' { items.push((p[i], p[i + 2])); i += 3; }
        else { items.push((p[i], p[i])); i += 1; }
    }
    if i >= p.len() { return None; }
    Some((Box::new(move |c| items.iter().any(|(a, b)| *a <= c && c <= *b) != neg), i + 1))
}

fn split_points(s: &str) -> Vec<usize> {
    s.char_indices().map(|(i, _)| i).chain(std::iter::once(s.len())).collect()
}
/// `${s%pat}`
pub fn strip_suffix_short(s: &str, pat: &str) -> String {
    for &i in split_points(s).iter().rev() { if glob(pat, &s[i..]) { return s[..i].to_string(); } }
    s.to_string()
}
/// `${s%%pat}`
pub fn strip_suffix_long(s: &str, pat: &str) -> String {
    for &i in split_points(s).iter() { if glob(pat, &s[i..]) { return s[..i].to_string(); } }
    s.to_string()
}
/// `${s#pat}`
pub fn strip_prefix_short(s: &str, pat: &str) -> String {
    for &i in split_points(s).iter() { if glob(pat, &s[..i]) { return s[i..].to_string(); } }
    s.to_string()
}
/// `${s##pat}`
pub fn strip_prefix_long(s: &str, pat: &str) -> String {
    for &i in split_points(s).iter().rev() { if glob(pat, &s[..i]) { return s[i..].to_string(); } }
    s.to_string()
}
