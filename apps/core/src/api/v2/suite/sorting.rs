//! Ordering a paged list by a column a person picked.
//!
//! The rules are the web list's own (`features/common/list/columns.ts`): rows
//! with nothing to order by come last either way, money is ordered by currency
//! and then by amount, and numbers inside text count as numbers (`INV-9` before
//! `INV-10`). Every order ends with the row's id, so it is total and a cursor
//! never skips or repeats a row.
//!
//! A column is named by a caller and looked up in an allow-list; no caller text
//! ever reaches the SQL. A cursor carries the column and direction it was made
//! for, so it cannot be used with another order.

use sea_orm::Value as DbValue;
use serde_json::Value;

use super::reads::{decode_cursor, encode_cursor};
use crate::api::v2::wire::{self, ApiErr};

/// A column a list may be ordered by. The expressions are over `d`, the list's
/// own query.
#[derive(Debug)]
pub struct Column {
    pub name: &'static str,
    /// Ordered before `key`, in the same direction: a currency, or nothing.
    pub group: &'static str,
    /// What the column orders by. Null means "nothing to order by".
    pub key: &'static str,
    /// The SQL type of `key`.
    pub cast: &'static str,
}

/// No group.
pub const PLAIN: &str = "''::text";

/// How many parameters [`Sort::cursor`] binds.
pub const CURSOR_PARAMS: usize = 4;

/// A chosen column and direction.
#[derive(Debug, Clone, Copy)]
pub struct Sort {
    pub column: &'static Column,
    pub descending: bool,
}

/// `sort` and `direction` as a caller gives them. No `sort` means the list's own
/// order; `direction` is `asc` unless it says `desc`.
pub fn chosen(
    columns: &'static [Column],
    sort: Option<String>,
    direction: Option<String>,
) -> Result<Option<Sort>, ApiErr> {
    let descending = match direction.as_deref() {
        None | Some("asc") => false,
        Some("desc") => true,
        Some(_) => return Err(ApiErr::invalid_field("direction", "unknown_value")),
    };
    let Some(name) = sort else {
        return match direction {
            None => Ok(None),
            Some(_) => Err(ApiErr::invalid_field("sort", "required")),
        };
    };
    let column = columns
        .iter()
        .find(|c| c.name == name)
        .ok_or_else(|| ApiErr::invalid_field("sort", "unknown_value"))?;
    Ok(Some(Sort { column, descending }))
}

impl Sort {
    fn direction(&self) -> &'static str {
        if self.descending {
            "desc"
        } else {
            "asc"
        }
    }

    /// One page of `inner` in this order. `filter` is a condition over `d`,
    /// `id` its uuid column, `first` the number of the first cursor parameter;
    /// the limit is the one after the cursor's. The rows gain `sort_group`,
    /// `sort_key` and `sort_position`, which [`Sort::finish`] takes off again.
    pub fn page(&self, inner: &str, filter: &str, id: &str, first: usize) -> String {
        let Column {
            group, key, cast, ..
        } = self.column;
        let direction = self.direction();
        let past = if self.descending { "<" } else { ">" };
        let (p_group, p_key, p_id, p_limit) = (first + 1, first + 2, first + 3, first + 4);
        format!(
            "SELECT d.*, ({group})::text AS sort_group, ({key})::text AS sort_key, \
                    row_number() OVER (ORDER BY ({key}) IS NULL, {group} {direction}, \
                                       ({key}) {direction}, d.{id}::uuid {direction}) \
                        AS sort_position \
             FROM ({inner}) d \
             WHERE ({filter}) AND (${first}::text IS NULL OR CASE \
                 WHEN ${first}::text = '1' THEN ({key}) IS NULL \
                      AND ({group}, d.{id}::uuid) {past} (${p_group}::text, ${p_id}::uuid) \
                 ELSE ({key}) IS NULL OR ({group}, ({key}), d.{id}::uuid) \
                      {past} (${p_group}::text, ${p_key}::{cast}, ${p_id}::uuid) END) \
             ORDER BY sort_position LIMIT ${p_limit}"
        )
    }

    /// The cursor's parameters: whether the last row had nothing to order by,
    /// its group, its key and its id. All null on the first page.
    pub fn cursor(&self, raw: Option<String>) -> Result<Vec<DbValue>, ApiErr> {
        let text = |v: &str| DbValue::String(Some(Box::new(v.to_string())));
        let none = || DbValue::String(None);
        let Some(parts) = decode_cursor(raw, 2 + CURSOR_PARAMS)? else {
            return Ok((0..CURSOR_PARAMS).map(|_| none()).collect());
        };
        if parts[0] != self.column.name || parts[1] != self.direction() {
            return Err(ApiErr::invalid_field("cursor", "made_for_another_order"));
        }
        let blank = parts[2] == "1";
        Ok(vec![
            text(if blank { "1" } else { "0" }),
            text(&parts[3]),
            if blank { none() } else { text(&parts[4]) },
            text(&parts[5]),
        ])
    }

    /// Trim the lookahead row, make the next cursor and take the sort columns
    /// off the rows.
    pub fn finish(&self, mut items: Vec<Value>, limit: i64, id: &str) -> Value {
        let more = items.len() as i64 > limit;
        items.truncate(limit.max(0) as usize);
        let text = |item: &Value, key: &str| item[key].as_str().unwrap_or_default().to_string();
        let next = items.last().filter(|_| more).map(|last| {
            encode_cursor(&[
                self.column.name.to_string(),
                self.direction().to_string(),
                if last["sort_key"].is_null() { "1" } else { "0" }.to_string(),
                text(last, "sort_group"),
                text(last, "sort_key"),
                text(last, id),
            ])
        });
        for item in &mut items {
            if let Some(fields) = item.as_object_mut() {
                for extra in ["sort_group", "sort_key", "sort_position"] {
                    fields.remove(extra);
                }
            }
        }
        wire::paged(items, next)
    }
}

