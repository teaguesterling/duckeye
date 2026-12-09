//! Ask an AI (feature sprint, Teague, 2026-11-12): a prompt that explains the open table to
//! any agent, so the person's own AI writes the query and the person pastes it into Query.
//! The app sends nothing: the prompt is copied or shared by the person.

/// The rows a prompt shows, and how long a value may be before it is cut.
pub const SAMPLE_ROWS: usize = 5;
pub const SAMPLE_WIDTH: usize = 60;

/// A GFM table of the first `limit` rows of `table`, each value cut to `width` characters
/// (the last one an ellipsis), so one long cell cannot swamp the prompt.
pub fn sample_sql(table: &str, columns: &[String], limit: usize, width: usize) -> String {
    let cut = columns.iter().map(|c| {
        let v = format!("{}::VARCHAR", crate::data::ident(c));
        format!("CASE WHEN length({v}) > {width} THEN left({v}, {}) || '…' ELSE {v} END AS {}", width.saturating_sub(1), crate::data::ident(c))
    }).collect::<Vec<_>>().join(", ");
    crate::data::markdown_sql(&format!("(SELECT {cut} FROM {table} LIMIT {limit})"), columns, limit)
}

/// One line per column, from Data › Summary's profile (Teague, 2026-11-13): its distinct and null
/// counts, then its range (numbers, dates), its most frequent values (low-cardinality text), or
/// its text lengths. Names are double-quoted, as the rules ask of the answer.
pub fn profile_lines(profiles: &[crate::vis::Profile]) -> String {
    use crate::vis::{Chart, ChartKind};
    profiles.iter().map(|p| {
        let head = format!("- \"{}\" {}: {} distinct, {} null", p.name.replace('"', "\"\""), p.ty, p.distinct, p.total.saturating_sub(p.nonnull));
        let tail = match (&p.chart_kind, &p.chart, &p.min, &p.max) {
            (ChartKind::Top, Chart::Top(top), _, _) if !top.is_empty() =>
                format!(", most often {}", top.iter().take(3).map(|(v, n)| format!("{v} ({n})")).collect::<Vec<_>>().join(", ")),
            (ChartKind::Lengths, _, Some(lo), Some(hi)) => format!(", text of {lo} to {hi} characters"),
            (_, _, Some(lo), Some(hi)) => format!(", {lo} to {hi}"),
            _ => String::new(),
        };
        head + &tail
    }).collect::<Vec<_>>().join("\n")
}

/// The prompt: the goal, the table's caption, its column profile and sample, a guide to
/// duck_blocks when the table is a document, and the rules for an answer the app can run.
/// `shown` is how many sample rows follow the caption.
pub fn ai_prompt(caption: &str, sample: &str, document: bool, goal: &str, profile: &str, shown: usize) -> String {
    let goal = if goal.trim().is_empty() { "(Write what you want here.)" } else { goal.trim() };
    let profile = if profile.trim().is_empty() { String::new() } else { format!("Each column:\n\n{}\n\n", profile.trim()) };
    let mut p = format!(
        "I am using duckeye, an Android app that runs DuckDB 2.0 on my phone. \
         Please write one SQL query for this table.\n\n\
         ## What I want\n\n{goal}\n\n\
         ## The table\n\n{}\n\n{profile}The first {shown} rows are below (long values are cut):\n\n{sample}\n\n", caption.trim());
    if document {
        p += "## This table is a document\n\n\
              Each row is one block of the document (duck_blocks), in order:\n\n\
              - `element_order`: the block's place in the document\n\
              - `kind` and `element_type`: what the block is, such as a heading, a paragraph, a list or a table\n\
              - `level`: how deep the block is nested (not a heading's level; that is `attributes['heading_level']`)\n\
              - `content`: the block's text\n\
              - `attributes` and `encoding`: extra details about the block\n\n\
              To get a document back, return rows with these same columns. Any other columns give a table.\n\n";
    }
    p += "## Rules for your answer\n\n\
          - Write one DuckDB SELECT statement (a WITH clause is fine) that reads from the table `data`.\n\
          - Do not use INSTALL, LOAD, ATTACH, COPY, CREATE, SET or PRAGMA: the app runs one read-only query.\n\
          - Use only functions that DuckDB 2.0 has. Put double quotes around every column name.\n\
          - If the goal is open-ended (such as \"tell me about this data\"), return a summary: one row per group of the most useful text column, with counts and ranges.\n\
          - The result opens as a table, and duckeye can chart it (x, y, colour). Name every computed column.\n\
          - Reply with the query in one ```sql code block, then at most two sentences about what it does.\n\n\
          I will paste the query into duckeye's Query tab.\n";
    p
}

#[cfg(test)]
mod tests {
    use super::*;

