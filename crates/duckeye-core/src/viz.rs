//! Viz, the third Mode (design: docs/superpowers/specs/2026-11-12-viz-design.md): a chart of
//! the table in force. Column 1 is x, column 2 is y, a third text column splits series. The
//! SQL shapes every chart into rows (xl label, xn number, y number, s series, total); Rust
//! draws static SVG, because duckeye's view runs no scripts; Vega-Lite is the export.

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Chart { Auto, Bar, Line, Scatter, Histogram, Stats }

impl Chart {
    pub fn named(s: &str) -> Chart {
        match s { "bar" => Chart::Bar, "line" => Chart::Line, "scatter" => Chart::Scatter, "histogram" => Chart::Histogram, "stats" => Chart::Stats, _ => Chart::Auto }
    }
}

/// How a column can be placed, from its DuckDB type.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Axis { Number, Time, Text }

pub fn axis_of(ty: &str) -> Axis {
    let t = ty.to_ascii_uppercase();
    if crate::data::is_numeric(&t) { Axis::Number }
    else if t == "DATE" || t.starts_with("TIMESTAMP") || t.starts_with("TIME") { Axis::Time }
    else { Axis::Text }
}

/// A document's duck_blocks, not a query result: Auto counts its blocks by element type.
fn is_blocks(cols: &[(String, String)]) -> bool {
    ["kind", "element_type", "content"].iter().all(|n| cols.iter().any(|c| c.0 == *n))
}

/// Auto's choice from columns 1 and 2 (design, decision 3); other charts stay as asked.
pub fn resolve(chart: Chart, cols: &[(String, String)]) -> Chart {
    if chart != Chart::Auto { return chart; }
    if is_blocks(cols) { return Chart::Bar; }
    let a = |i: usize| cols.get(i).map(|c| axis_of(&c.1));
    match (a(0), a(1)) {
        (Some(Axis::Number | Axis::Time), None) => Chart::Histogram,
        (Some(Axis::Time), Some(Axis::Number)) => Chart::Line,
        (Some(Axis::Number), Some(Axis::Number)) => Chart::Scatter,
        (Some(_), _) => Chart::Bar,
        (None, _) => Chart::Auto,
    }
}

/// The columns a chart reads, in the positions it reads them (Viz 2, Teague 2026-11-12): x,
/// then y, then colour. `x` empty: default_pick. A pick that does not fit the table
/// in force (x is not a column, after a new query) falls back to the table's order. y must be a
/// number, or empty for count; colour needs a y (only lines and scatters split by it) and text.
pub fn pick(cols: &[(String, String)], x: &str, y: &str, s: &str) -> Vec<(String, String)> {
    let find = |n: &str| cols.iter().find(|c| c.0 == n).cloned();
    let Some(xc) = (!x.is_empty()).then(|| find(x)).flatten() else { return default_pick(cols) };
    let mut out = vec![xc];
    if let Some(yc) = find(y).filter(|c| !y.is_empty() && axis_of(&c.1) == Axis::Number) {
        out.push(yc);
        if let Some(sc) = find(s).filter(|c| !s.is_empty() && axis_of(&c.1) == Axis::Text) { out.push(sc); }
    }
    out
}

/// No pick (UX review 3, Teague 2026-11-16): x is column 1, y the first number column after it,
/// and colour the column right after y when that is text. With no number column, or for a
/// document's blocks, the table's own order (count). app.js shows the same picks.
fn default_pick(cols: &[(String, String)]) -> Vec<(String, String)> {
    if cols.is_empty() || is_blocks(cols) { return cols.to_vec(); }
    let Some(yi) = (1..cols.len()).find(|&i| axis_of(&cols[i].1) == Axis::Number) else { return cols.to_vec() };
    // Built here, not through pick: a column 1 named "" would send pick back here for ever.
    let mut out = vec![cols[0].clone(), cols[yi].clone()];
    if let Some(sc) = cols.get(yi + 1).filter(|c| axis_of(&c.1) == Axis::Text) { out.push(sc.clone()); }
    out
}

pub const BAR_LIMIT: usize = 30;
pub const POINT_LIMIT: usize = 2000;
pub const BINS: usize = 30;
pub const SERIES: usize = 8;

fn ident(s: &str) -> String { format!("\"{}\"", s.replace('"', "\"\"")) }
fn escape(s: &str) -> String {
    s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;")
}

/// The x value as a number: epoch seconds for a time.
fn numeric(c: &str, axis: Axis) -> String {
    match axis { Axis::Time => format!("epoch({c})::DOUBLE"), _ => format!("{c}::DOUBLE") }
}

