//! Vis mode (phase 2d): one card per column of `duckeye_data`. The SQL counts; this module
//! draws static HTML and SVG, because the view runs no script.

/// How a column is charted, by its DuckDB type.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Kind {
    Numeric,
    Temporal,
    Category,
}

impl Kind {
    /// Viz's rule (crate::viz::axis_of), so Summary and Viz agree on what a time is. It takes
    /// TIME as a time too (item C: Summary charted a TIME column as categories).
    pub fn of(ty: &str) -> Kind {
        match crate::viz::axis_of(ty) {
            crate::viz::Axis::Number => Kind::Numeric,
            crate::viz::Axis::Time => Kind::Temporal,
            crate::viz::Axis::Text => Kind::Category,
        }
    }
}

/// The chart a column gets, once its stats are known.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum ChartKind {
    /// 20 equal-width bins of the values.
    Histogram,
    /// 20 equal-width bins of the text lengths: long free text, mostly distinct.
    Lengths,
    /// The 10 most frequent values.
    Top,
    /// No values at all.
    Nothing,
}

pub const BINS: usize = 20;
pub const TOP: usize = 10;

pub fn chart_for(kind: Kind, nonnull: u64, distinct: u64, mean_len: f64) -> ChartKind {
    match kind {
        _ if nonnull == 0 => ChartKind::Nothing,
        Kind::Numeric | Kind::Temporal => ChartKind::Histogram,
        // Long free text: most values distinct, 30 characters or more on average.
        Kind::Category if distinct * 2 > nonnull && mean_len >= 30.0 => ChartKind::Lengths,
        Kind::Category => ChartKind::Top,
    }
}

fn ident(s: &str) -> String { format!("\"{}\"", s.replace('"', "\"\"")) }
fn escape(s: &str) -> String {
    s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;")
}

/// One row: total, nonnull, distinct (BIGINT), min, max, mean (VARCHAR or NULL), mean_len (DOUBLE).
pub fn stats_sql(table: &str, column: &str, kind: Kind) -> String {
    let c = ident(column);
    // lo, hi: the histogram's range as DOUBLE (finite values; epoch seconds for a time).
    let x = match kind { Kind::Temporal => format!("epoch({c})::DOUBLE"), _ => format!("{c}::DOUBLE") };
    let (lo, hi) = match kind {
        Kind::Category => ("NULL::DOUBLE".to_string(), "NULL::DOUBLE".to_string()),
        _ => (format!("min({x}) FILTER (WHERE isfinite({x}))"), format!("max({x}) FILTER (WHERE isfinite({x}))")),
    };
    let (min, max, mean) = match kind {
        Kind::Numeric => (format!("min({c})::VARCHAR"), format!("max({c})::VARCHAR"), format!("round(avg({c}::DOUBLE), 4)::VARCHAR")),
        // Typed: duckdb-rs panics on a column of type NULL ("invalid value: Null", the phone).
        Kind::Temporal => (format!("min({c})::VARCHAR"), format!("max({c})::VARCHAR"), "NULL::VARCHAR".into()),
        Kind::Category => ("NULL::VARCHAR".into(), "NULL::VARCHAR".into(), "NULL::VARCHAR".into()),
    };
    format!("SELECT count(*) AS total, count({c}) AS nonnull, count(DISTINCT {c}) AS distinct, \
             {min} AS min, {max} AS max, {mean} AS mean, coalesce(avg(length({c}::VARCHAR)), 0)::DOUBLE AS mean_len, \
             min(length({c}::VARCHAR)) AS min_len, max(length({c}::VARCHAR)) AS max_len, \
             {lo} AS lo, {hi} AS hi FROM {table}")
}
/// Rows (k INTEGER, n BIGINT), k in 0..BINS, for Histogram or Lengths. Empty bins are absent.
pub fn histogram_sql(table: &str, column: &str, kind: Kind, chart: ChartKind) -> String {
    let c = ident(column);
    let x = match (chart, kind) {
        (ChartKind::Lengths, _) => format!("length({c}::VARCHAR)::DOUBLE"),
        // Whole microseconds, so a value on a bin's edge is exactly on it.
        (_, Kind::Temporal) => format!("round(epoch({c}) * 1000000)"),
        _ => format!("{c}::DOUBLE"),
    };
    // A time's offset from lo is cut to the bins' unit, so temporal_bins_sql's edges agree.
    let off = match (chart, kind) {
        (ChartKind::Histogram, Kind::Temporal) => {
            let unit = format!("(CASE WHEN {ty} = 'DATE' THEN {DAY} WHEN s.hi - s.lo >= {short} THEN 1000000 ELSE 1 END)",
                ty = format!("(SELECT typeof({c}) FROM {table} WHERE {c} IS NOT NULL LIMIT 1)"), short = BINS * 1_000_000);
            format!("floor((v.x - s.lo) / {unit}) * {unit}")
        }
        _ => "(v.x - s.lo)".into(),
    };
    // NaN and ±inf have no bin: they would make the range NaN (review of 809019d).
    format!("WITH v AS (SELECT {x} AS x FROM {table} WHERE {c} IS NOT NULL AND isfinite({x})), s AS (SELECT min(x) AS lo, max(x) AS hi FROM v) \
             SELECT k, count(*) AS n FROM (SELECT CASE WHEN s.hi = s.lo THEN 0 \
             ELSE least({last}, floor({off} * {BINS} / (s.hi - s.lo)))::INTEGER END AS k FROM v, s) \
             GROUP BY k ORDER BY k", last = BINS - 1)
}

