//! A payroll register prepared elsewhere, as a table. Pure: the same cells and
//! the same confirmed columns always give the same rows and the same problems.
//!
//! [`look`] suggests which column is which; a person confirms or corrects that
//! (requirement 12.2); [`read`] uses only what the person confirmed; [`checks`]
//! says in words what does not add up (requirement 12.3). An amount that cannot
//! be read for certain is a problem with its row, never a guess.

use std::collections::{BTreeMap, HashMap, HashSet};

use chrono::NaiveDate;
use rust_decimal::Decimal;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use uuid::Uuid;

use super::Pay;
use crate::finance::client_import::fold;
use crate::finance::client_import::table::{amount, Grid};
use crate::render::format_money;

/// Rows looked at for the heading row: registers start with a title block.
const TITLE_ROWS: usize = 20;
/// Most columns one amount is the sum of.
pub const MAX_SUMMED: usize = 40;
/// Problems of one kind said row by row; the rest are counted.
const MAX_SAID: usize = 50;

/// What a column can be. The names are what the client sends and shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Field {
    EmployeeCode,
    EmployeeName,
    /// Total earnings before anything is kept back.
    Gross,
    PfEmployee,
    EsiEmployee,
    ProfessionalTax,
    IncomeTax,
    OtherDeductions,
    /// The file's own total of the deductions, to check the others against.
    TotalDeductions,
    Net,
    PfEmployer,
    EsiEmployer,
}

impl Field {
    pub const ALL: [Field; 12] = [
        Field::EmployeeCode,
        Field::EmployeeName,
        Field::Gross,
        Field::PfEmployee,
        Field::EsiEmployee,
        Field::ProfessionalTax,
        Field::IncomeTax,
        Field::OtherDeductions,
        Field::TotalDeductions,
        Field::Net,
        Field::PfEmployer,
        Field::EsiEmployer,
    ];

    /// The columns a register cannot be read without.
    pub const REQUIRED: [Field; 3] = [Field::EmployeeCode, Field::Gross, Field::Net];

    pub fn as_str(self) -> &'static str {
        match self {
            Field::EmployeeCode => "employee_code",
            Field::EmployeeName => "employee_name",
            Field::Gross => "gross",
            Field::PfEmployee => "pf_employee",
            Field::EsiEmployee => "esi_employee",
            Field::ProfessionalTax => "professional_tax",
            Field::IncomeTax => "income_tax",
            Field::OtherDeductions => "other_deductions",
            Field::TotalDeductions => "total_deductions",
            Field::Net => "net",
            Field::PfEmployer => "pf_employer",
            Field::EsiEmployer => "esi_employer",
        }
    }

    pub fn parse(raw: &str) -> Option<Field> {
        Field::ALL.into_iter().find(|f| f.as_str() == raw)
    }

    fn is_text(self) -> bool {
        matches!(self, Field::EmployeeCode | Field::EmployeeName)
    }

    /// As a sentence names it.
    fn words(self) -> &'static str {
        match self {
            Field::EmployeeCode => "employee code",
            Field::EmployeeName => "employee name",
            Field::Gross => "total earnings",
            Field::PfEmployee => "employee PF",
            Field::EsiEmployee => "employee ESI",
            Field::ProfessionalTax => "professional tax",
            Field::IncomeTax => "income tax",
            Field::OtherDeductions => "other deductions",
            Field::TotalDeductions => "total deductions",
            Field::Net => "net pay",
            Field::PfEmployer => "employer PF",
            Field::EsiEmployer => "employer ESI",
        }
    }

    /// Headings seen for it, best first. Suggestions only.
    fn spellings(self) -> &'static [&'static str] {
        match self {
            Field::EmployeeCode => &[
                "employee code",
                "emp code",
                "employee id",
                "emp id",
                "employee no",
                "emp no",
                "employee number",
                "staff id",
                "code",
            ],
            Field::EmployeeName => &["employee name", "emp name", "name of employee", "name"],
            Field::Gross => &[
                "gross",
                "gross salary",
                "gross pay",
                "gross earnings",
                "total earnings",
                "gross earning",
                "earnings total",
                "gross wages",
            ],
            Field::PfEmployee => &[
                "employee pf",
                "pf employee",
                "pf",
                "epf",
                "employee epf",
                "pf deduction",
                "provident fund",
                "ee pf",
            ],
            Field::EsiEmployee => &[
                "employee esi",
                "esi employee",
                "esi",
                "esic",
                "employee esic",
                "esi deduction",
                "ee esi",
            ],
            Field::ProfessionalTax => &[
                "professional tax",
                "profession tax",
                "pt",
                "p tax",
                "prof tax",
                "ptax",
            ],
            Field::IncomeTax => &["income tax", "tds", "tds on salary", "it"],
            Field::OtherDeductions => &["other deductions", "other deduction", "other ded"],
            Field::TotalDeductions => &[
                "total deductions",
                "total deduction",
                "deductions",
                "gross deductions",
                "deductions total",
            ],
            Field::Net => &[
                "net pay",
                "net salary",
                "net payable",
                "net",
                "take home",
                "net amount",
                "net wages",
            ],
            Field::PfEmployer => &[
                "employer pf",
                "pf employer",
                "employer epf",
                "er pf",
                "employer pf total",
            ],
            Field::EsiEmployer => &["employer esi", "esi employer", "employer esic", "er esi"],
        }
    }
}