/// The chart's rows: xl VARCHAR, xn DOUBLE, y DOUBLE, s VARCHAR, total BIGINT, in drawing
/// order. `total` is the size of what the chart was cut from: categories for a bar chart,
/// points for a line or a scatter, values for a histogram.
pub fn viz_sql(table: &str, cols: &[(String, String)], chart: Chart) -> Result<String, String> {
    if chart == Chart::Stats { return Err("Stats is a table of the columns, not a chart".into()); }
    let blocks = is_blocks(cols);
    let chart = resolve(chart, cols);
    let first = cols.first().ok_or("there are no columns to chart")?;
    let (x, xa) = if blocks && chart == Chart::Bar { (ident("element_type"), Axis::Text) } else { (ident(&first.0), axis_of(&first.1)) };
    let y = cols.get(1).filter(|c| !blocks && axis_of(&c.1) == Axis::Number).map(|c| ident(&c.0));
    let s = cols.get(2).filter(|c| !blocks && axis_of(&c.1) == Axis::Text).map(|c| ident(&c.0));
    let need_y = || y.clone().ok_or_else(|| "this chart needs a number in column 2".to_string());
    let need_x = || if xa == Axis::Text { Err("this chart needs a number or a time in column 1".to_string()) } else { Ok(numeric(&x, xa)) };
    // Series: the 8 commonest values of column 3 keep their names; the rest are "other".
    let series = |from: &str| match &s {
        Some(s) => format!("CASE WHEN coalesce({s}::VARCHAR, '(NULL)') IN (SELECT coalesce({s}::VARCHAR, '(NULL)') FROM {from} GROUP BY 1 ORDER BY count(*) DESC, 1 LIMIT {SERIES}) THEN coalesce({s}::VARCHAR, '(NULL)') ELSE 'other' END"),
        None => "NULL::VARCHAR".into(),
    };
    Ok(match chart {
        Chart::Stats => return Err("Stats is a table of the columns, not a chart".into()),
        Chart::Bar | Chart::Auto => {
            let ye = y.as_deref().map(|y| format!("{y}::DOUBLE")).unwrap_or_else(|| "1::DOUBLE".into());
            // Infinite values are left out, as in the other charts: one inf would flatten every bar.
            format!("WITH v AS (SELECT coalesce({x}::VARCHAR, '(NULL)') AS xl, {ye} AS y FROM {table} WHERE coalesce(isfinite({ye}), true)), \
                g AS (SELECT xl, coalesce(sum(y), 0) AS y FROM v GROUP BY xl), \
                top AS (SELECT xl, y FROM g ORDER BY y DESC, xl LIMIT {BAR_LIMIT}), \
                rest AS (SELECT count(*) AS n, sum(y) AS y FROM g WHERE xl NOT IN (SELECT xl FROM top)), \
                total AS (SELECT count(*) AS total FROM g) \
                SELECT xl, xn, y, s, total FROM (\
                SELECT xl, NULL::DOUBLE AS xn, y, NULL::VARCHAR AS s, 0 AS o FROM top \
                UNION ALL SELECT 'other', NULL::DOUBLE, y, NULL::VARCHAR, 1 FROM rest WHERE n > 0), total \
                ORDER BY o, y DESC, xl")
        }
        Chart::Line => {
            let (xn, y) = (need_x()?, need_y()?);
            format!("WITH v AS (SELECT {x}::VARCHAR AS xl, {xn} AS xn, {y}::DOUBLE AS y, {} AS s FROM {table}) \
                SELECT xl, xn, y, s, count(*) OVER () AS total FROM v WHERE isfinite(xn) AND isfinite(y) \
                ORDER BY xn, s LIMIT {POINT_LIMIT}", series(table))
        }
        Chart::Scatter => {
            let (xn, y) = (need_x()?, need_y()?);
            format!("SELECT * FROM (SELECT {x}::VARCHAR AS xl, {xn} AS xn, {y}::DOUBLE AS y, {} AS s, count(*) OVER () AS total \
                FROM {table} WHERE isfinite({xn}) AND isfinite({y}::DOUBLE)) USING SAMPLE {POINT_LIMIT} ROWS (reservoir, 1)", series(table))
        }
        Chart::Histogram => {
            let xn = need_x()?;
            // A naive timestamp, not to_timestamp's TIMESTAMPTZ: the label must not move with the
            // session's time zone (review of 5ab88da). The format follows the column's type.
            let ty = first.1.to_ascii_uppercase();
            let fmt = if ty == "DATE" { "%Y-%m-%d" } else if ty.starts_with("TIMESTAMP") { "%Y-%m-%d %H:%M" } else { "%H:%M" };
            let label = match xa {
                Axis::Time => format!("strftime(make_timestamp(((lo + i * w) * 1000000)::BIGINT), '{fmt}')"),
                _ => "printf('%.4g', lo + i * w)".to_string(),
            };
            format!("WITH v AS (SELECT {xn} AS v FROM {table} WHERE isfinite({xn})), \
                b AS (SELECT min(v) AS lo, max(v) AS hi, count(*) AS total FROM v), \
                k AS (SELECT lo, hi, total, CASE WHEN hi > lo THEN {BINS} ELSE 1 END AS k, CASE WHEN hi > lo THEN (hi - lo) / {BINS} ELSE 1 END AS w FROM b WHERE total > 0), \
                h AS (SELECT coalesce(least(floor((v - lo) / nullif(hi - lo, 0) * {BINS}), k - 1), 0)::BIGINT AS i, count(*) AS n FROM v, k GROUP BY 1), \
                bins AS (SELECT unnest(range(k)) AS i, lo, w, total FROM k) \
                SELECT {label} AS xl, lo + i * w AS xn, coalesce(n, 0)::DOUBLE AS y, NULL::VARCHAR AS s, total \
                FROM bins LEFT JOIN h USING (i) ORDER BY i")
        }
    })
}

/// Viz V1 (2026-11-12): how a date or timestamp x is grouped on a line chart. Values in a group
/// are summed, or counted when there is no y; the chart's y name says which.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum By { Value, Auto, Day, Week, Month, Year }

impl By {
    pub fn named(s: &str) -> By {
        match s { "value" => By::Value, "day" => By::Day, "week" => By::Week, "month" => By::Month, "year" => By::Year, _ => By::Auto }
    }
}

/// A line chart whose x is a DATE or a TIMESTAMP (date_trunc refuses TIME, measured).
pub fn groups_by(cols: &[(String, String)], chart: Chart) -> bool {
    let ty = cols.first().map(|c| c.1.to_ascii_uppercase()).unwrap_or_default();
    resolve(chart, cols) == Chart::Line && (ty == "DATE" || ty.starts_with("TIMESTAMP"))
}