const DAY: i64 = 86_400_000_000;

/// ☰ Columns' bins for a date or time column (#109): BINS rows (label, clause) in bin order,
/// written in the column's own type. `lo`, `hi` are stats_sql's, in epoch seconds. Edge k is
/// the first whole unit at or past k/BINS of the range (a day for a DATE; else a second, or a
/// microsecond for a range under BINS seconds), which is how histogram_sql counts. A date bin
/// names its first and last day; a time bin runs from its start up to the next bin's.
pub fn temporal_bins_sql(column: &str, ty: &str, lo: f64, hi: f64) -> String {
    let t = ty.to_ascii_uppercase();
    let mut c = name(column);
    if t == "TIME WITH TIME ZONE" { c = format!("{c}::TIME"); }
    // The filter compares in microseconds, as the bar counts (#112 F3), by histogram_sql's own
    // expression: DuckDB 2.0.1's epoch() and ::TIMESTAMP round a nanosecond value differently.
    if matches!(t.as_str(), "TIMESTAMP_S" | "TIMESTAMP_MS" | "TIMESTAMP_NS") {
        c = format!("CASE WHEN isfinite({c}) THEN make_timestamp(round(epoch({c}) * 1000000)::BIGINT) ELSE {c}::TIMESTAMP END");
    }
    let (lo, hi) = ((lo * 1e6).round() as i64, (hi * 1e6).round() as i64);
    let span = hi - lo;
    let date = t == "DATE";
    let unit = if date { DAY } else if span >= BINS as i64 * 1_000_000 { 1_000_000 } else { 1 };
    let show = |us: &str| match t.as_str() {
        "DATE" => format!("make_timestamp({us})::DATE::VARCHAR"),
        "TIMESTAMP WITH TIME ZONE" => format!("make_timestamptz({us})::VARCHAR"),
        s if s.starts_with("TIMESTAMP") => format!("make_timestamp({us})::VARCHAR"),
        _ => format!("make_timestamp({us})::TIME::VARCHAR"),
    };
    let quoted = |v: &str| format!("'''' || {v} || ''''");
    let col = format!("'{}'", c.replace('\'', "''"));
    if span == 0 {
        let v = show(&lo.to_string());
        return format!("SELECT {v} AS label, {col} || ' = ' || {} AS clause FROM range({BINS})", quoted(&v));
    }
    let edge = |k: &str| format!("({lo} + ((({span}::HUGEINT * {k} + {d}) // {d2}) * {unit})::BIGINT)", d = BINS as i64 * unit - 1, d2 = BINS as i64 * unit);
    let (a, b) = (edge("k"), edge("(k + 1)"));
    let last = BINS - 1;
    // The upper end: a date's last day; else the next edge, and hi for the last bin.
    let end = if date { format!("CASE WHEN k = {last} THEN {hi} ELSE {b} - {DAY} END") } else { format!("CASE WHEN k = {last} THEN {hi} ELSE {b} END") };
    let op = if date { "'<='".to_string() } else { format!("CASE WHEN k = {last} THEN '<=' ELSE '<' END") };
    let clause = format!("{col} || ' >= ' || {} || ' AND ' || {col} || ' ' || {op} || ' ' || {}", quoted(&show("a")), quoted(&show("z")));
    let label = if date { format!("CASE WHEN a = z THEN {} ELSE {} || ' – ' || {} END", show("a"), show("a"), show("z")) }
        else { format!("{} || ' – ' || {}", show("a"), show("z")) };
    // Under 20 days, some date bins hold no day.
    format!("SELECT CASE WHEN z < a THEN 'no days' ELSE {label} END AS label, CASE WHEN z < a THEN 'false' ELSE {clause} END AS clause \
             FROM (SELECT k, {a} AS a, {end} AS z FROM range({BINS}) r(k)) ORDER BY k")
}
/// Rows (v VARCHAR, n BIGINT), the most frequent first, NULL left out.
pub fn top_sql(table: &str, column: &str) -> String {
    let c = ident(column);
    format!("SELECT {c}::VARCHAR AS v, count(*) AS n FROM {table} WHERE {c} IS NOT NULL GROUP BY 1 ORDER BY 2 DESC, 1 LIMIT {TOP}")
}