/// Text as a person orders it: letter case ignored, digits by value. Blank text
/// is nothing. Only the start of a long text counts, so that a cursor holding it
/// stays within `wire::MAX_CURSOR_LEN`; the row's id settles the rest.
macro_rules! natural {
    ($text:literal) => {
        concat!(
            "left((SELECT string_agg(CASE WHEN part[1] ~ '^[0-9]' THEN lpad(part[1], 20, '0') ",
            "ELSE lower(part[1]) END, '' ORDER BY place) ",
            "FROM regexp_matches(NULLIF(btrim(",
            $text,
            "), ''), '[0-9]+|[^0-9]+', 'g') WITH ORDINALITY AS split(part, place)), 200)"
        )
    };
}

/// What a document comes to: a draft's header totals are still zero.
macro_rules! document_total {
    () => {
        "(CASE WHEN d.status = 'DRAFT' THEN d.lines_gross_total ELSE d.gross_total END)::numeric"
    };
}

/// `commercial/list_with_status`: invoices, bills, quotes and notes.
pub static DOCUMENTS: &[Column] = &[
    Column {
        name: "contact",
        group: PLAIN,
        key: natural!("d.party_name"),
        cast: "text",
    },
    Column {
        name: "number",
        group: PLAIN,
        key: natural!("COALESCE(d.document_number, d.temporary_ref)"),
        cast: "text",
    },
    Column {
        name: "issued",
        group: PLAIN,
        key: "d.issue_date::date",
        cast: "date",
    },
    Column {
        name: "due",
        group: PLAIN,
        key: "d.due_date::date",
        cast: "date",
    },
    Column {
        name: "created",
        group: PLAIN,
        key: "d.created_at",
        cast: "timestamptz",
    },
    Column {
        name: "status",
        group: PLAIN,
        key: "array_position(ARRAY['DRAFT','AWAITING_APPROVAL','AWAITING_PAYMENT','OVERDUE',\
              'PAID','ISSUED','VOID'], d.display_status::text)",
        cast: "int",
    },
    Column {
        name: "total",
        group: "d.currency::text",
        key: document_total!(),
        cast: "numeric",
    },
    Column {
        // Still owed where something is, else what the document came to.
        name: "amount",
        group: "d.currency::text",
        key: concat!(
            "(CASE WHEN d.display_status IN ('AWAITING_PAYMENT','OVERDUE') ",
            "AND d.outstanding_amount IS NOT NULL THEN d.outstanding_amount::numeric ELSE ",
            document_total!(),
            " END)"
        ),
        cast: "numeric",
    },
];