/// The unit as SQL: a literal, or for Auto the unit the span calls for. Up to 2 days: the values
/// themselves; up to 92 days: day; up to 3 years: week; up to 15 years: month; then year.
pub fn by_unit_sql(table: &str, cols: &[(String, String)], by: By) -> String {
    let x = cols.first().map(|c| ident(&c.0)).unwrap_or_default();
    match by {
        By::Value => "'value'".into(), By::Day => "'day'".into(), By::Week => "'week'".into(),
        By::Month => "'month'".into(), By::Year => "'year'".into(),
        By::Auto => format!("(SELECT CASE WHEN s IS NULL OR s <= 172800 THEN 'value' WHEN s <= 7948800 THEN 'day' \
            WHEN s <= 94608000 THEN 'week' WHEN s <= 473040000 THEN 'month' ELSE 'year' END \
            FROM (SELECT epoch(max({x}::TIMESTAMP)) - epoch(min({x}::TIMESTAMP)) AS s FROM {table}))"),
    }
}

/// viz_sql, with a date line grouped `by`. Anything else is viz_sql's chart, unchanged.
pub fn viz_sql_by(table: &str, cols: &[(String, String)], chart: Chart, by: By) -> Result<String, String> {
    if by == By::Value || !groups_by(cols, chart) { return viz_sql(table, cols, chart); }
    let x = ident(&cols[0].0);
    let y = cols.get(1).filter(|c| axis_of(&c.1) == Axis::Number).map(|c| format!("{}::DOUBLE", ident(&c.0))).unwrap_or_else(|| "1::DOUBLE".into());
    let s = match cols.get(2).filter(|c| axis_of(&c.1) == Axis::Text) {
        Some(c) => { let s = ident(&c.0); format!("CASE WHEN coalesce({s}::VARCHAR, '(NULL)') IN (SELECT coalesce({s}::VARCHAR, '(NULL)') FROM {table} GROUP BY 1 ORDER BY count(*) DESC, 1 LIMIT {SERIES}) THEN coalesce({s}::VARCHAR, '(NULL)') ELSE 'other' END") }
        None => "NULL::VARCHAR".into(),
    };
    let unit = by_unit_sql(table, cols, by);
    Ok(format!("WITH u AS (SELECT {unit} AS unit), \
        v AS (SELECT {x}::TIMESTAMP AS x0, {y} AS y, {s} AS s FROM {table} WHERE {x} IS NOT NULL AND isfinite({y})), \
        b AS (SELECT CASE WHEN unit = 'value' THEN x0 ELSE date_trunc(unit, x0) END AS xb, s, sum(y) AS y FROM v, u GROUP BY ALL) \
        SELECT CASE (SELECT unit FROM u) WHEN 'year' THEN strftime(xb, '%Y') WHEN 'month' THEN strftime(xb, '%Y-%m') \
        WHEN 'value' THEN xb::VARCHAR ELSE strftime(xb, '%Y-%m-%d') END AS xl, epoch(xb)::DOUBLE AS xn, y, s, count(*) OVER () AS total \
        FROM b ORDER BY xn, s LIMIT {POINT_LIMIT}"))
}

/// names, for a grouped date line: y is "sum of y", or "count" with no y.
pub fn names_by(cols: &[(String, String)], chart: Chart, by: By) -> (String, String) {
    let (x, y) = names(cols, chart);
    if by == By::Value || !groups_by(cols, chart) { return (x, y); }
    match cols.get(1).filter(|c| axis_of(&c.1) == Axis::Number) { Some(c) => (x, format!("sum of {}", c.0)), None => (x, "count".into()) }
}

/// What the chart leaves out of the table, from the first row's `total`; "" when nothing.
pub fn viz_note(chart: Chart, shown: usize, total: u64) -> String {
    let n = |v: u64| { let s = v.to_string(); let mut o = String::new();
        for (i, c) in s.chars().enumerate() { if i > 0 && (s.len() - i) % 3 == 0 { o.push(','); } o.push(c); } o };
    match chart {
        Chart::Bar | Chart::Auto if total as usize > BAR_LIMIT => format!("the {BAR_LIMIT} largest of {} categories; the rest as \"other\"", n(total)),
        Chart::Line if total as usize > shown => format!("the first {} of {} points, in x order", n(shown as u64), n(total)),
        Chart::Scatter if total as usize > shown => format!("a sample of {} of {} points", n(shown as u64), n(total)),
        _ => String::new(),
    }
}

/// The x and y axis names for a chart of `cols`.
pub fn names(cols: &[(String, String)], chart: Chart) -> (String, String) {
    let chart = resolve(chart, cols);
    if is_blocks(cols) && chart == Chart::Bar { return ("element_type".into(), "blocks".into()); }
    let x = cols.first().map(|c| c.0.clone()).unwrap_or_default();
    let y = match cols.get(1) {
        Some(c) if chart != Chart::Histogram && axis_of(&c.1) == Axis::Number => c.0.clone(),
        _ => "count".into(),
    };
    (x, y)
}

/// One row of a chart.
#[derive(Debug, Clone, PartialEq)]
pub struct Point { pub xl: String, pub xn: Option<f64>, pub y: f64, pub s: Option<String> }

const W: f64 = 640.0;
const COLOURS: [&str; 8] = ["#4e79a7", "#f28e2b", "#e15759", "#76b7b2", "#59a14f", "#edc948", "#b07aa1", "#ff9da7"];