/// The filter a top-value bar adds: the column's text equals the value.
pub fn top_clause(column: &str, ty: &str, value: &str) -> String {
    let cast = if ty.eq_ignore_ascii_case("VARCHAR") { "" } else { "::VARCHAR" };
    format!("{}{cast} = '{}'", name(column), value.replace('\'', "''"))
}

/// A column name for a filter a person reads: bare when DuckDB takes it as written
/// (lower case letters, digits, _), else quoted.
fn name(column: &str) -> String {
    let plain = column.starts_with(|c: char| c.is_ascii_lowercase() || c == '_')
        && column.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_');
    // DuckDB's reserved words (duckdb_keywords() WHERE keyword_category = 'reserved').
    const RESERVED: &[&str] = &["all", "analyse", "analyze", "and", "any", "array", "as", "asc", "asymmetric", "both", "case", "cast",
        "check", "collate", "column", "constraint", "create", "default", "deferrable", "desc", "describe", "distinct", "do", "else",
        "end", "except", "false", "fetch", "for", "foreign", "from", "group", "having", "in", "initially", "intersect", "into",
        "lambda", "lateral", "leading", "limit", "not", "null", "offset", "on", "only", "or", "order", "pivot", "pivot_longer", "pivot_wider",
        "placing", "primary", "qualify", "references", "returning", "select", "show", "some", "summarize", "symmetric", "table",
        "then", "to", "trailing", "true", "union", "unique", "unpivot", "using", "variadic", "when", "where", "window", "with"];
    if plain && !RESERVED.contains(&column) { column.to_string() } else { ident(column) }
}

/// The filter a histogram bar adds: bin k of BINS equal bins over [lo, hi]. The last bin
/// holds hi. A column with one value (lo = hi) has one bin: the value.
pub fn bin_clause(column: &str, kind: Kind, chart: ChartKind, lo: f64, hi: f64, k: usize) -> String {
    let c = name(column);
    // A date or time column's bins come from temporal_bins_sql.
    let x = match (chart, kind) {
        (ChartKind::Lengths, _) => format!("length({c}::VARCHAR)"),
        _ => c,
    };
    if hi == lo {
        return format!("{x} = {lo}");
    }
    let w = (hi - lo) / BINS as f64;
    let (a, b) = (lo + w * k as f64, lo + w * (k + 1) as f64);
    if k + 1 >= BINS { format!("{x} >= {a} AND {x} <= {hi}") } else { format!("{x} >= {a} AND {x} < {b}") }
}

pub enum Chart {
    Bins(Vec<u64>),
    Top(Vec<(String, u64)>),
    Nothing,
}