/// Which columns (counted from 0) each field is read from. An amount may be the
/// sum of several.
pub type Columns = BTreeMap<Field, Vec<usize>>;

/// What was found before a person confirms it.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Layout {
    /// The heading row as a spreadsheet numbers it; 0 when there is none.
    pub heading_row: usize,
    pub suggested: Columns,
}

/// A heading as it is compared: letters and digits, single spaces.
fn heading(cell: &str) -> String {
    let plain: String = cell
        .chars()
        .map(|c| if c.is_alphanumeric() { c } else { ' ' })
        .collect();
    fold(&plain)
}

/// Find the heading row and suggest the columns.
pub fn look(grid: &Grid) -> Layout {
    let known: HashSet<&str> = Field::ALL
        .iter()
        .flat_map(|f| f.spellings().iter().copied())
        .collect();
    let mut best: Option<(usize, usize)> = None;
    for (index, row) in grid.iter().take(TITLE_ROWS).enumerate() {
        let filled = row.iter().filter(|c| !c.trim().is_empty()).count();
        let points = row
            .iter()
            .filter(|c| known.contains(heading(c).as_str()))
            .count();
        if filled >= 2 && best.is_none_or(|(_, most)| points > most) {
            best = Some((index, points));
        }
    }
    let Some((at, _)) = best else {
        return Layout::default();
    };
    let headings: Vec<String> = grid[at].iter().map(|c| heading(c)).collect();
    let mut suggested = Columns::new();
    let mut taken = HashSet::new();
    for field in Field::ALL {
        let found = field
            .spellings()
            .iter()
            .find_map(|word| headings.iter().position(|h| h == word))
            .filter(|column| !taken.contains(column));
        if let Some(column) = found {
            taken.insert(column);
            suggested.insert(field, vec![column]);
        }
    }
    Layout {
        heading_row: at + 1,
        suggested,
    }
}

/// Why columns cannot be used, as a reason a client can put beside the field.
pub fn check_columns(grid: &Grid, heading_row: usize, columns: &Columns) -> Result<(), String> {
    let Some(headings) = heading_row.checked_sub(1).and_then(|at| grid.get(at)) else {
        return Err("heading_row_not_in_the_file".into());
    };
    let width = grid[heading_row - 1..]
        .iter()
        .map(Vec::len)
        .max()
        .unwrap_or(headings.len());
    let mut used = HashSet::new();
    for (field, from) in columns {
        let name = field.as_str();
        if from.is_empty() || from.len() > MAX_SUMMED || (field.is_text() && from.len() > 1) {
            return Err(format!("columns_wrong_count:{name}"));
        }
        for column in from {
            if *column >= width {
                return Err(format!("column_not_in_the_file:{name}"));
            }
            if !used.insert(*column) {
                return Err(format!("column_used_twice:{name}"));
            }
        }
    }
    match Field::REQUIRED.iter().find(|f| !columns.contains_key(*f)) {
        Some(missing) => Err(format!("column_required:{}", missing.as_str())),
        None => Ok(()),
    }
}

