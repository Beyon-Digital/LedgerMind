//! Properties 16 and 17 of the suite-docs-email-reports spec.

use proptest::prelude::*;

use super::*;

fn chosen() -> impl Strategy<Value = Option<CashClass>> {
    prop::option::weighted(0.4, prop::sample::select(CashClass::ALL.to_vec()))
}

prop_compose! {
    fn account()(
        kind in prop::sample::select(vec!["ASSET", "LIABILITY", "EQUITY", "REVENUE", "EXPENSE"]),
        chosen in chosen(),
        is_bank in any::<bool>(),
        is_asset_cost in any::<bool>(),
        is_depreciation in any::<bool>(),
    ) -> Account {
        Account {
            account_id: String::new(),
            number: String::new(),
            name: String::new(),
            account_type: kind.to_string(),
            chosen,
            is_bank,
            is_asset_cost,
            is_depreciation,
            opening: Decimal::ZERO,
            movement: Decimal::ZERO,
        }
    }
}

/// A chart, and journals that each move an amount between two of its accounts,
/// before the period or in it.
fn books() -> impl Strategy<Value = Vec<Account>> {
    prop::collection::vec(account(), 2..12).prop_flat_map(|chart| {
        let n = chart.len();
        let journal = (0..n, 0..n, 1i64..=9_999_999_999, any::<bool>());
        prop::collection::vec(journal, 0..40).prop_map(move |journals| {
            let mut chart = chart.clone();
            for (i, account) in chart.iter_mut().enumerate() {
                account.number = format!("{i:04}");
            }
            for (debit, credit, units, before) in journals {
                let amount = Decimal::new(units, 4);
                for (at, signed) in [(debit, amount), (credit, -amount)] {
                    if before {
                        chart[at].opening += signed;
                    } else {
                        chart[at].movement += signed;
                    }
                }
            }
            chart
        })
    })
}

proptest! {
    #![proptest_config(ProptestConfig { cases: 256, ..ProptestConfig::default() })]

    /// Property 16: for any balanced journals, any period and any
    /// classification, cash at the start plus the net change is cash at the end,
    /// and the net change is the three sections together, exactly.
    ///
    /// Validates: Requirements 9.2
    #[test]
    fn property_16_the_statement_explains_the_change_in_cash(chart in books()) {
        let flow = statement(&chart);
        prop_assert!(flow.reconciles(), "{flow:?}");
        prop_assert_eq!(
            flow.net_change,
            flow.operating.total + flow.investing.total + flow.financing.total
        );
        let sum = |s: &Section| s.lines.iter().map(|l| l.amount).sum::<Decimal>();
        prop_assert_eq!(flow.operating.total, flow.net_profit + sum(&flow.operating));
        prop_assert_eq!(flow.investing.total, sum(&flow.investing));
        prop_assert_eq!(flow.financing.total, sum(&flow.financing));
        // The cash figures are those of the cash accounts, moved or not.
        let cash: Vec<&Account> = chart
            .iter()
            .filter(|a| a.class().is_some_and(|(c, _)| c == CashClass::Cash))
            .collect();
        prop_assert_eq!(flow.cash_at_start, cash.iter().map(|a| a.opening).sum::<Decimal>());
        prop_assert_eq!(
            flow.cash_at_end,
            cash.iter().map(|a| a.opening + a.movement).sum::<Decimal>()
        );
    }

    /// Property 17: an account's class is the one a person last chose, else the
    /// first default that fits, in the order bank account, fixed-asset cost,
    /// accumulated depreciation, equity, anything else; and the source names the
    /// rule that was used.
    ///
    /// Validates: Requirements 9.3, 9.4
    #[test]
    fn property_17_the_class_follows_the_first_rule_that_fits(account in account()) {
        let expected = if ["REVENUE", "EXPENSE"].contains(&account.account_type.as_str()) {
            None
        } else if let Some(class) = account.chosen {
            Some((class.as_str(), "CHOSEN"))
        } else if account.is_bank {
            Some(("CASH", "BANK_ACCOUNT"))
        } else if account.is_asset_cost {
            Some(("INVESTING", "FIXED_ASSET"))
        } else if account.is_depreciation {
            Some(("OPERATING", "ACCUMULATED_DEPRECIATION"))
        } else if account.account_type == "EQUITY" {
            Some(("FINANCING", "EQUITY"))
        } else {
            Some(("OPERATING", "OTHER_BALANCE"))
        };
        let got = account.class().map(|(c, s)| (c.as_str(), s.as_str()));
        prop_assert_eq!(got, expected);
    }
}

/// Requirement 9.1, with figures a person can check: profit 700 (1,000 earned,
/// 200 spent, 100 of depreciation), 300 still owed by customers, a machine
/// bought for 500 and 2,000 put in by the owner.
#[test]
fn a_small_business_reads_as_expected() {
    let line = |number: &str, kind: &str, opening: i64, movement: i64| Account {
        account_id: number.to_string(),
        number: number.to_string(),
        name: number.to_string(),
        account_type: kind.to_string(),
        chosen: None,
        is_bank: number == "1000",
        is_asset_cost: number == "1500",
        is_depreciation: number == "1590",
        opening: Decimal::new(opening, 0),
        movement: Decimal::new(movement, 0),
    };
    let flow = statement(&[
        line("1000", "ASSET", 50, 2_000),
        line("1200", "ASSET", 0, 300),
        line("1500", "ASSET", 0, 500),
        line("1590", "ASSET", 0, -100),
        line("3000", "EQUITY", -50, -2_000),
        line("4000", "REVENUE", 0, -1_000),
        line("6000", "EXPENSE", 0, 200),
        line("6100", "EXPENSE", 0, 100),
        line("7000", "LIABILITY", 0, 0),
    ]);
    let whole = |n: i64| Decimal::new(n, 0);
    assert_eq!(flow.net_profit, whole(700));
    let amounts: Vec<Decimal> = flow.operating.lines.iter().map(|l| l.amount).collect();
    assert_eq!(amounts, vec![whole(-300), whole(100)]);
    assert_eq!(flow.operating.total, whole(500));
    assert_eq!(flow.investing.total, whole(-500));
    assert_eq!(flow.financing.total, whole(2_000));
    assert_eq!(flow.net_change, whole(2_000));
    assert_eq!(
        (flow.cash_at_start, flow.cash_at_end),
        (whole(50), whole(2_050))
    );
    assert!(flow.reconciles());
    // An account that did not move is not listed.
    assert!(flow.defaulted.iter().all(|(a, _, _)| a.number != "7000"));
}