pub struct Profile {
    pub name: String,
    pub ty: String,
    pub chart_kind: ChartKind,
    pub total: u64,
    pub nonnull: u64,
    pub distinct: u64,
    /// For Histogram: the values; for Lengths: the lengths.
    pub min: Option<String>,
    pub max: Option<String>,
    pub mean: Option<String>,
    pub chart: Chart,
    /// The histogram's range as numbers (epoch seconds for a time; lengths for Lengths):
    /// what bin_clause needs to turn a bar into a filter.
    pub lo: Option<f64>,
    pub hi: Option<f64>,
}

/// The Vis page fragment: a line with the row count, then one card per column.
pub fn vis_html(rows: u64, profiles: &[Profile]) -> String {
    let mut h = format!("<p class=\"data-note\">{rows} rows · {} columns</p><div class=\"vis\">", profiles.len());
    for p in profiles {
        h += &format!("<section class=\"card\"><h3>{} <small>{}</small></h3>", escape(&p.name), escape(&p.ty.to_lowercase()));
        let mut stats = format!("{} values · {} NULL · {} distinct", p.nonnull, p.total - p.nonnull, p.distinct);
        if let Some(m) = &p.mean { stats += &format!(" · mean {}", escape(m)); }
        if p.total == 0 { stats = "no rows".into(); } else if p.chart_kind == ChartKind::Nothing { stats += " · all NULL"; }
        if p.distinct == 1 { stats += " · one value"; }
        h += &format!("<p class=\"stats\">{stats}</p>");
        match &p.chart {
            Chart::Bins(bins) => {
                let top = (*bins.iter().max().unwrap_or(&0)).max(1) as f64;
                h += "<svg class=\"hist\" viewBox=\"0 0 200 64\" preserveAspectRatio=\"none\" role=\"img\">";
                for (i, n) in bins.iter().enumerate() {
                    let ht = *n as f64 / top * 60.0;
                    h += &format!("<rect x=\"{}\" y=\"{:.2}\" width=\"9\" height=\"{:.2}\"><title>{n}</title></rect>", i * 10, 64.0 - ht, ht);
                }
                h += "</svg>";
                let unit = if p.chart_kind == ChartKind::Lengths { " chars" } else { "" };
                if let (Some(lo), Some(hi)) = (&p.min, &p.max) {
                    h += &format!("<div class=\"axis\"><span>{}{unit}</span><span>{}{unit}</span></div>", escape(lo), escape(hi));
                }
            }
            Chart::Top(top) => {
                let most = top.first().map(|t| t.1).unwrap_or(1).max(1) as f64;
                h += "<ol class=\"top\">";
                for (v, n) in top {
                    let shown: String = v.chars().take(60).collect();
                    let more = if v.chars().count() > 60 { "…" } else { "" };
                    h += &format!("<li><span class=\"v\">{}{more}</span><span class=\"bar\" style=\"width:{:.1}%\"></span><span class=\"n\">{n}</span></li>",
                        escape(&shown), *n as f64 / most * 100.0);
                }
                h += "</ol>";
            }
            Chart::Nothing => {}
        }
        h += "</section>";
    }
    h + "</div>"
}

/// Viz › Stats (Teague, 2026-11-12): `duckeye -Z` as a table. The same columns, in the same
/// order and with the same wording, from the profiles Summary already computes. Where it differs
/// from -Z: a text column's top values are the most frequent (-Z takes the first by name, its
/// LIMIT runs before its ORDER BY); long free text gives its lengths, not top values; the
/// sparkline is an SVG of Summary's 20 bins summed into -Z's 10.
pub fn stats_html(rows: u64, profiles: &[Profile]) -> String {
    let mut h = format!("<p class=\"data-note\">{rows} rows · {} columns</p><div class=\"stats-wrap\"><table class=\"data stats\"><thead><tr>", profiles.len());
    for c in ["column", "type", "non_null", "null_pct", "approx_unique", "distribution", "summary"] { h += &format!("<th>{c}</th>"); }
    h += "</tr></thead><tbody>";
    for p in profiles {
        let null_pct = if p.total == 0 { 0.0 } else { 100.0 * (p.total - p.nonnull) as f64 / p.total as f64 };
        h += &format!("<tr><td>{}</td><td>{}</td><td>{}</td><td>{null_pct:.1}%</td><td>{}</td><td class=\"spark\">{}</td><td>{}</td></tr>",
            escape(&p.name), escape(&p.ty), p.nonnull, p.distinct, sparkline(&p.chart), escape(&summary(rows, p)));
    }
    h + "</tbody></table></div>"
}