fn style() -> String {
    let mut c = String::from("<style>.viz text{font:12px sans-serif;fill:currentColor}.viz .lbl{fill:var(--muted,#666)}\
.viz .axis{stroke:var(--line,#ccc);stroke-width:1}.viz .note{fill:var(--muted,#666);font-style:italic}\
.viz .title{font-weight:600}.viz polyline{fill:none;stroke-width:2}");
    for (i, col) in COLOURS.iter().enumerate() {
        let col = if i == 0 { "var(--accent,#4e79a7)".to_string() } else { col.to_string() };
        c += &format!(".viz .s{i}{{fill:{col};stroke:{col}}}.viz polyline.s{i}{{fill:none}}");
    }
    c + "</style>"
}

fn num_label(v: f64) -> String {
    let (v2, unit) = match v.abs() { a if a >= 1e9 => (v / 1e9, "G"), a if a >= 1e6 => (v / 1e6, "M"), a if a >= 1e4 => (v / 1e3, "k"), _ => (v, "") };
    let mut t = format!("{v2:.3}");
    // Trim the decimals only: 60.000 is 60, 1.500 is 1.5; never 60 to 6.
    if t.contains('.') { t = t.trim_end_matches('0').trim_end_matches('.').to_string(); }
    if t == "-0" { t = "0".into(); }
    t + unit
}

/// Round tick values that cover lo..hi: steps of 1, 2 or 5 times a power of ten.
fn ticks(lo: f64, hi: f64) -> Vec<f64> {
    if !(hi > lo) { return vec![lo]; }
    let raw = (hi - lo) / 5.0;
    let p = 10f64.powf(raw.log10().floor());
    let step = [1.0, 2.0, 5.0, 10.0].iter().map(|m| m * p).find(|s| *s >= raw).unwrap_or(10.0 * p);
    let mut t = (lo / step).ceil() * step;
    let mut out = vec![];
    while t <= hi + step * 1e-9 { out.push(t); t += step; }
    out
}

fn short(s: &str, n: usize) -> String {
    if s.chars().count() > n { s.chars().take(n - 1).collect::<String>() + "…" } else { s.to_string() }
}

/// Series names in first-seen order (at most 8 named plus "other", from the SQL).
fn series_of(points: &[Point]) -> Vec<String> {
    let mut v: Vec<String> = vec![];
    for p in points { if let Some(s) = &p.s { if !v.contains(s) { v.push(s.clone()); } } }
    v
}
fn class_of(series: &[String], s: &Option<String>) -> usize {
    s.as_ref().and_then(|s| series.iter().position(|x| x == s)).unwrap_or(0) % COLOURS.len()
}

/// Is x a time? The SQL labels a time as text and a number as itself.
fn x_is_number(points: &[Point]) -> bool { points.iter().all(|p| p.xl.trim().parse::<f64>().is_ok()) }