/// An employee code as it is compared: upper case, no spaces. `None` when it
/// could not be one.
pub fn employee_code(raw: &str) -> Option<String> {
    let code: String = raw
        .chars()
        .filter(|c| !c.is_whitespace())
        .collect::<String>()
        .to_uppercase();
    let starts = code.starts_with(|c: char| c.is_ascii_alphanumeric());
    let plain = code
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '.' | '/' | '-'));
    (starts && plain && code.len() <= 32).then_some(code)
}

/// One employee's row. Prints without the amounts (see [`Pay`]).
#[derive(Debug, Clone, PartialEq)]
pub struct Row {
    /// As a spreadsheet numbers it.
    pub number: usize,
    pub code: String,
    pub name: String,
    pub pay: Pay,
}

/// A problem, or something worth a look, in words.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Check {
    pub code: &'static str,
    /// Whether the register cannot be accepted with it.
    pub stops: bool,
    pub message: String,
    /// The rows it is about, as a spreadsheet numbers them.
    pub rows: Vec<usize>,
}

impl Check {
    fn new(code: &'static str, stops: bool, message: String, rows: Vec<usize>) -> Check {
        Check {
            code,
            stops,
            message,
            rows,
        }
    }

    pub fn json(&self) -> Value {
        json!({"code": self.code, "stops": self.stops, "message": self.message,
               "rows": self.rows})
    }
}

/// What the confirmed columns say.
#[derive(Debug, Clone, Default)]
pub struct Read {
    pub rows: Vec<Row>,
    /// The file's own totals row, if it has one.
    pub totals: Option<Row>,
    pub problems: Vec<Check>,
}

fn is_total(row: &[String]) -> bool {
    row.iter()
        .map(|c| fold(c))
        .find(|c| !c.is_empty())
        .is_some_and(|first| {
            matches!(
                first.trim_end_matches([':', '.']),
                "total" | "totals" | "grand total" | "sub total" | "subtotal"
            )
        })
}

struct Cells<'g> {
    row: &'g [String],
    number: usize,
}

impl Cells<'_> {
    fn text(&self, columns: &Columns, field: Field) -> String {
        columns
            .get(&field)
            .and_then(|from| self.row.get(*from.first()?))
            .map(|cell| cell.split_whitespace().collect::<Vec<_>>().join(" "))
            .unwrap_or_default()
    }

    /// The sum of the field's columns, `None` when they are all empty.
    fn sum(&self, columns: &Columns, field: Field, problems: &mut Vec<Check>) -> Option<Decimal> {
        let mut total = None;
        for column in columns.get(&field)? {
            let cell = self.row.get(*column).map(String::as_str).unwrap_or("");
            match amount(cell) {
                Ok(None) => {}
                Ok(Some(value)) if value < Decimal::ZERO => problems.push(Check::new(
                    "amount_negative",
                    true,
                    format!("Row {}: {} is below zero.", self.number, field.words()),
                    vec![self.number],
                )),
                Ok(Some(value)) if value.normalize().scale() > 2 => problems.push(Check::new(
                    "amount_too_fine",
                    true,
                    format!(
                        "Row {}: {} has more than two decimals.",
                        self.number,
                        field.words()
                    ),
                    vec![self.number],
                )),
                Ok(Some(value)) => *total.get_or_insert(Decimal::ZERO) += value,
                Err(_) => problems.push(Check::new(
                    "amount_unreadable",
                    true,
                    format!(
                        "Row {}: {} cannot be read as an amount.",
                        self.number,
                        field.words()
                    ),
                    vec![self.number],
                )),
            }
        }
        total
    }
}