/// -Z's sparkline: 10 bins (Summary's 20, summed in pairs), as a small SVG.
fn sparkline(chart: &Chart) -> String {
    let Chart::Bins(bins) = chart else { return String::new() };
    let ten: Vec<u64> = bins.chunks(BINS / 10).map(|c| c.iter().sum()).collect();
    let top = (*ten.iter().max().unwrap_or(&0)).max(1) as f64;
    let mut s = String::from("<svg class=\"sparkline\" viewBox=\"0 0 100 24\" preserveAspectRatio=\"none\" role=\"img\">");
    for (i, n) in ten.iter().enumerate() {
        let ht = if *n == 0 { 0.0 } else { (*n as f64 / top * 22.0).max(1.5) };
        s += &format!("<rect x=\"{}\" y=\"{:.2}\" width=\"8.5\" height=\"{ht:.2}\"><title>{n}</title></rect>", i * 10, 24.0 - ht);
    }
    s + "</svg>"
}

/// -Z's summary column, in its wording.
fn summary(rows: u64, p: &Profile) -> String {
    if p.nonnull == 0 { return "all null".into(); }
    let v = |o: &Option<String>| o.clone().unwrap_or_else(|| "NULL".into());
    match (&p.chart, p.chart_kind) {
        (Chart::Top(top), _) => top.iter().take(3).map(|(k, n)| {
            let k = if k.chars().count() > 40 { k.chars().take(37).collect::<String>() + "..." } else { k.clone() };
            format!("{k} ({:.1}%)", 100.0 * *n as f64 / rows.max(1) as f64)
        }).collect::<Vec<_>>().join(", "),
        (_, ChartKind::Lengths) => format!("chars min: {}, max: {}", v(&p.min), v(&p.max)),
        _ => match Kind::of(&p.ty) {
            Kind::Numeric => format!("min: {}, avg: {}, max: {}", v(&p.min), avg2(p.mean.as_deref()), v(&p.max)),
            Kind::Temporal => {
                let span = match (p.lo, p.hi, p.ty.to_ascii_uppercase().starts_with("TIME") && !p.ty.to_ascii_uppercase().starts_with("TIMESTAMP")) {
                    (Some(lo), Some(hi), false) => format!(" ({})", interval(hi - lo)),
                    _ => String::new(),
                };
                format!("min: {}, max: {}{span}", v(&p.min), v(&p.max))
            }
            Kind::Category => String::new(),
        },
    }
}

/// The mean rounded to 2 places, written as DuckDB writes a DOUBLE ("5.0", "1.23").
fn avg2(mean: Option<&str>) -> String {
    let Some(m) = mean.and_then(|m| m.parse::<f64>().ok()) else { return "NULL".into() };
    let s = format!("{}", (m * 100.0).round() / 100.0);
    if s.contains('.') || s.contains('e') || s.contains("inf") || s.contains("NaN") { s } else { s + ".0" }
}