    const CAPTION: &str = "**a.csv**: 120 rows, 2 columns.\n\nColumns: `n` BIGINT, `city` VARCHAR\n\n";
    const SAMPLE: &str = "| n | city |\n| --- | --- |\n| 1 | Oakland |";

    #[test]
    fn the_prompt_carries_the_goal_the_table_and_the_rules() {
        let p = ai_prompt(CAPTION, SAMPLE, false, "count rows by city", "", 5);
        assert!(p.contains("count rows by city"), "{p}");
        assert!(p.contains(CAPTION.trim()) && p.contains(SAMPLE), "the caption and the sample, as they are: {p}");
        assert!(p.contains("DuckDB"), "{p}");
        assert!(p.contains("`data`"), "the table the answer reads is named: {p}");
        for banned in ["INSTALL", "LOAD", "ATTACH"] { assert!(p.contains(banned), "the rules forbid {banned}: {p}"); }
        assert!(p.contains("```sql"), "the answer comes back as one sql block: {p}");
        assert!(p.find("count rows by city").unwrap() < p.find(SAMPLE).unwrap(), "the goal leads: {p}");
    }

    #[test]
    fn an_empty_goal_leaves_a_place_to_write_one() {
        let p = ai_prompt(CAPTION, SAMPLE, false, "  ", "", 5);
        assert!(p.contains("(Write what you want here.)"), "{p}");
    }

    #[test]
    fn a_document_gets_the_duck_blocks_guide_and_a_table_does_not() {
        let doc = ai_prompt(CAPTION, SAMPLE, true, "x", "", 5);
        for col in ["element_order", "element_type", "content", "level"] { assert!(doc.contains(&format!("`{col}`")), "{col}: {doc}"); }
        assert!(doc.contains("same columns"), "how to get a document back: {doc}");
        assert!(!ai_prompt(CAPTION, SAMPLE, false, "x", "", 5).contains("element_order"));
    }

    // Teague, 2026-11-13 (tested with the Play session; relayed): the prompt's fixes for v0.1.
    #[test]
    fn level_is_nesting_depth_not_a_headings_level() {
        let doc = ai_prompt(CAPTION, SAMPLE, true, "x", "", 5);
        assert!(doc.contains("attributes['heading_level']") && !doc.contains("a heading's level, or"), "{doc}");
    }
    #[test]
    fn the_prompt_has_a_profile_rules_for_vague_goals_display_and_quoting() {
        let p = ai_prompt(CAPTION, SAMPLE, false, "tell me about this data", "- `n` BIGINT: 120 distinct, 0 null, 1–120", 5);
        assert!(p.contains("- `n` BIGINT: 120 distinct, 0 null, 1–120"), "the profile: {p}");
        assert!(p.contains("open-ended") && p.contains("one row per group"), "the vague-goal rule: {p}");
        assert!(p.contains("opens as a table") && p.contains("Name every computed column"), "how the result shows: {p}");
        assert!(p.contains("double quotes around every column name") && !p.contains("spaces or symbols"), "quote every name: {p}");
        assert!(p.contains("The first 5 rows are below") && !p.contains("5 of 120"), "the caption reads as the whole table: {p}");
    }
    #[test]
    fn a_profile_line_per_column() {
        use crate::vis::{Chart, ChartKind, Profile};
        let p = |name: &str, ty: &str, kind: ChartKind, nonnull: u64, distinct: u64, min: Option<&str>, max: Option<&str>, chart: Chart| Profile {
            name: name.into(), ty: ty.into(), chart_kind: kind, total: 120, nonnull, distinct, min: min.map(str::to_string), max: max.map(str::to_string),
            mean: None, chart, lo: None, hi: None };
        let lines = profile_lines(&[
            p("count", "BIGINT", ChartKind::Histogram, 118, 40, Some("1"), Some("12"), Chart::Bins(vec![])),
            p("pond", "VARCHAR", ChartKind::Top, 120, 4, None, None, Chart::Top(vec![("Heron Lake".into(), 50), ("Willow Pond".into(), 40), ("Mill".into(), 20), ("Reed".into(), 10)])),
            p("note", "VARCHAR", ChartKind::Lengths, 120, 119, Some("3"), Some("80"), Chart::Bins(vec![])),
        ]);
        assert_eq!(lines, "- \"count\" BIGINT: 40 distinct, 2 null, 1 to 12\n\
                           - \"pond\" VARCHAR: 4 distinct, 0 null, most often Heron Lake (50), Willow Pond (40), Mill (20)\n\
                           - \"note\" VARCHAR: 119 distinct, 0 null, text of 3 to 80 characters");
    }

    #[test]
    fn the_sample_reads_from_the_table_with_the_limit() {
        let s = sample_sql("duckeye_data", &["n".into(), "city".into()], 5, 60);
        assert!(s.contains("FROM duckeye_data LIMIT 5"), "{s}");
        assert!(s.contains("60"), "{s}");
    }
}