/// The chart as static SVG: title, axes, marks (each with a <title> for a long press), legend.
/// `note` says when the chart shows less than the table.
pub fn viz_svg(chart: Chart, points: &[Point], x_name: &str, y_name: &str, note: &str) -> String {
    let title = format!("{} by {}", escape(y_name), escape(x_name));
    let open = |h: f64| format!("<svg xmlns=\"http://www.w3.org/2000/svg\" class=\"viz\" viewBox=\"0 0 {W} {h}\" width=\"100%\" role=\"img\" aria-label=\"{title}\">{}<text class=\"title\" x=\"8\" y=\"18\">{title}</text>", style());
    let note_at = |y: f64| if note.is_empty() { String::new() } else { format!("<text class=\"note\" x=\"8\" y=\"{y}\">{}</text>", escape(note)) };
    if points.is_empty() {
        return open(60.0) + "<text class=\"note\" x=\"8\" y=\"44\">nothing to draw: no rows with values for this chart</text></svg>";
    }
    match chart {
        Chart::Bar | Chart::Auto => {
            // Horizontal bars, so a phone can read the category names.
            let (left, row, top) = (170.0, 20.0, 36.0);
            let h = top + row * points.len() as f64 + 40.0;
            let max = points.iter().map(|p| p.y).fold(0.0, f64::max);
            let min = points.iter().map(|p| p.y).fold(0.0, f64::min);
            let span = (max - min).max(f64::MIN_POSITIVE);
            let px = |v: f64| left + (v - min) / span * (W - left - 60.0);
            let mut o = open(h);
            for (i, p) in points.iter().enumerate() {
                let y0 = top + row * i as f64;
                let (a, b) = (px(0.0f64.max(min)), px(p.y));
                o += &format!("<text class=\"lbl\" x=\"{}\" y=\"{:.1}\" text-anchor=\"end\">{}</text>", left - 6.0, y0 + 14.0, escape(&short(&p.xl, 24)));
                o += &format!("<rect class=\"mark s0\" x=\"{:.1}\" y=\"{:.1}\" width=\"{:.1}\" height=\"{}\"><title>{}: {}</title></rect>",
                    a.min(b), y0 + 2.0, (b - a).abs().max(0.5), row - 4.0, escape(&p.xl), num_label(p.y));
                o += &format!("<text class=\"lbl\" x=\"{:.1}\" y=\"{:.1}\">{}</text>", a.max(b) + 4.0, y0 + 14.0, num_label(p.y));
            }
            o += &format!("<line class=\"axis\" x1=\"{left}\" y1=\"{top}\" x2=\"{left}\" y2=\"{}\"/>", top + row * points.len() as f64);
            o + &note_at(h - 12.0) + "</svg>"
        }
        _ => {
            let (left, right, top, bottom, h) = (60.0, 16.0, 36.0, 60.0, 380.0);
            let series = series_of(points);
            let legend_h = if series.is_empty() { 0.0 } else { 22.0 * ((series.len() as f64) / 4.0).ceil() };
            let total_h = h + legend_h + if note.is_empty() { 0.0 } else { 20.0 };
            let hist = chart == Chart::Histogram;
            let xs: Vec<f64> = points.iter().enumerate().map(|(i, p)| if hist { i as f64 } else { p.xn.unwrap_or(i as f64) }).collect();
            let (xlo, xhi) = xs.iter().fold((f64::MAX, f64::MIN), |a, v| (a.0.min(*v), a.1.max(*v)));
            let xhi = if hist { xhi + 1.0 } else { xhi };
            let mut ylo = points.iter().map(|p| p.y).fold(f64::MAX, f64::min);
            let mut yhi = points.iter().map(|p| p.y).fold(f64::MIN, f64::max);
            if hist || ylo > 0.0 && chart == Chart::Line && ylo < yhi * 0.25 { ylo = ylo.min(0.0); }
            if !(yhi > ylo) { yhi = ylo + 1.0; ylo -= 1.0; }
            let pw = W - left - right; let ph = h - top - bottom;
            let fx = |v: f64| left + if xhi > xlo { (v - xlo) / (xhi - xlo) * pw } else { pw / 2.0 };
            let fy = |v: f64| top + ph - (v - ylo) / (yhi - ylo) * ph;
            let mut o = open(total_h);
            for t in ticks(ylo, yhi) {
                o += &format!("<line class=\"axis\" x1=\"{left}\" y1=\"{:.1}\" x2=\"{}\" y2=\"{:.1}\" opacity=\"0.4\"/><text class=\"lbl\" x=\"{}\" y=\"{:.1}\" text-anchor=\"end\">{}</text>",
                    fy(t), W - right, fy(t), left - 6.0, fy(t) + 4.0, num_label(t));
            }
            o += &format!("<line class=\"axis\" x1=\"{left}\" y1=\"{}\" x2=\"{}\" y2=\"{}\"/>", top + ph, W - right, top + ph);
            // x labels: round ticks for numbers; for times and bins, the first, middle and last label.
            if !hist && x_is_number(points) {
                for t in ticks(xlo, xhi) { o += &format!("<text class=\"lbl\" x=\"{:.1}\" y=\"{}\" text-anchor=\"middle\">{}</text>", fx(t), top + ph + 16.0, num_label(t)); }
            } else {
                let n = points.len();
                let mut picks = vec![0, n / 2, n - 1]; picks.dedup();
                for (j, i) in picks.into_iter().enumerate() {
                    let anchor = ["start", "middle", "end"][if n == 1 { 1 } else { j.min(2) }];
                    let x = if hist { fx(xs[i] + 0.5) } else { fx(xs[i]) };
                    o += &format!("<text class=\"lbl\" x=\"{x:.1}\" y=\"{}\" text-anchor=\"{anchor}\">{}</text>", top + ph + 16.0, escape(&short(&points[i].xl, 20)));
                }
            }
            o += &format!("<text class=\"lbl\" x=\"{}\" y=\"{}\" text-anchor=\"middle\">{}</text>", left + pw / 2.0, top + ph + 34.0, escape(x_name));
            match chart {
                Chart::Histogram => {
                    let bw = pw / points.len() as f64;
                    for (i, p) in points.iter().enumerate() {
                        o += &format!("<rect class=\"mark s0\" x=\"{:.1}\" y=\"{:.1}\" width=\"{:.1}\" height=\"{:.1}\"><title>{}: {}</title></rect>",
                            fx(i as f64) + 0.5, fy(p.y), (bw - 1.0).max(0.5), fy(ylo) - fy(p.y), escape(&p.xl), num_label(p.y));
                    }
                }
                Chart::Line => {
                    let groups: Vec<Option<String>> = if series.is_empty() { vec![None] } else { series.iter().cloned().map(Some).collect() };
                    for g in &groups {
                        let pts: Vec<String> = points.iter().zip(&xs).filter(|(p, _)| &p.s == g).map(|(p, x)| format!("{:.1},{:.1}", fx(*x), fy(p.y))).collect();
                        o += &format!("<polyline class=\"mark s{}\" points=\"{}\"><title>{}</title></polyline>", class_of(&series, g), pts.join(" "), escape(g.as_deref().unwrap_or(y_name)));
                    }
                }
                _ => for (p, x) in points.iter().zip(&xs) {
                    o += &format!("<circle class=\"mark s{}\" cx=\"{:.1}\" cy=\"{:.1}\" r=\"3\" opacity=\"0.7\"><title>{}, {}</title></circle>",
                        class_of(&series, &p.s), fx(*x), fy(p.y), escape(&p.xl), num_label(p.y));
                },
            }
            if !series.is_empty() {
                o += "<g class=\"legend\">";
                for (i, s) in series.iter().enumerate() {
                    let (lx, ly) = (8.0 + 158.0 * (i % 4) as f64, h + 22.0 * (i / 4) as f64);
                    o += &format!("<rect class=\"swatch s{}\" x=\"{lx}\" y=\"{}\" width=\"12\" height=\"12\"/><text x=\"{}\" y=\"{}\">{}</text>", i % COLOURS.len(), ly - 10.0, lx + 16.0, ly, escape(&short(s, 18)));
                }
                o += "</g>";
            }
            o + &note_at(h + legend_h + 10.0) + "</svg>"
        }
    }
}