/// Seconds as DuckDB writes an INTERVAL of days and time ("91 days", "1 day 03:00:00").
fn interval(secs: f64) -> String {
    let t = secs.max(0.0).round() as u64;
    let (d, r) = (t / 86400, t % 86400);
    let days = match d { 0 => String::new(), 1 => "1 day".into(), _ => format!("{d} days") };
    let time = if r == 0 { String::new() } else { format!("{:02}:{:02}:{:02}", r / 3600, r % 3600 / 60, r % 60) };
    match (days.is_empty(), time.is_empty()) { (true, true) => "00:00:00".into(), (false, false) => format!("{days} {time}"), (true, _) => time, (_, true) => days }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn profile(chart_kind: ChartKind, chart: Chart, nonnull: u64) -> Profile {
        Profile { name: "a<b".into(), ty: "BIGINT".into(), chart_kind, total: 3, nonnull, distinct: 1,
            min: Some("1".into()), max: Some("1".into()), mean: Some("1.0".into()), chart, lo: Some(1.0), hi: Some(1.0) }
    }

    #[test] fn kinds_by_type() {
        assert_eq!(Kind::of("BIGINT"), Kind::Numeric);
        assert_eq!(Kind::of("DECIMAL(18,3)"), Kind::Numeric);
        assert_eq!(Kind::of("DATE"), Kind::Temporal);
        assert_eq!(Kind::of("TIMESTAMP WITH TIME ZONE"), Kind::Temporal);
        // Item C (deferred in 379709d): a TIME column was charted as categories.
        assert_eq!(Kind::of("TIME"), Kind::Temporal);
        assert_eq!(Kind::of("TIME WITH TIME ZONE"), Kind::Temporal);
        assert_eq!(Kind::of("VARCHAR"), Kind::Category);
        assert_eq!(Kind::of("MAP(VARCHAR, VARCHAR)"), Kind::Category);
    }
    #[test] fn charts_by_stats() {
        assert_eq!(chart_for(Kind::Numeric, 0, 0, 0.0), ChartKind::Nothing);
        assert_eq!(chart_for(Kind::Numeric, 5, 1, 1.0), ChartKind::Histogram);
        assert_eq!(chart_for(Kind::Category, 10, 9, 80.0), ChartKind::Lengths);
        assert_eq!(chart_for(Kind::Category, 10, 9, 8.0), ChartKind::Top);
        assert_eq!(chart_for(Kind::Category, 10, 2, 80.0), ChartKind::Top);
    }
    #[test] fn html_is_escaped_and_has_no_script() {
        let h = vis_html(3, &[profile(ChartKind::Top, Chart::Top(vec![("<i>".into(), 2)]), 3)]);
        assert!(h.contains("a&lt;b") && h.contains("&lt;i&gt;") && !h.contains("<script"), "{h}");
    }
    #[test] fn an_all_null_column_says_so() {
        let h = vis_html(3, &[profile(ChartKind::Nothing, Chart::Nothing, 0)]);
        assert!(h.contains("all NULL"), "{h}");
    }
    #[test] fn an_empty_file_is_not_all_null() {
        let mut p = profile(ChartKind::Nothing, Chart::Nothing, 0); p.total = 0;
        let h = vis_html(0, &[p]);
        assert!(!h.contains("all NULL") && h.contains("no rows"), "{h}");
    }
    #[test] fn a_single_value_says_so() {
        let mut bins = vec![0; BINS]; bins[0] = 3;
        let h = vis_html(3, &[profile(ChartKind::Histogram, Chart::Bins(bins), 3)]);
        assert!(h.contains("one value"), "{h}");
    }
    #[test] fn bar_clauses_quote_names_and_values() {
        assert_eq!(top_clause("it's \"x\"", "INTEGER", "O'Brien"), "\"it's \"\"x\"\"\"::VARCHAR = 'O''Brien'");
        // Readable where it can be: a plain name bare, a VARCHAR column without a cast.
        assert_eq!(top_clause("element_type", "VARCHAR", "heading"), "element_type = 'heading'");
        assert_eq!(top_clause("Level", "VARCHAR", "x"), "\"Level\" = 'x'", "a capital needs quotes to keep its case");
        assert_eq!(top_clause("order", "VARCHAR", "x"), "\"order\" = 'x'", "a keyword needs quotes");
        assert_eq!(bin_clause("n", Kind::Numeric, ChartKind::Histogram, 0.0, 20.0, 3), "n >= 3 AND n < 4");
        assert_eq!(bin_clause("n", Kind::Numeric, ChartKind::Histogram, 0.0, 20.0, 19), "n >= 19 AND n <= 20", "the last bin holds the max");
        assert_eq!(bin_clause("t", Kind::Category, ChartKind::Lengths, 0.0, 40.0, 1), "length(t::VARCHAR) >= 2 AND length(t::VARCHAR) < 4");
        assert_eq!(bin_clause("n", Kind::Numeric, ChartKind::Histogram, 5.0, 5.0, 0), "n = 5", "one value");
    }
    #[test] fn a_histogram_draws_every_bin() {
        let mut bins = vec![0; BINS]; bins[0] = 3;
        let h = vis_html(3, &[profile(ChartKind::Histogram, Chart::Bins(bins), 3)]);
        assert_eq!(h.matches("<rect").count(), BINS, "{h}");
    }

    // Viz › Stats (Teague, 2026-11-12): `duckeye -Z` as a table, the same columns and wording.
    fn zp(name: &str, ty: &str, chart_kind: ChartKind, chart: Chart, total: u64, nonnull: u64, distinct: u64,
          min: Option<&str>, max: Option<&str>, mean: Option<&str>, lo: Option<f64>, hi: Option<f64>) -> Profile {
        Profile { name: name.into(), ty: ty.into(), chart_kind, total, nonnull, distinct, min: min.map(Into::into),
            max: max.map(Into::into), mean: mean.map(Into::into), chart, lo, hi }
    }
    #[test] fn stats_has_the_z_columns_in_order() {
        let h = stats_html(4, &[]);
        let order = ["column", "type", "non_null", "null_pct", "approx_unique", "distribution", "summary"];
        let at: Vec<usize> = order.iter().map(|c| h.find(&format!("<th>{c}</th>")).unwrap_or_else(|| panic!("{c}: {h}"))).collect();
        assert!(at.windows(2).all(|w| w[0] < w[1]), "{h}");
    }
    #[test] fn stats_numbers_read_like_z() {
        let mut bins = vec![0; BINS]; bins[0] = 1; bins[10] = 1; bins[19] = 1;
        let h = stats_html(4, &[zp("n", "BIGINT", ChartKind::Histogram, Chart::Bins(bins), 4, 3, 3, Some("1"), Some("9"), Some("5.0"), Some(1.0), Some(9.0))]);
        assert!(h.contains("<td>n</td><td>BIGINT</td><td>3</td><td>25.0%</td><td>3</td>"), "{h}");
        assert!(h.contains("min: 1, avg: 5.0, max: 9"), "{h}");
        assert_eq!(h.matches("<rect").count(), 10, "-Z's sparkline has 10 bins: {h}");
    }
    #[test] fn stats_rounds_the_mean_to_two_places_as_z_does() {
        let h = stats_html(3, &[zp("x", "DOUBLE", ChartKind::Histogram, Chart::Bins(vec![1; BINS]), 3, 3, 3, Some("0.5"), Some("2"), Some("1.2346"), Some(0.5), Some(2.0))]);
        assert!(h.contains("avg: 1.23,"), "{h}");
    }
    #[test] fn stats_dates_give_the_span() {
        let h = stats_html(4, &[zp("t", "DATE", ChartKind::Histogram, Chart::Bins(vec![1; BINS]), 4, 4, 4,
            Some("2024-01-01"), Some("2024-04-01"), None, Some(1704067200.0), Some(1711929600.0))]);
        assert!(h.contains("min: 2024-01-01, max: 2024-04-01 (91 days)"), "{h}");
    }
    #[test] fn stats_text_gives_the_most_frequent_values_first() {
        // -Z takes the first values by name, not the most frequent (its LIMIT runs before ORDER BY):
        // Stats shows the commonest. The share is of all rows, as in -Z.
        let top = Chart::Top(vec![("Oakland".into(), 2), ("Albany".into(), 1), ("Berkeley".into(), 1)]);
        let h = stats_html(4, &[zp("city", "VARCHAR", ChartKind::Top, top, 4, 4, 3, None, None, None, None, None)]);
        assert!(h.contains("Oakland (50.0%), Albany (25.0%), Berkeley (25.0%)"), "{h}");
    }
    #[test] fn stats_says_all_null() {
        let h = stats_html(2, &[zp("z", "INTEGER", ChartKind::Nothing, Chart::Nothing, 2, 0, 0, None, None, None, None, None)]);
        assert!(h.contains("<td>100.0%</td>") && h.contains("all null"), "{h}");
    }
    #[test] fn stats_is_escaped() {
        let top = Chart::Top(vec![("<b>".into(), 1)]);
        let h = stats_html(1, &[zp("a<b", "VARCHAR", ChartKind::Top, top, 1, 1, 1, None, None, None, None, None)]);
        assert!(h.contains("a&lt;b") && h.contains("&lt;b&gt;") && !h.contains("<b>"), "{h}");
    }
}