/// `expenses/list_claims`.
pub static CLAIMS: &[Column] = &[
    Column {
        name: "claimant",
        group: PLAIN,
        key: natural!("d.employee_name"),
        cast: "text",
    },
    Column {
        name: "reference",
        group: PLAIN,
        key: natural!("d.claim_reference"),
        cast: "text",
    },
    Column {
        name: "date",
        group: PLAIN,
        key: "d.report_date::date",
        cast: "date",
    },
    Column {
        name: "status",
        group: PLAIN,
        key: "array_position(ARRAY['DRAFT','SUBMITTED','APPROVED','REJECTED','POSTED',\
              'VOIDED','CANCELLED','DUPLICATE'], d.lifecycle::text)",
        cast: "int",
    },
    Column {
        name: "amount",
        group: "d.currency::text",
        key: "d.personal_total::numeric",
        cast: "numeric",
    },
    Column {
        name: "created",
        group: PLAIN,
        key: "d.created_at",
        cast: "timestamptz",
    },
];

/// `banking/review_queue`: statement lines awaiting review.
pub static BANK_LINES: &[Column] = &[
    Column {
        name: "line",
        group: PLAIN,
        key: natural!("COALESCE(d.payee, d.description, d.reference)"),
        cast: "text",
    },
    Column {
        name: "date",
        group: PLAIN,
        key: "d.booking_date",
        cast: "date",
    },
    Column {
        name: "account",
        group: PLAIN,
        key: natural!("d.bank_account_name"),
        cast: "text",
    },
    Column {
        name: "amount",
        group: "d.currency::text",
        key: "d.amount",
        cast: "numeric",
    },
];

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn by(name: &str, direction: Option<&str>) -> Result<Option<Sort>, ApiErr> {
        chosen(
            DOCUMENTS,
            Some(name.to_string()),
            direction.map(str::to_string),
        )
    }

    #[test]
    fn only_listed_columns_and_directions_are_taken() {
        assert!(chosen(DOCUMENTS, None, None).unwrap().is_none());
        assert!(chosen(DOCUMENTS, None, Some("desc".into())).is_err());
        assert!(by("d.header_id; DROP TABLE x", None).is_err());
        assert!(by("due", Some("down")).is_err());
        let sort = by("due", Some("desc")).unwrap().unwrap();
        assert!(sort.descending && sort.column.name == "due");
        assert!(!by("due", None).unwrap().unwrap().descending);
        for columns in [DOCUMENTS, CLAIMS, BANK_LINES] {
            let mut names: Vec<_> = columns.iter().map(|c| c.name).collect();
            names.sort_unstable();
            names.dedup();
            assert_eq!(names.len(), columns.len());
        }
    }

    #[test]
    fn a_page_carries_its_cursor_and_hides_the_sort_columns() {
        let sort = by("total", Some("desc")).unwrap().unwrap();
        let row = |id: &str, key: Value| json!({"header_id": id, "sort_group": "INR", "sort_key": key, "sort_position": 1});
        let page = sort.finish(
            vec![row("a", json!("5.0000")), row("b", json!("4.0000"))],
            1,
            "header_id",
        );
        assert_eq!(page["items"], json!([{"header_id": "a"}]));
        let cursor = page["next_cursor"].as_str().unwrap().to_string();
        let values = sort.cursor(Some(cursor.clone())).unwrap();
        let text = |s: &str| DbValue::String(Some(Box::new(s.to_string())));
        assert_eq!(
            values,
            vec![text("0"), text("INR"), text("5.0000"), text("a")]
        );
        // Another order cannot continue from it.
        for (name, direction) in [("total", "asc"), ("due", "desc")] {
            let other = by(name, Some(direction)).unwrap().unwrap();
            assert!(other.cursor(Some(cursor.clone())).is_err());
        }
        // A row with nothing to order by leaves no key to cast.
        let blank = sort.finish(
            vec![row("a", Value::Null), row("b", Value::Null)],
            1,
            "header_id",
        );
        let cursor = blank["next_cursor"].as_str().unwrap().to_string();
        let values = sort.cursor(Some(cursor)).unwrap();
        assert_eq!(
            values,
            vec![text("1"), text("INR"), DbValue::String(None), text("a")]
        );
        let last = sort.finish(vec![row("a", json!("1"))], 1, "header_id");
        assert!(last["next_cursor"].is_null());
        assert_eq!(sort.cursor(None).unwrap().len(), CURSOR_PARAMS);
    }
}