fn js(s: &str) -> String {
    let mut o = String::from("\"");
    for c in s.chars() {
        match c { '"' => o += "\\\"", '\\' => o += "\\\\", '\n' => o += "\\n", '\r' => o += "\\r", '\t' => o += "\\t",
            c if (c as u32) < 0x20 => o += &format!("\\u{:04x}", c as u32), c => o.push(c) }
    }
    o + "\""
}
fn jn(v: f64) -> String { if v.is_finite() { format!("{v}") } else { "null".into() } }

/// The chart as a Vega-Lite v5 spec with its data inlined (Save writes .vl.json).
pub fn viz_vegalite(chart: Chart, points: &[Point], x_name: &str, y_name: &str) -> String {
    let rows: Vec<String> = points.iter().map(|p| format!("{{\"s\":{},\"xl\":{},\"xn\":{},\"y\":{}}}",
        p.s.as_deref().map(js).unwrap_or("null".into()), js(&p.xl), p.xn.map(jn).unwrap_or("null".into()), jn(p.y))).collect();
    let colour = if points.iter().any(|p| p.s.is_some()) { ",\"color\":{\"field\":\"s\",\"type\":\"nominal\",\"title\":null}" } else { "" };
    let (xt, yt) = (js(x_name), js(y_name));
    let x_field = if x_is_number(points) { format!("{{\"field\":\"xn\",\"type\":\"quantitative\",\"title\":{xt}}}") } else { format!("{{\"field\":\"xl\",\"type\":\"temporal\",\"title\":{xt}}}") };
    let (mark, enc) = match chart {
        Chart::Line => ("line", format!("\"x\":{x_field},\"y\":{{\"field\":\"y\",\"type\":\"quantitative\",\"title\":{yt}}}{colour}")),
        Chart::Scatter => ("point", format!("\"x\":{x_field},\"y\":{{\"field\":\"y\",\"type\":\"quantitative\",\"title\":{yt}}}{colour}")),
        Chart::Histogram => ("bar", format!("\"x\":{{\"field\":\"xl\",\"type\":\"ordinal\",\"sort\":null,\"title\":{xt}}},\"y\":{{\"field\":\"y\",\"type\":\"quantitative\",\"title\":\"count\"}}")),
        _ => ("bar", format!("\"y\":{{\"field\":\"xl\",\"type\":\"nominal\",\"sort\":null,\"title\":{xt}}},\"x\":{{\"field\":\"y\",\"type\":\"quantitative\",\"title\":{yt}}}")),
    };
    format!("{{\"$schema\":\"https://vega.github.io/schema/vega-lite/v5.json\",\"title\":{},\"data\":{{\"values\":[{}]}},\"mark\":\"{mark}\",\"encoding\":{{{enc}}}}}",
        js(&format!("{y_name} by {x_name}")), rows.join(","))
}

#[cfg(test)]
mod tests {
    use super::*;
    fn c(n: &str, t: &str) -> (String, String) { (n.into(), t.into()) }
    fn p(xl: &str, xn: Option<f64>, y: f64, s: Option<&str>) -> Point { Point { xl: xl.into(), xn, y, s: s.map(|s| s.into()) } }