/// Read the rows under the heading with the columns a person confirmed.
pub fn read(grid: &Grid, heading_row: usize, columns: &Columns) -> Read {
    let mut out = Read::default();
    for (index, row) in grid.iter().enumerate().skip(heading_row) {
        let cells = Cells {
            row,
            number: index + 1,
        };
        let total = is_total(row);
        let mut problems = Vec::new();
        let sums: HashMap<Field, Option<Decimal>> = Field::ALL
            .into_iter()
            .filter(|f| !f.is_text())
            .map(|f| (f, cells.sum(columns, f, &mut problems)))
            .collect();
        let raw_code = cells.text(columns, Field::EmployeeCode);
        let has_pay = sums.values().any(Option::is_some) || !problems.is_empty();
        if !has_pay {
            continue; // A blank line, or words above or under the table.
        }
        let of = |field: Field| sums[&field].unwrap_or(Decimal::ZERO);
        let read = Row {
            number: cells.number,
            code: String::new(),
            name: cells.text(columns, Field::EmployeeName),
            pay: Pay {
                gross: of(Field::Gross),
                pf_employee: of(Field::PfEmployee),
                esi_employee: of(Field::EsiEmployee),
                professional_tax: of(Field::ProfessionalTax),
                income_tax: of(Field::IncomeTax),
                other_deductions: of(Field::OtherDeductions),
                net: of(Field::Net),
                pf_employer: of(Field::PfEmployer),
                esi_employer: of(Field::EsiEmployer),
            },
        };
        if total {
            // Subtotals of parts of the file come before the last one.
            out.totals = problems.is_empty().then_some(read);
            continue;
        }
        let number = cells.number;
        let Some(code) = employee_code(&raw_code) else {
            let (id, words) = if raw_code.is_empty() {
                ("code_missing", "has pay but no employee code")
            } else {
                ("code_unusable", "has an employee code that cannot be used")
            };
            problems.push(Check::new(
                id,
                true,
                format!("Row {number} {words}."),
                vec![number],
            ));
            out.problems.append(&mut problems);
            continue;
        };
        if let Some(stated) = sums[&Field::TotalDeductions] {
            let added = read.pay.deductions();
            if stated != added {
                problems.push(Check::new(
                    "deductions_do_not_add_up",
                    true,
                    format!(
                        "Row {number}: the file says total deductions {}, but its deductions add \
                         up to {}. Confirm which columns are deductions.",
                        format_money(&stated),
                        format_money(&added)
                    ),
                    vec![number],
                ));
            }
        }
        let expected = read.pay.gross - read.pay.deductions();
        if problems.is_empty() && read.pay.net != expected {
            problems.push(Check::new(
                "net_does_not_add_up",
                true,
                format!(
                    "Row {number}: earnings {} less deductions {} is {}, but net pay is {}.",
                    format_money(&read.pay.gross),
                    format_money(&read.pay.deductions()),
                    format_money(&expected),
                    format_money(&read.pay.net)
                ),
                vec![number],
            ));
        }
        out.problems.append(&mut problems);
        out.rows.push(Row { code, ..read });
    }
    out
}

/// An employee as the checks need them.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Known {
    pub employee_id: Uuid,
    pub code: String,
    pub name: String,
    pub joined_on: Option<NaiveDate>,
    pub exit_on: Option<NaiveDate>,
}

/// What the checks look at besides the file.
#[derive(Debug, Clone, Copy)]
pub struct Situation {
    /// First day of the register's month.
    pub month: NaiveDate,
    pub today: NaiveDate,
    /// The month already has a regular run that is not discarded or reversed.
    pub month_taken: bool,
}

