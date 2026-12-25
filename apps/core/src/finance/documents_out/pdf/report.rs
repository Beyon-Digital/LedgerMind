//! A finance report as a PDF (spec suite-docs-email-reports 10.2): what it is,
//! the period it covers and how its figures are counted, then the table with
//! exactly the cells the screen shows.

use super::*;
use crate::finance::reporting::export::{Heading, ReportTable, Row, RowKind};

/// A table wider than this many columns gets the page on its side.
const PORTRAIT_COLUMNS: usize = 5;
/// The least room a column of words is squeezed to before the type is made
/// smaller instead.
const MIN_WORDS: i64 = 54 * PT;
const GAP: i64 = 8 * PT;
const PAD: i64 = 6 * PT;

fn look(kind: RowKind, points: i64) -> Style {
    match kind {
        RowKind::Section | RowKind::Total => style(Semibold, points, INK),
        RowKind::Line => style(Regular, points, INK),
        RowKind::Note => style(Regular, points, MUTED),
    }
}

/// The type size and each column's width. Amounts always keep the room they
/// need, so a figure is never broken over two lines; columns of words share the
/// rest, and give way first.
fn widths(table: &ReportTable, room: i64) -> (i64, Vec<i64>) {
    let room = room - GAP * (table.columns.len() as i64 - 1);
    let mut chosen = (0, Vec::new());
    for points in [9, 8, 7, 6, 5] {
        let natural: Vec<i64> = table
            .columns
            .iter()
            .enumerate()
            .map(|(i, column)| {
                let cells = table.rows.iter().filter(|r| r.kind != RowKind::Note);
                let widest = cells.map(|r| look(r.kind, points).width(&r.cells[i])).max();
                LABEL.width(&column.label).max(widest.unwrap_or(0))
            })
            .collect();
        let of = |right: bool| {
            let columns = table.columns.iter().zip(&natural);
            columns
                .filter(move |(c, _)| c.right == right)
                .map(|(_, w)| *w)
        };
        let words = room - of(true).sum::<i64>();
        let (wanted, least) = (of(false).sum::<i64>(), of(false).map(|w| w.min(MIN_WORDS)));
        let least = least.sum::<i64>();
        let spare = words - least;
        // Every column of words gets its least, then a share of what is left.
        let share = |w: i64| {
            let floor = w.min(MIN_WORDS);
            match wanted - least {
                0 => floor,
                more => floor + (w - floor) * spare.clamp(0, more) / more,
            }
        };
        let fitted = table.columns.iter().zip(&natural);
        let mut fitted: Vec<i64> = fitted
            .map(|(c, w)| if c.right { *w } else { share(*w) })
            .collect();
        // Room nobody needs goes to the longest column of words.
        let longest = (0..fitted.len())
            .filter(|i| !table.columns[*i].right)
            .max_by_key(|i| natural[*i]);
        if let Some(i) = longest {
            fitted[i] += (words - wanted).max(0);
        }
        chosen = (points, fitted);
        if spare >= 0 {
            break;
        }
    }
    chosen
}

fn heading(s: &mut Sheet, heading: &Heading) {
    let width = s.right - MARGIN;
    s.y = s.block(MARGIN, s.y, HEAD, &HEAD.wrap(&heading.workspace, width));
    s.y -= 4 * PT;
    s.y = s.block(MARGIN, s.y, TITLE, &TITLE.wrap(&heading.title, width));
    s.y -= 2 * PT;
    if let Some(subject) = &heading.subject {
        s.y = s.block(MARGIN, s.y, STRONG, &STRONG.wrap(subject, width));
    }
    for line in [&heading.when, &heading.basis, &heading.generated] {
        s.y = s.block(MARGIN, s.y, QUIET, &QUIET.wrap(line, width));
    }
    s.y -= 10 * PT;
}

/// The one sentence of a note, across the whole table.
fn note_row(s: &mut Sheet, row: &Row) {
    let text = row.cells.iter().find(|c| !c.is_empty());
    for line in QUIET.wrap(text.map_or("", String::as_str), s.right - MARGIN - 2 * PAD) {
        if !s.fits(QUIET.leading()) {
            s.page_break();
        }
        s.text(MARGIN + PAD, s.y, QUIET, &line);
        s.y -= QUIET.leading();
    }
    s.y -= 4 * PT;
}

/// The PDF of a report. The same table and heading always give the same bytes.
pub fn report(about: &Heading, table: &ReportTable) -> Result<Vec<u8>, CommandError> {
    check_glyphs(about)?;
    check_glyphs(table)?;
    let mut s = if table.columns.len() > PORTRAIT_COLUMNS {
        Sheet::landscape()
    } else {
        Sheet::new(None)
    };
    heading(&mut s, about);
    let (points, widths) = widths(table, s.right - MARGIN - 2 * PAD);
    let mut x = MARGIN + PAD;
    let columns: Vec<Column<'_>> = table
        .columns
        .iter()
        .zip(widths)
        .map(|(c, width)| {
            let column = Column {
                label: &c.label,
                x,
                width,
                right: c.right,
            };
            x += width + GAP;
            column
        })
        .collect();
    table_head(&mut s, &columns);
    for row in &table.rows {
        if row.kind == RowKind::Note {
            note_row(&mut s, row);
            continue;
        }
        let look = look(row.kind, points);
        let cells: Vec<Vec<(Style, String)>> =
            row.cells.iter().map(|c| vec![(look, c.clone())]).collect();
        table_row(&mut s, &columns, &cells);
    }
    let title = format!("{} {}", about.title, about.when);
    s.finish(&title, &format!("{}, {}", about.workspace, about.title))
}

#[cfg(test)]
mod tests;