    #[test] fn auto_picks_from_the_column_types() {
        assert_eq!(resolve(Chart::Auto, &[c("day", "DATE"), c("n", "BIGINT")]), Chart::Line);
        assert_eq!(resolve(Chart::Auto, &[c("city", "VARCHAR"), c("n", "BIGINT")]), Chart::Bar);
        assert_eq!(resolve(Chart::Auto, &[c("a", "DOUBLE"), c("b", "INTEGER")]), Chart::Scatter);
        assert_eq!(resolve(Chart::Auto, &[c("a", "DOUBLE")]), Chart::Histogram);
        assert_eq!(resolve(Chart::Auto, &[c("kind", "VARCHAR")]), Chart::Bar);
        assert_eq!(resolve(Chart::Auto, &[c("kind", "VARCHAR"), c("element_type", "VARCHAR"), c("content", "VARCHAR")]), Chart::Bar);
        assert_eq!(resolve(Chart::Line, &[c("kind", "VARCHAR")]), Chart::Line, "an asked chart stays");
    }
    #[test] fn a_document_with_no_query_shows_its_blocks_by_element_type() {
        let blocks = [c("kind", "VARCHAR"), c("element_type", "VARCHAR"), c("content", "VARCHAR"), c("level", "INTEGER")];
        let sql = viz_sql("duckeye_data", &blocks, Chart::Auto).unwrap();
        assert!(sql.contains("\"element_type\"") && !sql.contains("\"kind\"::VARCHAR AS xl"), "blocks: count by element_type: {sql}");
    }
    #[test] fn sql_for_each_chart() {
        let bar = viz_sql("duckeye_rows", &[c("city", "VARCHAR"), c("n", "BIGINT")], Chart::Bar).unwrap();
        assert!(bar.contains("LIMIT 30") && bar.contains("sum(y)") && bar.contains("FROM duckeye_rows"), "{bar}");
        let count = viz_sql("duckeye_rows", &[c("city", "VARCHAR")], Chart::Bar).unwrap();
        assert!(count.contains("1::DOUBLE AS y"), "one text column: counts: {count}");
        let line = viz_sql("t", &[c("day", "DATE"), c("n", "BIGINT")], Chart::Line).unwrap();
        assert!(line.contains("epoch(\"day\")") && line.contains("ORDER BY xn") && line.contains("LIMIT 2000"), "{line}");
        let sc = viz_sql("t", &[c("a", "DOUBLE"), c("b", "DOUBLE")], Chart::Scatter).unwrap();
        assert!(sc.contains("USING SAMPLE 2000 ROWS") && sc.contains("isfinite"), "{sc}");
        let h = viz_sql("t", &[c("a", "DOUBLE")], Chart::Histogram).unwrap();
        assert!(h.contains("* 30") && h.contains("isfinite"), "{h}");
        assert!(viz_sql("t", &[c("m", "MAP(VARCHAR, VARCHAR)"), c("n", "BIGINT")], Chart::Line).is_err(), "a map cannot be an x axis for a line");
        assert!(viz_sql("t", &[], Chart::Auto).is_err());
    }
    #[test] fn svg_marks_and_escaping() {
        let bars = [p("<Oak>", None, 3.0, None), p("Berk", None, 1.0, None)];
        let s = viz_svg(Chart::Bar, &bars, "city", "n", "");
        assert_eq!(s.matches("<rect class=\"mark").count(), 2, "{s}");
        assert!(s.contains("&lt;Oak&gt;") && !s.contains("<Oak>") && !s.contains("<script"), "{s}");
        let pts: Vec<Point> = (0..5).map(|i| p(&i.to_string(), Some(i as f64), i as f64 * 2.0, Some(if i % 2 == 0 { "a" } else { "b" }))).collect();
        let sc = viz_svg(Chart::Scatter, &pts, "x", "y", "");
        assert_eq!(sc.matches("<circle").count(), 5, "{sc}");
        assert!(sc.contains("class=\"legend\"") && sc.contains(">a<") && sc.contains(">b<"), "two series, a legend: {sc}");
        let ln = viz_svg(Chart::Line, &pts, "x", "y", "");
        assert_eq!(ln.matches("<polyline").count(), 2, "a line per series: {ln}");
        let note = viz_svg(Chart::Bar, &bars, "city", "n", "the 30 largest of 412");
        assert!(note.contains("the 30 largest of 412"));
        assert!(viz_svg(Chart::Bar, &[], "city", "n", "").contains("nothing to draw"));
    }
    #[test] fn numbers_keep_their_zeros() {
        assert_eq!([num_label(60.0), num_label(100.0), num_label(0.0), num_label(1.5), num_label(0.125), num_label(12000.0), num_label(-20.0), num_label(2.5e6)],
            ["60", "100", "0", "1.5", "0.125", "12k", "-20", "2.5M"]);
    }
    #[test] fn the_note_sits_below_the_legend() {
        let pts: Vec<Point> = (0..4).map(|i| p(&i.to_string(), Some(i as f64), i as f64, Some(if i % 2 == 0 { "a" } else { "b" }))).collect();
        let s = viz_svg(Chart::Scatter, &pts, "x", "y", "a sample");
        let y_of = |tag: &str| { let at = s.find(tag).unwrap(); let t = &s[at..]; let v = &t[t.find(" y=\"").unwrap() + 4..]; v[..v.find('"').unwrap()].parse::<f64>().unwrap() };
        let legend_y = y_of("<g class=\"legend\"><rect");
        assert!(y_of("<text class=\"note\"") > legend_y + 12.0, "{s}");
    }
    #[test] fn axis_names_follow_the_chart() {
        let blocks = [c("kind", "VARCHAR"), c("element_type", "VARCHAR"), c("content", "VARCHAR")];
        assert_eq!(names(&blocks, Chart::Bar), ("element_type".to_string(), "blocks".to_string()));
        assert_eq!(names(&[c("city", "VARCHAR"), c("n", "BIGINT")], Chart::Bar), ("city".to_string(), "n".to_string()));
        assert_eq!(names(&[c("city", "VARCHAR"), c("kind", "VARCHAR")], Chart::Bar), ("city".to_string(), "count".to_string()));
        assert_eq!(names(&[c("a", "DOUBLE"), c("b", "DOUBLE")], Chart::Histogram), ("a".to_string(), "count".to_string()));
    }
    #[test] fn vegalite_is_json_with_the_right_mark() {
        let v = viz_vegalite(Chart::Line, &[p("2024-01-01", Some(1.0), 3.0, Some("a\"b"))], "day", "n");
        assert!(v.starts_with("{\"$schema\":\"https://vega.github.io/schema/vega-lite/v5.json\"") && v.contains("\"mark\":\"line\""), "{v}");
        assert!(v.contains("\"s\":\"a\\\"b\""), "quotes escaped: {v}");
        assert!(viz_vegalite(Chart::Scatter, &[], "a", "b").contains("\"mark\":\"point\""));
    }

    // Viz 2 (Teague, 2026-11-12): x / y / colour pickers. A pick reorders the table's columns
    // into the positions the charts read (x, then y, then colour); the query is not touched.
    #[test] fn no_pick_keeps_the_table_order() {
        let cols = [c("a", "VARCHAR"), c("n", "BIGINT"), c("s", "VARCHAR")];
        assert_eq!(pick(&cols, "", "", ""), cols.to_vec());
    }
    // UX review 3 (Teague, 2026-11-16): with no pick, y is the first number column, not column 2;
    // colour is the column right after y when it is text. The page shows the same picks (app.js).
    #[test] fn no_pick_charts_the_first_number_column() {
        let cols = [c("day", "DATE"), c("city", "VARCHAR"), c("sales", "DOUBLE"), c("kind", "VARCHAR")];
        assert_eq!(pick(&cols, "", "", ""), vec![c("day", "DATE"), c("sales", "DOUBLE"), c("kind", "VARCHAR")]);
        let cols = [c("day", "DATE"), c("city", "VARCHAR"), c("sales", "DOUBLE"), c("n", "BIGINT")];
        assert_eq!(pick(&cols, "", "", ""), vec![c("day", "DATE"), c("sales", "DOUBLE")], "no colour when the next column is a number");
        let cols = [c("city", "VARCHAR"), c("kind", "VARCHAR")];
        assert_eq!(pick(&cols, "", "", ""), cols.to_vec(), "no number column: count, in the table's order");
        let blocks = [c("kind", "VARCHAR"), c("element_type", "VARCHAR"), c("content", "VARCHAR"), c("level", "INTEGER")];
        assert_eq!(pick(&blocks, "", "", ""), blocks.to_vec(), "a document's blocks keep their own default");
    }
    #[test] fn no_pick_with_an_unnamed_first_column_does_not_loop() {
        // A column 1 named "" once sent default_pick back into pick with an empty x (review, 2026-11-16).
        let cols = [c("", "VARCHAR"), c("n", "BIGINT")];
        assert_eq!(pick(&cols, "", "", ""), cols.to_vec());
    }
    #[test] fn a_pick_puts_x_y_and_colour_first_and_drops_the_rest() {
        let cols = [c("city", "VARCHAR"), c("day", "DATE"), c("n", "BIGINT"), c("kind", "VARCHAR")];
        assert_eq!(pick(&cols, "day", "n", "city"), vec![c("day", "DATE"), c("n", "BIGINT"), c("city", "VARCHAR")]);
        assert_eq!(resolve(Chart::Auto, &pick(&cols, "day", "n", "")), Chart::Line, "Auto still chooses from the picked types");
    }
    #[test] fn a_pick_with_count_for_y_charts_x_alone() {
        let cols = [c("city", "VARCHAR"), c("n", "BIGINT")];
        assert_eq!(pick(&cols, "n", "", "city"), vec![c("n", "BIGINT")], "no y: colour has no position, so it goes");
        assert_eq!(resolve(Chart::Auto, &pick(&cols, "n", "", "")), Chart::Histogram);
    }
    #[test] fn a_pick_that_no_longer_fits_falls_back_to_the_table_order() {
        let cols = [c("a", "VARCHAR"), c("n", "BIGINT")];
        assert_eq!(pick(&cols, "gone", "n", ""), cols.to_vec(), "x is not a column (the query changed)");
        assert_eq!(pick(&cols, "a", "a", ""), vec![c("a", "VARCHAR")], "y must be a number");
        assert_eq!(pick(&cols, "n", "n", "a"), vec![c("n", "BIGINT"), c("n", "BIGINT"), c("a", "VARCHAR")], "the same column may be x and y");
    }
    #[test] fn a_picked_document_column_is_not_the_blocks_default() {
        let blocks = [c("kind", "VARCHAR"), c("element_type", "VARCHAR"), c("content", "VARCHAR"), c("level", "INTEGER")];
        let sql = viz_sql("t", &pick(&blocks, "level", "", ""), Chart::Auto).unwrap();
        assert!(sql.contains("\"level\"") && !sql.contains("element_type"), "{sql}");
    }
    #[test] fn stats_is_a_variant_not_a_chart() {
        assert_eq!(Chart::named("stats"), Chart::Stats);
        assert_eq!(resolve(Chart::Stats, &[c("a", "DOUBLE")]), Chart::Stats);
        assert!(viz_sql("t", &[c("a", "DOUBLE")], Chart::Stats).is_err());
    }

    // Viz V1 (2026-11-12): dates on x grouped by day, week, month or year; Auto picks from the span.
    #[test] fn x_by_is_named() {
        assert_eq!(By::named("month"), By::Month);
        assert_eq!(By::named(""), By::Auto, "nothing picked: Auto");
        assert_eq!(By::named("value"), By::Value);
    }
    #[test] fn a_date_line_groups_by_the_unit() {
        let cols = [c("day", "DATE"), c("fare", "DOUBLE")];
        let sql = viz_sql_by("t", &cols, Chart::Line, By::Month).unwrap();
        assert!(sql.contains("date_trunc(") && sql.contains("'month'") && sql.contains("sum(y)"), "{sql}");
        let auto = viz_sql_by("t", &cols, Chart::Auto, By::Auto).unwrap();
        assert!(auto.contains("172800") && auto.contains("'week'"), "Auto picks from the span: {auto}");
        assert_eq!(viz_sql_by("t", &cols, Chart::Line, By::Value).unwrap(), viz_sql("t", &cols, Chart::Line).unwrap(), "value: as before");
    }
    #[test] fn only_a_date_or_timestamp_line_is_grouped() {
        for cols in [[c("n", "BIGINT"), c("y", "DOUBLE")], [c("t", "TIME"), c("y", "DOUBLE")]] {
            assert_eq!(viz_sql_by("t", &cols, Chart::Line, By::Month).unwrap(), viz_sql("t", &cols, Chart::Line).unwrap(), "{cols:?}");
        }
        let cols = [c("day", "TIMESTAMP"), c("city", "VARCHAR")];
        assert_eq!(viz_sql_by("t", &cols, Chart::Bar, By::Month).unwrap(), viz_sql("t", &cols, Chart::Bar).unwrap(), "a bar chart is not grouped");
        assert!(groups_by(&[c("day", "TIMESTAMP WITH TIME ZONE")], Chart::Line));
    }
    #[test] fn a_grouped_line_needs_no_y() {
        let sql = viz_sql_by("t", &[c("day", "DATE")], Chart::Line, By::Week).unwrap();
        assert!(sql.contains("1::DOUBLE AS y"), "no y: a count per week: {sql}");
        assert_eq!(names_by(&[c("day", "DATE")], Chart::Line, By::Week).1, "count");
        assert_eq!(names_by(&[c("day", "DATE"), c("fare", "DOUBLE")], Chart::Line, By::Week).1, "sum of fare");
    }
}