/// Everything about the register a person should know, what stops it first.
pub fn checks(read: &Read, known: &[Known], now: Situation) -> Vec<Check> {
    let mut out = read.problems.clone();
    let by_code: HashMap<&str, &Known> = known.iter().map(|k| (k.code.as_str(), k)).collect();
    let mut stop = |code, message, rows| out.push(Check::new(code, true, message, rows));

    if read.rows.is_empty() {
        stop(
            "no_rows",
            "No employee's pay was found under the heading row.".to_string(),
            vec![],
        );
    }
    if read.rows.len() > super::MAX_EMPLOYEES {
        stop(
            "too_many_rows",
            format!(
                "One register holds at most {} employees.",
                super::MAX_EMPLOYEES
            ),
            vec![],
        );
    }
    if now.month > now.today {
        stop(
            "month_not_started",
            format!("{} has not started.", super::month_words(now.month)),
            vec![],
        );
    }
    if now.month_taken {
        stop(
            "month_already_has_a_run",
            format!(
                "{} already has a payroll run. Discard or reverse it to bring in another.",
                super::month_words(now.month)
            ),
            vec![],
        );
    }
    let mut seen: BTreeMap<&str, Vec<usize>> = BTreeMap::new();
    for row in &read.rows {
        seen.entry(&row.code).or_default().push(row.number);
    }
    for (code, rows) in seen.iter().filter(|(_, rows)| rows.len() > 1) {
        stop(
            "employee_twice",
            format!("Employee {code} is in the file {} times.", rows.len()),
            rows.clone(),
        );
    }
    for row in read
        .rows
        .iter()
        .filter(|r| !by_code.contains_key(r.code.as_str()))
    {
        let who = match row.name.as_str() {
            "" => row.code.clone(),
            name => format!("{} ({name})", row.code),
        };
        stop(
            "employee_unknown",
            format!(
                "Row {}: {who} is not one of your employees yet.",
                row.number
            ),
            vec![row.number],
        );
    }
    if !read.rows.is_empty() && read.rows.iter().all(|r| r.pay == Pay::default()) {
        stop(
            "nobody_is_paid",
            "Every amount in the file is zero.".to_string(),
            vec![],
        );
    }
    if let Some(totals) = &read.totals {
        let sum = total(&read.rows);
        for ((name, said), added) in Pay::COLUMNS
            .iter()
            .zip(totals.pay.amounts())
            .zip(sum.amounts())
        {
            // A total the file leaves out is no total.
            if said != Decimal::ZERO && said != added {
                let words = Field::parse(name).map_or(*name, Field::words);
                stop(
                    "totals_differ",
                    format!(
                        "The file's total of {words} is {}, but its rows add up to {}.",
                        format_money(&said),
                        format_money(&added)
                    ),
                    vec![totals.number],
                );
            }
        }
    }

    let mut say = |code, message, rows| out.push(Check::new(code, false, message, rows));
    for row in &read.rows {
        let Some(employee) = by_code.get(row.code.as_str()) else {
            continue;
        };
        if !row.name.is_empty() && fold(&row.name) != fold(&employee.name) {
            say(
                "name_differs",
                format!(
                    "Row {}: {} is {} in the file and {} here.",
                    row.number, row.code, row.name, employee.name
                ),
                vec![row.number],
            );
        }
        if employee.exit_on.is_some_and(|left| left < now.month) {
            say(
                "employee_left",
                format!(
                    "Row {}: {} left before this month.",
                    row.number, employee.name
                ),
                vec![row.number],
            );
        }
    }
    let end = super::month_end(now.month);
    let absent: Vec<&Known> = known
        .iter()
        .filter(|k| {
            !seen.contains_key(k.code.as_str())
                && k.exit_on.is_none_or(|left| left >= now.month)
                && k.joined_on.is_none_or(|joined| joined <= end)
        })
        .collect();
    for employee in absent.iter().take(MAX_SAID) {
        say(
            "employee_missing",
            format!("{} ({}) is not in the file.", employee.name, employee.code),
            vec![],
        );
    }
    if absent.len() > MAX_SAID {
        say(
            "employee_missing",
            format!(
                "{} more employees are not in the file.",
                absent.len() - MAX_SAID
            ),
            vec![],
        );
    }
    let sum = total(&read.rows);
    for (who, kept, added) in [
        ("PF", sum.pf_employee, sum.pf_employer),
        ("ESI", sum.esi_employee, sum.esi_employer),
    ] {
        if kept > Decimal::ZERO && added == Decimal::ZERO {
            say(
                "employer_share_missing",
                format!(
                    "The file keeps back employee {who} but has no employer {who}. Add its \
                     column, or book the employer's share by hand."
                ),
                vec![],
            );
        }
    }
    out.sort_by_key(|c| (!c.stops, c.rows.first().copied().unwrap_or(0)));
    out
}

