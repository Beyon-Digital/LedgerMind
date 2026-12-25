//! The month's journal, by account (requirement 5.5). Pure. No line is about one
//! person, and the only words are the month.

use std::collections::BTreeMap;

use rust_decimal::Decimal;

use super::setup::Role;
use super::Pay;

/// One line: the account's role and a signed amount, debit above zero.
pub type Line = (Role, Decimal);

/// The journal of a run whose lines add up to `sum`: cost to the expense
/// accounts, and what is owed to employees and authorities to the payable ones.
/// Roles with nothing to post are left out, so their account need not be chosen.
pub fn plan(sum: &Pay) -> Vec<Line> {
    [
        (Role::SalaryExpense, sum.gross),
        (Role::EmployerPfExpense, sum.pf_employer),
        (Role::EmployerEsiExpense, sum.esi_employer),
        (Role::SalaryPayable, -sum.net),
        (Role::PfPayable, -(sum.pf_employee + sum.pf_employer)),
        (Role::EsiPayable, -(sum.esi_employee + sum.esi_employer)),
        (Role::PtPayable, -sum.professional_tax),
        (Role::TdsSalaryPayable, -sum.income_tax),
        (Role::OtherDeductionsPayable, -sum.other_deductions),
    ]
    .into_iter()
    .filter(|(_, amount)| *amount != Decimal::ZERO)
    .collect()
}

/// The lines per account number, debit above zero: two roles may share one
/// account. `Err` is the first role no account was chosen for.
pub fn by_account(
    lines: &[Line],
    accounts: &BTreeMap<Role, String>,
) -> Result<Vec<(String, Decimal)>, Role> {
    let mut out: Vec<(String, Decimal)> = Vec::new();
    for (role, amount) in lines {
        let number = accounts.get(role).ok_or(*role)?;
        match out.iter_mut().find(|(n, _)| n == number) {
            Some((_, sum)) => *sum += *amount,
            None => out.push((number.clone(), *amount)),
        }
    }
    out.retain(|(_, amount)| *amount != Decimal::ZERO);
    Ok(out)
}

#[cfg(test)]
mod tests {
    use proptest::prelude::*;

    use super::*;

    fn paise() -> impl Strategy<Value = i64> {
        prop_oneof![1 => Just(0i64), 4 => -5_000_000i64..50_000_000]
    }

    proptest! {
        #![proptest_config(ProptestConfig { cases: 256, failure_persistence: None, ..ProptestConfig::default() })]

        /// Property 12: for any lines, positive or negative, whose net pay is
        /// earnings less deductions, the journal balances exactly; each account
        /// holds the sum of the lines mapped to it, whichever roles share it;
        /// and a role with nothing to post needs no account.
        /// Validates: Requirements 4.9, 5.5, 5.7, 12.6
        #[test]
        fn property_12_the_months_journal_balances(
            people in proptest::collection::vec(
                (proptest::array::uniform6(paise()), paise(), paise()), 1..20),
            shared in proptest::collection::vec(0..3u8, Role::ALL.len()),
            missing in 0..Role::ALL.len(),
        ) {
            let money = |c: i64| Decimal::new(c, 2);
            let pays: Vec<Pay> = people
                .iter()
                .map(|(kept, pf_employer, esi_employer)| {
                    let net = kept[0] - kept[1..].iter().sum::<i64>();
                    Pay::of([
                        money(kept[0]), money(kept[1]), money(kept[2]), money(kept[3]),
                        money(kept[4]), money(kept[5]), money(net), money(*pf_employer),
                        money(*esi_employer),
                    ])
                })
                .collect();
            let sum = pays.iter().fold(Pay::default(), |a, b| a.plus(b));
            prop_assert_eq!(sum.net, sum.gross - sum.deductions());
            let lines = plan(&sum);
            let balance: Decimal = lines.iter().map(|(_, a)| *a).sum();
            prop_assert_eq!(balance, Decimal::ZERO);

            let mut accounts: BTreeMap<Role, String> = Role::ALL
                .into_iter()
                .zip(&shared)
                .map(|(role, n)| (role, format!("{}{n}", if role.is_expense() { "5" } else { "2" })))
                .collect();
            let posted = by_account(&lines, &accounts).unwrap();
            let total: Decimal = posted.iter().map(|(_, a)| *a).sum();
            prop_assert_eq!(total, Decimal::ZERO);
            for number in accounts.values() {
                let expected: Decimal = lines
                    .iter()
                    .filter(|(role, _)| accounts[role] == *number)
                    .map(|(_, a)| *a)
                    .sum();
                let found: Decimal = posted.iter().filter(|(n, _)| n == number).map(|(_, a)| *a).sum();
                prop_assert_eq!(found, expected);
            }

            let role = Role::ALL[missing];
            accounts.remove(&role);
            let needed = lines.iter().any(|(r, _)| *r == role);
            prop_assert_eq!(by_account(&lines, &accounts).err(), needed.then_some(role));
        }
    }
}