/// The sum of the rows.
pub fn total(rows: &[Row]) -> Pay {
    rows.iter()
        .fold(Pay::default(), |sum, row| sum.plus(&row.pay))
}

#[cfg(test)]
mod tests {
    use proptest::prelude::*;

    use super::*;
    use crate::finance::client_import::table;

    fn day(y: i32, m: u32, d: u32) -> NaiveDate {
        NaiveDate::from_ymd_opt(y, m, d).unwrap()
    }

    const NOW: fn() -> Situation = || Situation {
        month: day(2027, 3, 1),
        today: day(2027, 4, 2),
        month_taken: false,
    };

    fn known(code: &str, name: &str) -> Known {
        Known {
            employee_id: Uuid::from_u128(code.len() as u128),
            code: code.to_string(),
            name: name.to_string(),
            joined_on: None,
            exit_on: None,
        }
    }

    fn codes(found: &[Check]) -> Vec<&'static str> {
        found.iter().map(|c| c.code).collect()
    }

    const FILE: &str = "Acme Pvt Ltd,,,,,,,,\n\
        Salary register March 2027,,,,,,,,\n\
        Emp Code,Name,Gross,EPF,ESI,P. Tax,TDS,Total Deductions,Net Pay\n\
        e-1,Asha,\"50,000.00\",1800,0,200,2500,4500,45500\n\
        E-2,Ravi,20000,1800,150,200,,2150,17850\n\
        ,,,,,,,,\n\
        Total,,70000,3600,150,400,2500,6650,63350\n";

    #[test]
    fn a_register_with_a_title_and_totals_is_read() {
        let grid = table::grid(FILE.as_bytes()).unwrap();
        let layout = look(&grid);
        assert_eq!(layout.heading_row, 3);
        assert_eq!(layout.suggested.len(), 9);
        assert_eq!(layout.suggested[&Field::IncomeTax], vec![6]);
        check_columns(&grid, 3, &layout.suggested).unwrap();
        let read = read(&grid, 3, &layout.suggested);
        assert_eq!(read.problems, vec![]);
        assert_eq!(read.rows.len(), 2);
        assert_eq!(
            (read.rows[0].number, read.rows[0].code.as_str()),
            (4, "E-1")
        );
        assert_eq!(format_money(&total(&read.rows).net), "63350.0000");
        let staff = [known("E-1", "Asha"), known("E-2", "Ravi K")];
        let found = checks(&read, &staff, NOW());
        assert_eq!(
            codes(&found),
            [
                "employer_share_missing",
                "employer_share_missing",
                "name_differs"
            ]
        );
        assert!(found.iter().all(|c| !c.stops));
    }

    #[test]
    fn what_does_not_add_up_is_said_with_its_row() {
        let text = FILE
            .replace("45500", "45501")
            .replace("E-2,Ravi", "E-1,Ravi")
            .replace(",3600,", ",3601,");
        let grid = table::grid(text.as_bytes()).unwrap();
        let columns = look(&grid).suggested;
        let read = read(&grid, 3, &columns);
        assert_eq!(codes(&read.problems), ["net_does_not_add_up"]);
        assert_eq!(read.problems[0].rows, vec![4]);
        assert_eq!(
            read.problems[0].message,
            "Row 4: earnings 50000.0000 less deductions 4500.0000 is 45500.0000, but net pay is \
             45501.0000."
        );
        let now = Situation {
            month_taken: true,
            ..NOW()
        };
        let found = checks(&read, &[known("E-1", "Asha"), known("E-9", "Mo")], now);
        let stops: Vec<&str> = found.iter().filter(|c| c.stops).map(|c| c.code).collect();
        for expected in [
            "net_does_not_add_up",
            "employee_twice",
            "month_already_has_a_run",
            "totals_differ",
        ] {
            assert!(stops.contains(&expected), "{expected} in {stops:?}");
        }
        assert!(codes(&found).contains(&"employee_missing"));
    }

    #[test]
    fn unreadable_negative_and_too_fine_amounts_stop_the_register() {
        for (cell, code) in [
            ("about 5", "amount_unreadable"),
            ("-5", "amount_negative"),
            ("5.005", "amount_too_fine"),
        ] {
            let text = format!("code,gross,net\nA1,{cell},5\n");
            let grid = table::grid(text.as_bytes()).unwrap();
            let read = read(&grid, 1, &look(&grid).suggested);
            assert_eq!(codes(&read.problems), [code], "{cell}");
        }
    }

    #[test]
    fn columns_are_named_once_and_the_needed_ones_are_there() {
        let grid = table::grid(b"code,gross,net\nA1,5,5\n").unwrap();
        let wrong = |columns: &[(Field, Vec<usize>)], heading_row: usize| {
            check_columns(&grid, heading_row, &columns.iter().cloned().collect()).unwrap_err()
        };
        let code = (Field::EmployeeCode, vec![0]);
        let gross = (Field::Gross, vec![1]);
        assert_eq!(wrong(&[], 9), "heading_row_not_in_the_file");
        assert_eq!(wrong(&[], 0), "heading_row_not_in_the_file");
        assert_eq!(
            wrong(&[code.clone(), gross.clone()], 1),
            "column_required:net"
        );
        assert_eq!(
            wrong(&[code.clone(), gross.clone(), (Field::Net, vec![1])], 1),
            "column_used_twice:net"
        );
        assert_eq!(
            wrong(&[code, gross, (Field::Net, vec![3])], 1),
            "column_not_in_the_file:net"
        );
        assert_eq!(
            wrong(&[(Field::EmployeeCode, vec![0, 1])], 1),
            "columns_wrong_count:employee_code"
        );
    }

    #[test]
    fn a_leaver_is_not_missed_and_a_stranger_stops_the_register() {
        let grid = table::grid(b"code,gross,net\nA1,5,5\nB2,5,5\n").unwrap();
        let read = read(&grid, 1, &look(&grid).suggested);
        let mut gone = known("C3", "Lee");
        gone.exit_on = Some(day(2027, 2, 28));
        let mut left = known("A1", "Kim");
        left.exit_on = Some(day(2027, 2, 28));
        let mut later = known("D4", "Jo");
        later.joined_on = Some(day(2027, 4, 1));
        let found = checks(&read, &[left, gone, later], NOW());
        assert_eq!(codes(&found), ["employee_unknown", "employee_left"]);
        assert_eq!(found[0].rows, vec![3]);
    }

    fn cents() -> impl Strategy<Value = i64> {
        prop_oneof![1 => Just(0i64), 4 => 1i64..50_000_000]
    }

    /// Paise with the grouping, sign or spacing a spreadsheet might use.
    fn written(cents: i64, style: u8) -> String {
        let plain = Decimal::new(cents, 2).to_string();
        match style % 4 {
            0 => plain,
            1 => format!("₹ {plain}"),
            2 => format!(" {plain} "),
            _ if cents == 0 => "-".to_string(),
            _ => plain,
        }
    }

    proptest! {
        #![proptest_config(ProptestConfig { cases: 200, failure_persistence: None, ..ProptestConfig::default() })]

        /// Property 26: for any rows and any order and split of the columns,
        /// writing them as a file, naming the columns and reading them back
        /// gives the same amounts and no problem; changing one figure of one
        /// row stops the register with a problem on that row.
        /// Validates: Requirements 12.2, 12.3
        #[test]
        fn property_26_a_register_is_read_exactly_or_refused(
            people in proptest::collection::vec(
                (proptest::array::uniform5(cents()), 1i64..50_000_000, (cents(), cents()), any::<u8>()), 1..12),
            order in Just((0..13usize).collect::<Vec<_>>()).prop_shuffle(),
            split in any::<bool>(),
            wrong in (any::<proptest::sample::Index>(), 0..7usize, 1i64..1000),
        ) {
            // Gross is what is left plus what is kept back, so every row adds up.
            let pays: Vec<Pay> = people
                .iter()
                .map(|(kept, net, employer, _)| {
                    let money = |c: i64| Decimal::new(c, 2);
                    Pay::of([
                        money(kept.iter().sum::<i64>() + net),
                        money(kept[0]), money(kept[1]), money(kept[2]), money(kept[3]),
                        money(kept[4]), money(*net), money(employer.0), money(employer.1),
                    ])
                })
                .collect();
            // 13 logical columns: code, name, gross (in two parts), the other
            // eight amounts, and the file's own total of deductions.
            let make = |changed: Option<(usize, usize, i64)>| -> String {
                let mut file = String::from("Register\n");
                let place = |logical: Vec<String>| -> String {
                    order.iter().map(|at| logical[*at].clone()).collect::<Vec<_>>().join(",")
                };
                file.push_str(&place((0..13).map(|i| format!("h{i}")).collect()));
                file.push('\n');
                for (at, (pay, person)) in pays.iter().zip(&people).enumerate() {
                    let cents = |d: Decimal| -> i64 { (d * Decimal::from(100)).normalize().to_string().parse().unwrap() };
                    let mut amounts: Vec<i64> = pay.amounts().iter().map(|a| cents(*a)).collect();
                    let stated = cents(pay.deductions());
                    if let Some((row, which, by)) = changed {
                        if row == at { amounts[which] += by; }
                    }
                    let first = if split { amounts[0] / 3 } else { 0 };
                    let mut logical = vec![format!("e{at}"), format!("Person {at}"),
                        written(first, person.3), written(amounts[0] - first, person.3)];
                    logical.extend(amounts[1..].iter().map(|a| written(*a, person.3)));
                    logical.push(written(stated, person.3));
                    file.push_str(&place(logical));
                    file.push('\n');
                }
                file
            };
            let at = |logical: usize| order.iter().position(|l| *l == logical).unwrap();
            let columns: Columns = [
                (Field::EmployeeCode, vec![at(0)]),
                (Field::EmployeeName, vec![at(1)]),
                (Field::Gross, vec![at(2), at(3)]),
                (Field::PfEmployee, vec![at(4)]),
                (Field::EsiEmployee, vec![at(5)]),
                (Field::ProfessionalTax, vec![at(6)]),
                (Field::IncomeTax, vec![at(7)]),
                (Field::OtherDeductions, vec![at(8)]),
                (Field::Net, vec![at(9)]),
                (Field::PfEmployer, vec![at(10)]),
                (Field::EsiEmployer, vec![at(11)]),
                (Field::TotalDeductions, vec![at(12)]),
            ]
            .into_iter()
            .collect();

            let grid = table::grid(make(None).as_bytes()).unwrap();
            prop_assert_eq!(check_columns(&grid, 2, &columns), Ok(()));
            let clean = read(&grid, 2, &columns);
            prop_assert_eq!(&clean.problems, &Vec::<Check>::new());
            prop_assert_eq!(clean.rows.len(), pays.len());
            for (row, pay) in clean.rows.iter().zip(&pays) {
                let same = row.pay == *pay;
                prop_assert!(same, "row {} differs", row.number);
            }

            let row = wrong.0.index(pays.len());
            let grid = table::grid(make(Some((row, wrong.1, wrong.2))).as_bytes()).unwrap();
            let found = read(&grid, 2, &columns);
            prop_assert!(!found.problems.is_empty());
            prop_assert!(found.problems.iter().all(|c| c.stops && c.rows == vec![row + 3]));
        }
    }
}
